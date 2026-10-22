use super::*;
use crate::{
    agent_reports::Report,
    clan::ClanData,
    model::{RunSummary, TaskCounts},
    orca::Terminal,
    review::mark::Origin,
    worktrees::{GitFacts, PlanEntry, Verdict},
};
use serde_json::json;

fn fixture() -> (
    ClanSnapshot,
    Vec<Entry>,
    BTreeMap<String, TerminalState>,
    CleanupPlan,
) {
    let data = ClanData {
        terminals: vec![Terminal {
            handle: "done".into(),
            connected: true,
            worktree_path: Some("/fixture/work".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let snapshot = ClanSnapshot::build(&data, 0);
    let report = Report::new(
        &json!({"kind":"done","summary":"Landed"}),
        Origin {
            terminal_handle: Some("done".into()),
            ..Default::default()
        },
        0,
    )
    .unwrap();
    let entries = vec![Entry {
        node_id: "term:done".into(),
        handle: "done".into(),
        label: "Done".into(),
        slot: 0,
        queued_at_ms: 0,
        report: Some(report),
    }];
    let states = BTreeMap::from([("done".into(), TerminalState::Live)]);
    let cleanup = CleanupPlan {
        evaluated_at_ms: 1,
        entries: vec![PlanEntry {
            path: "/fixture/work".into(),
            wrap_up: WorkStatus {
                clean: true,
                merged: true,
                no_open_pr: true,
                ..Default::default()
            },
            verdict: Verdict {
                reasons: vec!["live terminal: done".into()],
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    };
    (snapshot, entries, states, cleanup)
}
fn facts() -> Facts {
    Facts {
        is_main: false,
        pinned: false,
        parked: false,
        exists: true,
        age_ms: None,
        terminals: vec![],
        processes: vec![],
        dispatches: vec![],
        git: Ok(GitFacts::default()),
        pr: PrLookup::None,
    }
}

#[test]
fn tells_live_closes_only_proven_dead_and_refuses_unknown() {
    let (s, e, mut states, c) = fixture();
    assert_eq!(
        plan(&e, &s, &states, &c).rows[0].step,
        Step::Tell("done".into())
    );
    states.insert("done".into(), TerminalState::Dead);
    assert_eq!(
        plan(&e, &s, &states, &c).rows[0].step,
        Step::Close("done".into())
    );
    states.insert("done".into(), TerminalState::Unknown("offline".into()));
    let p = plan(&e, &s, &states, &c);
    assert!(!p.can_run());
    assert!(p.rows[0].cleanup.is_none());
    states.insert("done".into(), TerminalState::Gone);
    assert_eq!(plan(&e, &s, &states, &c).rows[0].step, Step::None);
}

#[test]
fn protected_roles_and_coordinators_never_get_actions_or_cleanup() {
    let (mut s, e, states, c) = fixture();
    for kind in [
        NodeKind::King,
        NodeKind::Envoy,
        NodeKind::Lorekeeper,
        NodeKind::Subagent,
        NodeKind::Coordinator,
        NodeKind::Attendant,
    ] {
        s.nodes[0].kind = kind;
        let p = plan(&e, &s, &states, &c);
        assert!(!p.can_run(), "{kind:?}");
        assert!(p.rows[0].cleanup.is_none());
    }
    s.nodes[0].kind = NodeKind::Terminal;
    s.nodes[0].label = "Inspector".into();
    assert!(!plan(&e, &s, &states, &c).can_run());
    s.nodes[0].label = "Coordinator".into();
    s.nodes[0].kind = NodeKind::Coordinator;
    s.runs.push(RunSummary {
        id: "run".into(),
        objective: None,
        coordinator: Some(s.nodes[0].id.clone()),
        task_counts: Some(TaskCounts {
            blocked: 1,
            ..Default::default()
        }),
    });
    assert!(!plan(&e, &s, &states, &c).can_run());
    s.runs[0].task_counts = Some(TaskCounts {
        completed: 1,
        ..Default::default()
    });
    assert!(plan(&e, &s, &states, &c).can_run());
}

#[test]
fn dirty_unpushed_and_unknown_work_are_visible_even_on_dead_terminals() {
    let (s, e, mut states, mut c) = fixture();
    let mut f = facts();
    f.git.as_mut().unwrap().dirty.push(" M src/main.rs".into());
    c.entries[0].wrap_up = WorkStatus::from_facts(&f);
    states.insert("done".into(), TerminalState::Dead);
    let p = plan(&e, &s, &states, &c);
    assert!(p.rows[0].warnings.iter().any(|w| w.contains("Uncommitted")));
    assert!(p.rows[0].warnings.iter().any(|w| w.contains("Unpushed")));
    assert!(p.rows[0].cleanup.is_none());
    c.entries.clear();
    assert!(plan(&e, &s, &states, &c).rows[0].warnings[0].contains("unknown"));
}

#[test]
fn ready_needs_idle_done_clean_safe_work_and_fresh_evidence() {
    let (mut s, mut e, _, mut c) = fixture();
    s.nodes[0].state = NodeState::Idle;
    assert!(ready_to_wrap(&s.nodes[0], &e, &s, Some(&c), 10));
    assert!(!ready_to_wrap(&s.nodes[0], &e, &s, Some(&c), 120_001));
    s.nodes[0].state = NodeState::Working;
    assert!(!ready_to_wrap(&s.nodes[0], &e, &s, Some(&c), 10));
    s.nodes[0].state = NodeState::Idle;
    c.entries[0].wrap_up.clean = false;
    assert!(!ready_to_wrap(&s.nodes[0], &e, &s, Some(&c), 10));
    c.entries[0].wrap_up = WorkStatus {
        clean: true,
        pushed: true,
        no_open_pr: true,
        ..Default::default()
    };
    assert!(ready_to_wrap(&s.nodes[0], &e, &s, Some(&c), 10));
    c.entries[0].wrap_up.no_open_pr = false;
    assert!(!ready_to_wrap(&s.nodes[0], &e, &s, Some(&c), 10));
    e[0].report.as_mut().unwrap().kind = "question".into();
    assert!(!ready_to_wrap(&s.nodes[0], &e, &s, Some(&c), 10));
}

#[test]
fn age_boundary_and_questions_never_fold_or_bulk_ack() {
    let (_, mut e, _, _) = fixture();
    assert!(!old_done(&e[0], DAY_MS));
    assert!(old_done(&e[0], DAY_MS + 1));
    assert_eq!(age(0, 42 * 60 * 60 * 1000), "42 h");
    assert_eq!(age(100, 0), "0 min");
    for kind in ["question", "blocked"] {
        e[0].report.as_mut().unwrap().kind = kind.into();
        assert!(!old_done(&e[0], DAY_MS * 2));
    }
}

#[test]
fn scratch_files_unknown_git_and_unknown_pr_do_not_claim_safe_pushed_work() {
    let mut f = facts();
    f.git.as_mut().unwrap().on_remote = Some("origin/topic".into());
    assert!(WorkStatus::from_facts(&f).ready());
    f.pr = PrLookup::Unknown("offline".into());
    assert!(!WorkStatus::from_facts(&f).ready());
    f.pr = PrLookup::None;
    f.git.as_mut().unwrap().notes.push("notes.md".into());
    assert!(!WorkStatus::from_facts(&f).ready());
    f.git = Err("missing git".into());
    assert!(!WorkStatus::from_facts(&f).ready());
}

#[test]
fn changed_risk_report_or_terminal_invalidates_a_confirmation() {
    let (s, mut e, mut states, mut c) = fixture();
    let approved = plan(&e, &s, &states, &c);
    assert_eq!(approved, plan(&e, &s, &states, &c));
    states.insert("done".into(), TerminalState::Dead);
    assert_ne!(approved, plan(&e, &s, &states, &c));
    states.insert("done".into(), TerminalState::Live);
    c.entries[0]
        .wrap_up
        .warnings
        .push("Uncommitted work".into());
    assert_ne!(approved, plan(&e, &s, &states, &c));
    c.entries[0].wrap_up.warnings.clear();
    e[0].report.as_mut().unwrap().id = "replacement".into();
    assert_ne!(approved, plan(&e, &s, &states, &c));
    assert_ne!(approved, plan(&[], &s, &states, &c));
}
