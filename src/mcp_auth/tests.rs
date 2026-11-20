//! Fake-server and process-isolated authentication regression tests.
use super::store::{MemoryStore, TokenStore};
use super::*;
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct FakeState {
    redirect: String,
    challenge: String,
    refreshes: usize,
    refresh_delay_ms: u64,
    revokes: usize,
    refuse: bool,
    lifetime: Option<u64>,
    fallback: bool,
    mismatch: bool,
    omit_refresh: bool,
    requests: Vec<String>,
    invalid_secret: Option<(&'static str, String)>,
}
struct Fake {
    url: String,
    state: Arc<Mutex<FakeState>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Fake {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let base = url.clone();
        let state = Arc::new(Mutex::new(FakeState {
            lifetime: Some(3600),
            refresh_delay_ms: 80,
            ..Default::default()
        }));
        let worker = state.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let thread = thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => fake_request(stream, &base, &worker),
                    Err(_) => thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Self {
            url,
            state,
            stop,
            thread: Some(thread),
        }
    }
    fn identity(&self) -> Identity {
        Identity::new("fake", &format!("{}/mcp", self.url)).unwrap()
    }
    fn opener(url: &url::Url) -> Result<()> {
        let url = url.clone();
        thread::spawn(move || {
            let response = discovery::agent(Duration::from_secs(5))
                .get(url.as_str())
                .call()
                .unwrap();
            let location = response
                .headers()
                .get("Location")
                .unwrap()
                .to_str()
                .unwrap();
            let response = discovery::agent(Duration::from_secs(5))
                .get(location)
                .call()
                .unwrap();
            assert_eq!(response.status().as_u16(), 200);
        });
        Ok(())
    }
}
impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
    }
}
fn fake_request(mut stream: TcpStream, base: &str, state: &Mutex<FakeState>) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut header = Vec::new();
    let mut byte = [0];
    while !header.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        header.push(byte[0]);
        assert!(header.len() < 20000);
    }
    let header = String::from_utf8(header).unwrap();
    let line = header.lines().next().unwrap();
    let mut words = line.split_whitespace();
    let method = words.next().unwrap();
    let target = words.next().unwrap();
    let length = header
        .lines()
        .find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .map(|(_, v)| v.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    let url = url::Url::parse(&format!("{base}{target}")).unwrap();
    let resource = format!("{base}/mcp");
    let mut status = "200 OK";
    let mut extra = String::new();
    let mut state = state.lock().unwrap();
    state.requests.push(url.path().into());
    let value = match (method, url.path()) {
        ("GET", "/mcp") => {
            status = "401 Unauthorized";
            extra = format!(
                "WWW-Authenticate: Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\", scope=\"read\"\r\n"
            );
            if state.fallback {
                extra.clear();
            }
            serde_json::json!({})
        }
        ("GET", "/.well-known/oauth-protected-resource/mcp") if state.fallback => {
            status = "404 Not Found";
            serde_json::json!({})
        }
        (
            "GET",
            "/.well-known/oauth-protected-resource/mcp" | "/.well-known/oauth-protected-resource",
        ) => {
            let resource = if state.mismatch {
                format!("{base}/different")
            } else {
                resource
            };
            serde_json::json!({"resource":resource,"authorization_servers":[base],"scopes_supported":["read","write"]})
        }
        ("GET", "/.well-known/oauth-authorization-server") if state.fallback => {
            status = "404 Not Found";
            serde_json::json!({})
        }
        (
            "GET",
            "/.well-known/oauth-authorization-server" | "/.well-known/openid-configuration",
        ) => {
            serde_json::json!({"issuer":base,"authorization_endpoint":format!("{base}/authorize"),"token_endpoint":format!("{base}/token"),"registration_endpoint":format!("{base}/register"),"revocation_endpoint":format!("{base}/revoke"),"code_challenge_methods_supported":["S256"],"token_endpoint_auth_methods_supported":["none"]})
        }
        ("POST", "/register") => {
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(value["client_name"], "Stronghold");
            assert_eq!(value["token_endpoint_auth_method"], "none");
            assert_eq!(
                value["grant_types"],
                serde_json::json!(["authorization_code", "refresh_token"])
            );
            state.redirect = value["redirect_uris"][0].as_str().unwrap().into();
            assert!(state.redirect.starts_with("http://127.0.0.1:"));
            let mut value = serde_json::json!({"client_id":"fake-client","token_endpoint_auth_method":"none","redirect_uris":[state.redirect]});
            if let Some((field @ ("client_id" | "client_secret"), bad)) = &state.invalid_secret {
                value[*field] = bad.clone().into();
            }
            value
        }
        ("GET", "/authorize") => {
            let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
            assert_eq!(query["resource"], resource);
            assert_eq!(query["scope"], "read");
            assert_eq!(query["code_challenge_method"], "S256");
            state.challenge = query["code_challenge"].clone();
            let mut callback = url::Url::parse(&state.redirect).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("state", &query["state"])
                .append_pair("code", "fake-code");
            status = "302 Found";
            extra = format!("Location: {callback}\r\n");
            serde_json::json!({})
        }
        ("POST", "/token") => {
            let form: HashMap<_, _> = url::form_urlencoded::parse(&body).into_owned().collect();
            assert_eq!(form["client_id"], "fake-client");
            assert_eq!(form["resource"], resource);
            assert!(!form.contains_key("client_secret"));
            if form["grant_type"] == "authorization_code" {
                assert_eq!(form["redirect_uri"], state.redirect);
                assert_eq!(form["code"], "fake-code");
                assert_eq!(
                    base64::engine::general_purpose::URL_SAFE_NO_PAD
                        .encode(sha2::Sha256::digest(form["code_verifier"].as_bytes())),
                    state.challenge
                );
            } else {
                assert_eq!(
                    form["refresh_token"],
                    format!("refresh-{}", state.refreshes)
                );
                state.refreshes += 1;
                thread::sleep(Duration::from_millis(state.refresh_delay_ms));
            }
            if state.refuse {
                status = "400 Bad Request";
                serde_json::json!({"error":"invalid_grant", "error_description":"DO-NOT-PRINT-server-secret"})
            } else {
                let mut v = serde_json::json!({"access_token":format!("access-{}",state.refreshes),"refresh_token":format!("refresh-{}",state.refreshes),"token_type":"bearer"});
                if let Some((field @ ("access_token" | "refresh_token"), bad)) =
                    &state.invalid_secret
                {
                    v[*field] = bad.clone().into();
                }
                if state.omit_refresh {
                    v.as_object_mut().unwrap().remove("refresh_token");
                }
                if let Some(lifetime) = state.lifetime {
                    v["expires_in"] = lifetime.into();
                }
                v
            }
        }
        ("POST", "/revoke") => {
            let form: HashMap<_, _> = url::form_urlencoded::parse(&body).into_owned().collect();
            assert_eq!(form["client_id"], "fake-client");
            assert!(form["token"].starts_with("refresh-"));
            assert_eq!(form["token_type_hint"], "refresh_token");
            state.revokes += 1;
            serde_json::json!({})
        }
        ("POST", "/mcp") => {
            assert!(header.lines().any(|l| l.eq_ignore_ascii_case(&format!(
                "Authorization: Bearer access-{}",
                state.refreshes
            ))));
            assert_eq!(
                header
                    .lines()
                    .filter(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .count(),
                1
            );
            assert!(!header.contains("stale-static"));
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            match request["method"].as_str().unwrap() {
                "initialize" => {
                    serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":{"protocolVersion":"2025-03-26","capabilities":{},"serverInfo":{"name":"fake","version":"1"}}})
                }
                "tools/list" => {
                    serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":{"tools":[{"name":"fixture_tool","inputSchema":{"type":"object"}}]}})
                }
                _ => {
                    status = "202 Accepted";
                    serde_json::json!({})
                }
            }
        }
        _ => {
            status = "404 Not Found";
            serde_json::json!({})
        }
    };
    let body = value.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    );
}
fn logged_in() -> (Fake, tempfile::TempDir, Arc<MemoryStore>, Service) {
    let fake = Fake::new();
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let service = Service::new(store.clone(), root.path().join("auth"));
    service
        .login(&fake.identity(), Fake::opener, |_| {})
        .unwrap();
    (fake, root, store, service)
}
fn expire(store: &dyn TokenStore, identity: &Identity) {
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut value = store.load(&identity.account, deadline).unwrap().unwrap();
    value.expires_at = now().saturating_sub(1);
    store.save(&identity.account, &value, deadline).unwrap();
}
#[test]
fn login_helper_probe_refresh_revoke_and_redaction() {
    let (fake, root, store, service) = logged_in();
    let identity = fake.identity();
    let value = store
        .load(&identity.account, Instant::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    assert!(!format!("{value:?}").contains("access-0"));
    let headers = service.headers(&identity).unwrap();
    assert!(!format!("{headers:?}").contains("access-0"));
    assert_eq!(helper::output(Ok(headers)).0, 0);
    let claude = root.path().join("fake-config.json");
    let codex = root.path().join("fake-config.toml");
    std::fs::write(&claude, serde_json::json!({"mcpServers":{"fake":{"type":"http","url":identity.url.as_str(),"headers":{"authorization":"stale-static"},"headersHelper":header_helper_command("fake", identity.url.as_str(), false).unwrap()}}}).to_string()).unwrap();
    std::fs::write(&codex, toml::to_string(&serde_json::json!({"mcp_servers":{"fake":{"url":identity.url.as_str(), "http_headers_helper":header_helper_command("fake", identity.url.as_str(), true).unwrap()}}})).unwrap()).unwrap();
    let mut runtime =
        crate::mcp_servers::Runtime::new(crate::mcp_servers::ConfigPaths { claude, codex });
    runtime.set_auth_headers(ui::provider(service.clone()));
    runtime.refresh();
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.busy() {
        runtime.tick();
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        runtime.snapshot.servers[0].endpoints[0].tools_count,
        Some(1)
    );
    assert_eq!(runtime.snapshot.servers[0].endpoints.len(), 2);
    assert!(
        runtime.snapshot.servers[0]
            .endpoints
            .iter()
            .all(|e| e.tools_count == Some(1))
    );
    let status = runtime.status().to_string();
    for secret in ["access-0", "refresh-0", "stale-static"] {
        assert!(!status.contains(secret));
    }
    expire(store.as_ref(), &identity);
    let headers = service.headers(&identity).unwrap();
    assert_eq!(headers.authorization, "Bearer access-1");
    assert_eq!(
        store
            .load(&identity.account, deadline)
            .unwrap()
            .unwrap()
            .refresh_token
            .as_deref(),
        Some("refresh-1")
    );
    service.logout(&identity).unwrap();
    assert_eq!(fake.state.lock().unwrap().revokes, 1);
    assert_eq!(service.headers(&identity).unwrap_err(), Error::NeedsLogin);
}
#[test]
fn refused_refresh_is_flagged_without_deleting_or_retrying() {
    let (fake, _root, store, service) = logged_in();
    let identity = fake.identity();
    expire(store.as_ref(), &identity);
    fake.state.lock().unwrap().refuse = true;
    for _ in 0..2 {
        let (code, out, reason) = helper::output(service.headers(&identity));
        assert_eq!(code, 2);
        assert!(out.is_empty());
        assert!(!format!("{reason:?}").contains("server-secret"));
    }
    assert_eq!(fake.state.lock().unwrap().refreshes, 1);
    assert!(
        store
            .load(&identity.account, Instant::now() + Duration::from_secs(1))
            .unwrap()
            .is_some()
    );
}
#[derive(Clone, Copy)]
enum Fault {
    Read,
    WriteCheck,
    Save,
    Malformed,
}
struct FaultStore {
    inner: Arc<MemoryStore>,
    fault: Fault,
}
impl TokenStore for FaultStore {
    fn load(&self, a: &str, d: Instant) -> Result<Option<Credentials>> {
        if matches!(self.fault, Fault::Malformed) {
            Err(Error::NeedsLogin)
        } else if matches!(self.fault, Fault::Read) {
            Err(Error::Unavailable)
        } else {
            self.inner.load(a, d)
        }
    }
    fn save(&self, a: &str, v: &Credentials, d: Instant) -> Result<()> {
        if matches!(self.fault, Fault::Save) {
            Err(Error::Unavailable)
        } else {
            self.inner.save(a, v, d)
        }
    }
    fn writable(&self, _: &str, _: Instant) -> Result<()> {
        if matches!(self.fault, Fault::WriteCheck) {
            Err(Error::Unavailable)
        } else {
            Ok(())
        }
    }
    fn delete(&self, account: &str, deadline: Instant) -> Result<()> {
        if matches!(self.fault, Fault::Malformed) {
            return self.inner.delete(account, deadline);
        }
        panic!("helper must never delete")
    }
}
#[test]
fn unavailable_and_failed_writes_preserve_credentials() {
    for fault in [Fault::Read, Fault::WriteCheck, Fault::Save] {
        let (fake, _root, store, service) = logged_in();
        let identity = fake.identity();
        expire(store.as_ref(), &identity);
        let broken = Service::new(
            Arc::new(FaultStore {
                inner: store.clone(),
                fault,
            }),
            service.root.clone(),
        );
        let (code, out, _) = helper::output(broken.headers(&identity));
        if matches!(fault, Fault::Save) {
            assert_eq!(code, 0);
            assert!(out.contains("access-1"));
            assert_eq!(fake.state.lock().unwrap().refreshes, 1);
        } else {
            assert_eq!(code, 1);
            assert!(out.is_empty());
            assert_eq!(fake.state.lock().unwrap().refreshes, 0);
        }
        assert!(
            store
                .load(&identity.account, Instant::now() + Duration::from_secs(1))
                .unwrap()
                .is_some()
        );
    }
}
#[test]
fn still_valid_token_survives_writecheck_failure_and_busy_lock() {
    let (fake, _root, store, service) = logged_in();
    let identity = fake.identity();
    let d = Instant::now() + Duration::from_secs(2);
    let mut token = store.load(&identity.account, d).unwrap().unwrap();
    token.expires_at = now() + 30;
    store.save(&identity.account, &token, d).unwrap();
    let broken = Service::new(
        Arc::new(FaultStore {
            inner: store.clone(),
            fault: Fault::WriteCheck,
        }),
        service.root.clone(),
    );
    assert_eq!(
        broken.headers(&identity).unwrap().authorization,
        "Bearer access-0"
    );
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(service.root.join(format!("{}.lock", identity.file_key)))
        .unwrap();
    use std::os::fd::AsRawFd;
    // SAFETY: this test owns and keeps the file descriptor alive during the call.
    assert_eq!(
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let started = Instant::now();
    assert!(service.headers(&identity).is_ok());
    assert!(started.elapsed() < Duration::from_millis(200));
    drop(file);
    assert_eq!(fake.state.lock().unwrap().refreshes, 0);
}
#[test]
fn identity_and_budget_fail_closed() {
    let (fake, _root, store, service) = logged_in();
    let identity = fake.identity();
    let mismatch = Identity::new("fake", &format!("{}/other", fake.url)).unwrap();
    assert_eq!(service.headers(&mismatch).unwrap_err(), Error::NeedsLogin);
    for raw in [
        "https://example.com/mcp?secret=x",
        "https://user:pass@example.com/mcp",
        "https://example.com/mcp#x",
        "http://example.com/mcp",
    ] {
        assert!(Identity::new("fake", raw).is_err());
    }
    let public = Identity::new("fake", "https://example.com/mcp").unwrap();
    assert!(public.endpoint("http://127.0.0.1/token").is_err());
    assert!(
        helper::cli_identity(
            &["fake".into(), "--url".into(), identity.url.to_string()],
            Some("https://example.com/mcp")
        )
        .is_err()
    );
    expire(store.as_ref(), &identity);
    assert_eq!(
        service
            .headers_with_budget(&identity, Duration::from_secs(1))
            .unwrap_err(),
        Error::Timeout
    );
    assert_eq!(fake.state.lock().unwrap().refreshes, 0);
    assert_eq!(helper::production_root(None), Err(Error::Storage));
}
#[test]
fn discovery_candidates_and_challenge_quoting() {
    let issuer = url::Url::parse("https://auth.example.com/tenant").unwrap();
    assert_eq!(
        discovery::issuer_candidates(&issuer),
        vec![
            "https://auth.example.com/.well-known/oauth-authorization-server/tenant",
            "https://auth.example.com/.well-known/openid-configuration/tenant",
            "https://auth.example.com/tenant/.well-known/openid-configuration"
        ]
    );
    let challenge = discovery::challenge("Basic realm=\"x\", Bearer resource_metadata=\"https://example.com/a,b\", scope=\"read write\"").unwrap();
    assert_eq!(challenge["scope"], "read write");
    assert_eq!(challenge["resource_metadata"], "https://example.com/a,b");
}

struct FileStore(PathBuf);
impl TokenStore for FileStore {
    fn load(&self, _: &str, _: Instant) -> Result<Option<Credentials>> {
        match std::fs::read(&self.0) {
            Ok(v) => serde_json::from_slice(&v)
                .map(Some)
                .map_err(|_| Error::Storage),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Error::Storage),
        }
    }
    fn save(&self, _: &str, value: &Credentials, _: Instant) -> Result<()> {
        let bytes = serde_json::to_vec(value).unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(self.0.parent().unwrap()).unwrap();
        temp.write_all(&bytes).unwrap();
        temp.persist(&self.0).unwrap();
        Ok(())
    }
    fn writable(&self, _: &str, _: Instant) -> Result<()> {
        Ok(())
    }
    fn delete(&self, _: &str, _: Instant) -> Result<()> {
        panic!("helper must not delete")
    }
}
#[test]
fn subprocess_helper_fixture() {
    // Re-executed by the cross-process test with an explicitly injected fake store.
    let Ok(root) = std::env::var("STRONGHOLD_AUTH_TEST_ROOT") else {
        return;
    };
    let identity =
        Identity::new("fake", &std::env::var("STRONGHOLD_AUTH_TEST_URL").unwrap()).unwrap();
    let root = PathBuf::from(root);
    let service = Service::new(
        Arc::new(FileStore(root.join("fake-secrets.json"))),
        root.join("auth"),
    );
    assert_eq!(
        service.headers(&identity).unwrap().authorization,
        "Bearer access-1"
    );
}
#[test]
fn concurrent_processes_share_one_rotating_refresh() {
    let (fake, root, store, _service) = logged_in();
    fake.state.lock().unwrap().refresh_delay_ms = 1300;
    let identity = fake.identity();
    expire(store.as_ref(), &identity);
    let disk = FileStore(root.path().join("fake-secrets.json"));
    disk.save(
        &identity.account,
        &store
            .load(&identity.account, Instant::now())
            .unwrap()
            .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let mut children = Vec::new();
    for _ in 0..5 {
        children.push(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "mcp_auth::tests::subprocess_helper_fixture",
                    "--nocapture",
                ])
                .env("STRONGHOLD_AUTH_TEST_ROOT", root.path())
                .env("STRONGHOLD_AUTH_TEST_URL", identity.url.as_str())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    for child in children {
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    assert_eq!(fake.state.lock().unwrap().refreshes, 1);
}

#[test]
fn callback_rejects_unsolicited_input_and_bounds_waiting() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        oauth::callback(
            listener,
            "expected",
            "https://issuer.example/",
            "/callback",
            Duration::from_secs(2),
        )
    });
    for target in [
        "/elsewhere?state=expected&code=secret",
        "/callback?state=wrong&code=secret",
        "/callback?state=expected&state=expected&code=secret",
        "/callback?state=expected&code=one&code=two",
    ] {
        let mut stream = TcpStream::connect(addr).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 400"));
        assert!(!response.contains("secret"));
    }
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "GET /callback?state=expected&code=accepted HTTP/1.1\r\nHost: localhost\r\n\r\n"
    )
    .unwrap();
    assert_eq!(worker.join().unwrap().unwrap(), "accepted");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let started = Instant::now();
    assert_eq!(
        oauth::callback(
            listener,
            "s",
            "https://issuer.example/",
            "/callback",
            Duration::from_millis(40)
        ),
        Err(Error::Callback)
    );
    assert!(started.elapsed() < Duration::from_millis(300));
}

