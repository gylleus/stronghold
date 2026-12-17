use super::*;
use crate::{
    attention::{
        dismissals::Dismissals,
        needs::{NeedsSummary, NeedsTarget},
    },
    messages::{Message, Snapshot, State},
};

fn message(id: &str, text: &str) -> Message {
    Message {
        id: id.into(),
        from: "term:dvalin".into(),
        to: "Karl".into(),
        kind: "question".into(),
        text: text.into(),
        at_ms: 10,
        ..Default::default()
    }
}
fn model(messages: Vec<Message>) -> Arc<Model> {
    let mut snapshot = Snapshot::default();
    snapshot.messages = messages;
    Arc::new(Model::from_snapshot(snapshot))
}

#[test]
fn two_questions_remain_independent_and_chat_settles_only_its_thread() {
    use crate::{
        agent_reports::Report,
        history::{Event, Kind},
        messages::Store,
        review::Origin,
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.import(&[]).unwrap();
    for (time, text) in [(1, "First?"), (2, "Second?")] {
        let report = Report::new(
            &serde_json::json!({"kind":"question", "summary":text}),
            Origin {
                terminal_handle: Some("dvalin".into()),
                ..Default::default()
            },
            time,
        )
        .unwrap();
        store
            .import(&[Event::report(&report, Kind::Report, time)])
            .unwrap();
    }
    let before = Model::from_snapshot(store.read().unwrap());
    assert_eq!(before.open.len(), 2);
    store.reply("M-1", "Yes", vec![], 3).unwrap();
    let after = Model::from_snapshot(store.read().unwrap());
    assert_eq!(after.open.len(), 1);
    assert_eq!(after.open[0].id, "M-2");
    assert_eq!(after.thread("M-1").unwrap().state, State::WaitsOnDwarf);
    store.settle("M-2", 4, true).unwrap();
    let after = Model::from_snapshot(store.read().unwrap());
    assert!(after.open.is_empty());
    assert!(after.thread("M-2").unwrap().settled_in_chat);
}

#[test]
fn dismissal_only_hides_needs_and_keeps_navigation_at_the_message() {
    let model = model(vec![message("q1", "First?"), message("q2", "Second?")]);
    let mut all = NeedsSummary::default();
    let mut dismissed = Dismissals::default();
    model::merge_needs(&mut all, &model, None, &dismissed, 1_797_000_001_000);
    assert_eq!(all.items.len(), 2);
    assert!(matches!(&all.items[0].target, NeedsTarget::Message { id, .. } if id == "q1"));
    let dir = tempfile::tempdir().unwrap();
    dismissed
        .dismiss(&dir.path().join("dismissals"), &all.items[0])
        .unwrap();
    let mut again = NeedsSummary::default();
    model::merge_needs(&mut again, &model, None, &dismissed, 1_797_000_001_000);
    assert_eq!(again.visible().items.len(), 1);
    assert_eq!(model.dwarf("term:dvalin").unwrap().waiting.len(), 2);
}

#[test]
fn unread_is_new_incoming_only_and_opening_clears_the_dot() {
    let mut panel = Panel::default();
    panel.update(model(vec![message("q1", "Old?")]));
    assert!(!panel.unread("term:dvalin"));
    panel.select("term:other");
    panel.update(model(vec![message("q1", "Old?"), message("q2", "New?")]));
    assert!(panel.unread("term:dvalin"));
    panel.open("term:dvalin", "q2");
    panel.mark_seen("term:dvalin");
    assert!(!panel.unread("term:dvalin"));
    let mut reply = message("r", "Yes");
    reply.kind = "reply".into();
    reply.from = "Karl".into();
    reply.to = "term:dvalin".into();
    panel.update(model(vec![
        message("q1", "Old?"),
        message("q2", "New?"),
        reply,
    ]));
    assert!(!panel.unread("term:dvalin"));
}

#[test]
fn failed_and_in_flight_sends_preserve_independent_drafts() {
    let mut panel = Panel::default();
    panel.update(model(vec![
        message("q1", "First?"),
        message("q2", "Second?"),
    ]));
    panel.drafts.insert(
        "q1".into(),
        Draft {
            text: "one".into(),
            ..Default::default()
        },
    );
    panel.drafts.insert(
        "q2".into(),
        Draft {
            text: "two".into(),
            ..Default::default()
        },
    );
    panel.submit("term:dvalin", "q1", Some("q1".into()));
    panel.submit("term:dvalin", "q1", Some("q1".into()));
    assert_eq!(panel.outbox.len(), 1);
    panel.saved("q1", Err("Disk full".into()));
    assert_eq!(panel.drafts["q1"].text, "one");
    panel.submit("term:dvalin", "q1", Some("q1".into()));
    panel.drafts.get_mut("q1").unwrap().text = "new draft".into();
    panel.saved("q1", Ok("r".into()));
    assert_eq!(panel.drafts["q1"].text, "new draft");
    assert_eq!(panel.drafts["q2"].text, "two");
}

#[test]
fn choices_reuse_number_lexer_without_eating_ambiguous_prose() {
    for text in [
        "Which?\n1. Per order (recommended)\n2) Per line",
        "Which? 1. Per order (recommended) 2) Per line",
    ] {
        let choices = choices::parse(text).unwrap();
        assert_eq!(choices.question, "Which?");
        assert_eq!(
            choices.options,
            ["1. Per order (recommended)", "2. Per line"]
        );
    }
    for text in [
        "Which?",
        "1. Only",
        "1. One\n3. Three",
        "1. One\n2. Two\nAnother paragraph",
        "Version 1. released 2. today",
        "1. One  description\n2. Two",
        "```\n1. One\n2. Two\n```",
    ] {
        assert!(choices::parse(text).is_none(), "{text}");
    }
}

#[test]
fn delivery_words_and_zero_age_are_explicit() {
    for (stage, words) in [
        ("sent", "Reads it at the next step"),
        ("prompt", "Waits for the prompt above"),
        ("lost", "Waits until Dagny is raised"),
        ("dead", "Dagny is gone"),
        ("unverified", "Can't confirm this is still Dagny's session."),
    ] {
        let d = serde_json::from_value(serde_json::json!({"id":"r", "at_ms":1,"stage":stage,"attempts":1,"retry_at_ms":0,"read_at_ms":null})).unwrap();
        assert_eq!(model::delivery(Some(&d), "Dagny"), words);
    }
    assert_eq!(model::age(10, 10), "just now");
    assert_eq!(model::age(10, 20), "just now");
}

#[test]
fn card_waiting_reasons_use_shared_board_wording_without_an_override() {
    for (stage, words) in [
        ("backlog", "Saved on the card until work starts."),
        ("to_do", "Saved on the card until work starts."),
        ("done", "Saved as a note. The card is done."),
        ("no_owner", "Waits for someone to own the card."),
        ("card_unavailable", "The card is gone, so this wasn't sent."),
    ] {
        let d = serde_json::from_value(serde_json::json!({"id":"r", "at_ms":1,"stage":stage,"attempts":0,"retry_at_ms":0,"read_at_ms":null})).unwrap();
        assert_eq!(model::delivery(Some(&d), "Dagny"), words);
        assert!(!d.can_send_anyway(), "{stage}");
    }
}

fn frame(
    panel: &mut Panel,
    ctx: &egui::Context,
    dead: bool,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(560.0, 760.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            panel.show(ui, "term:dvalin", "Dvalin", dead, 20);
        },
    );
    output.textures_delta.clear();
    output
}

