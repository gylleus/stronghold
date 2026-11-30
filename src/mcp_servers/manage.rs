//! CLI-owned config edits. Requests and commands contain secrets: no Debug, serialization or logs.
use super::{ConfigPaths, Source, Transport};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Targets {
    Claude,
    Codex,
    #[default]
    Both,
}
impl Targets {
    pub fn sources(self) -> &'static [Source] {
        match self {
            Self::Claude => &[Source::Claude],
            Self::Codex => &[Source::Codex],
            Self::Both => &[Source::Claude, Source::Codex],
        }
    }
}

pub struct Add {
    pub name: String,
    pub transport: Transport,
    pub address: String,
    pub args: Vec<String>,
    /// Environment for stdio, headers for HTTP.
    pub values: BTreeMap<String, String>,
    pub targets: Targets,
    pub replace: bool,
}
pub enum Operation {
    Add(Add),
    Remove { name: String, targets: Targets },
}
impl Operation {
    pub fn name(&self) -> &str {
        match self {
            Self::Add(add) => &add.name,
            Self::Remove { name, .. } => name,
        }
    }
    fn targets(&self) -> Targets {
        match self {
            Self::Add(add) => add.targets,
            Self::Remove { targets, .. } => *targets,
        }
    }
    pub fn is_add(&self) -> bool {
        matches!(self, Self::Add(_))
    }
}

/// Parse arguments without a shell; JSON preserves empty arguments, spaces and literal metacharacters.
pub fn parse_args(text: &str) -> Result<Vec<String>, &'static str> {
    if text.trim().is_empty() {
        return Ok(vec![]);
    }
    let args: Vec<String> = serde_json::from_str(text).map_err(
        |_| "Arguments must be a JSON array of strings, e.g. [\"--flag\", \"two words\"].",
    )?;
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err("Arguments cannot contain NUL.");
    }
    Ok(args)
}
pub fn parse_values(
    rows: &[(String, String)],
    transport: Transport,
) -> Result<BTreeMap<String, String>, &'static str> {
    let mut values = BTreeMap::new();
    for (key, value) in rows {
        let key = key.trim();
        if key.is_empty() && value.is_empty() {
            continue;
        }
        let valid = if transport == Transport::Http {
            !key.is_empty()
                && key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
        } else {
            key.bytes()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
                && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        };
        if !valid {
            return Err("Enter a valid header or environment variable name.");
        }
        if value.contains(['\0', '\r', '\n']) {
            return Err("Values cannot contain NUL or line breaks.");
        }
        if values.keys().any(|old: &String| {
            if transport == Transport::Http {
                old.eq_ignore_ascii_case(key)
            } else {
                old == key
            }
        }) {
            return Err("Duplicate header or environment variable name.");
        }
        values.insert(key.into(), value.clone());
    }
    Ok(values)
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
impl Add {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_name(&self.name) {
            return Err(
                "Name must use letters, numbers, underscores or hyphens and cannot start with a hyphen (maximum 128 characters).",
            );
        }
        if self.address.trim().is_empty() || self.address.contains('\0') {
            return Err("Enter a URL or command.");
        }
        match self.transport {
            Transport::Http => {
                let u =
                    url::Url::parse(&self.address).map_err(|_| "Enter an HTTP or HTTPS URL.")?;
                if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
                    return Err("Enter an HTTP or HTTPS URL.");
                }
                if !u.username().is_empty()
                    || u.password().is_some()
                    || u.query().is_some()
                    || u.fragment().is_some()
                {
                    return Err(
                        "Use headers for credentials; URLs cannot include user info, queries or fragments.",
                    );
                }
                if !self.args.is_empty() {
                    return Err("HTTP servers do not take command arguments.");
                }
                if !self.values.is_empty() && self.targets.sources().contains(&Source::Codex) {
                    return Err(
                        "Codex mcp add does not support custom headers. Choose Claude or leave headers empty; no configs were changed.",
                    );
                }
            }
            Transport::Stdio => {
                if self.address.starts_with('-') || self.address.contains(['\r', '\n']) {
                    return Err("Enter an executable path or command name.");
                }
            }
            _ => return Err("Choose HTTP or stdio."),
        }
        if self.args.iter().any(|arg| arg.contains('\0')) {
            return Err("Arguments cannot contain NUL.");
        }
        parse_values(
            &self
                .values
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<Vec<_>>(),
            self.transport,
        )?;
        Ok(())
    }
}

