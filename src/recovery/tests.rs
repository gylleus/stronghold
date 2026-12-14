use super::*;
use crate::{
    graveyard::{
        Agent, Cause, DeathCertificate, Sources,
        queue::{Entry, Queue},
    },
    model::{NodeKind, NodeState},
    orca::{Terminal, Worker},
    spawn,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    time::{Duration, Instant},
};

pub(super) fn row(path: &str) -> Row {
    Row {
        dwarf: DeathCertificate {
            node_id: "term:old".into(),
            handle: Some("old".into()),
            label: "Sir Synthetic".into(),
            name: None,
            kind: Some(NodeKind::Worker),
            agent: Agent::Claude,
            repo: Some("synthetic".into()),
            worktree: Some(path.into()),
            orca_worktree_id: Some("wt".into()),
            branch: Some("feature".into()),
            head: None,
            run_id: Some("run-test".into()),
            task_id: Some("task-test".into()),
            dispatch_id: Some("dispatch-test".into()),
            pane_key: Some("tab:leaf".into()),
            session_ids: vec!["session-test".into()],
            cause: Cause::Unknown,
            finish: None,
            last_status: None,
            archive: None,
            previous_ghost: None,
            note: None,
            died_at_ms: 0,
        },
        runtime_id: "runtime-old".into(),
        first_seen_ms: 10,
        last_seen_ms: 20,
        identity: Some(Identity {
            id: "session-test".into(),
            path: None,
            cwd: Some(path.into()),
            source: IdentitySource::Hook,
        }),
        identity_problem: None,
        incarnation: None,
        pty: None,
        model: Some("haiku".into()),
        effort: None,
        parked: false,
        state: NodeState::Working,
        lost_in_runtime: None,
        restart_at_ms: None,
    }
}
fn fallen(row: Row) -> Fallen {
    Fallen {
        id: row.id(),
        row,
        restart_id: "runtime-new".into(),
        at_ms: 30,
        cause: Restart::Reboot,
        status: Status::Pending,
        attempts: 0,
        raised_as: None,
        error: None,
        held_since: None,
        held_reason: None,
        settled_at_ms: None,
    }
}
fn census() -> live::Census {
    live::Census {
        fresh: true,
        runtime: "runtime-new".into(),
        runtime_started_ms: Some(i64::MAX),
        now: 40,
        boot_ms: Some(30),
        ..Default::default()
    }
}
fn state(r: Row) -> store::State {
    store::State {
        roster: BTreeMap::from([(r.handle().into(), r)]),
        ..Default::default()
    }
}
fn terminal(handle: &str, path: &str) -> Terminal {
    Terminal {
        handle: handle.into(),
        worktree_path: Some(path.into()),
        connected: true,
        execution_host_id: Some("local".into()),
        ..Default::default()
    }
}

#[test]
fn detection_requires_fresh_changed_runtime_and_missing_identity() {
    let r = row("/synthetic");
    for c in [
        live::Census {
            fresh: false,
            ..census()
        },
        live::Census {
            runtime: r.runtime_id.clone(),
            ..census()
        },
        live::Census {
            terminals: vec![terminal("old", r.path())],
            ..census()
        },
        live::Census {
            identities: BTreeMap::from([(
                "elsewhere".into(),
                live::Evidence {
                    identity: r.identity.clone(),
                    problem: None,
                },
            )]),
            ..census()
        },
    ] {
        let mut s = state(r.clone());
        live::detect(&mut s, &c, &[]);
        assert!(s.fallen.values().all(|f| f.held_since.is_some()));
    }
    let mut s = state(r.clone());
    live::detect(&mut s, &census(), &[]);
    let f = &s.fallen[&r.id()];
    assert_eq!(f.cause, Restart::Reboot);
    assert!(s.roster.is_empty());
    let mut s = state(r);
    live::detect(
        &mut s,
        &live::Census {
            boot_ms: Some(5),
            ..census()
        },
        &[],
    );
    assert_eq!(
        s.fallen.values().next().unwrap().cause,
        Restart::OrcaRestart
    );
}
#[test]
fn intentional_close_and_exited_agent_never_fall() {
    let r = row("/synthetic");
    let mut cert = r.dwarf.clone();
    cert.cause = Cause::Closed;
    cert.died_at_ms = 25;
    let mut s = state(r.clone());
    live::detect(&mut s, &census(), &[Entry::new(cert, 25)]);
    assert!(s.roster.is_empty() && s.fallen.is_empty());
    let mut t = terminal("old", r.path());
    t.agent_process = crate::orca::processes::AgentProcess::Absent;
    let mut s = state(r.clone());
    live::detect(
        &mut s,
        &live::Census {
            runtime: r.runtime_id,
            terminals: vec![t],
            ..census()
        },
        &[],
    );
    assert!(s.roster.is_empty());
}
#[test]
fn retained_pty_and_ambiguous_codex_veto_falling() {
    let r = row("/synthetic");
    let mut t = terminal("new-orphan", r.path());
    t.orphaned = true;
    t.recorded_pane_key = r.dwarf.pane_key.clone();
    let mut c = census();
    c.terminals.push(t);
    c.identities.insert(
        "new-orphan".into(),
        live::Evidence {
            identity: r.identity.clone(),
            problem: None,
        },
    );
    let mut s = state(r.clone());
    live::detect(&mut s, &c, &[]);
    assert!(s.fallen.values().all(|f| f.held_since.is_some()));
    c.identities.clear();
    let mut s = state(r);
    live::detect(&mut s, &c, &[]);
    assert_eq!(s.fallen.len(), 1);
    assert!(s.fallen.values().all(|f| f.held_since.is_some()));
}
#[test]
fn ambiguous_guesses_preserve_known_id_and_conflicts_block() {
    let known = row("/synthetic").identity.unwrap();
    assert_eq!(
        live::merge_identity(Some(&known), live::Evidence::default()).identity,
        Some(known.clone())
    );
    let newer = Identity {
        id: "new".into(),
        source: IdentitySource::Locator,
        ..known.clone()
    };
    let conflict = live::merge_identity(
        Some(&known),
        live::Evidence {
            identity: Some(newer.clone()),
            problem: None,
        },
    );
    assert!(conflict.problem.is_some());
    assert_eq!(conflict.identity, Some(known.clone()));
    let exact = Identity {
        source: IdentitySource::Hook,
        ..newer
    };
    let updated = live::merge_identity(
        Some(&known),
        live::Evidence {
            identity: Some(exact.clone()),
            problem: None,
        },
    );
    assert_eq!(updated.identity, Some(exact));
}

