use super::*;
use serde_json::json;
use std::io::Write;

fn state() -> State {
    State {
        kickoff: "Adds useful settings".into(),
        basis: "basis".into(),
        ..State::default()
    }
}
fn input(path: Option<PathBuf>) -> Input {
    Input {
        active: false,
        handle: "fixture".into(),
        label: "Fixture".into(),
        transcript: path,
        report: None,
        mission: Some(Evidence {
            agent: Agent::Claude,
            kind: NodeKind::Worker,
            repo: "sample".into(),
            branch: "topic".into(),
            objective: None,
            task: None,
            task_started_ms: None,
            risen: None,
        }),
    }
}
fn person(text: &str) -> String {
    format!("{}\n", json!({"type":"user", "message":{"content":text}}))
}
#[test]
fn due_requires_scope_threshold_and_interval_or_explicit_request() {
    let mut s = state();
    assert!(s.due(1));
    s.summary = Some(Mission {
        text: "Adds settings".into(),
        updated_at_ms: 1,
    });
    s.human_chars = 399;
    assert!(!s.due(SCOPE_MS + 1));
    s.human_chars = 400;
    assert!(!s.due(SCOPE_MS));
    assert!(s.due(SCOPE_MS + 1));
    s.incorporated_chars = 400;
    assert!(!s.due(SCOPE_MS + 1));
    s.requested = true;
    assert!(s.due(2));
    s.reset_basis("new task".into(), "Fixes another problem".into());
    assert!(s.summary.is_none());
    assert!(s.due(2));
    assert!(!State::default().due(SCOPE_MS));
}
#[test]
fn failure_backs_off_thirty_minutes_except_on_demand() {
    let mut s = state();
    s.failed = true;
    s.attempted_at_ms = 100;
    assert!(!s.due(100 + RETRY_MS - 1));
    assert!(s.due(100 + RETRY_MS));
    s.requested = true;
    assert!(s.due(101));
}
#[test]
fn automated_traffic_never_changes_kickoff_or_scope() {
    let mut s = State::default();
    for text in [
        "Stronghold: wake up",
        "Clan event: worker_done",
        "Envoy: reply",
        "Karl did it: authenticated",
        "You are working inside Orca, a multi-agent IDE. You are a dispatched worker.",
        "You have 1 orchestration message. Run `orca orchestration check`.",
    ] {
        s.person(&json!({}), text.into(), true);
    }
    s.person(
        &json!({"from":{"kind":"agent"}}),
        "Machine injected text".into(),
        true,
    );
    assert!(s.kickoff.is_empty());
    assert_eq!(s.human_chars, 0);
    s.person(&json!({}), "Adds settings".into(), true);
    s.person(
        &json!({}),
        "Keep this disabled outside personalized surfaces".into(),
        true,
    );
    assert_eq!(s.kickoff, "Adds settings");
    assert_eq!(
        s.later,
        ["Keep this disabled outside personalized surfaces"]
    );
    assert_eq!(
        s.human_chars,
        "Keep this disabled outside personalized surfaces"
            .chars()
            .count() as u64
    );
}
#[test]
fn incremental_scan_reuses_offset_and_rescans_changed_paths() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.jsonl");
    let first = person("Adds settings");
    std::fs::write(&path, &first).unwrap();
    let mut s = State::default();
    s.scan(&path, Agent::Claude, true, None, None).unwrap();
    assert_eq!(s.offset, first.len() as u64);
    s.scan(&path, Agent::Claude, true, None, None).unwrap();
    assert!(s.later.is_empty());
    let later = person("Narrow the settings");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    file.write_all(later.trim_end().as_bytes()).unwrap();
    s.scan(&path, Agent::Claude, true, None, None).unwrap();
    assert_eq!(s.offset, first.len() as u64);
    file.write_all(b"\n").unwrap();
    s.scan(&path, Agent::Claude, true, None, None).unwrap();
    assert_eq!(s.later, ["Narrow the settings"]);
    assert_eq!(s.offset, (first.len() + later.len()) as u64);
    s.scan(&path, Agent::Claude, true, None, None).unwrap();
    assert_eq!(s.later.len(), 1);
    let path2 = dir.path().join("two.jsonl");
    std::fs::write(&path2, person("Fixes search")).unwrap();
    let old_basis = s.basis.clone();
    s.scan(&path2, Agent::Claude, true, None, None).unwrap();
    assert_eq!(s.kickoff, "Fixes search");
    assert_ne!(s.basis, old_basis);
    assert_eq!(s.human_chars, 0);
}
#[test]
fn codex_and_claude_use_the_existing_parser_and_keep_last_eight() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("codex.jsonl");
    let lines: String = (0..12).map(|i| format!("{}\n", json!({"type":"event_msg", "payload":{"type":"user_message", "message":format!("Message {i}")}}))).collect();
    std::fs::write(&path, lines).unwrap();
    let mut s = State::default();
    s.scan(&path, Agent::Codex, true, None, None).unwrap();
    assert_eq!(s.kickoff, "Message 0");
    assert_eq!(s.later.len(), 8);
    assert_eq!(s.later[0], "Message 4");
    assert_eq!(s.later[7], "Message 11");
}
#[test]
fn task_wins_then_risen_adopts_without_a_call_then_transcript_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    std::fs::write(&path, person("Old conversation kickoff")).unwrap();
    let mut i = input(Some(path));
    let e = i.mission.as_mut().unwrap();
    e.task = Some(("task-1".into(), "New assigned task".into()));
    e.risen = Some(crate::risen::fixture("fixture"));
    let s = prepare(dir.path(), &i).unwrap();
    assert_eq!(s.kickoff, "New assigned task");
    update(dir.path(), "fixture", |c| {
        c.mission.summary = Some(Mission {
            text: "Adds task one".into(),
            updated_at_ms: 10,
        })
    })
    .unwrap();
    i.mission.as_mut().unwrap().task = Some(("task-2".into(), "Second assigned task".into()));
    let s = prepare(dir.path(), &i).unwrap();
    assert_eq!(s.kickoff, "Second assigned task");
    assert!(s.summary.is_none());
    let old = Mission {
        text: "Fixes the original problem".into(),
        updated_at_ms: 7,
    };
    update(dir.path(), "old-fixture", |c| {
        c.mission = state();
        c.mission.summary = Some(old.clone());
    })
    .unwrap();
    i.mission.as_mut().unwrap().task = None;
    let s = prepare(dir.path(), &i).unwrap();
    assert_eq!(s.summary, Some(old));
    assert!(!s.due(20));
    assert_eq!(s.later, ["Old conversation kickoff"]);
    i.handle = "fresh".into();
    i.mission.as_mut().unwrap().risen = None;
    let s = prepare(dir.path(), &i).unwrap();
    assert_eq!(s.kickoff, "Old conversation kickoff");
    assert!(s.due(20));
}
#[test]
fn result_is_one_bounded_unicode_paragraph_and_previous_only_on_rewrite() {
    assert_eq!(
        sanitize("  Adds\n\nsettings\twith\0care  "),
        "Adds settings withcare"
    );
    assert!(sanitize("\0\t\n").is_empty());
    let long = format!("{} lastword", "å ".repeat(150));
    assert!(sanitize(&long).chars().count() <= 300);
    assert!(!sanitize(&long).ends_with(' '));
    let i = input(None);
    let mut s = state();
    assert!(!prompt(&i, &s).contains("Previous mission:"));
    s.summary = Some(Mission {
        text: "Adds settings".into(),
        updated_at_ms: 1,
    });
    assert!(prompt(&i, &s).contains("Previous mission:\nAdds settings"));
}
#[test]
fn old_cache_loads_and_status_updates_keep_mission_state() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("fixture.json"),
        r#"{"automatic":null,"explicit":null,"attempted_at_ms":0,"fingerprint":""}"#,
    )
    .unwrap();
    assert_eq!(
        load(dir.path(), "fixture").unwrap().mission,
        State::default()
    );
    update(dir.path(), "fixture", |c| c.mission = state()).unwrap();
    update(dir.path(), "fixture", |c| c.attempted_at_ms = 100).unwrap();
    assert_eq!(load(dir.path(), "fixture").unwrap().mission, state());
}

