use super::*;
use crate::{
    actions::{Action, ActionResult},
    agent_reports::Store,
    attention::{self, AttentionQueue},
    clan::ClanData,
    codex::{CodexSession, Rollout, RolloutMatch},
    model::{ClanSnapshot, NodeId, NodeState},
    orca::TerminalInput,
    review::mark::Origin,
};
use serde_json::json;
use std::io::Write;

const MENU: &str = "Pick the design: A, B or C?";
const BINARY: &str = "Shall I post the follow-up?";

fn report(summary: &str) -> Report {
    Report::new(
        &json!({"summary":summary,"kind":"question"}),
        Origin {
            terminal_handle: Some("t".into()),
            ..Default::default()
        },
        1_000,
    )
    .unwrap()
}

fn append(path: &std::path::Path, at: u8, mut record: Value) {
    record["timestamp"] = json!(format!("1970-01-01T00:{:02}:{:02}Z", at / 60, at % 60));
    writeln!(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap(),
        "{record}"
    )
    .unwrap();
}

fn user(text: &str) -> Value {
    json!({"type":"user","promptSource":"typed","origin":{"kind":"human"},"message":{"content":text}})
}

#[test]
fn keep_ambiguous_partial_and_unrelated_replies() {
    for reply in [
        "why?",
        "what PR? why is anyone else involved?",
        "yes?",
        "yes, but wait",
        "yes. Wait for the next build",
        "check CI",
        "King: go ahead",
        "yes. Why?",
        "/resume",
        "Stronghold: proceed",
    ] {
        assert!(!decision(BINARY, reply), "{reply}");
    }
    assert!(!decision("Post it? Merge it too?", "yes"));
    assert!(!decision(MENU, "yes"));
    assert!(!decision(MENU, "D"));
    assert!(decision(MENU, "go with option A"));
    assert!(decision("Postgres or SQLite?", "SQLite"));
    assert!(!decision("Should we keep 2 copies?", "2"));
    assert!(decision("Pick one\n1. Now\n2. Later", "2"));
    assert!(!decision("Do a build?", "A"));
    assert!(decision(MENU, "i think i prefer A. it's most clean."));
    assert!(decision("Pick when to archive\n1. Now\n2. Later", "gogogo"));
    assert!(decision(BINARY, "No."));
}

