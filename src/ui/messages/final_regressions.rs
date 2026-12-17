//! The second review's concrete user sequences (n1–n4, n6, n7, n9).
use super::*;
use crate::messages::{KARL, Message, Snapshot};

fn msg(id: &str, from: &str, text: &str, parent: Option<&str>, at: i64) -> Message {
    Message {
        id: id.into(),
        from: from.into(),
        to: if from == KARL { "term:a" } else { KARL }.into(),
        kind: if from == KARL { "reply" } else { "question" }.into(),
        text: text.into(),
        reply_to: parent.map(str::to_owned),
        at_ms: at,
        ..Default::default()
    }
}
fn snapshot(messages: Vec<Message>) -> Snapshot {
    let mut s = Snapshot::default();
    s.messages = messages;
    s
}
fn update(p: &mut Panel, s: &Snapshot) {
    p.update(Arc::new(Model::from_snapshot(s.clone())));
}
fn raised(s: &mut Snapshot) {
    s.links.push(
        serde_json::from_value(serde_json::json!({"old":"term:old","new":"term:new","at_ms":20}))
            .unwrap(),
    );
}
fn ctx() -> egui::Context {
    let c = egui::Context::default();
    crate::ui::theme::install(&c);
    c
}
fn key(k: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}
fn run(p: &mut Panel, c: &egui::Context, dwarf: &str, events: Vec<egui::Event>) -> Vec<String> {
    let mut o = c.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(560., 760.),
            )),
            events,
            ..Default::default()
        },
        |ui| p.show(ui, dwarf, "Dvalin", false, 30),
    );
    let text = crate::ui::test_util::texts(&o);
    o.textures_delta.clear();
    text
}
fn focus(p: &mut Panel, c: &egui::Context, dwarf: &str) {
    run(p, c, dwarf, vec![]);
    c.memory_mut(|m| m.request_focus(p.input_id(dwarf)));
    run(p, c, dwarf, vec![]);
}
fn type_text(p: &mut Panel, c: &egui::Context, dwarf: &str, text: &str) {
    run(p, c, dwarf, vec![egui::Event::Text(text.into())]);
}
fn enter(p: &mut Panel, c: &egui::Context, dwarf: &str) {
    run(
        p,
        c,
        dwarf,
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
    );
}
fn sent(p: &Panel) -> Vec<(Option<&str>, &str)> {
    p.outbox
        .iter()
        .filter_map(|c| match c {
            Command::Send { parent, draft, .. } => Some((parent.as_deref(), draft.text.as_str())),
            _ => None,
        })
        .collect()
}

#[test]
fn follow_up_without_leaving_addresses_the_dwarfs_latest_words() {
    let c = ctx();
    let mut p = Panel::default();
    let q = msg(
        "M-1",
        "term:a",
        "Delete the old table?\n1. Yes\n2. No",
        None,
        1,
    );
    let mut s = snapshot(vec![q]);
    update(&mut p, &s);
    p.open("term:a", "M-1");
    run(&mut p, &c, "term:a", vec![]);
    run(
        &mut p,
        &c,
        "term:a",
        vec![key(egui::Key::Num1, egui::Modifiers::NONE)],
    );
    assert_eq!(sent(&p), vec![(Some("M-1"), "1. Yes")]);
    p.outbox.clear();
    p.saved("M-1", Ok("M-2".into()));
    s.messages.push(msg("M-2", KARL, "Yes", Some("M-1"), 2));
    let mut a = msg(
        "M-3",
        "term:a",
        "Deleted. I'll remove the backups next.",
        Some("M-2"),
        3,
    );
    a.kind = "answer".into();
    s.messages.push(a);
    update(&mut p, &s);
    focus(&mut p, &c, "term:a");
    type_text(&mut p, &c, "term:a", "No, keep them");
    enter(&mut p, &c, "term:a");
    assert_eq!(p.draft_key("term:a"), "M-1");
    assert_eq!(sent(&p), vec![(Some("M-3"), "No, keep them")]);
}