struct Fixture {
    dir: tempfile::TempDir,
    sources: Sources,
    f: Fallen,
    worktree: crate::orca::spawn::Worktree,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let wt = dir.path().join("wt");
        fs::create_dir(&wt).unwrap();
        let path = wt.to_str().unwrap();
        let mut r = row(path);
        let transcript = dir.path().join("session-test.jsonl");
        fs::write(&transcript,format!("{}\n",json!({"type":"assistant","sessionId":"session-test","cwd":path,"message":{"model":"haiku","content":[]}}))).unwrap();
        r.identity.as_mut().unwrap().path = Some(transcript.to_str().unwrap().into());
        r.last_seen_ms = live::transcript_modified(&r).unwrap();
        let f = fallen(r);
        let sources = Sources {
            data_dir: dir.path().join("data"),
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
        };
        fs::create_dir(&sources.data_dir).unwrap();
        let worktree = crate::orca::spawn::Worktree {
            id: "wt".into(),
            path: path.into(),
            branch: Some("refs/heads/feature".into()),
            ..Default::default()
        };
        Self {
            dir,
            sources,
            f,
            worktree,
        }
    }
    fn plan(&self) -> plan::Plan {
        plan::build(
            vec![self.f.clone()],
            &census(),
            std::slice::from_ref(&self.worktree),
            false,
            plan::BUILTIN,
        )
    }
    fn save(&self) {
        let mut s = store::Store::new(&self.sources.data_dir).lock().unwrap();
        s.state.fallen.insert(self.f.id.clone(), self.f.clone());
        s.save().unwrap();
    }
}
#[test]
fn each_plan_step_and_wake_digest() {
    let mut f = Fixture::new();
    assert!(matches!(f.plan().rows[0].step, plan::Step::Free));
    let original = f.plan();
    let changed = plan::build(
        vec![f.f.clone()],
        &census(),
        std::slice::from_ref(&f.worktree),
        false,
        &format!("{}\nA new wake detail.", plan::BUILTIN),
    );
    assert_ne!(original.plan_digest, changed.plan_digest);
    let mut c = census();
    let mut t = terminal("busy", f.f.row.path());
    t.agent_identity = Some(crate::orca::AgentIdentity::Claude);
    c.terminals.push(t);
    let busy = plan::build(
        vec![f.f.clone()],
        &c,
        std::slice::from_ref(&f.worktree),
        false,
        plan::BUILTIN,
    );
    assert!(matches!(busy.rows[0].step, plan::Step::Busy { .. }));
    assert_ne!(original.plan_digest, busy.plan_digest);
    f.f.row.identity.as_mut().unwrap().path = Some("/missing/synthetic".into());
    assert_eq!(f.plan().rows[0].step, plan::Step::SessionMissing);
    f.f.row.dwarf.worktree = Some("/missing/synthetic".into());
    assert_eq!(f.plan().rows[0].step, plan::Step::WorktreeMissing);
}
#[test]
fn wake_kinds_idle_and_same_session_commands() {
    let mut f = Fixture::new();
    assert!(f.plan().rows[0].prompt.contains("send nothing"));
    let launch = f.plan().rows[0].launch.clone().unwrap();
    assert!(launch.contains("--resume session-test"));
    assert!(!launch.contains("--fork-session"));
    f.f.row.dwarf.kind = Some(NodeKind::Coordinator);
    assert!(f.plan().rows[0].prompt.contains("run-use --id run-test"));
    f.f.row.parked = true;
    assert!(f.plan().rows[0].prompt.contains("parked again"));
    f.f.row.state = NodeState::Idle;
    let p = f.plan();
    assert!(p.rows[0].prompt.is_empty());
    assert!(!p.rows[0].launch.as_ref().unwrap().contains("Stronghold:"));
    let command = spawn::launch_command_resuming(
        spawn::Agent::Codex,
        Some("gpt-6"),
        Some("low"),
        "",
        Some(&spawn::Resume {
            session: "00000000-0000-0000-0000-000000000001".into(),
            fork: false,
        }),
    );
    assert!(command.contains("resume 00000000-0000-0000-0000-000000000001"));
    assert!(!command.contains("fork"));
    assert!(command.contains("--no-daemon"));
}
#[test]
fn owned_bare_pane_and_old_dispatch_are_the_only_occupancy_exceptions() {
    let r = row("/synthetic");
    let mut c = census();
    let mut own = terminal("restored", r.path());
    own.recorded_pane_key = r.dwarf.pane_key.clone();
    own.orphaned = true;
    c.terminals.push(own);
    c.bare.insert("restored".into());
    c.workers.push(serde_json::from_value::<Worker>(json!({"dispatchId":"dispatch-test","agentTerminalHandle":"old","resource":{"worktreeId":"repo::/synthetic"}})).unwrap());
    assert!(c.available(&r, None).unwrap().is_empty());
    c.bare.clear();
    assert!(c.available(&r, None).is_err());
    c.bare.insert("restored".into());
    c.terminals[0].recorded_pane_key = Some("other:leaf".into());
    assert!(!c.available(&r, None).unwrap().is_empty());
}
#[test]
fn stale_digest_refuses_before_any_attempt_and_deadline_leaves_not_started() {
    let f = Fixture::new();
    f.save();
    let p = f.plan();
    let mut args = plan::Args {
        ids: vec![f.f.id.clone()],
        all: false,
        dry_run: false,
        retry: false,
        plan_digest: Some("stale".into()),
    };
    let launch = |_: api::Launch, _| -> Result<serde_json::Value, crate::control::ControlError> {
        panic!("must not launch")
    };
    let refused = api::execute(
        &f.sources,
        &args,
        Instant::now() + Duration::from_secs(195),
        &|| Ok(p.clone()),
        &launch,
        &|_| {},
    )
    .unwrap();
    assert!(matches!(
        refused,
        api::RaiseReply::Refused {
            reason: api::Refusal::PlanChanged,
            plan: Some(_)
        }
    ));
    assert_eq!(
        store::Store::new(&f.sources.data_dir)
            .lock()
            .unwrap()
            .state
            .fallen[&f.f.id]
            .status,
        Status::Pending
    );
    args.plan_digest = Some(p.plan_digest.clone());
    let result = api::execute(
        &f.sources,
        &args,
        Instant::now(),
        &|| Ok(p.clone()),
        &launch,
        &|_| {},
    )
    .unwrap();
    assert_eq!(result.json()["results"][0]["status"], "not_started");
}
#[test]
fn batch_order_partial_failure_no_repeat_and_recorded_handle() {
    let f = Fixture::new();
    let mut rows = Vec::new();
    for (n, kind) in [
        ("other", NodeKind::Terminal),
        ("coordinator", NodeKind::Coordinator),
        ("worker", NodeKind::Worker),
    ] {
        let mut r = f.f.clone();
        r.id = n.into();
        r.row.dwarf.kind = Some(kind);
        rows.push(r);
    }
    let mut s = store::Store::new(&f.sources.data_dir).lock().unwrap();
    for r in &rows {
        s.state.fallen.insert(r.id.clone(), r.clone());
    }
    s.save().unwrap();
    drop(s);
    let p = plan::build(
        rows,
        &census(),
        std::slice::from_ref(&f.worktree),
        false,
        plan::BUILTIN,
    );
    let args = plan::Args {
        ids: vec!["worker".into(), "coordinator".into(), "other".into()],
        all: false,
        dry_run: false,
        retry: false,
        plan_digest: Some(p.plan_digest.clone()),
    };
    let seen = std::cell::RefCell::new(Vec::new());
    let launch = |l: api::Launch, _| {
        let id = l.guard.item.fallen.id.clone();
        seen.borrow_mut().push(id.clone());
        assert!(matches!(l.plan.steps[0], spawn::Step::CheckRecoveryFree(_)));
        if id == "worker" {
            return Err(crate::control::ControlError::failed("synthetic failure"));
        }
        l.guard.record(&format!("new-{id}"), false).unwrap();
        l.guard.record(&format!("new-{id}"), true).unwrap();
        Ok(json!({"handle":format!("new-{id}")}))
    };
    let out = api::execute(
        &f.sources,
        &args,
        Instant::now() + Duration::from_secs(195),
        &|| Ok(p.clone()),
        &launch,
        &|_| {},
    )
    .unwrap();
    assert_eq!(*seen.borrow(), vec!["worker", "coordinator", "other"]);
    assert_eq!(out.json()["results"][0]["status"], "attempted");
    assert_eq!(out.json()["results"][1]["raised_as"], "new-coordinator");
    let repeated = api::execute(
        &f.sources,
        &args,
        Instant::now() + Duration::from_secs(195),
        &|| Ok(p.clone()),
        &launch,
        &|_| {},
    )
    .unwrap();
    assert!(
        repeated.json()["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["error"].as_str().unwrap().contains("row changed"))
    );
    assert_eq!(seen.borrow().len(), 3);
}
#[test]
fn lock_excludes_other_calls_and_attempt_is_durable() {
    let f = Fixture::new();
    f.save();
    let _lock = crate::graveyard::store::try_summon_lock(&f.sources.data_dir, "recovery-batch")
        .unwrap()
        .unwrap();
    assert!(
        crate::graveyard::store::try_summon_lock(&f.sources.data_dir, "recovery-batch")
            .unwrap()
            .is_none()
    );
    let mut attempted = f.f.clone();
    attempted.status = Status::Attempted;
    let p = plan::build(
        vec![attempted.clone()],
        &census(),
        std::slice::from_ref(&f.worktree),
        false,
        plan::BUILTIN,
    );
    assert!(!p.rows[0].step.ready());
    let retry = plan::build(
        vec![attempted.clone()],
        &census(),
        std::slice::from_ref(&f.worktree),
        true,
        plan::BUILTIN,
    );
    assert_eq!(retry.rows[0].step, plan::Step::Retry);
    attempted.raised_as = Some("existing".into());
    let mut c = census();
    c.terminals.push(terminal("existing", "/different"));
    assert!(
        !plan::build(
            vec![attempted],
            &c,
            std::slice::from_ref(&f.worktree),
            true,
            plan::BUILTIN
        )
        .rows[0]
            .step
            .ready()
    );
}
#[test]
fn dismissal_is_idempotent_and_retires_old_identity_only() {
    let f = Fixture::new();
    f.save();
    let ids = vec![f.f.id.clone()];
    let mut s = store::Store::new(&f.sources.data_dir).lock().unwrap();
    s.dismiss(&ids, 40).unwrap();
    s.dismiss(&ids, 50).unwrap();
    drop(s);
    let entries = Queue::in_dir(&f.sources.data_dir).latest().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].cert.cause, Cause::Restart);
    let holds = store::Holds::load(&f.sources.data_dir);
    assert!(holds.retired(&f.f.row.dwarf));
    let mut new = f.f.row.dwarf.clone();
    new.node_id = "term:new".into();
    new.pane_key = Some("new:leaf".into());
    assert!(!holds.retired(&new));
}
#[test]
fn pending_roster_and_corrupt_state_hold_burial() {
    let f = Fixture::new();
    let mut s = store::Store::new(&f.sources.data_dir).lock().unwrap();
    s.state.roster.insert("old".into(), f.f.row.clone());
    s.save().unwrap();
    drop(s);
    assert!(store::Holds::load(&f.sources.data_dir).holds(&f.f.row.dwarf));
    fs::write(f.sources.data_dir.join("fallen.json"), b"{broken").unwrap();
    assert!(store::Holds::load(&f.sources.data_dir).all);
}
#[test]
fn codex_wrong_cwd_and_envoy_are_blocked() {
    let mut f = Fixture::new();
    f.f.row.dwarf.kind = Some(NodeKind::Envoy);
    assert!(
        matches!(&f.plan().rows[0].step,plan::Step::Blocked{reason} if reason.contains("myr-yukl.12"))
    );
    f.f.row.dwarf.kind = Some(NodeKind::Terminal);
    f.f.row.dwarf.agent = Agent::Codex;
    let id = "00000000-0000-0000-0000-000000000001";
    let path = f.dir.path().join("codex.jsonl");
    let cwd = f.worktree.path.clone() + "/sub";
    fs::create_dir(&cwd).unwrap();
    fs::write(
        &path,
        format!(
            "{}\n",
            json!({"type":"session_meta","payload":{"id":id,"cwd":cwd}})
        ),
    )
    .unwrap();
    f.f.row.identity = Some(Identity {
        id: id.into(),
        path: Some(path.to_str().unwrap().into()),
        cwd: Some(cwd),
        source: IdentitySource::Sleeping,
    });
    assert!(matches!(&f.plan().rows[0].step,plan::Step::Blocked{reason} if reason.contains("cwd")));
}
#[test]
fn arguments_require_digest_and_explicit_retry_ids() {
    for v in [
        json!({}),
        json!({"all":true,"ids":["x"]}),
        json!({"all":true,"dry_run":false}),
        json!({"all":true,"retry":true}),
        json!({"ids":["x","x"]}),
    ] {
        assert!(
            serde_json::from_value::<plan::Args>(v)
                .unwrap()
                .validate()
                .is_err()
        );
    }
    assert!(
        serde_json::from_value::<plan::Args>(json!({"ids":["x"],"retry":true}))
            .unwrap()
            .validate()
            .is_ok()
    );
}

