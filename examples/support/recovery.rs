//! Synthetic recovery backend for headless tests and evidence.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::Duration;

use super::app::{control::ControlError, model::NodeState, ui::recovery::port::*};
use crossbeam_channel::Receiver;
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Persisted,
    Fallen,
    Plan(Selection),
    Raise(Selection, String),
    Dismiss(Vec<String>),
}

pub struct State {
    pub plan: Plan,
    pub calls: Vec<Call>,
    pub revision: u32,
    pub retry_eligible: BTreeSet<String>,
    pub refusal: Option<Refusal>,
    pub fail_raise: bool,
    pub panic_raise: bool,
    pub malformed_plan: bool,
    pub empty_digest: bool,
    pub outcomes: BTreeMap<String, OutcomeStatus>,
}

pub struct Fake {
    pub state: Mutex<State>,
    pub list_hold: Mutex<Option<Receiver<()>>>,
    pub plan_hold: Mutex<Option<Receiver<()>>>,
    pub raise_hold: Mutex<Option<Receiver<()>>>,
}

pub const WORKER: &str = "a-worker";
pub const COORDINATOR: &str = "b-coordinator";
pub const PARKED: &str = "c-parked";
pub const ENVOY: &str = "d-envoy";
pub const MISSING: &str = "e-missing";
pub const BUSY: &str = "f-busy";
pub const GROUP: &str = "restart-demo";

impl Fake {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State {
                plan: mixed(),
                calls: Vec::new(),
                revision: 1,
                retry_eligible: BTreeSet::new(),
                refusal: None,
                fail_raise: false,
                panic_raise: false,
                malformed_plan: false,
                empty_digest: false,
                outcomes: BTreeMap::new(),
            }),
            list_hold: Mutex::new(None),
            plan_hold: Mutex::new(None),
            raise_hold: Mutex::new(None),
        }
    }
}

impl RecoveryPort for Fake {
    fn persisted(&self) -> Result<Vec<Fallen>, ControlError> {
        let mut s = self.state.lock().unwrap();
        s.calls.push(Call::Persisted);
        Ok(s.plan.rows.iter().map(|i| i.fallen.clone()).collect())
    }

    fn fallen(&self) -> Result<FallenReply, ControlError> {
        let reply = {
            let mut s = self.state.lock().unwrap();
            s.calls.push(Call::Fallen);
            Ok(FallenReply {
                groups: BTreeMap::from([(
                    GROUP.into(),
                    s.plan.rows.iter().map(|i| i.fallen.id.clone()).collect(),
                )]),
                plan: s.plan.clone(),
            })
        };
        if let Some(held) = self.list_hold.lock().unwrap().clone() {
            held.recv_timeout(Duration::from_secs(30)).unwrap();
        }
        reply
    }

    fn plan(&self, selection: &Selection) -> Result<Plan, ControlError> {
        self.state
            .lock()
            .unwrap()
            .calls
            .push(Call::Plan(selection.clone()));
        let held = self.plan_hold.lock().unwrap().clone();
        if let Some(held) = held {
            held.recv_timeout(Duration::from_secs(30)).unwrap();
        }
        let s = self.state.lock().unwrap();
        let mut plan = s.plan.clone();
        plan.rows.retain(|i| selection.ids.contains(&i.fallen.id));
        for row in &mut plan.rows {
            if row.fallen.status == Status::Attempted {
                row.step = if selection.retry && s.retry_eligible.contains(&row.fallen.id) {
                    Step::Retry
                } else {
                    Step::Blocked {
                        reason: "previous attempt is not safe to repeat".into(),
                    }
                };
            }
        }
        plan.plan_digest = format!(
            "digest:{}:{}:{}",
            s.revision,
            selection.retry,
            selection.ids.join(",")
        );
        if s.malformed_plan {
            plan.rows.pop();
        }
        if s.empty_digest {
            plan.plan_digest.clear();
        }
        Ok(plan)
    }

    fn raise(
        &self,
        selection: &Selection,
        digest: &str,
        progress: &dyn Fn(Progress),
    ) -> Result<RaiseReply, ControlError> {
        let (refusal, fail, panics) = {
            let mut s = self.state.lock().unwrap();
            s.calls.push(Call::Raise(selection.clone(), digest.into()));
            (s.refusal.take(), s.fail_raise, s.panic_raise)
        };
        if let Some(reason) = refusal {
            return Ok(RaiseReply::Refused { reason, plan: None });
        }
        for id in &selection.ids {
            progress(Progress {
                id: id.clone(),
                phase: Phase::Waiting,
            });
        }
        let held = self.raise_hold.lock().unwrap().clone();
        if held.is_some() || fail || panics {
            for (n, id) in selection.ids.iter().enumerate() {
                if let Some(row) = self
                    .state
                    .lock()
                    .unwrap()
                    .plan
                    .rows
                    .iter_mut()
                    .find(|i| i.fallen.id == *id)
                {
                    row.fallen.status = if n == 0 {
                        Status::Raised
                    } else {
                        Status::Attempted
                    };
                    row.fallen.raised_as = (n == 0).then(|| format!("term-{id}"));
                }
                progress(Progress {
                    id: id.clone(),
                    phase: if n == 0 {
                        Phase::Raised
                    } else {
                        Phase::Launching
                    },
                });
            }
        }
        if let Some(held) = held {
            held.recv_timeout(Duration::from_secs(30)).unwrap();
        }
        assert!(!panics, "synthetic recovery panic");
        if fail {
            return Err(ControlError::failed("synthetic partial failure"));
        }
        let mut s = self.state.lock().unwrap();
        let results = selection
            .ids
            .iter()
            .map(|id| {
                let status = s.outcomes.get(id).copied().unwrap_or(OutcomeStatus::Raised);
                let raised_as = (status == OutcomeStatus::Raised).then(|| format!("term-{id}"));
                if let Some(row) = s.plan.rows.iter_mut().find(|i| i.fallen.id == *id) {
                    row.fallen.status = match status {
                        OutcomeStatus::Raised => Status::Raised,
                        OutcomeStatus::Attempted => Status::Attempted,
                        OutcomeStatus::Blocked | OutcomeStatus::NotStarted => Status::Pending,
                    };
                    row.fallen.raised_as = raised_as.clone();
                    if status == OutcomeStatus::Attempted {
                        row.fallen.error = Some("launch failed".into());
                    }
                }
                RowOutcome {
                    id: id.clone(),
                    status,
                    raised_as,
                    error: (status == OutcomeStatus::Attempted).then(|| "launch failed".into()),
                    result: None,
                    reason: None,
                    step: None,
                }
            })
            .collect();
        Ok(RaiseReply::Completed {
            dry_run: false,
            results,
        })
    }

