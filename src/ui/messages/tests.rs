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
    model::merge_needs(&mut all, &model, None, &dismissed);
    assert_eq!(all.items.len(), 2);
    assert!(matches!(&all.items[0].target, NeedsTarget::Message { id, .. } if id == "q1"));
    let dir = tempfile::tempdir().unwrap();
    dismissed
        .dismiss(&dir.path().join("dismissals"), &all.items[0])
        .unwrap();
    let mut again = NeedsSummary::default();
    model::merge_needs(&mut again, &model, None, &dismissed);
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
    panel.saved("q1", Ok(()));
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
        (
            "unverified",
            "Stronghold cannot confirm this session. Answer in Chat instead.",
        ),
    ] {
        let d = serde_json::from_value(serde_json::json!({"id":"r", "at_ms":1,"stage":stage,"attempts":1,"retry_at_ms":0,"read_at_ms":null})).unwrap();
        assert_eq!(model::delivery(Some(&d), "Dagny"), words);
    }
    assert_eq!(model::age(10, 10), "just now");
    assert_eq!(model::age(10, 20), "just now");
}

fn frame(
    panel: &mut Panel,
    ctx: &egui::Context,
    dead: bool,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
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
    )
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
    snapshot.links.push(crate::messages::Link {
        old: "term:dvalin".into(),
        new: "term:raised".into(),
        old_session: None,
        new_session: None,
        at_ms: 20,
    });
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
