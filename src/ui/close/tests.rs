use super::*;
use crate::actions::{ALREADY_CLOSED, Action};

fn plan() -> ClosePlan {
    ClosePlan {
        targets: vec![close::CloseTarget {
            id: NodeId("term:t1".into()),
            label: "worker one".into(),
            kind: crate::model::NodeKind::Worker,
        }],
        steps: vec![
            CloseStep::WorkerStop {
                dispatch_id: "d1".into(),
                handle: Some("t1".into()),
            },
            CloseStep::CloseTerminal {
                handle: "t1".into(),
                tab: false,
            },
        ],
        ..ClosePlan::default()
    }
}

fn result(id: ActionId, outcome: Result<(), &str>, note: Option<&str>) -> ActionResult {
    ActionResult {
        prompt_outcome: None,
        id,
        action: Action::CloseTerminal {
            handle: "t1".into(),
            tab: false,
        },
        outcome: outcome.map_err(str::to_owned),
        note: note.map(str::to_owned),
    }
}

#[test]
fn step_labels_name_steps() {
    assert_eq!(
        step_labels(&plan(), None),
        vec!["Stop dispatch d1 of t1", "Close terminal t1"]
    );
}

#[test]
fn a_run_is_logged_once_all_steps_report() {
    let mut dialog = CloseDialog::default();
    dialog.request(CloseRequest::Nodes(vec![NodeId("term:t1".into())]));
    let labels = step_labels(&plan(), None);
    dialog.started(plan(), labels, &[7, 8], 1_000);
    assert!(dialog.log().is_empty());

    // Results of other actions are not ours.
    assert!(!dialog.on_result(&result(3, Ok(()), None), 1_100));
    assert!(!dialog.on_result(&result(7, Ok(()), Some("dispatch stopped")), 1_200));
    assert!(dialog.on_result(&result(8, Ok(()), Some(ALREADY_CLOSED)), 1_300));

    let log = dialog.log();
    assert_eq!(log.len(), 1);
    assert!(log[0].ok);
    assert_eq!(log[0].summary, "Closed worker one");
    assert_eq!(
        log[0].details,
        vec![
            "✓ Stop dispatch d1 of t1: dispatch stopped",
            "✓ Close terminal t1: already closed"
        ]
    );
    // The dialog still shows the finished run.
    assert!(dialog.is_open());
}

#[test]
fn a_failed_step_marks_the_log_entry() {
    let mut dialog = CloseDialog::default();
    dialog.started(plan(), step_labels(&plan(), None), &[1, 2], 0);
    dialog.on_result(&result(2, Err("orca timed out"), None), 5);
    assert!(dialog.on_result(&result(1, Ok(()), None), 6));
    let entry = &dialog.log()[0];
    assert!(!entry.ok);
    assert_eq!(entry.summary, "Close of worker one: 1 of 2 steps failed");
    assert_eq!(entry.details[1], "✗ Close terminal t1: orca timed out");
    // Not shown in a dialog, so the finished run is forgotten.
    assert!(dialog.runs.is_empty());
}

#[test]
fn the_log_is_bounded() {
    let mut dialog = CloseDialog::default();
    for i in 0..(MAX_LOG as u64 + 5) {
        dialog.started(plan(), step_labels(&plan(), None), &[i * 2, i * 2 + 1], 0);
        dialog.on_result(&result(i * 2, Ok(()), None), 0);
        dialog.on_result(&result(i * 2 + 1, Ok(()), None), 0);
    }
    assert_eq!(dialog.log().len(), MAX_LOG);
}

#[test]
fn plan_request_for_gone_node_is_refused() {
    let snapshot = ClanSnapshot::default();
    let plan = plan_request(
        &CloseRequest::Nodes(vec![NodeId("term:gone".into())]),
        &snapshot,
        &[],
        &BTreeSet::new(),
        CloseOptions::default(),
        false,
    );
    assert_eq!(plan.refused.as_deref(), Some("the node is gone"));
    let shown = plan_request(
        &CloseRequest::Shown,
        &snapshot,
        &[],
        &BTreeSet::new(),
        CloseOptions::default(),
        false,
    );
    assert_eq!(shown.refused.as_deref(), Some("nothing to close"));
}

fn live_snapshot() -> (ClanSnapshot, Vec<Terminal>) {
    use crate::model::{Node, NodeKind, NodeState};
    let mut snapshot = ClanSnapshot::default();
    snapshot.nodes.push(Node {
        status_summary: None,
        mission: None,
        id: NodeId::terminal("t1"),
        kind: NodeKind::Worker,
        label: "worker one".into(),
        terminal_handle: Some("t1".into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: Some("d1".into()),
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
        parked_at_ms: Some(1),
    });
    snapshot.add_king();
    let terminals = ["t1", "sibling"]
        .map(|handle| Terminal {
            handle: handle.into(),
            tab_id: Some("tab1".into()),
            ..Default::default()
        })
        .into();
    (snapshot, terminals)
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn frame(
    ctx: &egui::Context,
    dialog: &mut CloseDialog,
    snapshot: &ClanSnapshot,
    terminals: &[Terminal],
    events: Vec<egui::Event>,
) -> Option<(ClosePlan, Vec<String>)> {
    let mut confirmed = None;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 900.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            if ctx.memory(|m| m.top_modal_layer().is_some()) {
                assert!(
                    crate::ui::keys::take_commands(ctx).is_empty(),
                    "dialog owns its keys"
                );
            }
            // The hold still draws underneath the modal, as it does in the app.
            ui.memory_mut(|m| {
                m.interested_in_focus(crate::ui::keys::hold_focus_id(), ui.layer_id())
            });
            confirmed = dialog.show(ctx, Some(snapshot), terminals, &BTreeSet::new(), None);
        },
    );
    output.textures_delta.clear();
    confirmed
}

