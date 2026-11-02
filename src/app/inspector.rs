//! Inspector scheduling, dossier inputs and quiet pass reporting.

use super::{StrongholdApp, now_ms, repaint_once};
use crate::{
    agent_reports::Store,
    control::{ControlError, ErrorCode},
    inspector::{
        Agent, Corrections, FixRequest,
        candidates::{Candidate, eligible},
        corrections::Stores,
        report::Watch,
        session::Session,
    },
    schedule::{Run, Schedule},
};
use eframe::egui;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

pub struct AppInspector {
    pub session: Session,
    reports: Watch,
    schedule: Schedule,
    root: PathBuf,
    last_tick: Instant,
    started: Instant,
    undo: Option<mpsc::Receiver<Result<Value, String>>>,
}
impl AppInspector {
    pub fn new(data: &Path) -> Self {
        let root = data.join("inspector");
        Self {
            session: Session::new(data),
            reports: Watch::new(root.clone()),
            schedule: Schedule::default(),
            root,
            last_tick: Instant::now(),
            started: Instant::now(),
            undo: None,
        }
    }
}

impl StrongholdApp {
    pub(super) fn control_run_inspector(
        &mut self,
        ctx: &egui::Context,
    ) -> Result<Value, ControlError> {
        let settings = self.whip_window.inspector().clone();
        let clan = self
            .data
            .clone()
            .ok_or_else(|| failed("Clan data not ready"))?;
        self.inspector
            .session
            .start(
                &settings,
                self.inspector_candidates(),
                clan,
                repaint_once(ctx),
            )
            .map_err(failed)?;
        Ok(json!({"outcome":"starting", "mode":settings.mode}))
    }

    fn inspector_candidates(&self) -> Vec<Candidate> {
        let Some(snapshot) = &self.snapshot else {
            return vec![];
        };

        snapshot
            .nodes
            .iter()
            .filter(|n| eligible(n))
            .map(|node| {
                let handle = node.terminal_handle.as_deref().unwrap();
                let reviews = self
                    .review
                    .entries()
                    .filter(|e| {
                        self.review_agent(&e.origin)
                            .is_some_and(|a| a.id == node.id)
                    })
                    .map(|e| serde_json::to_value(e).expect("review entry"))
                    .collect();
                let reports = self
                    .attention
                    .ordered_entries()
                    .iter()
                    .filter_map(|e| e.report.as_ref())
                    .filter(|r| {
                        r.node_id == node.id.as_str()
                            || r.origin.terminal_handle.as_deref() == Some(handle)
                    })
                    .map(|r| serde_json::to_value(r).expect("report"))
                    .collect();
                let ready = self.clan.pr_ready().contains(&node.id);
                let room = dossier_room(
                    node.kind,
                    node.state,
                    ready,
                    node.id.as_str(),
                    self.attention.ordered_entries(),
                );
                Candidate {
                    id: node.id.to_string(),
                    handle: handle.into(),
                    label: node.label.clone(),
                    state: format!("{:?}", node.state),
                    room,
                    branch: node.branch.clone(),
                    head_sha: None,
                    worktree: node.worktree_path.clone(),
                    reviews,
                    reports,
                    ask: self.asks.get(handle).map(|a| a.question.clone()),
                    screen: vec![],
                    prs: vec![],
                    git_refs: vec![],
                    pr_errors: vec![],
                    transcript: self
                        .claude_data
                        .as_ref()
                        .and_then(|c| c.conversation_path(handle))
                        .map(Path::to_owned),
                }
            })
            .collect()
    }