#[test]
fn finished_rows_target_the_dwarf_and_never_karls_own_words() {
    let mut p = Panel::default();
    let mut s = snapshot(vec![msg("M-1", KARL, "Clean up receipts", None, 1)]);
    update(&mut p, &s);
    p.open_thread("term:a", "M-1");
    assert_eq!(p.reply_target("term:a"), None);
    p.drafts.entry("M-1".into()).or_default().text = "Keep backups".into();
    p.submit("term:a", "M-1", p.reply_target("term:a"));
    assert_eq!(sent(&p), vec![(None, "Keep backups")]);
    p.saved("M-1", Ok("M-sent".into()));
    s.messages
        .push(msg("M-sent", KARL, "Keep backups", None, 2));
    let mut a = msg(
        "M-2",
        "term:a",
        "Done. Removing backups next.",
        Some("M-1"),
        2,
    );
    a.kind = "answer".into();
    s.messages.push(a);
    update(&mut p, &s);
    p.back("term:a");
    p.open_thread("term:a", "M-1");
    assert_eq!(p.reply_target("term:a"), Some("M-2".into()));
}

#[test]
fn an_open_question_keeps_priority_over_a_later_dwarf_message() {
    let mut p = Panel::default();
    let mut later = msg("M-2", "term:a", "Also this?", Some("M-1"), 2);
    // A later message can be in the same projection without closing a question via settlement.
    later.reply_to = None;
    update(
        &mut p,
        &snapshot(vec![msg("M-1", "term:a", "First?", None, 1), later]),
    );
    p.open("term:a", "M-1");
    assert_eq!(p.reply_target("term:a"), Some("M-1".into()));
}

#[test]
fn back_after_raise_survives_updates_and_digits_keep_typing() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = snapshot(vec![msg(
        "M-1",
        "term:old",
        "Delete?\n1. Yes\n2. No",
        None,
        1,
    )]);
    update(&mut p, &s);
    p.open("term:old", "M-1");
    raised(&mut s);
    update(&mut p, &s);
    assert!(!p.threads.contains_key("term:old"));
    p.back("term:new");
    focus(&mut p, &c, "term:new");
    type_text(&mut p, &c, "term:new", "Please add ");
    let draft = p.draft_key("term:new");
    for _ in 0..3 {
        update(&mut p, &s);
        run(&mut p, &c, "term:new", vec![]);
    }
    assert_eq!(p.thread_id("term:new"), None);
    assert_eq!(p.draft_key("term:new"), draft);
    run(
        &mut p,
        &c,
        "term:new",
        vec![
            key(egui::Key::Num1, egui::Modifiers::NONE),
            egui::Event::Text("1".into()),
        ],
    );
    run(
        &mut p,
        &c,
        "term:new",
        vec![
            key(egui::Key::Num0, egui::Modifiers::NONE),
            egui::Event::Text("0".into()),
        ],
    );
    assert_eq!(p.drafts[&draft].text, "Please add 10");
    assert!(sent(&p).is_empty());
}

#[test]
fn raise_moves_new_draft_and_pending_ownership_only_once() {
    let mut p = Panel::default();
    let mut s = snapshot(vec![msg("M-1", "term:old", "Which?", None, 1)]);
    update(&mut p, &s);
    let key = p.draft_key("term:old");
    p.drafts.entry(key.clone()).or_default().text = "Brief".into();
    p.submit("term:old", &key, None);
    raised(&mut s);
    for _ in 0..3 {
        update(&mut p, &s);
    }
    assert!(!p.draft_owners.contains_key("term:old"));
    assert_eq!(p.pending.len(), 1);
    assert_eq!(p.draft_key("term:new"), key);
    p.saved(&key, Err("disk full".into()));
    assert_eq!(p.drafts[&key].text, "Brief");
    p.drafts.get_mut(&key).unwrap().text.clear();
    for _ in 0..3 {
        update(&mut p, &s);
    }
    assert!(p.pending.is_empty());
    assert!(p.drafts[&key].text.is_empty());
}

#[test]
fn reopening_a_finished_row_reveals_its_draft() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = snapshot(vec![
        msg("M-1", "term:a", "First?", None, 1),
        msg("M-2", KARL, "Yes", Some("M-1"), 2),
        msg("M-3", "term:a", "Second?", Some("M-2"), 3),
    ]);
    update(&mut p, &s);
    p.open("term:a", "M-3");
    p.drafts.entry("M-3".into()).or_default().text = "A long half-written answer".into();
    s.settled.insert(
        "M-3".into(),
        serde_json::from_value(serde_json::json!({"id":"M-3","at_ms":5,"in_chat":true})).unwrap(),
    );
    update(&mut p, &s);
    p.back("term:a");
    p.open_thread("term:a", "M-1");
    let shown = run(&mut p, &c, "term:a", vec![]);
    assert_eq!(p.draft_key("term:a"), "M-3");
    assert!(shown.iter().any(|t| t.contains("half-written")));
}

