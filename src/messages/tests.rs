use super::*;
use crate::{
    agent_reports::{Report, Store as Reports},
    attention::{self, AttentionQueue},
    history::{Event, Kind},
    review::mark::Origin,
};
use serde_json::json;
use std::io::Write as _;

fn question(text: &str, at: i64) -> Report {
    Report::new(
        &json!({"summary":text,"kind":"question"}),
        Origin {
            terminal_handle: Some("old".into()),
            ..Default::default()
        },
        at,
    )
    .unwrap()
}
fn fixture() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    (dir, store)
}
fn seed(s: &Store) {
    s.mirror(&[Event::report(
        &question("Round tax per order or per line?", 1),
        Kind::Report,
        1,
    )])
    .unwrap();
}
#[test]
fn replacing_a_question_does_not_settle_it_and_answering_one_leaves_the_other() {
    let (_d, s) = fixture();
    let path = s.dir.join(crate::agent_reports::FILE);
    let mut reports = Reports::open(&path).unwrap();
    reports.accept(question("First?", 1)).unwrap();
    let mut second = question("Second?", 2);
    second.from_ask = true;
    reports.accept(second).unwrap();
    assert_eq!(reports.reports.len(), 1);
    drop(reports);
    let view = s.read().unwrap();
    assert_eq!(view.messages.len(), 2);
    assert!(view.messages.iter().all(|m| view.is_open(m)));
    s.reply("M-1", "Yes", vec![], 3).unwrap();
    assert!(!Reports::open(&path).unwrap().reports[0].acknowledged);
    let view = s.read().unwrap();
    let t = view.threads("term:old");
    assert_eq!(t[0].state, State::WaitsOnDwarf);
    assert_eq!(t[1].state, State::WaitsOnKarl);
    s.settle("M-2", 4, true).unwrap();
    assert_eq!(
        s.read().unwrap().threads("term:old")[1].state,
        State::Settled
    );
}
#[test]
fn replay_handles_a_crash_torn_tail_and_future_data() {
    let (_d, s) = fixture();
    let r = question("Still here?", 1);
    let events = [
        Event::report(&r, Kind::Report, 1),
        Event::report(&r, Kind::Acknowledged, 3),
        Event::report(&question("Next?", 4), Kind::Report, 4),
    ];
    s.import(&events[..1]).unwrap();
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(&s.log.path)
        .unwrap();
    f.write_all(b"{\"type\":\"future\",\"id\":\"M-5\"}\n{\"type\":\"settled\"")
        .unwrap();
    let prefix = fs::read(&s.log.path).unwrap();
    s.import(&events).unwrap();
    let first = fs::read(&s.log.path).unwrap();
    assert!(first.starts_with(&prefix));
    s.import(&events).unwrap();
    assert_eq!(fs::read(&s.log.path).unwrap(), first);
    let v = s.read().unwrap();
    assert!(v.incomplete);
    assert_eq!(v.messages.len(), 2);
    assert_eq!(v.messages[1].id, "M-6");
    assert_eq!(v.threads("term:old")[0].state, State::Settled);
}
#[test]
fn attachment_names_are_safe_and_contents_immutable() {
    let (_d, s) = fixture();
    let p = s.attach_bytes(b"abc", "PNG").unwrap();
    assert!(p.is_absolute());
    assert!(p.ends_with("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad.png"));
    assert_eq!(s.attach(&p).unwrap(), p);
    assert!(s.attach_bytes(b"abc", "../x").is_err());
    let large = s.dir.join("large");
    fs::File::create(&large)
        .unwrap()
        .set_len(20 * 1024 * 1024 + 1)
        .unwrap();
    assert!(s.attach(&large).is_err());
    fs::remove_file(&p).unwrap();
    std::os::unix::fs::symlink(&large, &p).unwrap();
    assert!(s.attach_bytes(b"abc", "png").is_err());
    assert!(s.attach(&p).is_err());
    assert!(s.reply("M-1", "", vec![large], 1).is_err());
}
#[test]
fn rate_limit_survives_reload_resume_and_summon() {
    let (_d, s) = fixture();
    seed(&s);
    let status = |h: &str, text: &str, source: &str, updated_at_ms| {
        s.status(
            h,
            &crate::status_summary::Summary {
                text: text.into(),
                source: source.into(),
                updated_at_ms,
            },
        )
        .unwrap()
    };
    status("old", "A", "auto", 1);
    status("old", "B", "agent", 2);
    status("old", "B", "agent", 3);
    status("old", "C", "agent", 4);
    let live = |h: &str, id: &str| {
        identity::Live::from_terminal(
            &fleet(&s, h, AgentIdentity::Claude).terminals[0],
            Some(id.into()),
        )
    };
    s.reconcile(&[live("old", "sid")], 5).unwrap();
    s.reconcile(&[live("raised", "sid")], 6).unwrap();
    status("raised", "D", "auto", 7);
    status("raised", "E", "auto", 3_600_001);
    let mut risen = crate::risen::fixture("new");
    risen.original_node_id = "term:raised".into();
    crate::risen::Risings::load(s.dir.join(crate::risen::FILE))
        .mark(risen)
        .unwrap();
    fs::remove_file(s.dir.join(crate::risen::FILE)).unwrap();
    s.reconcile(&[live("new", "new_sid")], 8).unwrap();
    let v = Store::new(&s.dir).read().unwrap();
    assert_eq!(v.latest("term:old"), "term:new");
    assert_eq!(v.session("term:new"), Some("new_sid"));
    assert_eq!(
        v.statuses_for("term:new")
            .map(|x| x.text.as_str())
            .collect::<Vec<_>>(),
        ["A", "B", "C", "E"]
    );
    assert_eq!(v.threads("term:new").len(), 1);
    assert!(v.current_terminal("term:old", &[]).is_none());
}

use crate::orca::{AgentIdentity, Terminal, TerminalRead, processes::AgentProcess};

