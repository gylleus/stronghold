use super::*;
use serde_json::json;
use std::io::Write;

fn state() -> State {
    State {
        kickoff: "Adds useful settings".into(),
        basis: "basis".into(),
        written_basis: "basis".into(),
        ..State::default()
    }
}
fn input(path: Option<PathBuf>) -> Input {
    Input {
        active: false,
        handle: "fixture".into(),
        label: "Fixture".into(),
        transcript: path.clone(),
        report: None,
        mission: Some(Evidence {
            transcript: path,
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
    assert!(s.summary.is_some());
    assert_ne!(s.basis, s.written_basis);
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
    s.scan(&path, Agent::Claude, true, None).unwrap();
    assert_eq!(s.offset, first.len() as u64);
    s.scan(&path, Agent::Claude, true, None).unwrap();
    assert!(s.later.is_empty());
    let later = person("Narrow the settings");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    file.write_all(later.trim_end().as_bytes()).unwrap();
    s.scan(&path, Agent::Claude, true, None).unwrap();
    assert_eq!(s.offset, first.len() as u64);
    file.write_all(b"\n").unwrap();
    s.scan(&path, Agent::Claude, true, None).unwrap();
    assert_eq!(s.later, ["Narrow the settings"]);
    assert_eq!(s.offset, (first.len() + later.len()) as u64);
    s.scan(&path, Agent::Claude, true, None).unwrap();
    assert_eq!(s.later.len(), 1);
    let path2 = dir.path().join("two.jsonl");
    std::fs::write(&path2, person("Fixes search")).unwrap();
    let old_basis = s.basis.clone();
    s.scan(&path2, Agent::Claude, true, None).unwrap();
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
    s.scan(&path, Agent::Codex, true, None).unwrap();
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
        c.summary = Some(Mission {
            text: "Adds task one".into(),
            updated_at_ms: 10,
        })
    })
    .unwrap();
    i.mission.as_mut().unwrap().task = Some(("task-2".into(), "Second assigned task".into()));
    let s = prepare(dir.path(), &i).unwrap();
    assert_eq!(s.kickoff, "Second assigned task");
    assert!(s.summary.is_some());
    assert_ne!(s.basis, s.written_basis);
    let old = Mission {
        text: "Fixes the original problem".into(),
        updated_at_ms: 7,
    };
    update(dir.path(), "old-fixture", |c| {
        *c = state();
        c.summary = Some(old.clone());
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
    assert!(sanitize(&long).chars().count() <= MAX_CHARS);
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
fn mission_over_the_cap_regenerates_once_without_being_the_previous_mission() {
    let mut s = state();
    let long = "Adds settings ".repeat(11);
    assert!(long.chars().count() > MAX_CHARS);
    s.summary = Some(Mission {
        text: long,
        updated_at_ms: 1,
    });
    assert!(s.due(2));
    assert!(!prompt(&input(None), &s).contains("Previous mission:"));
    s.summary = Some(Mission {
        text: sanitize(&"Adds settings ".repeat(11)),
        updated_at_ms: 3,
    });
    assert!(!s.due(4));
    assert!(prompt(&input(None), &s).contains("Previous mission:"));
    s.failed = true;
    s.attempted_at_ms = 5;
    s.summary.as_mut().unwrap().text = "Adds settings ".repeat(11);
    assert!(!s.due(6));
    assert!(s.due(5 + RETRY_MS));
}

#[test]
fn old_cache_loads_and_status_updates_keep_mission_state() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("fixture.json"),
        r#"{"automatic":null,"explicit":null,"attempted_at_ms":0,"fingerprint":""}"#,
    )
    .unwrap();
    assert_eq!(load(dir.path(), "fixture").unwrap(), State::default());
    update(dir.path(), "fixture", |c| *c = state()).unwrap();
    super::super::update(dir.path(), "fixture", |c| c.attempted_at_ms = 100).unwrap();
    assert_eq!(load(dir.path(), "fixture").unwrap(), state());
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
fn mixed_blocks_keep_human_text_and_wrapped_task_preamble_is_ignored() {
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
    s.scan(&path, Agent::Claude, true, None).unwrap();
    assert_eq!(s.kickoff, "Human kickoff");
    assert_eq!(s.later, ["Human followup"]);
    std::fs::write(&path, person("Stronghold: earlier task scope")
        + &blocks(&["Please carry out this task from my Orca coordinator. You are working inside Orca, a multi-agent IDE.\nYour task ID is: task-2\n=== TASK ===\nNew task"])
        + &person("New task scope")).unwrap();
    let mut s = state();
    s.scan(&path, Agent::Claude, false, None).unwrap();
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
#[ignore = "explicit read-only local model probe; at most eight calls, $0.16 budget"]
fn live_model_probe() {
    let orca = crate::orca::OrcaClient::new();
    let terminals = orca.terminal_list().unwrap().terminals;
    let hooks =
        crate::claude::hook::load_hook_mappings(&crate::claude::hook::default_session_map_path());
    let mapped = crate::claude::SessionLocator::default().map_terminals(&terminals, Some(&hooks));
    let cache = crate::claude::hook::data_dir().join("status-summaries");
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
        s.scan(i.transcript.as_ref().unwrap(), Agent::Claude, true, None)
            .unwrap();
        if s.kickoff.is_empty() {
            continue;
        }
        let before = load(&cache, &terminal.handle)
            .ok()
            .and_then(|c| c.summary)
            .map_or_else(|| "-".into(), |m| m.text);
        let (mission, cost) =
            generate(&scratch.path().join("model-home"), &prompt(&i, &s)).unwrap();
        println!(
            "MODEL_PROBE {}\n  before ({}): {before}\n  after  ({}): {mission}\n  cost_usd={cost}",
            terminal.handle,
            before.chars().count(),
            mission.chars().count(),
        );
        count += 1;
        if count == 8 {
            break;
        }
    }
    assert!(count >= 5, "need five mapped current local dwarves");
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

#[test]
fn path_flips_with_same_kickoff_keep_mission_and_do_not_bill_again() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.jsonl");
    let b = dir.path().join("b.jsonl");
    let transcript = person("Adds settings") + &person(&"Human scope. ".repeat(50));
    std::fs::write(&a, &transcript).unwrap();
    std::fs::write(&b, &transcript).unwrap();
    let mut s = State::default();
    s.scan(&a, Agent::Claude, true, None).unwrap();
    let mission = Mission {
        text: "Adds settings".into(),
        updated_at_ms: 1,
    };
    s.summary = Some(mission.clone());
    s.written_basis = s.basis.clone();
    s.incorporated_chars = s.human_chars;
    s.attempted_at_ms = 10;
    for path in [&b, &a] {
        s.scan(path, Agent::Claude, true, None).unwrap();
        assert_eq!(s.summary, Some(mission.clone()));
        assert_eq!(s.attempted_at_ms, 10);
        assert!(!s.due(2 * SCOPE_MS));
    }
    s.failed = true;
    s.attempted_at_ms = 2 * SCOPE_MS;
    std::fs::write(&b, person("Fixes a different problem")).unwrap();
    s.scan(&b, Agent::Claude, true, None).unwrap();
    assert_eq!(s.summary, Some(mission));
    assert_ne!(s.basis, s.written_basis);
    assert!(s.due(2 * SCOPE_MS + 1));
    assert!(s.due(2 * SCOPE_MS + RETRY_MS));
    assert!(!prompt(&input(None), &s).contains("Previous mission:"));
}

#[test]
fn legacy_status_writer_cannot_touch_the_mission_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut mission = state();
    mission.summary = Some(Mission {
        text: "Adds settings".into(),
        updated_at_ms: 1,
    });
    update(dir.path(), "fixture", |s| *s = mission.clone()).unwrap();
    let path = dir.path().join("fixture.mission.json");
    assert_eq!(file(dir.path(), "fixture").unwrap(), path);
    let before = std::fs::read(&path).unwrap();
    super::super::update(dir.path(), "fixture", |c| {
        c.automatic = Some(super::super::Summary {
            text: "Milestone".into(),
            updated_at_ms: 100,
            source: "agent".into(),
        })
    })
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(load(dir.path(), "fixture").unwrap(), mission);
    assert!(
        !std::fs::read_to_string(dir.path().join("fixture.json"))
            .unwrap()
            .contains("mission")
    );
    assert_ne!(
        path.with_extension("lock"),
        super::super::file(dir.path(), "fixture")
            .unwrap()
            .with_extension("lock")
    );
}

#[test]
fn real_relay_and_inspector_prefixes_never_count_as_human_scope() {
    let texts = [
        format!(
            "{} {}",
            crate::envoy::relay::relay_prefix(),
            "Relayed update ".repeat(50)
        ),
        format!("{} Check the task", crate::inspector::mcp::PREFIX),
        "Coordinator (Ivo Missionmark): Finish the gate".into(),
    ];
    let mut s = state();
    for text in texts {
        s.person(&json!({}), text, false);
    }
    assert_eq!(s.human_chars, 0);
    assert!(s.later.is_empty());
    s.person(
        &json!({}),
        "The Coordinator (Ivo Missionmark): label is too long".into(),
        false,
    );
    assert_eq!(s.later.len(), 1);
}

#[test]
fn adopted_old_mission_does_not_rewrite_for_pre_rising_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fork.jsonl");
    let rising_at = 2 * SCOPE_MS;
    let mut transcript = String::new();
    for _ in 0..17 {
        transcript.push_str(&format!("{}\n", json!({"type":"user", "timestamp":"1970-01-01T00:00:01Z", "message":{"content":"Original human scope. ".repeat(15)}})));
    }
    std::fs::write(&path, transcript).unwrap();
    let old = Mission {
        text: "Adds original settings".into(),
        updated_at_ms: 1,
    };
    update(dir.path(), "old-fixture", |s| {
        *s = state();
        s.summary = Some(old.clone());
    })
    .unwrap();
    let mut i = input(Some(path));
    let mut risen = crate::risen::fixture("fixture");
    risen.risen_at_ms = rising_at;
    i.mission.as_mut().unwrap().risen = Some(risen);
    let s = prepare(dir.path(), &i).unwrap();
    assert_eq!(s.summary, Some(old));
    assert_eq!(s.human_chars, 0);
    assert!(s.later.is_empty());
    assert!(!s.due(rising_at + 1));
}

#[test]
fn wrapped_claude_dispatch_is_not_scope_but_later_human_words_are() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dispatch.jsonl");
    let preamble = format!(
        "Please carry out this task from my Orca coordinator. You are working inside Orca, a multi-agent IDE. {}",
        "Task instructions. ".repeat(500)
    );
    std::fs::write(
        &path,
        person(&preamble) + &person("Keep it disabled on other surfaces"),
    )
    .unwrap();
    let mut s = state();
    s.scan(&path, Agent::Claude, false, None).unwrap();
    assert_eq!(s.later, ["Keep it disabled on other surfaces"]);
    assert_eq!(s.human_chars, 34);
}

