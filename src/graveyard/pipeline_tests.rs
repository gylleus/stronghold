//! Certificates, the queue, the embalmer and the reconciler in temp dirs, with synthetic data.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::json;
use tempfile::TempDir;

use super::embalm::{self, Job, MAX_ATTEMPTS, Report, backoff_ms};
use super::queue::{Entry, Queue, State};
use super::reconcile::{self, Inputs};
use super::*;
use crate::claude::sessions::encode_project_dir;
use crate::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use crate::orca::AgentIdentity;

/// 2026-11-10 12:00 UTC.
const NOW: i64 = 1_794_312_000_000;
const MIN: i64 = 60_000;
const DAY: i64 = 24 * 60 * MIN;
const WT: &str = "/Users/test/orca/workspaces/app/feature-y";
const PANE: &str = "tab-7:leaf-7";
const SESSION: &str = "aaaaaaaa-2222-4000-8000-000000000001";

fn node(kind: NodeKind, handle: &str) -> Node {
    Node {
        id: NodeId::terminal(handle),
        kind,
        label: "feature-y".into(),
        terminal_handle: Some(handle.into()),
        live: true,
        run_id: Some("run-1".into()),
        task_id: Some("task-1".into()),
        dispatch_id: Some("ctx-1".into()),
        agent: Some(AgentIdentity::Claude),
        worktree_path: Some(WT.into()),
        branch: Some("test/feature-y".into()),
        last_output_ms: None,
        preview: None,
        status_summary: None,
        state: NodeState::Working,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

fn evidence() -> Evidence {
    Evidence {
        pane_key: Some(PANE.into()),
        session_ids: vec![SESSION.into()],
        died_at_ms: NOW,
        ..Evidence::default()
    }
}

fn template(handle: &str) -> DeathCertificate {
    let ev = Evidence {
        pane_key: Some(format!("{handle}:leaf")),
        ..evidence()
    };
    certify(
        &node(NodeKind::Terminal, handle),
        &ClanSnapshot::default(),
        Cause::Unknown,
        ev,
    )
    .unwrap()
}

struct Env {
    _tmp: TempDir,
    data: PathBuf,
    root: PathBuf,
    sources: Sources,
}

impl Env {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let sources = Sources {
            claude_projects: base.join("claude/projects"),
            codex_sessions: base.join("codex/sessions"),
            data_dir: base.join("data"),
        };
        fs::create_dir_all(&sources.data_dir).unwrap();
        Self {
            data: sources.data_dir.clone(),
            root: base.join("graveyard"),
            sources,
            _tmp: tmp,
        }
    }

    fn graveyard(&self) -> Graveyard {
        Graveyard::open_with_home(self.root.clone(), None).unwrap()
    }

    fn queue(&self) -> Queue {
        Queue::in_dir(&self.data)
    }

    fn transcript(&self, id: &str, mtime_ms: i64) -> PathBuf {
        let dir = self
            .sources
            .claude_projects
            .join(encode_project_dir(Path::new(WT)));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.jsonl"));
        let line = json!({"type": "user", "timestamp": "2026-11-09T08:00:00Z", "cwd": WT,
            "entrypoint": "cli", "message": {"role": "user", "content": "Build it."}});
        let mut f = File::create(&path).unwrap();
        writeln!(f, "{line}").unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_millis(mtime_ms as u64))
            .unwrap();
        path
    }

    fn map(&self, records: &[(&str, &str, &str, i64)]) {
        let mut f = File::options()
            .create(true)
            .append(true)
            .open(self.data.join(crate::claude::hook::SESSION_MAP_FILE))
            .unwrap();
        for (pane, id, cwd, at) in records {
            let line = json!({"paneKey": pane, "tabId": "tab", "worktreeId": "wt-1",
                "sessionId": id, "cwd": cwd, "source": "startup", "at": at});
            writeln!(f, "{line}").unwrap();
        }
    }

    fn job(&self, inputs: Inputs, now_ms: i64) -> Job {
        Job {
            data_dir: self.data.clone(),
            root: Some(self.root.clone()),
            sources: self.sources.clone(),
            inputs,
            voice: None,
            now_ms,
        }
    }

    fn drain(&self, now_ms: i64) -> Report {
        let mut report = Report::default();
        let entries = self.queue().latest().unwrap();
        embalm::drain(
            &self.queue(),
            &self.graveyard(),
            &self.sources,
            &entries,
            now_ms,
            &mut report,
        );
        report
    }

    fn entry(&self, id: &str) -> Entry {
        self.queue()
            .latest()
            .unwrap()
            .into_iter()
            .find(|e| e.id == id)
            .unwrap()
    }

    fn state(&self, since_ms: i64) {
        reconcile::State {
            since_ms,
            last_prune_ms: since_ms,
            ..reconcile::State::default()
        }
        .save(&self.data)
        .unwrap();
    }
}