fn fleet(s: &Store, handle: &str, agent: AgentIdentity) -> Fleet {
    let path = s.dir.join("session.jsonl");
    if !path.exists() {
        fs::write(&path, "{\"type\":\"old\"}\n").unwrap();
    }
    Fleet {
        terminals: vec![Terminal {
            handle: handle.into(),
            tab_id: Some(handle.into()),
            leaf_id: Some("leaf".into()),
            agent_started_ms: Some(1),
            connected: true,
            writable: true,
            incarnation_id: Some("inc".into()),
            agent_process: AgentProcess::Running {
                agent,
                foreground: true,
            },
            ..Default::default()
        }],
        sessions: HashMap::from([(handle.into(), ("sid".into(), path))]),
        complete: true,
        ..Default::default()
    }
}
fn send(s: &Store, fleet: &Fleet, now: i64) -> Box<Envelope> {
    let mut plans = s.poll(fleet, now).unwrap();
    assert_eq!(plans.len(), 1);
    let Plan::Send(e) = plans.remove(0) else {
        panic!("expected a send")
    };
    e.claim(s, vec![], now).unwrap().unwrap();
    e
}
fn screen(h: &str, body: &str) -> TerminalRead {
    serde_json::from_value(json!({"handle":h,"source":"screen","status":"running","tail":body.lines().collect::<Vec<_>>()})).unwrap()
}
fn append(s: &Store, lines: &[serde_json::Value]) {
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(s.dir.join("session.jsonl"))
        .unwrap();
    for line in lines {
        writeln!(f, "{line}").unwrap();
    }
}
#[test]
fn idle_and_working_accept_empty_composers_but_prompts_menus_and_drafts_hold() {
    for (agent, idle, busy, permission, menu, draft) in [
        (
            AgentIdentity::Claude,
            include_str!("../../tests/fixtures/screens/claude_idle_fresh_session.txt"),
            include_str!("../../tests/fixtures/screens/claude_working_synthetic.txt"),
            include_str!("../../tests/fixtures/screens/claude_permission_bash_synthetic.txt"),
            include_str!("../../tests/fixtures/screens/claude_choice_ask_user_question.txt"),
            "❯ my draft",
        ),
        (
            AgentIdentity::Codex,
            include_str!("../../tests/fixtures/screens/codex_idle.txt"),
            include_str!("../../tests/fixtures/screens/codex_working_synthetic.txt"),
            include_str!("../../tests/fixtures/screens/codex_approval_command_synthetic.txt"),
            include_str!("../../tests/fixtures/screens/codex_model_switch_synthetic.txt"),
            "› my draft",
        ),
    ] {
        let (_d, s) = fixture();
        seed(&s);
        let path = s.attach_bytes(b"pic", "png").unwrap();
        s.reply("M-1", "Per order.", vec![path.clone()], 2).unwrap();
        let mut f = fleet(&s, "old", agent);
        let e = send(&s, &f, 3);
        assert_eq!(
            e.line(),
            format!(
                "Karl answers your question \"Round tax per order or per line?\" (M-1): Per order.\nPicture: {}",
                path.display()
            )
        );
        for body in [idle, busy] {
            assert_eq!(e.screen(&screen("old", body)), Ok(()), "{body}");
        }
        for body in [permission, menu, "nothing"] {
            assert_eq!(e.screen(&screen("old", body)), Err(Stage::Prompt), "{body}");
        }
        assert_eq!(e.screen(&screen("old", draft)), Err(Stage::Draft));
        let mut hidden_draft = screen("old", idle);
        hidden_draft.draft = Some("unsubmitted".into());
        assert_eq!(e.screen(&hidden_draft), Err(Stage::Draft));
        assert_eq!(e.screen(&screen("different", idle)), Err(Stage::Unverified));
        assert!(e.same_session(&f.terminals[0], Some("sid")));
        assert!(!e.same_session(&f.terminals[0], Some("another")));
        f.terminals[0].incarnation_id = Some("replacement".into());
        assert!(!e.same_session(&f.terminals[0], Some("sid")));
    }
}

#[test]
fn dead_lost_then_raised_and_parked() {
    let (_d, s) = fixture();
    seed(&s);
    s.reply("M-1", "Answer", vec![], 2).unwrap();
    let empty = Fleet {
        complete: true,
        ..Default::default()
    };
    assert!(s.poll(&empty, 3).unwrap().is_empty());
    assert_eq!(s.read().unwrap().deliveries["M-2"].stage, Stage::Dead);
    let mut fallen = json!({"old":{"id":"a","restart_id":"b","at_ms":4,"cause":"reboot","attempts":0,"status":"pending","row":{"node_id":"term:old","handle":"old","label":"A","agent":"claude","cause":"restart","died_at_ms":3,"runtime_id":"r","first_seen_ms":1,"last_seen_ms":2,"identity":{"source":"hook","id":"sid"},"parked":true,"state":"Working"}}});
    let path = s.dir.join("fallen.json");
    fs::write(&path, fallen.to_string()).unwrap();
    assert!(s.poll(&empty, 5).unwrap().is_empty());
    assert_eq!(s.read().unwrap().deliveries["M-2"].stage, Stage::Lost);
    fallen["old"]["raised_as"] = json!("new");
    fallen["old"]["status"] = json!("raised");
    fs::write(path, fallen.to_string()).unwrap();
    let mut f = fleet(&s, "new", AgentIdentity::Claude);
    f.parked.insert("new".into());
    assert!(matches!(s.poll(&f,6).unwrap().as_slice(),[Plan::Wake(n)] if n=="term:new"));
    f.parked.clear();
    assert_eq!(send(&s, &f, 7).target.handle, "new");
}

#[test]
fn claude_multiline_paste_is_one_receipt_only_with_a_complete_matching_wrapper() {
    let (_d, s) = fixture();
    seed(&s);
    let f = fleet(&s, "old", AgentIdentity::Claude);
    let picture = s.attach_bytes(b"pic", "png").unwrap();
    s.reply("M-1", "One\nTwo\nThree", vec![picture], 2).unwrap();
    let e = send(&s, &f, 3);
    let paste = format!(
        "\n\n<pasted_content id=\"2705\">\n{}\n</pasted_content id=\"2705\">\n",
        e.line()
    );
    for other in [format!("quote {paste}"), paste.replacen("2705", "1", 1)] {
        append(&s, &[json!({"type":"user","message":{"content":other}})]);
        assert!(
            e.cursor
                .as_ref()
                .unwrap()
                .scan(e.line(), 2, 4)
                .unwrap()
                .read_at
                .is_none()
        );
    }
    append(
        &s,
        &[
            json!({"type":"user","message":{"content":paste}}),
            json!({"type":"assistant","message":{"id":"final","stop_reason":"end_turn","content":[{"type":"text","text":"Red circle"}]}}),
            json!({"type":"system","subtype":"turn_duration"}),
        ],
    );
    assert!(s.poll(&f, 90_000).unwrap().is_empty());
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-2"].attempts, 1);
    assert_eq!(v.messages[2].reply_to.as_deref(), Some("M-2"));
    assert_eq!(v.messages[2].text, "Red circle");
}