#[test]
fn seven_day_expiry_holds_live_sessions_and_launches() {
    let f = Fixture::new();
    let mut state = store::State::default();
    state.fallen.insert(f.f.id.clone(), f.f.clone());
    let mut c = census();
    c.now = f.f.at_ms + WEEK_MS - 1;
    assert!(tracker::expired(&state, &c).is_empty());
    c.now += 1;
    assert_eq!(tracker::expired(&state, &c), vec![f.f.id.clone()]);
    c.identities.insert(
        "resumed".into(),
        live::Evidence {
            identity: f.f.row.identity.clone(),
            problem: None,
        },
    );
    assert!(tracker::expired(&state, &c).is_empty());
    c.identities.clear();
    let saved = state.fallen.get_mut(&f.f.id).unwrap();
    saved.status = Status::Attempted;
    saved.raised_as = Some("starting".into());
    c.terminals.push(terminal("starting", "/other"));
    assert!(tracker::expired(&state, &c).is_empty());
}
#[test]
fn settled_old_rows_do_not_vanish_and_new_closes_are_not_held() {
    use crate::graveyard::reconcile::{self, Inputs, Seen};
    for status in [Status::Dismissed, Status::Raised] {
        let mut f = Fixture::new();
        f.f.status = status;
        f.save();
        let graveyard = crate::graveyard::Graveyard::open(f.dir.path().join("graves")).unwrap();
        let mut seen = reconcile::State {
            since_ms: 0,
            ..Default::default()
        };
        seen.seen.insert(
            f.f.row.dwarf.node_id.clone(),
            Seen {
                cert: f.f.row.dwarf.clone(),
                first_seen_ms: 10,
                last_seen_ms: 20,
                missing: 1,
            },
        );
        let input = Inputs {
            fresh: true,
            ..Default::default()
        };
        let out = reconcile::reconcile(&mut seen, &input, &[], &graveyard, &f.sources, true, 50);
        assert!(out.is_empty());
        assert!(seen.seen.is_empty());
        let mut new = f.f.row.dwarf.clone();
        new.node_id = "term:new".into();
        new.handle = Some("new".into());
        new.pane_key = Some("new:pane".into());
        new.cause = Cause::Closed;
        new.died_at_ms = 60;
        assert!(!store::Holds::load(&f.sources.data_dir).holds(&new));
        Queue::in_dir(&f.sources.data_dir)
            .push(vec![Entry::new(new.clone(), 60)])
            .unwrap();
        seen.seen.insert(
            new.node_id.clone(),
            Seen {
                cert: new,
                first_seen_ms: 40,
                last_seen_ms: 50,
                missing: 1,
            },
        );
        let entries = Queue::in_dir(&f.sources.data_dir).latest().unwrap();
        let out = reconcile::reconcile(
            &mut seen, &input, &entries, &graveyard, &f.sources, true, 80,
        );
        assert!(out.is_empty());
        assert!(seen.seen.is_empty());
        assert_eq!(entries.len(), 1);
    }
}

