use super::*;

fn summary(text: &str, source: &str, now: i64) -> Summary {
    Summary {
        text: text.into(),
        source: source.into(),
        updated_at_ms: now,
    }
}

#[test]
fn override_wins_over_late_model_result_then_expires_and_can_be_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let now = 2_000_000;
    update(dir.path(), "term-a", |c| {
        c.explicit = Some(summary("Waiting for CI", "agent", now))
    })
    .unwrap();
    update(dir.path(), "term-a", |c| {
        c.automatic = Some(summary("Running gates", "auto", now + 1))
    })
    .unwrap();
    let cached = load(dir.path(), "term-a").unwrap();
    assert_eq!(cached.summary(now + 1).unwrap().text, "Waiting for CI");
    assert!(!cached.due(now + 1));
    assert_eq!(
        cached.summary(now + OVERRIDE_MS).unwrap().text,
        "Running gates"
    );
    update(dir.path(), "term-a", |c| c.explicit = None).unwrap();
    assert_eq!(
        load(dir.path(), "term-a")
            .unwrap()
            .summary(now + 2)
            .unwrap()
            .source,
        "auto"
    );
    assert!(file(dir.path(), "../escape").is_err());
}

#[test]
fn screen_chrome_is_ignored_but_new_prose_is_meaningful() {
    use super::worker::*;
    let first =
        normalize("Implementing summary cache\n⠦ Working… (30s · 600 tokens)\n12% context left");
    let second =
        normalize("Implementing summary cache\n⠧ Working… (40s · 900 tokens)\n11% context left");
    assert_eq!(fingerprint(&first), fingerprint(&second));
    assert_eq!(
        normalize("Compiling (33s) 4d17h"),
        normalize("Compiling (44s) 4d18h")
    );
    assert_ne!(normalize("CI is failing"), normalize("CI is passing"));
    assert_ne!(normalize("Gating PR #10604"), normalize("Gating PR #10605"));
}

#[test]
fn cooldown_survives_restart_and_failed_attempts() {
    let dir = tempfile::tempdir().unwrap();
    update(dir.path(), "a", |c| c.attempted_at_ms = 1_000_000).unwrap();
    let c = load(dir.path(), "a").unwrap();
    assert!(!c.due(1_000_000 + INTERVAL_MS - 1));
    assert!(c.due(1_000_000 + INTERVAL_MS));
}

#[test]
fn output_is_short_unicode_safe_and_timestamp_does_not_refresh_on_read() {
    assert_eq!(
        bounded(" First\n\nSecond\nThird\nFourth"),
        "First\nSecond\nThird"
    );
    assert_eq!(bounded(&"å".repeat(600)).chars().count(), 480);
    assert_eq!(
        summary("CI", "auto", 60_000).stamp(180_000),
        "updated 2 min ago · auto"
    );
}

#[test]
fn idle_parked_and_dead_dwarves_never_launch_a_model() {
    let data = crate::clan::ClanData {
        terminals: vec![crate::orca::Terminal {
            handle: "a".into(),
            agent_identity: Some(crate::orca::AgentIdentity::Claude),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut snapshot = crate::model::ClanSnapshot::build(&data, 1_000_000);
    let node = snapshot
        .nodes
        .iter_mut()
        .find(|n| n.terminal_handle.is_some())
        .unwrap();
    node.state = NodeState::Idle;
    assert!(!eligible(node));
    assert!(
        activity(node)
            .unwrap()
            .text
            .contains("No progress update available yet")
    );
    node.state = NodeState::Working;
    assert!(eligible(node));
    node.parked_at_ms = Some(1);
    assert!(!eligible(node));
    node.parked_at_ms = None;
    node.live = false;
    assert!(!eligible(node));
}

#[test]
fn model_command_has_no_tools_hooks_or_persistence() {
    let cmd = worker::command(Path::new("claude"), Path::new("/tmp"));
    let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
    for pair in [
        ["--tools", ""],
        ["--model", "haiku"],
        ["--max-budget-usd", "0.02"],
        ["--settings", "{\"disableAllHooks\":true}"],
        ["--setting-sources", ""],
    ] {
        assert!(args.windows(2).any(|w| w == pair));
    }
    assert!(args.contains(&"--no-session-persistence"));
    assert!(args.contains(&"--strict-mcp-config"));
}

#[test]
fn unchanged_screen_never_calls_model_and_failed_generation_keeps_previous_summary() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let evidence = "Gating PR #10604; waiting on CI. Next: Ankra re-check.";
    worker::generate(dir.path(), "a", &Cached::default(), evidence, |_| {
        Ok(json!({"result":evidence}))
    })
    .unwrap();
    let cached = load(dir.path(), "a").unwrap();
    worker::generate(dir.path(), "a", &cached, evidence, |_| {
        panic!("unchanged screen must be free")
    })
    .unwrap();
    assert!(
        worker::generate(
            dir.path(),
            "a",
            &cached,
            "CI failed; fixing the tests",
            |_| Ok(json!({"is_error":true}))
        )
        .is_err()
    );
    assert_eq!(load(dir.path(), "a").unwrap().automatic, cached.automatic);
    worker::generate(
        dir.path(),
        "a",
        &cached,
        "CI passed; requesting Ankra",
        |_| {
            update(dir.path(), "a", |c| {
                c.explicit = Some(summary(
                    "Fresh milestone",
                    "agent",
                    crate::control::server::now_ms(),
                ))
            })
            .unwrap();
            Ok(json!({"result":"Requesting Ankra"}))
        },
    )
    .unwrap();
    assert_eq!(
        load(dir.path(), "a")
            .unwrap()
            .summary(crate::control::server::now_ms())
            .unwrap()
            .text,
        "Fresh milestone"
    );
}

#[test]
fn idle_bootstrap_reads_public_message_without_orca_or_model() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("session.jsonl");
    std::fs::write(&transcript, serde_json::json!({"type":"assistant", "message":{"content":[{"type":"thinking","thinking":"PRIVATE"},{"type":"text","text":"Done with the rebase; waiting on CI."}]}}).to_string()).unwrap();
    let root = dir.path().join("status-summaries");
    worker::refresh(
        &root,
        &Input {
            mission: None,
            active: false,
            handle: "not-a-live-terminal".into(),
            label: "Test".into(),
            transcript: Some(transcript),
            report: None,
        },
        2_000_000,
    )
    .unwrap();
    let saved = load(&root, "not-a-live-terminal")
        .unwrap()
        .automatic
        .unwrap();
    assert_eq!(saved.text, "Done with the rebase; waiting on CI.");
    assert_eq!(saved.source, "last message");
}

#[test]
fn scan_completion_does_not_bypass_ten_second_cadence() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::new(dir.path());
    service.last_scan = Instant::now();
    let (tx, rx) = mpsc::channel();
    service.running = Some(rx);
    tx.send(()).unwrap();
    assert!(!service.tick(&[], vec![], 1, || panic!("must not launch again")));
    assert!(service.running.is_none());
}
