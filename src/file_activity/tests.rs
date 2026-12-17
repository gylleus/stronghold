use super::*;
use serde_json::json;
use std::io::Write;

fn binding(path: PathBuf) -> Binding {
    Binding {
        actor: "dwarf".into(),
        owner: "terminal".into(),
        generation: "one".into(),
        path,
    }
}
fn call(id: &str, name: &str) -> String {
    json!({"message":{"content":[{"type":"tool_use","id":id,"name":name,"input":{}}]}}).to_string()
        + "\n"
}
fn result(id: &str, error: bool) -> String {
    json!({"message":{"content":[{"type":"tool_result","tool_use_id":id,"is_error":error}]}})
        .to_string()
        + "\n"
}
fn activity_poll(w: &mut Watch, now: i64) -> Vec<Event> {
    w.poll(now)
        .into_iter()
        .filter(|e| e.kind != Kind::Stop)
        .collect()
}

fn append(path: &std::path::Path, s: &str) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(s.as_bytes())
        .unwrap();
}

#[test]
fn codex_code_mode_array_result_completes_a_write() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut watch = Watch::default();
    watch.bind(vec![binding(file.path().into())]);
    activity_poll(&mut watch, 0);
    append(
        file.path(),
        &(json!({"type":"response_item","payload":{
            "type":"custom_tool_call","name":"exec","call_id":"patch",
            "input":"text(await tools.apply_patch(\"*** Begin Patch\\n*** End Patch\"));"
        }})
        .to_string()
            + "\n"),
    );
    assert!(activity_poll(&mut watch, 1).is_empty());
    append(
        file.path(),
        &(json!({"type":"response_item","payload":{
            "type":"custom_tool_call_output","call_id":"patch","output":[
                {"type":"input_text","text":"Script completed\nOutput:\n"},
                {"type":"input_text","text":"Success. Updated the following files:\nM sample"}
            ]
        }})
        .to_string()
            + "\n"),
    );
    assert_eq!(
        activity_poll(&mut watch, 2)
            .iter()
            .map(|e| e.kind)
            .collect::<Vec<_>>(),
        vec![Kind::Write]
    );
}
#[test]
fn history_partial_lines_duplicate_ids_and_failed_writes_do_not_animate() {
    let file = tempfile::NamedTempFile::new().unwrap();
    append(file.path(), &call("old", "Edit"));
    let mut w = Watch::default();
    w.bind(vec![binding(file.path().into())]);
    assert!(activity_poll(&mut w, 1000).is_empty());
    append(file.path(), &result("old", false));
    assert!(activity_poll(&mut w, 1001).is_empty());
    let read = call("read", "Read");
    append(file.path(), &read[..10]);
    assert!(activity_poll(&mut w, 1002).is_empty());
    append(file.path(), &read[10..]);
    assert_eq!(activity_poll(&mut w, 1003)[0].kind, Kind::Read);
    append(file.path(), &read);
    assert!(activity_poll(&mut w, 1004).is_empty());
    append(file.path(), &call("bad", "Write"));
    append(file.path(), &result("bad", true));
    assert!(activity_poll(&mut w, 1005).is_empty());
    append(file.path(), &call("good", "NotebookEdit"));
    assert!(activity_poll(&mut w, 1006).is_empty());
    append(file.path(), &result("good", false));
    assert_eq!(activity_poll(&mut w, 1007)[0].kind, Kind::Write);
}
#[test]
fn rotation_truncation_and_rebinding_start_at_eof() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events");
    std::fs::write(&path, "").unwrap();
    let mut w = Watch::default();
    let b = binding(path.clone());
    w.bind(vec![b.clone()]);
    activity_poll(&mut w, 0);
    append(&path, &call("first", "Read"));
    assert_eq!(activity_poll(&mut w, 1).len(), 1);
    std::fs::write(&path, "").unwrap();
    assert!(activity_poll(&mut w, 2).is_empty());
    append(&path, &call("second", "Read"));
    assert_eq!(activity_poll(&mut w, 3).len(), 1);
    let replacement = dir.path().join("new");
    std::fs::write(&replacement, call("history", "Read")).unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    assert!(activity_poll(&mut w, 4).is_empty());
    append(&path, &call("third", "Read"));
    assert_eq!(activity_poll(&mut w, 5).len(), 1);
    append(&path, &call("previous-owner", "Read"));
    w.bind(vec![Binding {
        generation: "two".into(),
        ..b
    }]);
    assert!(activity_poll(&mut w, 6).is_empty());
}
#[test]
fn oversized_record_does_not_block_following_activity() {
    let f = tempfile::NamedTempFile::new().unwrap();
    let mut w = Watch::default();
    w.bind(vec![binding(f.path().into())]);
    activity_poll(&mut w, 0);
    append(f.path(), &"x".repeat(300_000));
    append(f.path(), "\n");
    append(f.path(), &call("next", "Glob"));
    let events: Vec<_> = (1..15).flat_map(|t| activity_poll(&mut w, t)).collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, Kind::Search);
}
#[test]
fn mailbox_is_bounded_and_preserves_writes_and_identity() {
    let inbox = Inbox::default();
    let b = binding("/tmp/example".into());
    inbox.push(Event {
        binding: b.clone(),
        kind: Kind::Write,
        at_ms: 0,
    });
    inbox.push(Event {
        binding: b.clone(),
        kind: Kind::Read,
        at_ms: 1,
    });
    assert_eq!(inbox.drain()[0].kind, Kind::Write);
    inbox.push(Event {
        binding: b.clone(),
        kind: Kind::Write,
        at_ms: 0,
    });
    inbox.push(Event {
        binding: Binding {
            generation: "two".into(),
            ..b.clone()
        },
        kind: Kind::Read,
        at_ms: 1,
    });
    assert_eq!(inbox.drain()[0].binding.generation, "two");
    for i in 0..1000 {
        inbox.push(Event {
            binding: Binding {
                actor: i.to_string(),
                ..b.clone()
            },
            kind: Kind::Read,
            at_ms: 1,
        });
    }
    assert_eq!(inbox.drain().len(), 256);
}
#[test]
fn codex_direct_and_single_literal_wrappers_are_classified_without_evaluation() {
    use parse::classify;
    assert_eq!(
        classify("functions.apply_patch", &json!("patch")),
        Some(Kind::Write)
    );
    assert_eq!(
        classify(
            "exec",
            &json!(
                r#"text(await tools.exec_command({cmd:"rg cart src", max_output_tokens:1000}));"#
            )
        ),
        Some(Kind::Search)
    );
    assert_eq!(
        classify("exec", &json!(r#"text(await tools.apply_patch("patch"));"#)),
        Some(Kind::Write)
    );
    for script in [
        "if (false) await tools.apply_patch(patch)",
        "text(await tools.exec_command({cmd:variable}))",
        "await Promise.all([tools.apply_patch(patch)])",
        "text(await tools.exec_command({cmd:`cat file`}))",
    ] {
        assert_eq!(classify("exec", &json!(script)), None);
    }
    for command in [
        "echo cat example",
        "rg x; rm file",
        "cat file > output",
        "find . -delete",
        "sed -i s/a/b/ file",
    ] {
        assert_eq!(
            classify("exec_command", &json!({"cmd":command})).filter(|k| !k.is_command()),
            None
        );
    }
}
#[test]
fn codex_write_needs_explicit_success_and_recent_records() {
    use parse::{Record, records};
    let call = json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","call_id":"p","input":"patch"}});
    assert!(matches!(
        records(call.to_string().as_bytes(), 0)[0],
        Record::Call {
            kind: Kind::Write,
            ..
        }
    ));
    for (output, success) in [
        ("Success. Updated the following files:\nM file", true),
        ("Error: patch failed", false),
        ("Script running with cell ID 4", false),
        ("unknown", false),
    ] {
        let v = json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"p","output":output}});
        assert!(
            matches!(records(v.to_string().as_bytes(),0)[0], Record::Result {success:s,..} if s==success)
        );
    }
    let stale = json!({"timestamp":"2020-01-01T00:00:00Z","message":{"content":[{"type":"tool_use","id":"x","name":"Read"}]}});
    assert!(records(stale.to_string().as_bytes(), 1_800_000_000_000).is_empty());
}