#[test]
fn missing_transcript_does_not_block_task_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let mut i = input(Some(dir.path().join("missing.jsonl")));
    i.mission.as_mut().unwrap().task = Some(("task-1".into(), "Adds settings".into()));
    let s = prepare(dir.path(), &i).unwrap();
    assert_eq!(s.kickoff, "Adds settings");
    assert!(s.due(1));
}

#[test]
fn mixed_blocks_keep_human_text_and_task_preamble_resets_earlier_scope() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    let blocks = |texts: &[&str]| {
        format!(
            "{}\n",
            json!({"type":"user", "message":{"content": texts.iter().map(|text| json!({"type":"text", "text":text})).collect::<Vec<_>>()}})
        )
    };
    let lines = blocks(&["Stronghold: ignored", "Human kickoff", "Envoy: ignored"])
        + &blocks(&["Human followup", "Karl did it: ignored"]);
    std::fs::write(&path, lines).unwrap();
    let mut s = State::default();
    s.scan(&path, Agent::Claude, true, None, None).unwrap();
    assert_eq!(s.kickoff, "Human kickoff");
    assert_eq!(s.later, ["Human followup"]);
    std::fs::write(&path, person("Earlier task scope")
        + &blocks(&["You are working inside Orca, a multi-agent IDE.\nYour task ID is: task-2\n=== TASK ===\nNew task"])
        + &person("New task scope")).unwrap();
    let mut s = state();
    s.scan(&path, Agent::Claude, false, None, Some("task-2"))
        .unwrap();
    assert_eq!(s.later, ["New task scope"]);
    assert_eq!(s.human_chars, 14);
}