#[test]
fn certificates_cover_every_dwarf_and_leave_out_the_rest() {
    let snapshot = ClanSnapshot::default();
    for kind in [
        NodeKind::Coordinator,
        NodeKind::Attendant,
        NodeKind::Worker,
        NodeKind::Terminal,
    ] {
        let c = certify(&node(kind, "t1"), &snapshot, Cause::Closed, evidence()).unwrap();
        assert_eq!(c.kind, Some(kind));
        assert_eq!(c.node_id, "term:t1");
        assert_eq!(c.agent, Agent::Claude);
        assert_eq!(c.pane_key.as_deref(), Some(PANE));
        assert_eq!(c.session_ids, [SESSION]);
        assert_eq!(c.repo.as_deref(), Some("app"));
        assert_eq!(c.branch.as_deref(), Some("test/feature-y"));
        assert_eq!(c.dispatch_id.as_deref(), Some("ctx-1"));
        assert_eq!(c.cause, Cause::Closed);
        assert_eq!(c.died_at_ms, NOW);
        assert_eq!(c.name, None, "a worktree label is not a name");
    }
    for kind in [
        NodeKind::Subagent,
        NodeKind::King,
        NodeKind::Envoy,
        NodeKind::Inspector,
        NodeKind::Lorekeeper,
    ] {
        assert!(certify(&node(kind, "t1"), &snapshot, Cause::Closed, evidence()).is_none());
    }
    let mut home = node(NodeKind::Terminal, "t2");
    home.worktree_path = Some("/Users/test/agents/lorekeeper-home".into());
    assert!(certify(&home, &snapshot, Cause::Closed, evidence()).is_none());

    // A plain shell is no dwarf; one whose session evidence says Codex is.
    let mut shell = node(NodeKind::Terminal, "t3");
    shell.agent = None;
    assert!(certify(&shell, &snapshot, Cause::Closed, Evidence::default()).is_none());
    let codex = Evidence {
        agent: Some(Agent::Codex),
        ..evidence()
    };
    let c = certify(&shell, &snapshot, Cause::Closed, codex).unwrap();
    assert_eq!(c.agent, Agent::Codex);

    // A label is no character name, however capitalised.
    for label in ["Dwarf", "Claude Code", "Review graveyard changes"] {
        let mut labelled = node(NodeKind::Worker, "t5");
        labelled.label = label.into();
        let c = certify(&labelled, &snapshot, Cause::Closed, evidence()).unwrap();
        assert_eq!(c.name, None, "{label}");
    }

    let mut named = node(NodeKind::Worker, "t4");
    named.label = "Sir Testwell".into();
    let mut risen = ClanSnapshot::default();
    risen.risen.insert(
        named.id.clone(),
        crate::risen::RisenAgent {
            node_id: "term:t4".into(),
            handle: "t4".into(),
            ghost_id: "claude:old-ghost".into(),
            original_node_id: "term:t0".into(),
            name: "Sir Testwell".into(),
            label: "feature-y".into(),
            risen_at_ms: NOW - DAY,
            died_at_ms: 0,
            marked_at_ms: 0,
        },
    );
    let c = certify(&named, &risen, Cause::Closed, evidence()).unwrap();
    assert_eq!(c.name.as_deref(), Some("Sir Testwell"));
    assert_eq!(c.previous_ghost.as_deref(), Some("claude:old-ghost"));
}