pub struct CliCommand {
    pub source: Source,
    pub args: Vec<String>,
}
fn remove_command(source: Source, name: &str) -> CliCommand {
    let mut args = vec!["mcp".into(), "remove".into()];
    if source == Source::Claude {
        args.extend(["--scope".into(), "user".into()]);
    }
    // The separator also permits removal of legacy names beginning with a hyphen.
    args.extend(["--".into(), name.into()]);
    CliCommand { source, args }
}
fn add_command(source: Source, add: &Add) -> CliCommand {
    let mut args = vec!["mcp".into(), "add".into()];
    if source == Source::Claude {
        args.extend(["--scope".into(), "user".into()]);
    }
    // Claude's variadic --env/--header must follow the positionals, before the command separator.
    if add.transport == Transport::Http {
        if source == Source::Claude {
            args.extend([
                "--transport".into(),
                "http".into(),
                add.name.clone(),
                add.address.clone(),
            ]);
        } else {
            args.extend([add.name.clone(), "--url".into(), add.address.clone()]);
        }
        for (key, value) in &add.values {
            args.extend(["--header".into(), format!("{key}: {value}")]);
        }
    } else {
        args.push(add.name.clone());
        for (key, value) in &add.values {
            args.extend(["--env".into(), format!("{key}={value}")]);
        }
        args.extend(["--".into(), add.address.clone()]);
        args.extend(add.args.clone());
    }
    CliCommand { source, args }
}

/// Only fixed diagnostics and exit codes cross into UI. CLI output may echo arbitrary secrets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Success,
    Failed(Option<i32>),
    Unavailable,
    TimedOut,
}
impl Exit {
    fn message(&self) -> String {
        match self {
            Self::Success => "CLI succeeded".into(),
            Self::Failed(Some(code)) => {
                format!("CLI failed (exit {code}); output hidden to protect secrets")
            }
            Self::Failed(None) => "CLI terminated; output hidden to protect secrets".into(),
            Self::Unavailable => "CLI could not start; check installation and permissions".into(),
            Self::TimedOut => "CLI timed out; it may have changed the config".into(),
        }
    }
}
pub struct Outcome {
    pub source: Source,
    pub success: bool,
    pub message: String,
}
#[derive(Default)]
pub struct Report {
    pub error: Option<String>,
    pub outcomes: Vec<Outcome>,
}

fn read_servers(
    paths: &ConfigPaths,
    source: Source,
) -> Result<BTreeMap<String, Value>, &'static str> {
    let path = match source {
        Source::Claude => &paths.claude,
        Source::Codex => &paths.codex,
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(_) => return Err("Config could not be read; no changes made."),
    };
    let (value, key): (Value, _) = match source {
        Source::Claude => (
            serde_json::from_str(&text)
                .map_err(|_| "Claude config is invalid; no changes made.")?,
            "mcpServers",
        ),
        Source::Codex => (
            toml::from_str(&text).map_err(|_| "Codex config is invalid; no changes made.")?,
            "mcp_servers",
        ),
    };
    if !value.is_object() {
        return Err("Config is invalid; no changes made.");
    }
    match value.get(key) {
        None => Ok(BTreeMap::new()),
        Some(servers) => serde_json::from_value(servers.clone())
            .map_err(|_| "Server map is invalid; no changes made."),
    }
}
fn matches_add(value: &Value, add: &Add, source: Source) -> bool {
    let field = if add.transport == Transport::Http {
        if source == Source::Claude {
            "headers"
        } else {
            "http_headers"
        }
    } else {
        "env"
    };
    let values: BTreeMap<String, String> =
        serde_json::from_value(value.get(field).cloned().unwrap_or(serde_json::json!({})))
            .unwrap_or_default();
    values == add.values
        && if add.transport == Transport::Http {
            value["url"] == add.address && (source == Source::Codex || value["type"] == "http")
        } else {
            value["command"] == add.address
                && value.get("args").cloned().unwrap_or(serde_json::json!([]))
                    == serde_json::json!(add.args)
        }
}

