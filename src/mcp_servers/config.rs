use super::{EndpointView, ServerView, Source, Status, Transport, sanitize};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone)]
pub struct ConfigPaths {
    pub claude: PathBuf,
    pub codex: PathBuf,
}
impl Default for ConfigPaths {
    fn default() -> Self {
        let home = directories::BaseDirs::new()
            .map(|d| d.home_dir().to_owned())
            .unwrap_or_default();
        Self {
            claude: home.join(".claude.json"),
            codex: home.join(".codex/config.toml"),
        }
    }
}

// These values must never acquire Debug or Serialize implementations.
#[derive(Clone, PartialEq)]
pub(super) struct Connection {
    pub transport: Transport,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: Option<String>,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub enabled: bool,
    pub invalid: Option<String>,
    pub auth_error: Option<super::AuthUnavailable>,
    pub secrets: Vec<String>,
}
impl Connection {
    pub fn detail(&self) -> String {
        let raw = if self.transport == Transport::Stdio {
            format!("{} · {} arguments hidden", self.command, self.args.len())
        } else {
            sanitize::url(&self.url)
        };
        sanitize::text(&raw, &self.secrets)
    }
    fn identity_differs(&self, other: &Self) -> bool {
        self.transport != other.transport
            || self.command != other.command
            || self.args != other.args
            || self.url != other.url
    }
}

pub(super) struct Entry {
    pub name: String,
    pub source: Source,
    pub connection: Connection,
}
pub(super) struct Inventory {
    pub entries: Vec<Entry>,
    pub errors: Vec<String>,
}
impl Inventory {
    pub fn views(&self) -> Vec<ServerView> {
        let mut rows: BTreeMap<String, ServerView> = BTreeMap::new();
        for entry in &self.entries {
            let c = &entry.connection;
            let row = rows
                .entry(entry.name.clone())
                .or_insert_with(|| ServerView {
                    name: entry.name.clone(),
                    presence: vec![],
                    differs: false,
                    endpoints: vec![],
                });
            row.presence.push(entry.source);
            row.differs |= self
                .entries
                .iter()
                .any(|other| other.name == entry.name && c.identity_differs(&other.connection));
            row.endpoints.push(EndpointView {
                canonical_url: (c.transport == Transport::Http && c.invalid.is_none())
                    .then(|| sanitize::oauth_identity(&c.url))
                    .flatten(),
                source: entry.source,
                transport: c.transport,
                status: if !c.enabled {
                    Status::Disabled
                } else if c.invalid.is_some() {
                    Status::Failed
                } else {
                    Status::Unchecked
                },
                reason: c.invalid.clone(),
                tools_count: None,
                last_checked_ms: None,
                resource_metadata_hint: false,
                detail: c.detail(),
                stderr_tail: String::new(),
            });
        }
        rows.into_values().collect()
    }
}

#[derive(Deserialize, Default)]
struct Claude {
    #[serde(default, rename = "mcpServers")]
    servers: BTreeMap<String, Value>,
}
#[derive(Deserialize, Default)]
struct Codex {
    #[serde(default, rename = "mcp_servers")]
    servers: BTreeMap<String, Value>,
}

