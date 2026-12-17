use super::*;
use crate::orca::Terminal;

fn node(name: &str) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId::terminal(name),
        kind: NodeKind::Worker,
        label: name.into(),
        terminal_handle: Some(name.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: None,
        branch: None,
        last_output_ms: None,
        preview: None,
        state: NodeState::Working,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

fn order(q: &AttentionQueue) -> Vec<(&str, u8)> {
    q.ordered_entries()
        .iter()
        .map(|e| (e.handle.as_str(), e.slot))
        .collect()
}

#[test]
fn priority_fifo_same_slot_and_move_to_back_even_when_clock_rolls_back() {
    let mut q = AttentionQueue::default();
    for (id, slot) in [("a", 3), ("b", 1), ("c", 3), ("d", 9)] {
        q.enqueue(&node(id), slot, 10);
    }
    assert_eq!(order(&q), [("b", 1), ("a", 3), ("c", 3), ("d", 9)]);
    assert!(!q.enqueue(&node("a"), 3, 20));
    assert_eq!(q.get(&node("a").id).unwrap().queued_at_ms, 10);
    assert!(q.enqueue(&node("b"), 3, 1));
    assert_eq!(order(&q), [("a", 3), ("c", 3), ("b", 3), ("d", 9)]);
    assert!(q.remove(&node("c").id));
    assert!(!q.remove(&node("c").id));
    assert_eq!(order(&q), [("a", 3), ("b", 3), ("d", 9)]);
}

#[test]
fn audience_removal_same_slot_toggles_and_persists_like_explicit_leave() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let mut q = AttentionQueue::load(path.clone());
    q.enqueue(&node("other"), 3, 1);
    assert!(q.toggle_slot(&node("a"), 1, 2));
    assert!(q.toggle_slot(&node("a"), 3, 3));
    assert_eq!(order(&q), [("other", 3), ("a", 3)]);
    assert!(q.toggle_slot(&node("a"), 3, 4));
    assert_eq!(order(&q), [("other", 3)]);
    assert_eq!(order(&AttentionQueue::load(path.clone())), [("other", 3)]);
    assert!(q.toggle_slot(&node("a"), 3, 5));
    assert_eq!(order(&q), [("other", 3), ("a", 3)]);
    assert!(q.toggle_slot(&node("a"), 0, 6));
    assert_eq!(order(&AttentionQueue::load(path)), [("other", 3)]);
    assert!(!q.toggle_slot(&node("a"), 0, 7));
    assert!(!q.toggle_slot(&node("a"), 10, 8));
}