#[test]
fn crash_after_typing_then_claude_reads_and_finishes_a_queued_reply() {
    let (_d, s) = fixture();
    seed(&s);
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.reply("M-1", "Per order", vec![], 2).unwrap();
    let e = send(&s, &f, 3);
    append(
        &s,
        &[
            json!({"type":"queue-operation","operation":"enqueue","content":e.line()}),
            json!({"type":"assistant","message":{"id":"previous","stop_reason":"end_turn","content":[{"type":"text","text":"Earlier work"}]}}),
        ],
    );
    let s = Store::new(&s.dir);
    assert!(s.poll(&f, 300).unwrap().is_empty());
    assert!(s.poll(&f, 90_000).unwrap().is_empty());
    assert_eq!(s.read().unwrap().deliveries["M-2"].read_at_ms, None);
    append(
        &s,
        &[
            json!({"type":"user","sessionId":"sid","timestamp":"400","message":{"role":"user","content":[{"type":"text","text":e.line()}]}}),
        ],
    );
    assert!(s.poll(&f, 99_000).unwrap().is_empty());
    assert_eq!(s.read().unwrap().deliveries["M-2"].read_at_ms, Some(400));
    append(
        &s,
        &[
            json!({"type":"assistant","isSidechain":true,"message":{"id":"wrong","stop_reason":"end_turn","content":[{"type":"text","text":"Subagent"}]}}),
            json!({"type":"assistant","message":{"id":"final","stop_reason":"end_turn","content":[{"type":"thinking","thinking":"private"}]}}),
            json!({"type":"assistant","message":{"id":"final","stop_reason":"end_turn","content":[{"type":"text","text":"Rounded."}]}}),
            json!({"type":"system","subtype":"turn_duration"}),
        ],
    );
    for time in [100_000, 120_000] {
        assert!(Store::new(&s.dir).poll(&f, time).unwrap().is_empty());
    }
    let v = s.read().unwrap();
    assert_eq!(v.messages.len(), 3);
    assert_eq!(v.messages[2].text, "Rounded.");
    assert_eq!(v.threads("term:old")[0].state, State::Settled);
}

#[test]
fn codex_joins_the_report_and_skips_the_closing_message() {
    for reporting in [false, true] {
        let (_d, s) = fixture();
        seed(&s);
        let f = fleet(&s, "old", AgentIdentity::Codex);
        s.reply("M-1", "Per order", vec![], 2).unwrap();
        let e = send(&s, &f, 3);
        assert!(s.poll(&f, 100).unwrap().is_empty());
        assert!(s.poll(&f, 16_000).unwrap().is_empty());
        let next = send(&s, &f, 120_005);
        assert_eq!(next.line(), e.line());
        assert!(next.delivery.retry_at_ms > 31_000);
        let queue = screen(
            "old",
            "• Messages to be submitted after next tool call (press esc to interrupt and send immediately)\n  ↳ Per order\n› Ask Codex to do anything\n  GPT-6-Astra low · ~/work",
        );
        assert_eq!(e.screen(&queue), Ok(()));
        assert_eq!(next.screen(&queue), Err(Stage::Retry));
        append(
            &s,
            &[
                json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"prev","last_agent_message":"Previous"}}),
                json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t"}}),
                json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":e.line()}]}}),
                json!({"type":"event_msg","payload":{"type":"user_message","message":e.line()}}),
                json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"nested","root_turn_id":"t","last_agent_message":"Unrelated"}}),
            ],
        );
        if reporting {
            let report = question("Where next?", 17_000);
            s.mirror(&[Event::report(&report, Kind::Report, 17_000)])
                .unwrap();
            append(
                &s,
                &[
                    json!({"type":"response_item","payload":{"type":"function_call","name":"mcp__stronghold__ask_user","arguments":"{\"question\":\"Where next?\"}"}}),
                ],
            );
        }
        append(
            &s,
            &[
                json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t","last_agent_message":"All done."}}),
            ],
        );
        assert!(s.poll(&f, 19_000).unwrap().is_empty());
        let v = s.read().unwrap();
        assert_eq!(v.messages.len(), 3);
        assert_eq!(
            v.messages[2].text,
            if reporting {
                "Where next?"
            } else {
                "All done."
            }
        );
        assert_eq!(v.messages[2].reply_to.as_deref(), Some("M-2"));
        assert_eq!(v.threads("term:old").len(), 1);
    }
}
#[test]
fn interruption_or_foreign_session_does_not_consume_a_later_answer() {
    for boundary in [
        json!({"type":"user","message":{"content":"[Request interrupted by user]"}}),
        json!({"type":"session_meta","payload":{"id":"other"}}),
        json!({"type":"event_msg","payload":{"type":"turn_aborted"}}),
    ] {
        let (_d, s) = fixture();
        seed(&s);
        let f = fleet(&s, "old", AgentIdentity::Claude);
        s.reply("M-1", "Yes", vec![], 2).unwrap();
        let e = send(&s, &f, 3);
        append(
            &s,
            &[
                json!({"type":"user","message":{"content":e.line()}}),
                boundary,
                json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Unrelated"}}),
            ],
        );
        s.poll(&f, 4).unwrap();
        let v = s.read().unwrap();
        assert_eq!(v.messages.len(), 2);
        assert_eq!(v.deliveries["M-2"].stage, Stage::Interrupted);
    }
}

#[test]
fn notification_is_recorded_once_and_report_badges_and_anonymous_notices_are_skipped() {
    use crate::notify::agent::AgentNotice;
    let (_d, s) = fixture();
    let r = question("Which?", 5);
    s.notice(&r.notice(), 5).unwrap();
    let mut notice =
        AgentNotice::new("Build", Some("Ready"), None, None, None, Origin::default()).unwrap();
    s.notice(&notice, 6).unwrap();
    notice.origin = r.origin.clone();
    s.notice(&notice, 7).unwrap();
    let finish = serde_json::from_value(
        json!({"node_id":"term:old","label":"A","summary":"Closing","at_ms":8,"outcome":"done"}),
    )
    .unwrap();
    History::new(&s.dir)
        .append(&[Event::finish(finish)])
        .unwrap();
    let v = s.read().unwrap();
    assert_eq!(v.messages.len(), 2);
    assert_eq!(v.messages[0].text, "Build\nReady");
    assert_eq!(v.messages[1].text, "Closing");
}
#[test]
fn chat_records_the_answer_after_finish_reply_acknowledges_the_question() {
    use crate::{
        actions::{Action, ActionResult},
        orca::TerminalInput,
    };
    for from_ask in [true, false] {
        let (_d, s) = fixture();
        let mut r = question("Ship it?", 1);
        r.from_ask = from_ask;
        Reports::open(&s.dir.join(crate::agent_reports::FILE))
            .unwrap()
            .accept(r)
            .unwrap();
        let mut queue = AttentionQueue::load(s.dir.join(attention::FILE));
        let result = ActionResult {
            id: 12,
            action: Action::CheckedSend {
                handle: "old".into(),
                agent: None,
                inputs: vec![TerminalInput::line("Yes")],
            },
            outcome: Ok(()),
            note: None,
            prompt_outcome: None,
        };
        queue.track_reply(result.id, &result.action);
        assert!(queue.finish_reply(&result).unwrap());
        let ack = History::new(&s.dir)
            .read()
            .unwrap()
            .events
            .into_iter()
            .find(|e| e.kind == Kind::Acknowledged)
            .unwrap()
            .at_ms;
        assert_eq!(s.read().unwrap().settled["M-1"].at_ms, ack);
        s.chat("old", "Yes", 2, None).unwrap();
        let view = s.read().unwrap();
        let threads = view.threads("term:old");
        assert_eq!(threads.len(), 1);
        let answer = threads[0].messages[1];
        assert_eq!(answer.kind, "chat");
        assert_eq!(answer.reply_to.as_deref(), Some("M-1"));
        assert_eq!(answer.text, "Yes");
    }
}