#[test]
fn the_queue_dedupes_keeps_the_latest_line_and_compacts() {
    let env = Env::new();
    let queue = env.queue();
    let cert = template("t1");
    let entry = Entry::new(cert.clone(), NOW);
    assert_eq!(queue.push(vec![entry.clone(), entry.clone()]).unwrap(), 1);
    assert_eq!(queue.push(vec![entry.clone()]).unwrap(), 0);
    let done = Entry {
        state: State::Done,
        at_ms: NOW + 1,
        ..entry.clone()
    };
    queue.modify(|_| vec![done.clone()]).unwrap();
    assert_eq!(queue.latest().unwrap(), std::slice::from_ref(&done));
    // A line changed since it was read is not overwritten.
    assert!(!queue.settle(entry.clone(), NOW).unwrap());
    assert!(
        queue
            .settle(
                Entry {
                    note: Some("x".into()),
                    ..done.clone()
                },
                NOW + 1
            )
            .unwrap()
    );

    // A torn line, then enough settled entries to pass the compaction size: they shrink to
    // tombstones that keep who died, of what and when, while a pending entry stays whole.
    let pending = Entry::new(
        DeathCertificate {
            node_id: "term:fresh".into(),
            ..cert.clone()
        },
        NOW,
    );
    queue.push(vec![pending.clone()]).unwrap();
    File::options()
        .append(true)
        .open(queue.path())
        .unwrap()
        .write_all(b"{\"torn\": tr\n")
        .unwrap();
    // As in use: each entry is queued, then settled, so the file holds two lines for it.
    let deaths: Vec<Entry> = (0..600)
        .map(|n| {
            Entry::new(
                DeathCertificate {
                    node_id: format!("term:old{n}"),
                    ..cert.clone()
                },
                NOW,
            )
        })
        .collect();
    queue.push(deaths.clone()).unwrap();
    queue
        .modify(|_| {
            deaths
                .into_iter()
                .map(|e| Entry {
                    state: State::Done,
                    at_ms: NOW + 1,
                    ..e
                })
                .collect()
        })
        .unwrap();
    let text = fs::read_to_string(queue.path()).unwrap();
    assert!(!text.contains("torn"), "unreadable lines go at compaction");
    let entries = queue.latest().unwrap();
    let old = entries
        .iter()
        .find(|e| e.cert.node_id == "term:old7")
        .unwrap();
    assert_eq!(old.state, State::Done);
    assert!(old.cert.session_ids.is_empty() && old.cert.worktree.is_none());
    assert_eq!(old.cert.pane_key, cert.pane_key);
    let fresh = entries.iter().find(|e| e.id == pending.id).unwrap();
    assert_eq!(fresh.cert, pending.cert);
    assert!(
        text.len() < 1200 * 450,
        "tombstones are small: {}",
        text.len()
    );
}

#[test]
fn the_embalmer_buries_after_the_grace_and_settles_expected_outcomes() {
    let env = Env::new();
    env.transcript(SESSION, NOW - 5 * MIN);
    let cert = template("t1");
    let entry = Entry::new(cert.clone(), NOW);
    env.queue().push(vec![entry.clone()]).unwrap();

    assert_eq!(env.drain(NOW + 1000), Report::default());
    assert_eq!(env.entry(&entry.id).state, State::Pending);
    let report = env.drain(NOW + embalm::GRACE_MS);
    assert_eq!(report.buried, [format!("claude:{SESSION}")]);
    let e = env.entry(&entry.id);
    assert_eq!(e.state, State::Done);
    assert_eq!(
        e.note.as_deref(),
        Some(format!("claude:{SESSION}").as_str())
    );
    assert_eq!(env.graveyard().list().unwrap().len(), 1);

    // A manual burial skips the grace and updates the same ghost.
    let manual = Entry::new(
        DeathCertificate {
            cause: Cause::Manual,
            died_at_ms: NOW + 2 * MIN,
            ..cert.clone()
        },
        NOW + 2 * MIN,
    );
    env.queue().push(vec![manual.clone()]).unwrap();
    let report = env.drain(NOW + 2 * MIN);
    assert_eq!(report.buried, [format!("claude:{SESSION}")]);
    assert_eq!(env.graveyard().list().unwrap().len(), 1);

    // A guess from the worktree that finds only buried sessions is settled, not retried.
    let guess = Entry::new(
        DeathCertificate {
            node_id: "worktree:/x".into(),
            handle: None,
            pane_key: None,
            session_ids: Vec::new(),
            cause: Cause::Manual,
            ..cert
        },
        NOW + 3 * MIN,
    );
    env.queue().push(vec![guess.clone()]).unwrap();
    let report = env.drain(NOW + 3 * MIN);
    assert_eq!(report.settled, 1);
    let e = env.entry(&guess.id);
    assert_eq!(e.state, State::Done);
    assert!(e.note.unwrap().contains("already buried"));
}