#[test]
fn short_and_unknown_lifetimes_reuse_new_tokens_and_episode_resets() {
    for lifetime in [Some(60), None] {
        let (fake, _root, store, service) = logged_in();
        let identity = fake.identity();
        fake.state.lock().unwrap().lifetime = lifetime;
        expire(store.as_ref(), &identity);
        for _ in 0..5 {
            assert_eq!(
                service.headers(&identity).unwrap().authorization,
                "Bearer access-1"
            );
        }
        assert_eq!(fake.state.lock().unwrap().refreshes, 1);
        assert!(!service.begin_episode(&identity).unwrap());
        let needs_login = || {
            let mut c = store
                .load(&identity.account, Instant::now())
                .unwrap()
                .unwrap();
            c.expires_at = 0;
            c.refresh_token = None;
            store.save(&identity.account, &c, Instant::now()).unwrap();
        };
        needs_login();
        assert!(service.begin_episode(&identity).unwrap());
        assert!(!service.begin_episode(&identity).unwrap());
        service.login(&identity, Fake::opener, |_| {}).unwrap();
        assert!(!service.begin_episode(&identity).unwrap());
        needs_login();
        assert!(service.begin_episode(&identity).unwrap());
        let mut value = store
            .load(&identity.account, Instant::now())
            .unwrap()
            .unwrap();
        value.lifetime = Some(60);
        value.expires_at = 130;
        assert!(!value.refresh_due(100));
        assert!(value.refresh_due(101));
    }
}