#[test]
fn chat_cutoff_is_inclusive_and_excludes_later_unrelated_text() {
    for at in [2, 3] {
        let (_d, s) = fixture();
        let r = question("Ship it?", 1);
        s.mirror(&[Event::report(&r, Kind::Acknowledged, 2)])
            .unwrap();
        s.chat("old", "Go ahead", at, None).unwrap();
        assert_eq!(
            s.read().unwrap().messages.len(),
            if at == 2 { 2 } else { 1 }
        );
    }
}

#[test]
fn an_unreceipted_sibling_reply_does_not_mask_a_confirmed_decision() {
    use crate::{ask::replies::Tracker, clan::ClanData, claude::ClaudeData, model::ClanSnapshot};
    let (_d, s) = fixture();
    let path = s.dir.join(crate::agent_reports::FILE);
    let mut store = Reports::open(&path).unwrap();
    store.accept(question("First?", 1)).unwrap();
    store.accept(question("Ship it?", 1000)).unwrap();
    let reports = store.reports.clone();
    drop(store);
    s.reply("M-1", "Yes", vec![], 1500).unwrap();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    let e = send(&s, &f, crate::control::server::now_ms());
    let mut data = ClaudeData {
        identity_terminals: f.terminals.clone(),
        prompt_sources: [("old".into(), s.dir.join("session.jsonl"))].into(),
        ..Default::default()
    };
    let mut tracker = Tracker::default();
    append(
        &s,
        &[
            json!({"type":"assistant","timestamp":"1970-01-01T00:00:01Z","message":{"content":[{"type":"tool_use","name":"report_to_karl","input":{"summary":"Ship it?"}}]}}),
            json!({"type":"user","promptSource":"typed","timestamp":"1970-01-01T00:00:02Z","message":{"content":e.line()}}),
        ],
    );
    assert!(tracker.refresh(&data, &reports).is_empty());
    append(
        &s,
        &[
            json!({"type":"user","promptSource":"typed","timestamp":"1970-01-01T00:00:03Z","message":{"content":"Yes"}}),
        ],
    );
    data.answers = tracker.refresh(&data, &reports);
    let terms = ClanData {
        terminals: f.terminals,
        ..Default::default()
    };
    let mut queue = AttentionQueue::load(s.dir.join(attention::FILE));
    queue
        .refresh_reports(&terms, &ClanSnapshot::build(&terms, 3000), Some(&data))
        .unwrap();
    assert!(Reports::open(&path).unwrap().reports[0].acknowledged);
}

#[test]
fn chat_targets_only_the_latest_open_question_and_never_resends() {
    let (_d, s) = fixture();
    let f = fleet(&s, "old", AgentIdentity::Codex);
    s.chat("old", "ordinary text", 1, None).unwrap();
    assert!(s.read().unwrap().messages.is_empty());
    let first = question("First?", 2);
    let mut second = question("Second?", 3);
    second.from_ask = true;
    s.mirror(&[
        Event::report(&first, Kind::Report, 2),
        Event::report(&second, Kind::Report, 3),
    ])
    .unwrap();
    s.reply("M-1", "One", vec![], 4).unwrap();
    let e = send(&s, &f, 5);
    append(
        &s,
        &[
            json!({"type":"event_msg","timestamp":"6","payload":{"type":"user_message","message":e.line()}}),
            json!({"type":"event_msg","timestamp":"7","payload":{"type":"task_complete","last_agent_message":"Done"}}),
        ],
    );
    s.poll(&f, 8).unwrap();
    s.chat("old", "Two", 9, f.sessions.get("old").cloned())
        .unwrap();
    assert!(s.poll(&f, 100_000).unwrap().is_empty());
    let view = s.read().unwrap();
    assert_eq!(
        view.messages.last().unwrap().reply_to.as_deref(),
        Some("M-2")
    );
    assert_eq!(view.messages.last().unwrap().kind, "chat");
}
#[test]
fn concurrent_import_and_status_writers_keep_unknown_fields_and_unique_ids() {
    let (_d, s) = fixture();
    let future = b"{\"type\":\"message\",\"id\":\"M-9\",\"future\":true}\n";
    fs::write(&s.log.path, future).unwrap();
    std::thread::scope(|scope| {
        for i in 1..=4 {
            let store = s.clone();
            scope.spawn(move || {
                store
                    .mirror(&[Event::report(&question("Next?", i), Kind::Report, i)])
                    .unwrap();
                crate::status_summary::update(&store.dir.join("status-summaries"), "old", |c| {
                    c.explicit = Some(crate::status_summary::Summary {
                        text: format!("Step {i}"),
                        source: "agent".into(),
                        updated_at_ms: i,
                    });
                })
                .unwrap();
            });
        }
    });
    let view = s.read().unwrap();
    assert_eq!(view.messages.len(), 5);
    assert_eq!(view.messages.last().unwrap().id, "M-13");
    assert_eq!(view.statuses.len(), 4);
    assert!(fs::read(&s.log.path).unwrap().starts_with(future));
}

#[test]
fn an_unread_reply_follows_a_summon_after_the_old_session_is_archived() {
    let (_d, s) = fixture();
    seed(&s);
    let old = fleet(&s, "old", AgentIdentity::Claude);
    s.reply("M-1", "Per order", vec![], 2).unwrap();
    let e = send(&s, &old, 3);
    let mut rising = crate::risen::fixture("new");
    rising.original_node_id = "term:old".into();
    s.risen(&rising).unwrap();
    let mut new = fleet(&s, "new", AgentIdentity::Claude);
    let path = s.dir.join("new.jsonl");
    fs::write(&path, "").unwrap();
    new.sessions.insert("new".into(), ("next".into(), path));
    fs::remove_file(s.dir.join("session.jsonl")).unwrap();
    let retried = send(&s, &new, 16_000);
    assert_eq!(retried.target.handle, "new");
    assert_eq!(retried.cursor.as_ref().unwrap().session, "next");
    assert_eq!(retried.line(), e.line());
}

