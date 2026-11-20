use super::*;
use crate::{
    attention::AttentionQueue,
    ui::envoy::{DraftAction, DraftsPanel},
};

#[test]
fn another_attention_action_blocks_send_after_its_card_disappears() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    pending(&mut core);
    let stuck = EnvoyStuck {
        count: 1,
        waited_ms: STUCK_AFTER_MS,
        reason: EnvoyBlockReason::Waiting,
        detail: String::new(),
        fixes: vec![EnvoyFix::DeliverNow],
    };
    Store::open(&core.answers.path)
        .unwrap()
        .reconcile_envoy_items(&DerivedItems::new(
            Some(core.drafts()),
            Some(&stuck),
            STUCK_AFTER_MS,
        ))
        .unwrap();
    let attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
    let mut entries = attention.ordered_entries().to_vec();
    let mut panel = DraftsPanel::default();
    let ctx = egui::Context::default();
    let mut frame = |time, events, entries: &[crate::attention::Entry]| {
        let mut response = crate::ui::agent_reports::Response::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 900.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                response = crate::ui::agent_reports::rows_with_envoy(
                    ui,
                    entries,
                    attention.asks(),
                    &Default::default(),
                    STUCK_AFTER_MS,
                    false,
                    Some(&mut crate::ui::agent_reports::EnvoyReview {
                        panel: &mut panel,
                        drafts: core.drafts(),
                        inbox: core.inbox(),
                        dry_run: true,
                    }),
                );
            },
        );
        output.textures_delta.clear();
        (output, response)
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    let output = frame(0.0, vec![], &entries).0;
    let at = crate::ui::test_util::text_center(&output, "Deliver now").unwrap();
    frame(
        0.01,
        vec![egui::Event::PointerMoved(at), button(at, true)],
        &entries,
    );
    assert_eq!(
        frame(0.02, vec![button(at, false)], &entries).1.envoy_fix,
        Some(EnvoyFix::DeliverNow)
    );
    entries.retain(|e| {
        e.report
            .as_ref()
            .unwrap()
            .envoy
            .as_ref()
            .unwrap()
            .stuck
            .is_none()
    });
    let output = frame(0.3, vec![], &entries).0;
    let send = crate::ui::test_util::text_center(&output, "Send").unwrap();
    frame(
        0.4,
        vec![egui::Event::PointerMoved(send), button(send, true)],
        &entries,
    );
    assert!(
        frame(0.41, vec![button(send, false)], &entries)
            .1
            .envoy_draft_action
            .is_none()
    );
    frame(0.8, vec![], &entries);
    frame(0.9, vec![button(send, true)], &entries);
    assert!(matches!(
        frame(0.91, vec![button(send, false)], &entries)
            .1
            .envoy_draft_action,
        Some(DraftAction::Approve { .. })
    ));
}

fn pending(core: &mut AppEnvoy) -> Draft {
    core.queue()
        .unwrap()
        .create(Draft::reply(
            ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            None,
            "Original body".into(),
            "Requested".into(),
            1,
        ))
        .unwrap()
}

fn click(
    core: &AppEnvoy,
    attention: &AttentionQueue,
    panel: &mut DraftsPanel,
    label: &str,
) -> crate::ui::agent_reports::Response {
    crate::ui::test_util::click_label(label, |ui| {
        crate::ui::agent_reports::rows_with_envoy(
            ui,
            attention.ordered_entries(),
            attention.asks(),
            &Default::default(),
            20,
            false,
            Some(&mut crate::ui::agent_reports::EnvoyReview {
                panel,
                drafts: core.drafts(),
                inbox: core.inbox(),
                dry_run: core.settings.dry_run,
            }),
        )
    })
}

