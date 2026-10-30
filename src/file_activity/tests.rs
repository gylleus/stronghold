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
        assert_eq!(classify("exec_command", &json!({"cmd":command})), None);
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
            parse::classify("Bash", &json!({"command":command})).is_some(),
            "{command}"
        );
    }
    for command in [
        "rg x; rm file",
        "cat x | sh",
        "echo 'cat x'",
        "cat $(touch x)",
        "sed -n 'w output' file",
        "find . -exec rm {} +",
    ] {
        assert_eq!(
            parse::classify("Bash", &json!({"command":command})),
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