#[test]
fn predecessor_guess_cannot_pin_an_identity_before_the_new_session_writes() {
    let mut predecessor = row("/synthetic").identity.unwrap();
    predecessor.source = IdentitySource::Locator;
    let unknown = live::choose_identity(None, None, Some((predecessor.clone(), 10)), None, 20);
    assert!(unknown.identity.is_none());
    assert!(unknown.problem.is_some());
    let accepted = live::choose_identity(None, None, Some((predecessor.clone(), 21)), None, 20);
    assert_eq!(accepted.identity, Some(predecessor.clone()));
    let exact = Identity {
        id: "brand-new".into(),
        path: None,
        source: IdentitySource::Hook,
        ..predecessor.clone()
    };
    let hooked =
        live::choose_identity(None, Some(exact.clone()), Some((predecessor, 25)), None, 20);
    assert_eq!(hooked.identity, Some(exact));
}

#[test]
fn uncertain_identity_vetoes_only_related_processes() {
    let r = row("/synthetic/work");
    let mut c = census();
    let mut t = terminal("unresolved", "/elsewhere");
    t.agent_identity = Some(crate::orca::AgentIdentity::Claude);
    c.terminals.push(t);
    assert!(c.uncertainty(&r).is_some(), "unsampled same agent");
    c.processes.insert(
        "unresolved".into(),
        processes::Tree {
            sampled: true,
            commands: vec!["claude".into()],
            cwds: vec!["/elsewhere".into()],
        },
    );
    assert!(c.uncertainty(&r).is_none(), "unrelated sampled agent");
    let mut s = state(r.clone());
    live::detect(&mut s, &c, &[]);
    assert_eq!(s.fallen.len(), 1);
    c.processes
        .get_mut("unresolved")
        .unwrap()
        .commands
        .push("claude --resume session-test".into());
    assert!(c.uncertainty(&r).is_some(), "argv names the exact session");
    c.processes.get_mut("unresolved").unwrap().commands.clear();
    c.processes.get_mut("unresolved").unwrap().cwds = vec!["/synthetic/work/subdir".into()];
    assert!(c.uncertainty(&r).is_some(), "descendant cwd");
    c.processes.get_mut("unresolved").unwrap().cwds = vec!["/synthetic/work-other".into()];
    assert!(
        c.uncertainty(&r).is_none(),
        "path prefix is not a directory boundary"
    );
    c.terminals[0].worktree_path = Some(r.path().into());
    assert!(c.uncertainty(&r).is_some(), "same worktree");
    c.terminals[0].worktree_path = Some("/elsewhere".into());
    c.processes.clear();
    c.terminals[0].agent_identity = Some(crate::orca::AgentIdentity::Codex);
    assert!(c.uncertainty(&r).is_none(), "unsampled other agent");
}