#[test]
fn redirect_does_not_receive_credentials() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let target_url = format!("http://{}/stolen", target.local_addr().unwrap());
    let endpoint = format!("http://{}/token", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 8192];
        let _ = stream.read(&mut request).unwrap();
        write!(stream, "HTTP/1.1 307 Temporary Redirect\r\nLocation: {target_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    });
    let (fake, _root, store, service) = logged_in();
    let identity = fake.identity();
    let mut metadata: Metadata = serde_json::from_slice(
        &std::fs::read(service.root.join(format!("{}.json", identity.file_key))).unwrap(),
    )
    .unwrap();
    metadata.token_endpoint = endpoint;
    let value = store
        .load(&identity.account, Instant::now())
        .unwrap()
        .unwrap();
    assert_eq!(
        oauth::refresh(&identity, &metadata, &value, Duration::from_secs(1)).unwrap_err(),
        Error::Network
    );
    worker.join().unwrap();
    assert!(matches!(target.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
}

#[test]
fn discovery_fallback_and_mismatch_and_unrotated_refresh() {
    let fake = Fake::new();
    fake.state.lock().unwrap().fallback = true;
    let found = discovery::discover(&fake.identity()).unwrap();
    assert_eq!(found.metadata.scopes, ["read", "write"]);
    let state = fake.state.lock().unwrap();
    assert!(
        state
            .requests
            .contains(&"/.well-known/oauth-protected-resource".into())
    );
    assert!(
        state
            .requests
            .contains(&"/.well-known/openid-configuration".into())
    );
    drop(state);
    fake.state.lock().unwrap().mismatch = true;
    assert!(matches!(
        discovery::discover(&fake.identity()),
        Err(Error::Discovery)
    ));
    let (fake, _root, store, service) = logged_in();
    fake.state.lock().unwrap().omit_refresh = true;
    let identity = fake.identity();
    expire(store.as_ref(), &identity);
    service.headers(&identity).unwrap();
    assert_eq!(
        store
            .load(&identity.account, Instant::now())
            .unwrap()
            .unwrap()
            .refresh_token
            .as_deref(),
        Some("refresh-0")
    );
}

#[test]
fn explicit_logout_cleans_malformed_record_and_waits_for_refresh_lock() {
    let (fake, _root, store, service) = logged_in();
    let identity = fake.identity();
    let broken = Service::new(
        Arc::new(FaultStore {
            inner: store.clone(),
            fault: Fault::Malformed,
        }),
        service.root.clone(),
    );
    assert_eq!(helper::output(broken.headers(&identity)).0, 2);
    let file =
        std::fs::File::open(service.root.join(format!("{}.lock", identity.file_key))).unwrap();
    use std::os::fd::AsRawFd;
    // SAFETY: this test keeps the owned descriptor alive while locked.
    assert_eq!(
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let id = identity.clone();
    let worker = thread::spawn(move || broken.logout(&id));
    thread::sleep(Duration::from_millis(50));
    assert!(!worker.is_finished());
    assert!(
        store
            .load(&identity.account, Instant::now())
            .unwrap()
            .is_some()
    );
    drop(file);
    worker.join().unwrap().unwrap();
    assert!(
        store
            .load(&identity.account, Instant::now())
            .unwrap()
            .is_none()
    );
    assert_eq!(fake.state.lock().unwrap().revokes, 0);
}

#[test]
fn callback_accepts_large_browser_headers_without_growing_the_request_line() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        oauth::callback(
            listener,
            "expected",
            "https://issuer.example/",
            "/callback",
            Duration::from_secs(2),
        )
    });
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let request = format!(
        "GET /callback?state=expected&code=accepted HTTP/1.1\r\nHost: localhost\r\nCookie: {}\r\n\r\n",
        "x".repeat(32 * 1024)
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    assert_eq!(worker.join().unwrap().unwrap(), "accepted");
}

#[test]
fn invalid_oauth_secrets_are_rejected_before_saving() {
    for field in [
        "access_token",
        "refresh_token",
        "client_id",
        "client_secret",
    ] {
        for bad in ["", "bad\nvalue", "non-ascii-é", "bad\"quote"] {
            let fake = Fake::new();
            fake.state.lock().unwrap().invalid_secret = Some((field, bad.into()));
            let root = tempfile::tempdir().unwrap();
            let store = Arc::new(MemoryStore::default());
            let service = Service::new(store.clone(), root.path().join("auth"));
            assert_eq!(
                service.login(&fake.identity(), Fake::opener, |_| {}),
                Err(Error::Response),
                "field {field}"
            );
            assert!(
                store
                    .load(&fake.identity().account, Instant::now())
                    .unwrap()
                    .is_none()
            );
        }
    }
}