#[test]
fn karl_starts_a_thread_without_a_quote_or_an_implicit_answer() {
    let (_d, s) = fixture();
    seed(&s);
    let f = fleet(&s, "old", AgentIdentity::Codex);
    let picture = s.attach_bytes(b"pic", "png").unwrap();
    let text = "  New topic\ncheck this  ";
    let m = s.send("term:old", text, vec![picture.clone()], 2).unwrap();
    assert!(m.reply_to.is_none());
    let v = s.read().unwrap();
    let t = v.threads("term:old");
    assert_eq!(t[0].state, State::WaitsOnKarl);
    assert_eq!(t[1].state, State::WaitsOnDwarf);
    let e = send(&s, &f, 3);
    assert_eq!(e.line(), format!("{text}\nPicture: {}", picture.display()));
    append(
        &s,
        &[
            json!({"type":"event_msg","payload":{"type":"user_message","message":e.line()}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Checked."}}),
        ],
    );
    assert!(s.poll(&f, 4).unwrap().is_empty());
    let v = s.read().unwrap();
    let t = v.threads("term:old");
    assert_eq!(t[1].state, State::Settled);
    assert_eq!(t[1].messages[1].reply_to.as_ref(), Some(&m.id));
    assert_eq!(v.deliveries[&m.id].stage, Stage::Answered);
}

fn codex_fleet(s: &Store, handles: &[&str], started: i64, now: i64) -> Fleet {
    use crate::{
        claude::ClaudeData,
        codex::{CodexTracker, rollouts::tests::WT},
    };
    let terminals: Vec<_> = handles
        .iter()
        .map(|h| {
            let mut t = fleet(s, h, AgentIdentity::Codex).terminals.remove(0);
            t.worktree_path = Some(WT.into());
            t.agent_started_ms = Some(started);
            t
        })
        .collect();
    let (codex, recent) =
        CodexTracker::new(s.dir.join("rollouts")).refresh_with_rollouts(&terminals, now);
    let data = ClaudeData {
        identity_terminals: terminals.clone(),
        codex,
        message_sessions: Sessions::scan(&terminals, &s.dir.join("session-map.jsonl"), recent),
        ..Default::default()
    };
    Fleet::capture(
        &crate::clan::ClanData {
            terminals,
            ..Default::default()
        },
        &data,
        now,
    )
}

fn rollout(s: &Store, id: &str, at: i64) -> PathBuf {
    use crate::codex::rollouts::tests::{WT, write_rollout};
    write_rollout(
        &s.dir.join("rollouts"),
        "2026/12/17",
        id,
        WT,
        json!("cli"),
        at,
    )
}
fn record(path: &std::path::Path, v: serde_json::Value) {
    writeln!(
        fs::OpenOptions::new().append(true).open(path).unwrap(),
        "{v}"
    )
    .unwrap();
}

#[test]
fn old_codex_rollout_cannot_retarget_pending_reply_and_resume_needs_a_new_turn() {
    let (_d, s) = fixture();
    seed(&s);
    let at = crate::control::server::now_ms();
    let p = rollout(&s, "first", at);
    let a = codex_fleet(&s, &["old"], at - 1000, at);
    s.poll(&a, at).unwrap();
    s.reply("M-1", "Only for A", vec![], at).unwrap();
    let gone = Fleet {
        complete: true,
        ..Default::default()
    };
    s.poll(&gone, at + 1).unwrap();
    let start = at + 3000;
    let b = codex_fleet(&s, &["new"], start, start);
    assert!(b.sessions.is_empty());
    assert!(s.poll(&b, start).unwrap().is_empty());
    assert_eq!(s.read().unwrap().latest("term:old"), "term:old");
    crate::codex::rollouts::tests::set_mtime(&p, start + 1);
    assert!(
        codex_fleet(&s, &["new"], start, start + 1)
            .sessions
            .is_empty()
    );
    record(
        &p,
        json!({"timestamp":(start+2).to_string(),"type":"event_msg","payload":{"type":"task_started","turn_id":"resumed"}}),
    );
    record(
        &p,
        json!({"type":"response_item","payload":{"output":"x".repeat(650_000)}}),
    );
    crate::codex::rollouts::tests::set_mtime(&p, start + 2);
    let resumed = codex_fleet(&s, &["new"], start, start + 3);
    assert_eq!(resumed.sessions["new"].0, "first");
    assert!(s.poll(&resumed, start + 4).unwrap().is_empty());
    assert_eq!(s.read().unwrap().latest("term:old"), "term:old");
    rollout(&s, "stale", at - 10_000);
    assert!(
        codex_fleet(&s, &["new"], start, start + 5)
            .ambiguous
            .is_empty()
    );
}

#[test]
fn ambiguous_codex_click_survives_restart_and_one_or_two_terminals_never_guess() {
    for hits in 0..=2 {
        let (_d, s) = fixture();
        seed(&s);
        let at = crate::control::server::now_ms();
        let paths = [rollout(&s, "one", at - 50), rollout(&s, "two", at)];
        let handles: &[&str] = if hits == 1 {
            &["old"]
        } else {
            &["old", "other"]
        };
        let mut f = codex_fleet(&s, handles, at - 1000, at);
        s.reply("M-1", "Once", vec![], at).unwrap();
        assert!(s.poll(&f, at + 1).unwrap().is_empty());
        assert!(s.read().unwrap().deliveries["M-2"].can_send_anyway());
        assert!(
            s.approve("M-2", at + 2, |_| Err(io::Error::other("gone")))
                .is_err()
        );
        let live = f.terminals[0].clone();
        let mut changed = live.clone();
        changed.incarnation_id = Some("replaced".into());
        assert!(s.approve("M-2", at + 2, |_| Ok(changed.clone())).is_err());
        s.approve("M-2", at + 2, |_| Ok(live.clone())).unwrap();
        assert!(
            s.approve("M-2", at + 3, |_| panic!("already approved"))
                .is_err()
        );
        let s = Store::new(&s.dir);
        f.busy_input.insert("old".into());
        assert!(s.poll(&f, at + 5).unwrap().is_empty());
        assert_eq!(s.read().unwrap().deliveries["M-2"].stage, Stage::Draft);
        f.busy_input.clear();
        let Plan::Send(e) = s.poll(&f, at + 6).unwrap().remove(0) else {
            panic!()
        };
        assert_eq!(e.screen(&screen("old", "› draft")), Err(Stage::Draft));
        assert_eq!(
            e.screen(&screen(
                "old",
                include_str!("../../tests/fixtures/screens/codex_model_switch_synthetic.txt")
            )),
            Err(Stage::Prompt)
        );
        record(
            &paths[1],
            json!({"type":"event_msg","payload":{"type":"user_message","message":e.line()}}),
        );
        let cursors = e
            .delivery
            .approved()
            .unwrap()
            .candidates(s.dir.join("rollouts"), at + 7)
            .unwrap();
        assert_eq!(cursors.len(), 2);
        assert!(e.claim(&s, cursors.clone(), at + 8).unwrap().is_some());
        assert!(e.claim(&s, cursors, at + 9).unwrap().is_none());
        for path in paths.iter().take(hits) {
            record(
                path,
                json!({"type":"event_msg","payload":{"type":"user_message","message":e.line()}}),
            );
            record(
                path,
                json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Just once."}}),
            );
        }
        let s = Store::new(&s.dir);
        for tick in [at + 150_000, at + 300_000] {
            assert!(s.poll(&f, tick).unwrap().is_empty());
        }
        let v = s.read().unwrap();
        assert_eq!(
            v.deliveries["M-2"].stage,
            [Stage::NoReceipt, Stage::Answered, Stage::MultipleReceipts][hits]
        );
        assert_eq!(v.messages.len(), if hits == 1 { 3 } else { 2 });
        assert!(v.session("term:old").is_none());
        s.send("term:old", "Next", vec![], at + 300_001).unwrap();
        assert!(s.poll(&f, at + 300_002).unwrap().is_empty());
        assert!(
            s.read().unwrap().deliveries[&format!("M-{}", v.messages.len() + 1)].can_send_anyway()
        );
    }
}

#[test]
fn starting_or_unreadable_is_not_an_override_offer() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "old", AgentIdentity::Codex);
    s.send("term:old", "Hold", vec![], 1).unwrap();
    fs::remove_file(s.dir.join("session.jsonl")).unwrap();
    for at in [2, 3] {
        assert!(s.poll(&f, at).unwrap().is_empty());
        assert!(!s.read().unwrap().deliveries["M-1"].can_send_anyway());
        assert!(s.send_anyway("M-1", at).is_err());
        f.sessions.clear();
    }
}