    fn dismiss(&self, ids: &[String]) -> Result<DismissReply, ControlError> {
        let mut s = self.state.lock().unwrap();
        s.calls.push(Call::Dismiss(ids.to_vec()));
        for row in &mut s.plan.rows {
            if ids.contains(&row.fallen.id) {
                row.fallen.status = if row.held {
                    Status::Released
                } else {
                    Status::Dismissed
                };
            }
        }
        Ok(DismissReply {
            dismissed: ids.to_vec(),
        })
    }
}

pub fn mixed() -> Plan {
    let rows = [
        (WORKER, "Sir Forge", "forge-fix", "Worker", "claude", Step::Free),
        (COORDINATOR, "Lady Copper", "cart-coordinator", "Coordinator", "codex", Step::Free),
        (PARKED, "Sir Moss", "parked-docs", "Terminal", "claude", Step::Free),
        (ENVOY, "The Envoy", "envoy", "Envoy", "claude", Step::Blocked { reason: "dedicated restricted launch required; start the Envoy from Stronghold".into() }),
        (MISSING, "Sir Flint", "missing-session", "Terminal", "codex", Step::SessionMissing),
        (BUSY, "Lady Ash", "busy-worktree", "Terminal", "claude", Step::Busy { who: vec!["term-other".into()] }),
    ].into_iter().map(|(id, name, label, kind, agent, step)| {
        let dwarf = serde_json::from_value(json!({
            "node_id": format!("term:old-{id}"), "label": label, "name": name,
            "kind": kind, "agent": agent, "repo": "demo-app", "orca_worktree_id": "wt-synthetic", "worktree": format!("/tmp/demo-app/{label}"),
            "cause": "unknown", "died_at_ms": 1794827040000_i64,
        })).unwrap();
        let idle = id == PARKED;
        let prompt = if idle { String::new() } else { "Your computer restarted. This is your same session. Re-check git status and background processes before carrying on.".into() };
        Item {
            held: false,
            warnings: Vec::new(),
            fallen: Fallen { id: id.into(), restart_id: GROUP.into(), at_ms: 1794827040000,
                cause: Restart::Reboot, row: Row { dwarf, runtime_id: "runtime-old".into(), first_seen_ms: 1794827000000,
                last_seen_ms: 1794827030000, identity: Some(super::app::recovery::Identity { id: format!("synthetic-full-session-{id}"), path: None,
                    cwd: Some(format!("/tmp/demo-app/{label}")), source: super::app::recovery::IdentitySource::Hook }), identity_problem: None,
                incarnation: None, pty: None, model: None, effort: None,
                lost_in_runtime: Some("runtime-new".into()), restart_at_ms: Some(1794827040000),
                parked: idle, state: if idle { NodeState::Idle } else { NodeState::Working } },
                status: Status::Pending, attempts: 0, raised_as: None, error: None, held_since: None, held_reason: None, settled_at_ms: None },
            launch: step.ready().then(|| format!("{} synthetic-full-session-{id} '{prompt}'", if agent == "claude" { "claude --dangerously-skip-permissions --resume" } else { "codex --dangerously-bypass-approvals-and-sandbox resume" })),
            step, prompt, ghost_id: (id == MISSING).then(|| "codex:synthetic-ghost".into()),
        }
    }).collect();
    Plan {
        rows,
        plan_digest: "listing".into(),
        duplicates: BTreeMap::new(),
        warnings: Vec::new(),
    }
}

pub fn live_node(handle: &str, label: &str) -> super::app::model::Node {
    use super::app::{
        model::{Node, NodeId, NodeKind},
        orca::AgentIdentity,
    };
    Node {
        id: NodeId::terminal(handle),
        kind: NodeKind::Terminal,
        label: label.into(),
        terminal_handle: Some(handle.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: Some(AgentIdentity::Claude),
        worktree_path: Some(format!("/tmp/demo-hold/{handle}")),
        branch: None,
        last_output_ms: None,
        preview: None,
        state: NodeState::Working,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
        status_summary: None,
        mission: None,
    }
}

pub fn launch() -> super::app::recovery::api::Launch {
    let item = mixed().rows.remove(0);
    let request = super::app::recovery::plan::request(&item).unwrap();
    super::app::recovery::api::Launch {
        plan: super::app::spawn::SpawnPlan {
            request,
            steps: Vec::new(),
            initial: Default::default(),
        },
        guard: super::app::recovery::plan::Guard {
            dir: std::path::PathBuf::from("/tmp/synthetic-recovery-unused"),
            item,
            deadline: std::time::Instant::now() + Duration::from_secs(300),
            attempt: 1,
        },
    }
}