#[test]
fn persistence_startup_and_clean_poll_pruning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join(FILE);
    let mut q = AttentionQueue::load(path.clone());
    q.enqueue(&node("a"), 2, 1);
    q.enqueue(&node("b"), 1, 2);
    let mut q = AttentionQueue::load(path.clone());
    assert_eq!(order(&q), [("b", 1), ("a", 2)]);
    let mut snapshot = ClanSnapshot::default();
    assert!(!q.reconcile(None, &snapshot));
    assert!(!q.reconcile(Some(&ClanData::default()), &snapshot));
    let mut data = ClanData {
        terminals: vec![Terminal {
            handle: "a".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    data.errors.push("unavailable".into());
    assert!(!q.reconcile(Some(&data), &snapshot));
    assert_eq!(order(&q), [("b", 1), ("a", 2)]);
    data.errors.clear();
    snapshot.nodes.push(node("a"));
    snapshot.add_king();
    assert!(q.reconcile(Some(&data), &snapshot));
    assert_eq!(order(&AttentionQueue::load(path.clone())), [("a", 2)]);
    assert!(q.remove(&node("a").id));
    assert!(AttentionQueue::load(path).ordered_entries().is_empty());
}

#[test]
fn parked_finished_failed_and_closed_leave_but_idle_stays() {
    for state in [
        NodeState::Working,
        NodeState::NeedsInput,
        NodeState::Idle,
        NodeState::Stalled,
        NodeState::Done,
        NodeState::Failed,
    ] {
        let mut n = node("a");
        let mut q = AttentionQueue::default();
        q.enqueue(&n, 1, 1);
        n.state = state;
        let mut snapshot = ClanSnapshot::default();
        snapshot.nodes.push(n);
        snapshot.add_king();
        let data = ClanData {
            terminals: vec![Terminal {
                handle: "a".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        q.reconcile(Some(&data), &snapshot);
        assert_eq!(
            q.ordered_entries().is_empty(),
            matches!(state, NodeState::Done | NodeState::Failed)
        );
    }
    for parked in [false, true] {
        let mut n = node("a");
        let mut q = AttentionQueue::default();
        q.enqueue(&n, 1, 1);
        if parked {
            n.parked_at_ms = Some(10);
        } else {
            n.live = false;
        }
        let mut snapshot = ClanSnapshot::default();
        snapshot.nodes.push(n);
        snapshot.add_king();
        let data = ClanData {
            terminals: vec![Terminal {
                handle: "a".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(q.reconcile(Some(&data), &snapshot));
    }
}

#[test]
fn only_live_unparked_terminal_dwarves_and_slots_one_to_nine() {
    let mut q = AttentionQueue::default();
    assert!(!q.enqueue(&node("a"), 0, 1));
    assert!(!q.enqueue(&node("a"), 10, 1));
    for kind in [NodeKind::King, NodeKind::Subagent] {
        let mut n = node("a");
        n.kind = kind;
        assert!(!q.enqueue(&n, 1, 1));
    }
    let mut n = node("a");
    n.terminal_handle = None;
    assert!(!q.enqueue(&n, 1, 1));
    for kind in [NodeKind::Envoy, NodeKind::Lorekeeper] {
        let mut n = node("a");
        n.kind = kind;
        assert!(q.enqueue(&n, 1, 1));
        q.remove(&n.id);
    }
}

fn save_report(dir: &std::path::Path, handle: &str, kind: &str, at: i64) {
    let report = crate::agent_reports::Report::new(
        &serde_json::json!({"kind":kind,"summary":format!("{handle} report"),"url":"/tmp/result.md"}),
        crate::review::mark::Origin { terminal_handle: Some(handle.into()), ..Default::default() }, at,
    ).unwrap();
    crate::agent_reports::Store::open(&dir.join(crate::agent_reports::FILE))
        .unwrap()
        .accept(report)
        .unwrap();
}

#[test]
fn reports_precede_slots_and_closed_reports_survive_restart_until_acknowledged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let data = ClanData {
        terminals: vec![Terminal {
            handle: "manual".into(),
            connected: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    save_report(dir.path(), "done-old", "done", 10);
    save_report(dir.path(), "done-new", "done", 30);
    save_report(dir.path(), "question", "question", 20);
    save_report(dir.path(), "blocked", "blocked", 40);
    let mut snapshot = ClanSnapshot::build(&data, 50);
    let mut q = AttentionQueue::load(path.clone());
    q.enqueue(snapshot.node(&NodeId::terminal("manual")).unwrap(), 1, 1);
    q.refresh_reports(&data, &snapshot, None).unwrap();
    q.reconcile(Some(&data), &snapshot);
    assert_eq!(
        order(&q),
        [
            ("blocked", 0),
            ("question", 0),
            ("done-new", 0),
            ("done-old", 0),
            ("manual", 1)
        ]
    );
    snapshot.apply_reports(q.ordered_entries());
    let closed = NodeId::terminal("done-new");
    for handle in ["done-new", "done-old", "question", "blocked"] {
        assert!(
            snapshot.node(&NodeId::terminal(handle)).is_none(),
            "report must not resurrect {handle}"
        );
    }
    let mut reloaded = AttentionQueue::load(path.clone());
    reloaded.refresh_reports(&data, &snapshot, None).unwrap();
    assert_eq!(order(&reloaded), order(&q));
    reloaded.acknowledge(&closed);
    let mut reloaded = AttentionQueue::load(path);
    reloaded.refresh_reports(&data, &snapshot, None).unwrap();
    assert!(
        !reloaded
            .ordered_entries()
            .iter()
            .any(|e| e.node_id == closed.as_str())
    );
    let mut view = crate::control::view::StatusView {
        published_at_ms: 100,
        ..Default::default()
    };
    view.set_attention_queue(&reloaded);
    let value = serde_json::to_value(&view.attention_queue.reports).unwrap();
    assert_eq!(value[0]["kind"], "blocked");
    assert_eq!(value[0]["summary"], "blocked report");
    assert_eq!(value[0]["url"], "/tmp/result.md");
    assert_eq!(value[0]["agent_label"], "Dwarf");
    assert_eq!(value[0]["age_ms"], 60);
    assert!(value[0].get("acknowledged").is_none());
}

#[test]
fn direct_reports_stay_when_work_resumes() {
    for kind in ["question", "blocked", "done"] {
        let dir = tempfile::tempdir().unwrap();
        save_report(dir.path(), "agent", kind, 10);
        let mut data = ClanData {
            terminals: vec![Terminal {
                handle: "agent".into(),
                connected: true,
                last_output_at: Some(crate::orca::Timestamp::Millis(11)),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut q = AttentionQueue::load(dir.path().join(FILE));
        let mut snapshot = ClanSnapshot::build(&data, 11);
        assert_eq!(
            snapshot.node(&NodeId::terminal("agent")).unwrap().state,
            NodeState::Working
        );
        q.refresh_reports(&data, &snapshot, None).unwrap();
        snapshot.apply_reports(q.ordered_entries());
        assert_eq!(
            snapshot.node(&NodeId::terminal("agent")).unwrap().state,
            NodeState::Working
        );
        let later = 11 + 120_000;
        data.terminals[0].last_output_at = Some(crate::orca::Timestamp::Millis(later));
        let snapshot = ClanSnapshot::build(&data, later);
        q.refresh_reports(&data, &snapshot, None).unwrap();
        assert_eq!(q.ordered_entries().len(), 1);
        let store = crate::agent_reports::Store::open(&dir.path().join(crate::agent_reports::FILE))
            .unwrap();
        assert!(!store.reports[0].acknowledged);
    }
}

#[test]
fn a_silent_build_resuming_does_not_clear_a_direct_report() {
    let dir = tempfile::tempdir().unwrap();
    save_report(dir.path(), "agent", "question", 10);
    let mut data = ClanData {
        terminals: vec![Terminal {
            handle: "agent".into(),
            connected: true,
            last_output_at: Some(crate::orca::Timestamp::Millis(20)),
            ..Default::default()
        }],
        ..Default::default()
    };
    let path = dir.path().join(FILE);
    let mut queue = AttentionQueue::load(path.clone());
    let now = 20 + crate::model::WORKING_WINDOW_MS + 1;
    let snapshot = ClanSnapshot::build(&data, now);
    assert_eq!(
        snapshot.node(&NodeId::terminal("agent")).unwrap().state,
        NodeState::Idle
    );
    queue.refresh_reports(&data, &snapshot, None).unwrap();
    assert_eq!(queue.ordered_entries().len(), 1);
    let mut queue = AttentionQueue::load(path);
    data.terminals[0].last_output_at = Some(crate::orca::Timestamp::Millis(now + 1));
    let snapshot = ClanSnapshot::build(&data, now + 1);
    queue.refresh_reports(&data, &snapshot, None).unwrap();
    assert_eq!(queue.ordered_entries().len(), 1);
}

#[test]
fn resolving_a_pane_does_not_change_the_reporters_replacement_identity() {
    let dir = tempfile::tempdir().unwrap();
    let origin = crate::review::mark::Origin {
        pane_key: Some("tab:leaf".into()),
        ..Default::default()
    };
    let data = ClanData {
        terminals: vec![Terminal {
            handle: "agent".into(),
            tab_id: Some("tab".into()),
            leaf_id: Some("leaf".into()),
            connected: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let snapshot = ClanSnapshot::build(&data, 20);
    let path = dir.path().join(crate::agent_reports::FILE);
    let make = |summary| {
        crate::agent_reports::Report::new(
            &serde_json::json!({"kind":"done","summary":summary}),
            origin.clone(),
            10,
        )
        .unwrap()
    };
    crate::agent_reports::Store::open(&path)
        .unwrap()
        .accept(make("first"))
        .unwrap();
    let mut queue = AttentionQueue::load(dir.path().join(FILE));
    queue.refresh_reports(&data, &snapshot, None).unwrap();
    assert_eq!(queue.ordered_entries()[0].node_id, "term:agent");
    assert_eq!(queue.ordered_entries()[0].handle, "agent");
    crate::agent_reports::Store::open(&path)
        .unwrap()
        .accept(make("replacement"))
        .unwrap();
    queue.refresh_reports(&data, &snapshot, None).unwrap();
    assert_eq!(queue.ordered_entries().len(), 1);
    assert_eq!(
        queue.ordered_entries()[0].report.as_ref().unwrap().summary,
        "replacement"
    );
}

#[test]
fn unrelated_permission_prompts_do_not_clear_direct_question_or_blocked_reports() {
    for kind in ["question", "blocked"] {
        let dir = tempfile::tempdir().unwrap();
        save_report(dir.path(), "agent", kind, 10);
        let mut data = ClanData {
            terminals: vec![Terminal {
                handle: "agent".into(),
                connected: true,
                last_output_at: Some(crate::orca::Timestamp::Millis(20)),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut snapshot = ClanSnapshot::build(&data, 20);
        snapshot
            .nodes
            .iter_mut()
            .find(|n| n.id == NodeId::terminal("agent"))
            .unwrap()
            .state = NodeState::NeedsInput;
        let mut queue = AttentionQueue::load(dir.path().join(FILE));
        queue.refresh_reports(&data, &snapshot, None).unwrap();
        let now = 20 + 120_000;
        data.terminals[0].last_output_at = Some(crate::orca::Timestamp::Millis(now));
        let snapshot = ClanSnapshot::build(&data, now);
        queue.refresh_reports(&data, &snapshot, None).unwrap();
        assert_eq!(queue.ordered_entries().len(), 1);
    }
}

#[test]
fn ask_reports_survive_later_output_until_acknowledged_even_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let report_path = dir.path().join(crate::agent_reports::FILE);
    save_report(dir.path(), "agent", "question", 10);
    {
        let mut store = crate::agent_reports::Store::open(&report_path).unwrap();
        store.reports[0].from_ask = true;
        store.save().unwrap();
    }
    let mut data = ClanData {
        terminals: vec![Terminal {
            handle: "agent".into(),
            connected: true,
            last_output_at: Some(crate::orca::Timestamp::Millis(20)),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut asks = crate::ask::Asks::new();
    asks.insert(
        "agent",
        crate::ask::PendingAsk {
            question: "agent report".into(),
            at_ms: 10,
        },
    );
    for now in [20, 31_000, 31_001, 11 + 120_000] {
        if now != 31_000 {
            data.terminals[0].last_output_at = Some(crate::orca::Timestamp::Millis(now));
        }
        let mut queue = AttentionQueue::load(dir.path().join(FILE));
        let snapshot = ClanSnapshot::build(&data, now);
        queue.refresh_reports(&data, &snapshot, None).unwrap();
        asks.prune(&data, &queue);
        assert_eq!(queue.ordered_entries().is_empty(), asks.is_empty());
    }
    assert!(!asks.is_empty());
    let mut queue = AttentionQueue::load(dir.path().join(FILE));
    let id = queue.reports[0].report.as_ref().unwrap().id.clone();
    queue.dismiss_archived(&id).unwrap();
    assert!(asks.prune(&data, &queue));
    assert!(
        crate::agent_reports::Store::open(&report_path)
            .unwrap()
            .reports[0]
            .acknowledged
    );
}

#[test]
fn reported_agents_keep_their_parked_state() {
    let dir = tempfile::tempdir().unwrap();
    save_report(dir.path(), "agent", "question", 10);
    let data = ClanData {
        terminals: vec![Terminal {
            handle: "agent".into(),
            connected: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut snapshot = ClanSnapshot::build(&data, 20);
    snapshot
        .nodes
        .iter_mut()
        .find(|n| n.id == NodeId::terminal("agent"))
        .unwrap()
        .parked_at_ms = Some(5);
    let queue = AttentionQueue::load(dir.path().join(FILE));
    snapshot.apply_reports(queue.ordered_entries());
    assert_eq!(
        snapshot
            .node(&NodeId::terminal("agent"))
            .unwrap()
            .parked_at_ms,
        Some(5)
    );
    assert_eq!(queue.ordered_entries().len(), 1);
}

#[test]
fn confirmed_plain_terminal_is_removed_from_saved_attention_slots() {
    let mut q = AttentionQueue::default();
    let object = node("shell");
    q.enqueue(&object, 1, 0);
    let data = ClanData {
        terminals: vec![Terminal {
            handle: "shell".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut snapshot = ClanSnapshot::default();
    snapshot.objects.push(object);
    assert!(q.reconcile(Some(&data), &snapshot));
    assert!(q.ordered_entries().is_empty());
}

#[test]
fn failed_run_attention_is_per_run_and_acknowledges_without_hiding_other_reports() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    save_report(dir.path(), "coordinator", "question", 10);
    let mut data = ClanData::default();
    for run in ["one", "two"] {
        data.runs
            .push(serde_json::from_value(serde_json::json!({"id":run})).unwrap());
        data.tasks.insert(
            run.into(),
            vec![
                serde_json::from_value(serde_json::json!({
                    "id":format!("task-{run}"), "status":"failed", "completed_at":10
                }))
                .unwrap(),
            ],
        );
    }
    let snapshot = ClanSnapshot::build(&data, 60 * 60_000 + 10);
    let mut queue = AttentionQueue::load(path.clone());
    queue.refresh_reports(&data, &snapshot, None).unwrap();
    assert_eq!(queue.ordered_entries().len(), 3);
    assert!(queue.acknowledge(&NodeId("run-failures:one".into())));
    let mut queue = AttentionQueue::load(path);
    queue.refresh_reports(&data, &snapshot, None).unwrap();
    assert_eq!(queue.ordered_entries().len(), 2);
    assert!(
        queue
            .ordered_entries()
            .iter()
            .any(|e| e.node_id == "term:coordinator")
    );
    assert!(
        queue
            .ordered_entries()
            .iter()
            .any(|e| e.failure_run() == Some("two"))
    );
}

#[test]
fn expired_envoy_asks_leave_the_queue_and_the_envoys_needs_input() {
    let dir = tempfile::tempdir().unwrap();
    let report = crate::agent_reports::envoy::ask_report(
        "Ship it?",
        serde_json::json!({"thread": "C123:1791300000.000001"}),
        1,
    );
    let id = report.id.clone();
    let store_path = dir.path().join(crate::agent_reports::FILE);
    crate::agent_reports::Store::open(&store_path)
        .unwrap()
        .accept(report)
        .unwrap();
    let data = ClanData {
        terminals: vec![crate::orca::Terminal {
            handle: "envoy".into(),
            connected: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut queue = AttentionQueue::load(dir.path().join(FILE));
    for expired in [false, true] {
        if expired {
            crate::agent_reports::Store::open(&store_path)
                .unwrap()
                .expire(&id, crate::agent_reports::ExpiryReason::Idle, None, 2)
                .unwrap();
        }
        let mut snapshot = ClanSnapshot::build(&data, 10);
        for node in &mut snapshot.nodes {
            node.kind = NodeKind::Envoy;
        }
        queue.refresh_reports(&data, &snapshot, None).unwrap();
        snapshot.apply_reports(queue.ordered_entries());
        let waiting = |state| (state == NodeState::NeedsInput) != expired;
        assert!(waiting(
            snapshot.node(&NodeId::terminal("envoy")).unwrap().state
        ));
        assert!(waiting(snapshot.king().unwrap().state));
        assert_eq!(queue.ordered_entries().is_empty(), expired);
        assert_eq!(queue.expired().len(), usize::from(expired));
    }
}

#[test]
fn expired_asks_list_oldest_expiry_first_whatever_the_stored_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::agent_reports::FILE);
    let mut store = crate::agent_reports::Store::open(&path).unwrap();
    for at in [5, 3] {
        let report =
            crate::agent_reports::envoy::ask_report("Q?", serde_json::json!({"key": "k"}), at);
        store.asks.expired.push(crate::agent_reports::ExpiredAsk {
            report,
            meta: crate::agent_reports::AskMeta::at(at),
            expired_at_ms: at,
            reason: crate::agent_reports::ExpiryReason::Superseded,
            note: None,
            absorbed: true,
        });
    }
    store.save().unwrap();
    drop(store);
    let queue = AttentionQueue::load(dir.path().join(FILE));
    let order: Vec<_> = queue.expired().iter().map(|e| e.expired_at_ms).collect();
    assert_eq!(order, [3, 5]);
}

const DAY: i64 = crate::wrap_up::DAY_MS;
const MINUTE: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE;

/// A clean, fresh terminal poll at `now` listing `live` handles.
fn fresh_poll(live: &[&str], now: i64) -> ClanData {
    ClanData {
        terminals: live
            .iter()
            .map(|handle| Terminal {
                handle: (*handle).into(),
                connected: true,
                ..Default::default()
            })
            .collect(),
        polled_at_ms: now,
        terminals_polled_at_ms: Some(now),
        fresh_at_ms: Some(now),
        ..Default::default()
    }
}

fn refresh(q: &mut AttentionQueue, data: &ClanData) {
    q.refresh_reports(data, &ClanSnapshot::build(data, data.polled_at_ms), None)
        .unwrap();
}

/// Whether each node's report is still unacknowledged, in `nodes` order.
fn pending(dir: &std::path::Path, nodes: &[&str]) -> Vec<bool> {
    let store = crate::agent_reports::Store::open(&dir.join(crate::agent_reports::FILE)).unwrap();
    nodes
        .iter()
        .map(|node| {
            store
                .reports
                .iter()
                .any(|r| r.node_id == *node && !r.acknowledged)
        })
        .collect()
}

/// `data` with runs whose tasks failed long ago, so each run keeps one failure report.
fn with_failed_runs(mut data: ClanData, runs: &[&str]) -> ClanData {
    for run in runs {
        data.runs.push(
            serde_json::from_value(serde_json::json!({"id": run, "objective": run})).unwrap(),
        );
        data.tasks.insert(
            (*run).into(),
            vec![
                serde_json::from_value(serde_json::json!({
                    "id": "t", "status": "failed", "completed_at": 1000, "result": "tests failed"
                }))
                .unwrap(),
            ],
        );
    }
    data
}

#[test]
fn a_restore_survives_reload_and_never_rearchives() {
    use needs::{ArchiveReason, Reporter};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let now = 40 * DAY;
    save_report(dir.path(), "gone", "question", now - 2 * DAY);
    let mut q = AttentionQueue::load(path.clone());
    let report = q.ordered_entries()[0].report.clone().unwrap();
    let data = fresh_poll(&["here"], now);
    let closed = Reporter::of(&ClanSnapshot::build(&data, now), &report.node_id);
    assert_eq!(
        q.restores().archive_reason(&report, closed, now),
        Some(ArchiveReason::Closed)
    );
    q.restore_archived(&report.id, now).unwrap();

    let mut q = AttentionQueue::load(path.clone());
    let later = now + 40 * DAY;
    assert_eq!(q.restores().archive_reason(&report, closed, later), None);
    for t in [later, later + 11 * MINUTE] {
        refresh(&mut q, &fresh_poll(&["here"], t));
    }
    assert_eq!(
        pending(dir.path(), &["term:gone"]),
        [true],
        "retention spares it"
    );

    // A newer report from the same dwarf replaces it under a new id and archives again.
    save_report(dir.path(), "gone", "question", later);
    q.reload_reports().unwrap();
    let newer = q.ordered_entries()[0].report.clone().unwrap();
    assert_ne!(newer.id, report.id);
    assert_eq!(
        q.restores().archive_reason(&newer, closed, later),
        Some(ArchiveReason::Closed)
    );
    q.restore_archived(&newer.id, later).unwrap();
    let saved: std::collections::BTreeMap<String, i64> =
        serde_json::from_str(&fs::read_to_string(dir.path().join(restores::FILE)).unwrap())
            .unwrap();
    assert_eq!(
        saved.into_keys().collect::<Vec<_>>(),
        [newer.id],
        "the replaced report's id is pruned"
    );
}

#[test]
fn an_unreadable_restores_file_is_kept_and_turns_retention_off() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(restores::FILE);
    fs::write(&file, "{not json").unwrap();
    save_report(dir.path(), "gone", "question", 0);
    let mut q = AttentionQueue::load(dir.path().join(FILE));
    let id = q.ordered_entries()[0].report.as_ref().unwrap().id.clone();
    let error = q.restore_archived(&id, 1).unwrap_err().to_string();
    assert!(error.contains("not overwriting"), "{error}");
    for t in [40 * DAY, 40 * DAY + 11 * MINUTE] {
        refresh(&mut q, &fresh_poll(&["here"], t));
    }
    assert_eq!(pending(dir.path(), &["term:gone"]), [true]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "{not json");
}

#[test]
fn archived_reports_are_acknowledged_after_the_retention() {
    let dir = tempfile::tempdir().unwrap();
    let start = crate::whip::rules::failures::ATTENTION_AFTER_MS + 1000;
    let now = start + 33 * DAY;
    let last = now + 17 * MINUTE;
    // "busy" is listed as a plain terminal, so the snapshot has no node for it.
    let poll = |live: &[&str], t: i64| {
        let mut data = with_failed_runs(fresh_poll(live, t), &["old", "young"]);
        data.terminals.push(Terminal {
            handle: "busy".into(),
            connected: true,
            ..Default::default()
        });
        data.plain_commands
            .insert("busy".into(), "npm run dev".into());
        data
    };
    let mut q = AttentionQueue::load(dir.path().join(FILE));
    // Run failures come from the real path, 20 minutes apart.
    refresh(
        &mut q,
        &with_failed_runs(fresh_poll(&["alive"], start), &["old"]),
    );
    refresh(&mut q, &poll(&["alive"], start + 20 * MINUTE));
    for (handle, kind, at) in [
        ("gone-old", "question", now - 30 * DAY),
        ("gone-young", "question", now - 29 * DAY),
        ("alive", "done", now - 40 * DAY),
        // Exactly 30 days, and a millisecond short, at the poll that acknowledges.
        ("edge-in", "question", last - 30 * DAY),
        ("edge-out", "question", last - 30 * DAY + 1),
        ("ancient", "question", now - 40 * DAY),
        ("busy", "question", now - 40 * DAY),
    ] {
        save_report(dir.path(), handle, kind, at);
    }
    q.reload_reports().unwrap();
    let nodes = [
        "term:gone-old",
        "term:gone-young",
        "term:alive",
        "run-failures:old",
        "run-failures:young",
        "term:edge-in",
        "term:edge-out",
        "term:ancient",
        "term:busy",
    ];
    assert_eq!(pending(dir.path(), &nodes), [true; 9]);

    // A list that proves nothing never acknowledges, even 11 minutes after a fresh one.
    let mut truncated = poll(&["alive"], 0);
    truncated.terminals_truncated = true;
    let mut failing = poll(&["alive"], 0);
    failing.failed_polls = 1;
    let mut stale = poll(&["alive"], 0);
    stale.fresh_at_ms = Some(-2 * MINUTE);
    let mut t = now - 3 * HOUR_MS;
    for untrusted in [truncated, failing, stale, poll(&[], 0)] {
        refresh(&mut q, &poll(&["alive"], t));
        let at = t + 11 * MINUTE;
        let fresh_at = untrusted.fresh_at_ms.map(|f| f + at);
        refresh(
            &mut q,
            &ClanData {
                polled_at_ms: at,
                terminals_polled_at_ms: Some(at),
                fresh_at_ms: fresh_at,
                ..untrusted
            },
        );
        t += 30 * MINUTE;
    }
    assert_eq!(pending(dir.path(), &nodes), [true; 9]);

    refresh(&mut q, &poll(&["alive"], now - 1));
    assert!(pending(dir.path(), &nodes)[3], "33 days less a millisecond");
    refresh(&mut q, &poll(&["alive"], now));
    assert!(!pending(dir.path(), &nodes)[3], "33 days");
    refresh(&mut q, &poll(&["alive"], now + 5 * MINUTE));
    assert!(pending(dir.path(), &nodes)[0], "one poll can be partial");
    // Seen live again: the settle restarts.
    refresh(&mut q, &poll(&["alive", "gone-old"], now + 6 * MINUTE));
    refresh(&mut q, &poll(&["alive"], now + 7 * MINUTE));
    refresh(&mut q, &poll(&["alive"], now + 16 * MINUTE));
    assert!(pending(dir.path(), &nodes)[0]);
    refresh(&mut q, &poll(&["alive"], last));
    assert_eq!(
        pending(dir.path(), &nodes),
        [false, true, true, false, true, false, true, false, true],
        "a live dwarf's done report, a listed terminal's report and younger ones stay"
    );
    let history = crate::history::History::new(dir.path()).read().unwrap();
    assert!(
        history
            .events
            .iter()
            .any(|e| e.kind == crate::history::Kind::Acknowledged)
    );
}

#[test]
fn dismissing_an_archived_report_acknowledges_only_that_report() {
    let dir = tempfile::tempdir().unwrap();
    save_report(dir.path(), "gone", "question", 0);
    save_report(dir.path(), "other", "question", 0);
    let mut q = AttentionQueue::load(dir.path().join(FILE));
    let id = q
        .ordered_entries()
        .iter()
        .filter_map(|e| e.report.as_ref())
        .find(|r| r.node_id == "term:gone")
        .unwrap()
        .id
        .clone();
    q.dismiss_archived(&id).unwrap();
    assert_eq!(
        pending(dir.path(), &["term:gone", "term:other"]),
        [false, true]
    );
    assert!(q.ordered_entries().iter().all(|e| e.node_id != "term:gone"));
}

#[test]
fn a_bot_keeps_one_report_that_needs_karl_without_a_live_dwarf() {
    use crate::agent_reports::Report;
    let dir = tempfile::tempdir().unwrap();
    let mut q = AttentionQueue::load(dir.path().join(FILE));
    let report = |node_id: &str, summary: &str, at_ms: i64| {
        Box::new(Report {
            id: format!("{node_id}:{at_ms}"),
            at_ms,
            kind: "todo".into(),
            summary: summary.into(),
            url: None,
            action: None,
            action_type: None,
            snoozed_until_ms: None,
            origin: Default::default(),
            node_id: node_id.into(),
            label: "Pylon watch".into(),
            acknowledged: false,
            from_ask: false,
            agent_inputs: Vec::new(),
            envoy: None,
        })
    };
    let bot = "bot:pylon-watch";
    let other = "bot:pylon-watch:access";
    assert!(
        q.change_bot_report(other, BotChange::Replace(report(other, "signed out", 1)))
            .unwrap()
    );
    assert!(
        q.change_bot_report(bot, BotChange::Replace(report(bot, "2 issues", 1)))
            .unwrap()
    );
    assert!(
        !q.change_bot_report(bot, BotChange::Replace(report(bot, "2 issues", 2)))
            .unwrap(),
        "an unchanged report isn't put up again"
    );
    assert!(
        q.change_bot_report(bot, BotChange::Replace(report(bot, "3 issues", 3)))
            .unwrap()
    );
    let summaries = |q: &AttentionQueue| -> Vec<String> {
        q.ordered_entries()
            .iter()
            .filter_map(|e| e.report.as_ref())
            .map(|r| r.summary.clone())
            .collect()
    };
    let mut shown = summaries(&q);
    shown.sort();
    assert_eq!(shown, ["3 issues", "signed out"], "one report per bot node");
    assert!(q.ordered_entries().iter().all(Entry::synthetic));

    let current = q
        .ordered_entries()
        .iter()
        .find_map(|e| e.report.clone().filter(|r| r.node_id == bot))
        .unwrap();
    let gone = needs::Reporter {
        live: Some(false),
        envoy: false,
    };
    let month = 30 * 86_400_000;
    assert!(needs::report_needs_karl(
        &current,
        gone,
        current.at_ms + month
    ));
    assert_eq!(
        needs::archive_reason(&current, gone, current.at_ms + month),
        None
    );

    assert!(
        !q.change_bot_report(bot, BotChange::Refresh("1 issue".into()))
            .unwrap()
    );
    let refreshed = q
        .ordered_entries()
        .iter()
        .find_map(|e| e.report.clone().filter(|r| r.node_id == bot))
        .unwrap();
    assert_eq!(
        (refreshed.id, refreshed.summary.as_str()),
        (current.id, "1 issue")
    );

    q.change_bot_report(bot, BotChange::Clear).unwrap();
    q.change_bot_report(bot, BotChange::Clear).unwrap();
    assert_eq!(summaries(&q), ["signed out"]);
    assert!(
        !q.change_bot_report(bot, BotChange::Refresh("0 issues".into()))
            .unwrap()
            && summaries(&q) == ["signed out"],
        "a cleared report isn't brought back by a refresh"
    );
}