#[test]
fn a_failing_burial_backs_off_then_fails() {
    let env = Env::new();
    env.transcript(SESSION, NOW - 5 * MIN);
    // A file where the year folder goes makes every burial fail.
    fs::create_dir_all(&env.root).unwrap();
    fs::write(env.root.join("2026"), "in the way").unwrap();
    let entry = Entry::new(template("t1"), NOW);
    env.queue().push(vec![entry.clone()]).unwrap();
    let mut now = NOW + embalm::GRACE_MS;
    for attempt in 1..MAX_ATTEMPTS {
        assert_eq!(env.drain(now).retried, 1);
        let e = env.entry(&entry.id);
        assert_eq!((e.state, e.attempts), (State::Pending, attempt));
        assert_eq!(e.next_at_ms, now + backoff_ms(attempt));
        assert_eq!(
            env.drain(e.next_at_ms - 1).retried,
            0,
            "not before its time"
        );
        now = e.next_at_ms;
    }
    assert_eq!(env.drain(now).failed, 1);
    assert_eq!(env.entry(&entry.id).state, State::Failed);
    assert_eq!(backoff_ms(1), MIN);
    assert_eq!(backoff_ms(4), 8 * MIN);
}

fn inputs(live: &[DeathCertificate]) -> Inputs {
    Inputs {
        live: live.to_vec(),
        live_panes: live.iter().filter_map(|c| c.pane_key.clone()).collect(),
        fresh: true,
        ..Inputs::default()
    }
}

fn reconcile_at(env: &Env, state: &mut reconcile::State, inputs: &Inputs, now: i64) -> Vec<Entry> {
    let entries = env.queue().latest().unwrap();
    reconcile::reconcile(
        state,
        inputs,
        &entries,
        &env.graveyard(),
        &env.sources,
        true,
        now,
    )
}

#[test]
fn a_dwarf_missing_twice_in_a_row_has_vanished() {
    let env = Env::new();
    let mut state = reconcile::State {
        since_ms: NOW - DAY,
        ..reconcile::State::default()
    };
    let dwarf = template("t1");
    assert!(reconcile_at(&env, &mut state, &inputs(std::slice::from_ref(&dwarf)), NOW).is_empty());
    assert!(state.seen.contains_key("term:t1"));

    // Gone once is not yet gone; a stale terminal list never counts.
    assert!(reconcile_at(&env, &mut state, &inputs(&[]), NOW + 10 * MIN).is_empty());
    let stale = Inputs {
        fresh: false,
        ..inputs(&[])
    };
    assert!(reconcile_at(&env, &mut state, &stale, NOW + 15 * MIN).is_empty());
    let found = reconcile_at(&env, &mut state, &inputs(&[]), NOW + 20 * MIN);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].cert.cause, Cause::Vanished);
    assert_eq!(found[0].cert.died_at_ms, NOW);
    assert!(!state.seen.contains_key("term:t1"));

    let mut state = reconcile::State::default();
    reconcile_at(&env, &mut state, &inputs(std::slice::from_ref(&dwarf)), NOW);
    let elsewhere = Inputs {
        live_sessions: BTreeSet::from([SESSION.to_owned()]),
        ..inputs(&[])
    };
    for round in 1..=3 {
        assert!(reconcile_at(&env, &mut state, &elsewhere, NOW + round * 10 * MIN).is_empty());
    }

    // A close that failed doesn't count: the dwarf lived on and later vanished.
    let mut state = reconcile::State::default();
    let lived_on = template("t9");
    reconcile_at(
        &env,
        &mut state,
        &inputs(std::slice::from_ref(&lived_on)),
        NOW,
    );
    let failed = Entry::new(
        DeathCertificate {
            cause: Cause::Closed,
            died_at_ms: NOW + MIN,
            ..lived_on
        },
        NOW + MIN,
    )
    .cancelled("the close failed", NOW + MIN);
    env.queue().push(vec![failed]).unwrap();
    reconcile_at(&env, &mut state, &inputs(&[]), NOW + 10 * MIN);
    let found = reconcile_at(&env, &mut state, &inputs(&[]), NOW + 20 * MIN);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].cert.cause, Cause::Vanished);

    // A dwarf closed through Stronghold already has its certificate: no second one.
    let mut state = reconcile::State::default();
    reconcile_at(&env, &mut state, &inputs(std::slice::from_ref(&dwarf)), NOW);
    let closed = Entry::new(
        DeathCertificate {
            cause: Cause::Closed,
            died_at_ms: NOW + MIN,
            ..dwarf
        },
        NOW + MIN,
    );
    env.queue().push(vec![closed]).unwrap();
    assert!(reconcile_at(&env, &mut state, &inputs(&[]), NOW + 10 * MIN).is_empty());
    assert!(state.seen.is_empty());
}