pub(super) fn read(paths: &ConfigPaths) -> Inventory {
    let mut inventory = Inventory {
        entries: vec![],
        errors: vec![],
    };
    for (source, path) in [
        (Source::Claude, &paths.claude),
        (Source::Codex, &paths.codex),
    ] {
        let mut parsed = None;
        for attempt in 0..2 {
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    parsed = Some(BTreeMap::new());
                    break;
                }
                Err(_) => break,
            };
            parsed = match source {
                Source::Claude => serde_json::from_str::<Claude>(&text)
                    .ok()
                    .map(|v| v.servers),
                Source::Codex => toml::from_str::<Codex>(&text).ok().map(|v| v.servers),
            };
            if parsed.is_some() || source == Source::Codex || attempt == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        match parsed {
            Some(servers) => {
                for (name, value) in servers {
                    let connection = parse(value, source, &name);
                    inventory.entries.push(Entry {
                        name,
                        source,
                        connection,
                    });
                }
            }
            None => inventory.errors.push(format!(
                "{} config unavailable or invalid; refresh to retry",
                source.title()
            )),
        }
    }
    // A secret from either source must also be hidden if it appears in the other's diagnostics.
    let mut secrets: Vec<String> = inventory
        .entries
        .iter()
        .flat_map(|e| e.connection.secrets.clone())
        .collect();
    secrets.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    secrets.dedup();
    for entry in &mut inventory.entries {
        entry.connection.secrets = secrets.clone();
    }
    inventory
}

fn strings(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
        .collect()
}

fn expand(raw: &str, invalid: &mut Option<String>) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start + 2..].find('}') else {
            *invalid = Some("unresolved environment placeholder".into());
            return raw.into();
        };
        let expr = &rest[start + 2..start + 2 + end];
        let (name, fallback) = expr
            .split_once(":-")
            .map_or((expr, None), |(n, v)| (n, Some(v)));
        match std::env::var(name)
            .ok()
            .or_else(|| fallback.map(str::to_owned))
        {
            Some(v) => out.push_str(&v),
            None => {
                *invalid = Some("configured environment variable unavailable".into());
            }
        }
        rest = &rest[start + 3 + end..];
    }
    out.push_str(rest);
    out
}

