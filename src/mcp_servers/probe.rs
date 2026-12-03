use super::{EndpointView, Source, Status, Transport, config::Connection, sanitize};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const LIMIT: usize = 8 * 1024 * 1024;
const PROTOCOL: &str = "2025-03-26";
type Result<T> = std::result::Result<T, Failure>;
struct Failure {
    reason: String,
    oauth: bool,
    hint: bool,
}
impl Failure {
    fn new(reason: &str) -> Self {
        Self {
            reason: reason.into(),
            oauth: false,
            hint: false,
        }
    }
}
fn io_error(e: io::Error) -> Failure {
    if e.get_ref()
        .and_then(|source| source.downcast_ref::<ureq::Error>())
        .is_some_and(|source| matches!(source, ureq::Error::Timeout(_)))
    {
        return Failure::new("probe timed out");
    }
    Failure::new(match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "probe timed out",
        io::ErrorKind::NotFound => "ENOENT: command not found",
        io::ErrorKind::ConnectionRefused => "connection refused",
        io::ErrorKind::PermissionDenied => "permission denied",
        _ => "connection closed or I/O failed",
    })
}
fn http_error(e: ureq::Error) -> Failure {
    match e {
        ureq::Error::Timeout(_) => Failure::new("probe timed out"),
        ureq::Error::Io(e) => io_error(e),
        _ => Failure::new("HTTP connection failed"),
    }
}
fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params})
}
fn initialize() -> Value {
    request(
        1,
        "initialize",
        json!({"protocolVersion":PROTOCOL,"capabilities":{},"clientInfo":{"name":"stronghold-status","version":env!("CARGO_PKG_VERSION")}}),
    )
}
fn initialized() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}
fn result(value: Value, id: u64) -> Result<Option<Value>> {
    if value["id"] != id {
        return Ok(None);
    }
    if value.get("error").is_some() {
        return Err(Failure::new("MCP server returned an error"));
    }
    value
        .get("result")
        .cloned()
        .map(Some)
        .ok_or_else(|| Failure::new("invalid MCP response"))
}
fn parse(bytes: &[u8], id: u64) -> Result<Option<Value>> {
    result(
        serde_json::from_slice(bytes).map_err(|_| Failure::new("invalid MCP response"))?,
        id,
    )
}
fn protocol(value: &Value) -> Result<&str> {
    match value["protocolVersion"].as_str() {
        Some(v @ ("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")) => Ok(v),
        _ => Err(Failure::new("unsupported MCP protocol version")),
    }
}
fn tools(mut call: impl FnMut(Value, u64) -> Result<Value>) -> Result<usize> {
    let mut params = json!({});
    let mut count = 0;
    for id in 2..102 {
        let page = call(request(id, "tools/list", params), id)?;
        count += page["tools"]
            .as_array()
            .ok_or_else(|| Failure::new("invalid tools list"))?
            .len();
        let Some(cursor) = page["nextCursor"].as_str() else {
            return Ok(count);
        };
        params = json!({"cursor":cursor});
    }
    Err(Failure::new("too many tools pages"))
}

pub(super) fn run(
    c: &Connection,
    source: Source,
    timeout: Duration,
    cancel: &Cancellation,
) -> EndpointView {
    let mut view = EndpointView {
        canonical_url: (c.transport == Transport::Http && c.invalid.is_none())
            .then(|| sanitize::oauth_identity(&c.url))
            .flatten(),
        source,
        transport: c.transport,
        status: Status::Failed,
        reason: None,
        tools_count: None,
        last_checked_ms: None,
        resource_metadata_hint: false,
        detail: c.detail(),
        stderr_tail: String::new(),
    };
    if !c.enabled {
        view.status = Status::Disabled;
        return view;
    }
    if let Some(reason) = &c.invalid {
        view.reason = Some(reason.clone());
        return view;
    }
    if let Some(error) = c.auth_error {
        let (status, reason) = match error {
            super::AuthUnavailable::NeedsLogin => (Status::OAuthRequired, "Needs login"),
            super::AuthUnavailable::Unavailable => (Status::Failed, "Keychain unavailable"),
        };
        view.status = status;
        view.reason = Some(reason.into());
        return view;
    }
    let mut stderr = Vec::new();
    let outcome = match c.transport {
        Transport::Http => http(c, timeout),
        Transport::Stdio => stdio(c, timeout, cancel, &mut stderr),
        _ => Err(Failure::new("unsupported transport")),
    };
    view.last_checked_ms = Some(crate::control::server::now_ms());
    view.stderr_tail = sanitize::stderr(&String::from_utf8_lossy(&stderr), &c.secrets);
    match outcome {
        Ok(count) => {
            view.status = Status::Connected;
            view.tools_count = Some(count);
        }
        Err(f) => {
            view.status = if f.oauth {
                Status::OAuthRequired
            } else {
                Status::Failed
            };
            view.reason = Some(if c.transport == Transport::Stdio {
                let tail = view.stderr_tail.to_ascii_lowercase();
                if tail.contains("readonly environment variable is no longer supported") {
                    "READONLY environment variable is no longer supported".into()
                } else if tail.contains("failed to connect to postgresql") {
                    "Failed to connect to PostgreSQL".into()
                } else if tail.contains("econnrefused") || tail.contains("connection refused") {
                    "connection refused".into()
                } else {
                    f.reason
                }
            } else {
                f.reason
            });
            view.resource_metadata_hint = f.hint;
        }
    }
    view
}