#[test]
fn typing_after_enter_starts_a_new_draft_before_save_finishes() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = snapshot(vec![msg("M-1", "term:a", "Which?", None, 1)]);
    update(&mut p, &s);
    p.open("term:a", "M-1");
    focus(&mut p, &c, "term:a");
    type_text(&mut p, &c, "term:a", "Per order");
    enter(&mut p, &c, "term:a");
    type_text(&mut p, &c, "term:a", "And");
    assert_eq!(p.drafts["M-1"].text, "And");
    p.saved("M-1", Ok("M-2".into()));
    s.messages
        .push(msg("M-2", KARL, "Per order", Some("M-1"), 2));
    update(&mut p, &s);
    type_text(&mut p, &c, "term:a", " ship it");
    assert_eq!(p.drafts["M-1"].text, "And ship it");
    assert_eq!(sent(&p), vec![(Some("M-1"), "Per order")]);
}

#[test]
fn a_failed_send_restores_the_sent_draft_without_losing_new_typing() {
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![msg("M-1", "term:a", "Which?", None, 1)]),
    );
    p.drafts.insert(
        "M-1".into(),
        Draft {
            text: "First".into(),
            pictures: vec!["receipt.png".into()],
        },
    );
    p.submit("term:a", "M-1", Some("M-1".into()));
    p.drafts.get_mut("M-1").unwrap().text = "Second".into();
    p.saved("M-1", Err("Disk full".into()));
    assert_eq!(p.drafts["M-1"].text, "First\nSecond");
    assert_eq!(p.drafts["M-1"].pictures.len(), 1);
    assert!(!p.busy("M-1"));
}

#[test]
fn only_the_trailing_parenthesized_recommended_marker_is_metadata() {
    assert_eq!(
        choices::clean("2. Per line (recommended)"),
        ("2. Per line", true)
    );
    for label in [
        "2. The one Frode recommended",
        "2. (Recommended) Per line",
        "2. Per line recommended",
        "2. Per line (recommended approach)",
        "2. rekommenderad 🦊",
        "2. recommended approach",
    ] {
        assert_eq!(choices::clean(label), (label, false));
    }
    for marker in ["(Recommended)", "(RECOMMENDED)", "(rEcOmMeNdEd)"] {
        let option = format!("2. Per line {marker}");
        assert_eq!(choices::clean(&option), ("2. Per line", true));
    }
    let c = ctx();
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![msg(
            "M-1",
            "term:a",
            "Which?\n1. Mine\n2. The one Frode recommended",
            None,
            1,
        )]),
    );
    p.open("term:a", "M-1");
    run(&mut p, &c, "term:a", vec![]);
    run(
        &mut p,
        &c,
        "term:a",
        vec![key(egui::Key::Num2, egui::Modifiers::NONE)],
    );
    assert_eq!(
        sent(&p),
        vec![(Some("M-1"), "2. The one Frode recommended")]
    );
}

#[test]
fn modified_digits_never_answer() {
    let c = ctx();
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![msg(
            "M-1",
            "term:a",
            "Deploy?\n1. Yes\n2. No",
            None,
            1,
        )]),
    );
    p.open("term:a", "M-1");
    run(&mut p, &c, "term:a", vec![]);
    for modifiers in [
        egui::Modifiers::SHIFT,
        egui::Modifiers::ALT,
        egui::Modifiers::CTRL,
        egui::Modifiers::COMMAND,
    ] {
        run(&mut p, &c, "term:a", vec![key(egui::Key::Num1, modifiers)]);
        assert!(sent(&p).is_empty());
    }
    run(
        &mut p,
        &c,
        "term:a",
        vec![key(egui::Key::Num1, egui::Modifiers::NONE)],
    );
    assert_eq!(sent(&p).len(), 1);
}