#[test]
fn same_claude_process_can_clear_then_raise() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "old", AgentIdentity::Claude);
    s.poll(&f, 1).unwrap();
    f.sessions.get_mut("old").unwrap().0 = "clear".into();
    s.send("term:old", "After clear", vec![], 3).unwrap();
    let e = send(&s, &f, 4);
    assert_eq!(e.cursor.unwrap().session, "clear");
    let mut raised = fleet(&s, "raised", AgentIdentity::Claude);
    raised.sessions.get_mut("raised").unwrap().0 = "clear".into();
    assert_eq!(send(&s, &raised, 30_000).target.handle, "raised");
    assert_eq!(s.read().unwrap().latest("term:old"), "term:raised");
}

#[test]
fn queued_input_dies_with_its_incarnation_even_when_the_file_is_resumed() {
    let (_d, s) = fixture();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.send("term:old", "Queued", vec![], 1).unwrap();
    let e = send(&s, &f, 2);
    append(
        &s,
        &[json!({"type":"queue-operation","operation":"enqueue","content":e.line()})],
    );
    assert!(s.poll(&f, 30_000).unwrap().is_empty());
    let raised = fleet(&s, "raised", AgentIdentity::Claude);
    let retry = send(&s, &raised, 40_000);
    assert_eq!(retry.line(), e.line());
    assert_eq!(retry.target.handle, "raised");
    let restarted = Store::new(&s.dir);
    assert!(restarted.poll(&raised, 100_000).unwrap().is_empty());
    assert!(restarted.poll(&raised, 1_000_000).unwrap().is_empty());
    let v = restarted.read().unwrap();
    assert_eq!(v.deliveries["M-1"].stage, Stage::NoReceipt);
    assert_eq!(v.deliveries["M-1"].attempts, 2);
}

#[test]
fn two_inputs_across_compaction_get_one_closing_message_in_both_threads() {
    let (_d, s) = fixture();
    seed(&s);
    s.mirror(&[Event::report(&question("Second?", 2), Kind::Report, 2)])
        .unwrap();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.reply("M-1", "One", vec![], 3).unwrap();
    let first = send(&s, &f, 4);
    append(
        &s,
        &[json!({"type":"user","message":{"content":first.line()}})],
    );
    s.reply("M-2", "Two", vec![], 5).unwrap();
    let second = send(&s, &f, 6);
    append(
        &s,
        &[
            json!({"type":"system","subtype":"compact_boundary"}),
            json!({"type":"user","isCompactSummary":true,"message":{"content":"summary"}}),
            json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":second.line()}}),
            json!({"type":"assistant","message":{"id":"final","stop_reason":"end_turn","content":[{"type":"text","text":"Did both."}]}}),
            json!({"type":"system","subtype":"turn_duration"}),
        ],
    );
    for at in [7, 8] {
        s.poll(&f, at).unwrap();
    }
    let v = s.read().unwrap();
    assert_eq!(v.messages.len(), 5);
    assert_eq!(v.threads("term:old").len(), 2);
    for id in ["M-3", "M-4"] {
        assert_eq!(v.deliveries[id].stage, Stage::Answered);
    }
    for thread in v.threads("term:old") {
        assert_eq!(thread.messages.last().unwrap().text, "Did both.");
        assert_eq!(thread.state, State::Settled);
    }
}

#[test]
fn read_then_proven_absent_is_terminal_and_slash_commands_are_not_answers() {
    let (_d, s) = fixture();
    seed(&s);
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.chat("old", " /clear", 2, None).unwrap();
    assert_eq!(s.read().unwrap().messages.len(), 1);
    s.reply("M-1", "One", vec![], 3).unwrap();
    let e = send(&s, &f, 4);
    append(&s, &[json!({"type":"user","message":{"content":e.line()}})]);
    s.poll(&f, 5).unwrap();
    let mut gone = Fleet::default();
    s.poll(&gone, 6).unwrap();
    assert_eq!(s.read().unwrap().deliveries["M-2"].stage, Stage::Read);
    gone.complete = true;
    let mut poller = Poller::default();
    poller.poll(&s, &gone, 7).unwrap();
    assert_eq!(s.read().unwrap().deliveries["M-2"].stage, Stage::Read);
    poller.poll(&s, &gone, 600_007).unwrap();
    append(
        &s,
        &[
            json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Late"}}),
        ],
    );
    s.poll(&f, 8).unwrap();
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-2"].stage, Stage::ClosedBeforeAnswer);
    assert_eq!(v.threads("term:old")[0].state, State::Settled);
    assert_eq!(v.messages.len(), 2);
}

#[test]
fn first_history_import_only_keeps_active_reports_and_close_is_not_chat() {
    let (_d, s) = fixture();
    let path = s.dir.join(crate::agent_reports::FILE);
    let mut active = question("Open?", 2);
    active.from_ask = true;
    Reports::open(&path)
        .unwrap()
        .accept(active.clone())
        .unwrap();
    let old = question("Old?", 1);
    let events = [
        Event::report(&old, Kind::Report, 1),
        Event::report(&active, Kind::Report, 2),
    ];
    s.import(&events).unwrap();
    let v = s.read().unwrap();
    assert_eq!(v.messages.iter().filter(|m| v.is_open(m)).count(), 1);
    assert!(v.settled["M-2"].old);
    Reports::open(&path)
        .unwrap()
        .acknowledge_closed(&["old".into()], None, None)
        .unwrap();
    let v = s.read().unwrap();
    assert!(v.settled["M-1"].unanswered);
    assert!(!v.settled["M-1"].in_chat);
    let current = question("New?", 3);
    s.mirror(&[Event::report(&current, Kind::Report, 3)])
        .unwrap();
    s.import(&[Event::report(&current, Kind::Report, 3)])
        .unwrap();
    let v = s.read().unwrap();
    assert!(v.is_open(v.message("M-3").unwrap()));
}

#[test]
fn repeated_holds_do_not_write_leases_or_increment_attempts() {
    let (_d, s) = fixture();
    s.send("term:old", "One", vec![], 1).unwrap();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    let mut poller = Poller::default();
    let mut size = None;
    for at in [2, 30_000, 60_000, 120_000] {
        let Plan::Send(e) = poller.poll(&s, &f, at).unwrap().remove(0) else {
            panic!()
        };
        let mut d = e.delivery.clone();
        d.stage = e
            .screen(&screen(
                "old",
                include_str!("../../tests/fixtures/screens/claude_permission_bash_synthetic.txt"),
            ))
            .unwrap_err();
        assert_eq!(d.stage, Stage::Prompt);
        assert_eq!(d.attempts, 0);
        s.hold(e.previous.as_ref(), d).unwrap();
        let len = s.log.path.metadata().unwrap().len();
        assert_eq!(*size.get_or_insert(len), len);
    }
    send(&s, &f, 150_000);
    assert_eq!(s.read().unwrap().deliveries["M-1"].attempts, 1);
}

