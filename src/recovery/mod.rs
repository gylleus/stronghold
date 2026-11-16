//! Same-session recovery after an Orca runtime change. Detection never launches anything.

pub mod api;
pub mod live;
pub mod plan;
mod processes;
pub mod store;
#[cfg(test)]
mod tests;
pub mod tracker;

use crate::graveyard::DeathCertificate;
use crate::model::NodeState;
use serde::{Deserialize, Serialize};

pub const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentitySource {
    Hook,
    Locator,
    Sleeping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    pub path: Option<String>,
    pub cwd: Option<String>,
    pub source: IdentitySource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    #[serde(flatten)]
    pub dwarf: DeathCertificate,
    pub runtime_id: String,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub identity: Option<Identity>,
    pub identity_problem: Option<String>,
    pub incarnation: Option<String>,
    pub pty: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub parked: bool,
    pub state: NodeState,
    #[serde(default)]
    pub lost_in_runtime: Option<String>,
    #[serde(default)]
    pub restart_at_ms: Option<i64>,
}

impl Row {
    pub fn handle(&self) -> &str {
        self.dwarf.handle.as_deref().unwrap_or_default()
    }
    pub fn session(&self) -> Option<&str> {
        self.identity.as_ref().map(|i| i.id.as_str())
    }
    pub fn path(&self) -> &str {
        self.dwarf.worktree.as_deref().unwrap_or_default()
    }
    pub fn id(&self) -> String {
        format!("{}:{}", self.runtime_id, self.dwarf.node_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Restart {
    Reboot,
    OrcaRestart,
}
impl Restart {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Reboot => "reboot",
            Self::OrcaRestart => "Orca restart",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    /// Never retried without explicit ids and retry=true.
    Attempted,
    Raised,
    Dismissed,
    Released,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fallen {
    pub id: String,
    pub restart_id: String,
    /// Boot time for a reboot, detection time for an Orca restart.
    pub at_ms: i64,
    pub cause: Restart,
    pub row: Row,
    pub status: Status,
    pub attempts: u32,
    pub raised_as: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub held_since: Option<i64>,
    #[serde(default)]
    pub held_reason: Option<String>,
    #[serde(default)]
    pub settled_at_ms: Option<i64>,
}