#[test]
fn rewrite_request_between_prepare_and_attempt_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let prepared = state();
    update(dir.path(), "fixture", |s| {
        *s = prepared.clone();
        s.requested = true;
    })
    .unwrap();
    begin_attempt(dir.path(), "fixture", &prepared, 100).unwrap();
    let latest = load(dir.path(), "fixture").unwrap();
    assert!(latest.requested);
    begin_attempt(dir.path(), "fixture", &latest, 101).unwrap();
    let started = load(dir.path(), "fixture").unwrap();
    assert!(!started.requested);
    assert!(started.retry_requested);
}

#[test]
fn age_stamp_uses_minutes_hours_and_days() {
    let mission = Mission {
        text: "Adds settings".into(),
        updated_at_ms: 1,
    };
    for (age, label) in [
        (120_000, "2m ago"),
        (7_200_000, "2h ago"),
        (345_600_000, "4d ago"),
    ] {
        assert_eq!(mission.stamp(age + 1), format!("Mission · written {label}"));
    }
}

#[test]
fn mission_does_not_use_the_status_only_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("heuristic.jsonl");
    std::fs::write(&path, person("Another terminals responsibility")).unwrap();
    let mut i = input(Some(path));
    i.mission.as_mut().unwrap().transcript = None;
    let s = prepare(dir.path(), &i).unwrap();
    assert!(s.kickoff.is_empty());
    assert!(!s.due(SCOPE_MS));
}