#[test]
fn an_open_picker_does_not_lock_send_and_its_picture_goes_to_the_next_draft() {
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![msg("M-1", "term:a", "Which?", None, 1)]),
    );
    p.drafts.entry("M-1".into()).or_default().text = "Per order".into();
    p.attach(Command::Pick { key: "M-1".into() });
    assert!(!p.busy("M-1"));
    p.submit("term:a", "M-1", Some("M-1".into()));
    p.picked("M-1", Ok(Some("receipt.png".into())));
    assert_eq!(p.pending["M-1"].pictures.len(), 0);
    assert_eq!(p.drafts["M-1"].pictures.len(), 1);
    assert!(p.drafts["M-1"].text.is_empty());
    // A picker completion must not release another paste/drop still being decoded.
    p.attach(Command::Paste { key: "M-1".into() });
    p.picked("M-1", Ok(None));
    assert_eq!(p.attaching["M-1"], 1);
}

#[test]
fn stopped_reader_unlocks_work_without_resending_and_preserves_new_drafts() {
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![msg("M-1", "term:a", "Which?", None, 1)]),
    );
    p.drafts.entry("M-1".into()).or_default().text = "Unconfirmed".into();
    p.submit("term:a", "M-1", Some("M-1".into()));
    p.outbox.clear();
    p.drafts.get_mut("M-1").unwrap().text = "Next".into();
    p.attach(Command::Paste { key: "M-1".into() });
    p.outbox.clear();
    p.reader_stopped(true);
    assert!(!p.busy("M-1"));
    assert_eq!(p.drafts["M-1"].text, "Unconfirmed\nNext");
    assert!(p.outbox.is_empty());
    p.submit("term:a", "M-1", Some("M-1".into()));
    p.saved("M-1", Ok("M-2".into()));
    p.drafts.get_mut("M-1").unwrap().text = "New".into();
    p.outbox.clear();
    p.reader_stopped(true);
    assert_eq!(p.drafts["M-1"].text, "New");
    assert!(!p.busy("M-1"));
    assert!(p.outbox.is_empty());
}

#[test]
fn a_reader_restart_keeps_commands_not_yet_dispatched_locked_until_saved() {
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![msg("M-1", "term:a", "Which?", None, 1)]),
    );
    p.drafts.entry("M-1".into()).or_default().text = "Yes".into();
    p.submit("term:a", "M-1", Some("M-1".into()));
    p.attach(Command::Paste {
        key: "new:term:a".into(),
    });
    p.reader_stopped(true);
    assert!(p.busy("M-1"));
    assert!(p.busy("new:term:a"));
    assert!(p.drafts["M-1"].text.is_empty());
    assert_eq!(sent(&p), vec![(Some("M-1"), "Yes")]);
    p.outbox.clear();
    p.reader_stopped(true);
    assert!(!p.busy("M-1"));
    assert!(!p.busy("new:term:a"));
    assert_eq!(p.drafts["M-1"].text, "Yes");
}

#[test]
fn repeated_reader_failures_do_not_repeat_the_error_notice() {
    let mut p = Panel::default();
    p.reader_stopped(true);
    assert!(
        p.error
            .as_deref()
            .is_some_and(|e| e.contains("Messages stopped"))
    );
    p.reader_ready();
    assert!(p.error.is_none());
    p.reader_stopped(false);
    assert!(p.error.is_none());
    p.error = Some("This picture could not be read".into());
    p.reader_ready();
    assert_eq!(p.error.as_deref(), Some("This picture could not be read"));
}

#[test]
fn mixed_case_recommended_option_is_shown_and_sent_without_the_marker() {
    let c = ctx();
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![msg(
            "M-1",
            "term:a",
            "Which?\n1. Per order\n2. Per line (Recommended)",
            None,
            1,
        )]),
    );
    p.open("term:a", "M-1");
    let shown = run(&mut p, &c, "term:a", vec![]);
    assert!(shown.iter().any(|text| text.contains("recommended")));
    run(
        &mut p,
        &c,
        "term:a",
        vec![key(egui::Key::Num2, egui::Modifiers::NONE)],
    );
    assert_eq!(sent(&p), vec![(Some("M-1"), "2. Per line")]);
}

