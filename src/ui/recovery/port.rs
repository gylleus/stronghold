//! Recovery calls made off the UI thread.

use std::collections::BTreeMap;

use crate::{control::ControlError, graveyard::DeathCertificate, model::NodeState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    Reboot,
    OrcaRestart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pending,
    Attempted,
    Raised,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub dwarf: DeathCertificate,
    pub parked: bool,
    pub state: NodeState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fallen {
    pub id: String,
    pub restart_id: String,
    pub at_ms: i64,
    pub cause: Restart,
    pub row: Row,
    pub status: Status,
    pub attempts: u32,
    pub raised_as: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Free,
    Retry,
    Busy { who: Vec<String> },
    WorktreeMissing,
    SessionMissing,
    Blocked { reason: String },
}

impl Step {
    pub fn ready(&self) -> bool {
        matches!(self, Self::Free | Self::Retry)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub held: bool,
    pub fallen: Fallen,
    pub step: Step,
    pub launch: Option<String>,
    pub prompt: String,
    pub ghost_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub rows: Vec<Item>,
    pub plan_digest: String,
    pub duplicates: BTreeMap<String, Vec<String>>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Launching,
    Raised,
    Failed,
    NotStarted,
    Blocked,
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub id: String,
    pub phase: Phase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub ids: Vec<String>,
    pub retry: bool,
}

#[derive(Debug, Clone)]
pub struct FallenReply {
    pub groups: BTreeMap<String, Vec<String>>,
    pub plan: Plan,
}

#[derive(Debug, Clone)]
pub struct DismissReply {
    pub dismissed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    PlanChanged,
    BeingRaised,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutcomeStatus {
    Raised,
    Attempted,
    Blocked,
    NotStarted,
}

#[derive(Debug, Clone)]
pub struct RowOutcome {
    pub id: String,
    pub status: OutcomeStatus,
    pub raised_as: Option<String>,
    pub error: Option<String>,
    pub result: Option<serde_json::Value>,
    pub step: Option<Step>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub enum RaiseReply {
    Completed {
        dry_run: bool,
        results: Vec<RowOutcome>,
    },
    Refused {
        reason: Refusal,
        plan: Option<Box<Plan>>,
    },
}

pub trait RecoveryPort: Send + Sync {
    fn fallen(&self) -> Result<FallenReply, ControlError>;
    fn plan(&self, selection: &Selection) -> Result<Plan, ControlError>;
    fn raise(
        &self,
        selection: &Selection,
        digest: &str,
        progress: &dyn Fn(Progress),
    ) -> Result<RaiseReply, ControlError>;
    fn dismiss(&self, ids: &[String]) -> Result<DismissReply, ControlError>;
}