#[test]
fn session_map_panes_since_the_first_run_vanish_and_older_ones_stay() {
    let env = Env::new();
    let fresh = "bbbbbbbb-2222-4000-8000-000000000002";
    let old = "cccccccc-2222-4000-8000-000000000003";
    let home = "dddddddd-2222-4000-8000-000000000004";
    for id in [fresh, old] {
        env.transcript(id, NOW - 2 * DAY);
    }
    // A pane whose transcript Claude already swept has nothing left to bury.
    env.map(&[(
        "pane-swept",
        "abababab-2222-4000-8000-000000000007",
        WT,
        NOW - 2 * DAY,
    )]);
    env.map(&[
        ("pane-new", fresh, WT, NOW - 2 * DAY),
        ("pane-old", old, WT, NOW - 9 * DAY),
        (
            "pane-home",
            home,
            "/Users/test/agents/envoy-home",
            NOW - DAY,
        ),
        (
            "pane-live",
            "eeeeeeee-2222-4000-8000-000000000005",
            WT,
            NOW - DAY,
        ),
        (
            "pane-settling",
            "ffffffff-2222-4000-8000-000000000006",
            WT,
            NOW - MIN,
        ),
    ]);
    let mut state = reconcile::State {
        since_ms: NOW - 5 * DAY,
        ..reconcile::State::default()
    };
    let live = Inputs {
        live_panes: BTreeSet::from(["pane-live".to_owned()]),
        fresh: true,
        ..Inputs::default()
    };
    let found = reconcile_at(&env, &mut state, &live, NOW);
    let nodes: Vec<&str> = found.iter().map(|e| e.cert.node_id.as_str()).collect();
    assert_eq!(nodes, ["pane:pane-new"]);
    let cert = &found[0].cert;
    assert_eq!(
        (cert.cause, cert.died_at_ms),
        (Cause::Vanished, NOW - 2 * DAY)
    );
    assert_eq!(cert.session_ids, [fresh]);
    assert_eq!(cert.label, "feature-y");
}

#[test]
fn idle_transcripts_age_into_the_graveyard_once() {
    let env = Env::new();
    let idle = NOW - 22 * DAY;
    env.transcript(SESSION, idle);
    let mut state = reconcile::State {
        since_ms: NOW - 30 * DAY,
        ..reconcile::State::default()
    };
    let dwarf = template("t1");
    let found = reconcile_at(&env, &mut state, &inputs(std::slice::from_ref(&dwarf)), NOW);
    assert_eq!(found.len(), 1);
    let entry = &found[0];
    assert_eq!(entry.id, format!("aging:{SESSION}:{idle}"));
    assert_eq!(
        (entry.cert.cause, entry.cert.died_at_ms),
        (Cause::Aging, idle)
    );
    assert_eq!(
        entry.cert.node_id, "term:t1",
        "an aging burial keeps the dwarf's identity"
    );

    // Once buried at that write, it isn't again.
    env.queue().push(found).unwrap();
    env.drain(NOW + MIN);
    assert!(reconcile_at(&env, &mut state, &inputs(&[dwarf]), NOW + 10 * MIN).is_empty());
}