fn follow_up_history() -> Snapshot {
    let mut answer = msg("M-3", "term:a", "Deleted.", Some("M-2"), 3);
    answer.kind = "answer".into();
    snapshot(vec![
        msg("M-1", "term:a", "Delete the old table?", None, 1),
        msg("M-2", KARL, "Yes", Some("M-1"), 2),
        answer,
    ])
}
fn another_question(s: &mut Snapshot) {
    s.messages.push(msg(
        "M-4",
        "term:a",
        "Delete the production backups?\n1. Yes\n2. No",
        Some("M-2"),
        4,
    ));
}

#[test]
fn incoming_question_cannot_retarget_the_sentence_being_typed() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = follow_up_history();
    update(&mut p, &s);
    p.open("term:a", "M-1");
    focus(&mut p, &c, "term:a");
    type_text(&mut p, &c, "term:a", "Yes, and clean the logs too");
    another_question(&mut s);
    update(&mut p, &s);
    let shown = run(&mut p, &c, "term:a", vec![]);
    assert!(shown.iter().any(|t| t == "Reply to: Deleted."));
    assert_eq!(p.reply_target("term:a").as_deref(), Some("M-3"));
    enter(&mut p, &c, "term:a");
    assert_eq!(sent(&p), vec![(Some("M-3"), "Yes, and clean the logs too")]);
}

#[test]
fn old_draft_reopens_its_original_question_without_new_question_shortcuts() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = follow_up_history();
    another_question(&mut s);
    update(&mut p, &s);
    p.drafts.entry("M-1".into()).or_default().text = "Yes, but".into();
    p.open_thread("term:a", "M-1");
    let shown = run(&mut p, &c, "term:a", vec![]);
    assert!(shown.iter().any(|t| t == "Reply to: Delete the old table?"));
    run(
        &mut p,
        &c,
        "term:a",
        vec![key(egui::Key::Num2, egui::Modifiers::NONE)],
    );
    assert!(sent(&p).is_empty());
    focus(&mut p, &c, "term:a");
    enter(&mut p, &c, "term:a");
    assert_eq!(sent(&p), vec![(Some("M-1"), "Yes, but")]);
}

#[test]
fn picture_draft_keeps_its_target_when_reopened_after_a_raise() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = follow_up_history();
    update(&mut p, &s);
    p.open("term:a", "M-1");
    p.picked("M-1", Ok(Some("receipt.png".into())));
    another_question(&mut s);
    s.links.push(
        serde_json::from_value(serde_json::json!({"old":"term:a","new":"term:new","at_ms":20}))
            .unwrap(),
    );
    update(&mut p, &s);
    p.back("term:new");
    p.open_thread("term:new", "M-1");
    assert_eq!(p.reply_target("term:new").as_deref(), Some("M-3"));
    focus(&mut p, &c, "term:new");
    enter(&mut p, &c, "term:new");
    assert!(p.outbox.iter().any(|command| matches!(command, Command::Send { dwarf, parent, draft, .. }
        if dwarf == "term:new" && parent.as_deref() == Some("M-3") && draft.pictures == vec![PathBuf::from("receipt.png")])));
}

#[test]
fn emptying_a_draft_releases_its_target_and_a_send_failure_restores_it() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = follow_up_history();
    update(&mut p, &s);
    p.open("term:a", "M-1");
    focus(&mut p, &c, "term:a");
    type_text(&mut p, &c, "term:a", "Old follow-up");
    another_question(&mut s);
    update(&mut p, &s);
    p.drafts.get_mut("M-1").unwrap().text.clear();
    run(&mut p, &c, "term:a", vec![]);
    assert!(!p.draft_targets.contains_key("M-1"));
    type_text(&mut p, &c, "term:a", "Do not delete backups");
    enter(&mut p, &c, "term:a");
    assert_eq!(sent(&p), vec![(Some("M-4"), "Do not delete backups")]);
    p.outbox.clear();
    p.saved("M-1", Err("Disk is full".into()));
    s.messages.push(msg(
        "M-5",
        "term:a",
        "Delete another table?",
        Some("M-4"),
        5,
    ));
    update(&mut p, &s);
    assert_eq!(p.reply_target("term:a").as_deref(), Some("M-4"));
    p.back("term:a");
    p.open_thread("term:a", "M-1");
    assert_eq!(p.reply_target("term:a").as_deref(), Some("M-4"));
}

