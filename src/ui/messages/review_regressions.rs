use super::*;
use crate::messages::{Message, Snapshot, Store};
use crate::ui::test_util::texts;
fn msg(id: &str, from: &str, text: &str, at: i64) -> Message {
    Message {
        id: id.into(),
        from: from.into(),
        to: "Karl".into(),
        kind: "question".into(),
        text: text.into(),
        at_ms: at,
        ..Default::default()
    }
}
fn model(messages: Vec<Message>) -> Arc<Model> {
    let mut s = Snapshot::default();
    s.messages = messages;
    Arc::new(Model::from_snapshot(s))
}
fn ctx() -> egui::Context {
    let c = egui::Context::default();
    crate::ui::theme::install(&c);
    c
}
fn input(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(560.0, 760.0),
        )),
        events,
        ..Default::default()
    }
}
fn key(k: egui::Key) -> egui::Event {
    egui::Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}
fn run(p: &mut Panel, c: &egui::Context, dwarf: &str, ev: Vec<egui::Event>) -> Vec<String> {
    let mut o = c.run_ui(input(ev), |ui| p.show(ui, dwarf, "Dvalin", false, 20));
    o.textures_delta.clear();
    texts(&o)
}
// P1: what messages_window + terminal_panel do in one frame, sharing one Panel.
#[test]
fn p1_dead_window_and_live_pane_share_the_open_thread() {
    let c = ctx();
    let mut p = Panel::default();
    p.update(model(vec![
        msg("d1", "term:dead", "Dead dwarf: deploy?\n1. Yes\n2. No", 1),
        msg("l1", "term:live", "Live dwarf: rename?\n1. Yes\n2. No", 2),
    ]));
    p.select("term:live");
    // open_message() for the dead dwarf
    p.open("term:dead", "d1");
    let frame = |p: &mut Panel, ev| {
        let mut live = Vec::new();
        let mut o = c.run_ui(input(ev), |ui| {
            egui::Window::new("dead")
                .show(ui.ctx(), |ui| p.show(ui, "term:dead", "Tova", true, 20));
            p.select("term:live"); // terminal_panel
            p.show(ui, "term:live", "Dvalin", false, 20);
        });
        live.extend(texts(&o));
        o.textures_delta.clear();
        live
    };
    frame(&mut p, vec![]);
    assert_eq!(p.thread_id("term:dead"), Some("d1"));
    // Karl clicks the dead dwarf's row in the dead window:
    p.open("term:dead", "d1");
    frame(&mut p, vec![]);
    assert!(p.thread_id("term:live").is_none());
    frame(&mut p, vec![key(egui::Key::Num1)]);
    assert!(p.outbox.is_empty());
    p.open("term:live", "d1");
    assert!(p.thread_id("term:live").is_none());
}
// P2
#[test]
fn p2_second_press_between_saved_and_model() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let c = ctx();
    let mut p = Panel::default();
    let q = msg("q", "term:a", "Which?\n1. One\n2. Two", 1);
    let mut v = serde_json::to_value(&q).unwrap();
    v["type"] = "message".into();
    v["id"] = "M-1".into();
    std::fs::write(dir.path().join(crate::messages::FILE), format!("{v}\n")).unwrap();
    p.update(Arc::new(Model::from_snapshot(store.read().unwrap())));
    p.open("term:a", "M-1");
    run(&mut p, &c, "term:a", vec![]);
    run(&mut p, &c, "term:a", vec![key(egui::Key::Num1)]);
    let mut sent = 0;
    for cmd in std::mem::take(&mut p.outbox) {
        if let Command::Send {
            parent, draft, key, ..
        } = cmd
        {
            store
                .reply(&parent.unwrap(), &draft.text, vec![], 5)
                .unwrap();
            sent += 1;
            p.saved(&key, Ok("M-2".into()));
        }
    }
    // Model not delivered yet
    run(&mut p, &c, "term:a", vec![key(egui::Key::Num1)]);
    for cmd in std::mem::take(&mut p.outbox) {
        if let Command::Send {
            parent, draft, key, ..
        } = cmd
        {
            store
                .reply(&parent.unwrap(), &draft.text, vec![], 6)
                .unwrap();
            sent += 1;
            p.saved(&key, Ok("M-2".into()));
        }
    }
    let s = store.read().unwrap();
    assert_eq!(sent, 1);
    assert_eq!(s.messages.iter().filter(|m| m.from == "Karl").count(), 1);
    assert!(p.busy("M-1"));
    p.update(Arc::new(Model::from_snapshot(s)));
    assert!(!p.busy("M-1"));
}
// P3
#[test]
fn p3_picture_arriving_after_enter() {
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?", 1)]));
    p.open("term:a", "q");
    p.attach(Command::Paste { key: "q".into() }); // Cmd-V
    p.drafts.insert(
        "q".into(),
        Draft {
            text: "Per order. This receipt.".into(),
            pictures: vec![],
        },
    );
    p.submit("term:a", "q", Some("q".into())); // Enter before the picture is ready
    // worker order: Attached, then Saved
    p.drafts
        .entry("q".into())
        .or_default()
        .pictures
        .push("r.png".into());
    p.saved("q", Ok("reply".into()));
    assert!(!p.outbox.iter().any(|c| matches!(c, Command::Send { .. })));
    p.attached("q", Ok(Some("r.png".into())));
    p.submit("term:a", "q", Some("q".into()));
    assert!(
        p.outbox
            .iter()
            .any(|c| matches!(c, Command::Send { draft, .. } if draft.pictures.len() == 1))
    );
}
// P4
#[test]
fn p4_choice_overwrites_typed_draft() {
    let c = ctx();
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?\n1. One\n2. Two", 1)]));
    p.open("term:a", "q");
    p.drafts.insert(
        "q".into(),
        Draft {
            text: "Neither: wait for Johan, because ...".into(),
            pictures: vec![],
        },
    );
    run(&mut p, &c, "term:a", vec![]);
    run(&mut p, &c, "term:a", vec![key(egui::Key::Num1)]);
    assert_eq!(p.drafts["q"].text, "Neither: wait for Johan, because ...");
    assert!(
        p.outbox
            .iter()
            .any(|c| matches!(c, Command::Send { draft, .. } if draft.text == "1. One"))
    );
}
// P5 + P6
#[test]
fn p5_joined_moves_the_draft_key_and_focus() {
    let c = ctx();
    let mut p = Panel::default();
    let q1 = msg("M-1", "term:a", "First?", 1);
    let r = Message {
        id: "M-2".into(),
        from: "Karl".into(),
        to: "term:a".into(),
        kind: "reply".into(),
        text: "Yes".into(),
        reply_to: Some("M-1".into()),
        at_ms: 2,
        ..Default::default()
    };
    let q2 = msg("M-3", "term:a", "Next question?\n1. One\n2. Two", 3);
    p.update(model(vec![q1.clone(), r.clone(), q2.clone()]));
    p.open("term:a", "M-3");
    run(&mut p, &c, "term:a", vec![]);
    c.memory_mut(|m| m.request_focus(p.input_id("term:a")));
    run(
        &mut p,
        &c,
        "term:a",
        vec![egui::Event::Text("Take option ".into())],
    );
    assert_eq!(p.drafts[&p.draft_key("term:a")].text, "Take option ");
    let mut joined = q2;
    joined.reply_to = Some("M-2".into());
    p.update(model(vec![q1, r, joined]));
    run(&mut p, &c, "term:a", vec![]);
    run(&mut p, &c, "term:a", vec![]);
    assert_eq!(p.draft_key("term:a"), "M-3");
    assert_eq!(p.drafts["M-3"].text, "Take option ");
    assert!(c.text_edit_focused());
    run(
        &mut p,
        &c,
        "term:a",
        vec![egui::Event::Text("2".into()), key(egui::Key::Num2)],
    );
    assert!(p.outbox.is_empty());
    assert_eq!(p.drafts["M-3"].text, "Take option 2");
}
#[test]
fn p6_two_open_questions_in_one_thread() {
    let c = ctx();
    let mut p = Panel::default();
    let r = Message {
        id: "M-2".into(),
        from: "Karl".into(),
        to: "term:a".into(),
        kind: "message".into(),
        text: "Go".into(),
        at_ms: 2,
        ..Default::default()
    };
    let mut a = msg("M-3", "term:a", "Delete the old table?", 3);
    a.reply_to = Some("M-2".into());
    let mut b = msg("M-4", "term:a", "Deploy to production?", 4);
    b.reply_to = Some("M-2".into());
    p.update(model(vec![r, a, b]));
    let mut all = crate::attention::needs::NeedsSummary::default();
    model::merge_needs(
        &mut all,
        &p.model,
        None,
        &Default::default(),
        1_797_000_001_000,
    );
    assert_eq!(all.items.len(), 2);
    p.open("term:a", "M-3"); // open the first Needs you item
    let labels = run(&mut p, &c, "term:a", vec![]);
    assert!(
        labels
            .iter()
            .any(|s| s == "Reply to: Delete the old table?")
    );
    let k = p.draft_key("term:a");
    p.drafts.insert(
        k.clone(),
        Draft {
            text: "Yes".into(),
            pictures: vec![],
        },
    );
    c.memory_mut(|m| m.request_focus(p.input_id("term:a")));
    run(&mut p, &c, "term:a", vec![]);
    run(&mut p, &c, "term:a", vec![key(egui::Key::Enter)]);
    assert!(p.outbox.iter().any(|c| matches!(c, Command::Send { parent, key, .. } if parent.as_deref() == Some("M-3") && key == "M-3")));
}
// P10 drop with no pointer
#[test]
fn p10_drop_without_a_pointer_position() {
    #[derive(Debug)]
    struct File;
    impl egui::DroppedFile for File {
        fn path(&self) -> &std::path::Path {
            std::path::Path::new("/x/receipt.png")
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            unreachable!()
        }
    }
    let c = ctx();
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?", 1)]));
    p.open("term:a", "q");
    run(
        &mut p,
        &c,
        "term:a",
        vec![egui::Event::PointerMoved(egui::pos2(200., 200.))],
    );
    run(&mut p, &c, "term:a", vec![egui::Event::PointerGone]); // cursor left for Finder
    let mut i = input(vec![]);
    i.dropped_files = vec![Arc::new(File)];
    let mut o = c.run_ui(i, |ui| p.show(ui, "term:a", "Dvalin", false, 20));
    o.textures_delta.clear();
    assert!(matches!(p.outbox.last(), Some(Command::Attach {key, ..}) if key == "q"));
}
// Focus is recorded in the child's viewport, not queried in the root's memory.
#[test]
fn popped_out_composer_routes_image_paste_to_its_question() {
    let c = ctx();
    let child = egui::ViewportId::from_hash_of("conversation");
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?", 1)]));
    p.open("term:a", "q");
    let mut i = input(vec![]);
    i.viewport_id = child;
    i.viewports.insert(child, Default::default());
    let mut output = c.run_ui(i.clone(), |ui| {
        p.show(ui, "term:a", "Dvalin", false, 20);
        ui.memory_mut(|m| m.request_focus(input_id("q")));
    });
    output.textures_delta.clear();
    let mut output = c.run_ui(i, |ui| p.show(ui, "term:a", "Dvalin", false, 20));
    output.textures_delta.clear();
    let mut root = input(vec![]);
    root.viewports.insert(
        child,
        egui::ViewportInfo {
            focused: Some(true),
            ..Default::default()
        },
    );
    let mut output = c.run_ui(root, |ui| p.paste(ui.ctx()));
    output.textures_delta.clear();
    assert!(matches!(p.outbox.last(), Some(Command::Paste {key}) if key == "q"));
    assert!(p.busy("q"));
}
// P14
#[test]
fn p14_textures_stay_after_remove_and_switch() {
    let c = ctx();
    let mut p = Panel::default();
    for i in 0..20 {
        p.image_ready(
            &c,
            format!("{i}.png").into(),
            Ok(egui::ColorImage::filled([256, 256], egui::Color32::WHITE)),
        );
    }
    p.drafts.clear();
    p.select("term:other");
    run(&mut p, &c, "term:other", vec![]);
    assert!(p.images.is_empty());
}
// P16
#[test]
fn p16_new_message_draft_after_a_raise() {
    let mut p = Panel::default();
    let mut s = Snapshot::default();
    s.messages = vec![msg("q", "term:old", "Which?", 1)];
    p.update(Arc::new(Model::from_snapshot(s.clone())));
    p.select("term:old");
    let k = p.draft_key("term:old");
    p.drafts.insert(
        k,
        Draft {
            text: "long brief".into(),
            pictures: vec![],
        },
    );
    s.links.push(serde_json::from_value(serde_json::json!({"old":"term:old","new":"term:new","old_session":null,"new_session":null,"at_ms":20})).unwrap());
    p.update(Arc::new(Model::from_snapshot(s)));
    p.select("term:new");
    assert_eq!(p.drafts[&p.draft_key("term:new")].text, "long brief");
}
#[test]
fn p17_hidden_by_the_old_rules() {
    use crate::{
        agent_reports::{self, Report},
        attention::{
            Entry,
            needs::{self, NeedsInputs},
        },
        model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
        review::Origin,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(agent_reports::FILE);
    let now = 1_797_000_000_000i64;
    Store::new(dir.path()).import(&[]).unwrap();
    let report = |kind: &str, h: &str, text: &str, at| {
        let mut v = serde_json::json!({"kind": kind, "summary": text});
        if kind == "todo" {
            v["action"] = "x".into();
        }
        Report::new(
            &v,
            Origin {
                terminal_handle: Some(h.into()),
                ..Default::default()
            },
            at,
        )
        .unwrap()
    };
    let mut s = agent_reports::Store::open(&path).unwrap();
    s.accept(report("question", "parked", "Parked question?", now))
        .unwrap();
    let t = report("todo", "live", "Snoozed todo", now);
    let tid = t.id.clone();
    s.accept(t).unwrap();
    s.snooze(&tid, now).unwrap();
    s.accept(report(
        "question",
        "closed",
        "Old question, replaced?",
        now - 10,
    ))
    .unwrap();
    s.accept(report("done", "closed", "All done", now - 5))
        .unwrap();
    s.acknowledge_closed(&["closed".into()], None, None)
        .unwrap();
    drop(s);
    let mut snapshot = ClanSnapshot::default();
    for (h, parked) in [("parked", Some(now)), ("live", None)] {
        snapshot.nodes.push(Node {
            status_summary: None,
            mission: None,
            id: NodeId::terminal(h),
            kind: NodeKind::Terminal,
            label: h.into(),
            terminal_handle: Some(h.into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            state: NodeState::Idle,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: parked,
        });
    }
    snapshot.add_king();
    let m = Model::from_snapshot(Store::new(dir.path()).read().unwrap())
        .with_reports(agent_reports::Store::open(&path).unwrap().reports.clone());
    let reports = agent_reports::Store::open(&path).unwrap().reports.clone();
    let entries: Vec<Entry> = reports
        .iter()
        .filter(|r| !r.acknowledged)
        .map(|r| Entry {
            node_id: r.node_id.clone(),
            handle: String::new(),
            label: r.label.clone(),
            slot: 0,
            queued_at_ms: r.at_ms,
            report: Some(r.clone()),
        })
        .collect();
    let empty = Default::default();
    let before = needs::collect(
        &NeedsInputs {
            dismissals: &Default::default(),
            drafts: &[],
            hidden_drafts: &empty,
            requests: &[],
            dismissed_requests: &empty,
            reports: &entries,
            asks: &Default::default(),
            snapshot: &snapshot,
            gates: vec![],
        },
        now + 1000,
    );
    let mut after = before.clone();
    model::merge_needs(
        &mut after,
        &m,
        Some(&snapshot),
        &Default::default(),
        1_797_000_001_000,
    );
    assert_eq!(before.items.len(), after.items.len());
    assert!(after.items.is_empty());
}
#[test]
fn p18_agent_notify_click() {
    use crate::{notify::agent::AgentNotice, review::Origin};
    let _ = std::mem::size_of::<(AgentNotice, Origin)>();
    let mut n = msg("M-1", "term:a", "Preview is up\nOpen it on your phone", 1);
    n.kind = "notify".into();
    let m = model(vec![n]);
    assert_eq!(
        m.notice("term:a", "Open it on your phone"),
        Some(("term:a", "M-1"))
    );
}
// Frames egui asks for after one request_repaint from another thread.
#[test]
fn p19_frames_per_wakeup() {
    let c = ctx();
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?", 1)]));
    for _ in 0..10 {
        run(&mut p, &c, "term:a", vec![]);
    }
    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let m = n.clone();
    c.set_request_repaint_callback(move |i| {
        if i.delay.is_zero() {
            m.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    run(&mut p, &c, "term:a", vec![]);
    assert_eq!(n.swap(0, std::sync::atomic::Ordering::Relaxed), 0);
    let d = c.clone();
    std::thread::spawn(move || d.request_repaint())
        .join()
        .unwrap();
    let mut frames = 0;
    while n.swap(0, std::sync::atomic::Ordering::Relaxed) > 0 && frames < 10 {
        run(&mut p, &c, "term:a", vec![]);
        frames += 1;
    }
    assert!(frames <= 2);
}

#[test]
fn losing_text_focus_and_typing_a_digit_cannot_choose_an_option() {
    let c = ctx();
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?\n1. Yes\n2. No", 1)]));
    p.open("term:a", "q");
    run(&mut p, &c, "term:a", vec![]);
    c.memory_mut(|m| m.request_focus(input_id("q")));
    run(
        &mut p,
        &c,
        "term:a",
        vec![egui::Event::Text("wait ".into())],
    );
    c.memory_mut(|m| m.surrender_focus(input_id("q")));
    run(&mut p, &c, "term:a", vec![key(egui::Key::Num1)]);
    assert!(p.outbox.is_empty());
}

#[test]
fn done_preserves_a_draft_and_sends_only_done() {
    let mut p = Panel::default();
    let mut q = msg("q", "term:a", "Log in", 1);
    q.kind = "todo".into();
    p.update(model(vec![q]));
    p.open("term:a", "q");
    p.drafts.insert(
        "q".into(),
        Draft {
            text: "Additional detail".into(),
            pictures: vec!["receipt.png".into()],
        },
    );
    crate::ui::test_util::click_label("Done", |ui| p.show(ui, "term:a", "Dvalin", false, 20));
    assert_eq!(p.drafts["q"].text, "Additional detail");
    assert_eq!(p.drafts["q"].pictures.len(), 1);
    assert!(p.outbox.iter().any(|c| matches!(c, Command::Send {draft, parent, ..} if draft.text == "Done" && draft.pictures.is_empty() && parent.as_deref() == Some("q"))));
}

#[test]
fn each_question_has_options_and_a_distinct_target() {
    let mut root = msg("root", "term:a", "Start", 0);
    root.from = "Karl".into();
    root.to = "term:a".into();
    let mut a = msg("a", "term:a", "Delete?\n1. Yes\n2. No", 1);
    a.reply_to = Some("root".into());
    let mut b = msg("b", "term:a", "Deploy?\n1. Now\n2. Later", 2);
    b.reply_to = Some("root".into());
    let mut p = Panel::default();
    p.update(model(vec![root, a, b]));
    p.open("term:a", "a");
    let labels = run(&mut p, &ctx(), "term:a", vec![]);
    assert!(labels.iter().any(|s| s == "1. Yes"));
    assert!(labels.iter().any(|s| s == "1. Now"));
    crate::ui::test_util::click_label("2. Later", |ui| p.show(ui, "term:a", "Dvalin", false, 20));
    assert!(
        p.outbox
            .iter()
            .any(|c| matches!(c,Command::Send {parent,..} if parent.as_deref()==Some("b")))
    );
}

#[test]
fn a_digit_with_its_text_event_is_a_shortcut_only_outside_fields() {
    let c = ctx();
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?\n1. Yes\n2. No", 1)]));
    p.open("term:a", "q");
    run(&mut p, &c, "term:a", vec![]);
    run(
        &mut p,
        &c,
        "term:a",
        vec![key(egui::Key::Num1), egui::Event::Text("1".into())],
    );
    assert!(
        matches!(p.outbox.last(), Some(Command::Send {parent,..}) if parent.as_deref() == Some("q"))
    );
}

#[test]
fn thread_links_use_the_dwarfs_link_handler() {
    let mut p = Panel::default();
    let mut q = msg("q", "term:a", "Read this", 1);
    q.url = Some("https://example.com/preview".into());
    p.update(model(vec![q]));
    p.open("term:a", "q");
    crate::ui::test_util::click_label("https://example.com/preview", |ui| {
        p.show(ui, "term:a", "Dvalin", false, 20)
    });
    assert!(
        matches!(p.outbox.last(), Some(Command::OpenLink {dwarf,url}) if dwarf=="term:a" && url=="https://example.com/preview")
    );
}

#[test]
fn legacy_report_dismissal_survives_message_projection_and_can_be_undone() {
    use crate::{
        agent_reports::Report,
        attention::{
            dismissals::Dismissals,
            needs::{Group, NeedsItem, NeedsKind, NeedsTarget},
        },
        review::Origin,
    };
    let report = Report::new(
        &serde_json::json!({"kind":"question","summary":"First?"}),
        Origin {
            terminal_handle: Some("a".into()),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    let legacy = NeedsItem {
        key: format!("report:{}", report.id),
        revision: crate::attention::needs::fingerprint(&report),
        dismissed: false,
        dwarf: Some(("term:a".into(), "Dwarf".into())),
        group: Group::Dwarf,
        kind: NeedsKind::Question,
        title: "First?".into(),
        subtitle: String::new(),
        since_ms: Some(1),
        urgent: false,
        target: NeedsTarget::Node(crate::model::NodeId::terminal("a")),
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dismissals.json");
    let mut dismissals = Dismissals::default();
    dismissals.dismiss(&path, &legacy).unwrap();
    let mut q = msg("q", "term:a", "First?", 1);
    q.report_id = Some(report.id.clone());
    let m = Model::from_snapshot({
        let mut s = Snapshot::default();
        s.messages = vec![q];
        s
    })
    .with_reports(vec![report]);
    let mut summary = crate::attention::needs::NeedsSummary::default();
    model::merge_needs(&mut summary, &m, None, &dismissals, 20);
    assert!(summary.items[0].dismissed);
    dismissals.undo(&path, &summary.items[0]).unwrap();
    assert!(!dismissals.contains(&legacy));
}

#[test]
fn bot_reports_keep_their_existing_needs_row() {
    use crate::{
        agent_reports::Report,
        attention::needs::{Group, NeedsItem, NeedsKind, NeedsSummary, NeedsTarget},
        review::Origin,
    };
    let mut report = Report::new(
        &serde_json::json!({"kind":"todo","summary":"Check service","action":"Check service"}),
        Origin {
            terminal_handle: Some("fixture".into()),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    report.node_id = format!("{}pylon", crate::attention::BOT_PREFIX);
    let original = NeedsItem {
        key: format!("report:{}", report.id),
        revision: crate::attention::needs::fingerprint(&report),
        dismissed: false,
        dwarf: None,
        group: Group::Dwarf,
        kind: NeedsKind::Todo,
        title: "Check service".into(),
        subtitle: String::new(),
        since_ms: Some(1),
        urgent: false,
        target: NeedsTarget::Node(crate::model::NodeId(report.node_id.clone())),
    };
    let mut q = msg("q", &report.node_id, "Check service", 1);
    q.report_id = Some(report.id.clone());
    let m = Model::from_snapshot({
        let mut s = Snapshot::default();
        s.messages = vec![q];
        s
    })
    .with_reports(vec![report]);
    let mut summary = NeedsSummary {
        items: vec![original.clone()],
        urgent: 0,
    };
    model::merge_needs(
        &mut summary,
        &m,
        Some(&Default::default()),
        &Default::default(),
        20,
    );
    assert_eq!(summary.items, vec![original]);
}

#[test]
fn title_disambiguates_notifications_with_the_same_or_empty_body() {
    let mut a = msg("a", "term:a", "First preview\nReady", 1);
    a.kind = "notify".into();
    let mut b = msg("b", "term:a", "Second preview\nReady", 2);
    b.kind = "notify".into();
    let mut c = msg("c", "term:a", "No details", 3);
    c.kind = "notify".into();
    let m = model(vec![a, b, c]);
    assert_eq!(
        m.notice_with_title("term:a", "First preview", "Ready"),
        Some(("term:a", "a"))
    );
    assert_eq!(
        m.notice_with_title("term:a", "No details", ""),
        Some(("term:a", "c"))
    );
}

#[test]
fn choosing_another_question_keeps_the_first_questions_draft() {
    let mut root = msg("root", "term:a", "Go", 0);
    root.from = "Karl".into();
    root.to = "term:a".into();
    let mut a = msg("a", "term:a", "Delete?", 1);
    a.reply_to = Some("root".into());
    let mut b = msg("b", "term:a", "Deploy?", 2);
    b.reply_to = Some("root".into());
    let mut p = Panel::default();
    p.update(model(vec![root, a, b]));
    p.open("term:a", "a");
    p.drafts.insert(
        "a".into(),
        Draft {
            text: "Keep that table".into(),
            ..Default::default()
        },
    );
    crate::ui::test_util::click_label("Reply to this", |ui| {
        p.show(ui, "term:a", "Dvalin", false, 20)
    });
    assert_eq!(p.thread_id("term:a"), Some("b"));
    assert_eq!(p.drafts["a"].text, "Keep that table");
}

#[test]
fn a_blank_new_terminal_draft_does_not_hide_the_pre_raise_draft() {
    let mut p = Panel::default();
    let mut s = Snapshot::default();
    s.messages = vec![msg("q", "term:old", "Which?", 1)];
    p.update(Arc::new(Model::from_snapshot(s.clone())));
    p.drafts.insert("new:old-unused".into(), Draft::default());
    p.drafts.insert(
        "new:term:old".into(),
        Draft {
            text: "Keep this brief".into(),
            pictures: vec!["receipt.png".into()],
        },
    );
    p.drafts.insert("new:term:new".into(), Draft::default());
    p.update(Arc::new(Model::from_snapshot(s.clone())));
    s.links.push(serde_json::from_value(serde_json::json!({"old":"term:old","new":"term:new","old_session":null,"new_session":null,"at_ms":20})).unwrap());
    p.update(Arc::new(Model::from_snapshot(s)));
    assert_eq!(p.drafts[&p.draft_key("term:new")].text, "Keep this brief");
    assert_eq!(p.drafts[&p.draft_key("term:new")].pictures.len(), 1);
}

#[test]
fn switching_dwarves_clears_the_previous_composers_paste_target() {
    let c = ctx();
    let mut p = Panel::default();
    p.update(model(vec![msg("q", "term:a", "Which?", 1)]));
    p.open("term:a", "q");
    run(&mut p, &c, "term:a", vec![]);
    c.memory_mut(|m| m.request_focus(input_id("q")));
    run(&mut p, &c, "term:a", vec![]);
    assert!(!p.paste_targets.is_empty());
    run(&mut p, &c, "term:b", vec![]);
    assert!(p.paste_targets.is_empty());
}