#[test]
fn enter_defaults_to_whole_tab_and_fences_the_active_dispatch_first() {
    let ctx = egui::Context::default();
    let (snapshot, terminals) = live_snapshot();
    let mut dialog = CloseDialog::default();
    dialog.request(CloseRequest::Nodes(vec![NodeId::terminal("t1")]));
    assert!(frame(&ctx, &mut dialog, &snapshot, &terminals, vec![]).is_none());
    assert!(
        ctx.memory(|m| m.focused().is_some()),
        "confirmation is focused on open"
    );
    let (plan, _) = frame(
        &ctx,
        &mut dialog,
        &snapshot,
        &terminals,
        vec![key(egui::Key::Enter)],
    )
    .expect("Enter activates the default confirmation");
    assert_eq!(
        plan.steps,
        [
            CloseStep::WorkerStop {
                dispatch_id: "d1".into(),
                handle: Some("t1".into())
            },
            CloseStep::CloseTerminal {
                handle: "sibling".into(),
                tab: true
            },
        ]
    );
    assert!(plan.warnings.iter().any(|w| w.contains("parked")));
    assert!(plan.warnings.iter().any(|w| w.contains("sibling")));
}

#[test]
fn escape_cancels_and_tab_can_move_off_the_default_button() {
    for event in [key(egui::Key::Escape), key(egui::Key::Tab)] {
        let ctx = egui::Context::default();
        let (snapshot, terminals) = live_snapshot();
        let mut dialog = CloseDialog::default();
        dialog.request(CloseRequest::Nodes(vec![NodeId::terminal("t1")]));
        frame(&ctx, &mut dialog, &snapshot, &terminals, vec![]);
        assert!(
            frame(
                &ctx,
                &mut dialog,
                &snapshot,
                &terminals,
                vec![event.clone()]
            )
            .is_none()
        );
        if matches!(
            event,
            egui::Event::Key {
                key: egui::Key::Tab,
                ..
            }
        ) {
            assert!(
                frame(
                    &ctx,
                    &mut dialog,
                    &snapshot,
                    &terminals,
                    vec![key(egui::Key::Enter)]
                )
                .is_none()
            );
        }
        assert!(!dialog.is_open());
    }
}

#[test]
fn refused_close_cannot_be_confirmed_by_enter() {
    let ctx = egui::Context::default();
    let mut snapshot = ClanSnapshot::default();
    snapshot.add_king();
    let mut dialog = CloseDialog::default();
    dialog.request(CloseRequest::Nodes(vec![NodeId::king()]));
    frame(&ctx, &mut dialog, &snapshot, &[], vec![]);
    assert!(
        frame(
            &ctx,
            &mut dialog,
            &snapshot,
            &[],
            vec![key(egui::Key::Enter)]
        )
        .is_none()
    );
    assert!(
        !dialog.is_open(),
        "Cancel is focused when closing is refused"
    );
}

#[test]
fn dirty_worktree_and_active_dispatch_warnings_remain_visible() {
    let ctx = egui::Context::default();
    let (mut snapshot, terminals) = live_snapshot();
    snapshot
        .nodes
        .iter_mut()
        .find(|n| n.id == NodeId::terminal("t1"))
        .unwrap()
        .worktree_path = Some("/repo/work".into());
    let worktrees = crate::worktrees::Plan {
        entries: vec![crate::worktrees::PlanEntry {
            path: "/repo/work".into(),
            wrap_up: crate::wrap_up::WorkStatus {
                warnings: vec!["Uncommitted or untracked work: modified.rs".into()],
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut dialog = CloseDialog::default();
    dialog.request(CloseRequest::Nodes(vec![NodeId::terminal("t1")]));
    let mut render = || {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 1000.0),
                )),
                ..Default::default()
            },
            |_| {
                dialog.show(
                    &ctx,
                    Some(&snapshot),
                    &terminals,
                    &BTreeSet::new(),
                    Some(&worktrees),
                );
            },
        )
    };
    render().textures_delta.clear();
    let mut output = render();
    output.textures_delta.clear();
    for text in [
        "⚠ /repo/work: Uncommitted or untracked work: modified.rs",
        "Active dispatch: it will be stopped before closing the terminal.",
        "Close whole tab",
    ] {
        assert!(
            crate::ui::test_util::text_center(&output, text).is_some(),
            "warning or confirmation visible: {text}"
        );
    }
}