#[test]
fn returned_window_keeps_another_dwarfs_typing_focus_until_open_is_clicked() {
    let c = ctx();
    c.enable_accesskit();
    let mut p = Panel::default();
    update(
        &mut p,
        &snapshot(vec![
            msg("M-1", "term:old", "Resume?", None, 1),
            msg("M-2", "term:b", "Which?", None, 2),
        ]),
    );
    p.open("term:b", "M-2");
    focus(&mut p, &c, "term:b");
    type_text(&mut p, &c, "term:b", "At least ");
    p.set_returned("term:old", true);
    let render = |p: &mut Panel, events| {
        c.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                ui.columns(2, |cols| {
                    p.show(&mut cols[0], "term:b", "Balin", false, 30);
                    p.show(&mut cols[1], "term:old", "Tova", true, 30);
                });
            },
        )
    };
    let mut output = render(
        &mut p,
        vec![
            egui::Event::Text("2 copies".into()),
            key(egui::Key::Num2, egui::Modifiers::NONE),
        ],
    );
    let shown = crate::ui::test_util::texts(&output);
    assert!(shown.iter().any(|t| t == "Tova is back."));
    assert!(
        !shown
            .iter()
            .any(|t| t == "Ask the ghost" || t == "Bring Tova back")
    );
    assert_eq!(p.drafts["M-2"].text, "At least 2 copies");
    assert!(c.memory(|m| m.has_focus(p.input_id("term:b"))));
    assert!(p.outbox.is_empty());
    output.textures_delta.clear();
    for _ in 0..3 {
        output = render(&mut p, vec![]);
        output.textures_delta.clear();
    }
    let pos = crate::ui::test_util::visible_text_center(&output, "Open").expect("Open button");
    let mut hover = render(&mut p, vec![egui::Event::PointerMoved(pos)]);
    hover.textures_delta.clear();
    for pressed in [true, false] {
        let mut output = render(
            &mut p,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        output.textures_delta.clear();
    }
    assert!(matches!(p.outbox.as_slice(), [Command::OpenRaised(dwarf)] if dwarf == "term:old"));
}

#[test]
fn broken_picture_is_not_requested_after_recovery_or_leaving_the_pane() {
    let c = ctx();
    let path = PathBuf::from("poison.png");
    let mut p = Panel::default();
    update(&mut p, &follow_up_history());
    p.open("term:a", "M-1");
    p.picked("M-1", Ok(Some(path.clone())));
    run(&mut p, &c, "term:a", vec![]);
    assert!(matches!(p.outbox.as_slice(), [Command::Load(p)] if p == &path));
    p.outbox.clear();
    p.image_ready(&c, path.clone(), Err("Could not read this picture.".into()));
    p.reader_stopped(true);
    p.reader_ready();
    p.back("term:a");
    for _ in 0..3 {
        run(&mut p, &c, "term:a", vec![]);
    }
    p.open_thread("term:a", "M-1");
    let shown = run(&mut p, &c, "term:a", vec![]);
    assert!(shown.iter().any(|t| t == "Could not read this picture."));
    assert!(p.outbox.is_empty());
}

#[test]
fn a_drop_pins_the_target_before_background_attachment_finishes() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = follow_up_history();
    update(&mut p, &s);
    p.open("term:a", "M-1");
    p.attach(Command::Attach {
        key: "M-1".into(),
        path: "receipt.png".into(),
    });
    another_question(&mut s);
    update(&mut p, &s);
    run(&mut p, &c, "term:a", vec![]);
    assert_eq!(p.reply_target("term:a").as_deref(), Some("M-3"));
    p.attached("M-1", Ok(Some("saved-receipt.png".into())));
    p.submit("term:a", "M-1", p.reply_target("term:a"));
    assert_eq!(sent(&p), vec![(Some("M-3"), "")]);
}

#[test]
fn a_targetless_draft_names_the_new_message_even_after_a_question_arrives() {
    let c = ctx();
    let mut p = Panel::default();
    let mut s = snapshot(vec![msg("M-1", KARL, "Check the receipts", None, 1)]);
    update(&mut p, &s);
    p.select("term:a");
    p.open("term:a", "M-1");
    focus(&mut p, &c, "term:a");
    type_text(&mut p, &c, "term:a", "Also check the logs");
    s.messages
        .push(msg("M-2", "term:a", "Which receipts?", Some("M-1"), 2));
    update(&mut p, &s);
    let shown = run(&mut p, &c, "term:a", vec![]);
    assert!(
        shown.iter().any(|t| t == "New message to Dvalin"),
        "{shown:?}"
    );
    assert!(!shown.iter().any(|t| t == "Reply to: "));
    enter(&mut p, &c, "term:a");
    assert_eq!(sent(&p), vec![(None, "Also check the logs")]);
}

