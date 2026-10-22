//! One definition of a dwarf waiting for Karl, shared by the snapshot and whip.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::{
    attention::Entry,
    clan::ClanData,
    model::{ClanSnapshot, NodeId, NodeKind, NodeState},
    review::{ReviewQueue, ReviewRow, view::resolve_agent},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaitingOnKarl {
    pub handles: BTreeSet<String>,
    pub nodes: BTreeSet<NodeId>,
    /// Reporting and marking a PR are activity even after the hold is released.
    pub activity: BTreeMap<String, i64>,
}

/// Inspector releases, dismissals and merged/closed PRs all use the queue's hold predicate.
pub fn review_nodes(queue: &ReviewQueue, rows: &[ReviewRow], now: i64) -> HashSet<NodeId> {
    rows.iter()
        .filter(|row| {
            queue
                .get(&row.url)
                .is_some_and(|e| queue.holds_review(e, now))
        })
        .filter_map(|row| row.agent.as_ref().map(|a| a.id.clone()))
        .collect()
}

impl WaitingOnKarl {
    pub fn collect(
        data: &ClanData,
        snapshot: &ClanSnapshot,
        queue: &ReviewQueue,
        reports: &[Entry],
        now: i64,
    ) -> Self {
        let mut waiting = Self::default();
        for entry in queue.entries() {
            if let Some(agent) = resolve_agent(&entry.origin, snapshot, &data.terminals)
                && let Some(node) = snapshot.node(&agent.id)
                && let Some(handle) = &node.terminal_handle
            {
                waiting.record_activity(handle, entry.marked_ms);
                if queue.holds_review(entry, now) {
                    waiting.handles.insert(handle.clone());
                }
            }
        }
        for entry in reports {
            if let Some(report) = &entry.report {
                waiting.record_activity(&entry.handle, report.at_ms);
                if !report.acknowledged {
                    waiting.handles.insert(entry.handle.clone());
                }
            }
        }
        for (handle, message) in crate::whip::progress::merge_ready_messages(data) {
            let prs = crate::review::pr::find_prs(message.body.as_deref().unwrap_or_default());
            // Unknown PR state remains a wait. A known merged/closed PR releases it.
            if prs.is_empty()
                || prs.iter().any(|pr| {
                    !queue
                        .get(&pr.url())
                        .and_then(|e| e.status.as_ref())
                        .is_some_and(|s| s.state.is_gone())
                })
            {
                waiting.handles.insert(handle);
            }
        }
        for node in &snapshot.nodes {
            if matches!(node.kind, NodeKind::King | NodeKind::Subagent) {
                continue;
            }
            let Some(handle) = &node.terminal_handle else {
                continue;
            };
            let gated = node.run_id.as_deref().is_some_and(|run| {
                data.gates.get(run).is_some_and(|gates| {
                    gates.iter().any(|g| {
                        g.pending() && node.task_id.as_ref().is_some_and(|task| task == &g.task_id)
                    })
                })
            });
            if gated || node.state == NodeState::NeedsInput {
                waiting.handles.insert(handle.clone());
            }
            if waiting.handles.contains(handle) {
                waiting.nodes.insert(node.id.clone());
            }
        }
        waiting.handles.remove("");
        waiting
    }

    fn record_activity(&mut self, handle: &str, at: i64) {
        self.activity
            .entry(handle.to_owned())
            .and_modify(|old| *old = (*old).max(at))
            .or_insert(at);
    }
}