fn read_response(reader: impl Read, sse: bool, id: u64) -> Result<Value> {
    let mut reader = BufReader::new(reader.take(LIMIT as u64 + 1));
    if !sse {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).map_err(io_error)?;
        if bytes.len() > LIMIT {
            return Err(Failure::new("MCP response too large"));
        }
        return parse(&bytes, id)?.ok_or_else(|| Failure::new("MCP response id mismatch"));
    }
    let mut event = Vec::new();
    let mut consumed = 0;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).map_err(io_error)?;
        consumed += read;
        if consumed > LIMIT {
            return Err(Failure::new("MCP response too large"));
        }
        if read == 0 || line.trim_end().is_empty() {
            if !event.is_empty() {
                if let Some(value) = parse(&event, id)? {
                    return Ok(value);
                }
                event.clear();
            }
            if read == 0 {
                return Err(Failure::new("MCP stream ended without response"));
            }
        } else if let Some(data) = line.strip_prefix("data:") {
            event.extend_from_slice(data.trim_start_matches(' ').as_bytes());
        }
    }
}

fn http(c: &Connection, timeout: Duration) -> Result<usize> {
    let parsed = url::Url::parse(&c.url).map_err(|_| Failure::new("invalid HTTP URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Failure::new("invalid HTTP URL"));
    }
    let deadline = Instant::now() + timeout;
    let agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5).min(timeout)))
        .timeout_global(Some(timeout))
        .build()
        .new_agent();
    let mut session: Option<String> = None;
    let mut version = PROTOCOL.to_owned();
    let mut post = |payload: Value, id: Option<u64>| -> Result<Value> {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| Failure::new("probe timed out"))?;
        let mut req = agent.post(&c.url);
        for (key, value) in &c.headers {
            req = req.header(key, value);
        }
        req = req
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", &version);
        if let Some(s) = &session {
            req = req.header("Mcp-Session-Id", s);
        }
        let mut response = req
            .config()
            .timeout_global(Some(left))
            .build()
            .send_json(payload)
            .map_err(http_error)?;
        if response.status().as_u16() == 401 {
            return Err(Failure {
                reason: "HTTP 401".into(),
                oauth: true,
                hint: response
                    .headers()
                    .get("WWW-Authenticate")
                    .and_then(|h| h.to_str().ok())
                    .is_some_and(|h| h.to_ascii_lowercase().contains("resource_metadata")),
            });
        }
        if !response.status().is_success() {
            return Err(Failure::new(&format!(
                "HTTP {}",
                response.status().as_u16()
            )));
        }
        if id == Some(1) {
            session = response
                .headers()
                .get("Mcp-Session-Id")
                .and_then(|s| s.to_str().ok())
                .map(str::to_owned);
        }
        let Some(id) = id else { return Ok(Value::Null) };
        let sse = response
            .headers()
            .get("Content-Type")
            .and_then(|s| s.to_str().ok())
            .is_some_and(|s| s.starts_with("text/event-stream"));
        let value = read_response(response.body_mut().as_reader(), sse, id)?;
        if id == 1 {
            version = protocol(&value)?.to_owned();
        }
        Ok(value)
    };
    let outcome = (|| {
        post(initialize(), Some(1))?;
        post(initialized(), None)?;
        tools(|payload, id| post(payload, Some(id)))
    })();
    if let Some(session) = session
        && let Some(left) = deadline.checked_duration_since(Instant::now())
    {
        let mut delete = agent.delete(&c.url);
        for (key, value) in &c.headers {
            delete = delete.header(key, value);
        }
        let _ = delete
            .header("Mcp-Session-Id", &session)
            .header("MCP-Protocol-Version", &version)
            .config()
            .timeout_global(Some(left.min(Duration::from_secs(1))))
            .build()
            .call();
    }
    outcome
}

