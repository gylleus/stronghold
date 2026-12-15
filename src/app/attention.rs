//! User and King input removes dwarves from the attention queue.

use super::StrongholdApp;
use crate::{
    actions::Action,
    attention::AttentionQueue,
    model::{ClanSnapshot, Node, NodeId},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SlotOutcome {
    Jump(NodeId),
    Changed,
    Unchanged,
}

pub(super) fn queue_slot(
    queue: &mut AttentionQueue,
    selected: Option<&Node>,
    slot: u8,
    now_ms: i64,
) -> SlotOutcome {
    let same_slot = selected
        .and_then(|node| queue.get(&node.id))
        .is_some_and(|entry| entry.slot == slot);
    if !same_slot
        && let Some(entry) = queue
            .ordered_entries()
            .iter()
            .find(|entry| entry.is_slot() && entry.slot == slot)
    {
        // Saved slot order is FIFO: the first entry has position_in_slot 1.
        return SlotOutcome::Jump(NodeId(entry.node_id.clone()));
    }
    if selected.is_some_and(|node| queue.toggle_slot(node, slot, now_ms)) {
        SlotOutcome::Changed
    } else {
        SlotOutcome::Unchanged
    }
}

pub(super) fn user_sender(from: Option<&str>) -> bool {
    matches!(from, None | Some("king" | "user"))
}

pub(super) fn gate_targets(
    snapshot: &ClanSnapshot,
    gate: &crate::orca::gates::Gate,
) -> Vec<NodeId> {
    let coordinator = snapshot
        .runs
        .iter()
        .find(|r| r.id == gate.run_id)
        .and_then(|r| r.coordinator.as_ref());
    snapshot
        .nodes
        .iter()
        .filter(|n| {
            Some(&n.id) == coordinator
                || (n.run_id.as_deref() == Some(&gate.run_id)
                    && n.task_id.as_deref() == Some(&gate.task_id))
        })
        .map(|n| n.id.clone())
        .collect()
}

impl StrongholdApp {
    pub(super) fn report_actions(
        &mut self,
        ctx: &eframe::egui::Context,
        response: crate::ui::agent_reports::Response,
    ) {
        // Compact rows have no review panel, but their actions can also move draft cards.
        response.record_interaction(&mut self.envoy_panel, ctx);
        if let Some(action) = response.envoy_draft_action {
            self.apply_envoy_panel_action(action);
        }
        if let Some(id) = response.open_envoy_draft {
            self.open_envoy_draft(Some(id));
        }
        if let Some(fix) = response
            .envoy_fix
            .and_then(|fix| self.envoy_core.current_stuck_fix(fix, super::now_ms()))
        {
            self.fix_envoy_stuck(fix);
        }
        if let Some((id, revision, answer)) = response.envoy_answer {
            self.reports_panel.error = self
                .attention
                .answer_envoy(&id, &revision, answer, super::now_ms())
                .err()
                .map(|e| format!("Could not queue answer: {e}"));
            self.overlays_changed = true;
        }
        if let Some((id, revision)) = response.close_envoy {
            self.reports_panel.error = self
                .attention
                .close_envoy(&id, &revision)
                .err()
                .map(|e| format!("Could not acknowledge: {e}"));
            self.overlays_changed = true;
        }
        if let Some((id, revision)) = response.restore_expired {
            self.reports_panel.error = self
                .attention
                .restore_expired(&id, &revision, super::now_ms())
                .err()
                .map(|e| format!("Could not restore: {e}"));
            self.overlays_changed = true;
        }
        if let Some((id, revision)) = response.dismiss_expired {
            self.reports_panel.error = self
                .attention
                .dismiss_expired(&id, &revision)
                .err()
                .map(|e| format!("Could not dismiss: {e}"));
            self.overlays_changed = true;
        }
        if let Some(id) = response.restore_archived {
            self.reports_panel.error = self
                .attention
                .restore_archived(&id, super::now_ms())
                .err()
                .map(|e| format!("Could not restore: {e}"));
            self.overlays_changed = true;
        }
        if let Some(id) = response.dismiss_archived {
            self.reports_panel.error = self
                .attention
                .dismiss_archived(&id)
                .err()
                .map(|e| format!("Could not dismiss: {e}"));
            self.farm.set_attention(self.attention.ordered_entries());
            self.overlays_changed = true;
        }
        if let Some(kickoff) = response.start_dwarf {
            self.spawn.dialog.open_kickoff(kickoff);
        }
        if let Some(id) = response.snooze {
            self.reports_panel.error = self
                .attention
                .snooze_todo(&id, super::now_ms())
                .err()
                .map(|error| format!("Could not snooze: {error}"));
        }
        if let Some(id) = response.complete_todo {
            let entry = self
                .attention
                .ordered_entries()
                .iter()
                .find(|e| e.report.as_ref().is_some_and(|r| r.id == id))
                .cloned();
            if let Some(entry) = entry {
                let node = NodeId(entry.node_id);
                if !entry.handle.is_empty() && !self.input.text_pending(&entry.handle) {
                    self.reports_panel.error = None;
                    self.apply_terminal_response(
                        node,
                        crate::ui::terminal::TerminalPanelResponse {
                            requests: vec![crate::ui::terminal::ActionRequest {
                                action: Action::CompleteTodo {
                                    handle: entry.handle,
                                    report_id: id,
                                },
                                kind: crate::ui::terminal::InputKind::SuggestedCommand,
                            }],
                            ..Default::default()
                        },
                    );
                }
            }
        }
        if let Some((id, command)) = response.run_command {
            let handle = self
                .snapshot
                .as_ref()
                .and_then(|s| s.node(&id))
                .and_then(|n| n.terminal_handle.clone());
            if let Some(handle) = handle {
                self.select_and_focus(id);
                self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
                self.input.review_command(handle, command);
            }
        }
        if !response.wrap.is_empty() {
            self.request_wrap_up(&response.wrap);
        }
        if let Some(id) = response.park {
            self.park_from_menu(vec![id], vec![]);
        }
        if response.acknowledge_old {
            let old: Vec<_> = self
                .attention
                .ordered_entries()
                .iter()
                .filter(|e| crate::wrap_up::old_done(e, super::now_ms()))
                .map(|e| NodeId(e.node_id.clone()))
                .collect();
            for id in old {
                self.attention.acknowledge(&id);
            }
            self.farm.set_attention(self.attention.ordered_entries());
            self.overlays_changed = true;
        }
        for id in response.acknowledge {
            self.attention.acknowledge(&id);
            self.farm.set_attention(self.attention.ordered_entries());
            self.overlays_changed = true;
        }
        if let Some(id) = response.select {
            self.open_attention_dwarf(id.as_str());
            self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
        }
        if let Some(url) = response.open {
            self.open_agent_link(response.open_node.as_ref(), &url);
        }
    }

    /// Shared report/alert link route. Worktree lookup and browser launch stay off the UI thread.
    pub(super) fn open_agent_link(&mut self, id: Option<&NodeId>, url: &str) {
        let node = id.and_then(|id| self.snapshot.as_ref()?.node(id));
        let path = node.and_then(|n| n.worktree_path.clone());
        match crate::links::resolve(url, path.as_deref().map(std::path::Path::new)) {
            Some(crate::links::Target::Local(_)) => {
                self.files.requested = crate::file_paths::Location::resolve(
                    url,
                    path.as_deref().map(std::path::Path::new),
                );
                return;
            }
            Some(crate::links::Target::Web(_)) => {}
            None => return,
        }
        let handle = node
            .and_then(|n| n.terminal_handle.clone())
            .or_else(|| {
                id.and_then(|id| {
                    self.attention
                        .ordered_entries()
                        .iter()
                        .find(|e| e.node_id == id.0 && !e.handle.is_empty())
                        .map(|e| e.handle.clone())
                })
            })
            .or_else(|| id.and_then(|id| id.0.strip_prefix("term:").map(str::to_owned)));
        let url = url.to_owned();
        std::thread::spawn(move || {
            let opened = if path.is_some() || handle.is_some() {
                crate::orca::OrcaClient::new()
                    .timeout(std::time::Duration::from_secs(5))
                    .open_report_link(handle.as_deref(), path.as_deref(), &url)
            } else {
                Err("No dwarf worktree for this link".into())
            };
            match opened {
                Ok(_) => {
                    if let Err(error) = crate::actions::activate_orca() {
                        log::warn!("{error}");
                    }
                }
                Err(error) => {
                    log::debug!("Opening report in default browser: {error}");
                    super::open_in_browser(&url);
                }
            }
        });
    }

    pub(super) fn report_link_node(&self, target: Option<&str>) -> Option<NodeId> {
        target
            .and_then(|t| crate::notify::resolve_target(self.snapshot.as_ref()?, t))
            .or_else(|| {
                self.attention
                    .ordered_entries()
                    .iter()
                    .find(|e| {
                        Some(e.node_id.as_str()) == target
                            || e.report.as_ref().is_some_and(|r| {
                                r.url.as_deref().is_some_and(|url| Some(url) == target)
                            })
                    })
                    .map(|e| NodeId(e.node_id.clone()))
            })
    }

    pub(super) fn remove_attention(&mut self, id: &NodeId) {
        if self.attention.remove(id) {
            self.farm.set_attention(self.attention.ordered_entries());
        }
    }

    pub(super) fn attention_input(&mut self, action: &Action) {
        if let Action::Send { handle, .. }
        | Action::Shell { handle, .. }
        | Action::CompleteTodo { handle, .. } = action
        {
            self.remove_attention(&NodeId::terminal(handle));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::commands::ControlCommand;
    use serde_json::json;

    fn dwarf(name: &str) -> Node {
        Node {
            status_summary: None,
            mission: None,
            id: NodeId::terminal(name),
            kind: crate::model::NodeKind::Worker,
            label: name.into(),
            terminal_handle: Some(name.into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            state: crate::model::NodeState::Working,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        }
    }

    #[test]
    fn slot_shortcut_removes_selected_even_when_another_dwarf_is_first() {
        for slot in 1..=9 {
            let mut queue = AttentionQueue::default();
            let first = dwarf("first");
            let selected = dwarf("selected");
            queue.enqueue(&first, slot, 1);
            queue.enqueue(&selected, slot, 2);
            assert_eq!(
                queue_slot(&mut queue, Some(&selected), slot, 3),
                SlotOutcome::Changed
            );
            assert!(queue.get(&selected.id).is_none());
            assert_eq!(queue.ordered_entries().len(), 1);
            assert_eq!(queue.get(&first.id).unwrap().slot, slot);
        }
    }

    #[test]
    fn slot_shortcut_jumps_to_first_occupant_without_moving_selected() {
        for slot in 1..=9 {
            for already_queued in [false, true] {
                let mut queue = AttentionQueue::default();
                let first = dwarf("first");
                let selected = dwarf("selected");
                queue.enqueue(&first, slot, 10);
                queue.enqueue(&dwarf("second"), slot, 1);
                if already_queued {
                    queue.enqueue(&selected, slot % 9 + 1, 20);
                }
                let before = queue.ordered_entries().to_vec();
                assert_eq!(
                    queue_slot(&mut queue, Some(&selected), slot, 30),
                    SlotOutcome::Jump(first.id)
                );
                assert_eq!(queue.ordered_entries(), before);
            }
        }
    }

    #[test]
    fn slot_shortcut_adds_or_moves_selected_to_empty_slot_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::attention::FILE);
        let mut queue = AttentionQueue::load(path.clone());
        let selected = dwarf("selected");
        for slot in 1..=9 {
            assert_eq!(
                queue_slot(&mut queue, Some(&selected), slot, 10),
                SlotOutcome::Changed
            );
            assert_eq!(queue.ordered_entries().len(), 1);
            assert_eq!(queue.get(&selected.id).unwrap().slot, slot);
            assert_eq!(
                AttentionQueue::load(path.clone()).ordered_entries(),
                queue.ordered_entries()
            );
        }
    }

    #[test]
    fn slot_shortcut_without_selection_jumps_or_does_nothing() {
        for slot in 1..=9 {
            let mut queue = AttentionQueue::default();
            assert_eq!(
                queue_slot(&mut queue, None, slot, 1),
                SlotOutcome::Unchanged
            );
            assert!(queue.ordered_entries().is_empty());
            let first = dwarf("first");
            queue.enqueue(&first, slot, 2);
            queue.enqueue(&dwarf("second"), slot, 3);
            let before = queue.ordered_entries().to_vec();
            assert_eq!(
                queue_slot(&mut queue, None, slot, 4),
                SlotOutcome::Jump(first.id)
            );
            assert_eq!(queue.ordered_entries(), before);
        }
    }

    #[test]
    fn slot_zero_still_only_removes_selected() {
        let mut queue = AttentionQueue::default();
        let selected = dwarf("selected");
        queue.enqueue(&selected, 1, 1);
        queue.enqueue(&dwarf("other"), 1, 2);
        let before = queue.ordered_entries().to_vec();
        assert_eq!(queue_slot(&mut queue, None, 0, 3), SlotOutcome::Unchanged);
        assert_eq!(queue.ordered_entries(), before);
        assert_eq!(
            queue_slot(&mut queue, Some(&selected), 0, 4),
            SlotOutcome::Changed
        );
        assert!(queue.get(&selected.id).is_none());
        assert_eq!(queue.ordered_entries().len(), 1);
        assert_eq!(
            queue_slot(&mut queue, Some(&selected), 0, 5),
            SlotOutcome::Unchanged
        );
    }

    #[test]
    fn direct_and_king_inputs_count_but_agent_origins_do_not() {
        for method in [
            "send",
            "enter",
            "esc",
            "interrupt",
            "resolve_gate",
            "broadcast",
        ] {
            for (origin, attended) in [
                (json!({}), true),
                (json!({"terminal_handle":"worker"}), false),
            ] {
                let command = ControlCommand::parse(method, &json!({"id":"term:a", "text":"answer", "gate_id":"g", "resolution":"yes", "origin":origin, "all":true})).unwrap().unwrap();
                let from = match command {
                    ControlCommand::Send { from, .. }
                    | ControlCommand::Key { from, .. }
                    | ControlCommand::ResolveGate { from, .. }
                    | ControlCommand::Broadcast { from, .. } => from,
                    _ => unreachable!(),
                };
                assert_eq!(user_sender(from.as_deref()), attended, "{method}");
            }
        }
    }

    #[test]
    fn resolved_gate_targets_only_its_task_and_run_coordinator() {
        use crate::model::{Node, NodeKind, NodeState, RunSummary};
        let mut snapshot = ClanSnapshot::default();
        snapshot.runs.push(RunSummary {
            id: "run".into(),
            objective: None,
            coordinator: Some(NodeId::terminal("coordinator")),
            task_counts: None,
        });
        let mut queue = crate::attention::AttentionQueue::default();
        for (name, run, task) in [
            ("coordinator", "run", None),
            ("worker", "run", Some("task")),
            ("other-task", "run", Some("another")),
            ("other-run", "another", Some("task")),
        ] {
            let node = Node {
                status_summary: None,
                mission: None,
                id: NodeId::terminal(name),
                kind: NodeKind::Worker,
                label: name.into(),
                terminal_handle: Some(name.into()),
                live: true,
                run_id: Some(run.into()),
                task_id: task.map(str::to_owned),
                dispatch_id: None,
                agent: None,
                worktree_path: None,
                branch: None,
                last_output_ms: None,
                preview: None,
                state: NodeState::Working,
                worker_state: None,
                dispatch_status: None,
                worker_terminal_state: None,
                released_at_ms: None,
                parked_at_ms: None,
            };
            queue.enqueue(&node, 1, 1);
            snapshot.nodes.push(node);
        }
        let gate = crate::orca::gates::Gate {
            id: "gate".into(),
            run_id: "run".into(),
            task_id: "task".into(),
            question: "Which?".into(),
            options: vec![],
            status: "resolved".into(),
            resolution: Some("yes".into()),
        };
        for id in gate_targets(&snapshot, &gate) {
            queue.remove(&id);
        }
        let kept: Vec<_> = queue
            .ordered_entries()
            .iter()
            .map(|e| e.label.as_str())
            .collect();
        assert_eq!(kept, ["other-task", "other-run"]);
    }
}