#[test]
fn digit_answers_the_open_thread_but_never_a_dead_dwarf() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    panel.update(model(vec![message(
        "q1",
        "Which?\n1. Per order\n2. Per line",
    )]));
    panel.open("term:dvalin", "q1");
    let _ = frame(&mut panel, &ctx, false, vec![]);
    let key = || egui::Event::Key {
        key: egui::Key::Num2,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = frame(&mut panel, &ctx, false, vec![key()]);
    assert!(
        matches!(panel.outbox.last(), Some(Command::Send { parent: Some(id), draft, .. }) if id == "q1" && draft.text == "2. Per line")
    );
    panel.outbox.clear();
    panel.pending.clear();
    let _ = frame(&mut panel, &ctx, true, vec![key()]);
    assert!(panel.outbox.is_empty());
}

#[test]
fn notification_and_resumed_identity_keep_the_exact_thread() {
    let mut snapshot = Snapshot::default();
    snapshot.messages = vec![message("q1", "First?"), message("q2", "Second?")];
    snapshot.links.push(serde_json::from_value(serde_json::json!({"old":"term:dvalin", "new":"term:raised", "old_session":null, "new_session":null, "at_ms":20})).unwrap());
    let model = Model::from_snapshot(snapshot);
    assert_eq!(
        model.notice("message:q1", "ignored"),
        Some(("term:raised", "q1"))
    );
    assert_eq!(
        model.notice("dvalin", "Second?"),
        Some(("term:raised", "q2"))
    );
    assert_eq!(model.dwarf("term:dvalin").unwrap().waiting.len(), 2);
}

