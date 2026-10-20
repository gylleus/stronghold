use super::*;
use crate::orca::Terminal;

fn node(name: &str) -> Node {
    Node {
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
        .map(|e| (e.label.as_str(), e.slot))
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