#[test]
fn transcript_writes_use_restart_boundary_not_last_roster_poll() {
    let fixture = Fixture::new();
    let modified = live::transcript_modified(&fixture.f.row).unwrap();
    for reboot in [false, true] {
        let mut row = fixture.f.row.clone();
        row.last_seen_ms = modified - 10;
        let mut c = census();
        c.boot_ms = if reboot { Some(modified + 1) } else { Some(1) };
        c.runtime_started_ms = Some(modified + 1);
        assert!(c.uncertainty(&row).is_none(), "last-second pre-crash write");
        let mut s = state(row.clone());
        live::detect(&mut s, &c, &[]);
        assert_eq!(s.fallen.len(), 1);
        if reboot {
            c.boot_ms = Some(modified - 1);
        }
        c.runtime_started_ms = Some(modified - 1);
        assert!(c.uncertainty(&row).unwrap().contains("transcript"));
        assert!(c.available(&row, None).is_err());
        let mut s = state(row.clone());
        live::detect(&mut s, &c, &[]);
        assert!(s.fallen.values().all(|f| f.held_since.is_some()));
        assert_eq!(s.fallen.len(), 1);
        c.boot_ms = None;
        c.runtime_started_ms = None;
        assert!(c.uncertainty(&row).unwrap().contains("restart time"));
    }
}