fn text_position(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
    fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
            _ => None,
        }
    }
    output.shapes.iter().find_map(|s| find(&s.shape, text))
}
fn click(panel: &mut Panel, ctx: &egui::Context, text: &str) {
    let _ = frame(panel, ctx, false, vec![]);
    let output = frame(panel, ctx, false, vec![]);
    let pos = text_position(&output, text).unwrap_or_else(|| panic!("missing {text}"));
    for pressed in [true, false] {
        let _ = frame(
            panel,
            ctx,
            false,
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
    }
}

#[test]
fn inbox_opens_in_place_and_next_keeps_the_other_question() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    let first = message("q1", "First?");
    let second = message("q2", "Second?");
    panel.update(model(vec![first.clone(), second.clone()]));
    let _ = frame(&mut panel, &ctx, false, vec![]);
    click(&mut panel, &ctx, "First?");
    assert_eq!(panel.thread_id("term:dvalin"), Some("q1"));
    let mut reply = message("r", "Yes");
    reply.kind = "reply".into();
    reply.from = "Karl".into();
    reply.to = "term:dvalin".into();
    reply.reply_to = Some("q1".into());
    panel.update(model(vec![first, second, reply]));
    click(&mut panel, &ctx, "Next");
    assert_eq!(panel.thread_id("term:dvalin"), Some("q2"));
    click(&mut panel, &ctx, "Back");
    assert!(panel.thread_id("term:dvalin").is_none());
}

#[test]
fn send_anyway_is_only_an_eligible_single_message_action() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    let mut snapshot = Snapshot::default();
    let mut reply = message("r", "Per order");
    reply.kind = "reply".into();
    reply.from = "Karl".into();
    reply.to = "term:dvalin".into();
    reply.reply_to = Some("q".into());
    snapshot.messages = vec![message("q", "Which?"), reply];
    let mut value = serde_json::json!({"id":"r", "at_ms":20, "stage":"unverified", "attempts":0, "retry_at_ms":0, "read_at_ms":null});
    snapshot
        .deliveries
        .insert("r".into(), serde_json::from_value(value.clone()).unwrap());
    panel.update(Arc::new(Model::from_snapshot(snapshot.clone())));
    panel.open("term:dvalin", "q");
    assert!(text_position(&frame(&mut panel, &ctx, false, vec![]), "Send anyway").is_none());
    value["anyway"] = serde_json::json!({"target":{"handle":"dvalin", "agent":"codex", "incarnation_id":"fixture"},"worktree":"/tmp/fixture", "started":1,"approved_at":null,"attempted_at":null});
    snapshot
        .deliveries
        .insert("r".into(), serde_json::from_value(value.clone()).unwrap());
    panel.update(Arc::new(Model::from_snapshot(snapshot.clone())));
    click(&mut panel, &ctx, "Send anyway");
    click(&mut panel, &ctx, "Send anyway");
    assert_eq!(
        panel
            .outbox
            .iter()
            .filter(|c| matches!(c, Command::SendAnyway(id) if id == "r"))
            .count(),
        1
    );
    assert!(text_position(&frame(&mut panel, &ctx, true, vec![]), "Send anyway").is_none());
    panel.delivery_override_allowed = false;
    assert!(text_position(&frame(&mut panel, &ctx, false, vec![]), "Send anyway").is_none());
    panel.delivery_override_allowed = true;
    for stage in [
        "backlog",
        "to_do",
        "done",
        "no_owner",
        "card_unavailable",
        "no_receipt",
        "multiple_receipts",
        "prompt",
        "draft",
        "dead",
        "lost",
        "closed_before_answer",
    ] {
        value["stage"] = stage.into();
        snapshot
            .deliveries
            .insert("r".into(), serde_json::from_value(value.clone()).unwrap());
        panel.update(Arc::new(Model::from_snapshot(snapshot.clone())));
        assert!(
            text_position(&frame(&mut panel, &ctx, false, vec![]), "Send anyway").is_none(),
            "{stage}"
        );
    }
}