#[test]
fn startup_drafts_keep_envoy_needs_input_and_reconcile_after_external_store_changes() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let draft = pending(&mut core);
    drop(core);
    let mut core = AppEnvoy::load(dir.path().into());
    let mut attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
    assert!(attention.ordered_entries().is_empty());
    assert!(core.reconcile_attention(&mut attention, 20).unwrap());
    assert_eq!(attention.ordered_entries().len(), 1);
    assert!(!core.reconcile_attention(&mut attention, 20).unwrap());
    let mut data = crate::clan::ClanData::default();
    data.terminals.push(crate::orca::Terminal {
        handle: "envoy".into(),
        connected: true,
        ..Default::default()
    });
    let mut snapshot = crate::model::ClanSnapshot::build(&data, 20);
    for node in &mut snapshot.nodes {
        node.kind = crate::model::NodeKind::Envoy;
    }
    attention.refresh_reports(&data, &snapshot, None).unwrap();
    snapshot.apply_reports(attention.ordered_entries());
    assert_eq!(snapshot.nodes[0].state, crate::model::NodeState::NeedsInput);
    let path = dir.path().join(crate::agent_reports::FILE);
    {
        let mut store = Store::open(&path).unwrap();
        store.reports.clear();
        store.save().unwrap();
    }
    attention.reload_reports().unwrap();
    assert!(core.reconcile_attention(&mut attention, 21).unwrap());
    assert_eq!(attention.ordered_entries().len(), 1);
    core.queue().unwrap().reject(&draft.id, 30).unwrap();
    assert!(core.reconcile_attention(&mut attention, 30).unwrap());
    assert!(attention.ordered_entries().is_empty());
}

#[test]
fn attention_send_uses_the_shared_guarded_path_with_the_exact_edited_body() {
    for dry_run in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut core = AppEnvoy::load(dir.path().into());
        core.settings.dry_run = dry_run;
        let (worker, commands, _updates) = Worker::test_pair();
        core.worker = Some(worker);
        let draft = pending(&mut core);
        let mut attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
        core.reconcile_attention(&mut attention, 20).unwrap();
        let mut panel = DraftsPanel::default();
        let edited = "Edited first line\nComplete second line";
        panel.set_edit(&draft.id, edited);
        let response = click(&core, &attention, &mut panel, "Send");
        let action = response.envoy_draft_action.unwrap();
        assert_eq!(
            action,
            DraftAction::Approve {
                id: draft.id.clone(),
                revision: draft.revision,
                text: edited.into()
            }
        );
        assert!(commands.try_iter().next().is_none());
        core.panel_action(action, false, |_| panic!("not a task"))
            .1
            .unwrap();
        let sends: Vec<_> = commands
            .try_iter()
            .filter(|w| matches!(w, Work::Send { .. }))
            .collect();
        assert_eq!(sends.len(), usize::from(!dry_run));
        if let Some(Work::Send { message, .. }) = sends.first() {
            assert_eq!(
                message.text,
                format!("{edited}\n\n{}", crate::envoy::drafts::attribution())
            );
            assert_eq!(message.conversation, "C123");
        } else {
            assert!(dry_run);
        }
        core.reconcile_attention(&mut attention, 30).unwrap();
        assert!(attention.ordered_entries().is_empty());
    }
}

#[test]
fn stale_approve_and_decline_cannot_mutate_and_dispatch_pause_cannot_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let draft = pending(&mut core);
    core.queue()
        .unwrap()
        .edit(&draft.id, "Newer body", 2)
        .unwrap();
    for action in [
        DraftAction::Approve {
            id: draft.id.clone(),
            revision: draft.revision,
            text: "Stale body".into(),
        },
        DraftAction::Reject {
            id: draft.id.clone(),
            revision: draft.revision,
        },
    ] {
        assert!(
            core.panel_action(action, false, |_| panic!("no send"))
                .1
                .is_err()
        );
        assert_eq!(core.drafts()[0].text, "Newer body");
        assert_eq!(core.drafts()[0].status, DraftStatus::Pending);
    }
    core.dispatch_blocked = true;
    assert!(
        core.panel_action(
            DraftAction::Approve {
                id: draft.id,
                revision: core.drafts()[0].revision,
                text: "Unauthorized edit".into()
            },
            false,
            |_| panic!("no send")
        )
        .1
        .is_err()
    );
    assert_eq!(core.drafts()[0].text, "Newer body");
}

