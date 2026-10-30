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
fn append(path: &std::path::Path, s: &str) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(s.as_bytes())
        .unwrap();
}
#[test]
fn history_partial_lines_duplicate_ids_and_failed_writes_do_not_animate() {
    let file = tempfile::NamedTempFile::new().unwrap();
    append(file.path(), &call("old", "Edit"));
    let mut w = Watch::default();
    w.bind(vec![binding(file.path().into())]);
    assert!(w.poll(1000).is_empty());
    append(file.path(), &result("old", false));
    assert!(w.poll(1001).is_empty());
    let read = call("read", "Read");
    append(file.path(), &read[..10]);
    assert!(w.poll(1002).is_empty());
    append(file.path(), &read[10..]);
    assert_eq!(w.poll(1003)[0].kind, Kind::Read);
    append(file.path(), &read);
    assert!(w.poll(1004).is_empty());
    append(file.path(), &call("bad", "Write"));
    append(file.path(), &result("bad", true));
    assert!(w.poll(1005).is_empty());
    append(file.path(), &call("good", "NotebookEdit"));
    assert!(w.poll(1006).is_empty());
    append(file.path(), &result("good", false));
    assert_eq!(w.poll(1007)[0].kind, Kind::Write);
}
#[test]
fn rotation_truncation_and_rebinding_start_at_eof() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events");
    std::fs::write(&path, "").unwrap();
    let mut w = Watch::default();
    let b = binding(path.clone());
    w.bind(vec![b.clone()]);
    w.poll(0);
    append(&path, &call("first", "Read"));
    assert_eq!(w.poll(1).len(), 1);
    std::fs::write(&path, "").unwrap();
    assert!(w.poll(2).is_empty());
    append(&path, &call("second", "Read"));
    assert_eq!(w.poll(3).len(), 1);
    let replacement = dir.path().join("new");
    std::fs::write(&replacement, call("history", "Read")).unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    assert!(w.poll(4).is_empty());
    append(&path, &call("third", "Read"));
    assert_eq!(w.poll(5).len(), 1);
    append(&path, &call("previous-owner", "Read"));
    w.bind(vec![Binding {
        generation: "two".into(),
        ..b
    }]);
    assert!(w.poll(6).is_empty());
}
#[test]
fn oversized_record_does_not_block_following_activity() {
    let f = tempfile::NamedTempFile::new().unwrap();
    let mut w = Watch::default();
    w.bind(vec![binding(f.path().into())]);
    w.poll(0);
    append(f.path(), &"x".repeat(300_000));
    append(f.path(), "\n");
    append(f.path(), &call("next", "Glob"));
    let events: Vec<_> = (1..15).flat_map(|t| w.poll(t)).collect();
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
