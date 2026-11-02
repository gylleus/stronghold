use super::*;
use serde_json::json;

#[test]
fn captured_list_create_and_empty_history() {
    let list = parse_automations_list(include_bytes!(
        "../../../tests/fixtures/orca/automations_list.json"
    ))
    .unwrap();
    assert_eq!(list.automations.len(), 1);
    let a = &list.automations[0];
    assert_eq!(a.name, "Stronghold scratch myr-fkf.4");
    assert_eq!(a.agent_id, "codex");
    assert_eq!(a.rrule, "0 0 1 1 *");
    assert!(a.enabled);
    assert_eq!(a.next_run_at, Some(1798758000000));
    assert!(a.target().ends_with("/orca-automations"));
    assert_eq!(list.items[0].automation_id, a.id);
    assert!(list.items[0].usage_summary.is_none());
    assert_eq!(list.orphan_issue(&a.id), None);
    assert!(
        parse_automations_runs(include_bytes!(
            "../../../tests/fixtures/orca/automations_runs_empty.json"
        ))
        .unwrap()
        .is_empty()
    );
    let created = parse_create_automation(include_bytes!(
        "../../../tests/fixtures/orca/automation_create.json"
    ))
    .unwrap();
    assert_eq!(created.id, a.id);
}

#[test]
fn run_history_keeps_optional_usage_errors_and_sorts_newest_first() {
    let bytes = include_bytes!("../../../tests/fixtures/orca/automations_runs.json");
    let runs = parse_automations_runs(bytes).unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].status, "dispatched");
    assert_eq!(runs[0].terminal_pane_key.as_deref(), Some("tab:leaf"));
    assert_eq!(
        runs[1].usage.as_ref().unwrap().estimated_cost_usd,
        Some(0.012)
    );
    assert_eq!(runs[1].usage.as_ref().unwrap().total_tokens, Some(150));
    assert_eq!(runs[2].status, "dispatch_failed");
    assert!(runs[2].usage.is_none());
    assert_eq!(runs[2].error.as_deref(), Some("Agent unavailable"));
    let envelope = json!({"ok":true,"result":{"run":runs[0]}});
    assert_eq!(
        parse_run_automation(&serde_json::to_vec(&envelope).unwrap())
            .unwrap()
            .id,
        runs[0].id
    );
}

#[test]
fn broken_envelopes_are_errors_not_empty_successes() {
    for bytes in [
        br#"{}"#.as_slice(),
        br#"{"ok":true,"result":{}}"#,
        br#"{"ok":true,"result":{"automations":[{"id":"x"}],"runs":[{}]}}"#,
    ] {
        assert!(parse_automations_list(bytes).is_err());
        assert!(parse_automations_runs(bytes).is_err());
        assert!(parse_run_automation(bytes).is_err());
        assert!(parse_create_automation(bytes).is_err());
    }
    let error = br#"{"ok":false,"error":{"code":"automation_not_found","message":"gone"}}"#;
    assert_eq!(
        parse_run_automation(error).unwrap_err().code(),
        Some("automation_not_found")
    );
}

#[test]
fn argument_values_remain_single_tokens() {
    let mut input = CreateAutomation {
        name: "--help".into(),
        trigger: "0 0 1 1 *".into(),
        prompt: "--repo=elsewhere\n$(touch /tmp/nope)".into(),
        provider: "codex".into(),
        repo: None,
        workspace: Some("path:/tmp/my work".into()),
        precheck: Some("test -f 'a b'".into()),
    };
    assert_eq!(
        create_automation_args(&input).unwrap(),
        vec![
            "automations",
            "create",
            "--name=--help",
            "--trigger=0 0 1 1 *",
            "--prompt=--repo=elsewhere\n$(touch /tmp/nope)",
            "--provider=codex",
            "--workspace=path:/tmp/my work",
            "--precheck=test -f 'a b'"
        ]
    );
    input.repo = Some("r".into());
    assert!(create_automation_args(&input).is_err());
    input.workspace = None;
    assert!(
        create_automation_args(&input)
            .unwrap()
            .contains(&"--repo=r".into())
    );
    input.repo = None;
    assert!(input.validate().is_err());
    input.workspace = Some(" ".into());
    assert!(input.validate().is_err());
    assert_eq!(
        run_automation_args("--help"),
        vec!["automations", "run", "--id=--help"]
    );
    assert_eq!(
        automations_runs_args(Some("a")),
        vec!["automations", "runs", "--id=a"]
    );
    assert_eq!(automations_runs_args(None), vec!["automations", "runs"]);
    assert_eq!(automations_list_args(), vec!["automations", "list"]);
}

#[test]
fn terminal_identity_never_matches_a_replacement_process() {
    let run = AutomationRun {
        workspace_id: Some("w".into()),
        terminal_pane_key: Some("tab:leaf".into()),
        terminal_pty_id: Some("pty".into()),
        ..Default::default()
    };
    let t = Terminal {
        handle: "term_a".into(),
        worktree_id: Some("w".into()),
        tab_id: Some("tab".into()),
        leaf_id: Some("leaf".into()),
        pty_id: Some("pty".into()),
        connected: true,
        ..Default::default()
    };
    assert_eq!(
        run.terminal(std::slice::from_ref(&t)).unwrap().handle,
        "term_a"
    );
    for t in [
        Terminal {
            pty_id: Some("new".into()),
            ..t.clone()
        },
        Terminal {
            leaf_id: Some("new".into()),
            ..t.clone()
        },
        Terminal {
            worktree_id: Some("other".into()),
            ..t.clone()
        },
        Terminal {
            connected: false,
            ..t.clone()
        },
        Terminal {
            orphaned: true,
            ..t.clone()
        },
    ] {
        assert!(run.terminal(&[t]).is_none());
    }
    let no_ids = AutomationRun {
        workspace_id: Some("w".into()),
        ..Default::default()
    };
    assert!(no_ids.terminal(std::slice::from_ref(&t)).is_none());
    assert!(no_ids.workspace_terminal(&[t]).is_some());
}

#[test]
fn automation_names_only_label_exact_terminals() {
    const NAME: &str = "Stronghold scheduled dwarf with a name beyond forty characters";
    let mut snapshot = AutomationSnapshot {
        list: parse_automations_list(include_bytes!(
            "../../../tests/fixtures/orca/automations_list.json"
        ))
        .unwrap(),
        runs: vec![],
    };
    snapshot.list.automations[0].name = NAME.into();
    let a = &snapshot.list.automations[0];
    snapshot.runs.push(AutomationRun {
        automation_id: a.id.clone(),
        terminal_pty_id: Some("pty".into()),
        ..Default::default()
    });
    let terminals = vec![
        Terminal {
            handle: "term_a".into(),
            pty_id: Some("pty".into()),
            connected: true,
            ..Default::default()
        },
        Terminal {
            handle: "term_b".into(),
            connected: true,
            ..Default::default()
        },
    ];
    let data = crate::clan::ClanData {
        terminals: terminals.clone(),
        ..Default::default()
    };
    let mut clan = crate::model::ClanSnapshot::build(&data, 0);
    let b = crate::model::NodeId::terminal("term_b");
    let original = clan.node(&b).unwrap().label.clone();
    snapshot.label_nodes(&mut clan, &terminals);
    assert_eq!(
        clan.node(&crate::model::NodeId::terminal("term_a"))
            .unwrap()
            .label,
        NAME
    );
    assert_eq!(clan.node(&b).unwrap().label, original);
}