#[test]
fn attention_decline_feedback_and_open_never_send() {
    for label in ["Don't send", "Send feedback", "Open in Envoy Inbox"] {
        let dir = tempfile::tempdir().unwrap();
        let mut core = AppEnvoy::load(dir.path().into());
        core.settings.dry_run = false;
        let (worker, commands, _updates) = Worker::test_pair();
        core.worker = Some(worker);
        let draft = pending(&mut core);
        let mut attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
        core.reconcile_attention(&mut attention, 20).unwrap();
        let mut panel = DraftsPanel::default();
        panel.set_feedback(&draft.id, "Please shorten it");
        let response = click(&core, &attention, &mut panel, label);
        if label == "Open in Envoy Inbox" {
            assert_eq!(
                response.open_envoy_draft.as_deref(),
                Some(draft.id.as_str())
            );
            assert!(response.envoy_draft_action.is_none());
        } else {
            core.panel_action(response.envoy_draft_action.unwrap(), false, |_| {
                panic!("no send")
            })
            .1
            .unwrap();
        }
        assert!(!commands.try_iter().any(|w| matches!(w, Work::Send { .. })));
        assert_eq!(
            core.drafts()[0].status,
            if label == "Don't send" {
                DraftStatus::Rejected
            } else {
                DraftStatus::Pending
            }
        );
        if label == "Send feedback" {
            assert_eq!(
                core.drafts()[0].feedback.as_deref(),
                Some("Please shorten it")
            );
        }
    }
}

#[test]
fn compact_row_has_no_approval_and_stuck_buttons_return_only_current_fixes() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    pending(&mut core);
    let mut attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
    core.reconcile_attention(&mut attention, 20).unwrap();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        crate::ui::agent_reports::rows_at(
            ui,
            attention.ordered_entries(),
            attention.asks(),
            &Default::default(),
            20,
            false,
        );
    });
    assert!(
        !crate::ui::test_util::texts(&output)
            .iter()
            .any(|t| t == "Send" || t.starts_with("Send to "))
    );
    output.textures_delta.clear();
    for fix in [
        crate::envoy::EnvoyFix::DeliverNow,
        crate::envoy::EnvoyFix::OpenEnvoy,
    ] {
        let stuck = EnvoyStuck {
            count: 2,
            waited_ms: 120_000,
            reason: EnvoyBlockReason::Waiting,
            detail: String::new(),
            fixes: vec![fix],
        };
        Store::open(&core.answers.path)
            .unwrap()
            .reconcile_envoy_items(&DerivedItems::new(Some(&[]), Some(&stuck), 180_000))
            .unwrap();
        attention.reload_reports().unwrap();
        let label = if fix == crate::envoy::EnvoyFix::DeliverNow {
            "Deliver now"
        } else {
            "Open the Envoy"
        };
        let response = crate::ui::test_util::click_label(label, |ui| {
            crate::ui::agent_reports::rows_at(
                ui,
                attention.ordered_entries(),
                attention.asks(),
                &Default::default(),
                180_000,
                false,
            )
        });
        assert_eq!(response.envoy_fix, Some(fix));
        assert!(response.envoy_draft_action.is_none());
        assert!(response.close_envoy.is_none());
    }
}