#[test]
fn claude_backfill_requires_this_question_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("claude.jsonl");
    let store = dir.path().join(crate::agent_reports::FILE);
    let load = || AttentionQueue::load(dir.path().join(attention::FILE));
    let r = report(MENU);
    Store::open(&store).unwrap().accept(r.clone()).unwrap();
    let terms = ClanData {
        terminals: vec![Terminal {
            handle: "t".into(),
            connected: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut data = ClaudeData {
        identity_terminals: terms.terminals.clone(),
        prompt_sources: [("t".to_owned(), path.clone())].into(),
        ..Default::default()
    };
    let mut tracker = Tracker::default();
    let scan = |t: &mut Tracker, d: &ClaudeData| t.refresh(d, std::slice::from_ref(&r));
    append(&path, 0, user("A"));
    append(
        &path,
        1,
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__stronghold__report_to_karl","input":{"summary":MENU}}]}}),
    );
    append(&path, 2, user("what's the difference?"));
    append(
        &path,
        3,
        json!({"type":"user","message":{"content":[{"type":"tool_result","content":"A"}]}}),
    );
    let mut forwarded = user("A");
    forwarded["from"] = json!({"kind":"agent"});
    append(&path, 4, forwarded);
    append(
        &path,
        5,
        user("You have 1 orchestration message. Run `orca orchestration check`."),
    );
    append(&path, 6, user("Stronghold: go ahead"));
    append(
        &path,
        7,
        json!({"type":"assistant","message":{"content":[{"type":"text","text":"Building A"}]}}),
    );
    assert!(scan(&mut tracker, &data).is_empty());
    let state = |q: &mut AttentionQueue, data: &ClaudeData| {
        let mut snapshot = ClanSnapshot::build(&terms, 100_000);
        q.refresh_reports(&terms, &snapshot, Some(data)).unwrap();
        snapshot.apply_reports(q.ordered_entries());
        snapshot.node(&NodeId::terminal("t")).unwrap().state
    };
    assert_eq!(state(&mut load(), &data), NodeState::NeedsInput);
    append(&path, 8, user("I think I prefer A. It's clean."));
    data.answers = scan(&mut tracker, &data);
    assert_eq!(data.answers, scan(&mut Tracker::default(), &data));
    assert!(!confirmed(
        &data,
        &Terminal {
            connected: true,
            handle: "other".into(),
            ..Default::default()
        },
        &r
    ));
    assert_ne!(state(&mut load(), &data), NodeState::NeedsInput);
    assert!(load().ordered_entries().is_empty());
    let mut new = report("Shall I start?");
    new.at_ms = 9_000;
    Store::open(&store).unwrap().accept(new).unwrap();
    assert_eq!(state(&mut load(), &data), NodeState::NeedsInput);
    assert_eq!(load().ordered_entries().len(), 1);
}

#[test]
fn codex_requires_an_unambiguous_rollout_and_a_decision_after_the_matching_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("codex.jsonl");
    let mut data = ClaudeData::default();
    data.codex.insert(
        "t".into(),
        CodexSession {
            activity: None,
            usage: None,
            rollout: RolloutMatch {
                ambiguous: false,
                rollout: Rollout {
                    path: path.clone(),
                    session_id: "s".into(),
                    cwd: "/test".into(),
                    modified_ms: 0,
                },
            },
        },
    );
    let mut tracker = Tracker::default();
    let r = report(BINARY);
    append(
        &path,
        1,
        json!({"type":"response_item","payload":{"type":"custom_tool_call","input":format!("report_to_karl({BINARY})")}}),
    );
    append(
        &path,
        2,
        json!({"type":"event_msg","payload":{"type":"user_message","message":"what PR? why is anyone else involved?"}}),
    );
    let message = |text: &str| json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":text}]}}});
    let mut machine = message("yes");
    machine["payload"]["item"]["from"] = json!({"kind":"agent"});
    append(&path, 3, machine);
    append(
        &path,
        4,
        json!({"type":"event_msg","payload":{"type":"task_complete"}}),
    );
    assert!(tracker.refresh(&data, std::slice::from_ref(&r)).is_empty());
    append(&path, 5, message("yes"));
    data.codex.get_mut("t").unwrap().rollout.ambiguous = true;
    assert!(tracker.refresh(&data, std::slice::from_ref(&r)).is_empty());
    data.codex.get_mut("t").unwrap().rollout.ambiguous = false;
    assert!(tracker.refresh(&data, &[report("Different?")]).is_empty());
    assert!(
        tracker
            .refresh(&data, &[r.clone(), report("Second question?")])
            .is_empty()
    );
    assert_eq!(tracker.refresh(&data, &[r]).len(), 1);
}

#[test]
fn injected_decision_and_coordinator_forward_are_excluded_even_on_replay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("claude.jsonl");
    let store = dir.path().join(crate::agent_reports::FILE);
    let mut r = report(BINARY);
    r.from_ask = true;
    Store::open(&store).unwrap().accept(r).unwrap();
    let mut q = AttentionQueue::load(dir.path().join(attention::FILE));
    q.agent_input("t", "yes").unwrap();
    let reports = Store::open(&store).unwrap().reports.clone();
    let mut data = ClaudeData {
        prompt_sources: [("t".to_owned(), path.clone())].into(),
        ..Default::default()
    };
    append(
        &path,
        1,
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"ask_user","input":{"question":BINARY}}]}}),
    );
    append(&path, 2, user("yes"));
    assert!(Tracker::default().refresh(&data, &reports).is_empty());
    data.forwards.insert(
        "coordinator".into(),
        vec![crate::clan::Forward {
            target: "t".into(),
            at_ms: Some(3000),
        }],
    );
    append(&path, 3, user("go ahead"));
    let mut tracker = Tracker::default();
    assert!(tracker.refresh(&data, &reports).is_empty());
    append(&path, 64, user("no"));
    assert_eq!(tracker.refresh(&data, &reports).len(), 1);
}

#[test]
fn composer_and_king_acknowledge_only_the_question_sent_successfully() {
    for checked in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::agent_reports::FILE);
        let load = || AttentionQueue::load(dir.path().join(attention::FILE));
        let save = |q| Store::open(&path).unwrap().accept(report(q)).unwrap();
        save(MENU);
        let mut queue = load();
        let action = if checked {
            Action::CheckedSend {
                handle: "t".into(),
                agent: None,
                inputs: vec![TerminalInput::line("B")],
            }
        } else {
            Action::Send {
                handle: "t".into(),
                input: TerminalInput::line("Karl chose B"),
            }
        };
        let mut result = ActionResult {
            id: 12,
            action: action.clone(),
            outcome: Err("not sent".into()),
            note: None,
            prompt_outcome: None,
        };
        queue.track_reply(result.id, &action);
        assert!(!queue.finish_reply(&result).unwrap());
        assert_eq!(load().ordered_entries().len(), 1);
        result.outcome = Ok(());
        queue.track_reply(result.id, &action);
        save("Use A or B?");
        queue.finish_reply(&result).unwrap();
        assert_eq!(load().ordered_entries().len(), 1);
        queue.track_reply(result.id, &action);
        assert!(queue.finish_reply(&result).unwrap());
        assert!(load().ordered_entries().is_empty());
    }
}