    pub(super) fn poll_inspector(&mut self, ctx: &egui::Context) {
        self.inspector.session.poll();
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.inspector_enabled = self.whip_window.inspector().enabled;
        }
        if let Some(result) = self.inspector.undo.as_ref().and_then(|r| r.try_recv().ok()) {
            self.inspector.undo = None;
            self.inspector.session.error = result.err();
        }
        if let Some(id) = self.whip_window.inspector_undo.take() {
            let (tx, rx) = mpsc::channel();
            let wake = repaint_once(ctx);
            std::thread::spawn(move || {
                use crate::mcp::Control;
                let mut control = crate::mcp::SocketControl::new(crate::control::socket_path());
                let result = control
                    .call("inspector_undo", json!({"correction_id":id}))
                    .map_err(|e| e.to_string());
                let _ = tx.send(result);
                wake();
            });
            self.inspector.undo = Some(rx);
        }
        let manual = std::mem::take(&mut self.whip_window.inspect_now);
        if !manual && self.inspector.last_tick.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.inspector.last_tick = Instant::now();
        self.inspector.session.reload();
        let root = &self.inspector.root;
        let target = self.inspector.session.saved.as_ref().and_then(|saved| {
            let live = self.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.nodes.iter().any(|n| {
                    n.kind == crate::model::NodeKind::Inspector
                        && n.live
                        && n.released_at_ms.is_none()
                        && n.state != crate::model::NodeState::Done
                        && n.terminal_handle == saved.handle
                        && saved.handle.is_some()
                })
            });
            crate::inspector::mcp::current_target(root, saved, live)
        });
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.inspector_target = target;
        }
        let text = std::fs::read_to_string(root.join("corrections.jsonl")).unwrap_or_default();
        // Undo appends a newer version of a correction; show the latest version once.
        let mut corrections = std::collections::BTreeMap::new();
        for row in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            if let Some(id) = row["id"].as_str() {
                corrections.insert(id.to_owned(), row);
            }
        }
        let mut corrections: Vec<_> = corrections.into_values().collect();
        corrections.sort_by_key(|c| std::cmp::Reverse(c["at_ms"].as_i64().unwrap_or(0)));
        corrections.truncate(100);
        self.whip_window.inspector_corrections = corrections;
        self.whip_window.inspector_status =
            self.inspector.session.error.clone().unwrap_or_else(|| {
                if self.inspector.session.busy() {
                    "Inspecting…".into()
                } else {
                    "Ready".into()
                }
            });
        self.whip_window.inspector_busy = self.inspector.session.busy();
        match self.inspector.reports.poll() {
            Ok(reports) => {
                for report in reports {
                    for warning in &report.warnings {
                        self.raise(crate::notify::Incoming::new(
                            crate::notify::Source::Inspector,
                            crate::notify::Severity::Warn,
                            "Inspector: dead coordinator",
                            warning,
                        ));
                    }
                    if report.applied == 0 {
                        continue;
                    }
                    self.raise(crate::notify::Incoming::new(
                        crate::notify::Source::Inspector,
                        crate::notify::Severity::Info,
                        "Inspector pass",
                        &report.summary,
                    ));
                }
            }
            Err(e) => self.inspector.session.error = Some(e.to_string()),
        }
        if !manual && self.inspector.started.elapsed() < Duration::from_secs(120) {
            return;
        }
        let settings = self.whip_window.inspector().clone();
        let last = Run::load_last(&self.inspector.root.join("runs.jsonl")).map(|r| r.at_ms);
        if self.inspector.schedule.claim(
            settings.period_ms(),
            now_ms(),
            last,
            self.inspector.session.busy(),
            manual,
        ) {
            let Some(clan) = self.data.clone() else {
                return;
            };
            let candidates = self.inspector_candidates();
            if let Err(e) =
                self.inspector
                    .session
                    .start(&settings, candidates, clan, repaint_once(ctx))
            {
                self.inspector.session.error = Some(e.to_string());
            }
        }
    }
}

fn dossier_room(
    kind: crate::model::NodeKind,
    state: crate::model::NodeState,
    ready: bool,
    id: &str,
    entries: &[crate::attention::Entry],
) -> String {
    if entries.iter().any(|e| e.is_slot() && e.node_id == id)
        && state != crate::model::NodeState::NeedsInput
    {
        "Audience (Karl's slot)".into()
    } else {
        format!("{:?}", crate::ui::farm::layout::home(kind, state, ready))
    }
}

fn failed(error: impl std::fmt::Display) -> ControlError {
    ControlError::new(ErrorCode::Failed, error.to_string())
}