#[test]
fn shared_closing_answer_is_visible_in_both_threads_and_old_reports_stay_finished() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let mut file = std::fs::File::create(dir.path().join(crate::messages::FILE)).unwrap();
    let mut q1 = message("q1", "First?");
    q1.at_ms = 1;
    let mut q2 = message("q2", "Second?");
    q2.at_ms = 2;
    let reply = |id: &str, parent: &str| Message {
        id: id.into(),
        from: "Karl".into(),
        to: "term:dvalin".into(),
        kind: "reply".into(),
        text: "Yes".into(),
        reply_to: Some(parent.into()),
        at_ms: 3,
        ..Default::default()
    };
    let answer = Message {
        id: "answer".into(),
        reply_to: Some("r1".into()),
        kind: "answer".into(),
        at_ms: 4,
        ..message("answer", "Both are done.")
    };
    for message in [
        q1,
        q2,
        reply("r1", "q1"),
        reply("r2", "q2"),
        answer,
        message("old", "Earlier?"),
        message("closed", "Still waiting?"),
    ] {
        let mut value = serde_json::to_value(message).unwrap();
        value["type"] = "message".into();
        writeln!(file, "{value}").unwrap();
    }
    for record in [
        serde_json::json!({"type":"joined","id":"answer","reply_to":"r2"}),
        serde_json::json!({"type":"settled","id":"old","at_ms":5,"in_chat":false,"old":true}),
        serde_json::json!({"type":"settled","id":"closed","at_ms":5,"in_chat":false,"unanswered":true}),
    ] {
        writeln!(file, "{record}").unwrap();
    }
    let model = Model::from_snapshot(crate::messages::Store::new(dir.path()).read().unwrap());
    for id in ["q1", "q2"] {
        let t = model.thread(id).unwrap();
        assert_eq!(t.messages.last().unwrap().text, "Both are done.");
        assert_eq!(t.state, State::Settled);
    }
    assert!(model.thread("old").unwrap().old);
    assert!(model.thread("closed").unwrap().unanswered);
    assert!(model.open.is_empty());
}

#[test]
fn enter_sends_and_shift_enter_keeps_a_newline_in_the_thread_draft() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    panel.update(model(vec![message("q", "Which?")]));
    panel.open("term:dvalin", "q");
    panel.drafts.insert(
        "q".into(),
        Draft {
            text: "First".into(),
            ..Default::default()
        },
    );
    let _ = frame(&mut panel, &ctx, false, vec![]);
    ctx.memory_mut(|m| m.request_focus(input_id("q")));
    let key = |modifiers| egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let _ = frame(&mut panel, &ctx, false, vec![key(egui::Modifiers::SHIFT)]);
    assert!(panel.outbox.is_empty());
    assert!(panel.drafts["q"].text.contains('\n'));
    let _ = frame(&mut panel, &ctx, false, vec![key(egui::Modifiers::NONE)]);
    assert!(
        panel
            .outbox
            .iter()
            .any(|c| matches!(c, Command::Send { parent: Some(id), .. } if id == "q"))
    );
}

#[test]
fn dropping_a_picture_queues_the_thread_path_without_reading_it_on_egui() {
    #[derive(Debug)]
    struct File;
    impl egui::DroppedFile for File {
        fn path(&self) -> &std::path::Path {
            std::path::Path::new("/does-not-exist/receipt.png")
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            panic!("UI must not read dropped bytes")
        }
    }
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    panel.update(model(vec![message("q", "Which?")]));
    panel.open("term:dvalin", "q");
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(560.0, 760.0),
            )),
            events: vec![egui::Event::PointerMoved(egui::pos2(200.0, 200.0))],
            dropped_files: vec![Arc::new(File)],
            ..Default::default()
        },
        |ui| panel.show(ui, "term:dvalin", "Dvalin", false, 20),
    );
    output.textures_delta.clear();
    assert!(panel.outbox.iter().any(|c| matches!(c, Command::Attach { key, path } if key == "q" && path.ends_with("receipt.png"))));
}

#[test]
fn removing_a_picture_keeps_the_reply_text() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    panel.update(model(vec![message("q", "Which?")]));
    panel.open("term:dvalin", "q");
    let path = PathBuf::from("receipt.png");
    panel.image_ready(
        &ctx,
        path.clone(),
        Ok(egui::ColorImage::filled([16, 16], egui::Color32::WHITE)),
    );
    panel.drafts.insert(
        "q".into(),
        Draft {
            text: "Keep the words".into(),
            pictures: vec![path],
        },
    );
    click(&mut panel, &ctx, &crate::ui::icons::X.to_string());
    assert_eq!(panel.drafts["q"].text, "Keep the words");
    assert!(panel.drafts["q"].pictures.is_empty());
}

#[test]
fn a_long_answer_expands_in_place() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    let text =
        "First line\nSecond line\nThird line\nFourth line\nFifth line\nSixth line\nLast detail";
    panel.update(model(vec![message("q", text)]));
    panel.open("term:dvalin", "q");
    let before = frame(&mut panel, &ctx, false, vec![]);
    assert!(text_position(&before, text).is_none());
    click(&mut panel, &ctx, "Read more…");
    let after = frame(&mut panel, &ctx, false, vec![]);
    assert!(
        crate::ui::test_util::texts(&after)
            .iter()
            .any(|s| s.contains("Last detail"))
    );
}

