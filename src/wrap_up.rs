//! Pure planning for Karl's done-report actions. Execution stays in the app and cleanup planner.

use crate::{
    attention::Entry,
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    worktrees::{Facts, Plan as CleanupPlan, PrLookup, PrState},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROTOCOL: &str = "Karl says you can go: call finish_session with approval user";
pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkStatus {
    pub clean: bool,
    pub merged: bool,
    pub pushed: bool,
    pub no_open_pr: bool,
    pub warnings: Vec<String>,
}

impl WorkStatus {
    pub fn from_facts(facts: &Facts) -> Self {
        let mut status = Self {
            no_open_pr: matches!(
                facts.pr,
                PrLookup::None
                    | PrLookup::Found {
                        state: PrState::Merged | PrState::Closed,
                        ..
                    }
            ),
            ..Self::default()
        };
        match &facts.git {
            Err(error) => status.warnings.push(format!("Git state unknown: {error}")),
            Ok(git) => {
                status.clean = git.dirty.is_empty()
                    && git.untracked.is_empty()
                    && git.notes.is_empty()
                    && git.logs.is_empty()
                    && git.scratch.is_empty();
                status.merged = git.merged_into.is_some()
                    || git.patches_in.is_some()
                    || git.content_in.is_some()
                    || git.merged_pr_head.is_some()
                    || git.content_in_merged_pr.is_some();
                status.pushed = git.on_remote.is_some();
                if !status.clean {
                    status.warnings.push(format!(
                        "Uncommitted or untracked work: {}",
                        git.dirty
                            .iter()
                            .chain(git.notes.iter())
                            .chain(git.logs.iter())
                            .chain(git.scratch.iter())
                            .cloned()
                            .chain(git.untracked.iter().map(|(p, _)| p.clone()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                if !status.merged && !status.pushed {
                    status
                        .warnings
                        .push("Unpushed work: HEAD is neither merged nor on a remote".into());
                }
            }
        }
        if !status.no_open_pr {
            status.warnings.push(match &facts.pr {
                PrLookup::Unknown(e) => format!("PR state unknown: {e}"),
                _ => "Open PR: the dwarf may still be needed for review".into(),
            });
        }
        status
    }

    pub fn ready(&self) -> bool {
        self.clean && (self.merged || (self.pushed && self.no_open_pr))
    }
}

/// Fail closed when a coordinator's task census is missing or incomplete.
pub fn refusal(node: &Node, snapshot: &ClanSnapshot) -> Option<String> {
    if matches!(
        node.kind,
        NodeKind::King | NodeKind::Envoy | NodeKind::Lorekeeper | NodeKind::Subagent
    ) || node
        .label
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w == "inspector")
    {
        return Some("Protected clan role".into());
    }
    if node.is_parked() {
        return Some("Parked for later; wake it before wrapping".into());
    }
    if matches!(node.kind, NodeKind::Coordinator | NodeKind::Attendant) {
        let runs: Vec<_> = snapshot
            .runs
            .iter()
            .filter(|r| {
                r.coordinator.as_ref() == Some(&node.id) || node.run_id.as_deref() == Some(&r.id)
            })
            .collect();
        if runs.is_empty()
            || runs.iter().any(|r| {
                r.task_counts
                    .is_none_or(|c| c.pending + c.ready + c.dispatched + c.blocked + c.other > 0)
            })
        {
            return Some("Coordinator has open tasks or unknown task status".into());
        }
    }
    None
}

pub fn ready_to_wrap(
    node: &Node,
    entries: &[Entry],
    snapshot: &ClanSnapshot,
    cleanup: Option<&CleanupPlan>,
    now: i64,
) -> bool {
    node.live
        && node.state == NodeState::Idle
        && refusal(node, snapshot).is_none()
        && entries
            .iter()
            .any(|e| e.node_id == node.id.as_str() && is_done(e))
        && cleanup
            .filter(|p| now.saturating_sub(p.evaluated_at_ms) < 120_000)
            .and_then(|p| {
                p.entries
                    .iter()
                    .find(|e| Some(e.path.as_str()) == node.worktree_path.as_deref())
            })
            .is_some_and(|e| e.wrap_up.ready())
}

pub fn is_done(entry: &Entry) -> bool {
    entry
        .report
        .as_ref()
        .is_some_and(|r| r.kind == "done" && !r.acknowledged)
}
pub fn old_done(entry: &Entry, now: i64) -> bool {
    is_done(entry)
        && entry
            .report
            .as_ref()
            .is_some_and(|r| now.saturating_sub(r.at_ms) > DAY_MS)
}
pub fn age(at: i64, now: i64) -> String {
    let minutes = now.saturating_sub(at).max(0) / 60_000;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h", minutes / 60)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalState {
    Live,
    Dead,
    Gone,
    Unknown(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Tell(String),
    Close(String),
    None,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub node_id: NodeId,
    pub report_id: String,
    pub label: String,
    pub step: Step,
    pub warnings: Vec<String>,
    pub refused: Option<String>,
    pub cleanup: Option<String>,
    pub cleanup_note: String,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub rows: Vec<Row>,
}
impl Plan {
    pub fn can_run(&self) -> bool {
        self.rows
            .iter()
            .any(|r| r.refused.is_none() && (r.step != Step::None || r.cleanup.is_some()))
    }
}

pub fn plan(
    entries: &[Entry],
    snapshot: &ClanSnapshot,
    states: &BTreeMap<String, TerminalState>,
    cleanup: &CleanupPlan,
) -> Plan {
    Plan {
        rows: entries
            .iter()
            .filter(|e| is_done(e))
            .map(|entry| {
                let id = NodeId(entry.node_id.clone());
                let node = snapshot.node(&id);
                let mut row = Row {
                    node_id: id,
                    report_id: entry.report.as_ref().unwrap().id.clone(),
                    label: entry.label.clone(),
                    step: Step::None,
                    warnings: vec![],
                    refused: None,
                    cleanup: None,
                    cleanup_note: "Worktree kept: no verified worktree evidence".into(),
                };
                let Some(node) = node else {
                    row.refused =
                        Some("Dwarf no longer in the clan; acknowledge its report".into());
                    return row;
                };
                row.refused = refusal(node, snapshot);
                let work = cleanup
                    .entries
                    .iter()
                    .find(|e| Some(e.path.as_str()) == node.worktree_path.as_deref());
                if let Some(work) = work {
                    row.warnings = work.wrap_up.warnings.clone();
                    if work.wrap_up.merged && row.refused.is_none() {
                        row.cleanup = Some(work.path.clone());
                        row.cleanup_note = if work.verdict.auto_remove {
                            "Remove merged worktree after a fresh safety check".into()
                        } else {
                            format!(
                                "Queue merged worktree; wait for cleanup guards: {}",
                                work.verdict.reasons.join("; ")
                            )
                        };
                    } else {
                        row.cleanup_note =
                            format!("Keep worktree: {}", work.verdict.reasons.join("; "));
                    }
                } else {
                    row.warnings.push(
                        "Worktree status unknown: uncommitted or unpushed work may remain".into(),
                    );
                }
                if row.refused.is_none() {
                    match node
                        .terminal_handle
                        .as_ref()
                        .and_then(|h| states.get(h).map(|s| (h, s)))
                    {
                        Some((h, TerminalState::Live)) => row.step = Step::Tell(h.clone()),
                        Some((h, TerminalState::Dead)) => row.step = Step::Close(h.clone()),
                        Some((_, TerminalState::Gone)) => {}
                        Some((_, TerminalState::Unknown(e))) => {
                            row.refused = Some(format!("Terminal status unknown: {e}"))
                        }
                        None => row.refused = Some("Terminal status unavailable".into()),
                    }
                }
                if row.refused.is_some() {
                    row.cleanup = None;
                }
                row
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