#[test]
fn parked_dwarves_get_a_weekly_snapshot() {
    let env = Env::new();
    let mut state = reconcile::State::default();
    let dwarf = template("t1");
    let parked = Inputs {
        parked: BTreeSet::from([dwarf.node_id.clone()]),
        ..inputs(&[dwarf])
    };
    let first = reconcile_at(&env, &mut state, &parked, NOW);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].cert.cause, Cause::Snapshot);
    assert!(reconcile_at(&env, &mut state, &parked, NOW + 6 * DAY).is_empty());
    assert_eq!(
        reconcile_at(&env, &mut state, &parked, NOW + 7 * DAY).len(),
        1
    );
    // A stale view of the clan neither snapshots nor forgets the clock.
    let stale = Inputs {
        fresh: false,
        ..parked.clone()
    };
    assert!(reconcile_at(&env, &mut state, &stale, NOW + 30 * DAY).is_empty());
    assert_eq!(state.snapshots.len(), 1);
    // Woken: its snapshot clock is dropped.
    reconcile_at(&env, &mut state, &inputs(&[]), NOW + 8 * DAY);
    assert!(state.snapshots.is_empty());
}

#[test]
fn a_job_reconciles_drains_and_remembers_when_it_did() {
    let env = Env::new();
    env.state(NOW - DAY);
    env.transcript(SESSION, NOW - 5 * MIN);
    let dwarf = template("t1");
    embalm::run(&env.job(inputs(&[dwarf]), NOW));
    let state = reconcile::State::load(&env.data, NOW);
    assert_eq!(state.last_reconcile_ms, NOW);
    assert!(state.seen.contains_key("term:t1"));

    // The dwarf disappears for two reconciles; the second job buries it.
    embalm::run(&env.job(inputs(&[]), NOW + 10 * MIN));
    let report = embalm::run(&env.job(inputs(&[]), NOW + 20 * MIN));
    assert_eq!(report.queued, 1);
    assert_eq!(report.buried, [format!("claude:{SESSION}")]);
    let ghost = env.graveyard().list().unwrap().remove(0);
    assert_eq!(ghost.cause, Cause::Vanished);
}

/// Needs each dir env var it reads set to a scratch dir, plus `GRAVEYARD_E2E_TRANSCRIPT`; run
/// with `-- --ignored`.
#[test]
#[ignore = "needs scratch dirs in the environment"]
fn scratch_end_to_end() {
    let scratch = |name: &str| {
        let dir = PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")));
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let resolved = dir.canonicalize().unwrap_or(dir.clone());
        assert!(
            resolved.starts_with(&temp) || resolved.starts_with("/private/tmp"),
            "{name} must be a scratch dir, not {}",
            dir.display()
        );
        dir
    };
    let data = scratch("STRONGHOLD_DATA_DIR");
    scratch("STRONGHOLD_GRAVEYARD_DIR");
    scratch("STRONGHOLD_AGENTS_DIR");
    scratch("CLAUDE_CONFIG_DIR");
    scratch("CODEX_HOME");
    let source = PathBuf::from(std::env::var_os("GRAVEYARD_E2E_TRANSCRIPT").unwrap());
    let sources = Sources::from_env();
    let session = source.file_stem().unwrap().to_string_lossy().into_owned();
    let worktree = "/Users/test/orca/workspaces/app/e2e-dwarf";
    let project = sources
        .claude_projects
        .join(encode_project_dir(Path::new(worktree)));
    fs::create_dir_all(&project).unwrap();
    fs::copy(&source, project.join(format!("{session}.jsonl"))).unwrap();

    let now = crate::control::server::now_ms();
    let mut dwarf = node(NodeKind::Worker, "e2e");
    dwarf.worktree_path = Some(worktree.into());
    let ev = Evidence {
        pane_key: Some("e2e-tab:e2e-leaf".into()),
        session_ids: vec![session.clone()],
        died_at_ms: now,
        ..Evidence::default()
    };
    let cert = certify(&dwarf, &ClanSnapshot::default(), Cause::Closed, ev).unwrap();
    // As the app does at a close: the writer thread queues it, then a job buries it.
    let mut embalmer = embalm::Embalmer::new(&data);
    embalmer.enqueue(vec![cert], now);
    assert!(embalmer.flush(Duration::from_secs(5)));
    let queued = Queue::in_dir(&data).latest().unwrap();
    println!("queued: {} ({:?})", queued[0].id, queued[0].state);

    let job = Job {
        data_dir: data.clone(),
        root: default_root(),
        sources,
        inputs: Inputs::default(),
        // A live eulogy too, when asked for: it costs a Haiku call.
        voice: std::env::var_os("GRAVEYARD_E2E_EULOGY")
            .map(|_| super::eulogy::Voice::from_env(&Sources::from_env())),
        now_ms: now + embalm::GRACE_MS,
    };
    let report = embalm::run(&job);
    println!("report: {report:?}");
    let entry = Queue::in_dir(&data).latest().unwrap().remove(0);
    println!("entry: {} {:?} {:?}", entry.id, entry.state, entry.note);
    assert_eq!(report.buried, [format!("claude:{session}")]);
    let graveyard = Graveyard::open(default_root().unwrap()).unwrap();
    let ghost = graveyard.get(&report.buried[0]).unwrap().unwrap();
    println!("ghost: {}", ghost.dir.display());
}