#[test]
fn ambiguous_sessions_duplicate_paths_and_replaced_terminals_never_get_an_actor() {
    use crate::claude::sessions::SessionInfo;
    use crate::codex::{CodexSession, Rollout, RolloutMatch};
    let terminal = Terminal {
        handle: "a".into(),
        pty_id: Some("pty1".into()),
        ..Default::default()
    };
    let session = SessionInfo {
        session_id: "s".into(),
        transcript_path: "claude.jsonl".into(),
        dir: None,
        modified_ms: 0,
        cwd_from_transcript: None,
    };
    let mut data = ClaudeData {
        identity_terminals: vec![terminal.clone()],
        ..Default::default()
    };
    data.session_by_handle.insert(
        "a".into(),
        SessionMatch::Ambiguous {
            candidates: vec![session.clone()],
            chosen: Some(session.clone()),
        },
    );
    assert!(bindings(&data).is_empty());
    data.session_by_handle
        .insert("a".into(), SessionMatch::Unique(session.clone()));
    let b = bindings(&data).remove(0);
    assert!(b.current(std::slice::from_ref(&terminal)));
    assert!(!b.current(&[Terminal {
        pty_id: Some("pty2".into()),
        ..terminal.clone()
    }]));
    data.identity_terminals.push(Terminal {
        handle: "b".into(),
        ..terminal.clone()
    });
    data.session_by_handle
        .insert("b".into(), SessionMatch::Unique(session));
    assert!(bindings(&data).is_empty());
    data.session_by_handle.clear();
    data.codex.insert(
        "a".into(),
        CodexSession {
            activity: None,
            rollout: RolloutMatch {
                ambiguous: true,
                rollout: Rollout {
                    session_id: "c".into(),
                    path: "codex.jsonl".into(),
                    cwd: "/repo".into(),
                    modified_ms: 0,
                },
            },
            usage: None,
        },
    );
    assert!(bindings(&data).is_empty());
    data.codex.get_mut("a").unwrap().rollout.ambiguous = false;
    assert_eq!(bindings(&data)[0].actor, "a");
}

