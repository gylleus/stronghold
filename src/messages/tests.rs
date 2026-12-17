use super::*;
use crate::{
    agent_reports::{Report, Store as Reports},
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
    s.import(&[Event::report(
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
    s.reconcile(&[("term:old".into(), Some("sid".into()))], 5)
        .unwrap();
    s.reconcile(&[("term:raised".into(), Some("sid".into()))], 6)
        .unwrap();
    status("raised", "D", "auto", 7);
    status("raised", "E", "auto", 3_600_001);
    let mut risen = crate::risen::fixture("new");
    risen.original_node_id = "term:raised".into();
    crate::risen::Risings::load(s.dir.join(crate::risen::FILE))
        .mark(risen)
        .unwrap();
    fs::remove_file(s.dir.join(crate::risen::FILE)).unwrap();
    s.reconcile(&[("term:new".into(), Some("new_sid".into()))], 8)
        .unwrap();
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
        let next = send(&s, &f, 16_000);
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
            s.import(&[Event::report(&report, Kind::Report, 17_000)])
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
fn interruption_compaction_or_resume_does_not_consume_a_later_answer() {
    for boundary in [
        json!({"type":"user","message":{"content":"[Request interrupted by user]"}}),
        json!({"type":"system","subtype":"compact_boundary"}),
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
fn chat_targets_only_the_latest_open_question_and_never_resends() {
    let (_d, s) = fixture();
    let f = fleet(&s, "old", AgentIdentity::Codex);
    s.chat("old", "ordinary text", 1, None).unwrap();
    assert!(s.read().unwrap().messages.is_empty());
    let first = question("First?", 2);
    let mut second = question("Second?", 3);
    second.from_ask = true;
    s.import(&[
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
    assert!(s.addressed_elsewhere(&second, Some(6)).unwrap());
    assert!(!s.addressed_elsewhere(&second, Some(9)).unwrap());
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
                    .import(&[Event::report(&question("Next?", i), Kind::Report, i)])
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