#[test]
fn a_re_keyed_pane_of_a_seen_dwarf_is_not_a_new_death() {
    let env = Env::new();
    env.transcript(SESSION, NOW - 2 * DAY);
    // Orca restarted and the dwarf's pane got a new key; the map still has the old one.
    env.map(&[("old-tab:old-leaf", SESSION, WT, NOW - DAY)]);
    let mut state = reconcile::State {
        since_ms: NOW - 5 * DAY,
        ..reconcile::State::default()
    };
    let dwarf = template("t1");
    assert!(reconcile_at(&env, &mut state, &inputs(std::slice::from_ref(&dwarf)), NOW).is_empty());
    // A live terminal whose session is that pane's counts the same way.
    let mut state = reconcile::State {
        since_ms: NOW - 5 * DAY,
        ..reconcile::State::default()
    };
    let live = Inputs {
        live_sessions: BTreeSet::from([SESSION.to_owned()]),
        fresh: true,
        ..Inputs::default()
    };
    assert!(reconcile_at(&env, &mut state, &live, NOW).is_empty());
}

#[test]
fn a_worktree_cleanup_keeps_the_real_death_and_adds_the_archive() {
    let env = Env::new();
    env.transcript(SESSION, NOW - 5 * MIN);
    let closed = DeathCertificate {
        cause: Cause::Closed,
        ..template("t1")
    };
    let ghost = env.graveyard().bury(&closed, &env.sources).unwrap();
    let cleanup = DeathCertificate {
        node_id: "pane:t1:leaf".into(),
        handle: None,
        cause: Cause::WorktreeRemoved,
        archive: Some("/archive/feature-y".into()),
        head: Some("abc1234".into()),
        died_at_ms: NOW + 3 * DAY,
        ..closed.clone()
    };
    env.graveyard().bury(&cleanup, &env.sources).unwrap();
    let m = env
        .graveyard()
        .get(&ghost.ghost_id)
        .unwrap()
        .unwrap()
        .manifest;
    assert_eq!((m.death.cause, m.death.at_ms), (Cause::Closed, NOW));
    assert_eq!(m.worktree.archive.as_deref(), Some("/archive/feature-y"));
    assert_eq!(m.worktree.head.as_deref(), Some("abc1234"));
    assert_eq!(m.orca.node_id, "term:t1");
}

#[test]
fn a_failed_close_cancels_its_own_certificate_and_not_the_retry() {
    let env = Env::new();
    let mut embalmer = embalm::Embalmer::new(&env.data);
    let closed = |at: i64| DeathCertificate {
        cause: Cause::Closed,
        died_at_ms: at,
        ..template("t1")
    };
    // The close fails, Karl retries, and the second close works.
    embalmer.enqueue(vec![closed(NOW)], NOW);
    embalmer.cancel_closed(vec!["t1".into()], NOW + 1000);
    embalmer.enqueue(vec![closed(NOW + 2000)], NOW + 2000);
    assert!(embalmer.flush(Duration::from_secs(5)));
    let states: Vec<(i64, State)> = env
        .queue()
        .latest()
        .unwrap()
        .into_iter()
        .map(|e| (e.cert.died_at_ms, e.state))
        .collect();
    assert_eq!(
        states,
        [(NOW, State::Cancelled), (NOW + 2000, State::Pending)]
    );
}