#[test]
fn new_task_hides_previous_mission_and_bypasses_old_failure_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = state();
    s.summary = Some(Mission {
        text: "Old task mission".into(),
        updated_at_ms: 1,
    });
    s.failed = true;
    s.attempted_at_ms = 100;
    s.attempted_basis = s.basis.clone();
    update(dir.path(), "fixture", |saved| *saved = s).unwrap();
    let mut i = input(None);
    i.mission.as_mut().unwrap().task = Some(("new-task".into(), "Fixes the new task".into()));
    let prepared = prepare(dir.path(), &i).unwrap();
    assert!(prepared.current().is_none());
    assert!(prepared.due(101));
    assert!(load(dir.path(), "fixture").unwrap().current().is_none());

    let data = crate::clan::ClanData {
        terminals: vec![crate::orca::Terminal {
            handle: "fixture".into(),
            agent_identity: Some(crate::orca::AgentIdentity::Claude),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut snapshot = crate::model::ClanSnapshot::build(&data, 101);
    let mut service = super::super::Service::new(dir.path());
    service.missions.insert("fixture".into(), prepared.clone());
    service.apply(&mut snapshot.nodes, 101);
    let view = crate::control::view::StatusView::build(&crate::control::view::ViewInputs {
        snapshot: Some(&snapshot),
        data: Some(&data),
        claude: None,
        whip_status: &Default::default(),
        whip_settings: &Default::default(),
        whip_log: vec![],
        quotas: &Default::default(),
        alerts: &[],
        selected: None,
        selection: vec![],
        filter: &Default::default(),
        whip_settings_open: false,
        now_ms: 101,
    });
    assert!(snapshot.nodes.iter().all(|node| node.mission.is_none()));
    assert!(view.find_agent("term:fixture").unwrap().mission.is_none());
    begin_attempt(dir.path(), "fixture", &prepared, 101).unwrap();
    let failed = load(dir.path(), "fixture").unwrap();
    assert!(!failed.due(102));
    assert!(failed.due(101 + RETRY_MS));
}

#[test]
fn redirect_after_session_change_counts_from_the_new_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("before.jsonl");
    let b = dir.path().join("after.jsonl");
    std::fs::write(
        &a,
        person("Adds settings") + &person(&"Old human scope. ".repeat(100)),
    )
    .unwrap();
    std::fs::write(&b, person("Adds settings")).unwrap();
    let mut s = State::default();
    s.scan(&a, Agent::Claude, true, None).unwrap();
    s.summary = Some(Mission {
        text: "Adds settings".into(),
        updated_at_ms: 1,
    });
    s.written_basis = s.basis.clone();
    s.incorporated_chars = s.human_chars;
    s.scan(&b, Agent::Claude, true, None).unwrap();
    assert_eq!(s.incorporated_chars, 0);
    assert!(!s.due(SCOPE_MS + 1));
    let mut file = std::fs::OpenOptions::new().append(true).open(&b).unwrap();
    file.write_all(person(&"New scope. ".repeat(40)).as_bytes())
        .unwrap();
    s.scan(&b, Agent::Claude, true, None).unwrap();
    assert!(s.human_chars >= 400);
    assert!(s.due(SCOPE_MS + 1));
}

#[test]
fn bare_coordinator_and_pasted_relay_are_not_human_scope() {
    let mut s = state();
    for text in [
        "Coordinator Sir Freespeak: Finish the gate".to_owned(),
        "Coordinator (Sir Freespeak): Finish the gate".to_owned(),
        format!(
            "<pasted_content source=\"slack\">\n {} Forwarded response\n</pasted_content>",
            crate::envoy::relay::relay_prefix()
        ),
    ] {
        s.person(&json!({}), text, false);
    }
    assert_eq!(s.human_chars, 0);
    assert!(s.later.is_empty());
    s.person(
        &json!({}),
        "Please ask the coordinator about this scope".into(),
        false,
    );
    assert_eq!(s.later, ["Please ask the coordinator about this scope"]);
}