#[derive(Default)]
pub(super) struct Cancellation {
    stopped: AtomicBool,
    children: Mutex<Vec<u32>>,
}
impl Cancellation {
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }
    pub fn stop(&self) {
        let children = self.children.lock().unwrap();
        self.stopped.store(true, Ordering::Relaxed);
        for pid in children.iter() {
            unsafe {
                libc::kill(-(*pid as i32), libc::SIGKILL);
            }
        }
    }
    fn spawn(&self, command: &mut Command) -> Result<ChildGuard<'_>> {
        let mut children = self.children.lock().unwrap();
        if self.stopped() {
            return Err(Failure::new("probe cancelled"));
        }
        let child = command.spawn().map_err(io_error)?;
        children.push(child.id());
        Ok(ChildGuard {
            child,
            cancellation: self,
        })
    }
}
struct ChildGuard<'a> {
    child: Child,
    cancellation: &'a Cancellation,
}
impl Drop for ChildGuard<'_> {
    fn drop(&mut self) {
        let mut children = self.cancellation.children.lock().unwrap();
        // Hold registration until reaped so shutdown cannot signal a reused process id.
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.wait();
        children.retain(|pid| *pid != self.child.id());
    }
}
fn nonblocking(pipe: &impl AsRawFd) -> Result<()> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io_error(io::Error::last_os_error()));
    }
    Ok(())
}

fn stdio(
    c: &Connection,
    timeout: Duration,
    cancel: &Cancellation,
    stderr: &mut Vec<u8>,
) -> Result<usize> {
    let mut command = Command::new(&c.command);
    command
        .args(&c.args)
        .env("PATH", crate::login_path::path())
        .envs(&c.env)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &c.cwd {
        command.current_dir(cwd);
    }
    if c.cwd
        .as_ref()
        .is_some_and(|cwd| !std::path::Path::new(cwd).is_dir())
    {
        return Err(Failure::new("working directory is unavailable"));
    }
    let mut child = cancel.spawn(&mut command).map_err(|failure| {
        if failure.reason == "ENOENT: command not found" {
            let name = std::path::Path::new(&c.command)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            Failure::new(&format!("ENOENT {}", sanitize::text(&name, &c.secrets)))
        } else {
            failure
        }
    })?;
    let mut input = child.child.stdin.take().unwrap();
    let mut output = child.child.stdout.take().unwrap();
    let mut errors = child.child.stderr.take().unwrap();
    nonblocking(&input)?;
    nonblocking(&output)?;
    nonblocking(&errors)?;
    let deadline = Instant::now() + timeout;
    let mut stdout = Vec::new();
    let mut call = |payload: Value, id: Option<u64>| -> Result<Value> {
        let mut bytes = serde_json::to_vec(&payload).unwrap();
        bytes.push(b'\n');
        let mut written = 0;
        loop {
            if cancel.stopped.load(Ordering::Relaxed) {
                return Err(Failure::new("probe cancelled"));
            }
            if Instant::now() >= deadline {
                return Err(Failure::new("probe timed out"));
            }
            let mut buf = [0; 8192];
            for _ in 0..8 {
                match errors.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        stderr.extend_from_slice(&buf[..n]);
                        if stderr.len() > 16384 {
                            let start = stderr.len() - 16384;
                            let cut = stderr[start..]
                                .iter()
                                .position(|b| *b == b'\n')
                                .map_or(stderr.len(), |n| start + n + 1);
                            stderr.drain(..cut);
                        }
                    }
                }
            }
            if written < bytes.len() {
                match input.write(&bytes[written..]) {
                    Ok(n) => written += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(io_error(e)),
                }
            }
            if written == bytes.len() && id.is_none() {
                return Ok(Value::Null);
            }
            let mut ended = false;
            match output.read(&mut buf) {
                Ok(0) => ended = true,
                Ok(n) => stdout.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(io_error(e)),
            }
            if stdout.len() > LIMIT {
                return Err(Failure::new("MCP response too large"));
            }
            while let Some(end) = stdout.iter().position(|b| *b == b'\n') {
                let line: Vec<_> = stdout.drain(..=end).collect();
                let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                if let Some(value) = result(message, id.unwrap_or(0))? {
                    return Ok(value);
                }
            }
            if ended {
                return Err(Failure::new("server exited before responding"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    protocol(&call(initialize(), Some(1))?)?;
    call(initialized(), None)?;
    tools(|payload, id| call(payload, Some(id)))
}

pub(super) fn cancellation() -> Arc<Cancellation> {
    Arc::new(Cancellation::default())
}