/// Opt-in local audit; never persists transcript contents or executes tools.
#[test]
#[ignore]
fn audit_live_activity() {
    use crate::claude::{self, *};
    use std::io::{BufRead, BufReader};
    let path = std::env::var("STRONGHOLD_ACTIVITY_CLAN").expect("ctl clan_data JSON path");
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let terminals: Vec<crate::orca::Terminal> =
        serde_json::from_value(value["result"]["terminals"].clone()).unwrap();
    let config = ClaudeWorkerConfig::default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let mut data = claude::worker::collect(
        &SessionLocator::new(config.projects_root),
        &mut SubagentWatcher::new(),
        &mut UsageTracker::new(),
        &mut TurnTracker::new(),
        &terminals,
        &claude::hook::load_hook_mappings(&config.session_map_path),
        now,
    );
    data.codex =
        crate::codex::CodexTracker::new(config.codex_sessions_root).refresh(&terminals, now);
    let bindings = bindings(&data);
    println!(
        "terminals={} claude={} codex={} bindings={}",
        terminals.len(),
        data.session_by_handle.len(),
        data.codex.len(),
        bindings.len()
    );
    for b in bindings {
        let mut calls = 0;
        let mut recognized = 0;
        let mut writes = 0;
        let mut results = 0;
        for line in BufReader::new(std::fs::File::open(&b.path).unwrap())
            .lines()
            .map_while(Result::ok)
        {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            let at = v["timestamp"]
                .as_str()
                .and_then(claude::subagents::parse_iso_ms)
                .unwrap_or(0);
            if now - at > 3_600_000 {
                continue;
            }
            calls += usize::from(matches!(
                v["payload"]["type"].as_str(),
                Some("function_call" | "custom_tool_call")
            ));
            calls += v
                .pointer("/message/content")
                .and_then(serde_json::Value::as_array)
                .map_or(0, |bs| {
                    bs.iter().filter(|b| b["type"] == "tool_use").count()
                });
            v.as_object_mut().unwrap().remove("timestamp");
            for r in parse::records(v.to_string().as_bytes(), now) {
                match r {
                    parse::Record::Call { kind, .. } => {
                        recognized += usize::from(kind != Kind::Stop)
                    }
                    parse::Record::Resume { .. } => {}
                    parse::Record::Result { success, .. } => {
                        results += 1;
                        writes += usize::from(success);
                    }
                }
            }
        }
        println!(
            "{} provider={} calls={} recognized={} successful_results={}/{}",
            b.actor,
            if b.path.to_string_lossy().contains(".codex") {
                "codex"
            } else {
                "claude"
            },
            calls,
            recognized,
            writes,
            results
        );
    }
}