#[test]
fn envoy_dismissal_does_not_bury_and_reused_panes_are_not_retired() {
    let mut fixture = Fixture::new();
    fixture.f.row.dwarf.kind = Some(NodeKind::Envoy);
    fixture.save();
    store::Store::new(&fixture.sources.data_dir)
        .lock()
        .unwrap()
        .dismiss(&[fixture.f.id.clone()], 100)
        .unwrap();
    assert!(
        Queue::in_dir(&fixture.sources.data_dir)
            .latest()
            .unwrap()
            .is_empty()
    );
    let holds = store::Holds::load(&fixture.sources.data_dir);
    let mut later = fixture.f.row.dwarf.clone();
    later.node_id = "term:new".into();
    later.handle = Some("new".into());
    assert!(!holds.retired(&later));
    later.handle = None;
    later.died_at_ms = fixture.f.row.last_seen_ms + 1;
    assert!(!holds.retired(&later));
    later.died_at_ms = fixture.f.row.last_seen_ms;
    assert!(holds.retired(&later));
    later.session_ids = vec!["different-session".into()];
    assert!(!holds.retired(&later));
}

#[test]
fn metadata_tail_can_begin_inside_a_unicode_character() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let first =
        json!({"type":"session_meta","payload":{"id":"full-session-id","cwd":"/synthetic"}})
            .to_string();
    let ending = format!(
        "\n{}\n",
        json!({"type":"turn_context","payload":{"model":"synthetic-model","effort":"high"}})
    );
    let padding = "é".repeat(200_000);
    fs::write(&path, format!("{first}\n{padding}{ending}")).unwrap();
    let m = tracker::metadata(&path, Agent::Codex).unwrap();
    assert_eq!(m.id.as_deref(), Some("full-session-id"));
    assert_eq!(m.model.as_deref(), Some("synthetic-model"));
}

#[test]
fn stale_hook_without_a_running_process_keeps_the_roster() {
    let r = row("/synthetic");
    let mut c = census();
    c.terminals.push(terminal("restored", "/synthetic"));
    c.identities.insert(
        "restored".into(),
        live::Evidence {
            identity: r.identity.clone(),
            problem: None,
        },
    );
    let mut s = state(r.clone());
    live::detect(&mut s, &c, &[]);
    assert_eq!(s.fallen.len(), 1);
    assert!(s.fallen.values().all(|f| f.held_since.is_some()));
    assert!(c.uncertainty(&r).is_some());
    c.terminals[0].agent_process = crate::orca::processes::AgentProcess::Running {
        agent: crate::orca::AgentIdentity::Claude,
        foreground: true,
    };
    live::detect(&mut s, &c, &[]);
    assert!(s.roster.is_empty());
}

#[test]
fn live_roster_keeps_aging_burials_and_raised_identity_survives_an_idle_resume() {
    let mut fixture = Fixture::new();
    let mut s = store::Store::new(&fixture.sources.data_dir).lock().unwrap();
    s.state.roster.insert("old".into(), fixture.f.row.clone());
    s.save().unwrap();
    drop(s);
    let mut cert = fixture.f.row.dwarf.clone();
    cert.cause = Cause::Aging;
    assert!(!store::Holds::load(&fixture.sources.data_dir).holds(&cert));
    fixture.save();
    assert!(store::Holds::load(&fixture.sources.data_dir).holds(&cert));
    fixture.f.status = Status::Raised;
    fixture.f.raised_as = Some("resumed".into());
    let mut known = BTreeMap::new();
    let mut t = terminal("resumed", fixture.f.row.path());
    t.pty_id = Some("new-pty".into());
    t.incarnation_id = Some("new-incarnation".into());
    live::seed_raised(
        &mut known,
        &BTreeMap::from([(fixture.f.id.clone(), fixture.f.clone())]),
        &[t],
        "new",
        500,
    );
    assert_eq!(known["resumed"].session(), fixture.f.row.session());
    assert_eq!(known["resumed"].pty.as_deref(), Some("new-pty"));
}

#[test]
fn held_rows_are_durable_releasable_and_expire_without_restart_burial() {
    for explicit in [true, false] {
        let fixture = Fixture::new();
        let mut c = census();
        c.runtime_started_ms = None;
        c.boot_ms = None;
        let mut s = state(fixture.f.row.clone());
        live::detect(&mut s, &c, &[]);
        assert!(s.roster.is_empty());
        assert_eq!(s.fallen[&fixture.f.id].held_since, Some(c.now));
        let mut locked = store::Store::new(&fixture.sources.data_dir).lock().unwrap();
        locked.state = s;
        locked.save().unwrap();
        drop(locked);
        let mut locked = store::Store::new(&fixture.sources.data_dir).lock().unwrap();
        if explicit {
            locked
                .dismiss(std::slice::from_ref(&fixture.f.id), c.now + 1)
                .unwrap();
        } else {
            locked.maintain(c.now + WEEK_MS).unwrap();
        }
        assert_eq!(locked.state.fallen[&fixture.f.id].status, Status::Released);
        assert!(
            Queue::in_dir(&fixture.sources.data_dir)
                .latest()
                .unwrap()
                .is_empty()
        );
        drop(locked);
        assert!(!store::Holds::load(&fixture.sources.data_dir).holds(&fixture.f.row.dwarf));
        let mut locked = store::Store::new(&fixture.sources.data_dir).lock().unwrap();
        locked
            .maintain(c.now + WEEK_MS + 30 * 24 * 60 * 60 * 1000)
            .unwrap();
        assert!(locked.state.fallen.is_empty());
    }
}