#[test]
fn broken_message_log_leaves_legacy_writers_operational() {
    let (_d, s) = fixture();
    fs::create_dir(s.dir.join(FILE)).unwrap();
    let statuses = s.dir.join("status-summaries");
    crate::status_summary::update(&statuses, "old", |c| {
        c.explicit = Some(crate::status_summary::Summary {
            text: "x".into(),
            source: "agent".into(),
            updated_at_ms: 1,
        })
    })
    .unwrap();
    assert!(
        crate::status_summary::load(&statuses, "old")
            .unwrap()
            .explicit
            .is_some()
    );
    let path = s.dir.join(crate::agent_reports::FILE);
    Reports::open(&path)
        .unwrap()
        .accept(question("Open?", 1))
        .unwrap();
    assert_eq!(Reports::open(&path).unwrap().reports.len(), 1);
    assert_eq!(History::new(&s.dir).read().unwrap().events.len(), 1);
    let path = s.dir.join(crate::risen::FILE);
    crate::risen::Risings::load(path.clone())
        .mark(crate::risen::fixture("new"))
        .unwrap();
    assert_eq!(crate::risen::Risings::load(path).entries().len(), 1);
}

#[test]
fn nested_claude_hook_never_replaces_the_interactive_session() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "old", AgentIdentity::Claude);
    let hooks = s.dir.join("session-map.jsonl");
    for (id, source, entry) in [
        ("main", "startup", "cli"),
        ("nested", "startup", "sdk-cli"),
        ("missing", "startup", ""),
        ("empty", "startup", ""),
        ("no-path", "startup", ""),
        ("fresh", "clear", ""),
    ] {
        let path = s.dir.join(format!("{id}.jsonl"));
        if !entry.is_empty() {
            fs::write(
                &path,
                format!("{}\n", json!({"sessionId":id, "entrypoint":entry})),
            )
            .unwrap();
        } else if id == "empty" {
            fs::write(&path, "").unwrap();
        }
        let path = (id != "no-path").then_some(path);
        let pane = crate::claude::HookMappings::pane_key(&f.terminals[0]).unwrap();
        writeln!(
            fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&hooks)
                .unwrap(),
            "{}",
            json!({"sessionId":id, "paneKey":pane,"at":1000,"source":source,"transcriptPath":path})
        )
        .unwrap();
        f.sessions = Sessions::scan(&f.terminals, &hooks, vec![]).verified;
        let expected = if source == "clear" { "fresh" } else { "main" };
        assert_eq!(f.sessions["old"].0, expected);
        s.poll(&f, 1500).unwrap();
        assert_eq!(s.read().unwrap().session("term:old"), Some(expected));
    }
    f.terminals[0].agent_started_ms = Some(3000);
    assert!(
        Sessions::scan(&f.terminals, &hooks, vec![])
            .verified
            .is_empty()
    );
}

#[test]
fn new_process_can_answer_new_questions_but_never_inherits_a_different_session_outbox() {
    for agent in [AgentIdentity::Claude, AgentIdentity::Codex] {
        let (_d, s) = fixture();
        let mut f = fleet(&s, "old", agent);
        s.poll(&f, 2).unwrap();
        s.send("term:old", "Old", vec![], 3).unwrap();
        f.terminals[0].agent_started_ms = Some(10);
        f.sessions.get_mut("old").unwrap().0 = "new".into();
        assert!(s.poll(&f, 11).unwrap().is_empty());
        assert_eq!(s.read().unwrap().deliveries["M-1"].stage, Stage::Dead);
        s.send("term:old", "New", vec![], 12).unwrap();
        assert_eq!(send(&s, &f, 13).line(), "New");
    }
}

#[test]
fn queue_does_not_survive_continue_in_the_same_terminal() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "old", AgentIdentity::Claude);
    s.send("term:old", "Queued", vec![], 2).unwrap();
    let e = send(&s, &f, 3);
    append(
        &s,
        &[json!({"type":"queue-operation","operation":"enqueue","content":e.line()})],
    );
    s.poll(&f, 4).unwrap();
    f.terminals[0].agent_started_ms = Some(5);
    assert_eq!(send(&s, &f, 30_000).line(), "Queued");
    assert!(s.poll(&f, 60_000).unwrap().is_empty());
    assert_eq!(s.read().unwrap().deliveries["M-1"].stage, Stage::NoReceipt);
}