/// Preflight both configs before writing either. Recheck immediately before each CLI invocation.
/// A concurrent editor can still race the CLIs; they own their locking and persistence semantics.
pub fn apply(
    paths: &ConfigPaths,
    operation: &Operation,
    mut run: impl FnMut(&CliCommand) -> Exit,
) -> Report {
    let mut report = Report::default();
    if let Operation::Add(add) = operation {
        if let Err(error) = add.validate() {
            report.error = Some(error.into());
            return report;
        }
        for source in [Source::Claude, Source::Codex] {
            match read_servers(paths, source) {
                Ok(servers) if servers.contains_key(&add.name) && !add.replace => {
                    report.error = Some("Name already exists. Select Replace existing server explicitly, or choose another name.".into());
                    return report;
                }
                Err(error) => {
                    report.error = Some(error.into());
                    return report;
                }
                _ => {}
            }
        }
    }
    for &source in operation.targets().sources() {
        let mut outcome = Outcome {
            source,
            success: false,
            message: String::new(),
        };
        let before = match read_servers(paths, source) {
            Ok(servers) => servers,
            Err(error) => {
                outcome.message = error.into();
                report.outcomes.push(outcome);
                continue;
            }
        };
        let exists = before.contains_key(operation.name());
        let exit = match operation {
            Operation::Add(add) => {
                if exists && !add.replace {
                    outcome.message = "Name appeared during this operation; not replaced.".into();
                    report.outcomes.push(outcome);
                    continue;
                }
                if exists && source == Source::Claude {
                    let removed = run(&remove_command(source, &add.name));
                    if removed != Exit::Success {
                        outcome.message = format!(
                            "Replacement stopped: {}. Refresh shows current state.",
                            removed.message()
                        );
                        report.outcomes.push(outcome);
                        continue;
                    }
                }
                run(&add_command(source, add))
            }
            Operation::Remove { name, .. } => {
                if !exists {
                    outcome.success = true;
                    outcome.message = "Already absent.".into();
                    report.outcomes.push(outcome);
                    continue;
                }
                run(&remove_command(source, name))
            }
        };
        let after = read_servers(paths, source);
        let verified = after.as_ref().is_ok_and(|servers| match operation {
            Operation::Add(add) => servers
                .get(&add.name)
                .is_some_and(|v| matches_add(v, add, source)),
            Operation::Remove { name, .. } => !servers.contains_key(name),
        });
        outcome.success = exit == Exit::Success && verified;
        let state = if verified {
            if operation.is_add() {
                "Requested server is saved."
            } else {
                "Server is absent."
            }
        } else if after
            .as_ref()
            .is_ok_and(|s| !s.contains_key(operation.name()))
        {
            "Server is absent; retry Add to restore it if replacement failed."
        } else {
            "Requested state could not be verified; inspect refreshed inventory."
        };
        outcome.message = format!("{}. {state}", exit.message());
        report.outcomes.push(outcome);
    }
    report
}

/// Direct argv, pinned user config paths, no shell and no CLI output retained.
pub fn run_cli(paths: &ConfigPaths, spec: &CliCommand) -> Exit {
    let mut command = Command::new(match spec.source {
        Source::Claude => "claude",
        Source::Codex => "codex",
    });
    command
        .args(&spec.args)
        .env("PATH", crate::login_path::path());
    let Some(home) = paths.claude.parent() else {
        return Exit::Unavailable;
    };
    let Some(codex_home) = paths.codex.parent() else {
        return Exit::Unavailable;
    };
    command
        .env("HOME", home)
        .env("CODEX_HOME", codex_home)
        .env_remove("CLAUDE_CONFIG_DIR")
        .current_dir(home);
    if spec.source == Source::Codex {
        // `mcp add` eagerly discovers OAuth and opens a browser. This config-only worker
        // defers discovery/login: proxy overrides apply only to this child, never its saved server.
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            command.env(key, "http://127.0.0.1:9");
        }
        command.env("NO_PROXY", "").env("no_proxy", "");
    }
    run_bounded(&mut command, Duration::from_secs(30))
}
fn run_bounded(command: &mut Command, timeout: Duration) -> Exit {
    use std::os::unix::process::CommandExt;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // No controlling terminal, including for any CLI prompts.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let Ok(mut child) = command.spawn() else {
        return Exit::Unavailable;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Exit::Success
                } else {
                    Exit::Failed(status.code())
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                unsafe {
                    libc::killpg(child.id() as i32, libc::SIGKILL);
                }
                let _ = child.wait();
                return Exit::TimedOut;
            }
        }
    }
}

#[cfg(test)]
mod tests;