#[test]
fn restart_boundary_stays_with_the_original_loss_across_later_restarts() {
    let fixture = Fixture::new();
    let modified = live::transcript_modified(&fixture.f.row).unwrap();
    let mut c = census();
    c.boot_ms = None;
    c.runtime_started_ms = Some(modified - 1);
    let mut s = state(fixture.f.row.clone());
    live::detect(&mut s, &c, &[]);
    let first = s.fallen[&fixture.f.id].row.clone();
    c.runtime = "third-runtime".into();
    c.runtime_started_ms = Some(modified + 1000);
    assert_eq!(c.restart_boundary(&first), Some(modified - 1));
    assert!(c.uncertainty(&first).unwrap().contains("transcript"));
    live::detect(&mut s, &c, &[]);
    assert!(s.fallen[&fixture.f.id].held_since.is_some());
}

#[test]
fn external_processes_and_automatic_orca_wakes_veto_recovery() {
    let mut fixture = Fixture::new();
    let mut c = census();
    c.user_processes.push(processes::UserProcess {
        pid: 42,
        command: "claude --resume session-test".into(),
        cwd: Some("/elsewhere".into()),
        terminal: None,
    });
    assert!(
        c.uncertainty(&fixture.f.row)
            .unwrap()
            .contains("external process 42")
    );
    c.user_processes[0].command = "claude".into();
    c.user_processes[0].cwd = Some(fixture.dir.path().join("wt/sub"));
    assert!(c.uncertainty(&fixture.f.row).is_some());
    fixture.f.row.dwarf.worktree = None;
    assert!(c.uncertainty(&fixture.f.row).is_none());
    assert_eq!(fixture.plan().rows[0].step, plan::Step::WorktreeMissing);
    c.user_processes.clear();
    c.sleeping_wakes.insert("session-test".into(), false);
    assert!(
        c.uncertainty(&fixture.f.row)
            .unwrap()
            .contains("automatically wake")
    );
    c.sleeping_wakes.insert("session-test".into(), true);
    assert!(c.uncertainty(&fixture.f.row).is_none());
    let p = plan::build(vec![fixture.f.clone()], &c, &[], false, plan::BUILTIN);
    assert!(p.rows[0].warnings[0].contains("Don't open its old tab"));
}

#[test]
fn changed_branch_blocks_and_finished_states_receive_no_wake() {
    let mut fixture = Fixture::new();
    fixture.worktree.branch = Some("refs/heads/other".into());
    assert_eq!(
        fixture.plan().rows[0].step,
        plan::Step::Blocked {
            reason: "the worktree is now on other".into()
        }
    );
    for state in [NodeState::Idle, NodeState::Done, NodeState::Failed] {
        fixture.f.row.state = state;
        assert!(plan::wake(&fixture.f, plan::BUILTIN).is_empty());
    }
}

#[test]
fn pending_row_that_later_becomes_uncertain_gets_a_durable_release_clock() {
    let fixture = Fixture::new();
    let mut s = store::State::default();
    s.fallen.insert(fixture.f.id.clone(), fixture.f.clone());
    let mut c = census();
    c.user_processes.push(processes::UserProcess {
        pid: 42,
        command: "codex resume session-test".into(),
        cwd: None,
        terminal: None,
    });
    live::detect(&mut s, &c, &[]);
    assert_eq!(s.fallen[&fixture.f.id].held_since, Some(c.now));
    c.now += 100;
    live::detect(&mut s, &c, &[]);
    assert_eq!(s.fallen[&fixture.f.id].held_since, Some(c.now - 100));
    c.user_processes.clear();
    live::detect(&mut s, &c, &[]);
    assert!(s.fallen[&fixture.f.id].held_since.is_none());
}

#[test]
fn auxiliary_census_errors_preserve_roster_and_block_raises() {
    let fixture = Fixture::new();
    let mut s = state(fixture.f.row.clone());
    let before = s.clone();
    let mut c = census();
    c.detection_error = Some("saved Orca sessions unavailable".into());
    live::detect(&mut s, &c, &[]);
    assert_eq!(s, before);
    assert!(c.available(&fixture.f.row, None).is_err());
    assert!(
        c.fresh,
        "terminal observations remain usable for roster updates"
    );
}

