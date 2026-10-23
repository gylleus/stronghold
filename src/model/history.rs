//! Ended attempts remain inspectable without contributing another dwarf to the clan.

use super::{ClanSnapshot, Node, NodeKind};
use crate::{
    clan::ClanData,
    orca::{MessageType, Worker},
};

impl ClanSnapshot {
    /// Dispatch ids, not labels or terminal handles, distinguish retries of one task.
    pub fn earlier_attempts(&self, node: &Node) -> Vec<&Node> {
        if node.kind != NodeKind::Worker
            || !node.live
            || node.task_id.is_none()
            || node.run_id.is_none()
        {
            return Vec::new();
        }
        self.history
            .iter()
            .filter(|attempt| {
                attempt.run_id == node.run_id
                    && attempt.task_id == node.task_id
                    && attempt.dispatch_id != node.dispatch_id
            })
            .collect()
    }
}

/// Never borrow a task's latest result for an older dispatch. Bus receipts are tied to
/// their original dispatch and survive a retry changing the task's current assignment.
pub(super) fn attempt_reason(data: &ClanData, worker: &Worker) -> Option<String> {
    data.inbox
        .iter()
        .filter(|message| {
            message.run_id == worker.run_id
                && message.message_type == Some(MessageType::WorkerDone)
                && message
                    .parsed_payload()
                    .is_some_and(|p| p.dispatch_id.as_deref() == Some(&worker.dispatch_id))
        })
        .find_map(|message| message.body.clone().filter(|s| !s.trim().is_empty()))
        .or_else(|| {
            data.tasks
                .get(worker.run_id.as_deref()?)?
                .iter()
                .find(|task| {
                    task.id == worker.task_id.as_deref().unwrap_or("")
                        && task.dispatch_id.as_deref() == Some(&worker.dispatch_id)
                })?
                .result
                .clone()
        })
        .or_else(|| worker.resource.as_ref()?.release_error.clone())
}