#[test]
fn literal_read_only_shell_chains_and_javascript_strings() {
    for command in [
        "rg cart src && cat Cargo.toml",
        "sed -n '1,80p' src/app.rs; rg --files src",
        "cat README.md | head -40",
    ] {
        assert!(
            parse::classify("Bash", &json!({"command":command}))
                .is_some_and(|kind| matches!(kind, Kind::Read | Kind::Search)),
            "{command}"
        );
    }
    for command in [
        "rg x; rm file",
        "cat x | sh",
        "echo 'cat x'",
        "cat $(touch x)",
        "sed -n 'w output' file",
        "sed -n '1p' file -e 'w output'",
        "uniq input output",
        "sort -ro output input",
        "tree -fo output",
        "less -o output input",
        "fd -Hx sh",
        "find . -exec rm {} +",
        "fd --exec-batch=sh",
    ] {
        assert_eq!(
            parse::classify("Bash", &json!({"command":command})).filter(|k| !k.is_command()),
            None,
            "{command}"
        );
    }
    assert_eq!(
        parse::classify(
            "exec",
            &json!(r#"text(await tools.exec_command({cmd:"rg \'cart\' src"}));"#)
        ),
        Some(Kind::Search)
    );
    assert_eq!(
        parse::classify(
            "exec",
            &json!(
                "// @exec: {\"max_output_tokens\": 1000}\ntext(await tools.exec_command({cmd:'cat README.md'}));"
            )
        ),
        Some(Kind::Read)
    );
}

#[test]
fn next_tool_and_turn_end_stop_streams_even_when_the_tool_is_opaque() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut w = Watch::default();
    w.bind(vec![binding(file.path().into())]);
    w.poll(0);
    append(file.path(), &call("r", "Read"));
    assert_eq!(w.poll(1)[0].kind, Kind::Read);
    append(file.path(), &call("next", "Unknown"));
    assert_eq!(w.poll(2)[0].kind, Kind::Stop);
    append(file.path(), &call("w", "Write"));
    w.poll(3);
    append(file.path(), &result("w", false));
    assert_eq!(w.poll(4)[0].kind, Kind::Write);
    append(
        file.path(),
        "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"}}\n",
    );
    assert_eq!(w.poll(5)[0].kind, Kind::Stop);
}

