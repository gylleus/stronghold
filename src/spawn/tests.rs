use std::collections::VecDeque;
use std::time::Duration;

use serde_json::{Value, json};

use super::exec::{
    Job, MISREPORTED_LAUNCH, Progress, SpawnBackend, SpawnEvent, VERIFY_DEADLINE, Verifier,
    VerifyStep, run_job, run_plan,
};
use super::pending::{PENDING_SELECT_MS, PendingSelect, node_for_handle, take_ready};
use super::resolve::LiveAgent;
use super::*;
use crate::actions::Key;
use crate::clan::ClanData;
use crate::model::{ClanSnapshot, NodeId};
use crate::orca::client::parse_envelope;
use crate::orca::spawn::{
    WorkerPlacement, parse_repo_list, parse_task_create, parse_terminal_create,
    parse_terminal_wait, parse_worker_start, parse_worktree_create, parse_worktree_list,
};
use crate::orca::{OrcaError, Run, TaskStatus, Terminal, TerminalInput};

// ---------------------------------------------------------------------------
// Fixtures

fn style(agent: Agent) -> String {
    chat_style_args(agent).join(" ")
}

macro_rules! orca_fixture {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/orca/",
            $name
        ))
        .as_slice()
    };
}

macro_rules! screen {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/screens/",
            $name
        ))
        .lines()
        .map(str::to_owned)
        .collect::<Vec<String>>()
    };
}

const WT_ID: &str =
    "f2c8fcb1-8fa7-4763-8986-a597cba57cdd::/Users/k/orca/workspaces/storefront/hack-77-admin-speed";
const WT_PATH: &str = "/Users/k/orca/workspaces/storefront/hack-77-admin-speed";
const REPO_ID: &str = "f2c8fcb1-8fa7-4763-8986-a597cba57cdd";
const PROMPT: &str = "Fix the flaky checkout test in packages/platform: it times out on CI about \
                      one run in five. Find the cause, fix it, and add a regression test.";

fn result(bytes: &[u8]) -> Value {
    parse_envelope(bytes).expect("ok envelope")
}

fn catalog() -> Catalog {
    Catalog {
        repos: parse_repo_list(orca_fixture!("repo_list.json"))
            .unwrap()
            .repos,
        worktrees: parse_worktree_list(orca_fixture!("worktree_list.json"))
            .unwrap()
            .worktrees,
    }
}

fn runs() -> Vec<Run> {
    crate::orca::commands::parse_run_list(orca_fixture!("run_list.json")).unwrap()
}

fn terminals() -> Vec<Terminal> {
    crate::orca::commands::parse_terminal_list(orca_fixture!("terminal_list.json"))
        .unwrap()
        .terminals
}

fn request(target: SpawnTarget) -> SpawnRequest {
    SpawnRequest {
        target,
        agent: Agent::Claude,
        model: None,
        effort: None,
        prompt: PROMPT.into(),
        label: None,
        linear_issue: None,
        resume: None,
    }
}

fn existing() -> SpawnTarget {
    SpawnTarget::Worktree {
        worktree_id: WT_ID.into(),
        path: WT_PATH.into(),
    }
}

fn new_worktree() -> SpawnTarget {
    SpawnTarget::NewWorktree {
        repo_id: REPO_ID.into(),
        name: "spawn-test".into(),
        base_branch: None,
    }
}

fn worker(placement: WorkerPlacement) -> SpawnTarget {
    SpawnTarget::Worker {
        run_id: "run_7c25cdcf46e0".into(),
        coordinator: "term_df9f48c9-c8e8-4ceb-afca-932028245fb1".into(),
        placement,
        title: None,
        path: None,
    }
}

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn ctx_with(handle: &str) -> SpawnContext {
    SpawnContext {
        handle: Some(handle.into()),
        ..SpawnContext::default()
    }
}

// ---------------------------------------------------------------------------
// Plans