#[test]
fn stuck_card_tracks_live_diagnosis_and_clicks_retry_or_focus_without_sending_to_slack() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.handle = Some("envoy".into());
    let crate::envoy::slack::BridgeLine::Event(event) = crate::envoy::slack::parse_bridge_line(
        include_bytes!("../../../../tests/fixtures/envoy/channel.jsonl")
            .split(|b| *b == b'\n')
            .next()
            .unwrap(),
    )
    .unwrap() else {
        panic!("event fixture")
    };
    core.pending.push_back(event.clone());
    core.inbox.insert(event);
    core.pending_since_ms = Some(1);
    let now = STUCK_AFTER_MS + 1;
    core.forward_after_ms = now + 30_000;
    let mut attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
    core.reconcile_attention(&mut attention, now - 1).unwrap();
    assert!(attention.ordered_entries().is_empty());
    core.reconcile_attention(&mut attention, now).unwrap();
    assert_eq!(attention.ordered_entries().len(), 1);
    let mut panel = DraftsPanel::default();
    let open = click(&core, &attention, &mut panel, "Open the Envoy")
        .envoy_fix
        .unwrap();
    assert_eq!(
        core.apply_stuck_fix(open),
        Some(crate::model::NodeId::terminal("envoy"))
    );
    assert!(core.next_forward(now, &[]).is_none());
    let retry = click(&core, &attention, &mut panel, "Deliver now")
        .envoy_fix
        .unwrap();
    core.blocked = Some(EnvoyBlockReason::PromptUnavailable);
    assert_eq!(core.current_stuck_fix(retry, now), None);
    assert_eq!(core.forward_after_ms, now + 30_000);
    assert!(core.next_forward(now, &[]).is_none());
    assert_eq!(core.current_stuck_fix(open, now), Some(open));
    core.blocked = Some(EnvoyBlockReason::Waiting);
    core.apply_stuck_fix(core.current_stuck_fix(retry, now).unwrap());
    let (_, batch) = core.next_forward(now, &[]).expect("retry delay removed");
    assert_eq!(batch.len(), 1);
    assert!(core.pending.is_empty());
    core.pending.clear();
    core.note_pending(now);
    core.reconcile_attention(&mut attention, now).unwrap();
    assert!(attention.ordered_entries().is_empty());
}

#[test]
fn delete_pause_and_secret_rejection_never_submit_a_send() {
    for label in ["Delete", "Send"] {
        let dir = tempfile::tempdir().unwrap();
        let mut core = AppEnvoy::load(dir.path().into());
        core.settings.dry_run = false;
        let (worker, commands, _updates) = Worker::test_pair();
        core.worker = Some(worker);
        let mut raw = Draft::reply(
            ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            None,
            "Factual body".into(),
            "Requested".into(),
            1,
        );
        raw.manual_approval = false;
        raw.content_kind = crate::envoy::content::ContentKind::Factual;
        raw.auto_reply = Some(crate::envoy::auto_reply::Request {
            verified: Some(crate::envoy::auto_reply::Verified {
                revision: 0,
                thread: raw.thread_ts.clone(),
            }),
            ..Default::default()
        });
        let draft = core.queue().unwrap().create(raw).unwrap();
        core.queue()
            .unwrap()
            .schedule(&draft.id, Some(i64::MAX))
            .unwrap();
        core.panel_action(DraftAction::Pause(draft.id.clone()), false, |_| {
            panic!("no send")
        })
        .1
        .unwrap();
        assert!(core.drafts()[0].auto_at_ms.is_none());
        let mut attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
        core.reconcile_attention(&mut attention, 20).unwrap();
        let mut panel = DraftsPanel::default();
        panel.set_edit(&draft.id, "ghp_123456789012345678901234567890");
        let action = click(&core, &attention, &mut panel, label)
            .envoy_draft_action
            .unwrap();
        let result = core.panel_action(action, false, |_| panic!("no send")).1;
        assert_eq!(result.is_err(), label == "Send");
        assert!(!commands.try_iter().any(|w| matches!(w, Work::Send { .. })));
        if label == "Delete" {
            core.reconcile_attention(&mut attention, 30).unwrap();
            assert!(attention.ordered_entries().is_empty());
        }
    }
}

#[test]
fn attention_keyboard_never_approves_and_cooldown_is_shared_with_inbox() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let draft = pending(&mut core);
    let mut attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
    core.reconcile_attention(&mut attention, 20).unwrap();
    let mut panel = DraftsPanel::default();
    let ctx = egui::Context::default();
    for step in 0..15 {
        let key = [egui::Key::Tab, egui::Key::Enter, egui::Key::Space][step % 3];
        let mut response = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 900.0),
                )),
                events: [true, false]
                    .into_iter()
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    })
                    .collect(),
                ..Default::default()
            },
            |ui| {
                response = Some(crate::ui::agent_reports::rows_with_envoy(
                    ui,
                    attention.ordered_entries(),
                    attention.asks(),
                    &Default::default(),
                    20,
                    false,
                    Some(&mut crate::ui::agent_reports::EnvoyReview {
                        panel: &mut panel,
                        drafts: core.drafts(),
                        inbox: core.inbox(),
                        dry_run: true,
                    }),
                ));
            },
        );
        assert!(response.unwrap().envoy_draft_action.is_none());
        output.textures_delta.clear();
    }
    assert!(
        click(&core, &attention, &mut panel, "Send")
            .envoy_draft_action
            .is_some()
    );
    assert!(
        crate::ui::test_util::click_label("Send", |ui| panel.show(
            ui,
            core.drafts(),
            core.inbox(),
            true,
            None
        ))
        .is_none()
    );
    let mut panel = DraftsPanel::default();
    assert!(
        crate::ui::test_util::click_label("Send", |ui| panel.show(
            ui,
            core.drafts(),
            core.inbox(),
            true,
            None
        ))
        .is_some()
    );
    assert!(
        click(&core, &attention, &mut panel, "Send")
            .envoy_draft_action
            .is_none()
    );
    assert_eq!(core.drafts()[0].id, draft.id);
    assert_eq!(core.drafts()[0].status, DraftStatus::Pending);
}