#[test]
fn mission_eligibility_includes_parked_but_excludes_special_roles() {
    let mut snapshot = crate::model::ClanSnapshot::default();
    snapshot.add_king();
    let mut node = snapshot.nodes.remove(0);
    node.agent = Some(crate::orca::AgentIdentity::Claude);
    node.terminal_handle = Some("fixture".into());
    node.parked_at_ms = Some(1);
    for kind in [NodeKind::Coordinator, NodeKind::Worker, NodeKind::Terminal] {
        node.kind = kind;
        assert!(eligible(&node));
    }
    for kind in [
        NodeKind::King,
        NodeKind::Subagent,
        NodeKind::Attendant,
        NodeKind::Envoy,
        NodeKind::Inspector,
        NodeKind::Lorekeeper,
    ] {
        node.kind = kind;
        assert!(!eligible(&node));
    }
}

#[test]
#[ignore = "explicit read-only local model probe; at most three calls, $0.06 budget"]
fn live_model_probe() {
    let orca = crate::orca::OrcaClient::new();
    let terminals = orca.terminal_list().unwrap().terminals;
    let hooks =
        crate::claude::hook::load_hook_mappings(&crate::claude::hook::default_session_map_path());
    let mapped = crate::claude::SessionLocator::default().map_terminals(&terminals, Some(&hooks));
    let mut count = 0;
    let scratch = tempfile::tempdir().unwrap();
    for terminal in &terminals {
        let Some(session) = mapped.get(&terminal.handle).and_then(|m| m.session()) else {
            continue;
        };
        let mut i = input(Some(session.transcript_path.clone()));
        i.label = terminal.title.clone().unwrap_or_default();
        let evidence = i.mission.as_mut().unwrap();
        evidence.kind = NodeKind::Terminal;
        evidence.repo = terminal.worktree_path.clone().unwrap_or_default();
        evidence.branch = terminal.branch.clone().unwrap_or_default();
        let mut s = State::default();
        s.scan(
            i.transcript.as_ref().unwrap(),
            Agent::Claude,
            true,
            None,
            None,
        )
        .unwrap();
        if s.kickoff.is_empty() {
            continue;
        }
        let (mission, cost) =
            generate(&scratch.path().join("model-home"), &prompt(&i, &s)).unwrap();
        println!(
            "MODEL_PROBE {} | {} | cost_usd={}",
            terminal.handle, mission, cost
        );
        count += 1;
        if count == 3 {
            break;
        }
    }
    assert_eq!(count, 3, "need three mapped current local dwarves");
}

#[test]
fn risen_without_cached_mission_uses_manifest_kickoff() {
    let dir = tempfile::tempdir().unwrap();
    let graveyard = dir.path().join("graveyard");
    let rel = "2026/11/2026-11-10-fixture";
    let ghost = graveyard.join(rel);
    std::fs::create_dir_all(&ghost).unwrap();
    let manifest: crate::graveyard::manifest::Manifest = serde_json::from_value(json!({
        "schema": 1, "ghost_id": "ghost-fixture", "name": "Fixture", "label": "Fixture",
        "agent": "claude", "repo": "app", "worktree": {}, "orca": {"node_id": "term:old-fixture"},
        "links": {"prs": [], "beads": [], "ledger_notes": []},
        "death": {"at_ms": 1, "cause": "closed"}, "sessions": [], "soul_kept": true,
        "soul_bytes": 0, "summary": "Done", "buried_at_ms": 1, "captured_by": "test",
        "kickoff": "Restores the original responsibility"
    }))
    .unwrap();
    std::fs::write(
        ghost.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let entry = crate::graveyard::manifest::IndexEntry::of(&manifest, rel);
    std::fs::write(
        graveyard.join("index.jsonl"),
        format!("{}\n", serde_json::to_string(&entry).unwrap()),
    )
    .unwrap();
    let mut i = input(None);
    i.mission.as_mut().unwrap().risen = Some(crate::risen::fixture("fixture"));
    let state = prepare_at(dir.path(), &i, Some(&graveyard)).unwrap();
    assert_eq!(state.kickoff, "Restores the original responsibility");
    assert!(state.due(10));
}

#[test]
fn failed_explicit_rewrite_retries_even_without_new_scope() {
    let mut s = state();
    s.summary = Some(Mission {
        text: "Adds settings".into(),
        updated_at_ms: 1,
    });
    s.failed = true;
    s.retry_requested = true;
    s.attempted_at_ms = 100;
    assert!(!s.due(100 + RETRY_MS - 1));
    assert!(s.due(100 + RETRY_MS));
    assert!(!prompt(&input(None), &s).contains("Previous mission:"));
    s.requested = true;
    assert!(s.due(101));
}