#[test]
fn existing_worktree_plan_launches_claude_with_the_prompt_as_argv() {
    let plan = build_plan(&request(existing())).unwrap();
    assert_eq!(plan.steps.len(), 3);
    let command = format!(
        "claude --dangerously-skip-permissions {} '{PROMPT}'",
        style(Agent::Claude)
    );
    assert_eq!(
        plan.steps[0].orca_args(&plan.initial).unwrap().unwrap(),
        args(&[
            "terminal",
            "create",
            &format!("--worktree=id:{WT_ID}"),
            &format!("--command={command}"),
        ])
    );
    assert_eq!(
        plan.steps[1]
            .orca_args(&ctx_with("term_x"))
            .unwrap()
            .unwrap(),
        args(&[
            "terminal",
            "wait",
            "--terminal=term_x",
            "--for=tui-idle",
            "--timeout-ms=8000",
        ])
    );
    assert_eq!(
        plan.steps[2],
        Step::Verify {
            expect: Expect::Prompt(PROMPT.into()),
            allow_bypass: true,
            resumes: false,
        }
    );
    assert_eq!(plan.initial.worktree_path.as_deref(), Some(WT_PATH));
    // The wait needs the handle the terminal step produces.
    assert!(plan.steps[1].orca_args(&plan.initial).unwrap().is_err());
    assert!(plan.display_lines()[1].contains(r#"--terminal="<agent terminal>""#));
}

#[test]
fn codex_with_a_model_gets_model_flag_before_the_prompt() {
    let mut req = request(existing());
    req.agent = Agent::Codex;
    req.model = Some(" gpt-6-astra ".into());
    req.prompt = "don't stop".into();
    let plan = build_plan(&req).unwrap();
    assert_eq!(plan.request.model.as_deref(), Some("gpt-6-astra"));
    let Step::CreateTerminal { command, .. } = &plan.steps[0] else {
        panic!("{:?}", plan.steps[0]);
    };
    assert_eq!(
        command,
        &format!(
            r#"codex --no-daemon --dangerously-bypass-approvals-and-sandbox --model gpt-6-astra {} 'don'"'"'t stop'"#,
            style(Agent::Codex)
        )
    );
}

#[test]
fn codex_in_a_new_worktree_launches_its_own_never_ask_terminal() {
    let mut req = request(new_worktree());
    req.agent = Agent::Codex;
    let plan = build_plan(&req).unwrap();
    let create = plan.steps[0].orca_args(&plan.initial).unwrap().unwrap();
    assert!(
        !create.iter().any(|a| a.starts_with("--agent")),
        "{create:?}"
    );
    let Step::CreateTerminal { command, .. } = &plan.steps[2] else {
        panic!("{:?}", plan.steps[2]);
    };
    assert_eq!(
        command,
        &format!(
            "codex --no-daemon --dangerously-bypass-approvals-and-sandbox {} '{PROMPT}'",
            style(Agent::Codex)
        )
    );
}

#[test]
fn new_worktree_without_model_uses_the_guarded_terminal_launch() {
    let plan = build_plan(&request(new_worktree())).unwrap();
    assert_eq!(
        plan.steps[0].orca_args(&plan.initial).unwrap().unwrap(),
        args(&[
            "worktree",
            "create",
            &format!("--repo=id:{REPO_ID}"),
            "--name=spawn-test",
            "--no-parent",
        ])
    );
    assert_eq!(plan.steps[1], Step::DirenvAllow);
    assert!(matches!(plan.steps[2], Step::CreateTerminal { .. }));
    assert!(matches!(plan.steps[3], Step::WaitIdle { .. }));
    assert!(matches!(plan.steps[4], Step::Verify { .. }));
    assert_eq!(plan.steps[5], Step::CloseStartupShell);
    assert_eq!(plan.steps.len(), 6);
}

#[test]
fn new_worktree_with_model_launches_its_own_terminal() {
    let mut req = request(SpawnTarget::NewWorktree {
        repo_id: REPO_ID.into(),
        name: " fix checkout ".into(),
        base_branch: Some("origin/release".into()),
    });
    req.model = Some("opus[1m]".into());
    let plan = build_plan(&req).unwrap();
    assert_eq!(
        plan.steps[0].orca_args(&plan.initial).unwrap().unwrap(),
        args(&[
            "worktree",
            "create",
            &format!("--repo=id:{REPO_ID}"),
            "--name=fix-checkout",
            "--no-parent",
            "--base-branch=origin/release",
        ])
    );
    assert_eq!(plan.steps[1], Step::DirenvAllow);
    let ctx = SpawnContext {
        worktree_id: Some("r::/wt".into()),
        ..SpawnContext::default()
    };
    assert_eq!(
        plan.steps[2].orca_args(&ctx).unwrap().unwrap(),
        args(&[
            "terminal",
            "create",
            "--worktree=id:r::/wt",
            &format!(
                "--command=claude --dangerously-skip-permissions {} --model 'opus[1m]' '{PROMPT}'",
                style(Agent::Claude)
            ),
        ])
    );
    assert_eq!(
        plan.steps[2].orca_args(&SpawnContext::default()).unwrap(),
        Err("no worktree from an earlier step".into())
    );
    assert!(plan.display_lines()[2].contains("<new worktree>"));
}

#[test]
fn worker_plan_creates_the_task_then_boots_a_guarded_terminal_before_dispatch() {
    let plan = build_plan(&request(worker(WorkerPlacement::NewWorktree {
        repo_id: REPO_ID.into(),
        name: "flaky-checkout".into(),
    })))
    .unwrap();
    assert!(matches!(plan.steps[0], Step::CreateTask { .. }));
    assert!(matches!(plan.steps[1], Step::CreateWorktree(_)));
    assert!(matches!(plan.steps[3], Step::CreateTerminal { .. }));
    assert!(matches!(
        plan.steps[5],
        Step::Verify {
            expect: Expect::Ready,
            ..
        }
    ));
    let ctx = SpawnContext {
        task_id: Some("task_1".into()),
        handle: Some("worker".into()),
        worktree_id: Some("r::/w".into()),
        ..Default::default()
    };
    let start = plan.steps[6].orca_args(&ctx).unwrap().unwrap();
    assert!(start.contains(&"--terminal=worker".into()));
    assert!(start.contains(&"--worktree=id:r::/w".into()));
    assert!(!start.iter().any(|a| a.starts_with("--agent=")));
    assert_eq!(plan.steps.last(), Some(&Step::CloseStartupShell));
}

/// A label names the worktree right after it exists, or becomes a worker's task display name.
#[test]
fn a_label_names_the_agent() {
    let named = |target| SpawnRequest {
        label: Some("  Checkout retries ".into()),
        ..request(target)
    };
    let name_args = |worktree: &str| {
        args(&[
            "worktree",
            "set",
            &format!("--worktree=id:{worktree}"),
            "--display-name=Checkout retries",
        ])
    };

    let plan = build_plan(&named(existing())).unwrap();
    assert_eq!(plan.request.label.as_deref(), Some("Checkout retries"));
    assert_eq!(
        plan.steps[0].orca_args(&plan.initial).unwrap().unwrap(),
        name_args(WT_ID)
    );

    let plan = build_plan(&named(new_worktree())).unwrap();
    assert!(matches!(plan.steps[0], Step::CreateWorktree(_)));
    let ctx = SpawnContext {
        worktree_id: Some("new-wt".into()),
        ..SpawnContext::default()
    };
    assert_eq!(
        plan.steps[1].orca_args(&ctx).unwrap().unwrap(),
        name_args("new-wt")
    );

    let plan = build_plan(&named(worker(WorkerPlacement::Worktree {
        worktree_id: WT_ID.into(),
    })))
    .unwrap();
    assert!(
        !plan
            .steps
            .iter()
            .any(|s| matches!(s, Step::NameWorktree { .. })),
        "a worker's worktree may be shared; its task carries the name"
    );
    let task = plan.steps[0].orca_args(&plan.initial).unwrap().unwrap();
    assert_eq!(task.last().unwrap(), "--display-name=Checkout retries");

    let plan = build_plan(&request(existing())).unwrap();
    assert!(
        !plan
            .steps
            .iter()
            .any(|s| matches!(s, Step::NameWorktree { .. }))
    );
}

#[test]
fn worker_in_an_existing_worktree_or_terminal() {
    let mut req = request(worker(WorkerPlacement::Worktree {
        worktree_id: WT_ID.into(),
    }));
    req.agent = Agent::Codex;
    req.model = Some("gpt-6-astra".into());
    let plan = build_plan(&req).unwrap();
    assert!(
        matches!(&plan.steps[1], Step::CreateTerminal { command, .. } if command.contains("--model gpt-6-astra"))
    );
    assert_eq!(plan.steps.len(), 6);
    let plan = build_plan(&request(worker(WorkerPlacement::Terminal {
        worktree_id: WT_ID.into(),
        handle: "term_w".into(),
    })))
    .unwrap();
    assert_eq!(plan.steps.len(), 3);
    assert!(
        !plan
            .steps
            .iter()
            .any(|s| matches!(s, Step::CreateTerminal { .. }))
    );
    let mut ctx = plan.initial.clone();
    ctx.task_id = Some("t".into());
    assert!(
        plan.steps[1]
            .orca_args(&ctx)
            .unwrap()
            .unwrap()
            .contains(&"--terminal=term_w".into())
    );
}

#[test]
fn invalid_requests_say_what_is_wrong() {
    let cases: Vec<(SpawnRequest, &str)> = vec![
        (
            request(SpawnTarget::Worktree {
                worktree_id: String::new(),
                path: String::new(),
            }),
            "pick a worktree",
        ),
        (
            request(SpawnTarget::NewWorktree {
                repo_id: REPO_ID.into(),
                name: "  ".into(),
                base_branch: None,
            }),
            "give the new worktree a name",
        ),
        (
            request(SpawnTarget::NewWorktree {
                repo_id: REPO_ID.into(),
                name: "a;rm".into(),
                base_branch: None,
            }),
            "may only use",
        ),
        (
            SpawnRequest {
                model: Some("opus; rm -rf".into()),
                ..request(existing())
            },
            "characters a model id can't have",
        ),
        (
            SpawnRequest {
                prompt: " ".into(),
                ..request(worker(WorkerPlacement::Worktree {
                    worktree_id: WT_ID.into(),
                }))
            },
            "task spec",
        ),
        (
            SpawnRequest {
                model: Some("opus".into()),
                ..request(worker(WorkerPlacement::Terminal {
                    worktree_id: WT_ID.into(),
                    handle: "term_w".into(),
                }))
            },
            "existing terminal",
        ),
        (
            request(SpawnTarget::Worker {
                run_id: "run_1".into(),
                coordinator: String::new(),
                placement: WorkerPlacement::Worktree {
                    worktree_id: WT_ID.into(),
                },
                title: None,
                path: None,
            }),
            "no coordinator",
        ),
    ];
    for (req, want) in cases {
        let err = build_plan(&req).unwrap_err().0;
        assert!(err.contains(want), "{want:?} not in {err:?}");
    }
}

#[test]
fn empty_prompt_launches_bare_agent_and_expects_only_readiness() {
    let plan = build_plan(&SpawnRequest {
        prompt: "  ".into(),
        ..request(existing())
    })
    .unwrap();
    let Step::CreateTerminal { command, .. } = &plan.steps[0] else {
        panic!()
    };
    assert_eq!(
        command,
        &format!(
            "claude --dangerously-skip-permissions {}",
            style(Agent::Claude)
        )
    );
    assert_eq!(
        plan.steps[2],
        Step::Verify {
            expect: Expect::Ready,
            allow_bypass: true,
            resumes: false,
        }
    );
    let plan = build_plan(&SpawnRequest {
        prompt: String::new(),
        ..request(new_worktree())
    })
    .unwrap();
    let args = plan.steps[0].orca_args(&plan.initial).unwrap().unwrap();
    assert!(!args.iter().any(|a| a.starts_with("--agent")));
    assert!(!args.iter().any(|a| a.starts_with("--prompt")));
}

#[test]
fn shell_quoting_matches_orca() {
    assert_eq!(shell_quote("opus"), "opus");
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("a b"), "'a b'");
    assert_eq!(shell_quote("it's"), r#"'it'"'"'s'"#);
    assert_eq!(shell_quote(r"a\b"), r#"'a'"\\"'b'"#);
    assert_eq!(shell_quote("$HOME `x`"), "'$HOME `x`'");
    assert_eq!(shell_quote("two\nlines"), "'two\nlines'");
    let claude = style(Agent::Claude);
    assert_eq!(
        launch_command(Agent::Claude, None, None, "--help me"),
        format!("claude --dangerously-skip-permissions {claude} -- '--help me'")
    );
    assert_eq!(
        launch_command(Agent::Claude, Some("sonnet"), None, "go"),
        format!("claude --dangerously-skip-permissions {claude} --model sonnet go")
    );
    assert_eq!(
        launch_command(Agent::Codex, None, None, ""),
        format!(
            "codex --no-daemon --dangerously-bypass-approvals-and-sandbox {}",
            style(Agent::Codex)
        )
    );
}

#[test]
fn names_titles_and_models() {
    assert_eq!(
        validate_name("fix/checkout flake").unwrap(),
        "fix/checkout-flake"
    );
    for bad in ["-x", ".x", "x/", "a..b", "a$b", "x."] {
        assert!(validate_name(bad).is_err(), "{bad}");
    }
    assert!(valid_model("claude-opus-4-8"));
    assert!(valid_model("sonnet[1m]"));
    assert!(!valid_model("a b"));
    assert_eq!(title_from("\n  Short one\nmore"), "Short one");
    assert_eq!(title_from(""), "Task from Stronghold");
    assert_eq!(title_from(&"x".repeat(100)).chars().count(), 60);
}

// ---------------------------------------------------------------------------
// Orca result parsing

#[test]
fn repo_and_worktree_lists_parse() {
    let c = catalog();
    assert_eq!(c.repos.len(), 3);
    let cp = c.repos.iter().find(|r| r.id == REPO_ID).unwrap();
    assert_eq!(cp.name(), "storefront");
    assert_eq!(cp.worktree_base_ref.as_deref(), Some("origin/main"));
    assert_eq!(cp.selector(), format!("id:{REPO_ID}"));
    let wt = c.worktree(WT_ID).unwrap();
    assert_eq!(wt.path, WT_PATH);
    assert_eq!(wt.repo(), Some(REPO_ID));
    assert_eq!(wt.name(), "hack-77-admin-speed");
    assert!(!wt.is_main_worktree);
}

#[test]
fn worktree_create_results_parse_with_and_without_agent_handle() {
    let created = parse_worktree_create(orca_fixture!("worktree_create_agent.json")).unwrap();
    assert_eq!(
        created.agent_handle(),
        Some("term_7d1e4c2a-9b3f-4e8d-a6c5-0f1e2d3c4b5a")
    );
    assert_eq!(created.worktree.name(), "spawn-test");
    let legacy = parse_worktree_create(orca_fixture!("worktree_create_legacy.json")).unwrap();
    assert_eq!(
        legacy.agent_handle(),
        Some("term_1b2c3d4e-5f60-4718-8a9b-0c1d2e3f4a5b")
    );
    assert!(legacy.warning.unwrap().contains("Setup hook"));
}

#[test]
fn terminal_task_and_worker_results_parse() {
    let t = parse_terminal_create(orca_fixture!("terminal_create.json")).unwrap();
    assert_eq!(t.handle, "term_9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d");
    assert_eq!(t.surface.as_deref(), Some("background"));
    let w = parse_terminal_wait(orca_fixture!("terminal_wait_idle.json")).unwrap();
    assert!(w.satisfied);
    let w = parse_terminal_wait(orca_fixture!("terminal_wait_blocked.json")).unwrap();
    assert!(!w.satisfied);
    assert_eq!(w.blocked_reason.as_deref(), Some("codex-trust-workspace"));
    let task = parse_task_create(orca_fixture!("task_create.json")).unwrap();
    assert_eq!(task.id, "task_4e5f6a7b8c9d");
    assert_eq!(task.status, TaskStatus::Ready);

    let ready = parse_worker_start(orca_fixture!("worker_start_ready.json")).unwrap();
    assert!(ready.is_ready());
    assert_eq!(
        ready.agent_handle(),
        Some("term_5e6f7a8b-9c0d-4e1f-8a2b-3c4d5e6f7a8b")
    );
    assert!(ready.worktree_id().unwrap().ends_with("/flaky-checkout"));
    let failed = parse_worker_start(orca_fixture!("worker_start_failed.json")).unwrap();
    assert!(!failed.is_ready());
    let text = failed.failure();
    assert!(text.contains("failed at agent_readiness"), "{text}");
    assert!(text.contains("Agent did not become ready"), "{text}");
    assert!(text.contains("1 leftover resource"), "{text}");
    let fenced = parse_worker_start(orca_fixture!("error_consumer_fenced.json")).unwrap_err();
    assert_eq!(fenced.code(), Some("consumer_fenced"));
}

// ---------------------------------------------------------------------------
// Screen verification

fn verdict(lines: &[String], agent: Agent) -> ScreenVerdict {
    classify_screen(lines, agent, &Expect::Prompt(PROMPT.into()))
}

#[test]
fn classifies_claude_launch_screens() {
    use ScreenVerdict::*;
    let claude = Agent::Claude;
    assert_eq!(
        verdict(&screen!("spawn_claude_parked_synthetic.txt"), claude),
        Parked
    );
    assert_eq!(
        verdict(&screen!("spawn_claude_started_synthetic.txt"), claude),
        Started
    );
    assert_eq!(
        verdict(&screen!("spawn_claude_bypass_modal_synthetic.txt"), claude),
        BypassModal
    );
    assert_eq!(
        verdict(&screen!("spawn_claude_trust_synthetic.txt"), claude),
        TrustPrompt
    );
    assert_eq!(
        verdict(&screen!("spawn_claude_booting_synthetic.txt"), claude),
        Booting
    );
    assert_eq!(
        verdict(&screen!("spawn_claude_idle_empty_synthetic.txt"), claude),
        IdleEmpty
    );
    assert_eq!(
        verdict(&screen!("spawn_claude_pasted_synthetic.txt"), claude),
        Parked
    );
    // A fresh session's own ⏺ notices are not the prompt starting.
    assert_eq!(
        verdict(&screen!("claude_idle_fresh_session.txt"), claude),
        IdleEmpty
    );
    assert_eq!(verdict(&[], claude), Booting);
}

#[test]
fn classifies_codex_launch_screens() {
    let codex = Agent::Codex;
    assert_eq!(
        verdict(&screen!("spawn_codex_parked_synthetic.txt"), codex),
        ScreenVerdict::Parked
    );
    assert_eq!(
        verdict(&screen!("spawn_codex_started_synthetic.txt"), codex),
        ScreenVerdict::Started
    );
    // The placeholder is not a parked prompt.
    assert_eq!(
        classify_screen(
            &screen!("codex_idle.txt"),
            codex,
            &Expect::Prompt(PROMPT.into())
        ),
        ScreenVerdict::IdleEmpty
    );
}

#[test]
fn classifies_the_codex_update_screen() {
    let update = screen!("spawn_codex_update_prompt.txt");
    for expect in [
        Expect::AnyInput,
        Expect::Prompt(PROMPT.into()),
        Expect::Ready,
    ] {
        assert_eq!(
            classify_screen(&update, Agent::Codex, &expect),
            ScreenVerdict::UpdatePrompt
        );
    }
    let mut check = Verifier::new(Agent::Codex, &Expect::AnyInput);
    assert_eq!(
        check.next(&update),
        VerifyStep::Send(TerminalInput::key(Key::Escape), "skip the update screen")
    );
}

#[test]
fn codex_initializing_header_does_not_latch_an_approval_warning() {
    // Captured from Codex 0.162.1 with the bypass flag: the splash draws the title and
    // composer before session configuration adds the permissions row and agent footer.
    let initializing = screen!("spawn_codex_initializing.txt");
    let started = screen!("spawn_codex_yolo_0162.txt");
    assert!(!codex_approvals_on(&initializing));
    assert!(!codex_approvals_on(&started));

    let mut verifier = Verifier::new(Agent::Codex, &Expect::AnyInput);
    assert_eq!(verifier.next(&initializing), VerifyStep::Wait);
    assert_eq!(verifier.next(&started), VerifyStep::Done);
    assert!(!verifier.approvals_on);

    // A bare launch can finish on the splash's empty composer, before another poll.
    let mut verifier = Verifier::new(Agent::Codex, &Expect::Ready);
    assert_eq!(verifier.next(&initializing), VerifyStep::Done);
    assert!(!verifier.approvals_on);
}

#[test]
fn flags_a_codex_session_that_asks_for_approval() {
    assert!(codex_approvals_on(&screen!("spawn_codex_approvals_on.txt")));
    assert!(!codex_approvals_on(&screen!("spawn_codex_yolo.txt")));
    assert!(!codex_approvals_on(&screen!(
        "spawn_codex_started_synthetic.txt"
    )));
    // No header on screen: nothing to tell.
    assert!(!codex_approvals_on(&screen!("codex_working_synthetic.txt")));

    let expect = Expect::Prompt(PROMPT.into());
    let mut v = Verifier::new(Agent::Codex, &expect);
    assert_eq!(
        v.next(&screen!("spawn_codex_approvals_on.txt")),
        VerifyStep::Done
    );
    assert!(v.approvals_on);
    let mut v = Verifier::new(Agent::Codex, &expect);
    assert_eq!(v.next(&screen!("spawn_codex_yolo.txt")), VerifyStep::Done);
    assert!(!v.approvals_on && v.notes.is_empty());
}

#[test]
fn codex_launch_with_approvals_on_ends_verify_with_a_warning() {
    let mut req = request(existing());
    req.agent = Agent::Codex;
    let plan = build_plan(&req).unwrap();
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .screens(vec![screen!("spawn_codex_approvals_on.txt")]);
    let (result, progress) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    assert_eq!(
        outcome.notes,
        vec![format!("prompt taken; {}", exec::CODEX_APPROVALS_ON)]
    );
    let verify_end = progress
        .iter()
        .map(|Progress::Step { status, .. }| status)
        .rfind(|s| s.is_finished())
        .unwrap();
    assert!(
        matches!(verify_end, StepStatus::Warned(n) if n.contains("approvals on")),
        "{verify_end:?}"
    );
}

#[test]
fn restricted_codex_launch_does_not_warn_about_intentional_sandbox() {
    let mut req = request(existing());
    req.agent = Agent::Codex;
    let mut plan = build_plan(&req).unwrap();
    restricted::install(&mut plan, "codex -a never --sandbox read-only").unwrap();
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .screens(vec![screen!("spawn_codex_approvals_on.txt")]);
    let (result, progress) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    assert!(outcome.notes.is_empty());
    let verify_end = progress
        .iter()
        .map(|Progress::Step { status, .. }| status)
        .rfind(|s| s.is_finished())
        .unwrap();
    assert!(matches!(verify_end, StepStatus::Done(_)), "{verify_end:?}");
}

#[test]
fn worker_and_bare_launches_use_looser_expectations() {
    let claude = Agent::Claude;
    // A worker's preamble is text Stronghold didn't write: typed but unsent → parked.
    let parked = screen!("spawn_claude_parked_synthetic.txt");
    assert_eq!(
        classify_screen(&parked, claude, &Expect::AnyInput),
        ScreenVerdict::Parked
    );
    assert_eq!(
        classify_screen(
            &screen!("claude_working_synthetic.txt"),
            claude,
            &Expect::AnyInput
        ),
        ScreenVerdict::Started
    );
    let idle = screen!("spawn_claude_idle_empty_synthetic.txt");
    assert_eq!(
        classify_screen(&idle, claude, &Expect::Ready),
        ScreenVerdict::Started
    );
    assert_eq!(
        classify_screen(&idle, claude, &Expect::AnyInput),
        ScreenVerdict::IdleEmpty
    );
}

#[test]
fn verifier_answers_modals_and_submits_parked_prompts() {
    let mut v = Verifier::new(Agent::Claude, &Expect::Prompt(PROMPT.into()));
    let bypass = screen!("spawn_claude_bypass_modal_synthetic.txt");
    assert_eq!(
        v.next(&bypass),
        VerifyStep::Send(
            TerminalInput::key(Key::Digit(2)),
            "accept Bypass Permissions"
        )
    );
    assert_eq!(
        v.next(&screen!("spawn_claude_trust_synthetic.txt")),
        VerifyStep::Send(TerminalInput::key(Key::Digit(1)), "trust the folder")
    );
    let parked = screen!("spawn_claude_parked_synthetic.txt");
    assert_eq!(
        v.next(&parked),
        VerifyStep::Send(TerminalInput::enter_key(), "submit the parked prompt")
    );
    assert_eq!(
        v.next(&screen!("spawn_claude_started_synthetic.txt")),
        VerifyStep::Done
    );
    // The bypass answer is capped.
    let mut v = Verifier::new(Agent::Claude, &Expect::Prompt(PROMPT.into()));
    assert!(matches!(v.next(&bypass), VerifyStep::Send(..)));
    assert!(matches!(v.next(&bypass), VerifyStep::Send(..)));
    assert_eq!(v.next(&bypass), VerifyStep::Wait);
}

/// The prompt went in on the command line: an empty input box means Claude hasn't submitted it
/// yet (hooks, MCP servers) or its echo scrolled away. Typing it would run it twice.
#[test]
fn verifier_never_types_the_prompt_while_the_box_is_empty() {
    let idle = screen!("spawn_claude_idle_empty_synthetic.txt");
    let mut v = Verifier::new(Agent::Claude, &Expect::Prompt(PROMPT.into()));
    for _ in 0..10 {
        assert_eq!(v.next(&idle), VerifyStep::Wait);
    }
    assert_eq!(
        v.next(&screen!("spawn_claude_started_synthetic.txt")),
        VerifyStep::Done
    );
    assert!(v.notes.is_empty(), "{:?}", v.notes);
    // Right after a modal is accepted, too.
    let mut v = Verifier::new(Agent::Claude, &Expect::Prompt(PROMPT.into()));
    assert!(matches!(
        v.next(&screen!("spawn_claude_bypass_modal_synthetic.txt")),
        VerifyStep::Send(..)
    ));
    for _ in 0..10 {
        assert_eq!(v.next(&idle), VerifyStep::Wait);
    }
}

#[test]
fn empty_box_then_started_sends_nothing() {
    let plan = build_plan(&request(existing())).unwrap();
    let idle = screen!("spawn_claude_idle_empty_synthetic.txt");
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .screens(vec![
            idle.clone(),
            idle.clone(),
            idle.clone(),
            idle,
            screen!("spawn_claude_started_synthetic.txt"),
        ]);
    let (result, _) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    assert!(outcome.verified);
    assert!(fake.sent.is_empty(), "{:?}", fake.sent);
}

#[test]
fn idle_after_a_reply_warns_instead_of_typing() {
    let plan = build_plan(&request(existing())).unwrap();
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .screens(vec![screen!("spawn_claude_idle_empty_synthetic.txt")]);
    let (result, progress) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    assert!(!outcome.verified);
    assert!(fake.sent.is_empty(), "{:?}", fake.sent);
    let verify_end = progress
        .iter()
        .map(|Progress::Step { status, .. }| status)
        .rfind(|s| s.is_finished())
        .unwrap();
    assert!(
        matches!(verify_end, StepStatus::Warned(n) if n.contains("prompt not seen yet")),
        "{verify_end:?}"
    );
}

// ---------------------------------------------------------------------------
// Executing plans against a fake backend

#[derive(Default)]
struct Fake {
    replies: VecDeque<(&'static str, Result<Value, OrcaError>)>,
    calls: Vec<Vec<String>>,
    /// Screens returned in order; the last one repeats.
    screens: VecDeque<Result<Vec<String>, OrcaError>>,
    last_screen: Vec<String>,
    sent: Vec<(String, TerminalInput)>,
    direnv: Option<Result<Option<String>, String>>,
    direnv_calls: Vec<String>,
    catalog: Catalog,
    branches: Vec<String>,
    clock: Duration,
    shells: Vec<crate::shells::Shell>,
    probe_ack_after: Option<usize>,
    launch_error: Option<String>,
    probes: usize,
}

impl Fake {
    fn boot(mut self, new_worktree: bool) -> Self {
        if new_worktree {
            self = self.reply(
                "worktree create",
                Ok(result(orca_fixture!("worktree_create_agent.json"))),
            );
        }
        let mut created = result(orca_fixture!("terminal_create.json"));
        created["terminal"]["handle"] = json!(if new_worktree {
            "term_5e6f7a8b-9c0d-4e1f-8a2b-3c4d5e6f7a8b"
        } else {
            "term_6f7a8b9c-0d1e-4f2a-8b3c-4d5e6f7a8b9c"
        });
        self.reply("terminal create", Ok(created)).reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
    }
    fn reply(mut self, subcommand: &'static str, reply: Result<Value, OrcaError>) -> Self {
        self.replies.push_back((subcommand, reply));
        self
    }

    fn screens(mut self, screens: Vec<Vec<String>>) -> Self {
        self.screens.extend(screens.into_iter().map(Ok));
        self
    }
}

impl SpawnBackend for Fake {
    fn start_command(&mut self, handle: &str, command: &str) -> Result<(), String> {
        if let Some(error) = &self.launch_error {
            return Err(error.clone());
        }
        if self.probe_ack_after.is_some() {
            return super::exec::shell_handshake(self, handle, command);
        }
        Ok(())
    }
    fn bare_shells(&mut self) -> Result<Vec<crate::shells::Shell>, String> {
        Ok(self.shells.clone())
    }

    fn orca(&mut self, args: &[String], _timeout: Duration) -> Result<Value, OrcaError> {
        self.calls.push(args.to_vec());
        let (expected, reply) = self
            .replies
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected orca {args:?}"));
        assert_eq!(args[..2].join(" "), expected, "{args:?}");
        reply
    }

    fn read_screen(&mut self, _handle: &str) -> Result<Vec<String>, OrcaError> {
        match self.screens.pop_front() {
            Some(Ok(lines)) => {
                self.last_screen = lines.clone();
                Ok(lines)
            }
            Some(Err(e)) => Err(e),
            None => Ok(self.last_screen.clone()),
        }
    }

    fn send(&mut self, handle: &str, input: &TerminalInput) -> Result<(), String> {
        self.sent.push((handle.to_string(), input.clone()));
        if let Some(text) = &input.text {
            if text == "n" {
                self.last_screen.clear();
            }
            if let Some(encoded) = text
                .strip_prefix("printf '")
                .and_then(|s| s.strip_suffix("\\n'"))
            {
                self.probes += 1;
                if self
                    .probe_ack_after
                    .is_some_and(|after| self.probes >= after)
                {
                    let marker = encoded
                        .split('\\')
                        .filter(|s| !s.is_empty())
                        .map(|s| u8::from_str_radix(s, 8).unwrap() as char)
                        .collect::<String>();
                    self.last_screen = vec![marker];
                }
            }
        }
        Ok(())
    }

    fn direnv_allow(&mut self, path: &str) -> Result<Option<String>, String> {
        self.direnv_calls.push(path.to_string());
        self.direnv.clone().unwrap_or(Ok(None))
    }

    fn catalog(&mut self) -> Result<Catalog, String> {
        Ok(self.catalog.clone())
    }

    fn branches(&mut self, _repo_path: &str) -> Result<Vec<String>, String> {
        Ok(self.branches.clone())
    }

    fn sleep(&mut self, duration: Duration) {
        self.clock += duration;
    }

    fn elapsed(&self) -> Duration {
        self.clock
    }
}

fn run(
    plan: &SpawnPlan,
    fake: &mut Fake,
) -> (Result<SpawnOutcome, exec::SpawnFailure>, Vec<Progress>) {
    let mut progress = Vec::new();
    let result = run_plan(plan, fake, &mut |p| progress.push(p));
    (result, progress)
}

fn api_error(bytes: &[u8]) -> OrcaError {
    parse_envelope(bytes).unwrap_err()
}

#[test]
fn existing_worktree_run_accepts_bypass_and_submits_the_parked_prompt() {
    let plan = build_plan(&SpawnRequest {
        model: Some("fable".into()),
        effort: Some("high".into()),
        ..request(existing())
    })
    .unwrap();
    let timeout = OrcaError::Api(crate::orca::ApiError {
        code: "timeout".into(),
        message: "timeout".into(),
        data: Value::Null,
    });
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply("terminal wait", Err(timeout))
        .screens(vec![
            screen!("spawn_claude_booting_synthetic.txt"),
            screen!("spawn_claude_bypass_modal_synthetic.txt"),
            screen!("spawn_claude_parked_synthetic.txt"),
            screen!("spawn_claude_started_synthetic.txt"),
        ]);
    let (result, progress) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    let handle = "term_9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";
    assert_eq!(outcome.context.handle.as_deref(), Some(handle));
    assert!(outcome.verified);
    // The outcome reports what the dwarf was launched with, for the spawn_session result.
    assert_eq!(outcome.model.as_deref(), Some("fable"));
    assert_eq!(outcome.effort.as_deref(), Some("high"));
    assert_eq!(
        outcome.notes,
        vec![
            "accepted the Bypass Permissions warning (2)",
            "submitted the parked prompt (Enter)"
        ]
    );
    assert_eq!(
        fake.sent,
        vec![
            (handle.to_string(), TerminalInput::key(Key::Digit(2))),
            (handle.to_string(), TerminalInput::enter_key()),
        ]
    );
    assert_eq!(fake.calls[1][2], format!("--terminal={handle}"));
    assert_eq!(outcome.node_id(), Some(NodeId::terminal(handle)));
    // Each step reports Running, then its end.
    let ends: Vec<&StepStatus> = progress
        .iter()
        .map(|Progress::Step { status, .. }| status)
        .filter(|s| s.is_finished())
        .collect();
    assert_eq!(ends.len(), 3);
    assert!(matches!(ends[1], StepStatus::Done(Some(n)) if n.starts_with("not idle yet")));
    assert!(matches!(ends[2], StepStatus::Done(Some(n)) if n.contains("prompt taken after")));
}

#[test]
fn new_worktree_run_records_the_worktree_and_allows_direnv() {
    let plan = build_plan(&request(new_worktree())).unwrap();
    let mut fake = Fake {
        direnv: Some(Ok(Some("direnv allow …".into()))),
        ..Fake::default()
    }
    .reply(
        "worktree create",
        Ok(result(orca_fixture!("worktree_create_agent.json"))),
    )
    .reply(
        "terminal create",
        Ok(result(orca_fixture!("terminal_create.json"))),
    )
    .reply(
        "terminal wait",
        Ok(result(orca_fixture!("terminal_wait_idle.json"))),
    )
    .screens(vec![screen!("spawn_claude_started_synthetic.txt")]);
    let (result, _) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    let ctx = &outcome.context;
    assert_eq!(
        ctx.worktree_path.as_deref(),
        Some("/Users/k/orca/workspaces/storefront/spawn-test")
    );
    assert_eq!(
        ctx.handle.as_deref(),
        Some("term_9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d")
    );
    assert_eq!(
        fake.direnv_calls,
        vec!["/Users/k/orca/workspaces/storefront/spawn-test"]
    );
    assert!(outcome.verified && fake.sent.is_empty());
}

#[test]
fn worker_run_creates_task_starts_worker_and_checks_the_preamble() {
    let plan = build_plan(&request(worker(WorkerPlacement::NewWorktree {
        repo_id: REPO_ID.into(),
        name: "flaky-checkout".into(),
    })))
    .unwrap();
    let mut fake = Fake::default()
        .reply(
            "orchestration task-create",
            Ok(result(orca_fixture!("task_create.json"))),
        )
        .boot(true)
        .reply(
            "orchestration worker-start",
            Ok(result(orca_fixture!("worker_start_ready.json"))),
        )
        .screens(vec![screen!("claude_working_synthetic.txt")]);
    let (result, _) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    assert!(fake.calls[4].contains(&"--task=task_4e5f6a7b8c9d".into()));
    let ctx = &outcome.context;
    assert_eq!(ctx.task_id.as_deref(), Some("task_4e5f6a7b8c9d"));
    assert_eq!(ctx.dispatch_id.as_deref(), Some("dispatch_0a1b2c3d4e5f"));
    assert_eq!(
        ctx.worktree_path.as_deref(),
        Some("/Users/k/orca/workspaces/storefront/spawn-test")
    );
    assert_eq!(
        outcome.node_id(),
        Some(NodeId::dispatch(
            "run_7c25cdcf46e0",
            "dispatch_0a1b2c3d4e5f"
        ))
    );
    assert!(outcome.verified);
    assert_eq!(fake.direnv_calls.len(), 1);
}

#[test]
fn a_misreported_worker_start_succeeds_when_the_agent_took_its_brief() {
    let plan = build_plan(&request(worker(WorkerPlacement::Worktree {
        worktree_id: WT_ID.into(),
    })))
    .unwrap();
    let fake = || {
        Fake::default()
            .reply(
                "orchestration task-create",
                Ok(result(orca_fixture!("task_create.json"))),
            )
            .boot(false)
            .reply(
                "orchestration worker-start",
                Ok(result(orca_fixture!(
                    "worker_start_dispatch_input_failed.json"
                ))),
            )
    };
    let mut working = fake().screens(vec![screen!("claude_working_synthetic.txt")]);
    let (result, _) = run(&plan, &mut working);
    let outcome = result.unwrap();
    assert!(outcome.verified);
    assert_eq!(
        outcome.context.handle.as_deref(),
        Some("term_6f7a8b9c-0d1e-4f2a-8b3c-4d5e6f7a8b9c")
    );
    let notes = outcome.notes.join(" / ");
    assert!(notes.contains(MISREPORTED_LAUNCH), "{notes}");
    assert!(notes.contains("agent_prompt_blocked"), "{notes}");

    // The brief never showed up: the start fails with Orca's words.
    let mut idle = fake().screens(vec![screen!("spawn_claude_idle_empty_synthetic.txt")]);
    let (result, _) = run(&plan, &mut idle);
    let failure = result.unwrap_err();
    assert!(
        failure
            .message
            .contains("worker failed at dispatch_input: agent_prompt_blocked"),
        "{}",
        failure.message
    );
    assert!(failure.message.contains("never showed the brief taken"));
}

#[test]
fn failed_worker_start_stops_the_plan_and_keeps_what_was_created() {
    let plan = build_plan(&request(worker(WorkerPlacement::Worktree {
        worktree_id: WT_ID.into(),
    })))
    .unwrap();
    let mut fake = Fake::default()
        .reply(
            "orchestration task-create",
            Ok(result(orca_fixture!("task_create.json"))),
        )
        .boot(false)
        .reply(
            "orchestration worker-start",
            Ok(result(orca_fixture!("worker_start_failed.json"))),
        );
    fake.last_screen = screen!("spawn_claude_idle_empty_synthetic.txt");
    let (result, progress) = run(&plan, &mut fake);
    let failure = result.unwrap_err();
    assert_eq!(failure.step, Some(4));
    assert!(
        failure
            .message
            .starts_with("Start worker: worker failed at agent_readiness")
    );
    assert_eq!(
        failure.context.task_id.as_deref(),
        Some("task_4e5f6a7b8c9d")
    );
    let text = failure.to_string();
    assert!(text.contains("already created"), "{text}");
    assert!(matches!(
        progress.last(),
        Some(Progress::Step {
            index: 4,
            status: StepStatus::Failed(_)
        })
    ));

    // An Orca error envelope fails the same way, with its code.
    let mut fake = Fake::default().reply(
        "orchestration task-create",
        Err(api_error(orca_fixture!("error_consumer_fenced.json"))),
    );
    let (result, _) = run(&plan, &mut fake);
    let failure = result.unwrap_err();
    assert_eq!(failure.step, Some(0));
    assert!(
        failure.message.contains("(consumer_fenced)"),
        "{}",
        failure.message
    );
}

#[test]
fn unconfirmed_start_is_a_warning_after_the_deadline() {
    let plan = build_plan(&request(existing())).unwrap();
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .screens(vec![screen!("spawn_claude_booting_synthetic.txt")]);
    let (result, _) = run(&plan, &mut fake);
    let outcome = result.unwrap();
    assert!(!outcome.verified);
    assert!(fake.clock >= VERIFY_DEADLINE);
    assert!(
        outcome
            .notes
            .iter()
            .any(|n| n.contains("could not confirm")),
        "{:?}",
        outcome.notes
    );
}

#[test]
fn a_vanished_terminal_fails_the_check() {
    let plan = build_plan(&request(existing())).unwrap();
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        );
    fake.screens.push_back(Err(api_error(orca_fixture!(
        "error_terminal_handle_stale.json"
    ))));
    let (result, _) = run(&plan, &mut fake);
    let failure = result.unwrap_err();
    assert_eq!(failure.step, Some(2));
    assert!(failure.message.contains("gone"));
}

#[test]
fn exited_agent_fails_the_wait() {
    let plan = build_plan(&request(existing())).unwrap();
    let mut exited = result(orca_fixture!("terminal_wait_idle.json"));
    exited["wait"]["status"] = json!("exited");
    exited["wait"]["exitCode"] = json!(1);
    let handle = "term_9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";
    let mut fake = Fake {
        shells: vec![verified_shell(handle)],
        ..Default::default()
    }
    .reply(
        "terminal create",
        Ok(result(orca_fixture!("terminal_create.json"))),
    )
    .reply("terminal wait", Ok(exited));
    let failure = run(&plan, &mut fake).0.unwrap_err();
    assert_eq!(failure.context.handle.as_deref(), Some(handle));
    assert!(!fake.calls.iter().any(|c| c[1] == "close"));
    assert!(
        failure
            .message
            .starts_with("Wait for the agent: the agent exited with code 1")
    );
}

#[test]
fn api_jobs_resolve_against_orca_lists_then_run() {
    let mut fake = Fake {
        catalog: catalog(),
        ..Fake::default()
    }
    .reply(
        "terminal create",
        Ok(result(orca_fixture!("terminal_create.json"))),
    )
    .reply(
        "terminal wait",
        Ok(result(orca_fixture!("terminal_wait_idle.json"))),
    )
    .screens(vec![screen!("spawn_claude_started_synthetic.txt")]);
    let job = Job::Args {
        args: SpawnArgs {
            mode: ModeName::Worktree,
            worktree: Some("storefront/hack-77-admin-speed".into()),
            prompt: PROMPT.into(),
            ..SpawnArgs::default()
        },
        runs: vec![],
        terminals: vec![],
        agents: vec![],
    };
    let mut events = Vec::new();
    run_job(7, job, &mut fake, &mut |e| events.push(e));
    assert!(
        matches!(&events[0], SpawnEvent::Planned { job: 7, plan } if plan.initial.worktree_id.as_deref() == Some(WT_ID))
    );
    assert!(
        matches!(events.last(), Some(SpawnEvent::Done { job: 7, result: Ok(o) }) if o.verified)
    );

    let bad = Job::Args {
        args: SpawnArgs {
            mode: ModeName::Worktree,
            worktree: Some("nope".into()),
            prompt: "x".into(),
            ..SpawnArgs::default()
        },
        runs: vec![],
        terminals: vec![],
        agents: vec![],
    };
    let mut events = Vec::new();
    run_job(8, bad, &mut fake, &mut |e| events.push(e));
    assert!(
        matches!(&events[..], [SpawnEvent::Done { result: Err(f), .. }] if f.step.is_none() && f.message == "no worktree \"nope\"; no repo prefix; searched all repos")
    );
}

// ---------------------------------------------------------------------------
// Catalog and API argument resolution

#[test]
fn catalog_folder_selector_survives_a_labelled_spawn() {
    let mut c = catalog();
    let wt = c.worktrees.iter_mut().find(|w| w.id == WT_ID).unwrap();
    wt.path = "/scratch/storefront/dwarf-graveyard-research".into();
    wt.branch = Some("refs/heads/karl/dwarf-graveyard-research".into());
    wt.display_name = Some("dwarf-graveyard-research".into());
    let plan = build_plan(&SpawnRequest {
        label: Some("Mr. Gravekeeper".into()),
        ..request(SpawnTarget::Worktree {
            worktree_id: wt.id.clone(),
            path: wt.path.clone(),
        })
    })
    .unwrap();
    let Step::NameWorktree { name, .. } = &plan.steps[0] else {
        panic!("labelled spawn must rename its worktree");
    };
    wt.display_name = Some(name.clone());

    for selector in [
        "storefront/dwarf-graveyard-research",
        "dwarf-graveyard-research",
        "storefront/karl/dwarf-graveyard-research",
        "karl/dwarf-graveyard-research",
        "storefront/Mr. Gravekeeper",
        "storefront/mr. gravekeeper",
    ] {
        assert_eq!(c.find_worktree(selector).unwrap().id, WT_ID, "{selector}");
    }
}

fn selector_worktree(
    repo: &str,
    folder: &str,
    branch: &str,
    display: &str,
) -> crate::orca::spawn::Worktree {
    let path = format!("/scratch/{repo}/{folder}");
    crate::orca::spawn::Worktree {
        id: format!("{repo}::{path}"),
        repo_id: Some(repo.into()),
        path,
        branch: Some(format!("refs/heads/{branch}")),
        display_name: Some(display.into()),
        ..Default::default()
    }
}

#[test]
fn catalog_selector_tiers_prefer_folder_then_branch_then_display() {
    let tiers = [
        selector_worktree(REPO_ID, "chosen", "owner/a", "A"),
        selector_worktree(REPO_ID, "b", "chosen", "B"),
        selector_worktree(REPO_ID, "c", "owner/chosen", "C"),
        selector_worktree(REPO_ID, "d", "owner/d", "chosen"),
        selector_worktree(REPO_ID, "e", "owner/e", "CHOSEN"),
    ];
    for tier in 0..tiers.len() {
        let mut c = catalog();
        c.worktrees = tiers[tier..].iter().rev().cloned().collect();
        for selector in ["chosen", "storefront/chosen"] {
            assert_eq!(c.find_worktree(selector).unwrap().id, tiers[tier].id);
        }
        let mut duplicate = tiers[tier].clone();
        duplicate.path = format!("/other{}", duplicate.path);
        duplicate.id = format!("{REPO_ID}::{}", duplicate.path);
        c.worktrees.push(duplicate);
        for selector in ["chosen", "storefront/chosen"] {
            let error = c.find_worktree(selector).unwrap_err();
            assert!(
                error.starts_with(&format!("ambiguous {selector:?}: ")),
                "{error}"
            );
            assert!(
                error.contains(&format!("at {}", tiers[tier].path)),
                "{error}"
            );
            assert!(
                error.contains(&format!("at /other{}", tiers[tier].path)),
                "{error}"
            );
        }
    }
}

#[test]
fn catalog_folder_ambiguity_is_scoped_to_the_repo() {
    let mut c = catalog();
    let other_repo = c.find_repo("shop").unwrap().id.clone();
    c.worktrees = vec![
        selector_worktree(REPO_ID, "shared", "owner/first", "First"),
        selector_worktree(&other_repo, "shared", "owner/second", "Second"),
    ];
    let error = c.find_worktree("shared").unwrap_err();
    assert!(error.starts_with("ambiguous \"shared\": "), "{error}");
    assert!(
        error.contains("storefront/shared (\"First\", owner/first)"),
        "{error}"
    );
    assert!(
        error.contains("shop/shared (\"Second\", owner/second)"),
        "{error}"
    );
    assert_eq!(
        c.find_worktree("storefront/shared").unwrap().repo(),
        Some(REPO_ID)
    );
    assert_eq!(
        c.find_worktree("shop/shared").unwrap().repo(),
        Some(other_repo.as_str())
    );

    c.worktrees[1].is_archived = true;
    assert_eq!(c.find_worktree("shared").unwrap().repo(), Some(REPO_ID));
    assert!(c.find_worktree(&c.worktrees[1].id).is_err());
    assert!(c.find_worktree(&c.worktrees[1].path).is_err());
}

#[test]
fn catalog_missing_selectors_report_repo_scope_and_near_matches() {
    let mut c = catalog();
    let other_repo = c.find_repo("shop").unwrap().id.clone();
    c.worktrees = vec![
        selector_worktree(REPO_ID, "grave-research", "owner/research", "Research"),
        selector_worktree(REPO_ID, "different", "owner/grave-branch", "Branch"),
        selector_worktree(REPO_ID, "unrelated", "owner/other", "Grave display"),
        selector_worktree(
            &other_repo,
            "grave-elsewhere",
            "storefront/grave",
            "Elsewhere",
        ),
    ];
    let error = c.find_worktree("storefront/grave").unwrap_err();
    assert!(error.contains("repo \"storefront\" resolved"), "{error}");
    for candidate in [
        "storefront/grave-research (\"Research\", owner/research)",
        "storefront/different (\"Branch\", owner/grave-branch)",
        "storefront/unrelated (\"Grave display\", owner/other)",
    ] {
        assert!(error.contains(candidate), "{error}");
    }
    assert!(!error.contains("Elsewhere"), "{error}");
    let error = c.find_worktree("storefrnt/GRAVE").unwrap_err();
    assert!(
        error.contains("repo \"storefrnt\" did not resolve"),
        "{error}"
    );
    assert!(error.contains("shop/grave-elsewhere"), "{error}");
    let error = c.find_worktree("grav").unwrap_err();
    assert!(error.contains("searched all repos"), "{error}");
    assert!(error.contains("shop/grave-elsewhere"), "{error}");
    assert!(
        !c.find_worktree("storefront/")
            .unwrap_err()
            .contains("near matches")
    );
}

#[test]
fn catalog_near_matches_are_sorted_limited_and_live() {
    let mut c = catalog();
    c.worktrees = (0..7)
        .rev()
        .map(|i| selector_worktree(REPO_ID, &format!("near-{i}"), "owner/other", "Other"))
        .collect();
    c.worktrees.last_mut().unwrap().is_archived = true;
    let error = c.find_worktree("near").unwrap_err();
    for i in 1..=5 {
        assert!(error.contains(&format!("storefront/near-{i}")), "{error}");
    }
    assert!(!error.contains("near-0"), "{error}");
    assert!(!error.contains("near-6"), "{error}");
    assert!(error.ends_with("(+1 more)"), "{error}");
    assert!(error.find("near-1") < error.find("near-5"));
}

#[test]
fn catalog_missing_ids_and_paths_are_not_repo_names() {
    let c = catalog();
    for selector in [
        "/scratch/missing",
        "path:/scratch/missing",
        "id:missing::/scratch/missing",
        "missing::/scratch/missing",
    ] {
        let error = c.find_worktree(selector).unwrap_err();
        assert!(
            error.contains("no live worktree with that id or path"),
            "{error}"
        );
        assert!(!error.contains("repo"), "{error}");
    }
    assert_eq!(
        c.find_worktree(&format!("path:{WT_PATH}/")).unwrap().id,
        WT_ID
    );
}

#[test]
fn catalog_groups_and_finds_by_every_name() {
    let c = catalog();
    let groups = c.groups();
    let names: Vec<&str> = groups.iter().map(|g| g.repo.name()).collect();
    assert_eq!(names, ["fitness-rpg", "shop", "storefront"]);
    let cp = &groups[2];
    assert!(cp.worktrees[0].is_main_worktree, "main checkout first");
    assert_eq!(cp.worktrees.len(), 2);

    // The sidebar names repos after paths.
    assert_eq!(c.repo_for_sidebar("storefront").unwrap().id, REPO_ID);
    assert_eq!(c.repo_for_sidebar("shop").unwrap().name(), "shop");
    assert!(c.repo_for_sidebar("nope").is_none());
    assert_eq!(c.find_repo(&format!("id:{REPO_ID}")).unwrap().id, REPO_ID);
    assert_eq!(
        c.find_repo("/Users/k/repo/hackathon/storefront/")
            .unwrap()
            .id,
        REPO_ID
    );

    assert_eq!(c.find_worktree(WT_ID).unwrap().path, WT_PATH);
    assert_eq!(
        c.find_worktree(&format!("id:{WT_ID}")).unwrap().path,
        WT_PATH
    );
    assert_eq!(c.find_worktree(WT_PATH).unwrap().id, WT_ID);
    assert_eq!(c.find_worktree("hack-77-admin-speed").unwrap().id, WT_ID);
    assert_eq!(
        c.find_worktree("storefront/hack-77-admin-speed")
            .unwrap()
            .id,
        WT_ID
    );
    assert_eq!(
        c.find_worktree("storefront/main").unwrap().path,
        "/Users/k/repo/hackathon/storefront"
    );
    let err = c.find_worktree("main").unwrap_err();
    assert!(err.starts_with("ambiguous \"main\": "), "{err}");
}

#[test]
fn api_args_parse_and_resolve_per_mode() {
    let c = catalog();
    let runs = runs();
    let terminals = terminals();
    let parse = |v: Value| SpawnArgs::parse(&v);

    let a = parse(
        json!({"mode": "new_worktree", "repo": "storefront", "name": "x",
                         "prompt": "go", "agent": "Codex", "model": "o3"}),
    )
    .unwrap();
    assert_eq!(a.agent, Some(Agent::Codex));
    assert_eq!(SpawnArgs::parse(&a.to_params()).unwrap(), a, "round trip");
    let req = a.resolve(&c, &runs, &terminals).unwrap();
    assert_eq!(
        req.target,
        SpawnTarget::NewWorktree {
            repo_id: REPO_ID.into(),
            name: "x".into(),
            base_branch: None
        }
    );
    assert_eq!(req.model.as_deref(), Some("o3"));

    let a = parse(json!({"mode": "worker", "run_id": "run_7c25cdcf46e0",
                         "worktree": "hack-77-admin-speed", "prompt": "spec"}))
    .unwrap();
    let req = a.resolve(&c, &runs, &terminals).unwrap();
    let SpawnTarget::Worker {
        coordinator,
        placement,
        path,
        ..
    } = req.target
    else {
        panic!()
    };
    assert_eq!(coordinator, "term_df9f48c9-c8e8-4ceb-afca-932028245fb1");
    assert_eq!(
        placement,
        WorkerPlacement::Worktree {
            worktree_id: WT_ID.into()
        }
    );
    assert_eq!(path.as_deref(), Some(WT_PATH));

    let t = terminals
        .iter()
        .find(|t| t.worktree_id.is_some())
        .expect("a terminal with a worktree");
    let a = parse(json!({"mode": "worker", "run_id": "run_7c25cdcf46e0",
                         "terminal": t.handle, "prompt": "spec"}))
    .unwrap();
    let req = a.resolve(&c, &runs, &terminals).unwrap();
    assert!(matches!(
        req.target,
        SpawnTarget::Worker { placement: WorkerPlacement::Terminal { ref handle, .. }, .. } if handle == &t.handle
    ));

    let a = parse(json!({"mode": "worker", "run_id": "run_nope", "worktree": "x", "prompt": "s"}))
        .unwrap();
    assert_eq!(
        a.resolve(&c, &runs, &terminals).unwrap_err(),
        "no run \"run_nope\""
    );
    let a =
        parse(json!({"mode": "new_worktree", "repo": "nope", "name": "x", "prompt": "s"})).unwrap();
    assert_eq!(
        a.resolve(&c, &runs, &terminals).unwrap_err(),
        "no Orca repo \"nope\""
    );
}

#[test]
fn control_spawn_method_parses_into_a_command() {
    use crate::control::commands::{ControlCommand, SPAWN_REPLY_TIMEOUT};
    let parsed = ControlCommand::parse(
        "spawn",
        &json!({"mode": "worktree", "worktree": "shop/main", "prompt": "hi"}),
    )
    .unwrap()
    .unwrap();
    let ControlCommand::Spawn(args) = &parsed else {
        panic!("{parsed:?}")
    };
    assert_eq!(args.worktree.as_deref(), Some("shop/main"));
    assert_eq!(parsed.reply_timeout(), SPAWN_REPLY_TIMEOUT);
    assert!(
        crate::control::server::ACTION_METHODS.contains(&"spawn"),
        "ping lists it"
    );
    let err = ControlCommand::parse("spawn", &json!({"mode": "worktree", "prompt": "hi"}))
        .unwrap()
        .unwrap_err();
    assert!(
        err.message.contains("needs \"worktree\""),
        "{}",
        err.message
    );
}

// ---------------------------------------------------------------------------
// Selecting the new node

fn snapshot() -> (ClanSnapshot, String) {
    let data = ClanData {
        terminals: terminals(),
        ..ClanData::default()
    };
    let snapshot = ClanSnapshot::build(&data, 0);
    let handle = snapshot
        .nodes
        .iter()
        .find(|n| n.live && n.terminal_handle.is_some())
        .and_then(|n| n.terminal_handle.clone())
        .unwrap();
    (snapshot, handle)
}

#[test]
fn pending_select_waits_for_the_node_then_expires() {
    let (snap, handle) = snapshot();
    let id = node_for_handle(&snap, &handle).unwrap();
    assert_eq!(
        snap.node(&id).unwrap().terminal_handle.as_deref(),
        Some(handle.as_str())
    );

    let mut pending = Some(PendingSelect::new(handle.clone(), 1_000));
    assert_eq!(take_ready(&mut pending, &snap, 1_000), Some(id));
    assert!(pending.is_none());

    let empty = ClanSnapshot::default();
    let mut pending = Some(PendingSelect::new("term_new", 1_000));
    assert_eq!(take_ready(&mut pending, &empty, 2_000), None);
    assert!(pending.is_some(), "still waiting");
    assert_eq!(
        take_ready(&mut pending, &empty, 1_000 + PENDING_SELECT_MS + 1),
        None
    );
    assert!(pending.is_none(), "gave up");
}

#[test]
fn a_spawn_selects_its_node_only_with_focus_new() {
    let off = SpawnSettings::default();
    assert!(!off.focus_new, "off by default");
    assert_eq!(off.pending_select("term_new", 1_000), None);

    let on = SpawnSettings {
        focus_new: true,
        ..Default::default()
    };
    assert_eq!(
        on.pending_select("term_new", 1_000),
        Some(PendingSelect::new("term_new", 1_000))
    );
}

// ---------------------------------------------------------------------------
// Taken names, startup shells

const NEW_WT_ID: &str =
    "f2c8fcb1-8fa7-4763-8986-a597cba57cdd::/Users/k/orca/workspaces/storefront/spawn-test";
const NEW_AGENT: &str = "term_7d1e4c2a-9b3f-4e8d-a6c5-0f1e2d3c4b5a";

fn working_agent() -> LiveAgent {
    LiveAgent {
        node: "term:term_busy".into(),
        state: "working".into(),
        worktree_path: Some(WT_PATH.into()),
    }
}

#[test]
fn a_taken_worktree_name_or_branch_is_a_conflict() {
    let catalog = catalog();
    // By display name, by `<repo>` directory and by branch; only in the same repo.
    let taken = name_conflict(&catalog, REPO_ID, "hack-77-admin-speed", &[]).unwrap();
    assert_eq!(taken.worktree.as_ref().unwrap().path, WT_PATH);
    assert!(name_conflict(&catalog, "other-repo", "hack-77-admin-speed", &[]).is_none());
    assert!(name_conflict(&catalog, REPO_ID, "fresh-name", &[]).is_none());
    // Orca prefixes branches (`karl/name`); a bare or prefixed branch both count.
    let branches = vec!["main".to_string(), "karl/fresh-name".to_string()];
    let branch = name_conflict(&catalog, REPO_ID, " fresh name ", &branches).unwrap();
    assert!(branch.worktree.is_none());
    assert_eq!(branch.branch.as_deref(), Some("karl/fresh-name"));
    assert!(name_conflict(&catalog, REPO_ID, "name", &branches).is_none());

    let text = taken.message(&[working_agent()]);
    assert!(text.contains(WT_PATH), "{text}");
    assert!(text.contains("term:term_busy (working)"), "{text}");
    assert!(text.contains("send_to_agent"), "{text}");
    assert!(text.contains("allow_suffix=true"), "{text}");
    assert!(taken.message(&[]).contains("no live agent in it"));
    let text = branch.message(&[]);
    assert!(
        text.starts_with("branch karl/fresh-name already exists"),
        "{text}"
    );
}

fn taken_name_job(allow_suffix: bool) -> Job {
    Job::Args {
        args: SpawnArgs {
            mode: ModeName::NewWorktree,
            repo: Some("storefront".into()),
            name: Some("hack-77-admin-speed".into()),
            prompt: PROMPT.into(),
            allow_suffix,
            ..SpawnArgs::default()
        },
        runs: vec![],
        terminals: vec![],
        agents: vec![working_agent()],
    }
}

#[test]
fn api_spawn_into_a_taken_name_fails_before_creating_anything() {
    let mut fake = Fake {
        catalog: catalog(),
        ..Fake::default()
    };
    let mut events = Vec::new();
    run_job(1, taken_name_job(false), &mut fake, &mut |e| events.push(e));
    let [SpawnEvent::Done { result: Err(f), .. }] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(f.step, None);
    assert!(
        f.message.contains("term:term_busy (working)"),
        "{}",
        f.message
    );
    assert!(fake.calls.is_empty(), "{:?}", fake.calls);

    // A worker's new worktree is checked too; a branch alone is enough.
    let mut fake = Fake {
        catalog: catalog(),
        branches: vec!["karl/flaky-checkout".into()],
        ..Fake::default()
    };
    let job = Job::Args {
        args: SpawnArgs {
            mode: ModeName::Worker,
            run_id: Some("run_7c25cdcf46e0".into()),
            repo: Some("storefront".into()),
            name: Some("flaky-checkout".into()),
            prompt: PROMPT.into(),
            ..SpawnArgs::default()
        },
        runs: runs(),
        terminals: vec![],
        agents: vec![],
    };
    let mut events = Vec::new();
    run_job(2, job, &mut fake, &mut |e| events.push(e));
    assert!(
        matches!(&events[..], [SpawnEvent::Done { result: Err(f), .. }] if f.message.contains("branch karl/flaky-checkout")),
        "{events:?}"
    );

    // allow_suffix leaves the name to Orca.
    let mut fake = Fake {
        catalog: catalog(),
        ..Fake::default()
    }
    .reply(
        "worktree create",
        Err(api_error(orca_fixture!("error_consumer_fenced.json"))),
    );
    let mut events = Vec::new();
    run_job(3, taken_name_job(true), &mut fake, &mut |e| events.push(e));
    assert!(matches!(&events[0], SpawnEvent::Planned { .. }));
    assert_eq!(fake.calls.len(), 1);
}

#[test]
fn allow_suffix_parses_and_round_trips() {
    let params = json!({
        "mode": "new_worktree", "repo": "r", "name": "n", "prompt": "go", "allow_suffix": true,
    });
    let args = SpawnArgs::parse(&params).unwrap();
    assert!(args.allow_suffix);
    assert_eq!(SpawnArgs::parse(&args.to_params()).unwrap(), args);
    let plain =
        SpawnArgs::parse(&json!({"mode": "new_worktree", "repo": "r", "name": "n"})).unwrap();
    assert!(!plain.allow_suffix);
    assert!(plain.to_params().get("allow_suffix").is_none());
    assert!(
        SpawnArgs::parse(&json!({"mode": "new", "repo": "r", "name": "n", "allow_suffix": "yes"}))
            .is_err()
    );
}

#[test]
fn new_worktree_run_closes_the_startup_shell_but_not_agents_or_setup() {
    let plan = build_plan(&request(new_worktree())).unwrap();
    let mut fake = Fake::default()
        .reply(
            "worktree create",
            Ok(result(orca_fixture!("worktree_create_agent.json"))),
        )
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .reply("terminal close", Ok(json!({ "close": {} })))
        .reply("terminal close", Ok(json!({ "close": {} })))
        .screens(vec![screen!("spawn_claude_started_synthetic.txt")]);
    fake.shells = vec![verified_shell("term_shell"), verified_shell("term_split")];
    let (result, progress) = run(&plan, &mut fake);
    assert!(result.unwrap().verified);
    // Always close just the pane, including when other panes share its tab.
    assert_eq!(
        fake.calls[3..],
        [
            args(&["terminal", "close", "--terminal=term_shell"]),
            args(&["terminal", "close", "--terminal=term_split"]),
        ]
    );
    assert!(matches!(
        progress.last(),
        Some(Progress::Step { index: 5, status: StepStatus::Done(Some(n)) }) if n == "closed term_shell, term_split"
    ));
}

#[test]
fn a_failed_shell_close_only_warns() {
    let plan = build_plan(&request(new_worktree())).unwrap();
    let mut fake = Fake::default()
        .reply(
            "worktree create",
            Ok(result(orca_fixture!("worktree_create_agent.json"))),
        )
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .reply(
            "terminal close",
            Err(api_error(orca_fixture!("error_terminal_handle_stale.json"))),
        )
        .screens(vec![screen!("spawn_claude_started_synthetic.txt")]);
    fake.shells = vec![verified_shell("term_shell")];
    let outcome = run(&plan, &mut fake).0.unwrap();
    assert!(
        outcome
            .notes
            .iter()
            .any(|n| n.starts_with("could not close the startup shell (term_shell:")),
        "{:?}",
        outcome.notes
    );
}

#[test]
fn existing_worktree_plans_leave_other_terminals_alone() {
    let plan = build_plan(&request(existing())).unwrap();
    assert!(!plan.steps.contains(&Step::CloseStartupShell));
    let plan = build_plan(&request(worker(WorkerPlacement::Worktree {
        worktree_id: WT_ID.into(),
    })))
    .unwrap();
    assert!(!plan.steps.contains(&Step::CloseStartupShell));
}

#[test]
fn interrupted_spawns_are_recorded_shown_and_pruned() {
    use super::interrupted::{
        GONE_GRACE_MS, InterruptedSpawn, MAX_AGE_MS, current, load, record, section,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("interrupted.json");
    let args = json!({"mode": "new_worktree", "repo": "stronghold", "name": "agent-notify-tool", "prompt": "Add a notify tool\nmore"});
    let result = json!({"node": "term:term_a", "handle": "term_a", "worktree_path": "/wt/agent-notify-tool"});
    let now = 10 * MAX_AGE_MS;
    let entry = InterruptedSpawn::new("cancelled", now, &args, &result);
    assert_eq!(entry.prompt, "Add a notify tool");
    record(&path, entry.clone()).unwrap();
    let gone = InterruptedSpawn {
        node: Some("term:term_gone".into()),
        handle: Some("term_gone".into()),
        at_ms: now - GONE_GRACE_MS - 1,
        ..entry.clone()
    };
    record(&path, gone).unwrap();
    let old = InterruptedSpawn {
        at_ms: now - MAX_AGE_MS,
        ..entry.clone()
    };
    record(&path, old).unwrap();
    assert_eq!(
        load(&path, now).len(),
        2,
        "the expired record is not loaded"
    );

    // Matched by terminal handle as well as node id; the gone agent's record is dropped.
    let agents = vec![(
        "dispatch:r:d".to_string(),
        Some("term_a".to_string()),
        "working".to_string(),
    )];
    let shown = current(&path, &agents, now + 60_000);
    assert_eq!(shown, vec![(entry, Some("working".into()))]);
    assert_eq!(load(&path, now).len(), 1);
    let text = section(&shown, now + 60_000);
    assert!(text.starts_with("Interrupted spawns (1)"), "{text}");
    assert!(text.contains("send_to_agent"), "{text}");
    assert!(
        text.contains("- `term:term_a` in /wt/agent-notify-tool (cancelled 1 min ago, now working): \"Add a notify tool\""),
        "{text}"
    );
    assert_eq!(section(&[], now), "");
    assert!(load(&dir.path().join("missing.json"), now).is_empty());
}

#[test]
fn envoy_identity_is_observed_before_readiness_and_survives_save_failure() {
    let plan = build_plan(&request(existing())).unwrap();
    let mut fake = Fake::default().reply(
        "terminal create",
        Ok(result(orca_fixture!("terminal_create.json"))),
    );
    let mut recorded = None;
    let failure = exec::run_plan_observed(&plan, &mut fake, &mut |_| {}, &mut |context| {
        recorded.clone_from(&context.handle);
        Err("disk full".into())
    })
    .unwrap_err();
    assert!(recorded.is_some());
    assert_eq!(failure.context.handle, recorded);
    assert_eq!(
        fake.calls.len(),
        1,
        "no readiness or prompt submission before persistence"
    );
    assert!(fake.sent.is_empty());
}

#[test]
fn envoy_verification_never_accepts_bypass_permissions() {
    let mut plan = build_plan(&request(existing())).unwrap();
    for step in &mut plan.steps {
        if let Step::Verify { allow_bypass, .. } = step {
            *allow_bypass = false;
        }
    }
    let mut fake = Fake::default()
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        )
        .reply(
            "terminal wait",
            Ok(result(orca_fixture!("terminal_wait_idle.json"))),
        )
        .screens(vec![screen!("spawn_claude_bypass_modal_synthetic.txt")]);
    let (result, _) = run(&plan, &mut fake);
    assert!(
        result
            .unwrap_err()
            .message
            .contains("refused the Bypass Permissions")
    );
    assert!(fake.sent.is_empty());
}

#[test]
fn envoy_preflight_refuses_a_live_home_agent_without_a_saved_identity() {
    let catalog = Catalog {
        repos: vec![crate::orca::spawn::Repo {
            id: "repo".into(),
            path: "/repo/stronghold".into(),
            ..Default::default()
        }],
        worktrees: vec![crate::orca::spawn::Worktree {
            id: "home".into(),
            repo_id: Some("repo".into()),
            path: "/worktrees/envoy-home".into(),
            ..Default::default()
        }],
    };
    for terminal in [
        json!({"handle":"existing", "worktreeId":"home", "agentIdentity":"claude", "title":"Renamed"}),
        json!({"handle":"existing", "worktreePath":"/worktrees/envoy-home", "agentIdentity":"codex"}),
        json!({"handle":"existing", "worktreeId":"home", "preview":"❯ Try a prompt"}),
    ] {
        let mut fake = Fake {
            catalog: catalog.clone(),
            ..Default::default()
        }
        .reply("terminal list", Ok(json!({"terminals":[terminal]})));
        let error = crate::envoy::session::prepare(&mut fake, &Default::default()).unwrap_err();
        assert!(error.contains("already in envoy-home (existing)"));
        assert_eq!(fake.calls.len(), 1);
    }
    let mut fake = Fake {
        catalog,
        ..Default::default()
    }
    .reply(
        "terminal list",
        Ok(json!({"terminals":[
            {"handle":"shell", "worktreeId":"home", "preview":"envoy-home %"},
            {"handle":"other", "worktreeId":"elsewhere", "agentIdentity":"claude"}
        ]})),
    );
    assert!(crate::envoy::session::prepare(&mut fake, &Default::default()).is_ok());
    fake.replies.push_back((
        "terminal list",
        Ok(json!({"terminals":[], "truncated":true})),
    ));
    assert!(
        crate::envoy::session::prepare(&mut fake, &Default::default())
            .unwrap_err()
            .contains("incomplete")
    );
    fake.replies.push_back((
        "terminal list",
        Err(OrcaError::Api(crate::orca::ApiError {
            code: "unavailable".into(),
            message: "not running".into(),
            data: Value::Null,
        })),
    ));
    assert!(
        crate::envoy::session::prepare(&mut fake, &Default::default())
            .unwrap_err()
            .contains("Cannot check")
    );
}

// ---------------------------------------------------------------------------
// The dwarves' default model and effort (Settings → `dwarves`)

#[test]
fn dwarves_default_fills_a_claude_dwarf_without_a_model() {
    let dwarves = DwarfSettings {
        model: Some(" fable ".into()),
        effort: Some("high".into()),
        ..Default::default()
    };
    let fill = |agent, model: Option<&str>, effort: Option<&str>| {
        let (mut m, mut e) = (model.map(str::to_owned), effort.map(str::to_owned));
        dwarves.fill(agent, &mut m, &mut e);
        (m, e)
    };
    assert_eq!(
        fill(Agent::Claude, None, None),
        (Some("fable".into()), Some("high".into()))
    );
    // An explicit model wins, and the saved effort belongs to the saved model.
    assert_eq!(
        fill(Agent::Claude, Some("opus"), None),
        (Some("opus".into()), None)
    );
    assert_eq!(
        fill(Agent::Claude, Some("opus"), Some("low")),
        (Some("opus".into()), Some("low".into()))
    );
    // The setting is for Claude dwarves; Codex keeps its own default.
    assert_eq!(fill(Agent::Codex, None, None), (None, None));
    // Nothing saved: nothing filled.
    let (mut m, mut e) = (None, None);
    DwarfSettings::default().fill(Agent::Claude, &mut m, &mut e);
    assert_eq!((m, e), (None, None));

    assert_eq!(dwarves.describe(), "fable (effort high)");
    assert_eq!(
        DwarfSettings {
            model: Some("opus".into()),
            effort: None,
            ..Default::default()
        }
        .describe(),
        "opus"
    );
    assert_eq!(DwarfSettings::default().describe(), "CLI default");
    assert!(dwarves.normalized().validate().is_ok());
    assert!(
        DwarfSettings {
            model: None,
            effort: Some("turbo".into()),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
}

#[test]
fn effort_reaches_claude_launches_and_worker_start() {
    let mut req = request(existing());
    req.model = Some("fable".into());
    req.effort = Some(" high ".into());
    let plan = build_plan(&req).unwrap();
    assert_eq!(plan.request.effort.as_deref(), Some("high"));
    let Step::CreateTerminal { command, .. } = &plan.steps[0] else {
        panic!()
    };
    assert_eq!(
        command,
        &format!(
            "claude --dangerously-skip-permissions {} --model fable --effort high '{PROMPT}'",
            style(Agent::Claude)
        )
    );

    // A worker: Orca takes --effort only with --model.
    let mut worker_req = request(worker(WorkerPlacement::Worktree {
        worktree_id: WT_ID.into(),
    }));
    worker_req.model = Some("fable".into());
    worker_req.effort = Some("high".into());
    let plan = build_plan(&worker_req).unwrap();
    let ctx = SpawnContext {
        task_id: Some("t".into()),
        ..SpawnContext::default()
    };
    let start = plan.steps[1].orca_args(&ctx).unwrap().unwrap();
    let claude = style(Agent::Claude);
    assert!(
        start.iter().any(|a| a.contains(&format!(
            "claude --dangerously-skip-permissions {claude} --model fable --effort high"
        ))),
        "{start:?}"
    );
    worker_req.model = None;
    let plan = build_plan(&worker_req).unwrap();
    let start = plan.steps[1].orca_args(&ctx).unwrap().unwrap();
    assert!(
        start.iter().any(|a| a.contains(&format!(
            "claude --dangerously-skip-permissions {claude} --effort high"
        ))),
        "{start:?}"
    );
    assert_eq!(plan.request.effort.as_deref(), Some("high"));

    // Codex uses a TOML config override, never Claude's --effort.
    req.agent = Agent::Codex;
    let plan = build_plan(&req).unwrap();
    assert_eq!(plan.request.effort.as_deref(), Some("high"));
    let Step::CreateTerminal { command, .. } = &plan.steps[0] else {
        panic!()
    };
    assert!(!command.contains("--effort"), "{command}");
    assert!(
        command.contains("model_reasoning_effort=\"high\""),
        "{command}"
    );

    req.agent = Agent::Claude;
    req.effort = Some("turbo".into());
    let err = build_plan(&req).unwrap_err().0;
    assert!(err.contains("effort must be one of"), "{err}");

    assert_eq!(
        launch_command(Agent::Claude, Some("fable"), Some("max"), "go"),
        format!("claude --dangerously-skip-permissions {claude} --model fable --effort max go")
    );
}

#[test]
fn api_args_carry_effort() {
    let a = SpawnArgs::parse(
        &json!({"mode": "worktree", "worktree": WT_PATH, "prompt": "go",
                                     "model": "fable", "effort": "high"}),
    )
    .unwrap();
    assert_eq!(a.effort.as_deref(), Some("high"));
    assert_eq!(SpawnArgs::parse(&a.to_params()).unwrap(), a, "round trip");
    let req = a.resolve(&catalog(), &runs(), &terminals()).unwrap();
    assert_eq!(req.effort.as_deref(), Some("high"));
    let outcome = SpawnOutcome {
        context: SpawnContext::default(),
        verified: true,
        notes: vec![],
        model: Some("fable".into()),
        effort: Some("high".into()),
    };
    let json = super::resolve::outcome_json(&outcome);
    assert_eq!(json["model"], "fable");
    assert_eq!(json["effort"], "high");
}

#[test]
fn linear_issue_plans_link_before_launch_except_new_supervised_workers() {
    let issue = "https://linear.app/example/issue/ENG-123/title";
    for target in [
        existing(),
        new_worktree(),
        worker(WorkerPlacement::Worktree {
            worktree_id: WT_ID.into(),
        }),
        worker(WorkerPlacement::Terminal {
            worktree_id: WT_ID.into(),
            handle: "term_w".into(),
        }),
    ] {
        let mut req = request(target);
        req.linear_issue = Some(issue.into());
        let plan = build_plan(&req).unwrap();
        let first = plan.steps[0].orca_args(&plan.initial).unwrap().unwrap();
        assert!(
            first.contains(&format!("--linear-issue={issue}")),
            "{first:?}"
        );
        assert_eq!(
            &first[..2],
            if matches!(req.target, SpawnTarget::NewWorktree { .. }) {
                ["worktree", "create"]
            } else {
                ["worktree", "set"]
            }
        );
    }
    let mut req = request(worker(WorkerPlacement::NewWorktree {
        repo_id: REPO_ID.into(),
        name: "linked-worker".into(),
    }));
    let plain = build_plan(&req).unwrap();
    req.linear_issue = Some("ENG-123".into());
    let linked = build_plan(&req).unwrap();
    assert!(matches!(linked.steps[0], Step::CreateTask { .. }));
    assert!(
        matches!(&linked.steps[1], Step::CreateWorktree(w) if w.linear_issue.as_deref() == Some("ENG-123"))
    );
    assert!(matches!(linked.steps[6], Step::StartWorker(_)));
    let Step::CreateTask { spec, .. } = &linked.steps[0] else {
        unreachable!()
    };
    assert!(spec.contains("orca linear issue ENG-123 --full --json"));
    assert!(!plain.display_lines().join("\n").contains("--linear-issue"));
}

#[test]
fn linear_link_failure_blocks_existing_launch_and_preserves_started_worker_context() {
    let mut req = request(existing());
    req.linear_issue = Some("ENG-123".into());
    let plan = build_plan(&req).unwrap();
    let mut fake = Fake::default().reply(
        "worktree set",
        Err(api_error(orca_fixture!("error_invalid_argument.json"))),
    );
    assert!(run(&plan, &mut fake).0.is_err());
    assert_eq!(fake.calls.len(), 1);

    req.target = worker(WorkerPlacement::NewWorktree {
        repo_id: REPO_ID.into(),
        name: "linked-worker".into(),
    });
    let plan = build_plan(&req).unwrap();
    let mut fake = Fake::default()
        .reply(
            "orchestration task-create",
            Ok(result(orca_fixture!("task_create.json"))),
        )
        .reply(
            "worktree create",
            Err(api_error(orca_fixture!("error_invalid_argument.json"))),
        );
    let failure = run(&plan, &mut fake).0.unwrap_err();
    assert!(failure.context.handle.is_none());
    assert!(failure.context.task_id.is_some());
    assert!(failure.context.dispatch_id.is_none());
    assert!(failure.message.starts_with("Create worktree:"));
}

#[test]
fn linear_issue_round_trips_api_args_and_blank_does_not_clear_a_link() {
    let args = SpawnArgs::parse(&json!({"mode": "worktree", "worktree": WT_ID, "prompt": "go", "linear_issue": " ENG-123 "})).unwrap();
    assert_eq!(args.to_params()["linear_issue"], "ENG-123");
    let mut req = request(existing());
    for issue in [None, Some("  ".into())] {
        req.linear_issue = issue;
        assert!(
            !build_plan(&req)
                .unwrap()
                .display_lines()
                .join("\n")
                .contains("--linear-issue")
        );
    }
    req.linear_issue = Some("null".into());
    assert!(build_plan(&req).is_err());
}

#[test]
fn spawn_params_keep_omitted_agent_distinct_from_explicit_claude() {
    let omitted =
        SpawnArgs::parse(&json!({"mode":"worktree", "worktree":"test", "coordinator":true}))
            .unwrap();
    assert_eq!(omitted.agent, None);
    assert!(omitted.coordinator);
    assert!(omitted.to_params().get("agent").is_none());
    assert_eq!(SpawnArgs::parse(&omitted.to_params()).unwrap(), omitted);
    let explicit =
        SpawnArgs::parse(&json!({"mode":"worktree", "worktree":"test", "agent":"claude"})).unwrap();
    assert_eq!(explicit.agent, Some(Agent::Claude));
    assert_eq!(explicit.to_params()["agent"], "claude");
    assert!(SpawnArgs::parse(&json!({"mode":"worker", "run_id":"run1", "worktree":"test", "prompt":"hi", "coordinator":true})).is_err());
}

#[test]
fn codex_reasoning_reaches_new_worktrees_and_workers() {
    let mut req = request(existing());
    req.agent = Agent::Codex;
    req.model = Some("gpt-6.1-sol".into());
    req.effort = Some("ultra".into());
    let plan = build_plan(&req).unwrap();
    let Step::CreateTerminal { command, .. } = &plan.steps[0] else {
        panic!()
    };
    assert_eq!(
        command,
        &format!(
            "codex --no-daemon {CODEX_NEVER_ASK} --model gpt-6.1-sol -c 'model_reasoning_effort=\"ultra\"' {} '{PROMPT}'",
            style(Agent::Codex)
        )
    );
    let expected_command = command.clone();
    req.target = new_worktree();
    let new_plan = build_plan(&req).unwrap();
    assert!(new_plan.steps.iter().any(
        |step| matches!(step, Step::CreateTerminal { command, .. } if command == &expected_command)
    ));
    req.target = worker(WorkerPlacement::Worktree {
        worktree_id: WT_ID.into(),
    });
    let plan = build_plan(&req).unwrap();
    let ctx = SpawnContext {
        task_id: Some("task".into()),
        ..Default::default()
    };
    let args = plan.steps[1].orca_args(&ctx).unwrap().unwrap();
    assert!(args.iter().any(|a| a.contains("--no-daemon")
        && a.contains("--model gpt-6.1-sol")
        && a.contains("model_reasoning_effort=\"ultra\"")));
}

#[test]
fn codex_defaults_round_trip_without_changing_legacy_claude_settings() {
    let legacy = serde_json::json!({"model":"opus", "effort":"high"});
    let mut settings: DwarfSettings = serde_json::from_value(legacy).unwrap();
    assert_eq!(settings.codex, Default::default());
    settings.codex.model = Some("private/custom:v2".into());
    settings.codex.effort = Some("ultra".into());
    let decoded: DwarfSettings =
        serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    assert_eq!(decoded, settings);
    for (agent, expected) in [(Agent::Claude, "opus"), (Agent::Codex, "private/custom:v2")] {
        let (mut model, mut effort) = (None, None);
        decoded.fill(agent, &mut model, &mut effort);
        assert_eq!(model.as_deref(), Some(expected));
    }
    let (mut model, mut effort) = (Some("explicit-model".into()), None);
    decoded.fill(Agent::Codex, &mut model, &mut effort);
    assert_eq!(model.as_deref(), Some("explicit-model"));
    assert_eq!(effort, None);
}

fn verified_shell(handle: &str) -> crate::shells::Shell {
    crate::shells::Shell {
        handle: handle.into(),
        worktree: NEW_WT_ID.into(),
        title: None,
        pty_id: format!("pty-{handle}"),
        incarnation_id: "i".into(),
        shell_pid: 42,
        tty: "ttys001".into(),
    }
}

#[test]
fn codex_launch_resume_and_fork_always_use_an_in_process_server() {
    for resume in [None, Some(false), Some(true)] {
        let resume = resume.map(|fork| Resume {
            session: "session-1".into(),
            fork,
        });
        for prompt in ["", "go", "--enable daemon_auto_start"] {
            let command = launch_command_resuming(
                Agent::Codex,
                Some("gpt-6.1-sol"),
                Some("high"),
                prompt,
                resume.as_ref(),
            );
            let rest = command.strip_prefix("codex ").unwrap();
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", &format!("printf '%s\\0' {rest}")])
                .output()
                .unwrap();
            assert!(output.status.success());
            let stdout = String::from_utf8(output.stdout).unwrap();
            let args: Vec<_> = stdout.split_terminator('\0').collect();
            assert_eq!(
                args.iter().filter(|a| **a == "--no-daemon").count(),
                1,
                "{args:?}"
            );
            let flag = args.iter().position(|a| *a == "--no-daemon").unwrap();
            assert!(
                args.iter()
                    .position(|a| *a == "--")
                    .is_none_or(|end| flag < end)
            );
            if let Some(resume) = &resume {
                assert_eq!(
                    &args[..2],
                    &[if resume.fork { "fork" } else { "resume" }, "session-1"]
                );
            }
        }
    }
}

#[test]
fn agent_exit_leaves_the_launch_shell_usable() {
    for command in [
        "/bin/sh -c 'exit 0'",
        "/bin/sh -c 'exit 1'",
        "/bin/sh -c 'kill -INT $$'",
    ] {
        let mut fake = Fake {
            probe_ack_after: Some(1),
            shells: vec![verified_shell("new-shell")],
            ..Default::default()
        };
        super::exec::shell_handshake(&mut fake, "new-shell", command).unwrap();
        let launch = fake.sent.last().unwrap().1.text.as_deref().unwrap();
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("{launch}\nprintf 'SHELL_STILL_USABLE\\n'")])
            .output()
            .unwrap();
        assert!(output.status.success(), "{launch}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "SHELL_STILL_USABLE\n",
            "{launch}"
        );
    }
}

#[test]
fn shell_readiness_survives_oh_my_zsh_and_a_consumed_probe_without_relaunching() {
    let mut fake = Fake {
        probe_ack_after: Some(2),
        shells: vec![verified_shell("new-shell")],
        ..Default::default()
    };
    fake.last_screen = vec!["[oh-my-zsh] Would you like to update? [Y/n]".into()];
    super::exec::shell_handshake(
        &mut fake,
        "new-shell",
        "claude --dangerously-skip-permissions --model opus go",
    )
    .unwrap();
    assert_eq!(fake.sent[0].1.text.as_deref(), Some("n"));
    assert_eq!(fake.probes, 2);
    let launches: Vec<_> = fake
        .sent
        .iter()
        .filter(|(_, i)| {
            i.text
                .as_deref()
                .is_some_and(|s| s.starts_with("env DISABLE_AUTO_UPDATE="))
        })
        .collect();
    assert_eq!(launches.len(), 1);
    assert!(launches[0].1.text.as_deref().unwrap().contains(
        "DISABLE_UPDATE_PROMPT=true claude --dangerously-skip-permissions --model opus go"
    ));
}

#[test]
fn missing_shell_readiness_never_sends_an_agent_command() {
    let mut fake = Fake {
        probe_ack_after: Some(99),
        shells: vec![verified_shell("new-shell")],
        ..Default::default()
    };
    assert!(super::exec::shell_handshake(&mut fake, "new-shell", "claude go").is_err());
    assert_eq!(fake.probes, 3);
    assert!(
        fake.sent
            .iter()
            .all(|(_, i)| !i.text.as_deref().unwrap_or_default().contains("claude"))
    );
}

#[test]
fn failed_launch_closes_its_verified_shell_and_keeps_unverified_terminals() {
    for bare in [false, true] {
        let handle = "term_9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d";
        let mut fake = Fake {
            launch_error: Some("startup failed".into()),
            shells: if bare {
                vec![verified_shell(handle)]
            } else {
                vec![]
            },
            ..Default::default()
        }
        .reply(
            "terminal create",
            Ok(result(orca_fixture!("terminal_create.json"))),
        );
        if bare {
            fake = fake.reply("terminal close", Ok(json!({"close":{"ptyKilled":true}})));
        }
        let failure = run(&build_plan(&request(existing())).unwrap(), &mut fake)
            .0
            .unwrap_err();
        assert_eq!(failure.context.handle.is_none(), bare);
        assert_eq!(
            fake.calls.iter().filter(|c| c[1] == "close").count(),
            usize::from(bare)
        );
    }
}

// ---------------------------------------------------------------------------
// Summoned ghosts

#[test]
fn chat_style_reaches_both_clis_intact_through_the_shell() {
    for agent in Agent::ALL {
        let command = launch_command(agent, None, None, "go");
        let rest = command.strip_prefix(agent.as_str()).unwrap();
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("printf '%s\\0'{rest}"))
            .output()
            .unwrap();
        let argv: Vec<String> = String::from_utf8(out.stdout)
            .unwrap()
            .split_terminator('\0')
            .map(str::to_owned)
            .collect();
        assert_eq!(argv.last().map(String::as_str), Some("go"), "{argv:?}");
        let value = match agent {
            Agent::Claude => {
                let at = argv.iter().position(|a| a == "--append-system-prompt");
                argv[at.unwrap() + 1].clone()
            }
            Agent::Codex => {
                let at = argv
                    .iter()
                    .position(|a| a.starts_with("developer_instructions="));
                assert_eq!(argv[at.unwrap() - 1], "-c");
                let table: toml::Table = toml::from_str(&argv[at.unwrap()]).unwrap();
                table["developer_instructions"].as_str().unwrap().to_owned()
            }
        };
        assert_eq!(value, CHAT_STYLE);
    }
}

#[test]
fn a_summon_launch_forks_the_earlier_session() {
    let resume = Resume {
        fork: true,
        session: "abc-1".into(),
    };
    assert_eq!(
        launch_command_resuming(
            Agent::Claude,
            Some("opus"),
            None,
            "Summoned now",
            Some(&resume)
        ),
        format!(
            "claude --dangerously-skip-permissions --resume abc-1 --fork-session {} --model opus \
             'Summoned now'",
            style(Agent::Claude)
        )
    );
    assert_eq!(
        launch_command_resuming(Agent::Codex, None, None, "go", Some(&resume)),
        format!(
            "codex fork abc-1 --no-daemon {CODEX_NEVER_ASK} {} go",
            style(Agent::Codex)
        )
    );
    assert_eq!(
        launch_command_resuming(Agent::Claude, None, None, "go", None),
        launch_command(Agent::Claude, None, None, "go")
    );
    let worker = SpawnRequest {
        resume: Some(resume),
        prompt: "go".into(),
        ..request(SpawnTarget::Worker {
            run_id: "run_1".into(),
            coordinator: "term_c".into(),
            placement: crate::orca::spawn::WorkerPlacement::Worktree {
                worktree_id: "w".into(),
            },
            title: None,
            path: None,
        })
    };
    assert!(build_plan(&worker).is_err(), "a worker can't resume");
}

#[test]
fn codex_is_told_to_use_the_current_directory_only_when_it_resumes() {
    // The option strings and explanation lines are Codex 0.162.1's; the title is a guess.
    let chooser: Vec<String> = [
        "Choose working directory to fork this session",
        "Session = latest cwd recorded in the forked session",
        "Current = your current working directory",
        "› 1. Use session directory (/old/wt)",
        "  2. Use current directory (/new/wt)",
        "  3. Always use session directory",
        "  4. Always use current directory",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(cwd_choice(&chooser), Some(2));
    let expect = Expect::Prompt("Summoned at 10:00:00 on 2026-11-16 from the graveyard".into());
    let mut resuming = Verifier::new(Agent::Codex, &expect);
    resuming.resumes = true;
    assert_eq!(
        resuming.next(&chooser),
        VerifyStep::Send(
            TerminalInput::key(Key::Digit(2)),
            "use the current directory"
        )
    );

    // Only the options, quoted in an agent's output: not the question.
    assert_eq!(cwd_choice(&chooser[3..]), None);
    // The agent is working: whatever it printed isn't a question to answer.
    let mut working = chooser.clone();
    working.push("• Working (3s • esc to interrupt)".into());
    assert_eq!(cwd_choice(&working), None);
    // A normal spawn never answers it, even when its output quotes the whole question.
    let mut fresh = Verifier::new(Agent::Codex, &expect);
    assert!(!matches!(fresh.next(&chooser), VerifyStep::Send(..)));
}

#[test]
fn an_earlier_summonings_echo_is_not_the_prompt() {
    let expect = Expect::Prompt("Summoned at 10:00:00 on 2026-11-16 from the graveyard".into());
    let resumed: Vec<String> = [
        "❯ Summoned at 09:00:00 on 2026-11-10 from the graveyard: You are Sir Testwell",
        "⏺ Back at it.",
        "❯ ",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_ne!(
        classify_screen(&resumed, Agent::Claude, &expect),
        ScreenVerdict::Started,
        "an earlier summoning's prompt is not this one"
    );
}

#[test]
fn a_risen_node_takes_its_recorded_label() {
    let (mut snap, handle) = snapshot();
    let mut risen = crate::risen::fixture(&handle);
    risen.label = "Sir Testwell".into();
    snap.mark_risen([&risen]);
    let id = node_for_handle(&snap, &handle).unwrap();
    assert_eq!(snap.node(&id).unwrap().label, "Sir Testwell");
}

#[test]
fn a_summon_launches_nothing_while_someone_works_in_its_worktree_or_that_cant_be_told() {
    let mut plan = build_plan(&request(existing())).unwrap();
    plan.steps.insert(
        0,
        Step::CheckFree {
            path: WT_PATH.into(),
        },
    );
    let busy = json!({"terminals": [{"handle": "term_busy", "worktreePath": WT_PATH}]});
    let mut fake = Fake::default()
        .reply("terminal list", Ok(busy))
        .reply("orchestration worker-list", Ok(json!({"workers": []})));
    let (result, _) = run(&plan, &mut fake);
    let failure = result.unwrap_err().to_string();
    assert!(failure.contains("term_busy started working"), "{failure}");
    assert!(
        fake.calls
            .iter()
            .all(|c| c[0] != "terminal" || c[1] != "create")
    );

    let truncated = json!({"terminals": [], "truncated": true});
    let mut fake = Fake::default()
        .reply("terminal list", Ok(truncated))
        .reply("orchestration worker-list", Ok(json!({"workers": []})));
    let (result, _) = run(&plan, &mut fake);
    let failure = result.unwrap_err().to_string();
    assert!(failure.contains("can't tell"), "{failure}");
    assert!(
        fake.calls
            .iter()
            .all(|c| c[0] != "terminal" || c[1] != "create")
    );
}