#[test]
fn recommended_choice_is_outlined_inline_and_sends_only_the_answer() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    let question = message("q", "Which?\n1. Per order (recommended)\n2. Per line");
    panel.update(model(vec![question.clone()]));
    panel.open("term:dvalin", "q");
    let output = frame(&mut panel, &ctx, false, vec![]);
    let a = text_position(&output, "1. Per order recommended").unwrap();
    let b = text_position(&output, "2. Per line").unwrap();
    assert!((a.y - b.y).abs() < 1.0, "options share a row");
    click(&mut panel, &ctx, "1. Per order recommended");
    assert!(
        matches!(panel.outbox.last(), Some(Command::Send { draft, .. }) if draft.text == "1. Per order")
    );
    let mut reply = message("r", "1. Per order");
    reply.from = "Karl".into();
    reply.to = "term:dvalin".into();
    reply.kind = "reply".into();
    reply.reply_to = Some("q".into());
    panel.update(model(vec![question, reply]));
    panel.saved("q", Ok("r".into()));
    let output = frame(&mut panel, &ctx, false, vec![]);
    let texts = crate::ui::test_util::texts(&output);
    assert!(texts.iter().any(|t| t == "Per order"));
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("recommended") || t.contains("Per line"))
    );
}

#[test]
fn single_line_rows_align_title_icon_and_time_and_preview_the_latest_reply() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    panel.update(model(vec![message("q", "Question?")]));
    let output = frame(&mut panel, &ctx, false, vec![]);
    let title = text_position(&output, "Question?").unwrap();
    let time = text_position(&output, "just now").unwrap();
    let icon = text_position(&output, &crate::ui::icons::QUESTION.to_string()).unwrap();
    assert!((title.y - time.y).abs() < 1.0);
    assert!((title.y - icon.y).abs() < 1.0);
    let mut reply = message(
        "r",
        "The discount is missing from the total. Fixing it now.",
    );
    reply.kind = "reply".into();
    reply.reply_to = Some("q".into());
    panel.update(model(vec![message("q", "Question?"), reply]));
    assert_eq!(
        panel.model.thread("q").unwrap().preview,
        "The discount is missing from the total. Fixing it now."
    );
}

#[test]
fn dead_questions_are_uncounted_history_and_never_enter_needs() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    panel.update(model(vec![message("q", "Keep this?")]));
    let mut needs = NeedsSummary::default();
    model::merge_needs(
        &mut needs,
        &panel.model,
        Some(&crate::model::ClanSnapshot::default()),
        &Dismissals::default(),
        1_797_000_001_000,
    );
    assert!(needs.items.is_empty());
    let output = frame(&mut panel, &ctx, true, vec![]);
    let texts = crate::ui::test_util::texts(&output);
    assert!(texts.iter().any(|s| s == "NEVER ANSWERED"));
    assert!(
        !texts
            .iter()
            .any(|s| s == "WAITING ON YOU" || s == "1" || s == "Reply…")
    );
    assert!(texts.iter().any(|s| s == "Dvalin is gone."));
    assert!(texts.iter().any(|s| s == "Ask the ghost"));
    assert!(texts.iter().any(|s| s == "Bring Dvalin back"));
}

#[test]
fn picture_is_above_the_centered_text_and_has_a_remove_icon() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut panel = Panel::default();
    panel.update(model(vec![message("q", "Question?")]));
    panel.open("term:dvalin", "q");
    let path = PathBuf::from("receipt.png");
    panel.image_ready(
        &ctx,
        path.clone(),
        Ok(egui::ColorImage::filled([32, 24], egui::Color32::WHITE)),
    );
    panel.drafts.insert(
        "q".into(),
        Draft {
            text: "Keep the words".into(),
            pictures: vec![path],
        },
    );
    let _ = frame(&mut panel, &ctx, false, vec![]);
    let output = frame(&mut panel, &ctx, false, vec![]);
    let text = text_position(&output, "Keep the words").unwrap();
    let clip = text_position(&output, &crate::ui::icons::PAPERCLIP.to_string()).unwrap();
    let file = text_position(&output, "receipt.png").unwrap();
    assert!(file.y < text.y);
    assert!(
        (text.y - clip.y).abs() < 1.0,
        "text={text:?}, clip={clip:?}"
    );
    assert!(text_position(&output, &crate::ui::icons::X.to_string()).is_some());
    assert!(text_position(&output, "Remove").is_none());
}
