//! Live CLI configuration and bounded status probes. Connection material stays private.
mod config;
mod probe;
mod runtime;
mod sanitize;

pub use config::ConfigPaths;
pub use runtime::Runtime;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Claude,
    Codex,
}
impl Source {
    pub fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Stdio,
    Http,
    Sse,
    Unknown,
}
impl Transport {
    pub fn title(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "HTTP",
            Self::Sse => "SSE",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Unchecked,
    Checking,
    Connected,
    #[serde(rename = "oauth_required")]
    OAuthRequired,
    Failed,
    Disabled,
}

#[derive(Clone)]
pub enum LoginState {
    LoggedIn,
    NeedsLogin,
    InProgress,
    Error,
}

/// Called only on a worker with the private, unmodified configured URL. Never log either argument.
pub type AuthHeaders = std::sync::Arc<
    dyn Fn(&str, &str) -> Result<std::collections::BTreeMap<String, String>, AuthUnavailable>
        + Send
        + Sync,
>;
pub struct AuthUnavailable;

#[derive(Clone, Serialize)]
pub struct EndpointView {
    #[serde(skip)]
    pub canonical_url: Option<String>,
    #[serde(skip)]
    pub login: Option<LoginState>,
    pub source: Source,
    pub transport: Transport,
    pub status: Status,
    pub reason: Option<String>,
    pub tools_count: Option<usize>,
    pub last_checked_ms: Option<i64>,
    pub resource_metadata_hint: bool,
    #[serde(skip)]
    pub detail: String,
    #[serde(skip)]
    pub stderr_tail: String,
}
impl EndpointView {
    pub fn pill(&self) -> String {
        match self.status {
            Status::Unchecked => "Not checked".into(),
            Status::Checking => "Checking…".into(),
            Status::Connected => format!("Connected · {} tools", self.tools_count.unwrap_or(0)),
            Status::OAuthRequired => "OAuth required".into(),
            Status::Failed => format!(
                "Failed: {}",
                self.reason.as_deref().unwrap_or("probe failed")
            ),
            Status::Disabled => "Disabled".into(),
        }
    }
}

#[derive(Clone, Serialize)]
pub struct ServerView {
    pub name: String,
    pub presence: Vec<Source>,
    pub differs: bool,
    pub endpoints: Vec<EndpointView>,
}

#[derive(Clone, Default, Serialize)]
pub struct Snapshot {
    pub loading: bool,
    pub errors: Vec<String>,
    pub servers: Vec<ServerView>,
}

#[cfg(test)]
mod tests;