#[test]
fn held_dismissal_survives_census_failure_without_a_burial() {
    let mut fixture = Fixture::new();
    fixture.f.held_since = Some(30);
    let store = store::Store::new(&fixture.sources.data_dir);
    let mut s = store.lock().unwrap();
    s.state
        .fallen
        .insert(fixture.f.id.clone(), fixture.f.clone());
    s.save().unwrap();
    drop(s);
    api::dismiss_in(
        &fixture.sources,
        std::slice::from_ref(&fixture.f.id),
        Err(anyhow::anyhow!("Orca unavailable")),
    )
    .unwrap();
    assert_eq!(
        store.lock().unwrap().state.fallen[&fixture.f.id].status,
        Status::Released
    );
    assert!(
        Queue::in_dir(&fixture.sources.data_dir)
            .latest()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn proven_live_session_settles_pending_recovery_without_removing_live_roster() {
    let fixture = Fixture::new();
    let mut s = state(fixture.f.row.clone());
    s.fallen.insert(fixture.f.id.clone(), fixture.f.clone());
    let mut c = census();
    let mut t = terminal("old", fixture.f.row.path());
    t.agent_process = crate::orca::processes::AgentProcess::Running {
        agent: crate::orca::AgentIdentity::Claude,
        foreground: true,
    };
    c.terminals.push(t);
    c.identities.insert(
        "old".into(),
        live::Evidence {
            identity: fixture.f.row.identity.clone(),
            problem: None,
        },
    );
    live::detect(&mut s, &c, &[]);
    assert_eq!(s.fallen[&fixture.f.id].status, Status::Released);
    assert!(s.roster.contains_key("old"));
}

#[test]
fn known_other_session_is_worktree_occupancy_not_a_session_veto() {
    let fixture = Fixture::new();
    let mut c = census();
    c.terminals.push(terminal("other", fixture.f.row.path()));
    let mut identity = fixture.f.row.identity.clone().unwrap();
    identity.id = "other-session".into();
    c.identities.insert(
        "other".into(),
        live::Evidence {
            identity: Some(identity),
            problem: None,
        },
    );
    c.user_processes.push(processes::UserProcess {
        pid: 42,
        command: "claude".into(),
        cwd: Some(fixture.f.row.path().into()),
        terminal: Some("other".into()),
    });
    assert!(c.uncertainty(&fixture.f.row).is_none());
    assert!(!c.available(&fixture.f.row, None).unwrap().is_empty());
    c.user_processes[0].command = "claude --resume session-test".into();
    assert!(c.uncertainty(&fixture.f.row).is_some());
}

#[test]
fn missing_saved_branch_does_not_invent_a_branch_change() {
    let mut fixture = Fixture::new();
    fixture.worktree.branch = None;
    assert!(!plan::worktree_registered(
        &fixture.f.row,
        std::slice::from_ref(&fixture.worktree)
    ));
    fixture.f.row.dwarf.branch = None;
    assert!(plan::worktree_registered(
        &fixture.f.row,
        std::slice::from_ref(&fixture.worktree)
    ));
    fixture.worktree.branch = Some("main".into());
    assert!(plan::worktree_registered(
        &fixture.f.row,
        std::slice::from_ref(&fixture.worktree)
    ));
}

#[test]
fn auxiliary_failures_do_not_prevent_recording_a_new_live_dwarf() {
    let fixture = Fixture::new();
    let mut c = census();
    c.detection_error = Some("user process census unavailable".into());
    let mut t = terminal("new", fixture.f.row.path());
    t.agent_identity = Some(crate::orca::AgentIdentity::Claude);
    t.agent_process = crate::orca::processes::AgentProcess::Running {
        agent: crate::orca::AgentIdentity::Claude,
        foreground: true,
    };
    c.terminals.push(t);
    c.identities.insert(
        "new".into(),
        live::Evidence {
            identity: fixture.f.row.identity.clone(),
            problem: None,
        },
    );
    let mut snapshot = crate::model::ClanSnapshot::default();
    snapshot.nodes.push(crate::model::Node {
        id: crate::model::NodeId::terminal("new"),
        kind: NodeKind::Terminal,
        label: "Synthetic".into(),
        terminal_handle: Some("new".into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: Some(crate::orca::AgentIdentity::Claude),
        worktree_path: fixture.f.row.dwarf.worktree.clone(),
        branch: Some("feature".into()),
        last_output_ms: None,
        preview: None,
        status_summary: None,
        mission: None,
        state: NodeState::Working,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    });
    let data = crate::clan::ClanData {
        runtime_id: Some(c.runtime.clone()),
        ..Default::default()
    };
    tracker::record_observation(&snapshot, &data, &fixture.sources, &c).unwrap();
    let s = store::Store::new(&fixture.sources.data_dir).lock().unwrap();
    assert_eq!(s.state.roster["new"].session(), Some("session-test"));
    assert!(s.state.fallen.is_empty());
}

#[test]
fn releasing_a_fallen_row_preserves_a_newer_runtime_roster_at_the_same_handle() {
    for newer in [false, true] {
        let mut fixture = Fixture::new();
        fixture.f.held_since = Some(30);
        let mut roster = fixture.f.row.clone();
        if newer {
            roster.runtime_id = "new-runtime".into();
        }
        let mut s = store::Store::new(&fixture.sources.data_dir).lock().unwrap();
        s.state
            .roster
            .insert(roster.handle().into(), roster.clone());
        s.state
            .fallen
            .insert(fixture.f.id.clone(), fixture.f.clone());
        s.dismiss(std::slice::from_ref(&fixture.f.id), 40).unwrap();
        assert_eq!(
            s.state.roster.get(roster.handle()),
            newer.then_some(&roster)
        );
        assert_eq!(s.state.fallen[&fixture.f.id].status, Status::Released);
    }
}

#[test]
fn persisted_banner_read_is_read_only_and_excludes_settled_rows() {
    let dir = tempfile::tempdir().unwrap();
    let absent = dir.path().join("absent");
    assert!(api::persisted_in(&absent).unwrap().is_empty());
    assert!(!absent.exists());
    let mut rows = BTreeMap::new();
    for (id, status) in [
        ("pending", Status::Pending),
        ("attempted", Status::Attempted),
        ("released", Status::Released),
        ("raised", Status::Raised),
        ("dismissed", Status::Dismissed),
    ] {
        let mut f = fallen(row("/synthetic/no-worktree"));
        f.id = id.into();
        f.status = status;
        rows.insert(id, f);
    }
    let bytes = serde_json::to_vec(&rows).unwrap();
    fs::write(dir.path().join("fallen.json"), &bytes).unwrap();
    let result = api::persisted_in(dir.path()).unwrap();
    assert_eq!(
        result.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        ["attempted", "pending"]
    );
    assert_eq!(fs::read(dir.path().join("fallen.json")).unwrap(), bytes);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    fs::write(dir.path().join("fallen.json"), b"invalid").unwrap();
    assert!(api::persisted_in(dir.path()).is_err());
}