#[test]
fn live_reader_does_not_wait_for_another_session_scan() {
    use std::time::{Duration, Instant};
    let file = tempfile::NamedTempFile::new().unwrap();
    let inbox = Inbox::default();
    let reader = super::Worker::spawn(inbox.clone(), None);
    reader.bind(vec![binding(file.path().into())]);
    std::thread::sleep(Duration::from_millis(300));
    append(file.path(), &call("fresh", "Read"));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(event) = inbox.drain().into_iter().find(|e| e.kind == Kind::Read) {
            assert_eq!(event.binding.actor, "dwarf");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "reader stalled without another binding scan"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn codex_call(id: &str, name: &str, input: serde_json::Value) -> String {
    (json!({"type":"response_item","payload":{"type":"custom_tool_call","call_id":id,"name":name,"input":input}}).to_string()) + "\n"
}
fn codex_result(id: &str, output: serde_json::Value) -> String {
    (json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":id,"output":output}}).to_string()) + "\n"
}
#[test]
fn commands_only_pulse_at_completion_and_file_reads_win() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut w = Watch::default();
    w.bind(vec![binding(file.path().into())]);
    w.poll(0);
    for (i, name, input, expected) in [
        (
            1,
            "exec_command",
            json!({"cmd":"cargo test"}),
            Some(Kind::Command { success: true }),
        ),
        (
            2,
            "exec",
            json!("text(await tools.exec_command({cmd:'false'}));"),
            Some(Kind::Command { success: false }),
        ),
        (3, "shell", json!({"command":"cat Cargo.toml"}), None),
        (
            4,
            "exec",
            json!("text(await tools.exec_command({cmd:'rg file src'}));"),
            None,
        ),
        (
            5,
            "exec",
            json!("if (false) await tools.exec_command({cmd:'cargo test'});"),
            None,
        ),
        (
            6,
            "exec",
            json!("text(await tools.exec_command({cmd:command}));"),
            None,
        ),
    ] {
        let id = i.to_string();
        append(file.path(), &codex_call(&id, name, input));
        assert!(w.poll(i * 2).iter().all(|e| !e.kind.is_command()));
        let code = if i == 2 { 2 } else { 0 };
        append(
            file.path(),
            &codex_result(
                &id,
                json!([
                    {"type":"input_text","text":"Script completed\nOutput:\n"},
                    {"type":"input_text","text":json!({"exit_code":code,"output":"text"}).to_string()}
                ]),
            ),
        );
        let commands: Vec<_> = w
            .poll(i * 2 + 1)
            .into_iter()
            .filter(|e| e.kind.is_command())
            .map(|e| e.kind)
            .collect();
        assert_eq!(
            commands,
            expected.into_iter().collect::<Vec<_>>(),
            "case {i}"
        );
    }
}
#[test]
fn claude_bash_outcome_and_explicit_nonzero_exit_are_preserved() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut w = Watch::default();
    w.bind(vec![binding(file.path().into())]);
    w.poll(0);
    for (n, code) in [0, 2].into_iter().enumerate() {
        let id = n.to_string();
        append(file.path(), &(json!({"message":{"content":[{"type":"tool_use","id":id,"name":"Bash","input":{"command":"cargo test"}}]}}).to_string()+"\n"));
        assert!(w.poll(1).iter().all(|e| !e.kind.is_command()));
        append(file.path(), &(json!({"toolUseResult":{"exit_code":code},"message":{"content":[{"type":"tool_result","tool_use_id":id,"is_error":false}]}}).to_string()+"\n"));
        assert_eq!(w.poll(2)[0].kind, Kind::Command { success: code == 0 });
        append(file.path(), &result(&id, false));
        assert!(w.poll(3).is_empty());
    }
}
#[test]
fn yielded_shell_and_code_mode_wait_for_the_final_result() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut w = Watch::default();
    w.bind(vec![binding(file.path().into())]);
    w.poll(0);
    append(
        file.path(),
        &codex_call(
            "start",
            "exec",
            json!("text(await tools.exec_command({cmd:'cargo test'}));"),
        ),
    );
    w.poll(1);
    append(
        file.path(),
        &codex_result("start", json!("Script running with cell ID 9")),
    );
    assert!(w.poll(2).is_empty());
    append(
        file.path(),
        &codex_call("cell", "wait", json!({"cell_id":"9"})),
    );
    append(
        file.path(),
        &codex_result(
            "cell",
            json!([{"type":"input_text","text":json!({"session_id":123,"exit_code":null}).to_string()}]),
        ),
    );
    assert!(w.poll(3).iter().all(|e| !e.kind.is_command()));
    append(
        file.path(),
        &codex_call(
            "poll",
            "exec",
            json!("text(await tools.write_stdin({session_id:123,chars:''}));"),
        ),
    );
    append(file.path(), &codex_result("poll", json!({"exit_code":1})));
    assert!(
        w.poll(4)
            .iter()
            .any(|e| e.kind == Kind::Command { success: false })
    );
}
#[test]
fn mailbox_preserves_newest_command_outcome_independently_of_file_state() {
    let inbox = Inbox::default();
    for kind in [
        Kind::Command { success: true },
        Kind::Command { success: false },
        Kind::Stop,
    ] {
        inbox.push(Event {
            binding: binding("sample".into()),
            kind,
            at_ms: 0,
        });
    }
    let events = inbox.drain();
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .any(|e| e.kind == Kind::Command { success: false })
    );
}