#[test]
fn a_saved_targetless_message_opens_its_thread_only_while_the_view_stays_put() {
    for model_first in [false, true] {
        let c = ctx();
        let mut p = Panel::default();
        let mut s = snapshot(vec![msg("M-1", KARL, "Check the receipts", None, 1)]);
        update(&mut p, &s);
        p.select("term:a");
        p.open("term:a", "M-1");
        focus(&mut p, &c, "term:a");
        type_text(&mut p, &c, "term:a", "Also check the logs");
        enter(&mut p, &c, "term:a");
        s.messages
            .push(msg("M-sent", KARL, "Also check the logs", None, 3));
        if model_first {
            update(&mut p, &s);
            assert_eq!(p.thread_id("term:a"), Some("M-1"));
            p.saved("M-1", Ok("M-sent".into()));
        } else {
            p.saved("M-1", Ok("M-sent".into()));
            assert_eq!(p.thread_id("term:a"), Some("M-1"));
            update(&mut p, &s);
        }
        assert_eq!(p.thread_id("term:a"), Some("M-sent"));
        let shown = run(&mut p, &c, "term:a", vec![]);
        assert!(shown.iter().any(|t| t == "Also check the logs"));
        assert!(p.pending.is_empty());
    }
}

#[test]
fn a_saved_targetless_message_never_reopens_a_view_karl_has_left() {
    for navigation in [
        "back",
        "thread",
        "dwarf",
        "dwarf_return",
        "return",
        "tab",
        "typing",
        "typing_cleared",
        "picture",
        "deselected",
    ] {
        for model_first in [false, true] {
            let c = ctx();
            let mut p = Panel::default();
            let mut s = snapshot(vec![
                msg("M-1", KARL, "Check the receipts", None, 1),
                msg("M-other", "term:a", "Ship it?", None, 2),
            ]);
            update(&mut p, &s);
            p.select("term:a");
            p.open("term:a", "M-1");
            focus(&mut p, &c, "term:a");
            type_text(&mut p, &c, "term:a", "Also check the logs");
            enter(&mut p, &c, "term:a");
            s.messages
                .push(msg("M-sent", KARL, "Also check the logs", None, 3));
            // Karl can leave after either half of the save acknowledgement.
            if model_first {
                update(&mut p, &s);
            } else {
                p.saved("M-1", Ok("M-sent".into()));
            }
            match navigation {
                "back" => p.back("term:a"),
                "thread" => p.open("term:a", "M-other"),
                "dwarf" => p.select("term:b"),
                "dwarf_return" => {
                    p.select("term:b");
                    p.select("term:a");
                }
                "deselected" => p.select(""),
                "return" => {
                    p.back("term:a");
                    p.open("term:a", "M-1");
                }
                "tab" => {
                    p.set_active(false);
                    p.set_active(true);
                }
                "typing" => type_text(&mut p, &c, "term:a", "Keep this draft"),
                "typing_cleared" => {
                    type_text(&mut p, &c, "term:a", "Keep this draft");
                    p.drafts.get_mut("M-1").unwrap().text.clear();
                    run(&mut p, &c, "term:a", vec![]);
                }
                "picture" => p.attach(Command::Pick { key: "M-1".into() }),
                _ => unreachable!(),
            }
            let selected = p.selected.clone();
            let thread = p.thread_id("term:a").map(str::to_owned);
            let focused = c.memory(|m| m.focused());
            if model_first {
                p.saved("M-1", Ok("M-sent".into()));
            } else {
                update(&mut p, &s);
            }
            assert_eq!(p.thread_id("term:a"), thread.as_deref(), "{navigation}");
            assert_eq!(p.selected, selected, "{navigation}");
            assert_eq!(c.memory(|m| m.focused()), focused, "{navigation}");
            if navigation == "typing" {
                assert_eq!(p.drafts["M-1"].text, "Keep this draft");
            }
        }
    }
}