pub(super) fn restored_asks() -> crate::ask::Asks {
    let mut asks = crate::ask::Asks::new();
    let path = Corrections::default_path();
    if path.exists() {
        match Corrections::open(&path) {
            Ok(journal) => journal.restore_ask_suppressions(&mut asks),
            Err(error) => log::warn!("restoring Inspector asks: {error}"),
        }
    }
    asks
}

impl StrongholdApp {
    pub(super) fn control_inspector_fix(
        &mut self,
        request: FixRequest,
    ) -> Result<Value, ControlError> {
        let node = self.control_node(&request.agent)?.clone();
        Agent::from_node(&node)
            .map_err(|e| ControlError::new(ErrorCode::Refused, e.to_string()))?;
        let inferred_ask = self
            .claude_data
            .as_ref()
            .and_then(|data| data.turn(node.terminal_handle.as_deref()?))
            .and_then(|turn| turn.question.as_ref())
            .map(|q| crate::ask::PendingAsk {
                question: q.text.clone(),
                at_ms: q.at_ms,
            });
        let now = now_ms();
        let correction = {
            let mut journal = Corrections::open(&Corrections::default_path()).map_err(failed)?;
            let mut reports =
                Store::open(&crate::claude::hook::data_dir().join(crate::agent_reports::FILE))
                    .map_err(failed)?;
            let mut stores = Stores {
                review: &mut self.review.queue,
                review_path: self.review.path.as_deref(),
                reports: &mut reports,
                asks: &mut self.asks,
                inferred_ask,
            };
            journal
                .apply(&node, request, &mut stores, now)
                .map_err(failed)?
        };
        if correction.applied {
            self.overlays_changed = true;
        }
        serde_json::to_value(correction).map_err(failed)
    }

    pub(super) fn control_inspector_undo(&mut self, id: &str) -> Result<Value, ControlError> {
        let correction = {
            let mut journal = Corrections::open(&Corrections::default_path()).map_err(failed)?;
            let correction = journal
                .get(id)
                .ok_or_else(|| ControlError::not_found("correction not found"))?;
            match self.control_node(&correction.agent.terminal_handle) {
                Ok(node) => {
                    Agent::from_node(node)
                        .map_err(|e| ControlError::new(ErrorCode::Refused, e.to_string()))?;
                }
                Err(error) if error.code == ErrorCode::NotFound => {}
                Err(error) => return Err(error),
            }
            let inferred_ask = self
                .claude_data
                .as_ref()
                .and_then(|data| data.turn(&correction.agent.terminal_handle))
                .and_then(|turn| turn.question.as_ref())
                .map(|q| crate::ask::PendingAsk {
                    question: q.text.clone(),
                    at_ms: q.at_ms,
                });
            let mut reports =
                Store::open(&crate::claude::hook::data_dir().join(crate::agent_reports::FILE))
                    .map_err(failed)?;
            journal
                .undo(
                    id,
                    &mut Stores {
                        review: &mut self.review.queue,
                        review_path: self.review.path.as_deref(),
                        reports: &mut reports,
                        asks: &mut self.asks,
                        inferred_ask,
                    },
                    now_ms(),
                )
                .map_err(failed)?
        };
        self.overlays_changed = true;
        serde_json::to_value(correction).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NodeKind, NodeState};
    #[test]
    fn dossier_room_only_calls_a_saved_slot_audience() {
        let mut entry = crate::attention::Entry {
            node_id: "a".into(),
            handle: "a".into(),
            label: "A".into(),
            slot: 0,
            queued_at_ms: 1,
            report: None,
        };
        assert_eq!(
            dossier_room(
                NodeKind::Terminal,
                NodeState::Working,
                true,
                "a",
                &[entry.clone()]
            ),
            "Storage"
        );
        entry.slot = 2;
        assert_eq!(
            dossier_room(
                NodeKind::Terminal,
                NodeState::Working,
                true,
                "a",
                &[entry.clone()]
            ),
            "Audience (Karl's slot)"
        );
        assert_eq!(
            dossier_room(
                NodeKind::Terminal,
                NodeState::NeedsInput,
                true,
                "a",
                &[entry]
            ),
            "Landing"
        );
    }
}