fn parse(v: Value, source: Source, name: &str) -> Connection {
    let mut invalid = None;
    let valid_strings = |key: &str| {
        v.get(key).is_none_or(|value| {
            value
                .as_object()
                .is_some_and(|map| map.values().all(Value::is_string))
        })
    };
    if !v.is_object()
        || ["command", "url", "cwd", "type", "bearer_token_env_var"]
            .iter()
            .any(|key| v.get(key).is_some_and(|x| !x.is_string()))
        || v.get("args")
            .is_some_and(|x| !x.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
        || v.get("enabled").is_some_and(|x| !x.is_boolean())
        || ["env", "headers", "http_headers", "env_http_headers"]
            .iter()
            .any(|key| !valid_strings(key))
    {
        invalid = Some("invalid server definition".into());
    }
    let transport = match v["type"].as_str() {
        Some("http") => Transport::Http,
        Some("sse") => Transport::Sse,
        Some("stdio") => Transport::Stdio,
        None if source == Source::Codex && v["url"].is_string() => Transport::Http,
        None => Transport::Stdio,
        _ => Transport::Unknown,
    };
    let resolve = |raw: &str, invalid: &mut Option<String>| {
        if source == Source::Claude {
            expand(raw, invalid)
        } else {
            raw.to_owned()
        }
    };
    let mut field = |key: &str| resolve(v[key].as_str().unwrap_or(""), &mut invalid);
    let command = field("command");
    let url = field("url");
    let cwd = v["cwd"].as_str().map(|s| resolve(s, &mut invalid));
    let args: Vec<_> = v["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| resolve(s, &mut invalid))
        .collect();
    let mut env: BTreeMap<_, _> = strings(&v["env"])
        .into_iter()
        .map(|(k, v)| (k, resolve(&v, &mut invalid)))
        .collect();
    for item in v["env_vars"].as_array().into_iter().flatten() {
        let name = item
            .as_str()
            .or_else(|| item["name"].as_str())
            .unwrap_or("");
        if item["source"] == "remote" {
            invalid = Some("remote environment is not supported".into());
        }
        if let Ok(value) = std::env::var(name) {
            env.entry(name.into()).or_insert(value);
        }
    }
    let header_key = if source == Source::Claude {
        "headers"
    } else {
        "http_headers"
    };
    let mut headers: BTreeMap<_, _> = strings(&v[header_key])
        .into_iter()
        .map(|(k, v)| (k, resolve(&v, &mut invalid)))
        .collect();
    for (key, name) in strings(&v["env_http_headers"]) {
        match std::env::var(name) {
            Ok(v) => {
                headers.insert(key, v);
            }
            Err(_) => invalid = Some("configured environment variable unavailable".into()),
        }
    }
    if let Some(name) = v["bearer_token_env_var"].as_str() {
        match std::env::var(name) {
            Ok(v) => {
                headers.insert("Authorization".into(), format!("Bearer {v}"));
            }
            Err(_) => invalid = Some("configured environment variable unavailable".into()),
        }
    }
    let mut owned_helper = false;
    if v.get("headersHelper").is_some() || v.get("http_headers_helper").is_some() {
        let (key, foreign_key) = match source {
            Source::Claude => ("headersHelper", "http_headers_helper"),
            Source::Codex => ("http_headers_helper", "headersHelper"),
        };
        owned_helper = v.get(foreign_key).is_none()
            && v[key].as_str().is_some_and(|command| {
                [true, false].into_iter().any(|explicit_url| {
                    (explicit_url || source == Source::Claude)
                        && crate::mcp_auth::header_helper_command(name, &url, explicit_url)
                            .is_ok_and(|expected| command == expected)
                })
            });
        if !owned_helper {
            invalid = Some("header helper is not probed".into());
        }
    }
    if v["environment_id"].as_str().is_some_and(|s| s != "local") {
        invalid = Some("remote environment is not supported".into());
    }
    if transport == Transport::Sse {
        invalid = Some("legacy SSE transport is not probed".into());
    }
    if transport == Transport::Unknown
        || (transport == Transport::Stdio && command.is_empty())
        || (transport == Transport::Http && url.is_empty())
    {
        invalid = Some("invalid server definition".into());
    }
    let mut secrets: Vec<String> = env.values().chain(headers.values()).cloned().collect();
    for (index, arg) in args.iter().enumerate() {
        let previous = index
            .checked_sub(1)
            .map(|i| args[i].to_ascii_lowercase())
            .unwrap_or_default();
        let credential_flag = [
            "token",
            "secret",
            "password",
            "api-key",
            "api_key",
            "authorization",
            "credential",
            "dsn",
            "connection",
            "header",
        ]
        .iter()
        .any(|key| previous.contains(key));
        let opaque = arg.len() >= 24
            && arg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            && arg.chars().any(|c| c.is_ascii_digit());
        if credential_flag || opaque {
            secrets.push(arg.clone());
        }
        if let Some((_, value)) = arg.split_once('=') {
            secrets.push(value.into());
        }
    }
    for header in headers.values() {
        if let Some(token) = header.strip_prefix("Bearer ") {
            secrets.push(token.into());
        }
    }
    for value in std::iter::once(&url)
        .chain(args.iter())
        .chain(env.values())
        .chain(headers.values())
        .map(String::as_str)
        .chain(
            args.iter()
                .filter_map(|arg| arg.split_once('=').map(|(_, value)| value)),
        )
    {
        if let Ok(u) = url::Url::parse(value) {
            if !u.username().is_empty() {
                secrets.push(u.username().into());
            }
            if let Some(p) = u.password() {
                secrets.push(p.into());
                secrets.push(
                    percent_encoding::percent_decode_str(p)
                        .decode_utf8_lossy()
                        .into_owned(),
                );
            }
            secrets.extend(u.query_pairs().map(|(_, v)| v.into_owned()));
            if let Some(f) = u.fragment() {
                secrets.push(f.into());
            }
        }
    }
    Connection {
        transport,
        command,
        args,
        env,
        cwd,
        url,
        headers,
        enabled: v["enabled"] != false,
        invalid,
        auth_error: owned_helper.then_some(super::AuthUnavailable::NeedsLogin),
        secrets,
    }
}