#[test]
fn api_failure_followed_by_an_unrelated_prompt_never_gets_its_answer() {
    let (_d, s) = fixture();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.send("term:old", "Original", vec![], 1).unwrap();
    send(&s, &f, 2);
    append(
        &s,
        &[
            json!({"type":"user","message":{"content":"Original"}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result"},{"type":"text","text":"tool output"}]}}),
            json!({"type":"user","isMeta":true,"message":{"content":"context"}}),
            json!({"type":"assistant","isApiErrorMessage":true,"message":{"stop_reason":"end_turn","content":[{"type":"text","text":"API Error"}]}}),
            json!({"type":"system","subtype":"turn_duration"}),
        ],
    );
    s.poll(&f, 3).unwrap();
    assert_eq!(s.read().unwrap().deliveries["M-1"].stage, Stage::Read);
    append(
        &s,
        &[
            json!({"type":"user","message":{"content":"Unrelated"}}),
            json!({"type":"assistant","message":{"id":"a","stop_reason":"end_turn","content":[{"type":"text","text":"Wrong answer"}]}}),
            json!({"type":"system","subtype":"turn_duration"}),
        ],
    );
    s.poll(&f, 4).unwrap();
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-1"].stage, Stage::Interrupted);
    assert_eq!(v.messages.len(), 1);
}

#[test]
fn transient_absence_or_pending_raise_preserves_the_answer_and_open_questions() {
    let (_d, s) = fixture();
    seed(&s);
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.send("term:old", "Hello", vec![], 2).unwrap();
    send(&s, &f, 3);
    append(&s, &[json!({"type":"user","message":{"content":"Hello"}})]);
    let mut poller = Poller::default();
    let gone = Fleet {
        complete: true,
        ..Default::default()
    };
    poller.poll(&s, &gone, 4).unwrap();
    assert_eq!(s.read().unwrap().deliveries["M-2"].stage, Stage::Read);
    let mut fallen = json!({"old": {
        "id":"a", "restart_id":"b", "at_ms":5, "cause":"reboot", "attempts":0,
        "status":"pending", "row":{
            "node_id":"term:old", "handle":"old", "label":"A", "agent":"claude",
            "cause":"restart", "died_at_ms":5, "runtime_id":"r", "first_seen_ms":1,
            "last_seen_ms":4, "identity":{"source":"hook","id":"sid"},
            "parked":false, "state":"Working"
        }
    }});
    let path = s.dir.join("fallen.json");
    fs::write(&path, fallen.to_string()).unwrap();
    for at in [5, 800_000] {
        poller.poll(&s, &gone, at).unwrap();
    }
    assert!(s.read().unwrap().settled.is_empty());
    fallen["old"]["status"] = json!("raised");
    fallen["old"]["raised_as"] = json!("new");
    fs::write(&path, fallen.to_string()).unwrap();
    let raised = fleet(&s, "new", AgentIdentity::Claude);
    append(
        &s,
        &[
            json!({"type":"assistant","message":{"id":"final","stop_reason":"end_turn","content":[{"type":"text","text":"Back"}]}}),
            json!({"type":"system"}),
        ],
    );
    poller.poll(&s, &raised, 900_000).unwrap();
    assert_eq!(s.read().unwrap().latest("term:old"), "term:new");
    assert_eq!(s.read().unwrap().deliveries["M-2"].stage, Stage::Answered);
    for at in [1_000_000, 1_600_000] {
        poller.poll(&s, &gone, at).unwrap();
    }
    assert!(s.read().unwrap().settled["M-1"].unanswered);
}

#[test]
fn one_check_in_flight_and_intervals_back_off_to_thirty_seconds() {
    let (_d, s) = fixture();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.send("term:old", "Hello", vec![], 1).unwrap();
    let mut poller = Poller::default();
    let mut times = vec![];
    for at in (1000..=83_000).step_by(1000) {
        let plans = poller.poll(&s, &f, at).unwrap();
        if let [Plan::Send(e)] = plans.as_slice() {
            times.push(at);
            let mut d = e.delivery.clone();
            d.stage = Stage::Prompt;
            s.hold(e.previous.as_ref(), d).unwrap();
        }
    }
    assert_eq!(times, [1000, 3000, 8000, 23000, 53000, 83000]);
    let plans = poller.poll(&s, &f, 113_000).unwrap();
    assert_eq!(plans.len(), 1);
    assert!(poller.poll(&s, &f, 200_000).unwrap().is_empty());
    drop(plans);
    assert_eq!(poller.poll(&s, &f, 200_001).unwrap().len(), 1);
}

#[test]
fn send_anyway_finds_a_new_rollout_and_never_uses_another_dwarfs_identical_text() {
    let (_d, s) = fixture();
    let now = crate::control::server::now_ms();
    let other = rollout(&s, "other", now);
    let f = codex_fleet(&s, &["old", "other"], now - 1000, now);
    for h in ["old", "other"] {
        s.send(&format!("term:{h}"), "Status?", vec![], now)
            .unwrap();
    }
    assert!(s.poll(&f, now).unwrap().is_empty());
    for id in ["M-1", "M-2"] {
        s.approve(id, now, |h| {
            Ok(f.terminals.iter().find(|t| t.handle == h).unwrap().clone())
        })
        .unwrap();
    }
    let plans = s.poll(&f, now).unwrap();
    assert_eq!(plans.len(), 2);
    for plan in plans {
        let Plan::Send(e) = plan else { panic!() };
        assert_eq!(e.line(), format!("Status? ({})", e.delivery.id));
        let cursors = e
            .delivery
            .approved()
            .unwrap()
            .candidates(s.dir.join("rollouts"), now)
            .unwrap();
        e.claim(&s, cursors, now).unwrap().unwrap();
    }
    let fresh = rollout(&s, "first", now + 1);
    for (p, id, answer) in [(&other, "M-2", "Other"), (&fresh, "M-1", "First")] {
        record(
            p,
            json!({"type":"event_msg","payload":{"type":"user_message","message":format!("Status? ({id})")}}),
        );
        record(
            p,
            json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":answer}}),
        );
    }
    let f = codex_fleet(&s, &["old", "other"], now - 1000, now + 2);
    Store::new(&s.dir).poll(&f, now + 2).unwrap();
    let v = s.read().unwrap();
    for (id, answer) in [("M-1", "First"), ("M-2", "Other")] {
        assert_eq!(v.deliveries[id].stage, Stage::Answered);
        assert_eq!(
            v.messages.iter().find(|m| v.answers(m, id)).unwrap().text,
            answer
        );
    }
}

#[test]
fn unused_approval_does_not_follow_a_raise() {
    let (_d, s) = fixture();
    let now = crate::control::server::now_ms();
    rollout(&s, "one", now);
    let f = codex_fleet(&s, &["old", "other"], now - 1000, now);
    s.send("term:old", "Status?", vec![], now).unwrap();
    s.poll(&f, now).unwrap();
    s.approve("M-1", now, |_| Ok(f.terminals[0].clone()))
        .unwrap();
    let mut rising = crate::risen::fixture("new");
    rising.original_node_id = "term:old".into();
    s.risen(&rising).unwrap();
    let new = codex_fleet(&s, &["new"], now - 1000, now + 1);
    let e = send(&s, &new, now + 1);
    assert_eq!(e.line(), "Status?");
    assert!(e.delivery.approved().is_none());
    assert_eq!(e.target.handle, "new");
}

#[test]
fn an_ordinary_receipt_beats_a_later_unused_approval() {
    let (_d, s) = fixture();
    let now = crate::control::server::now_ms();
    let p = rollout(&s, "one", now);
    let f = codex_fleet(&s, &["old"], now - 1000, now);
    s.send("term:old", "Status?", vec![], now).unwrap();
    let e = send(&s, &f, now);
    let f = codex_fleet(&s, &["old", "other"], now - 1000, now + 120_000);
    s.poll(&f, now + 120_000).unwrap();
    s.approve("M-1", now + 120_001, |_| Ok(f.terminals[0].clone()))
        .unwrap();
    record(
        &p,
        json!({"type":"event_msg","payload":{"type":"user_message","message":e.line()}}),
    );
    record(
        &p,
        json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Done"}}),
    );
    assert!(s.poll(&f, now + 120_002).unwrap().is_empty());
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-1"].stage, Stage::Answered);
    assert_eq!(v.deliveries["M-1"].attempts, 1);
}

#[test]
fn card_comments_are_unaddressed_and_sorted_by_time() {
    let (_d, s) = fixture();
    s.comment("B-4", "Second", vec![], 20).unwrap();
    let m = s.comment("B-4", "First", vec![], 10).unwrap();
    s.comment("B-5", "Elsewhere", vec![], 1).unwrap();
    assert_eq!(m.from, KARL);
    assert_eq!(m.kind, "comment");
    assert!(m.to.is_empty());
    assert_eq!(m.card.as_deref(), Some("B-4"));
    assert_eq!(
        s.read()
            .unwrap()
            .card_thread("B-4")
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["First", "Second"]
    );
    assert!(s.comment("B-4", "", vec![], 21).is_err());
    assert!(s.comment("B-4", "bad\x1b", vec![], 22).is_err());
}

mod comments;