mod ask_expiry {
    use super::*;

    const T0: i64 = 1_791_300_000_100;
    const DAY: i64 = 86_400_000;
    const MINUTE: i64 = 60_000;

    fn saved_ask(dir: &std::path::Path) {
        let mut report = crate::agent_reports::envoy::ask_report(
            "Still needed?",
            serde_json::json!({"thread": "C123:1791300000.1"}),
            T0,
        );
        report.envoy.as_mut().unwrap().notification_id = Some(9);
        Store::open(&dir.join(crate::agent_reports::FILE))
            .unwrap()
            .accept(report)
            .unwrap();
    }

    fn loaded(dir: &std::path::Path) -> (AppEnvoy, AttentionQueue) {
        saved_ask(dir);
        (
            AppEnvoy::load(dir.into()),
            AttentionQueue::load(dir.join(crate::attention::FILE)),
        )
    }

    #[test]
    fn startup_holds_idle_expiry_for_ten_minutes_without_a_poll() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, mut attention) = loaded(dir.path());
        let start = T0 + 4 * DAY;
        assert_eq!(core.sweep_asks(&mut attention, 3, start).unwrap(), None);
        assert_eq!(
            core.sweep_asks(&mut attention, 3, start + 5 * MINUTE)
                .unwrap(),
            None
        );
        assert_eq!(attention.ordered_entries().len(), 1);
        assert_eq!(
            core.sweep_asks(&mut attention, 3, start + 10 * MINUTE)
                .unwrap(),
            Some(vec![9])
        );
        assert!(attention.ordered_entries().is_empty());
        assert_eq!(attention.expired().len(), 1);
    }

    #[test]
    fn a_reply_that_came_in_while_closed_keeps_the_ask_open() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, mut attention) = loaded(dir.path());
        let start = T0 + 4 * DAY;
        assert_eq!(core.sweep_asks(&mut attention, 3, start).unwrap(), None);
        let reply = crate::envoy::channel::InboundEvent {
            channel_kind: "channel".into(),
            conversation: "C123".into(),
            ts: "1791472800.000001".into(), // two days after the ask
            thread_ts: Some("1791300000.100000".into()),
            user: "U2".into(),
            user_name: "Colleague".into(),
            text: "Still on it".into(),
            kind: crate::envoy::channel::EventKind::ThreadReply,
            permalink: None,
            email: None,
        };
        let mut inbox = core.inbox().clone();
        inbox.insert(reply.clone());
        core.merge_polled(inbox, vec![reply]);
        assert_eq!(
            core.sweep_asks(&mut attention, 3, start + MINUTE / 2)
                .unwrap(),
            None,
            "activity waits for the minute's sweep"
        );
        assert_eq!(
            core.sweep_asks(&mut attention, 3, start + MINUTE).unwrap(),
            Some(vec![]),
            "the first poll ended the hold, and the reply resets idle"
        );
        let report = attention.ordered_entries()[0].report.clone().unwrap();
        assert_eq!(attention.meta(&report).last_activity_ms, 1_791_472_800_000);
        assert_eq!(
            core.sweep_asks(&mut attention, 3, T0 + 5 * DAY).unwrap(),
            Some(vec![9])
        );
    }
}
