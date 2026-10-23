use super::*;
use crate::orca::spawn::{Repo, Worktree};
use crate::spawn::{ModeName, SpawnTarget, build_plan};
use serde_json::json;

fn commands() -> Vec<QuickCommand> {
    parse(include_bytes!("fixture.json")).unwrap()
}

fn catalog() -> Catalog {
    Catalog {
        repos: vec![Repo {
            id: "repo-a".into(),
            path: "/scratch/repo".into(),
            ..Default::default()
        }],
        worktrees: vec![Worktree {
            id: "repo-a::/scratch/wt".into(),
            path: "/scratch/wt".into(),
            ..Default::default()
        }],
    }
}

#[test]
fn fixture_skips_bad_entries_and_retains_unsupported_agents() {
    let commands = commands();
    assert_eq!(
        commands.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["hello", "gates", "review", "plan", "other", "last"]
    );
    assert!(commands[4].disabled_reason().unwrap().contains("opencode"));
    assert_eq!(
        commands
            .iter()
            .filter(|c| c.applies_to(Some("different-repo")))
            .count(),
        4
    );
    assert_eq!(commands.iter().filter(|c| c.applies_to(None)).count(), 4);
    assert_eq!(
        commands[5].action,
        Action::TerminalCommand {
            command: "pwd".into(),
            append_enter: true
        }
    );
    for data in [
        b"{}".as_slice(),
        br#"{"settings":{"terminalQuickCommands":{}}}"#,
    ] {
        assert!(parse(data).unwrap().is_empty());
    }
    assert!(parse(b"{").is_err());
    let many = json!({"settings":{"terminalQuickCommands":vec![serde_json::to_value(&commands[0]).unwrap(); 45]}});
    assert_eq!(
        parse(&serde_json::to_vec(&many).unwrap()).unwrap().len(),
        40
    );
}

#[test]
fn new_tab_keeps_shell_text_and_false_append_enter() {
    let plan = prepare(&commands(), Some("hello"), None, "/scratch/wt", &catalog()).unwrap();
    let Launch::Terminal { args } = plan else {
        panic!("not a terminal")
    };
    assert_eq!(
        args,
        [
            "terminal",
            "create",
            "--worktree=id:repo-a::/scratch/wt",
            "--command=echo 'hello world'",
            "--title=Hello"
        ]
    );
    assert!(!args.iter().any(|arg| arg == "send"));
}

#[test]
fn agents_use_existing_worktree_plan_with_codex_bypass() {
    for (id, expected) in [("review", Agent::Codex), ("plan", Agent::Claude)] {
        let Launch::Agent(args) =
            prepare(&commands(), Some(id), None, "/scratch/wt", &catalog()).unwrap()
        else {
            panic!("not an agent")
        };
        assert_eq!(args.mode, ModeName::Worktree);
        assert_eq!(args.agent, Some(expected));
        assert!(args.model.is_none() && args.effort.is_none());
        let req = args.resolve(&catalog(), &[], &[]).unwrap();
        assert!(matches!(req.target, SpawnTarget::Worktree { .. }));
        let plan = build_plan(&req).unwrap();
        let display = plan.display_lines().join("\n");
        if expected == Agent::Codex {
            assert!(
                display.contains("dangerously-bypass-approvals-and-sandbox"),
                "{display}"
            );
        }
        assert_eq!(
            args.label.as_deref(),
            Some(if id == "review" { "Review" } else { "Plan" })
        );
        assert_eq!(
            args.prompt,
            if id == "review" {
                "Review the changes\nKeep both sides."
            } else {
                "Plan the work"
            }
        );
    }
}

#[test]
fn resolve_rejects_scope_mismatch_ambiguity_and_archived_targets() {
    let mut commands = commands();
    commands[1].scope = Scope::Repo {
        repo_id: "different".into(),
    };
    assert!(prepare(&commands, Some("gates"), None, "/scratch/wt", &catalog()).is_err());
    assert!(
        prepare(&commands, Some("other"), None, "/scratch/wt", &catalog())
            .unwrap_err()
            .contains("unsupported")
    );
    let mut duplicate = commands[0].clone();
    duplicate.id = "hello2".into();
    commands.push(duplicate);
    let err = prepare(&commands, None, Some("Hello"), "/scratch/wt", &catalog()).unwrap_err();
    assert!(err.contains("hello2") && err.contains("hello"));
    assert!(
        prepare(
            &commands,
            Some("hello"),
            Some("Hello"),
            "/scratch/wt",
            &catalog()
        )
        .is_ok()
    );
    let mut catalog = catalog();
    catalog.worktrees[0].is_archived = true;
    assert!(prepare(&commands, Some("hello"), None, "/scratch/wt", &catalog).is_err());
}

#[test]
fn cache_refreshes_on_mtime_or_profile_switch_and_never_hides_read_errors() {
    let dir = tempfile::tempdir().unwrap();
    let index = dir.path().join("orca-profile-index.json");
    let a = dir.path().join("profiles/a/orca-data.json");
    let b = dir.path().join("profiles/b/orca-data.json");
    fs::create_dir_all(a.parent().unwrap()).unwrap();
    fs::create_dir_all(b.parent().unwrap()).unwrap();
    fs::write(&index, br#"{"activeProfileId":"a"}"#).unwrap();
    fs::write(&a, include_bytes!("fixture.json")).unwrap();
    fs::write(&b, b"{}").unwrap();
    let mut store = Store::default();
    let first = store.read(dir.path()).unwrap();
    assert_eq!(first.len(), 6);
    assert_eq!(store.read(dir.path()).unwrap(), first);
    let content = fs::read_to_string(&a).unwrap().replace("Hello", "Hallo");
    fs::write(&a, content).unwrap();
    fs::File::options()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(SystemTime::now() + std::time::Duration::from_secs(2))
        .unwrap();
    assert_eq!(store.read(dir.path()).unwrap()[0].label, "Hallo");
    fs::write(&index, br#"{"activeProfileId":"b"}"#).unwrap();
    assert!(store.read(dir.path()).unwrap().is_empty());
    fs::remove_file(&b).unwrap();
    assert!(store.read(dir.path()).is_err());
    fs::write(&b, b"{").unwrap();
    assert!(store.read(dir.path()).is_err());
    fs::write(&b, b"{}").unwrap();
    assert!(store.read(dir.path()).unwrap().is_empty());
}
