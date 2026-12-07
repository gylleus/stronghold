use std::collections::{BTreeSet, HashSet};

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

use super::FarmView;
use super::layout::*;
use super::motion::{along, route};
use crate::model::{
    ClanSnapshot, Edge, EdgeKind, Node, NodeId, NodeKind, NodeState, RunSummary, TaskCounts,
};
use crate::orca::{DispatchStatus, WorkerState, WorkerTerminalState};

const RECT: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1280.0, 800.0));

pub(super) fn id(s: &str) -> NodeId {
    NodeId(s.to_string())
}

pub(super) fn node(name: &str, kind: NodeKind, run: Option<&str>, state: NodeState) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: id(name),
        kind,
        label: name.to_string(),
        terminal_handle: None,
        live: true,
        run_id: run.map(str::to_string),
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: Some(format!("/x/orca/workspaces/repo-{name}/wt")),
        branch: None,
        last_output_ms: None,
        preview: None,
        state,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

pub(super) fn run(name: &str, completed: usize, total: usize) -> RunSummary {
    RunSummary {
        id: name.into(),
        objective: Some(format!("Objective {name}")),
        coordinator: Some(id(&format!("{name}-coord"))),
        task_counts: (total > 0).then(|| TaskCounts {
            completed,
            pending: total - completed,
            ..TaskCounts::default()
        }),
    }
}

/// The King, run "r1" with a coordinator and one worker per state, a loose terminal.
pub(super) fn snapshot() -> ClanSnapshot {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("r1", 1, 4)];
    s.nodes
        .push(node("king", NodeKind::King, None, NodeState::Working));
    s.nodes.push(node(
        "r1-coord",
        NodeKind::Coordinator,
        Some("r1"),
        NodeState::Working,
    ));
    for (name, state) in [
        ("working", NodeState::Working),
        ("idle", NodeState::Idle),
        ("waiting", NodeState::NeedsInput),
        ("stalled", NodeState::Stalled),
        ("done", NodeState::Done),
        ("failed", NodeState::Failed),
    ] {
        s.nodes
            .push(node(name, NodeKind::Worker, Some("r1"), state));
    }
    s.nodes
        .push(node("loose", NodeKind::Terminal, None, NodeState::Idle));
    s
}

fn scene_with(snapshot: &ClanSnapshot, hidden: &BTreeSet<NodeId>, pr: &[&str]) -> Scene {
    let pr_ready: HashSet<NodeId> = pr.iter().map(|p| id(p)).collect();
    let input = FarmInput {
        attention: &[],
        snapshot,
        hidden,
        pr_ready: &pr_ready,
        building: &HashSet::new(),
        now_ms: 0,
    };
    layout(&input, RECT)
}

pub(super) fn scene(snapshot: &ClanSnapshot) -> Scene {
    scene_with(snapshot, &BTreeSet::new(), &[])
}

pub(super) fn dwarf<'a>(scene: &'a Scene, name: &str) -> &'a Dwarf {
    scene
        .dwarf(&id(name))
        .unwrap_or_else(|| panic!("{name} is drawn"))
}

fn tunnel_of(scene: &Scene, name: &str) -> usize {
    match dwarf(scene, name).spot {
        Spot::Mouth(ref t, _) | Spot::Chamber(ref t, _) => scene
            .tunnels
            .iter()
            .position(|u| &u.key == t)
            .expect("its tunnel is drawn"),
        ref other => panic!("{name} is not in a tunnel: {other:?}"),
    }
}

#[test]
fn king_has_a_regular_body_and_stands_on_the_throne_hall_floor() {
    let scene = scene(&snapshot());
    let king = dwarf(&scene, "king");
    assert_eq!(king.size, dwarf(&scene, "working").size);
    assert_eq!(
        crate::ui::dwarf::Role::King.scale(),
        crate::ui::dwarf::Role::Miner.scale()
    );
    let foot = king.pos.y + king.size / 2.0;
    assert!((scene.throne_hall.bottom() - foot - 0.9 * king.size).abs() < 0.01);
}

#[test]
fn finished_dwarves_only_visit_the_treasury_for_review_work() {
    for kind in [NodeKind::Worker, NodeKind::Coordinator, NodeKind::Terminal] {
        for state in [NodeState::Done, NodeState::Idle] {
            for pr in [false, true] {
                let mut s = ClanSnapshot::default();
                s.runs = vec![run("r1", 0, 0)];
                let run = (kind != NodeKind::Terminal).then_some("r1");
                let mut n = node("finished", kind, run, state);
                n.terminal_handle = Some("open-terminal".into());
                s.nodes.push(n);
                let scene = scene_with(&s, &BTreeSet::new(), if pr { &["finished"] } else { &[] });
                let dwarf = dwarf(&scene, "finished");
                if pr && kind != NodeKind::Worker {
                    assert!(matches!(dwarf.spot, Spot::Storage(_)));
                    assert_eq!(dwarf.pose, Pose::Carry);
                    assert_eq!(dwarf.mark, Some(Mark::PrReady));
                    assert_eq!(scene.pr_ready, 1);
                } else {
                    let key = if kind == NodeKind::Terminal {
                        TunnelKey::Repo("repo-finished".into())
                    } else {
                        TunnelKey::Run("r1".into())
                    };
                    let expected = if kind == NodeKind::Coordinator {
                        Spot::Mouth(key, 0)
                    } else {
                        Spot::Chamber(key, 0)
                    };
                    assert_eq!(dwarf.spot, expected, "{kind:?} {state:?} pr={pr}");
                    assert_eq!(dwarf.pose, Pose::Sleep);
                    assert_eq!(dwarf.mark, Some(Mark::Sleep));
                    assert_eq!(scene.pr_ready, 0);
                }
            }
        }
    }
}

#[test]
fn state_picks_the_place() {
    use Home::*;
    use NodeState::*;
    let agents = [
        NodeKind::Coordinator,
        NodeKind::Attendant,
        NodeKind::Worker,
        NodeKind::Terminal,
    ];
    for kind in agents {
        let post = if matches!(kind, NodeKind::Coordinator | NodeKind::Attendant) {
            Mouth
        } else {
            Chamber
        };
        for pr in [false, true] {
            assert_eq!(home(kind, NeedsInput, pr), Landing, "{kind:?}");
            let resting = if pr && kind != NodeKind::Worker {
                Storage
            } else {
                post
            };
            for state in [Working, Done, Idle] {
                assert_eq!(home(kind, state, pr), resting, "{kind:?} {state:?}");
            }
            for state in [Stalled, Failed] {
                assert_eq!(home(kind, state, pr), post, "{kind:?} {state:?}");
            }
        }
    }
    for state in [Working, Idle, NeedsInput, Stalled, Done, Failed] {
        assert_eq!(home(NodeKind::King, state, false), King);
        assert_eq!(home(NodeKind::Subagent, state, false), Trail);
    }
}

#[test]
fn state_picks_pose_and_mark() {
    use NodeState::*;
    let worker = |state| {
        pose(
            NodeKind::Worker,
            state,
            home(NodeKind::Worker, state, false),
        )
    };
    assert_eq!(worker(Working), Pose::Dig);
    assert_eq!(worker(Idle), Pose::Sleep);
    assert_eq!(worker(Stalled), Pose::Sleep);
    assert_eq!(worker(NeedsInput), Pose::Wait);
    assert_eq!(worker(Done), Pose::Sleep);
    assert_eq!(worker(Failed), Pose::Failed);
    let coord = pose(NodeKind::Coordinator, Working, Home::Mouth);
    assert_eq!(coord, Pose::Stand, "coordinators stand at the mouth");
    assert_eq!(mark(Idle, false), Some(Mark::Sleep));
    assert_eq!(
        mark(Stalled, false),
        Some(Mark::Stalled),
        "stalled differs from idle"
    );
    assert_eq!(mark(NeedsInput, false), Some(Mark::Alert));
    assert_eq!(mark(Failed, false), Some(Mark::Failed));
    assert_eq!(mark(Done, false), Some(Mark::Sleep));
    assert_eq!(mark(Done, true), Some(Mark::PrReady));
    assert_eq!(mark(Idle, true), Some(Mark::PrReady));
    assert_eq!(mark(Working, false), None);
}

#[test]
fn dwarves_go_where_their_state_says() {
    let scene = scene(&snapshot());
    let t = tunnel_of(&scene, "r1-coord");
    let tunnel = &scene.tunnels[t];
    assert_eq!(tunnel.key, TunnelKey::Run("r1".into()));

    let king = dwarf(&scene, "king");
    assert_eq!(king.spot, Spot::King);
    assert!(scene.throne_hall.contains(king.pos));

    let coord = dwarf(&scene, "r1-coord");
    assert!(matches!(coord.spot, Spot::Mouth(..)));
    assert_eq!(coord.tag, None, "its tunnel's label names it");
    assert_eq!(dwarf(&scene, "working").tag.as_deref(), Some("working"));
    assert!(
        tunnel.chamber.contains(coord.pos),
        "inside the gallery mouth"
    );

    for name in ["working", "idle", "stalled", "done", "failed"] {
        let a = dwarf(&scene, name);
        assert!(matches!(a.spot, Spot::Chamber(..)), "{name}");
        assert_eq!(tunnel_of(&scene, name), t, "{name}");
        assert!(tunnel.chamber.contains(a.pos), "{name} in the chamber");
    }
    assert!(
        dwarf(&scene, "working").facing_right,
        "diggers face the dig face"
    );
    let (working, idle) = (dwarf(&scene, "working").pos, dwarf(&scene, "idle").pos);
    assert!(
        working.x > dwarf(&scene, "stalled").pos.x && working.x >= idle.x,
        "diggers at the face, sleepers behind them"
    );

    let waiting = dwarf(&scene, "waiting");
    assert_eq!(waiting.spot, Spot::Landing(0));
    assert!(waiting.pos.y < scene.surface_y, "on the surface");
    assert!(scene.landing.contains(waiting.pos));

    let done = dwarf(&scene, "done");
    assert_eq!(done.pose, Pose::Sleep);
    assert_eq!(done.mark, Some(Mark::Sleep));
}

#[test]
fn everyone_waiting_on_karl_shares_the_landing() {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("a", 0, 0), run("b", 0, 0)];
    s.nodes.push(node(
        "a-coord",
        NodeKind::Coordinator,
        Some("a"),
        NodeState::NeedsInput,
    ));
    s.nodes.push(node(
        "b1",
        NodeKind::Worker,
        Some("b"),
        NodeState::NeedsInput,
    ));
    s.nodes
        .push(node("t", NodeKind::Terminal, None, NodeState::NeedsInput));
    let scene = scene(&s);
    assert_eq!(
        dwarf(&scene, "a-coord").tag.as_deref(),
        Some("a-coord"),
        "a coordinator keeps its name; the objective belongs in its tooltip"
    );
    assert_eq!(dwarf(&scene, "b1").tag.as_deref(), Some("b1"));
    let spots: Vec<Spot> = ["a-coord", "b1", "t"]
        .iter()
        .map(|n| dwarf(&scene, n).spot.clone())
        .collect();
    assert_eq!(
        spots,
        [Spot::Landing(0), Spot::Landing(1), Spot::Landing(2)]
    );
    for n in ["a-coord", "b1", "t"] {
        assert!(scene.landing.contains(dwarf(&scene, n).pos), "{n}");
    }
}

#[test]
fn pr_ready_dwarves_mark_and_pile_in_storage() {
    let mut s = snapshot();
    for n in &mut s.nodes {
        if matches!(n.id.as_str(), "done" | "idle") {
            n.kind = NodeKind::Terminal;
        }
    }
    let scene = scene_with(&s, &BTreeSet::new(), &["done", "idle"]);
    assert_eq!(dwarf(&scene, "done").mark, Some(Mark::PrReady));
    let idle = dwarf(&scene, "idle");
    assert_eq!(
        idle.spot,
        Spot::Storage(0),
        "idle with a PR waits for review in storage"
    );
    assert_eq!(idle.pose, Pose::Carry);
    assert_eq!(scene.pr_ready, 2);
}

#[test]
fn one_tunnel_per_run_then_per_repo() {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("second", 0, 0), run("first", 0, 0)];
    s.nodes.push(node(
        "first-coord",
        NodeKind::Coordinator,
        Some("first"),
        NodeState::Working,
    ));
    s.nodes.push(node(
        "second-coord",
        NodeKind::Coordinator,
        Some("second"),
        NodeState::Working,
    ));
    let mut a1 = node("a1", NodeKind::Terminal, None, NodeState::Working);
    let mut a2 = node("a2", NodeKind::Terminal, None, NodeState::Idle);
    a1.worktree_path = Some("/x/orca/workspaces/alpha/one".into());
    a2.worktree_path = Some("/x/orca/workspaces/alpha/two".into());
    s.nodes.extend([a1, a2]);
    let scene = scene(&s);
    let keys: Vec<TunnelKey> = scene.tunnels.iter().map(|t| t.key.clone()).collect();
    assert_eq!(
        keys,
        [
            TunnelKey::Run("second".into()),
            TunnelKey::Run("first".into()),
            TunnelKey::Repo("alpha".into()),
            TunnelKey::RestingArea,
        ],
        "runs in run-list order, then repos"
    );
    assert_eq!(tunnel_of(&scene, "a1"), tunnel_of(&scene, "a2"));
    assert_eq!(scene.tunnels[0].label, "Objective second");
    assert_eq!(
        scene.tunnels[0].tasks, None,
        "no task counts, no progress bar"
    );
    assert!(
        scene
            .tunnels
            .windows(2)
            .all(|pair| !pair[0].chamber.intersects(pair[1].chamber))
    );
}

#[test]
fn past_dispatches_without_a_terminal_are_not_drawn() {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("r1", 1, 4)];
    s.nodes.push(node(
        "r1-coord",
        NodeKind::Coordinator,
        Some("r1"),
        NodeState::Idle,
    ));
    let past = |name: &str, state, worker_state, dispatch_status| Node {
        live: false,
        worker_state: Some(worker_state),
        dispatch_status: Some(dispatch_status),
        worker_terminal_state: Some(WorkerTerminalState::Reclaimable),
        ..node(name, NodeKind::Worker, Some("r1"), state)
    };
    s.nodes.push(past(
        "old-done",
        NodeState::Done,
        WorkerState::Succeeded,
        DispatchStatus::Completed,
    ));
    s.nodes.push(past(
        "superseded",
        NodeState::Failed,
        WorkerState::Failed,
        DispatchStatus::Failed,
    ));
    s.nodes.push(Node {
        live: false,
        dispatch_status: Some(DispatchStatus::Dispatched),
        ..node("lost", NodeKind::Worker, Some("r1"), NodeState::Failed)
    });
    s.nodes.push(Node {
        live: false,
        worker_terminal_state: Some(WorkerTerminalState::Released),
        released_at_ms: Some(0),
        parked_at_ms: None,
        ..node("released", NodeKind::Worker, Some("r1"), NodeState::Done)
    });
    let scene = scene(&s);
    assert!(
        scene.dwarf(&id("old-done")).is_none(),
        "no done without a terminal"
    );
    assert!(scene.dwarf(&id("superseded")).is_none());
    assert_eq!(
        dwarf(&scene, "lost").pose,
        Pose::Failed,
        "an open dispatch that lost its terminal stays, failed"
    );
    assert!(
        scene.dwarf(&id("released")).is_some(),
        "released ones fade out"
    );
}

#[test]
fn a_finished_run_without_workers_has_no_tunnel() {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("over", 1, 1), run("ongoing", 2, 2)];
    let mut coord = node(
        "over-coord",
        NodeKind::Coordinator,
        Some("over"),
        NodeState::Idle,
    );
    coord.label = "Other work".into();
    coord.worktree_path = Some("/x/orca/workspaces/alpha/one".into());
    s.nodes.push(coord);
    s.nodes.push(node(
        "ongoing-coord",
        NodeKind::Coordinator,
        Some("ongoing"),
        NodeState::Idle,
    ));
    s.nodes.push(node(
        "w",
        NodeKind::Worker,
        Some("ongoing"),
        NodeState::Idle,
    ));
    let scene = scene(&s);
    let keys: Vec<TunnelKey> = scene.tunnels.iter().map(|t| t.key.clone()).collect();
    assert_eq!(
        keys,
        [
            TunnelKey::Run("ongoing".into()),
            TunnelKey::Repo("alpha".into()),
            TunnelKey::RestingArea,
        ],
        "a finished run's coordinator digs in its repo's tunnel; one with a worker keeps its own"
    );
    let c = dwarf(&scene, "over-coord");
    assert!(matches!(c.spot, Spot::Chamber(TunnelKey::Repo(ref r), _) if r == "alpha"));
    assert_eq!(c.tag.as_deref(), Some("Other work"));
}

#[test]
fn task_progress_keeps_galleries_on_their_level() {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("early", 0, 4), run("late", 4, 4)];
    s.nodes.push(node(
        "e",
        NodeKind::Worker,
        Some("early"),
        NodeState::Working,
    ));
    s.nodes.push(node(
        "l",
        NodeKind::Worker,
        Some("late"),
        NodeState::Working,
    ));
    // A view with height to spare under the rooms.
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 1400.0));
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &HashSet::new(),
        now_ms: 0,
    };
    let scene = layout(&input, rect);
    let (early, late) = (&scene.tunnels[0], &scene.tunnels[1]);
    assert_eq!(early.progress, Some(0.0));
    assert_eq!(late.progress, Some(1.0));
    assert_eq!(early.tasks, Some((0, 4)));
    assert_eq!(late.tasks, Some((4, 4)));
    assert!(!late.chamber.intersects(early.chamber));
    assert!(late.chamber.bottom() <= rect.bottom());
    let before = scene;
    s.runs[0].task_counts.as_mut().unwrap().completed = 2;
    let after = layout(
        &FarmInput {
            attention: &[],
            snapshot: &s,
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        },
        rect,
    );
    for (a, b) in before.tunnels.iter().zip(&after.tunnels) {
        assert_eq!(a.chamber, b.chamber, "progress must not move its workspace");
    }
}

#[test]
fn subagents_trail_their_parent() {
    let mut s = snapshot();
    s.nodes
        .push(node("sub", NodeKind::Subagent, None, NodeState::Working));
    s.nodes
        .push(node("orphan", NodeKind::Subagent, None, NodeState::Working));
    s.edges.push(Edge {
        from: id("idle"),
        to: id("sub"),
        kind: EdgeKind::Subagent,
    });
    let scene = scene(&s);
    let (parent, sub) = (dwarf(&scene, "idle"), dwarf(&scene, "sub"));
    assert_eq!(sub.spot, Spot::Trail(id("idle"), 0));
    assert!(sub.size < parent.size, "smaller than its parent");
    assert!(sub.pos.x > parent.pos.x, "behind a left-facing parent");
    assert!((sub.pos - parent.pos).length() < 2.0 * parent.size);
    let parent_at = scene.dwarves.iter().position(|a| a.id == id("idle"));
    let sub_at = scene.dwarves.iter().position(|a| a.id == id("sub"));
    assert!(parent_at < sub_at, "drawn after its parent");
    assert!(matches!(dwarf(&scene, "orphan").spot, Spot::Chamber(..)));
}

#[test]
fn hidden_nodes_are_not_drawn() {
    let hidden: BTreeSet<NodeId> = [id("idle"), id("loose")].into();
    let scene = scene_with(&snapshot(), &hidden, &[]);
    assert!(scene.dwarf(&id("idle")).is_none());
    assert!(
        scene
            .tunnels
            .iter()
            .all(|t| matches!(t.key, TunnelKey::Run(_) | TunnelKey::RestingArea)),
        "the hidden terminal's tunnel goes too"
    );
}

/// About 30 agents in 6 runs plus loose terminals all fit, without dwarves on top of each other.
#[test]
fn a_big_clan_fits_without_overlap() {
    let mut s = ClanSnapshot::default();
    s.nodes
        .push(node("king", NodeKind::King, None, NodeState::Working));
    let states = [
        NodeState::Working,
        NodeState::Working,
        NodeState::Idle,
        NodeState::NeedsInput,
        NodeState::Done,
    ];
    for r in 0..6 {
        let name = format!("run{r}");
        s.runs.push(run(&name, r, 6));
        s.nodes.push(node(
            &format!("{name}-coord"),
            NodeKind::Coordinator,
            Some(&name),
            NodeState::Working,
        ));
        for (w, state) in states.iter().enumerate() {
            s.nodes.push(node(
                &format!("{name}-w{w}"),
                NodeKind::Worker,
                Some(&name),
                *state,
            ));
        }
    }
    for t in 0..3 {
        s.nodes.push(node(
            &format!("t{t}"),
            NodeKind::Terminal,
            None,
            NodeState::Working,
        ));
    }
    assert_fits(&s);
}

/// A crowd waiting on Karl and a pile of finished work grow the landing and storage.
#[test]
fn crowds_on_the_landing_and_in_storage_fit() {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("r", 0, 0)];
    for i in 0..14 {
        s.nodes.push(node(
            &format!("wait{i}"),
            NodeKind::Worker,
            Some("r"),
            NodeState::NeedsInput,
        ));
        s.nodes.push(node(
            &format!("done{i}"),
            NodeKind::Terminal,
            Some("r"),
            NodeState::Done,
        ));
    }
    let pr: Vec<String> = (0..14).map(|i| format!("done{i}")).collect();
    let pr: Vec<&str> = pr.iter().map(String::as_str).collect();
    let scene = assert_fits_with_pr(&s, &pr);
    for a in &scene.dwarves {
        let area = if a.state == NodeState::Done {
            scene.storage
        } else {
            scene.landing
        };
        assert!(
            area.contains(a.pos),
            "{} at {:?} outside {area:?}",
            a.id,
            a.pos
        );
    }
    assert!(scene.storage.bottom() < scene.gallery.top());
}

/// Lays `s` out and checks every dwarf is drawn inside the view and none sit on each other.
fn assert_fits(s: &ClanSnapshot) -> Scene {
    assert_fits_with_pr(s, &[])
}

fn assert_fits_with_pr(s: &ClanSnapshot, pr: &[&str]) -> Scene {
    let scene = scene_with(s, &BTreeSet::new(), pr);
    assert_eq!(
        scene.dwarves.len() + scene.landing_overflow.len(),
        s.nodes.len()
    );
    for a in &scene.dwarves {
        let cell = Rect::from_center_size(a.pos, Vec2::splat(a.size));
        assert!(
            RECT.expand(1.0).contains_rect(cell),
            "{} at {:?}",
            a.id,
            a.pos
        );
    }
    for (i, a) in scene.dwarves.iter().enumerate() {
        for b in &scene.dwarves[i + 1..] {
            let d = (a.pos - b.pos).abs();
            let apart = (a.size + b.size) / 2.0 - 1.0;
            assert!(d.x >= apart || d.y >= apart, "{} overlaps {}", a.id, b.id);
        }
    }
    scene
}

#[test]
fn walking_routes_use_the_shared_ladder_and_entrance() {
    let scene = scene(&snapshot());
    let worker = dwarf(&scene, "working");
    let t = &scene.tunnels[tunnel_of(&scene, "working")];
    let to = pos2(
        scene.landing.center().x,
        scene.surface_y - scene.cell() / 2.0,
    );
    let path = route(worker.pos, to, &worker.spot, &Spot::Landing(0), &scene);
    assert_eq!(along(&path, 0.0).0, worker.pos);
    assert_eq!(along(&path, 1.0).0, to);
    assert!(path.contains(&pos2(
        scene.work_ladder().center().x,
        scene.gallery.center().y
    )));
    assert!(path.contains(scene.upper_shaft(&Spot::Landing(0)).last().unwrap()));
    for leg in path.windows(2) {
        assert!(
            leg[0].x == leg[1].x || leg[0].y == leg[1].y,
            "axis-aligned galleries and ladders"
        );
        let mid = leg[0].lerp(leg[1], 0.5);
        if mid.y > scene.gallery.bottom() && mid.y < t.chamber.top() {
            assert!(
                scene.work_ladder().contains(mid)
                    || scene
                        .tunnels
                        .iter()
                        .any(|t| scene.tunnel_ladder(t).contains(mid))
                    || scene.access_galleries().iter().any(|r| r.contains(mid)),
                "travel follows the local ladder and access passage"
            );
        }
    }
    let back = route(to, worker.pos, &Spot::Landing(0), &worker.spot, &scene);
    assert_eq!(back, path.iter().copied().rev().collect::<Vec<_>>());
}

#[test]
fn dwarves_walk_and_climb_then_arrive_in_their_work_pose() {
    use crate::ui::dwarf::{Action, pose};
    let scene = scene(&snapshot());
    let worker = dwarf(&scene, "working");
    assert_eq!(
        super::dwarf_action(worker, true, false, false),
        Action::Walk
    );
    assert_eq!(
        super::dwarf_action(worker, true, true, false),
        Action::Carry
    );
    assert_eq!(
        super::dwarf_action(worker, false, false, false),
        Action::Mine
    );
    let climbing = pose(Action::Climb, 0.4);
    assert!(climbing.stowed);
    assert_ne!(climbing.stride, 0.0, "feet climb the rungs");
    assert!(
        climbing.arm < -1.0 && climbing.back_arm < -1.0,
        "hands reach up"
    );
    assert!(!climbing.nugget);
}

#[test]
fn a_state_change_walks_the_dwarf_over() {
    let mut farm = FarmView::new();
    let mut s = snapshot();
    let before = scene(&s);
    farm.advance(&before, 0.0);
    let start = dwarf(&before, "idle").pos;

    s.nodes
        .iter_mut()
        .find(|n| n.id == id("idle"))
        .unwrap()
        .state = NodeState::NeedsInput;
    let after = scene(&s);
    let target = dwarf(&after, "idle").pos;
    let at = |farm: &mut FarmView, t: f64| {
        let placed = farm.advance(&after, t);
        let i = after
            .dwarves
            .iter()
            .position(|a| a.id == id("idle"))
            .unwrap();
        placed[i]
    };
    let first = at(&mut farm, 10.0);
    assert!(
        first.pos.distance(start) < 0.001,
        "sets off from where it was"
    );
    assert!(first.heading.is_some());
    let mid = at(&mut farm, 10.4);
    assert!(mid.pos != start && mid.pos != target, "on its way");
    let end = at(&mut farm, 20.0);
    assert_eq!(end.pos, target);
    assert_eq!(end.heading, None, "arrived");
    // Unchanged dwarves never walked.
    let i = after
        .dwarves
        .iter()
        .position(|a| a.id == id("working"))
        .unwrap();
    assert_eq!(farm.advance(&after, 20.0)[i].heading, None);
}

#[test]
fn a_resize_moves_dwarves_without_walking() {
    let mut farm = FarmView::new();
    let s = snapshot();
    farm.advance(&scene(&s), 0.0);
    let pr_ready = HashSet::new();
    let hidden = BTreeSet::new();
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &hidden,
        pr_ready: &pr_ready,
        building: &HashSet::new(),
        now_ms: 0,
    };
    let smaller = layout(&input, Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0)));
    assert!(
        farm.advance(&smaller, 1.0)
            .iter()
            .all(|p| p.heading.is_none())
    );
}

/// Hovering the Ledger's chamber shows its count and newest entries.
#[test]
fn hovering_the_ledger_chamber_lists_its_newest_entries() {
    use eframe::egui::{self, Event};
    let s = snapshot();
    let mut clan = crate::ui::clan_view::ClanView::new();
    clan.sync(&s);
    let mut farm = FarmView::new();
    farm.set_ledger(crate::ledger::Shelf {
        count: 2,
        newest: vec![crate::ledger::Entry {
            path: "stronghold/Setup gotchas.md".into(),
            title: "Setup gotchas".into(),
            folder: "stronghold".into(),
            kind: Some("finding".into()),
            modified_ms: 0,
        }],
    });
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |events: Vec<Event>, farm: &mut FarmView| {
        time += 0.25;
        let input = egui::RawInput {
            screen_rect: Some(RECT),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut rect = Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            rect = ui.available_rect_before_wrap();
            farm.show(ui, &s, &mut clan);
        });
        output.textures_delta.clear();
        (rect, output)
    };
    let texts = |output: &egui::FullOutput| {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        output.shapes.iter().for_each(|c| walk(&c.shape, &mut out));
        out
    };
    let (rect, output) = frame(vec![], &mut farm);
    assert!(texts(&output).iter().any(|t| t == "LEDGER · 2"));
    let pr_ready = HashSet::new();
    let hidden = BTreeSet::new();
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &hidden,
        pr_ready: &pr_ready,
        building: &HashSet::new(),
        now_ms: 0,
    };
    let room = layout(&input, rect).ledger.unwrap();
    frame(vec![Event::PointerMoved(room.center())], &mut farm);
    let mut shown = Vec::new();
    for _ in 0..6 {
        shown = texts(&frame(vec![], &mut farm).1);
    }
    let tooltip = shown
        .iter()
        .find(|t| t.starts_with("The Ledger:"))
        .expect("the chamber's tooltip");
    assert!(
        tooltip
            .starts_with("The Ledger: 2 entries\nNewest:\n• Setup gotchas (stronghold, finding, ")
    );
}

/// A chamber click requests the Ledger modal without touching the dock or selection.
#[test]
fn clicking_the_ledger_chamber_requests_its_modal() {
    use crate::ui::dock::{Pane, PaneLayout};
    use eframe::egui::{self, Event, PointerButton};

    let snapshot = snapshot();
    let mut clan = crate::ui::clan_view::ClanView::new();
    clan.sync(&snapshot);
    let mut farm = FarmView::new();
    let panes = PaneLayout::default();
    let saved = panes.encode().unwrap();
    let selected = snapshot.nodes[0].id.clone();
    clan.set_selected(Some(&selected));
    let mut ledger = crate::ui::ledger::LedgerModal::default();
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |events: Vec<Event>, ledger: &mut crate::ui::ledger::LedgerModal| {
        time += 1.0 / 60.0;
        let mut rect = Rect::NOTHING;
        let mut clicked = false;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                rect = ui.available_rect_before_wrap();
                let response = farm.show(ui, &snapshot, &mut clan);
                if response.open_ledger {
                    assert!(!response.clicked_empty);
                    assert!(!response.open_envoy);
                    assert!(response.clicked.is_none());
                    ledger.open_requested = true;
                    clicked = true;
                }
            },
        );
        output.textures_delta.clear();
        (rect, clicked)
    };
    let (rect, _) = frame(vec![], &mut ledger);
    assert!(!panes.contains(Pane::Ledger));
    let scene = layout(
        &FarmInput {
            attention: &[],
            snapshot: &snapshot,
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        },
        rect,
    );
    let target = scene
        .ledger
        .expect("visible chamber without Envoy at 1280×800")
        .center();
    for _ in 0..2 {
        let button = |pressed| Event::PointerButton {
            pos: target,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(target)], &mut ledger);
        frame(vec![button(true)], &mut ledger);
        assert!(frame(vec![button(false)], &mut ledger).1);
        assert!(ledger.is_open());
    }
    assert_eq!(panes.encode().unwrap(), saved);
    assert_eq!(clan.selected(), Some(selected));
    assert!(!panes.contains(Pane::Ledger));
}

/// Clicking a dwarf reports it, as clicking a node does in the clan; clicking soil reports
/// an empty click.
#[test]
fn clicking_an_dwarf_reports_it() {
    use eframe::egui::{self, Event, PointerButton};
    let s = snapshot();
    let mut clan = crate::ui::clan_view::ClanView::new();
    clan.sync(&s);
    let mut farm = FarmView::new();
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |events: Vec<Event>, farm: &mut FarmView| {
        time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(RECT),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let mut output = ctx.run_ui(input, |ui| {
            let rect = ui.available_rect_before_wrap();
            out = Some((rect, farm.show(ui, &s, &mut clan)));
        });
        output.textures_delta.clear();
        out.expect("a frame ran")
    };
    let (rect, _) = frame(vec![], &mut farm);
    let pr_ready = HashSet::new();
    let hidden = BTreeSet::new();
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &hidden,
        pr_ready: &pr_ready,
        building: &HashSet::new(),
        now_ms: 0,
    };
    let scene = layout(&input, rect);
    let target = dwarf(&scene, "working").pos;
    let soil = pos2(rect.center().x, rect.bottom() - 4.0);
    let mut responses = Vec::new();
    for at in [target, soil] {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(at)], &mut farm);
        frame(vec![button(true)], &mut farm);
        responses.push(frame(vec![button(false)], &mut farm).1);
    }
    assert_eq!(responses[0].clicked, Some(id("working")));
    assert!(!responses[0].clicked_empty);
    assert_eq!(responses[1].clicked, None);
    assert!(responses[1].clicked_empty);
}

/// Dragging a box from empty ground over a chamber selects the dwarves in it, as in the clan.
#[test]
fn dragging_a_box_selects_the_dwarves_in_it() {
    use eframe::egui::{self, Event, PointerButton};
    let s = snapshot();
    let mut clan = crate::ui::clan_view::ClanView::new();
    clan.sync(&s);
    let mut farm = FarmView::new();
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |events: Vec<Event>, farm: &mut FarmView| {
        time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(RECT),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let mut output = ctx.run_ui(input, |ui| {
            let rect = ui.available_rect_before_wrap();
            out = Some((rect, farm.show(ui, &s, &mut clan)));
        });
        output.textures_delta.clear();
        out.expect("a frame ran")
    };
    let (rect, _) = frame(vec![], &mut farm);
    let pr_ready = HashSet::new();
    let hidden = BTreeSet::new();
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &hidden,
        pr_ready: &pr_ready,
        building: &HashSet::new(),
        now_ms: 0,
    };
    let scene = layout(&input, rect);
    let chamber = scene.tunnels[tunnel_of(&scene, "working")].chamber;
    let (from, to) = (
        chamber.left_top() - vec2(4.0, 4.0),
        chamber.right_bottom() + vec2(4.0, 4.0),
    );
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![Event::PointerMoved(from)], &mut farm);
    frame(vec![button(from, true)], &mut farm);
    let mut boxed = None;
    for step in 1..=10 {
        let at = from + (to - from) * (step as f32 / 10.0);
        boxed = boxed.or(frame(vec![Event::PointerMoved(at)], &mut farm).1.boxed);
    }
    boxed = boxed.or(frame(vec![button(to, false)], &mut farm).1.boxed);
    let (hits, additive) = boxed.expect("the box was released");
    assert!(!additive);
    let hits: BTreeSet<NodeId> = hits.into_iter().collect();
    let expected: BTreeSet<NodeId> = ["working", "idle", "stalled", "done", "failed", "r1-coord"]
        .iter()
        .map(|n| id(n))
        .collect();
    assert_eq!(hits, expected);
}

/// A broadcast grows from the King to the farthest corner, a status report closes in from
/// there to him, and both are gone after; a dwarf hops only while the ring is on it.
#[test]
fn ripples_spread_and_dwarves_hop_as_they_pass() {
    use super::{Pulse, hop, ripple_radius};
    let out = |t| ripple_radius(Pulse::Broadcast, t, 1000.0);
    assert_eq!(out(-0.1), None);
    assert_eq!(out(0.0), Some(0.0));
    let early = out(0.3).unwrap();
    let late = out(1.5).unwrap();
    assert!(0.0 < early && early < late && late < 1000.0);
    assert_eq!(out(5.0), None);
    let inward = |t| ripple_radius(Pulse::StatusReport, t, 1000.0);
    assert_eq!(inward(0.0), Some(1000.0));
    let early = inward(0.3).unwrap();
    let late = inward(1.5).unwrap();
    assert!(1000.0 > early && early > late && late > 0.0);
    assert_eq!(inward(5.0), None);
    assert_eq!(hop(300.0, 300.0, 40.0, 8.0), 8.0, "the ring is on it");
    assert_eq!(hop(300.0, 280.0, 40.0, 8.0), 4.0);
    assert_eq!(hop(300.0, 100.0, 40.0, 8.0), 0.0, "not reached yet");
}

/// Dwarves present when the farm opens are placed; one that appears later walks out of the
/// Throne hall.
#[test]
fn new_dwarves_emerge_from_the_king() {
    let mut farm = FarmView::new();
    let mut s = snapshot();
    let first = scene(&s);
    assert!(
        farm.advance(&first, 0.0)
            .iter()
            .all(|p| p.heading.is_none()),
        "everyone already there is placed"
    );
    s.nodes.push(node(
        "hatchling",
        NodeKind::Worker,
        Some("r1"),
        NodeState::Working,
    ));
    let after = scene(&s);
    let i = after
        .dwarves
        .iter()
        .position(|a| a.id == id("hatchling"))
        .unwrap();
    let placed = farm.advance(&after, 1.0);
    assert!(placed[i].heading.is_some(), "walks");
    assert!(
        after
            .throne_hall
            .expand(after.cell())
            .contains(placed[i].pos),
        "from the throne hall"
    );
    assert_eq!(
        farm.advance(&after, 10.0)[i].pos,
        dwarf(&after, "hatchling").pos
    );
}

/// Plants stand on the surface past the landing, in order and apart, the same every frame;
/// the sky's pieces stay in the sky.
#[test]
fn scenery_stays_on_the_surface_and_in_the_sky() {
    use super::nature::Deco;
    use super::scenery;
    let scene = scene(&snapshot());
    let plants = scenery::surface(&scene);
    assert!(!plants.is_empty(), "the free surface has nature on it");
    assert_eq!(plants, scenery::surface(&scene), "deterministic");
    let mut right = scene.landing.right();
    for p in &plants {
        let [w, h] = p.deco.extent(scene.px);
        assert_eq!(
            p.foot.y,
            scene.surface_y + scene.px,
            "{:?} stands in the grass",
            p.deco
        );
        assert!(
            p.foot.x - w / 2.0 >= right,
            "{:?} overlaps its neighbour",
            p.deco
        );
        assert!(p.foot.x + w / 2.0 <= scene.rect.right());
        assert!(
            p.foot.y - h >= scene.rect.top(),
            "{:?} fits under the top",
            p.deco
        );
        right = p.foot.x + w / 2.0;
    }
    for now in [0.0, 37.5, 10_000.0] {
        for dark in [false, true] {
            for piece in scenery::sky(&scene, now, dark) {
                let h = piece.deco.extent(scene.px)[1];
                assert!(
                    piece.foot.y <= scene.surface_y,
                    "{:?} in the sky",
                    piece.deco
                );
                assert!(piece.foot.y - h >= scene.rect.top() - 0.1);
                if piece.deco == Deco::Cloud {
                    let w = piece.deco.extent(scene.px)[0];
                    assert!(piece.foot.x + w / 2.0 >= scene.rect.left() - 0.1, "wrapped");
                    assert!(piece.foot.x - w / 2.0 <= scene.rect.right() + 0.1);
                }
            }
        }
        for (star, _) in scenery::stars(&scene) {
            assert!(scene.rect.contains(star) && star.y < scene.surface_y);
        }
    }
}

#[test]
fn building_diggers_build() {
    let s = snapshot();
    let building: HashSet<NodeId> = ["working", "idle", "r1-coord"].map(id).into();
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &building,
        now_ms: 0,
    };
    let scene = layout(&input, RECT);
    let pose_of = |name: &str| scene.dwarf(&id(name)).unwrap().pose;
    assert_eq!(pose_of("working"), Pose::Build);
    assert!(scene.dwarf(&id("working")).unwrap().facing_right);
    assert_eq!(pose_of("idle"), Pose::Sleep, "only working dwarves build");
    assert_eq!(
        pose_of("r1-coord"),
        Pose::Stand,
        "coordinators keep standing"
    );
}

/// A dwarf removed from the clan falls; one filtered out or changing state does not.
#[test]
fn only_removed_dwarves_fall() {
    let mut farm = FarmView::new();
    let mut s = snapshot();
    let first = scene(&s);
    farm.bury(&first, &s, 0.0, || false);
    farm.advance(&first, 0.0);

    s.nodes
        .iter_mut()
        .find(|n| n.id == id("working"))
        .unwrap()
        .state = NodeState::Done;
    let hidden: BTreeSet<NodeId> = [id("idle")].into();
    let filtered = scene_with(&s, &hidden, &[]);
    farm.bury(&filtered, &s, 1.0, || false);
    let drawn = farm.advance(&filtered, 1.0);
    let waiting = filtered
        .dwarves
        .iter()
        .position(|a| a.id == id("waiting"))
        .unwrap();
    assert!(
        farm.falls.is_empty(),
        "done and filtered dwarves stay alive"
    );

    s.nodes
        .retain(|n| n.id != id("waiting") && n.id != id("idle"));
    let after = scene_with(&s, &hidden, &[]);
    farm.bury(&after, &s, 2.0, || false);
    farm.advance(&after, 2.0);
    assert_eq!(
        farm.falls.len(),
        1,
        "only the removed dwarf, not the filtered one"
    );
    let fall = farm.falls[0];
    assert_eq!(
        fall.body.at,
        super::motion::to_unit(drawn[waiting].pos, RECT),
        "from where it was last drawn"
    );
    assert!(!fall.still);
    farm.bury(&after, &s, 2.1, || false);
    assert_eq!(farm.falls.len(), 1, "falls once");
}

#[test]
fn a_removed_dwarf_floats_up_to_the_graveyard_unless_it_is_never_buried() {
    use crate::orca::AgentIdentity;
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    let mut s = snapshot();
    for n in &mut s.nodes {
        if n.id == id("waiting") || n.id == id("idle") {
            n.agent = Some(AgentIdentity::Claude);
        }
        if n.id == id("idle") {
            n.kind = NodeKind::Lorekeeper;
        }
    }
    let first = scene(&s);
    farm.bury(&first, &s, 0.0, || false);
    farm.advance(&first, 0.0);
    farm.mourn(&s);
    s.nodes
        .retain(|n| n.id != id("waiting") && n.id != id("idle"));
    let after = scene(&s);
    farm.bury(&after, &s, 1.0, || false);
    assert_eq!(farm.falls.len(), 1, "the Lorekeeper falls");
    assert!(
        farm.yard.animating(super::now_ms(), 1.0),
        "the worker's ghost floats up"
    );
    farm.yard.tick(&s, super::now_ms(), 1.0);
    let stones = farm.yard.stones();
    assert_eq!(stones.len(), 1);
    assert_eq!(stones[0].key(), "waiting");
    assert_eq!(stones[0].up, 0.0, "it rises once the ghost is there");
}

/// A falling dwarf hops, flips legs up, lands on the farm's bottom after FALL_S, bounces and
/// fades; with reduced motion it fades where it stood.
#[test]
fn a_dead_dwarf_falls_to_the_bottom() {
    use super::death::*;
    let body = Body {
        at: pos2(0.5, 0.2),
        size: 32.0,
        facing_right: true,
        alpha: 1.0,
        look: crate::ui::dwarf::Look::from_seed(1),
        seed: 0,
    };
    let fall = Fall {
        body,
        start_s: 10.0,
        still: false,
    };
    let at = |t: f64| fall.frame(RECT, 10.0 + t).unwrap();
    let start = at(0.0);
    assert_eq!(start.pos, pos2(640.0, 160.0));
    assert!(!start.upside_down);
    assert!(at(0.05).pos.y < 160.0, "hops first");
    assert!(at(0.5).upside_down, "legs up");
    let floor = RECT.bottom() - 16.0;
    assert!(
        at(0.9).pos.y < floor && at(0.9).pos.y > at(0.5).pos.y,
        "falling"
    );
    assert!(
        (at(FALL_S).pos.y - floor).abs() < 0.5,
        "lands at the bottom"
    );
    assert!(at(FALL_S + REST_S / 2.0).pos.y < floor, "bounces");
    assert_eq!(at(FALL_S + REST_S).alpha, 1.0);
    assert!(at(FALL_S + REST_S + FADE_S / 2.0).alpha < 1.0, "fades");
    assert_eq!(fall.frame(RECT, 10.0 + fall.duration()), None, "gone");

    let still = Fall {
        still: true,
        ..fall
    };
    let mid = still.frame(RECT, 10.0 + STILL_FADE_S / 2.0).unwrap();
    assert_eq!(mid.pos, start.pos);
    assert!(!mid.upside_down);
    assert!((mid.alpha - 0.5).abs() < 0.01);
    assert_eq!(still.frame(RECT, 10.0 + STILL_FADE_S), None);
}

/// A crowded chamber in a narrow tunnel packs its dwarves side by side, spread across the
/// chamber, rather than one per row down a tall farm.
#[test]
fn a_crowded_chamber_packs_side_by_side() {
    let mut s = ClanSnapshot::default();
    s.nodes
        .push(node("king", NodeKind::King, None, NodeState::Working));
    for r in 0..6 {
        let name = format!("r{r}");
        s.runs.push(run(&name, 1, 4));
        let workers = if r == 0 { 9 } else { 1 };
        for w in 0..workers {
            s.nodes.push(node(
                &format!("{name}-w{w}"),
                NodeKind::Worker,
                Some(&name),
                NodeState::Failed,
            ));
        }
    }
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1400.0));
    let pr_ready = HashSet::new();
    let hidden = BTreeSet::new();
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &hidden,
        pr_ready: &pr_ready,
        building: &HashSet::new(),
        now_ms: 0,
    };
    let scene = layout(&input, rect);
    let chamber = scene.tunnels[tunnel_of(&scene, "r0-w0")].chamber;
    let dwarves: Vec<&Dwarf> = scene
        .dwarves
        .iter()
        .filter(|a| a.id.as_str().starts_with("r0-"))
        .collect();
    let mut rows: Vec<f32> = dwarves.iter().map(|a| a.pos.y).collect();
    rows.sort_by(f32::total_cmp);
    rows.dedup();
    let widest = rows
        .iter()
        .map(|y| dwarves.iter().filter(|a| a.pos.y == *y).count())
        .max()
        .unwrap();
    assert!(widest >= 2, "{} rows of up to {widest}", rows.len());
    for dwarf in dwarves {
        // The name tag is two cells wide.
        let tag = Rect::from_center_size(dwarf.pos, vec2(2.0 * dwarf.size, dwarf.size));
        assert!(
            tag.left() >= chamber.left() - 0.5 && tag.right() <= chamber.right() + 0.5,
            "{} stays in its chamber",
            dwarf.id.as_str()
        );
    }
}

/// A chamber dwarf's subagents, nested ones too, line up behind it in room it reserves:
/// they never cover another dwarf or each other.
#[test]
fn subagent_trails_take_room_in_the_chamber() {
    let mut s = ClanSnapshot::default();
    s.runs = vec![run("r1", 1, 4)];
    for name in ["a", "b", "c", "d"] {
        s.nodes
            .push(node(name, NodeKind::Worker, Some("r1"), NodeState::Working));
    }
    for (sub, parent) in [
        ("s1", "a"),
        ("s2", "a"),
        ("s3", "a"),
        ("s4", "s1"),
        ("s5", "b"),
    ] {
        s.nodes
            .push(node(sub, NodeKind::Subagent, None, NodeState::Working));
        s.edges.push(Edge {
            from: id(parent),
            to: id(sub),
            kind: EdgeKind::Subagent,
        });
    }
    let scene = scene(&s);
    let nested = dwarf(&scene, "s4");
    assert!(matches!(&nested.spot, Spot::Trail(root, _) if *root == id("a")));
    let boxes: Vec<(&str, Rect)> = scene
        .dwarves
        .iter()
        .map(|a| {
            (
                a.id.0.as_str(),
                Rect::from_center_size(a.pos, Vec2::splat(a.size)),
            )
        })
        .collect();
    for (i, (x, rx)) in boxes.iter().enumerate() {
        for (y, ry) in &boxes[i + 1..] {
            let overlap = rx.intersect(*ry);
            assert!(
                overlap.width() <= 0.5 || overlap.height() <= 0.5,
                "{x} overlaps {y}"
            );
        }
    }
    let chamber = scene.tunnels[0].chamber;
    for a in &scene.dwarves {
        assert!(chamber.expand(1.0).contains(a.pos), "{} outside", a.id.0);
    }
}

#[test]
fn parked_dwarves_sleep_in_the_resting_area() {
    let mut s = snapshot();
    let room = |scene: &Scene| {
        scene
            .tunnels
            .iter()
            .position(|t| t.key == TunnelKey::RestingArea)
    };
    assert!(room(&scene(&s)).is_some(), "an empty room is kept ready");
    for i in 0..9 {
        let mut n = node(
            &format!("parked{i}"),
            NodeKind::Terminal,
            None,
            NodeState::Working,
        );
        n.parked_at_ms = Some(1);
        s.nodes.push(n);
    }
    let mut waiting = node(
        "parked-waiting",
        NodeKind::Worker,
        Some("r1"),
        NodeState::NeedsInput,
    );
    waiting.parked_at_ms = Some(1);
    s.nodes.push(waiting);
    let scene = assert_fits(&s);
    let t = room(&scene).expect("a resting area");
    assert_eq!(t, scene.tunnels.len() - 1, "the last tunnel");
    assert_eq!(scene.tunnels[t].label, crate::park::RESTING_AREA);
    for a in scene
        .dwarves
        .iter()
        .filter(|a| a.id.as_str().starts_with("parked"))
    {
        assert!(
            matches!(a.spot, Spot::Chamber(TunnelKey::RestingArea, _)),
            "{}",
            a.id
        );
        assert_eq!(a.pose, Pose::Sleep);
        assert_eq!(a.mark, Some(Mark::Sleep));
    }
    // Parked loose terminals open no tunnel of their own.
    assert!(
        scene
            .tunnels
            .iter()
            .all(|t| !matches!(&t.key, TunnelKey::Repo(r) if r.starts_with("repo-parked")))
    );
    // Each sleeper lies on a bed of its own in the room; the beds don't overlap.
    let chamber = scene.tunnels[t].chamber;
    let sleepers: Vec<&Dwarf> = scene
        .dwarves
        .iter()
        .filter(|a| a.id.as_str().starts_with("parked"))
        .collect();
    assert!(scene.beds.len() >= sleepers.len());
    for a in &sleepers {
        let bed = scene
            .beds
            .iter()
            .find(|b| b.sleeper.as_ref() == Some(&a.id))
            .unwrap_or_else(|| panic!("{} has a bed", a.id));
        assert!((bed.rect.center().x - a.pos.x).abs() < 0.5);
        assert!(bed.rect.bottom() > a.pos.y && bed.rect.top() < a.pos.y + a.size);
    }
    for (i, bed) in scene.beds.iter().enumerate() {
        assert!(chamber.contains_rect(bed.rect), "bed {i} in the room");
        for other in &scene.beds[i + 1..] {
            assert!(!bed.rect.intersects(other.rect), "beds overlap");
        }
    }
}

#[test]
fn only_the_resting_area_has_beds() {
    let scene = scene(&snapshot());
    let room = scene
        .tunnels
        .iter()
        .find(|t| t.key == TunnelKey::RestingArea)
        .unwrap();
    assert_eq!(scene.beds.len(), 1, "a spare bed in the empty room");
    assert!(scene.beds[0].sleeper.is_none());
    assert!(room.chamber.contains_rect(scene.beds[0].rect));
}

#[test]
fn rest_room_wraps_beds_clear_of_furniture_and_preserves_selection_and_waking() {
    for size in [vec2(1280.0, 800.0), vec2(600.0, 800.0), vec2(420.0, 600.0)] {
        for count in [1, 3, 12, 48, 120] {
            let mut s = snapshot();
            for i in 0..count {
                let kind = [
                    NodeKind::Terminal,
                    NodeKind::Coordinator,
                    NodeKind::Attendant,
                ][i % 3];
                let state = [
                    NodeState::Working,
                    NodeState::NeedsInput,
                    NodeState::Stalled,
                ][i % 3];
                let mut n = node(&format!("sleeper-{i}"), kind, None, state);
                n.parked_at_ms = Some(1);
                s.nodes.push(n);
            }
            let mut plan = super::rooms::RoomPlan::default();
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let make_scene = |snapshot: &ClanSnapshot, plan: &mut super::rooms::RoomPlan| {
                layout_in(
                    &FarmInput {
                        attention: &[],
                        snapshot,
                        hidden: &BTreeSet::new(),
                        pr_ready: &HashSet::new(),
                        building: &HashSet::new(),
                        now_ms: 0,
                    },
                    rect,
                    plan,
                )
            };
            let before = make_scene(&s, &mut plan);
            let room = before
                .tunnels
                .iter()
                .find(|t| t.key == TunnelKey::RestingArea)
                .unwrap();
            let furniture_right =
                room.chamber.left() + super::resting::alcove(room.chamber.width(), before.cell());
            let placed: Vec<_> = before
                .dwarves
                .iter()
                .map(|d| super::Placed {
                    pos: d.pos,
                    heading: None,
                })
                .collect();
            assert_eq!(s.parked_nodes().count(), count);
            assert_eq!(
                before.beds.iter().filter(|b| b.sleeper.is_some()).count(),
                count
            );
            for (i, bed) in before.beds.iter().enumerate() {
                assert!(
                    room.chamber.contains_rect(bed.rect),
                    "{size:?}, {count}: {bed:?}"
                );
                assert!(
                    bed.rect.left() >= furniture_right,
                    "furniture touches a bed"
                );
                assert!(
                    before.beds[i + 1..]
                        .iter()
                        .all(|b| !b.rect.intersects(bed.rect))
                );
                if let Some(id) = &bed.sleeper {
                    let dwarf = before.dwarf(id).unwrap();
                    assert_eq!(dwarf.tag.as_deref(), Some(id.as_str()));
                    assert_eq!(super::hit(&before, &placed, dwarf.pos), Some(id.clone()));
                    assert!(matches!(
                        super::dwarf_action(dwarf, false, false, false),
                        super::Action::Sleep
                    ));
                }
            }
            // Overflow stays in the room even beyond the viewport; the camera can pan to it.
            for other in before
                .tunnels
                .iter()
                .filter(|t| t.key != TunnelKey::RestingArea)
            {
                assert!(!room.chamber.intersects(other.chamber));
            }
            let sleeper = s
                .nodes
                .iter_mut()
                .find(|n| n.id == id("sleeper-0"))
                .unwrap();
            sleeper.parked_at_ms = None;
            let after = make_scene(&s, &mut plan);
            assert_eq!(s.parked_nodes().count(), count - 1);
            assert!(!matches!(
                after.dwarf(&id("sleeper-0")).unwrap().spot,
                Spot::Chamber(TunnelKey::RestingArea, _)
            ));
            assert!(
                after
                    .beds
                    .iter()
                    .all(|b| b.sleeper.as_ref() != Some(&id("sleeper-0")))
            );
        }
    }
}

/// Many runs in a tall view keep separate horizontal bands and a clear shared ladder.
#[test]
fn many_tunnels_keep_separate_bands_in_a_tall_view() {
    let mut s = ClanSnapshot::default();
    s.nodes
        .push(node("king", NodeKind::King, None, NodeState::Working));
    for r in 0..10 {
        let name = format!("r{r}");
        s.runs.push(run(&name, r % 4, 4));
        for w in 0..2 {
            s.nodes.push(node(
                &format!("{name}-w{w}"),
                NodeKind::Worker,
                Some(&name),
                NodeState::Working,
            ));
        }
    }
    // A tall, narrow view: ten rooms side by side would draw the dwarves at scale 1.
    let size = vec2(800.0, 1400.0);
    let rect = Rect::from_min_size(Pos2::ZERO, size);
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &HashSet::new(),
        now_ms: 0,
    };
    let mut plan = super::rooms::RoomPlan::default();
    let scene = layout_in(&input, rect, &mut plan);
    assert!(plan.grid().unwrap().levels >= 2, "{:?}", plan.grid());
    assert!(scene.px >= 2.0, "{}", scene.px);
    let tunnels = &scene.tunnels;
    assert!(
        tunnels
            .iter()
            .any(|t| tunnels.iter().any(|u| u.chamber.top() > t.chamber.bottom())),
        "chambers stack"
    );
    for (i, t) in tunnels.iter().enumerate() {
        assert!(rect.contains_rect(t.chamber), "chamber {i} in the view");
        for (j, u) in tunnels.iter().enumerate().filter(|(j, _)| *j != i) {
            assert!(
                !t.chamber.intersects(u.chamber),
                "chambers {i} and {j} overlap"
            );
            assert!(
                !scene.work_ladder().intersects(u.chamber),
                "shared ladder crosses chamber {j}"
            );
        }
    }
    for a in scene.dwarves.iter().filter(|a| a.kind == NodeKind::Worker) {
        let t = &tunnels[tunnel_of(&scene, a.id.as_str())];
        assert!(t.chamber.contains(a.pos), "{} in its chamber", a.id);
    }
}

#[test]
fn envoy_stays_in_its_comms_room_without_a_work_tunnel() {
    let mut snapshot = ClanSnapshot::default();
    snapshot
        .nodes
        .push(node("king", NodeKind::King, None, NodeState::Idle));
    snapshot
        .nodes
        .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
    for state in [NodeState::Idle, NodeState::Working, NodeState::NeedsInput] {
        snapshot.nodes[1].state = state;
        let scene = scene(&snapshot);
        let envoy = dwarf(&scene, "envoy");
        assert_eq!(envoy.spot, Spot::Comms);
        assert_eq!(envoy.pose, Pose::Stand);
        assert_eq!(envoy.mark, None);
        assert!(scene.comms.unwrap().chamber.contains(envoy.pos));
        assert!(envoy.pos.y < scene.throne_hall.top());
        assert!(
            scene
                .tunnels
                .iter()
                .all(|t| t.key == TunnelKey::RestingArea)
        );
    }
}

#[test]
fn comms_room_fits_beside_entrance_at_small_and_large_clans() {
    for size in [
        vec2(176.0, 400.0),
        vec2(320.0, 400.0),
        vec2(640.0, 400.0),
        vec2(1280.0, 800.0),
        vec2(2560.0, 1600.0),
    ] {
        for count in [0, 1, 8, 40, 100] {
            let mut snapshot = ClanSnapshot::default();
            snapshot
                .nodes
                .push(node("king", NodeKind::King, None, NodeState::Idle));
            snapshot
                .nodes
                .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
            for i in 0..count {
                snapshot.nodes.push(node(
                    &format!("w{i}"),
                    NodeKind::Worker,
                    Some(&format!("r{}", i % 8)),
                    NodeState::Working,
                ));
            }
            let scene = layout(
                &FarmInput {
                    attention: &[],
                    snapshot: &snapshot,
                    hidden: &BTreeSet::new(),
                    pr_ready: &HashSet::new(),
                    building: &HashSet::new(),
                    now_ms: 0,
                },
                Rect::from_min_size(pos2(13.0, 29.0), size),
            );
            let room = scene.comms.unwrap();
            assert!(scene.rect.contains_rect(room.chamber));
            assert!(room.chamber.bottom() <= scene.surface_y);
            assert!(scene.landing.left() - room.chamber.right() >= scene.cell());
            assert!(room.feed().y > scene.rect.top());
            assert!(!room.chamber.intersects(scene.throne_hall));
            assert!(!room.chamber.intersects(scene.storage));
            let entrance = Rect::from_min_max(
                pos2(scene.entrance_x() - 0.6 * scene.cell(), scene.surface_y),
                pos2(
                    scene.entrance_x() + 0.6 * scene.cell(),
                    scene.gallery.center().y,
                ),
            );
            assert!(!room.chamber.intersects(entrance));
            for tunnel in &scene.tunnels {
                assert!(!room.chamber.intersects(tunnel.chamber));
                assert!(!room.chamber.intersects(scene.work_ladder()));
            }
            assert!(scene.upper_shaft(&Spot::Comms).is_empty());
            assert_eq!(room.receiver.y, room.chamber.bottom());
            assert!(room.receiver_rect().right() < room.chamber.left());
            let envoy = dwarf(&scene, "envoy");
            let dwarf_cell = Rect::from_center_size(envoy.pos, Vec2::splat(envoy.size));
            let basin = room.basin_rect();
            let tray = room.tray_rect();
            assert!(room.chamber.contains_rect(tray));
            assert!(room.chamber.contains_rect(basin));
            assert!(!tray.intersects(basin));
            assert!(!tray.intersects(dwarf_cell));
            assert!(!tray.intersects(scene.throne_hall));
            assert!(basin.center().x >= dwarf_cell.right());
            assert!(
                basin.top() > dwarf_cell.top(),
                "rim below the priest's head"
            );
            assert!(
                basin.top() < dwarf_cell.bottom(),
                "hands can reach across the rim"
            );
            assert_eq!(room.dwarf_position().x, envoy.pos.x);
            assert!(
                room.chamber
                    .contains_rect(Rect::from_center_size(envoy.pos, Vec2::splat(envoy.size)))
            );
        }
    }
}

#[test]
fn comms_room_disappears_with_envoy() {
    let mut snapshot = snapshot();
    assert!(scene(&snapshot).comms.is_none());
    snapshot
        .nodes
        .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
    assert!(scene(&snapshot).comms.is_some());
    let hidden = BTreeSet::from([id("envoy")]);
    assert!(scene_with(&snapshot, &hidden, &[]).comms.is_none());
}

#[test]
fn waiting_dwarves_keep_clear_of_the_comms_room() {
    for (size, count) in [(vec2(640.0, 800.0), 8), (vec2(1280.0, 800.0), 24)] {
        let mut snapshot = ClanSnapshot::default();
        snapshot
            .nodes
            .push(node("king", NodeKind::King, None, NodeState::Idle));
        snapshot
            .nodes
            .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
        for i in 0..count {
            snapshot.nodes.push(node(
                &format!("waiting-{i}"),
                NodeKind::Worker,
                None,
                NodeState::NeedsInput,
            ));
        }
        let scene = layout(
            &FarmInput {
                attention: &[],
                snapshot: &snapshot,
                hidden: &BTreeSet::new(),
                pr_ready: &HashSet::new(),
                building: &HashSet::new(),
                now_ms: 0,
            },
            Rect::from_min_size(Pos2::ZERO, size),
        );
        let room = scene.comms.unwrap();
        for dwarf in scene
            .dwarves
            .iter()
            .filter(|dwarf| matches!(dwarf.spot, Spot::Landing(_)))
        {
            let cell = Rect::from_center_size(dwarf.pos, Vec2::splat(dwarf.size));
            assert!(scene.landing.contains_rect(cell));
            assert!(scene.rect.contains_rect(cell));
            assert!(cell.left() - room.chamber.right() >= scene.cell());
        }
    }
}

/// The Envoy, the King and `n` agents: runs of a coordinator and up to four workers, every
/// third worker idle, every fifth waiting on Karl, every seventh done.
pub(super) fn typical_clan(n: usize) -> ClanSnapshot {
    let mut s = ClanSnapshot::default();
    s.nodes
        .push(node("king", NodeKind::King, None, NodeState::Working));
    s.nodes
        .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
    for i in 0..n {
        let r = i / 5;
        let name = format!("r{r}");
        if i % 5 == 0 {
            s.runs.push(run(&name, r % 4, 6));
            s.nodes.push(node(
                &format!("{name}-coord"),
                NodeKind::Coordinator,
                Some(&name),
                NodeState::Working,
            ));
            continue;
        }
        let state = match i {
            _ if i % 7 == 6 => NodeState::Done,
            _ if i % 5 == 4 => NodeState::NeedsInput,
            _ if i % 3 == 2 => NodeState::Idle,
            _ => NodeState::Working,
        };
        s.nodes.push(node(
            &format!("{name}-w{i}"),
            NodeKind::Worker,
            Some(&name),
            state,
        ));
    }
    s
}

/// Share of the rect's height the farm reaches down to.
pub(super) fn reach(scene: &Scene) -> f32 {
    let bottom = scene
        .tunnels
        .iter()
        .map(|t| t.chamber.bottom())
        .fold(scene.gallery.bottom(), f32::max);
    (bottom - scene.rect.top()) / scene.rect.height()
}

/// Packing keeps typical clans and their empty rest room within the view. Unused cells
/// remain rock instead of inflating the excavated area.
#[test]
fn packed_groups_and_the_empty_rest_room_fit_the_view() {
    // (view, dwarves, minimum readable dwarf cell in points)
    let cases = [
        (vec2(1280.0, 800.0), 5, 56.0),
        // Finished workers now occupy chamber slots alongside the other miners.
        (vec2(1280.0, 800.0), 15, 32.0),
        (vec2(1280.0, 800.0), 30, 24.0),
        (vec2(900.0, 650.0), 5, 40.0),
        (vec2(900.0, 650.0), 15, 24.0),
        (vec2(900.0, 650.0), 30, 16.0),
    ];
    for (size, n, cell) in cases {
        let s = typical_clan(n);
        let rect = Rect::from_min_size(Pos2::ZERO, size);
        let input = FarmInput {
            attention: &[],
            snapshot: &s,
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        };
        let scene = layout(&input, rect);
        assert!(
            reach(&scene) <= 1.0,
            "{n} dwarves in {size:?} fit vertically"
        );
        assert!(
            scene.cell() >= cell,
            "{n} dwarves in {size:?}: {}",
            scene.cell()
        );
        for (i, t) in scene.tunnels.iter().enumerate() {
            assert!(rect.contains_rect(t.chamber), "chamber {i} in the view");
            for u in &scene.tunnels[i + 1..] {
                assert!(!t.chamber.intersects(u.chamber), "chambers overlap");
            }
        }
        for a in scene.dwarves.iter().filter(|a| a.kind == NodeKind::Worker) {
            if let Spot::Chamber(..) = a.spot {
                let t = &scene.tunnels[tunnel_of(&scene, a.id.as_str())];
                assert!(t.chamber.contains(a.pos), "{} in its chamber", a.id);
            }
        }
    }
}

/// A near-empty farm in a big view draws its dwarves no bigger than the largest scale.
#[test]
fn a_lone_dwarf_is_not_drawn_giant() {
    let s = typical_clan(2);
    let input = FarmInput {
        attention: &[],
        snapshot: &s,
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &HashSet::new(),
        now_ms: 0,
    };
    let scene = layout(
        &input,
        Rect::from_min_size(Pos2::ZERO, vec2(2400.0, 1600.0)),
    );
    assert_eq!(scene.px, super::rooms::MAX_PX);
}

#[test]
fn rune_priest_scries_only_while_working() {
    use crate::ui::dwarf::{self, Action, Role};
    let mut dwarf = scene(&snapshot())
        .dwarves
        .into_iter()
        .find(|a| a.kind != NodeKind::King)
        .unwrap();
    dwarf.kind = NodeKind::Envoy;
    for state in [
        NodeState::Working,
        NodeState::Idle,
        NodeState::NeedsInput,
        NodeState::Done,
        NodeState::Failed,
        NodeState::Stalled,
    ] {
        dwarf.state = state;
        let action = super::dwarf_action(&dwarf, false, false, false);
        assert_eq!(
            action,
            if state == NodeState::Working {
                Action::Scry
            } else {
                Action::Still
            }
        );
        assert_eq!(
            dwarf::pose(action, 0.0) != dwarf::pose(action, 0.3),
            state == NodeState::Working
        );
        assert_eq!(super::dwarf_look(&dwarf).role, Role::RunePriest);
    }
}

#[test]
fn stalled_dwarf_holds_still_in_a_helmet_for_the_pebble() {
    use crate::ui::dwarf::{Action, Hat};
    let scene = scene(&snapshot());
    let stalled = dwarf(&scene, "stalled");
    assert_eq!(
        super::dwarf_action(stalled, false, false, false),
        Action::Wait
    );
    assert_eq!(super::dwarf_look(stalled).hat, Hat::Helmet);
}

#[test]
fn portal_stone_threshold_meets_the_surface_in_every_outline() {
    use super::world::{Prop, render};
    use crate::ui::dwarf::cutout::Outline;
    let scene = scene(&snapshot());
    let foot = scene.user_portal();
    for outline in Outline::ALL {
        let image = render(Prop::Portal, Prop::Portal.size(), 0, outline);
        let bottom = (0..image.size[1])
            .rev()
            .find(|&y| image[(image.size[0] / 2, y)].a() > 0)
            .unwrap()
            + 1;
        let stone_bottom = foot.y + (bottom as f32 - PORTAL_H) * scene.px;
        assert!(
            stone_bottom >= scene.surface_y,
            "{outline:?}: floating threshold"
        );
        assert!(
            stone_bottom <= scene.surface_y + 3.0 * scene.px,
            "{outline:?}: buried plate"
        );
    }
}

#[test]
fn king_close_holds_target_in_view_and_bonks_once_instead_of_falling() {
    use eframe::egui;
    let mut snapshot = snapshot();
    snapshot.add_king();
    let mut clan = crate::ui::clan_view::ClanView::new();
    let mut farm = FarmView::new();
    farm.reduce_motion = Some(false);
    let ctx = egui::Context::default();
    let mut frame = |farm: &mut FarmView, snapshot: &ClanSnapshot, time: f64| {
        clan.sync(snapshot);
        let mut response = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(RECT),
                time: Some(time),
                ..Default::default()
            },
            |ui| response = Some(farm.show(ui, snapshot, &mut clan)),
        );
        output.textures_delta.clear();
        response.unwrap()
    };
    frame(&mut farm, &snapshot, 0.0);
    farm.prepare_king_close([id("loose")].into_iter(), 0.01);
    assert!(farm.throws.contains(&id("loose")));
    // The close request itself must not remove or hit a still-live dwarf.
    frame(&mut farm, &snapshot, 0.02);
    assert!(!farm.throws.animating());
    snapshot.nodes.retain(|n| n.id != id("loose"));
    snapshot.add_king();
    assert!(!frame(&mut farm, &snapshot, 0.03).bonk);
    assert!(farm.throws.animating());
    assert!(
        farm.falls.is_empty(),
        "the regular death must wait for the tool"
    );
    assert!(!frame(&mut farm, &snapshot, 0.30).bonk);
    assert!(frame(&mut farm, &snapshot, 0.59).bonk);
    assert!(!frame(&mut farm, &snapshot, 0.60).bonk);
    frame(&mut farm, &snapshot, 0.90);
    assert!(!farm.throws.contains(&id("loose")));
    assert!(farm.falls.is_empty());
}

/// Every work row is horizontal, separated by rock, and connected by local ladders.
/// Exercise wide and narrow panes with several runs, attendants and subagents.
#[test]
fn work_galleries_and_routes_use_connected_ladders_at_every_crowd_size() {
    for (size, n) in [
        (vec2(1280.0, 800.0), 30),
        (vec2(900.0, 650.0), 30),
        (vec2(800.0, 1400.0), 60),
    ] {
        let mut s = typical_clan(n);
        let run = s.runs[0].id.clone();
        for i in 0..6 {
            s.nodes.push(node(
                &format!("attendant-{i}"),
                NodeKind::Attendant,
                Some(&run),
                NodeState::Working,
            ));
        }
        for i in 0..3 {
            let name = format!("apprentice-{i}");
            s.nodes
                .push(node(&name, NodeKind::Subagent, None, NodeState::Working));
            s.edges.push(Edge {
                from: id("attendant-0"),
                to: id(&name),
                kind: EdgeKind::Subagent,
            });
        }
        let input = FarmInput {
            attention: &[],
            snapshot: &s,
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        };
        let scene = layout(&input, Rect::from_min_size(Pos2::new(23.0, 47.0), size));
        let ladder = scene.work_ladder();
        let galleries = scene.work_galleries();
        let ladders: Vec<_> = std::iter::once(ladder)
            .chain(scene.tunnels.iter().map(|t| scene.tunnel_ladder(t)))
            .collect();
        let passages: Vec<_> = galleries
            .iter()
            .copied()
            .chain(scene.access_galleries())
            .chain([scene.gallery])
            .collect();
        for t in &scene.tunnels {
            let local = scene.tunnel_ladder(t);
            assert!(scene.rect.contains_rect(local));
            assert!(passages.iter().any(|p| p.contains(local.center_top())));
            for other in &scene.tunnels {
                assert!(!local.intersects(other.chamber), "ladder has its own shaft");
            }
        }
        assert!(scene.rect.contains_rect(ladder));
        for row in &galleries {
            assert!(scene.rect.contains_rect(*row), "{row:?}");
            assert!(row.width() > row.height() * 3.0, "long horizontal gallery");
            assert!(
                ladders.iter().any(|ladder| row.intersects(*ladder)),
                "every work row reaches a ladder"
            );
        }
        for (i, row) in galleries.iter().enumerate() {
            for other in &galleries[i + 1..] {
                assert!(!row.intersects(*other), "rock separates work floors");
            }
        }
        let workers: Vec<_> = scene
            .dwarves
            .iter()
            .filter(|d| {
                matches!(
                    d.spot,
                    Spot::Chamber(..) | Spot::Mouth(..) | Spot::Trail(..)
                )
            })
            .collect();
        for (i, dwarf) in workers.iter().enumerate() {
            let floor = galleries
                .iter()
                .find(|g| g.contains(dwarf.pos))
                .expect("dwarf in a gallery");
            assert!(
                (dwarf.pos.y + dwarf.size / 2.0 - floor.bottom()).abs() < 0.01,
                "feet on the floor"
            );
            for other in &workers[i + 1..] {
                let bodies = Rect::from_center_size(dwarf.pos, Vec2::splat(dwarf.size))
                    .intersect(Rect::from_center_size(other.pos, Vec2::splat(other.size)));
                assert!(
                    bodies.width() < 0.01 || bodies.height() < 0.01,
                    "{} overlaps {}",
                    dwarf.id,
                    other.id
                );
                let path = route(dwarf.pos, other.pos, &dwarf.spot, &other.spot, &scene);
                for leg in path.windows(2) {
                    if leg[0].y != leg[1].y {
                        assert_eq!(leg[0].x, leg[1].x);
                        assert!(
                            ladders
                                .iter()
                                .any(|ladder| ladder.contains(leg[0].lerp(leg[1], 0.5))),
                            "climbing uses a ladder"
                        );
                    }
                    for step in 0..=8 {
                        let at = leg[0].lerp(leg[1], step as f32 / 8.0);
                        assert!(
                            ladders.iter().any(|l| l.contains(at))
                                || passages.iter().any(|g| g.contains(at)),
                            "journey leaves excavated ground: {at:?}"
                        );
                    }
                }
            }
        }
        // A second state change halfway up the ladder keeps the new route on its rungs.
        let at = ladder.center();
        let target = workers[0];
        let interrupted = route(at, target.pos, &target.spot, &target.spot, &scene);
        assert_eq!(interrupted[0], at);
        assert_eq!(interrupted[1].x, ladder.center().x);
        assert_eq!(*interrupted.last().unwrap(), target.pos);
    }
}

/// Every excavated work row belongs to exactly one labelled workspace group,
/// including overflow rows and the resting area.
#[test]
fn uneven_workspaces_never_share_an_excavated_row() {
    let mut s = ClanSnapshot::default();
    for (repo, count) in [("alpha", 1), ("beta", 3), ("gamma", 9)] {
        for i in 0..count {
            let mut n = node(
                &format!("{repo}-{i}"),
                NodeKind::Terminal,
                None,
                NodeState::Working,
            );
            n.worktree_path = Some(format!("/x/orca/workspaces/{repo}/main"));
            s.nodes.push(n);
        }
    }
    let mut sleeper = node("sleeper", NodeKind::Terminal, None, NodeState::Idle);
    sleeper.parked_at_ms = Some(1);
    s.nodes.push(sleeper);
    for size in [vec2(1280.0, 800.0), vec2(900.0, 650.0), vec2(600.0, 800.0)] {
        let scene = layout(
            &FarmInput {
                attention: &[],
                snapshot: &s,
                hidden: &BTreeSet::new(),
                pr_ready: &HashSet::new(),
                building: &HashSet::new(),
                now_ms: 0,
            },
            Rect::from_min_size(Pos2::ZERO, size),
        );
        for row in scene.work_galleries() {
            let owners: Vec<_> = scene
                .tunnels
                .iter()
                .filter(|t| t.chamber.intersects(row))
                .collect();
            assert_eq!(
                owners.len(),
                1,
                "{size:?}: gallery {row:?} crosses {owners:?}"
            );
            let owner = owners[0];
            assert!(row.left() <= owner.label_top.x && owner.label_top.x <= row.right());
        }
        for dwarf in &scene.dwarves {
            let Spot::Chamber(key, _) = &dwarf.spot else {
                continue;
            };
            let tunnel = scene.tunnels.iter().find(|t| &t.key == key).unwrap();
            assert!(tunnel.chamber.contains(dwarf.pos));
            assert!(
                scene
                    .work_galleries()
                    .iter()
                    .any(|row| row.contains(dwarf.pos))
            );
        }
        let gamma = scene
            .tunnels
            .iter()
            .find(|t| t.key == TunnelKey::Repo("gamma".into()))
            .unwrap();
        if size.x == 600.0 {
            assert!(
                scene
                    .work_galleries()
                    .iter()
                    .filter(|row| gamma.chamber.intersects(**row))
                    .count()
                    > 1,
                "the large workspace wraps within its own section"
            );
        }
        assert_eq!(scene.beds.iter().filter(|b| b.sleeper.is_some()).count(), 1);
    }
}

#[test]
fn lorekeeper_keeps_ink_robes_and_idles_without_activity() {
    use crate::ui::dwarf::{Action, Garment, Role, Tool};
    let mut s = snapshot();
    let mut librarian = node("lorekeeper", NodeKind::Lorekeeper, None, NodeState::Working);
    librarian.agent = Some(crate::orca::AgentIdentity::Claude);
    s.nodes.push(librarian);
    let active = scene(&s);
    let reader = dwarf(&active, "lorekeeper");
    assert_eq!(reader.pose, Pose::Stand);
    assert_eq!(
        super::dwarf_action(reader, false, false, false),
        Action::Still
    );
    let look = super::dwarf_look(reader);
    assert_eq!(
        (look.role, look.garment, look.tool),
        (Role::Librarian, Garment::Robe, Tool::Book)
    );
    assert_eq!(
        look.tunic,
        crate::ui::dwarf::Look::for_role(Role::Librarian, 0).tunic
    );
    assert_eq!(
        home(NodeKind::Lorekeeper, NodeState::NeedsInput, false),
        Home::Landing
    );
    s.nodes.last_mut().unwrap().parked_at_ms = Some(1);
    let parked = scene(&s);
    assert_eq!(dwarf(&parked, "lorekeeper").pose, Pose::Stand);
    assert_eq!(
        super::dwarf_action(dwarf(&parked, "lorekeeper"), false, false, false),
        Action::Still
    );
}

#[test]
fn lorekeeper_stays_in_ledger_without_moving_the_clan() {
    for state in [
        NodeState::Working,
        NodeState::NeedsInput,
        NodeState::Idle,
        NodeState::Stalled,
        NodeState::Failed,
    ] {
        let base = snapshot();
        let before = scene(&base);
        let mut with = base.clone();
        with.nodes
            .push(node("lorekeeper", NodeKind::Lorekeeper, None, state));
        let after = scene(&with);
        let librarian = dwarf(&after, "lorekeeper");
        assert!(
            after.ledger.unwrap().contains_rect(Rect::from_center_size(
                librarian.pos,
                Vec2::splat(librarian.size)
            )),
            "{state:?}: librarian outside Ledger"
        );
        for other in &before.dwarves {
            let same = after.dwarves.iter().find(|d| d.id == other.id).unwrap();
            assert_eq!(
                (same.pos, same.size, &same.spot),
                (other.pos, other.size, &other.spot),
                "{state:?}: moved {}",
                other.id.as_str()
            );
        }
    }
}

#[test]
fn lorekeeper_activity_expires_and_waiting_is_idle() {
    use crate::traffic::ledger::lorekeeper::{Activity, FRESH_MS, RecentActivity};
    use crate::ui::dwarf::Action;
    for (activity, expected) in [
        (Activity::Reading, Action::Read),
        (Activity::Writing, Action::Write),
    ] {
        let recent = Some(RecentActivity {
            activity,
            at_ms: 100,
        });
        let mut s = snapshot();
        s.nodes.push(node(
            "lorekeeper",
            NodeKind::Lorekeeper,
            None,
            NodeState::Working,
        ));
        s.lorekeeper_activity = Some(RecentActivity { activity, at_ms: 0 });
        let mut d = dwarf(&scene(&s), "lorekeeper").clone();
        assert_eq!(super::dwarf_action(&d, false, false, false), expected);
        for state in [
            NodeState::Working,
            NodeState::NeedsInput,
            NodeState::Idle,
            NodeState::Done,
            NodeState::Stalled,
            NodeState::Failed,
        ] {
            d.state = state;
            d.pose = super::ledger::librarian_pose(state, recent, 101);
            assert_eq!(
                super::dwarf_action(&d, false, false, false),
                if state == NodeState::Working {
                    expected
                } else {
                    Action::Still
                }
            );
        }
        d.pose = super::ledger::librarian_pose(NodeState::Working, recent, 100 + FRESH_MS);
        assert_eq!(super::dwarf_action(&d, false, false, false), Action::Still);
    }
}

#[test]
fn lorekeeper_appears_in_ledger_without_a_walk_or_resize_glide() {
    let mut s = snapshot();
    let mut farm = FarmView::new();
    farm.advance(&scene(&s), 0.0);
    s.nodes.push(node(
        "lorekeeper",
        NodeKind::Lorekeeper,
        None,
        NodeState::Working,
    ));
    for time in [0.1, 0.2, 0.5] {
        let mut at = scene(&s);
        if time > 0.1 {
            let librarian = at
                .dwarves
                .iter_mut()
                .find(|d| d.kind == NodeKind::Lorekeeper)
                .unwrap();
            librarian.pos.x += 5.0;
        }
        let placed = farm.advance(&at, time);
        let index = at
            .dwarves
            .iter()
            .position(|d| d.kind == NodeKind::Lorekeeper)
            .unwrap();
        assert_eq!(placed[index].pos, at.dwarves[index].pos);
        assert_eq!(placed[index].heading, None);
    }
    let mut no_room = scene(&s);
    no_room.ledger = None;
    assert!(super::ledger::librarian(&no_room).is_none());
}

#[test]
fn finished_lorekeeper_leaves_no_ghost_after_session_identity_is_gone() {
    let mut s = snapshot();
    let base = scene(&s);
    let record: crate::finish::FinishedSession = serde_json::from_value(serde_json::json!({
        "kind": "Lorekeeper", "node_id": "term:library", "handle": "library",
        "label": "Lorekeeper", "outcome": "done", "summary": "Ledger checked", "at_ms": 0,
    }))
    .unwrap();
    s.add_finished([&record]);
    assert!(s.node(&NodeId::terminal("library")).is_none());
    let after = scene(&s);
    assert!(!after.dwarves.iter().any(|d| d.kind == NodeKind::Lorekeeper));
    for other in &base.dwarves {
        assert_eq!(dwarf(&after, other.id.as_str()).pos, other.pos);
    }
}

#[test]
fn lorekeeper_follows_the_visible_ledger_during_a_room_glide() {
    let mut s = snapshot();
    s.nodes.push(node(
        "lorekeeper",
        NodeKind::Lorekeeper,
        None,
        NodeState::Working,
    ));
    let mut before = scene(&s);
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.glide_rooms(&mut before, 0.0);
    farm.advance(&before, 0.0);
    let mut target = before.clone();
    target.ledger = target.ledger.map(|r| r.translate(vec2(180.0, 40.0)));
    let (pos, size) = super::ledger::librarian(&target).unwrap();
    let reader = target
        .dwarves
        .iter_mut()
        .find(|d| d.spot == Spot::Ledger)
        .unwrap();
    reader.pos = pos;
    reader.size = size;
    farm.glide_rooms(&mut target.clone(), 1.0);
    let mut mid = target.clone();
    farm.glide_rooms(&mut mid, 1.0 + super::GLIDE_S / 2.0);
    assert_ne!(mid.ledger, target.ledger, "room is in transit");
    let placed = farm.advance(&mid, 1.0 + super::GLIDE_S / 2.0);
    let i = mid
        .dwarves
        .iter()
        .position(|d| d.spot == Spot::Ledger)
        .unwrap();
    let expected = super::ledger::librarian(&mid).unwrap();
    assert_eq!((placed[i].pos, mid.dwarves[i].size), expected);
    assert!(mid.ledger.unwrap().contains_rect(Rect::from_center_size(
        placed[i].pos,
        Vec2::splat(mid.dwarves[i].size)
    )));
    assert_eq!(placed[i].heading, None);
}

#[test]
fn side_by_side_groups_walk_around_walls_even_when_interrupted() {
    let mut s = ClanSnapshot::default();
    for i in 0..9 {
        s.nodes.push(node(
            &format!("group-{i}"),
            NodeKind::Terminal,
            None,
            NodeState::Working,
        ));
    }
    let scene = scene(&s);
    let (from, to) = scene
        .dwarves
        .iter()
        .find_map(|a| {
            scene
                .dwarves
                .iter()
                .find(|b| a.id != b.id && a.pos.y == b.pos.y)
                .map(|b| (a, b))
        })
        .expect("several groups share a row");
    let path = route(from.pos, to.pos, &from.spot, &to.spot, &scene);
    assert!(
        path.iter().any(|p| p.y < from.pos.y),
        "must climb above the partition"
    );
    let ladders: Vec<_> = std::iter::once(scene.work_ladder())
        .chain(scene.tunnels.iter().map(|t| scene.tunnel_ladder(t)))
        .collect();
    let passages: Vec<_> = scene
        .work_galleries()
        .into_iter()
        .chain(scene.access_galleries())
        .chain([scene.gallery])
        .collect();
    let walkable = |p| ladders.iter().chain(&passages).any(|r| r.contains(p));
    let target = scene
        .dwarves
        .iter()
        .find(|a| a.pos.y != from.pos.y)
        .unwrap();
    for leg in path.windows(2) {
        let at = leg[0].lerp(leg[1], 0.5);
        // The logical spot can still name the original room while walking elsewhere.
        let changed = route(at, target.pos, &from.spot, &target.spot, &scene);
        assert_eq!(changed[0], at);
        assert_eq!(*changed.last().unwrap(), target.pos);
        for segment in changed.windows(2) {
            for step in 0..=16 {
                let p = segment[0].lerp(segment[1], step as f32 / 16.0);
                assert!(walkable(p), "interrupted route crosses rock at {p:?}");
            }
        }
    }
}

#[test]
fn attention_line_orders_slots_without_gaps_and_keeps_special_rooms() {
    let mut snapshot = snapshot();
    snapshot
        .nodes
        .push(node("envoy", NodeKind::Envoy, None, NodeState::Working));
    snapshot.nodes.push(node(
        "librarian",
        NodeKind::Lorekeeper,
        None,
        NodeState::Working,
    ));
    for n in &mut snapshot.nodes {
        n.terminal_handle = Some(n.id.to_string());
    }
    snapshot.add_king();
    let mut queue = crate::attention::AttentionQueue::default();
    for (name, slot) in [("idle", 3), ("working", 1), ("envoy", 3), ("librarian", 9)] {
        queue.enqueue(snapshot.node(&id(name)).unwrap(), slot, 1);
    }
    let input = FarmInput {
        snapshot: &snapshot,
        attention: queue.ordered_entries(),
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &HashSet::new(),
        now_ms: 0,
    };
    let scene = layout(&input, RECT);
    assert!(scene.comms.is_some());
    assert!(scene.ledger.is_some());
    for (k, name) in ["working", "idle", "envoy", "librarian"].iter().enumerate() {
        let dwarf = scene.dwarf(&id(name)).unwrap();
        assert_eq!(dwarf.spot, Spot::Audience(k));
        assert_eq!(dwarf.pose, Pose::Stand);
        assert!(dwarf.tag.is_some());
    }
    assert_eq!(
        scene
            .dwarves
            .iter()
            .filter(|d| d.id == id("librarian"))
            .count(),
        1
    );
}

#[test]
fn attention_rooms_fit_small_and_large_clans_without_overlaps() {
    for envoy in [false, true] {
        for count in [1, 3, 12, 45, 100] {
            for size in [
                vec2(176.0, 650.0),
                vec2(200.0, 650.0),
                vec2(240.0, 650.0),
                vec2(320.0, 650.0),
                vec2(420.0, 650.0),
                vec2(1280.0, 800.0),
                vec2(2400.0, 1400.0),
            ] {
                let mut snapshot = ClanSnapshot::default();
                snapshot.add_king();
                if envoy {
                    snapshot
                        .nodes
                        .push(node("envoy", NodeKind::Envoy, None, NodeState::Working));
                }
                for i in 0..count {
                    snapshot.nodes.push(node(
                        &format!("store{i}"),
                        NodeKind::Terminal,
                        None,
                        NodeState::Done,
                    ));
                }
                let ready: HashSet<NodeId> = (0..count).map(|i| id(&format!("store{i}"))).collect();
                let mut queue = crate::attention::AttentionQueue::default();
                for i in 0..count {
                    let mut n = node(
                        &format!("d{i}"),
                        NodeKind::Worker,
                        Some("r"),
                        NodeState::Working,
                    );
                    n.terminal_handle = Some(n.id.to_string());
                    if i % 2 == 0 {
                        queue.enqueue(&n, (i % 9 + 1) as u8, i as i64);
                        let apprentices = match i % 6 {
                            0 => 0,
                            2 => 1,
                            _ => 3,
                        };
                        for j in 0..apprentices {
                            let child = node(
                                &format!("child{i}-{j}"),
                                NodeKind::Subagent,
                                Some("r"),
                                NodeState::Working,
                            );
                            snapshot.edges.push(Edge {
                                from: n.id.clone(),
                                to: child.id.clone(),
                                kind: EdgeKind::Subagent,
                            });
                            snapshot.nodes.push(child);
                        }
                    }
                    snapshot.nodes.push(n);
                }
                let scene = layout(
                    &FarmInput {
                        snapshot: &snapshot,
                        attention: queue.ordered_entries(),
                        hidden: &BTreeSet::new(),
                        pr_ready: &ready,
                        building: &HashSet::new(),
                        now_ms: 0,
                    },
                    Rect::from_min_size(Pos2::ZERO, size),
                );
                let room = scene.audience.unwrap();
                assert!((room.right() - scene.throne_hall.left()).abs() < 0.01);
                assert_eq!(room.top(), scene.throne_hall.top());
                assert!(room.top() > scene.surface_y);
                assert!(room.left() >= scene.rect.left());
                assert!(scene.throne_hall.right() <= scene.rect.right());
                let gold = super::gold::alcove(&scene);
                assert!(
                    gold.left() >= scene.rect.left() && gold.right() <= scene.rect.right(),
                    "gold leaves horizontal bounds: {count} {size:?}"
                );
                assert!(scene.storage.contains_rect(gold));
                assert!(scene.ledger.is_none_or(|room| !gold.intersects(room)));
                assert!(
                    scene
                        .tunnels
                        .iter()
                        .all(|t| t.key != TunnelKey::AttentionQueue)
                );
                for tunnel in &scene.tunnels {
                    assert!(!room.intersects(tunnel.chamber));
                }
                for upper in [scene.storage, scene.ledger.unwrap()] {
                    assert!(
                        !room.shrink(0.01).intersects(upper),
                        "{count} {size:?}: {room:?} and {upper:?}"
                    );
                    assert!(!scene.throne_hall.shrink(0.01).intersects(upper));
                }
                if let Some(comms) = scene.comms {
                    assert!(!room.intersects(comms.chamber));
                    assert!(
                        (comms.chamber.left()..=comms.chamber.right())
                            .contains(&comms.dwarf_position().x)
                    );
                    assert!(!scene.throne_hall.intersects(comms.chamber));
                }
                for spot in [Spot::Landing(0), Spot::Storage(0), Spot::Comms] {
                    for pair in scene.upper_shaft(&spot).windows(2) {
                        let interrupted = route(
                            pair[0].lerp(pair[1], 0.5),
                            scene.gallery.center(),
                            &Spot::Landing(0),
                            &Spot::Storage(0),
                            &scene,
                        );
                        for segment in interrupted.windows(2) {
                            let body = Rect::from_two_pos(segment[0], segment[1])
                                .expand(0.4 * scene.cell());
                            {
                                let court = scene.ledger.unwrap();
                                assert!(
                                    !body.shrink(0.01).intersects(court),
                                    "interrupted {spot:?} at {size:?}: {interrupted:?} cuts {court:?}"
                                );
                            }
                        }
                        let shaft = Rect::from_two_pos(pair[0], pair[1])
                            .expand(scene.upper_shaft_half_width(&spot));
                        assert!(
                            shaft.left() >= scene.rect.left() - 0.01
                                && shaft.right() <= scene.rect.right() + 0.01,
                            "{size:?} {count} {envoy}: {spot:?} shaft {shaft:?} outside view"
                        );
                        {
                            let court = scene.ledger.unwrap();
                            assert!(
                                !shaft.shrink(0.01).intersects(court),
                                "{size:?} {count} {envoy}: {spot:?} shaft {shaft:?} overlaps {court:?}"
                            );
                        }
                    }
                }
                let front = scene
                    .dwarf(&NodeId(queue.ordered_entries()[0].node_id.clone()))
                    .unwrap();
                let king = scene.dwarf(&NodeId::king()).unwrap();
                for entry in queue.ordered_entries().iter().skip(1) {
                    let other = scene.dwarf(&NodeId(entry.node_id.clone())).unwrap();
                    assert!(front.pos.distance(king.pos) <= other.pos.distance(king.pos));
                }
                for d in scene
                    .dwarves
                    .iter()
                    .filter(|d| matches!(d.spot, Spot::Audience(_)) || d.kind == NodeKind::Subagent)
                {
                    assert!(
                        room.contains_rect(Rect::from_center_size(d.pos, Vec2::splat(d.size))),
                        "{count} {size:?} {:?}",
                        d.pos
                    );
                }
            }
        }
    }
}

#[test]
fn attention_walks_in_out_and_closes_the_gap_with_selection_intact() {
    let mut snapshot = snapshot();
    for n in &mut snapshot.nodes {
        n.terminal_handle = Some(n.id.to_string());
    }
    snapshot.add_king();
    let mut plan = super::rooms::RoomPlan::default();
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    let mut queue = crate::attention::AttentionQueue::default();
    let normal = attention_scene(&snapshot, &[], &mut plan);
    view.advance(&normal, 0.0);
    for (name, slot) in [("working", 1), ("idle", 1), ("waiting", 3)] {
        queue.enqueue(snapshot.node(&id(name)).unwrap(), slot, 1);
    }
    let queued = attention_scene(&snapshot, queue.ordered_entries(), &mut plan);
    let first = view.advance(&queued, 1.0);
    let k = queued
        .dwarves
        .iter()
        .position(|d| d.id == id("working"))
        .unwrap();
    assert!(
        first[k]
            .pos
            .distance(normal.dwarf(&id("working")).unwrap().pos)
            < 0.001
    );
    assert_ne!(first[k].pos, queued.dwarves[k].pos);
    let settled = view.advance(&queued, 5.0);
    assert_eq!(
        super::hit(&queued, &settled, settled[k].pos),
        Some(id("working"))
    );
    queue.remove(&id("working"));
    let after = attention_scene(&snapshot, queue.ordered_entries(), &mut plan);
    let first = view.advance(&after, 6.0);
    for name in ["working", "idle", "waiting"] {
        let k = after.dwarves.iter().position(|d| d.id == id(name)).unwrap();
        assert!(first[k].pos.distance(queued.dwarf(&id(name)).unwrap().pos) < 0.001);
        if name == "working" {
            assert_ne!(
                first[k].pos, after.dwarves[k].pos,
                "departing dwarf must walk"
            );
        }
    }
    let done = view.advance(&after, 10.0);
    for (d, p) in after.dwarves.iter().zip(done) {
        assert_eq!(d.pos, p.pos);
    }
}

#[test]
fn librarian_walks_back_from_queue_instead_of_snapping() {
    let mut snapshot = ClanSnapshot::default();
    let mut n = node("librarian", NodeKind::Lorekeeper, None, NodeState::Working);
    n.terminal_handle = Some("librarian".into());
    snapshot.nodes.push(n);
    let mut q = crate::attention::AttentionQueue::default();
    q.enqueue(&snapshot.nodes[0], 1, 1);
    let mut plan = super::rooms::RoomPlan::default();
    let queued = attention_scene(&snapshot, q.ordered_entries(), &mut plan);
    let mut view = FarmView::new();
    view.advance(&queued, 0.0);
    let normal = attention_scene(&snapshot, &[], &mut plan);
    let first = view.advance(&normal, 1.0);
    assert_eq!(first[0].pos, queued.dwarves[0].pos);
    let middle = view.advance(&normal, 1.2);
    assert_ne!(middle[0].pos, normal.dwarves[0].pos);
    assert_eq!(view.advance(&normal, 5.0)[0].pos, normal.dwarves[0].pos);
}

fn attention_scene(
    snapshot: &ClanSnapshot,
    attention: &[crate::attention::Entry],
    plan: &mut super::rooms::RoomPlan,
) -> Scene {
    layout_in(
        &FarmInput {
            snapshot,
            attention,
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        },
        RECT,
        plan,
    )
}

#[test]
fn audience_apprentices_walk_from_their_own_spots_without_jumping() {
    let mut snapshot = snapshot();
    for n in &mut snapshot.nodes {
        n.terminal_handle = Some(n.id.to_string());
    }
    let apprentices = ["apprentice", "apprentice-2", "apprentice-3"];
    for name in apprentices {
        snapshot
            .nodes
            .push(node(name, NodeKind::Subagent, None, NodeState::Working));
        snapshot.edges.push(Edge {
            from: id("loose"),
            to: id(name),
            kind: EdgeKind::Subagent,
        });
    }
    snapshot.add_king();
    let mut queue = crate::attention::AttentionQueue::default();
    let mut plan = super::rooms::RoomPlan::default();
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    let normal = attention_scene(&snapshot, &[], &mut plan);
    view.advance(&normal, 0.0);
    for name in ["working", "idle", "loose"] {
        queue.enqueue(snapshot.node(&id(name)).unwrap(), 1, 0);
    }
    let queued = attention_scene(&snapshot, queue.ordered_entries(), &mut plan);
    let parent = dwarf(&queued, "loose");
    let child = dwarf(&queued, "apprentice");
    assert!((child.pos.y + child.size / 2.0 - parent.pos.y - parent.size / 2.0).abs() < 0.01);
    let mut previous = normal.clone();
    let mut sample = |scene: &Scene, start: f64| {
        let parent = scene
            .dwarves
            .iter()
            .position(|d| d.id == id("loose"))
            .unwrap();
        let children =
            apprentices.map(|name| scene.dwarves.iter().position(|d| d.id == id(name)).unwrap());
        let mut walking = false;
        let mut placed = Vec::new();
        for tick in 0..120 {
            placed = view.advance(scene, start + tick as f64 * 0.05);
            for child in children {
                if tick == 0 {
                    assert!(
                        placed[child]
                            .pos
                            .distance(previous.dwarf(&scene.dwarves[child].id).unwrap().pos)
                            < 0.01
                    );
                }
                if let Some(walk) = &view.tracks[&scene.dwarves[child].id].walk {
                    assert!(walk.path.windows(2).any(|pair| {
                        Rect::from_two_pos(
                            super::motion::from_unit(pair[0], scene.rect),
                            super::motion::from_unit(pair[1], scene.rect),
                        )
                        .expand(0.01)
                        .contains(placed[child].pos)
                    }));
                }
            }
            if placed[parent].heading.is_some() {
                walking = true;
            }
        }
        previous = scene.clone();
        assert!(walking);
        for child in children {
            assert!(placed[child].pos.distance(scene.dwarves[child].pos) < 0.01);
        }
    };
    sample(&queued, 1.0);
    queue.remove(&id("working"));
    let gap = attention_scene(&snapshot, queue.ordered_entries(), &mut plan);
    sample(&gap, 7.0);
    queue.remove(&id("loose"));
    let out = attention_scene(&snapshot, queue.ordered_entries(), &mut plan);
    sample(&out, 13.0);
}

#[test]
fn interrupted_audience_walks_use_the_room_and_shaft_instead_of_the_old_destination() {
    let mut snapshot = snapshot();
    let mut queue = crate::attention::AttentionQueue::default();
    for n in &mut snapshot.nodes {
        n.terminal_handle = Some(n.id.to_string());
        queue.enqueue(n, 1, 0);
    }
    let scene = attention_scene(&snapshot, queue.ordered_entries(), &mut Default::default());
    let room = scene.audience.unwrap();
    let x = super::attention::entrance_x(room, scene.court_cell());
    let from = room.center();
    for old in [
        Spot::Landing(3),
        Spot::Chamber(TunnelKey::Run("r".into()), 1),
    ] {
        let path = route(
            from,
            scene.gallery.center(),
            &old,
            &Spot::Landing(0),
            &scene,
        );
        assert_eq!(path[1], pos2(x, from.y));
        assert_eq!(path[2], pos2(x, scene.gallery.center().y));
    }
    let climbing = pos2(x, (room.bottom() + scene.gallery.top()) / 2.0);
    let to = room.center();
    let path = route(climbing, to, &Spot::Audience(1), &Spot::Audience(0), &scene);
    assert!(path.iter().all(|p| p.y <= climbing.y));
    assert_eq!(path, vec![climbing, pos2(x, to.y), to]);
}

#[test]
fn incoming_mail_uses_the_detoured_landing_shaft_beside_a_stacked_court() {
    let mut snapshot = ClanSnapshot::default();
    for name in ["Ash", "Birch", "Cedar", "Pine", "Elm"] {
        let mut n = node(name, NodeKind::Worker, Some("demo"), NodeState::Working);
        n.terminal_handle = Some(name.into());
        snapshot.nodes.push(n);
    }
    snapshot
        .nodes
        .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
    let mut queue = crate::attention::AttentionQueue::default();
    for n in &snapshot.nodes[..3] {
        queue.enqueue(n, 1, 0);
    }
    snapshot.add_king();
    let scene = layout(
        &FarmInput {
            snapshot: &snapshot,
            attention: queue.ordered_entries(),
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        },
        Rect::from_min_size(Pos2::ZERO, vec2(420.0, 800.0)),
    );
    let room = scene.audience.unwrap();
    let x = super::attention::entrance_x(room, scene.court_cell());
    let outgoing = super::mail::path(
        &scene,
        (room.center(), false),
        (scene.gallery.center(), false),
    );
    assert_eq!(outgoing[1], pos2(x, room.center().y));
    assert_eq!(outgoing[2], pos2(x, scene.gallery.center().y));
    for (spot, point) in [
        (Spot::Landing(0), scene.landing.center()),
        (Spot::Storage(0), scene.storage.center()),
        (Spot::Comms, scene.comms.unwrap().dwarf_position()),
    ] {
        let route = super::mail::path(&scene, (point, false), (scene.gallery.center(), false));
        for point in scene.upper_shaft(&spot) {
            assert!(
                route.iter().any(|p| p.distance(point) < 0.01),
                "{spot:?}: {route:?} missing {point:?}"
            );
        }
    }
    let shaft = scene.upper_shaft(&Spot::Landing(0));
    assert_eq!(shaft.len(), 4);
    let path = super::mail::path(
        &scene,
        (scene.user_portal(), true),
        (scene.gallery.center(), false),
    );
    assert!(path.windows(shaft.len()).any(|part| part == shaft));
    // The shared royal row now extends beneath the surface ladder.
    for point in shaft {
        assert!(scene.rect.contains(point));
    }
}

fn apprentice_snapshot(parent: &str) -> ClanSnapshot {
    let mut s = snapshot();
    for n in &mut s.nodes {
        n.terminal_handle = Some(n.id.to_string());
    }
    s.nodes.push(node(
        "apprentice",
        NodeKind::Subagent,
        Some("r1"),
        NodeState::Working,
    ));
    s.edges.push(Edge {
        from: id(parent),
        to: id("apprentice"),
        kind: EdgeKind::Subagent,
    });
    s.add_king();
    s
}

#[test]
fn landing_apprentice_tracks_parent_destination_through_resize_reduce_motion_and_interruption() {
    for reduce in [false, true] {
        for resized in [false, true] {
            let s = apprentice_snapshot("waiting");
            let mut plan = super::rooms::RoomPlan::default();
            let normal = attention_scene(&s, &[], &mut plan);
            let mut view = FarmView::new();
            view.set_reduce_motion(reduce);
            view.advance(&normal, 0.0);
            let mut queue = crate::attention::AttentionQueue::default();
            queue.enqueue(s.node(&id("waiting")).unwrap(), 1, 0);
            let rect = if resized {
                Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))
            } else {
                RECT
            };
            let draw = |entries: &[crate::attention::Entry], plan: &mut super::rooms::RoomPlan| {
                layout_in(
                    &FarmInput {
                        snapshot: &s,
                        attention: entries,
                        hidden: &BTreeSet::new(),
                        pr_ready: &HashSet::new(),
                        building: &HashSet::new(),
                        now_ms: 0,
                    },
                    rect,
                    plan,
                )
            };
            let queued = draw(queue.ordered_entries(), &mut plan);
            let first = view.advance(&queued, 1.0);
            let child = queued
                .dwarves
                .iter()
                .position(|d| d.id == id("apprentice"))
                .unwrap();
            let before = super::motion::from_unit(
                super::motion::to_unit(dwarf(&normal, "apprentice").pos, normal.rect),
                rect,
            );
            assert!(first[child].pos.distance(before) < 0.01);
            assert!(first[child].heading.is_some());
            let walk = view.tracks[&id("apprentice")].walk.as_ref().unwrap();
            let path: Vec<_> = walk
                .path
                .iter()
                .map(|p| super::motion::from_unit(*p, rect))
                .collect();
            for point in queued
                .upper_shaft(&Spot::Landing(0))
                .into_iter()
                .filter(|point| point.y >= before.y)
            {
                assert!(
                    path.iter().any(|p| p.distance(point) < 0.01),
                    "{path:?} missing {point:?}"
                );
            }
            let middle = view.advance(&queued, 1.2)[child].pos;
            queue.remove(&id("waiting"));
            let leaving = draw(queue.ordered_entries(), &mut plan);
            let child = leaving
                .dwarves
                .iter()
                .position(|d| d.id == id("apprentice"))
                .unwrap();
            let rerouted = view.advance(&leaving, 1.2);
            assert!(rerouted[child].pos.distance(middle) < 0.01);
            assert_eq!(
                view.tracks[&id("apprentice")].spot,
                dwarf(&leaving, "waiting").spot
            );
            let done = view.advance(&leaving, 5.0);
            assert!(done[child].pos.distance(dwarf(&leaving, "apprentice").pos) < 0.01);
        }
    }
}

#[test]
fn new_apprentices_keep_walking_after_their_first_frame_with_a_moving_parent() {
    for born in [false, true] {
        for reduce in [false, true] {
            let s = apprentice_snapshot("working");
            let mut before = s.clone();
            before
                .nodes
                .retain(|n| n.id != id("apprentice") && (!born || n.id != id("working")));
            before.edges.clear();
            before.add_king();
            let mut plan = super::rooms::RoomPlan::default();
            let initial = attention_scene(&before, &[], &mut plan);
            let mut view = FarmView::new();
            view.set_reduce_motion(reduce);
            view.advance(&initial, 0.0);
            let mut queue = crate::attention::AttentionQueue::default();
            queue.enqueue(s.node(&id("working")).unwrap(), 1, 0);
            if !born {
                let parent_only = attention_scene(&before, queue.ordered_entries(), &mut plan);
                view.advance(&parent_only, 0.8);
                view.advance(&parent_only, 0.9);
            }
            let scene = attention_scene(&s, queue.ordered_entries(), &mut plan);
            let child = scene
                .dwarves
                .iter()
                .position(|d| d.id == id("apprentice"))
                .unwrap();
            let first = view.advance(&scene, 1.0)[child].pos;
            let second = view.advance(&scene, 1.01)[child];
            assert!(second.heading.is_some());
            assert!(first.distance(second.pos) < 5.0);
            assert!(second.pos.distance(dwarf(&scene, "apprentice").pos) > 1.0);
            assert!(
                view.advance(&scene, 5.0)[child]
                    .pos
                    .distance(dwarf(&scene, "apprentice").pos)
                    < 0.01
            );
        }
    }
}

#[test]
fn apprentices_glide_with_same_room_relocations_instead_of_walking_through_old_rock() {
    let s = apprentice_snapshot("working");
    let scene = scene(&s);
    for reduce in [false, true] {
        let mut view = FarmView::new();
        view.set_reduce_motion(reduce);
        view.advance(&scene, 0.0);
        let mut moved = scene.clone();
        for d in &mut moved.dwarves {
            if d.id == id("working") || d.id == id("apprentice") {
                d.pos += vec2(100.0, 100.0);
            }
        }
        view.advance(&moved, 1.0);
        for name in ["working", "apprentice"] {
            let walk = &view.tracks[&id(name)].walk;
            if reduce {
                assert!(walk.is_none());
            } else {
                let walk = walk.as_ref().unwrap();
                assert_eq!(walk.path.len(), 2);
                assert_eq!(walk.duration_s, super::GLIDE_S);
            }
        }
    }
}

#[test]
fn underground_mail_joins_at_the_actual_shafts_without_a_gallery_center_detour() {
    let scene = scene(&snapshot());
    let from = dwarf(&scene, "working").pos;
    let to = dwarf(&scene, "idle").pos;
    let path = super::mail::path(&scene, (from, false), (to, false));
    assert!(path.iter().all(|p| p.y > scene.gallery.bottom()));
    assert!(!path.contains(&scene.gallery.center()));
    let king = scene.throne_hall.center();
    let path = super::mail::path(&scene, (king, false), (to, false));
    assert!(path.contains(&scene.king_shaft().center_bottom()));
}

#[test]
fn interrupted_walks_and_mail_resolve_the_king_shaft_physically() {
    let mut s = snapshot();
    let mut queue = crate::attention::AttentionQueue::default();
    s.nodes[2].terminal_handle = Some("queued".into());
    queue.enqueue(&s.nodes[2], 1, 0);
    let scene = attention_scene(&s, queue.ordered_entries(), &mut Default::default());
    let to = scene.audience.unwrap().center();
    for shaft in [scene.king_shaft()] {
        let at = pos2(
            shaft.center().x + 0.1 * shaft.width(),
            (shaft.top() + 2.0 * scene.px).min(scene.gallery.top() - scene.px),
        );
        assert!(shaft.contains(at) && !scene.gallery.contains(at));
        for previous in [Spot::Landing(0), Spot::Storage(0), Spot::Audience(0)] {
            let path = route(at, to, &previous, &Spot::Audience(0), &scene);
            assert_eq!(path[1], pos2(shaft.center().x, at.y));
            assert!(path.contains(&shaft.center_bottom()));
            let mail = super::mail::path(&scene, (at, false), (to, false));
            assert_eq!(mail[1], pos2(shaft.center().x, at.y));
            assert!(mail.contains(&shaft.center_bottom()));
        }
    }
}

#[test]
fn audience_row_changes_use_the_ladder_but_court_relocations_glide_everyone_together() {
    let s = apprentice_snapshot("waiting");
    let mut queue = crate::attention::AttentionQueue::default();
    for name in ["working", "waiting"] {
        queue.enqueue(s.node(&id(name)).unwrap(), 1, 0);
    }
    let scene = attention_scene(&s, queue.ordered_entries(), &mut Default::default());
    let mut row = scene.clone();
    row.audience.as_mut().unwrap().max.y += ROW * scene.cell();
    for d in &mut row.dwarves {
        if d.id == id("waiting") || d.id == id("apprentice") {
            d.pos.y += ROW * scene.cell();
        }
    }
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.advance(&scene, 0.0);
    view.advance(&row, 1.0);
    let x = super::attention::entrance_x(scene.audience.unwrap(), scene.cell());
    for name in ["waiting", "apprentice"] {
        let walk = view.tracks[&id(name)].walk.as_ref().unwrap();
        let path: Vec<_> = walk
            .path
            .iter()
            .map(|p| super::motion::from_unit(*p, scene.rect))
            .collect();
        assert!(
            path.iter()
                .any(|p| p.distance(pos2(x, dwarf(&scene, name).pos.y)) < 0.01)
        );
        assert!(
            path.iter()
                .any(|p| p.distance(pos2(x, dwarf(&row, name).pos.y)) < 0.01)
        );
    }
    let mut shifted = scene.clone();
    let offset = vec2(0.0, 0.3 * scene.cell());
    shifted.audience = scene.audience.map(|room| room.translate(offset));
    shifted.throne_hall = scene.throne_hall.translate(offset);
    for d in &mut shifted.dwarves {
        if scene.audience.unwrap().contains(d.pos) || d.spot == Spot::King {
            d.pos += offset;
        }
    }
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.advance(&scene, 0.0);
    view.advance(&shifted, 1.0);
    for name in ["waiting", "apprentice"] {
        let walk = view.tracks[&id(name)].walk.as_ref().unwrap();
        assert_eq!(walk.path.len(), 2);
        assert_eq!(walk.duration_s, super::GLIDE_S);
    }
}

#[test]
fn finishing_apprentices_compacts_the_single_court_row_without_jumping() {
    let mut s = apprentice_snapshot("working");
    s.nodes.push(node(
        "apprentice-2",
        NodeKind::Subagent,
        Some("r1"),
        NodeState::Working,
    ));
    s.edges.push(Edge {
        from: id("working"),
        to: id("apprentice-2"),
        kind: EdgeKind::Subagent,
    });
    s.add_king();
    let mut queue = crate::attention::AttentionQueue::default();
    for name in ["working", "waiting"] {
        queue.enqueue(s.node(&id(name)).unwrap(), 1, 0);
    }
    let mut plan = super::rooms::RoomPlan::default();
    let before = attention_scene(&s, queue.ordered_entries(), &mut plan);
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.glide_rooms(&mut before.clone(), 0.0);
    view.advance(&before, 0.0);
    s.nodes.retain(|n| n.kind != NodeKind::Subagent);
    s.edges.clear();
    s.add_king();
    let after = attention_scene(&s, queue.ordered_entries(), &mut plan);
    assert!((before.audience.unwrap().height() / before.court_cell() - 3.2).abs() < 0.01);
    assert!((after.audience.unwrap().height() / after.court_cell() - 3.2).abs() < 0.01);
    assert!(before.audience.unwrap().width() > after.audience.unwrap().width());
    let old = dwarf(&before, "waiting");
    let new = dwarf(&after, "waiting");
    assert_eq!(old.spot, new.spot);
    assert_eq!(
        old.pos.y, new.pos.y,
        "removing apprentices never adds a royal row"
    );
    let mut frame = after.clone();
    view.glide_rooms(&mut frame, 1.0);
    let placed = view.advance(&frame, 1.0);
    let index = frame
        .dwarves
        .iter()
        .position(|d| d.id == id("waiting"))
        .unwrap();
    assert!(
        placed[index].pos.distance(old.pos) < 0.01,
        "no jump when shrinking starts"
    );
    let mut placed = placed;
    for tick in 1..=80 {
        let time = 1.0 + tick as f64 * 0.05;
        let mut frame = after.clone();
        view.glide_rooms(&mut frame, time);
        placed = view.advance(&frame, time);
    }
    assert!(placed[index].pos.distance(new.pos) < 0.01);
}

#[test]
fn unrecognised_walk_positions_join_the_gallery_without_climbing_to_the_surface() {
    let scene = scene(&snapshot());
    let below = pos2(
        scene.rect.right() + scene.cell(),
        scene.gallery.bottom() + scene.cell(),
    );
    let path = super::motion::gallery_route(below, &Spot::Landing(0), &scene);
    assert_eq!(
        path,
        vec![
            below,
            pos2(scene.work_ladder().center().x, below.y),
            scene.work_ladder().center_top()
        ]
    );
    let above = pos2(
        scene.rect.right() + scene.cell(),
        scene.gallery.top() - scene.px,
    );
    let path = super::motion::gallery_route(above, &Spot::Landing(0), &scene);
    assert!(path.iter().all(|p| p.y >= above.y));
    assert_eq!(path.last().unwrap().y, scene.gallery.center().y);
}

#[test]
fn an_audience_destination_does_not_shortcut_across_rock_from_the_king_shaft() {
    let mut s = snapshot();
    let mut queue = crate::attention::AttentionQueue::default();
    for n in &mut s.nodes {
        n.terminal_handle = Some(n.id.to_string());
        queue.enqueue(n, 1, 0);
    }
    let scene = attention_scene(&s, queue.ordered_entries(), &mut Default::default());
    let to = scene.audience.unwrap().center();
    let from = scene.king_shaft().center_top() + vec2(0.0, scene.px);
    assert!(scene.king_shaft().contains(from) && !scene.gallery.contains(from));
    let path = route(from, to, &Spot::Audience(0), &Spot::Audience(0), &scene);
    assert!(path.len() > 2);
    assert!(path.contains(&scene.king_shaft().center_bottom()));
}

#[test]
fn growing_court_walks_follow_target_rooms_in_the_real_render_order() {
    for new_apprentice in [false, true] {
        let mut s = apprentice_snapshot("working");
        let mut queue = crate::attention::AttentionQueue::default();
        for name in ["working", "waiting"] {
            queue.enqueue(s.node(&id(name)).unwrap(), 1, 0);
        }
        let mut plan = super::rooms::RoomPlan::default();
        let mut before = attention_scene(&s, queue.ordered_entries(), &mut plan);
        let mut view = FarmView::new();
        view.set_reduce_motion(false);
        view.glide_rooms(&mut before, 0.0);
        view.advance(&before, 0.0);
        let moving = if new_apprentice {
            s.nodes.push(node(
                "apprentice-2",
                NodeKind::Subagent,
                Some("r1"),
                NodeState::Working,
            ));
            s.edges.push(Edge {
                from: id("working"),
                to: id("apprentice-2"),
                kind: EdgeKind::Subagent,
            });
            s.add_king();
            "waiting"
        } else {
            queue.enqueue(s.node(&id("idle")).unwrap(), 1, 0);
            "idle"
        };
        let target = attention_scene(&s, queue.ordered_entries(), &mut plan);
        let mut frame = target.clone();
        view.glide_rooms(&mut frame, 1.0);
        assert_eq!(frame.audience, before.audience);
        assert!(target.audience.unwrap().width() > frame.audience.unwrap().width());
        view.advance(&frame, 1.0);
        if let Some(walk) = view.tracks[&id(moving)].walk.as_ref() {
            let path: Vec<_> = walk
                .path
                .iter()
                .map(|p| super::motion::from_unit(*p, frame.rect))
                .collect();
            let x = super::attention::entrance_x(target.audience.unwrap(), target.court_cell());
            let to = dwarf(&target, moving).pos;
            if !new_apprentice {
                assert!(
                    path.iter().any(|p| p.distance(pos2(x, to.y)) < 0.01),
                    "{path:?}"
                );
            }
            assert!(
                path.windows(2)
                    .all(|pair| (pair[0].x - pair[1].x).abs() < 0.01
                        || (pair[0].y - pair[1].y).abs() < 0.01)
            );
            if !new_apprentice {
                assert!(
                    path.iter()
                        .any(|p| p.distance(pos2(x, target.gallery.center().y)) < 0.01)
                );
            }
        } else {
            assert!(new_apprentice);
            assert_eq!(dwarf(&before, moving).pos, dwarf(&target, moving).pos);
        }
        let to = dwarf(&target, moving).pos;
        let mut last = Vec::new();
        for tick in 1..=80 {
            let t = 1.0 + tick as f64 * 0.05;
            let mut frame = target.clone();
            view.glide_rooms(&mut frame, t);
            last = view.advance(&frame, t);
        }
        let index = target
            .dwarves
            .iter()
            .position(|d| d.id == id(moving))
            .unwrap();
        assert!(last[index].pos.distance(to) < 0.01);
    }
}

#[test]
fn surface_stretch_reroutes_toward_audience_use_the_public_entrance() {
    let s = apprentice_snapshot("waiting");
    let mut queue = crate::attention::AttentionQueue::default();
    queue.enqueue(s.node(&id("waiting")).unwrap(), 1, 0);
    let scene = attention_scene(&s, queue.ordered_entries(), &mut Default::default());
    let to = dwarf(&scene, "waiting").pos;
    for x in [
        scene.entrance_x(),
        (scene.entrance_x() + scene.landing.left()) / 2.0,
    ] {
        let from = pos2(x, scene.surface_y - 0.5 * scene.cell());
        let path = route(from, to, &Spot::Audience(1), &Spot::Audience(0), &scene);
        for p in scene.upper_shaft(&Spot::Landing(0)) {
            assert!(
                path.iter().any(|at| at.distance(p) < 0.01),
                "{path:?} missing {p:?}"
            );
        }
        for pair in path.windows(2) {
            if pair[0].y < scene.court().top() && pair[1].y > scene.court().top() {
                assert!(
                    (pair[0].x - scene.upper_shaft(&Spot::Landing(0)).last().unwrap().x).abs()
                        < 0.01
                );
                assert_eq!(pair[0].x, pair[1].x);
            }
        }
    }
}

#[test]
fn same_row_parent_apprentice_mail_is_direct_despite_the_height_offset() {
    let s = apprentice_snapshot("working");
    let mut queue = crate::attention::AttentionQueue::default();
    queue.enqueue(s.node(&id("working")).unwrap(), 1, 0);
    let scene = attention_scene(&s, queue.ordered_entries(), &mut Default::default());
    let parent = dwarf(&scene, "working").pos;
    let child = dwarf(&scene, "apprentice").pos;
    assert_ne!(parent.y, child.y);
    assert_eq!(
        super::mail::path(&scene, (parent, false), (child, false)),
        vec![parent, child]
    );
}

// Exercise frame motion explicitly: a waiting crowd no longer raises the surface.
fn lower_surface(scene: &mut Scene, dy: f32) {
    let offset = vec2(0.0, dy);
    scene.surface_y += dy;
    scene.landing = scene.landing.translate(offset);
    scene.gallery = scene.gallery.translate(offset);
    scene.throne_hall = scene.throne_hall.translate(offset);
    scene.audience = scene.audience.map(|r| r.translate(offset));
    scene.storage = scene.storage.translate(offset);
    scene.ledger = scene.ledger.map(|r| r.translate(offset));
    if let Some(room) = &mut scene.comms {
        room.chamber = room.chamber.translate(offset);
        room.receiver += offset;
    }
    for tunnel in &mut scene.tunnels {
        tunnel.chamber = tunnel.chamber.translate(offset);
        tunnel.label_top += offset;
    }
    for bed in &mut scene.beds {
        bed.rect = bed.rect.translate(offset);
    }
    for dwarf in scene.dwarves.iter_mut().chain(&mut scene.landing_overflow) {
        dwarf.pos += offset;
    }
}

#[test]
fn births_leave_the_drawn_king_shaft_while_the_surface_moves() {
    let mut s = snapshot();
    s.add_king();
    let mut plan = super::rooms::RoomPlan::default();
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    let mut before = attention_scene(&s, &[], &mut plan);
    view.glide_rooms(&mut before, 0.0);
    view.advance(&before, 0.0);
    s.nodes.push(node(
        "new-waiter",
        NodeKind::Worker,
        Some("r1"),
        NodeState::NeedsInput,
    ));
    let mut target = attention_scene(&s, &[], &mut plan);
    lower_surface(&mut target, 32.0);
    let mut frame = target.clone();
    view.glide_rooms(&mut frame, 1.0);
    view.advance(&frame, 1.0);
    let walk = view.tracks[&id("new-waiter")].walk.as_ref().unwrap();
    let path: Vec<_> = walk
        .path
        .iter()
        .map(|p| super::motion::from_unit(*p, frame.rect))
        .collect();
    let origin = frame.hall_door();
    assert!(path[0].distance(origin) < 0.01);
    assert!((path[1].x - origin.x).abs() < 0.01, "{path:?}");
    assert!(path[1].y >= frame.throne_hall.bottom() - frame.px);
}

#[test]
fn departures_use_the_drawn_tunnel_when_its_old_position_overlaps_the_target_gallery() {
    let mut s = snapshot();
    s.add_king();
    let mut plan = super::rooms::RoomPlan::default();
    let before = attention_scene(&s, &[], &mut plan);
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.glide_rooms(&mut before.clone(), 0.0);
    view.advance(&before, 0.0);
    s.nodes
        .iter_mut()
        .find(|n| n.id == id("idle"))
        .unwrap()
        .state = NodeState::NeedsInput;
    let mut target = attention_scene(&s, &[], &mut plan);
    let from = dwarf(&before, "idle").pos;
    let dy = from.y - target.gallery.center().y;
    lower_surface(&mut target, dy);
    assert!(target.gallery.contains(from));
    let mut frame = target.clone();
    view.glide_rooms(&mut frame, 1.0);
    view.advance(&frame, 1.0);
    let walk = view.tracks[&id("idle")].walk.as_ref().unwrap();
    let path: Vec<_> = walk
        .path
        .iter()
        .map(|p| super::motion::from_unit(*p, frame.rect))
        .collect();
    let tunnel = &before.tunnels[tunnel_of(&before, "idle")];
    let corner = pos2(before.tunnel_ladder(tunnel).center().x, from.y);
    assert!(path[0].distance(from) < 0.01);
    assert!(path[1].distance(corner) < 0.01, "{path:?}");
}

#[test]
fn births_target_the_final_tunnel_when_only_work_rooms_are_gliding() {
    let before = scene(&snapshot());
    let mut target = before.clone();
    let index = tunnel_of(&before, "working");
    let key = target.tunnels[index].key.clone();
    let shift = vec2(100.0, 0.0);
    target.tunnels[index].chamber = target.tunnels[index].chamber.translate(shift);
    target.tunnels[index].label_top += shift;
    for d in &mut target.dwarves {
        if matches!(&d.spot, Spot::Chamber(k, _) | Spot::Mouth(k, _) if *k == key) {
            d.pos += shift;
        }
    }
    let mut born = dwarf(&target, "working").clone();
    born.id = id("born-in-moving-room");
    target.dwarves.push(born);
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    let mut initial = before.clone();
    view.glide_rooms(&mut initial, 0.0);
    view.advance(&initial, 0.0);
    let mut frame = target.clone();
    view.glide_rooms(&mut frame, 1.0);
    assert!(view.frame_glide.is_none());
    assert!(!view.room_glides.is_empty());
    view.advance(&frame, 1.0);
    let walk = view.tracks[&id("born-in-moving-room")]
        .walk
        .as_ref()
        .unwrap();
    let path: Vec<_> = walk
        .path
        .iter()
        .map(|p| super::motion::from_unit(*p, frame.rect))
        .collect();
    let tunnel = &target.tunnels[index];
    let corner = pos2(
        target.tunnel_ladder(tunnel).center().x,
        target.access_y(tunnel),
    );
    assert!(path.iter().any(|p| p.distance(corner) < 0.01), "{path:?}");
    let mut settled = target.clone();
    view.glide_rooms(&mut settled, 4.0);
    let placed = view.advance(&settled, 4.0);
    assert!(
        placed
            .last()
            .unwrap()
            .pos
            .distance(dwarf(&target, "born-in-moving-room").pos)
            < 0.01
    );
}

#[test]
fn moving_gallery_routes_do_not_double_back_on_the_shared_ladder() {
    let before = scene(&snapshot());
    let x = before.work_ladder().center().x;
    let from = pos2(x, before.gallery.bottom() + 20.0);
    for shift in [10.0, 100.0] {
        let mut target = before.clone();
        target.gallery = target.gallery.translate(vec2(0.0, shift));
        let to = target.throne_hall.center();
        let path = super::motion::route_between(
            from,
            to,
            &Spot::Landing(0),
            &Spot::King,
            &before,
            &target,
        );
        assert_eq!(path[0], from);
        assert_eq!(path[1], pos2(x, target.gallery.center().y), "{path:?}");
    }
}

#[test]
fn ordinary_vertical_growth_with_a_court_preserves_an_existing_walk() {
    let s = apprentice_snapshot("working");
    let mut queue = crate::attention::AttentionQueue::default();
    assert!(queue.enqueue(s.node(&id("working")).unwrap(), 1, 0));
    let mut plan = super::rooms::RoomPlan::default();
    let before = attention_scene(&s, queue.ordered_entries(), &mut plan);
    let mut target = before.clone();
    lower_surface(&mut target, 32.0);
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.glide_rooms(&mut before.clone(), 0.0);
    view.advance(&before, 0.0);
    view.tracks.get_mut(&id("idle")).unwrap().walk = Some(super::motion::Walk::new(
        &[before.gallery.center(), dwarf(&before, "idle").pos],
        RECT,
        0.9,
    ));
    view.glide_rooms(&mut target, 1.0);
    assert!(view.frame_glide.is_some());
    view.advance(&target, 1.0);
    assert_eq!(view.tracks[&id("idle")].walk.as_ref().unwrap().start_s, 0.9);
}

#[test]
fn resizing_with_a_court_preserves_an_existing_walk() {
    let s = apprentice_snapshot("working");
    let mut queue = crate::attention::AttentionQueue::default();
    assert!(queue.enqueue(s.node(&id("working")).unwrap(), 1, 0));
    let mut plan = super::rooms::RoomPlan::default();
    let before = attention_scene(&s, queue.ordered_entries(), &mut plan);
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.glide_rooms(&mut before.clone(), 0.0);
    view.advance(&before, 0.0);
    view.tracks.get_mut(&id("idle")).unwrap().walk = Some(super::motion::Walk::new(
        &[before.gallery.center(), dwarf(&before, "idle").pos],
        RECT,
        0.9,
    ));
    let mut target = layout_in(
        &FarmInput {
            snapshot: &s,
            attention: queue.ordered_entries(),
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        },
        Rect::from_min_size(Pos2::ZERO, vec2(900.0, 800.0)),
        &mut plan,
    );
    view.glide_rooms(&mut target, 1.0);
    view.advance(&target, 1.0);
    assert_eq!(view.tracks[&id("idle")].walk.as_ref().unwrap().start_s, 0.9);
}

#[test]
fn a_gap_closes_from_its_old_physical_slot_when_the_court_relocates() {
    let mut s = apprentice_snapshot("working");
    let mut queue = crate::attention::AttentionQueue::default();
    assert!(queue.enqueue(s.node(&id("working")).unwrap(), 1, 0));
    assert!(queue.enqueue(s.node(&id("idle")).unwrap(), 2, 0));
    // Leave three occupants so the old physical slot remains inside the resized room.
    for name in ["waiting", "stalled"] {
        assert!(queue.enqueue(s.node(&id(name)).unwrap(), 3, 0));
    }
    let mut plan = super::rooms::RoomPlan::default();
    let before = attention_scene(&s, queue.ordered_entries(), &mut plan);
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.glide_rooms(&mut before.clone(), 0.0);
    view.advance(&before, 0.0);
    queue.remove(&id("working"));
    s.nodes
        .push(node("envoy", NodeKind::Envoy, None, NodeState::Working));
    let mut target = attention_scene(&s, queue.ordered_entries(), &mut plan);
    view.glide_rooms(&mut target, 1.0);
    view.advance(&target, 1.0);
    let walk = view.tracks[&id("idle")].walk.as_ref().unwrap();
    let from = super::motion::from_unit(walk.path[0], RECT);
    let expected = target.audience.unwrap().right_top()
        + (dwarf(&before, "idle").pos - before.audience.unwrap().right_top())
            * (target.px / before.px);
    assert!(from.distance(expected) < 0.01);
    assert!(from.distance(dwarf(&target, "idle").pos) > target.cell());
}

#[test]
fn a_walk_interrupted_by_relocation_starts_from_the_relocated_gallery() {
    let mut s = apprentice_snapshot("working");
    let mut queue = crate::attention::AttentionQueue::default();
    assert!(queue.enqueue(s.node(&id("working")).unwrap(), 1, 0));
    let mut plan = super::rooms::RoomPlan::default();
    let before = attention_scene(&s, queue.ordered_entries(), &mut plan);
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    view.glide_rooms(&mut before.clone(), 0.0);
    view.advance(&before, 0.0);
    view.tracks.get_mut(&id("idle")).unwrap().walk = Some(super::motion::Walk::new(
        &[
            pos2(before.gallery.left() + 20.0, before.gallery.center().y),
            pos2(before.gallery.right() - 20.0, before.gallery.center().y),
            dwarf(&before, "idle").pos,
        ],
        RECT,
        0.9,
    ));
    let old = view.tracks[&id("idle")]
        .walk
        .as_ref()
        .unwrap()
        .sample(RECT, 1.0)
        .0;
    assert!(before.gallery.contains(old));
    assert!(queue.enqueue(s.node(&id("idle")).unwrap(), 2, 1));
    s.nodes
        .push(node("envoy", NodeKind::Envoy, None, NodeState::Working));
    let mut target = attention_scene(&s, queue.ordered_entries(), &mut plan);
    view.glide_rooms(&mut target, 1.0);
    view.advance(&target, 1.0);
    let walk = view.tracks[&id("idle")].walk.as_ref().unwrap();
    let from = super::motion::from_unit(walk.path[0], RECT);
    assert!(target.gallery.contains(from));
    let old_fraction = (old.x - before.gallery.left()) / before.gallery.width();
    let new_fraction = (from.x - target.gallery.left()) / target.gallery.width();
    assert!(
        (new_fraction - old_fraction).abs() < 0.0001,
        "{old:?} -> {from:?}, {:?} -> {:?}, fractions {old_fraction} -> {new_fraction}",
        before.gallery,
        target.gallery
    );
}

#[test]
fn a_scale_step_with_a_court_preserves_an_existing_walk() {
    let mut checked = false;
    for width in [640.0, 720.0, 800.0, 900.0, 1280.0] {
        let mut s = apprentice_snapshot("working");
        let mut queue = crate::attention::AttentionQueue::default();
        assert!(queue.enqueue(s.node(&id("working")).unwrap(), 1, 0));
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(width, 800.0));
        let draw = |s: &ClanSnapshot| {
            layout(
                &FarmInput {
                    snapshot: s,
                    attention: queue.ordered_entries(),
                    hidden: &BTreeSet::new(),
                    pr_ready: &HashSet::new(),
                    building: &HashSet::new(),
                    now_ms: 0,
                },
                rect,
            )
        };
        let before = draw(&s);
        for index in 0..100 {
            s.nodes.push(node(
                &format!("more-work-{index}"),
                NodeKind::Worker,
                Some("r1"),
                NodeState::Working,
            ));
            s.add_king();
            let target = draw(&s);
            if target.px >= before.px
                || super::FrameShape::of(&target).court_stacked()
                    != super::FrameShape::of(&before).court_stacked()
            {
                continue;
            }
            checked = true;
            let mut view = FarmView::new();
            view.set_reduce_motion(false);
            view.glide_rooms(&mut before.clone(), 0.0);
            view.advance(&before, 0.0);
            view.tracks.get_mut(&id("working")).unwrap().walk = Some(super::motion::Walk::new(
                &[before.gallery.center(), dwarf(&before, "working").pos],
                rect,
                0.9,
            ));
            let mut drawn = target;
            view.glide_rooms(&mut drawn, 1.0);
            assert!(view.frame_glide.is_some());
            view.advance(&drawn, 1.0);
            assert_eq!(
                view.tracks[&id("working")].walk.as_ref().unwrap().start_s,
                0.9
            );
            break;
        }
        if checked {
            break;
        }
    }
    assert!(checked);
}

#[test]
fn a_closed_report_does_not_restore_its_dwarf_to_the_audience() {
    let mut snapshot = ClanSnapshot::default();
    let mut closed = node("worker", NodeKind::Worker, None, NodeState::Done);
    closed.live = false;
    closed.dispatch_status = Some(DispatchStatus::Completed);
    snapshot.nodes.push(closed);
    snapshot.add_king();
    let mut report = crate::agent_reports::Report::new(
        &serde_json::json!({"kind":"done","summary":"Finished", "url":"/tmp/report.md"}),
        crate::review::mark::Origin {
            terminal_handle: Some("worker".into()),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    report.node_id = "worker".into();
    let entry = crate::attention::Entry {
        node_id: "worker".into(),
        handle: "worker".into(),
        label: "Closed".into(),
        slot: 0,
        queued_at_ms: 1,
        report: Some(report),
    };
    let mut plan = super::rooms::RoomPlan::default();
    let reports = attention_scene(&snapshot, &[entry], &mut plan);
    assert!(reports.dwarf(&id("worker")).is_none());
    assert!(reports.audience.is_none());
    assert!(
        attention_scene(&snapshot, &[], &mut plan)
            .dwarf(&id("worker"))
            .is_none()
    );
}

#[test]
fn inspector_has_own_post_and_walks_to_the_current_candidate() {
    let mut snapshot = ClanSnapshot::default();
    snapshot.inspector_enabled = true;
    snapshot.nodes.push(node(
        "builder",
        NodeKind::Terminal,
        None,
        NodeState::Working,
    ));
    let before = scene(&snapshot);
    snapshot.nodes.push(node(
        "inspector",
        NodeKind::Inspector,
        None,
        NodeState::Working,
    ));
    let posted = scene(&snapshot);
    assert_eq!(dwarf(&before, "builder").pos, dwarf(&posted, "builder").pos);
    assert_eq!(dwarf(&posted, "inspector").spot, Spot::Storage(usize::MAX));
    assert_eq!(dwarf(&posted, "inspector").pose, Pose::Stand);
    snapshot.inspector_target = Some(id("builder"));
    let visiting = scene(&snapshot);
    assert_eq!(
        dwarf(&visiting, "inspector").spot,
        Spot::Trail(id("builder"), 0)
    );
    assert!(
        dwarf(&visiting, "inspector")
            .pos
            .distance(dwarf(&visiting, "builder").pos)
            < visiting.cell()
    );
    assert_eq!(
        crate::ui::dwarf::Look::for_role(crate::ui::dwarf::Role::Inspector, 0).tool,
        crate::ui::dwarf::Tool::Lantern
    );
}

#[test]
fn inspector_post_survives_collapsed_resting_area_without_showing_hidden_target() {
    let mut snapshot = ClanSnapshot::default();
    snapshot.inspector_enabled = true;
    let mut sleeper = node("sleeper", NodeKind::Terminal, None, NodeState::Idle);
    sleeper.parked_at_ms = Some(1);
    snapshot.nodes.push(sleeper);
    snapshot.nodes.push(node(
        "inspector",
        NodeKind::Inspector,
        None,
        NodeState::Working,
    ));
    snapshot.inspector_target = Some(id("sleeper"));
    let input = FarmInput {
        attention: &[],
        snapshot: &snapshot,
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &HashSet::new(),
        now_ms: 2,
    };
    let mut plan = super::rooms::RoomPlan::default();
    plan.resting_collapsed = true;
    let scene = layout_in(&input, RECT, &mut plan);
    assert!(scene.dwarf(&id("sleeper")).is_none());
    assert_eq!(dwarf(&scene, "inspector").spot, Spot::Storage(usize::MAX));
}

#[test]
fn a_side_conversation_keeps_a_ready_dwarf_in_storage_until_hold_release() {
    use crate::review::{MarkSource, Origin, ReadyMark, ReviewQueue};
    let url = "https://github.com/o/r/pull/1";
    let mut queue = ReviewQueue::default();
    queue.add(&ReadyMark::new(url, None, None, Origin::default(), MarkSource::Tool, 1).unwrap());
    let mut snapshot = ClanSnapshot::default();
    snapshot
        .nodes
        .push(node("reviewer", NodeKind::Terminal, None, NodeState::Idle));
    let make_scene = |queue: &ReviewQueue, snapshot: &ClanSnapshot| {
        let held = queue.holds_review(queue.get(url).unwrap(), 2);
        scene_with(
            snapshot,
            &BTreeSet::new(),
            if held { &["reviewer"] } else { &[] },
        )
    };
    assert!(matches!(
        dwarf(&make_scene(&queue, &snapshot), "reviewer").spot,
        Spot::Storage(_)
    ));
    snapshot.nodes[0].state = NodeState::Working;
    assert!(matches!(
        dwarf(&make_scene(&queue, &snapshot), "reviewer").spot,
        Spot::Storage(_)
    ));
    snapshot.nodes[0].state = NodeState::NeedsInput;
    assert!(matches!(
        dwarf(&make_scene(&queue, &snapshot), "reviewer").spot,
        Spot::Landing(_)
    ));
    snapshot.nodes[0].state = NodeState::Working;
    queue.set_review_hold(url, true);
    assert!(matches!(
        dwarf(&make_scene(&queue, &snapshot), "reviewer").spot,
        Spot::Chamber(..)
    ));
    queue.set_review_hold(url, false);
    assert!(matches!(
        dwarf(&make_scene(&queue, &snapshot), "reviewer").spot,
        Spot::Storage(_)
    ));
    let attention = [crate::attention::Entry {
        node_id: "reviewer".into(),
        handle: "reviewer".into(),
        label: "reviewer".into(),
        slot: 1,
        queued_at_ms: 1,
        report: None,
    }];
    let held = HashSet::from([id("reviewer")]);
    let input = FarmInput {
        attention: &attention,
        snapshot: &snapshot,
        hidden: &BTreeSet::new(),
        pr_ready: &held,
        building: &HashSet::new(),
        now_ms: 2,
    };
    assert!(matches!(
        dwarf(&layout(&input, RECT), "reviewer").spot,
        Spot::Audience(_)
    ));
}

#[test]
fn unacknowledged_reports_never_assign_audience_but_keybind_slots_do() {
    for kind in ["done", "question", "blocked"] {
        for role in [NodeKind::Terminal, NodeKind::Lorekeeper, NodeKind::Envoy] {
            let dir = tempfile::tempdir().unwrap();
            let mut reporter = node("term:reporter", role, None, NodeState::Working);
            reporter.terminal_handle = Some("reporter".into());
            let mut snapshot = ClanSnapshot::default();
            snapshot.nodes.push(reporter.clone());
            snapshot.add_king();
            let report = crate::agent_reports::Report::new(
                &serde_json::json!({"kind":kind,"summary":"Still unacknowledged"}),
                crate::review::mark::Origin {
                    terminal_handle: Some("reporter".into()),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
            crate::agent_reports::Store::open(&dir.path().join(crate::agent_reports::FILE))
                .unwrap()
                .accept(report)
                .unwrap();
            let mut queue =
                crate::attention::AttentionQueue::load(dir.path().join(crate::attention::FILE));
            snapshot.apply_reports(queue.ordered_entries());
            assert_eq!(
                snapshot.node(&reporter.id).unwrap().state,
                NodeState::Working
            );
            for reviewing in [false, true] {
                let ready = if reviewing {
                    HashSet::from([reporter.id.clone()])
                } else {
                    HashSet::new()
                };
                let hidden = BTreeSet::new();
                let building = HashSet::new();
                let input = FarmInput {
                    snapshot: &snapshot,
                    attention: &[],
                    hidden: &hidden,
                    pr_ready: &ready,
                    building: &building,
                    now_ms: 2,
                };
                let before = layout(&input, RECT);
                let after = layout(
                    &FarmInput {
                        attention: queue.ordered_entries(),
                        ..input
                    },
                    RECT,
                );
                assert!(after.audience.is_none(), "{kind} {role:?}");
                assert_eq!(
                    after.dwarf(&reporter.id).unwrap().spot,
                    before.dwarf(&reporter.id).unwrap().spot,
                    "report must preserve review and role routing"
                );
            }
            assert!(queue.toggle_slot(&reporter, 2, 3));
            let placed =
                attention_scene(&snapshot, queue.ordered_entries(), &mut Default::default());
            assert!(matches!(
                placed.dwarf(&reporter.id).unwrap().spot,
                Spot::Audience(_)
            ));
            assert!(queue.toggle_slot(&reporter, 2, 4));
            let removed =
                attention_scene(&snapshot, queue.ordered_entries(), &mut Default::default());
            assert!(
                removed.audience.is_none(),
                "report must not keep a dwarf after slot removal"
            );
            assert_eq!(queue.ordered_entries().len(), 1, "report remains available");
        }
    }
}

#[test]
fn right_edge_gems_have_reserved_space_inside_a_full_treasury() {
    for (width, height) in [(1280.0, 800.0), (700.0, 800.0), (600.0, 1000.0)] {
        for count in [6, 0, 20] {
            let mut s = snapshot();
            let mut pr = HashSet::new();
            for i in 0..count {
                let name = format!("review-{i}");
                pr.insert(id(&name));
                s.nodes
                    .push(node(&name, NodeKind::Terminal, None, NodeState::Idle));
            }
            let input = FarmInput {
                attention: &[],
                snapshot: &s,
                hidden: &BTreeSet::new(),
                pr_ready: &pr,
                building: &HashSet::new(),
                now_ms: 0,
            };
            let scene = layout(&input, Rect::from_min_size(Pos2::ZERO, vec2(width, height)));
            let gold = super::gold::area(&scene);
            assert!(
                scene.storage.contains_rect(gold),
                "pile leaves treasury at {width}px, {count} reviews"
            );
            assert!(
                gold.left() >= scene.throne_hall.right(),
                "gold must be right of the King's right torch"
            );
            assert!(scene.rect.contains_rect(gold));
            assert!(
                scene.ledger.is_none_or(|room| !gold.intersects(room)),
                "gold overlaps Ledger"
            );
            assert!(gold.bottom() < scene.gallery.top());
            for dwarf in &scene.dwarves {
                let body = Rect::from_center_size(dwarf.pos, Vec2::splat(dwarf.size));
                assert!(!gold.intersects(body), "gold hidden by {}", dwarf.id);
            }
        }
    }
}

#[test]
fn throne_row_and_dug_tunnels_fit_short_panes_with_all_nine_slots() {
    let mut snapshot = typical_clan(32);
    snapshot.inspector_enabled = true;
    snapshot.nodes.push(node(
        "librarian",
        NodeKind::Lorekeeper,
        None,
        NodeState::Idle,
    ));
    let mut queue = crate::attention::AttentionQueue::default();
    for (i, n) in snapshot
        .nodes
        .iter_mut()
        .filter(|n| n.kind == NodeKind::Worker)
        .take(9)
        .enumerate()
    {
        n.state = NodeState::Working;
        n.terminal_handle = Some(n.id.to_string());
        queue.enqueue(n, i as u8 + 1, 0);
    }
    let mut ready = HashSet::new();
    for i in 0..6 {
        let n = node(
            &format!("review-{i}"),
            NodeKind::Terminal,
            None,
            NodeState::Done,
        );
        ready.insert(n.id.clone());
        snapshot.nodes.push(n);
    }
    for i in 0..4 {
        let mut n = node(
            &format!("sleeper-{i}"),
            NodeKind::Terminal,
            None,
            NodeState::Idle,
        );
        n.parked_at_ms = Some(1);
        snapshot.nodes.push(n);
    }
    let input = FarmInput {
        snapshot: &snapshot,
        attention: queue.ordered_entries(),
        hidden: &BTreeSet::new(),
        pr_ready: &ready,
        building: &HashSet::new(),
        now_ms: 0,
    };
    let mut plan = super::rooms::RoomPlan::default();
    // Resize the same saved plan down and back up, including a nonzero pane origin.
    for size in [
        vec2(1280.0, 800.0),
        vec2(480.0, 360.0),
        vec2(320.0, 240.0),
        vec2(1280.0, 800.0),
    ] {
        let rect = Rect::from_min_size(pos2(19.0, 37.0), size);
        if size == vec2(480.0, 360.0) {
            // A saved plan can claim this pane size while retaining the old,
            // clipped grid. Loading it must refit even without a resize event.
            let mut saved = serde_json::to_value(&plan).unwrap();
            saved["fit"]["size"] = serde_json::json!([size.x, size.y]);
            plan = serde_json::from_value(saved).unwrap();
        }
        let scene = layout_in(&input, rect, &mut plan);
        let audience = scene.audience.unwrap();
        for section in [audience, scene.throne_hall, scene.storage] {
            assert!(rect.contains_rect(section), "{size:?}: {section:?}");
            assert!((section.top() - scene.throne_hall.top()).abs() < 0.01);
            assert!((section.bottom() - scene.throne_hall.bottom()).abs() < 0.01);
        }
        let row_y = scene.throne_hall.top() + super::attention::FIRST_ROW_Y * scene.court_cell();
        for d in &scene.dwarves {
            let body = Rect::from_center_size(d.pos, Vec2::splat(d.size));
            assert!(
                rect.expand(0.01).contains_rect(body),
                "{size:?}: {} {body:?}",
                d.id
            );
            if matches!(d.spot, Spot::Audience(_) | Spot::King | Spot::Storage(_))
                && d.kind != NodeKind::Inspector
            {
                assert!(
                    (d.pos.y - row_y).abs() < 0.01,
                    "{} left the royal row",
                    d.id
                );
            }
        }
        assert_eq!(
            scene
                .dwarves
                .iter()
                .filter(|d| matches!(d.spot, Spot::Audience(_)))
                .count(),
            9
        );
        for tunnel in &scene.tunnels {
            assert!(
                rect.contains_rect(tunnel.chamber),
                "{size:?}: {} {:?}",
                tunnel.label,
                tunnel.chamber
            );
            assert!(tunnel.chamber.top() > scene.court().bottom());
        }
        for bed in &scene.beds {
            assert!(rect.contains_rect(bed.rect));
        }
        for point in scene.upper_shaft(&Spot::Landing(0)) {
            assert!(rect.contains(point));
        }
        assert!(rect.contains_rect(super::gold::alcove(&scene)));
        assert!(scene.gallery.top() > scene.court().bottom());
    }
}

#[test]
fn royal_row_fills_width_proportionally_and_reserves_the_right_edge_pile() {
    for audience_count in [0, 1, 9] {
        for reviews in [0, 1, 6, 20] {
            let mut snapshot = ClanSnapshot::default();
            snapshot.add_king();
            snapshot
                .nodes
                .push(node("envoy", NodeKind::Envoy, None, NodeState::Working));
            let mut queue = crate::attention::AttentionQueue::default();
            for i in 0..audience_count {
                let mut n = node(
                    &format!("audience-{i}"),
                    NodeKind::Terminal,
                    None,
                    NodeState::Working,
                );
                n.terminal_handle = Some(n.id.to_string());
                queue.enqueue(&n, i as u8 + 1, 0);
                snapshot.nodes.push(n);
            }
            let mut ready = HashSet::new();
            for i in 0..reviews {
                let n = node(
                    &format!("review-{i}"),
                    NodeKind::Terminal,
                    None,
                    NodeState::Done,
                );
                ready.insert(n.id.clone());
                if i == 0 {
                    for j in 0..3 {
                        let child = node(
                            &format!("review-child-{j}"),
                            NodeKind::Subagent,
                            None,
                            NodeState::Working,
                        );
                        snapshot.edges.push(Edge {
                            from: n.id.clone(),
                            to: child.id.clone(),
                            kind: EdgeKind::Subagent,
                        });
                        snapshot.nodes.push(child);
                    }
                }
                snapshot.nodes.push(n);
            }
            let input = FarmInput {
                snapshot: &snapshot,
                attention: queue.ordered_entries(),
                hidden: &BTreeSet::new(),
                pr_ready: &ready,
                building: &HashSet::new(),
                now_ms: 0,
            };
            let mut plan = super::rooms::RoomPlan::default();
            let mut proportions: Option<(f32, f32)> = None;
            for size in [
                vec2(1280.0, 800.0),
                vec2(480.0, 360.0),
                vec2(320.0, 240.0),
                vec2(1280.0, 800.0),
            ] {
                let rect = Rect::from_min_size(pos2(23.0, 41.0), size);
                let scene = layout_in(&input, rect, &mut plan);
                let row = scene.court();
                assert!((row.left() - rect.left()).abs() < 0.01);
                assert!((row.right() - rect.right()).abs() < 0.01);
                assert!((scene.throne_hall.right() - scene.storage.left()).abs() < 0.01);
                let fraction = (
                    scene.throne_hall.width() / size.x,
                    scene.storage.width() / size.x,
                );
                if let Some((king, treasury)) = proportions {
                    assert!((fraction.0 - king).abs() < 0.0001);
                    assert!((fraction.1 - treasury).abs() < 0.0001);
                }
                proportions = Some(fraction);
                if let Some(audience) = scene.audience {
                    assert!((audience.left() - rect.left()).abs() < 0.01);
                    assert!((audience.right() - scene.throne_hall.left()).abs() < 0.01);
                    assert!((audience.top() - row.top()).abs() < 0.01);
                    assert!((audience.bottom() - row.bottom()).abs() < 0.01);
                }
                let display = super::gold::alcove(&scene);
                assert!(scene.storage.contains_rect(display));
                let gold = super::gold::spend_alcove(&scene);
                let gems = super::gold::area(&scene);
                let wall = super::gold::partition(&scene);
                assert!(!gold.intersects(gems));
                assert!(gold.bottom() < gems.top(), "gold stays above gems");
                assert!((gold.center().x - gems.center().x).abs() < 0.01);
                assert!(gems.width() <= 1.21 * scene.court_cell());
                assert!(scene.storage.contains_rect(wall));
                assert!(!display.intersects(wall));
                assert!(
                    (scene.storage.right() - display.right() - 0.4 * scene.court_cell()).abs()
                        < 0.01
                );
                assert!(!display.intersects(scene.throne_hall));
                assert!(scene.audience.is_none_or(|r| !display.intersects(r)));
                let mut view = FarmView::new();
                let placed = view.advance(&scene, 0.0);
                for d in scene.dwarves.iter().filter(|d| {
                    matches!(
                        scene.destination(d),
                        Spot::Storage(_) | Spot::Audience(_) | Spot::King
                    )
                }) {
                    let body = Rect::from_center_size(d.pos, Vec2::splat(d.size));
                    assert!(
                        row.expand(0.01).contains_rect(body),
                        "{size:?}: {} {body:?}",
                        d.id
                    );
                    assert!(!display.intersects(body), "pile covers {}", d.id);
                    assert!(!wall.intersects(body), "wall covers {}", d.id);
                    assert_eq!(super::hit(&scene, &placed, d.pos), Some(d.id.clone()));
                }
            }
        }
    }
}

#[test]
fn attention_surface_queue_is_grounded_and_right_of_portal() {
    for size in [vec2(480.0, 360.0), vec2(1280.0, 800.0)] {
        for count in [1, 4, 24] {
            let mut snapshot = typical_clan(0);
            for i in 0..count {
                snapshot.nodes.push(node(
                    &format!("waiting-{i}"),
                    NodeKind::Terminal,
                    None,
                    NodeState::NeedsInput,
                ));
            }
            let scene = layout(
                &FarmInput {
                    snapshot: &snapshot,
                    attention: &[],
                    hidden: &BTreeSet::new(),
                    pr_ready: &HashSet::new(),
                    building: &HashSet::new(),
                    now_ms: 0,
                },
                Rect::from_min_size(Pos2::ZERO, size),
            );
            let mut last_x = scene.user_portal().x + PORTAL_W * scene.px / 2.0;
            for d in scene
                .dwarves
                .iter()
                .filter(|d| matches!(d.spot, Spot::Landing(_)))
            {
                assert!(
                    d.pos.x - d.size / 2.0 > last_x,
                    "queue follows the portal without overlap"
                );
                assert!(
                    (d.pos.y + d.size / 2.0 - scene.surface_y).abs() < 0.01,
                    "feet stay on the ground"
                );
                last_x = d.pos.x + d.size / 2.0;
            }
        }
    }
}

#[test]
fn a_risen_dwarf_keeps_its_old_face_undead() {
    let mut s = snapshot();
    s.risen.insert(id("loose"), crate::risen::fixture("loose"));
    let scene = scene(&s);
    let risen = dwarf(&scene, "loose");
    assert_eq!(
        risen.risen.map(|r| r.face_seed),
        Some(crate::ui::dwarf::seed_of("term:old-loose"))
    );
    assert!(dwarf(&scene, "idle").risen.is_none());
    let look = super::dwarf_look(risen);
    let old = crate::ui::dwarf::Look::for_role(
        crate::ui::dwarf::Role::Miner,
        crate::ui::dwarf::seed_of("term:old-loose"),
    );
    assert!(look.risen && look.extras.stitches);
    assert_eq!(
        (
            look.hair_style,
            look.beard,
            look.brows,
            look.nose,
            look.nose_size
        ),
        (
            old.hair_style,
            old.beard,
            old.brows,
            old.nose,
            old.nose_size
        )
    );
}

/// Every hold size the layout tests cover.
const HOLD_SIZES: [(f32, f32); 17] = [
    (176.0, 180.0),
    (176.0, 240.0),
    (176.0, 650.0),
    (200.0, 650.0),
    (240.0, 650.0),
    (320.0, 240.0),
    (320.0, 800.0),
    (420.0, 600.0),
    (480.0, 360.0),
    (600.0, 800.0),
    (640.0, 400.0),
    (900.0, 650.0),
    (1092.0, 1444.0),
    (1280.0, 800.0),
    (1573.0, 1136.0),
    (1920.0, 1080.0),
    (2560.0, 1600.0),
];

/// A clan of `count` working dwarves and `waiting` ones queued on the landing.
fn queued_clan(count: usize, waiting: usize, envoy: bool) -> ClanSnapshot {
    let mut clan = typical_clan(count);
    clan.nodes.retain(|n| n.kind != NodeKind::Envoy);
    for i in 0..waiting {
        clan.nodes.push(node(
            &format!("waiting-{i}"),
            NodeKind::Terminal,
            None,
            NodeState::NeedsInput,
        ));
    }
    if envoy {
        clan.nodes
            .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
    }
    clan
}

fn scene_sized(clan: &ClanSnapshot, width: f32, height: f32) -> Scene {
    layout(
        &FarmInput {
            attention: &[],
            snapshot: clan,
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        },
        Rect::from_min_size(pos2(17.0, 31.0), vec2(width, height)),
    )
}

/// Asserts the plot stands on the hold's ground, clear of the throne hall, between the last
/// building's roof and the pithead winch, the portal and the landing.
fn assert_plot_clear(scene: &Scene, at: &str) -> Rect {
    let plot = scene
        .graveyard
        .unwrap_or_else(|| panic!("{at}: no graveyard"));
    let px = super::graveyard::plot_px(plot);
    assert!(scene.rect.contains_rect(plot), "{at}");
    assert_eq!(plot.bottom(), scene.surface_y, "{at}");
    let last = scene
        .comms
        .map_or(scene.ledger.unwrap(), |temple| temple.chamber);
    // The roof overhangs the wall by 4 texels, with its stroke.
    assert!(last.right() + 5.0 * px < plot.left(), "{at}: buildings");
    let arch = scene.user_portal().x - PORTAL_W / 2.0 * scene.px;
    for (name, left) in [
        ("winch", scene.winch().left()),
        ("portal", arch),
        ("landing", scene.landing.left()),
    ] {
        assert!(plot.right() < left, "{at}: {name}");
    }
    assert!(!plot.intersects(scene.throne_hall), "{at}: throne hall");
    plot
}

/// Asserts a queue too long for the landing still shows its head beside the `+N` chip.
fn assert_head_beside_chip(scene: &Scene, at: &str) {
    if !scene.landing_overflow.is_empty() {
        assert!(
            !super::landing::visible_ids(scene).is_empty(),
            "{at}: the head of the queue"
        );
    }
}

#[test]
fn the_graveyard_stands_on_the_strip_at_every_size_and_queue() {
    let mut scales = Vec::new();
    for envoy in [false, true] {
        for count in [0, 5, 100] {
            for waiting in [0, 5, 20] {
                for (width, height) in [
                    (420.0, 600.0),
                    (600.0, 800.0),
                    (800.0, 650.0),
                    (1100.0, 900.0),
                    (1280.0, 800.0),
                    (2400.0, 1300.0),
                ] {
                    let scene = scene_sized(&queued_clan(count, waiting, envoy), width, height);
                    let at = format!("{width}x{height}, envoy {envoy}, {count}+{waiting}");
                    let plot = assert_plot_clear(&scene, &at);
                    // A strip held to its floor leaves the landing what it can.
                    let a = scene.cell();
                    if width - 6.5 * a - super::landing::MIN_WIDTH >= 0.45 * width {
                        assert_head_beside_chip(&scene, &at);
                    }
                    if width == 600.0 {
                        // The shortest stone is 12 texels.
                        let stone = 12.0 * super::graveyard::plot_px(plot);
                        assert!(stone >= 8.0, "{at}: {stone}");
                    }
                    scales.push(scene.px);
                }
            }
        }
    }
    let large = scales.iter().any(|&px| px >= 3.5);
    let packed = scales.iter().any(|&px| px <= 1.0);
    assert!(large && packed, "{scales:?}");
}

#[test]
fn the_strip_holds_the_graveyard_and_the_landing_takes_what_is_left() {
    for envoy in [false, true] {
        for (count, waiting) in [(0, 0), (1, 0), (5, 2), (30, 12), (5, 60)] {
            for (width, height) in HOLD_SIZES {
                let scene = scene_sized(&queued_clan(count, waiting, envoy), width, height);
                let at = format!("{width}x{height}, envoy {envoy}, {count}+{waiting}");
                assert_plot_clear(&scene, &at);
                let a = scene.cell();
                let buildings = if envoy { 262.0 } else { 98.0 };
                let strip = buildings + super::surface::GRAVEYARD_W + 8.0;
                let available = (width - 6.5 * a - super::landing::MIN_WIDTH).max(width * 0.45);
                let px = scene
                    .px
                    .clamp(1.0, 2.0)
                    .min(available / strip)
                    .min(height * 0.35 / 64.0)
                    .max(0.01);
                let archive = scene.ledger.unwrap();
                assert!(
                    (archive.width() - 82.0 * px).abs() < 1e-3,
                    "{at}: {archive:?}"
                );
                let plot = scene.graveyard.unwrap();
                let left = scene.rect.left() + buildings * px;
                assert!((plot.left() - left).abs() < 1e-3, "{at}: {plot:?}");
                assert!((plot.width() - super::surface::GRAVEYARD_W * px).abs() < 1e-3);
                let start = scene.rect.left() + strip * px + 3.15 * a;
                assert!(
                    (scene.landing.left() - start).abs() < 1e-3,
                    "{at}: the landing starts after the strip and the portal"
                );
                let free = scene.rect.right() - scene.landing.left();
                let end = scene.rect.right() - (5.25 * a).min(free * 0.3) - 0.25 * a;
                assert!(
                    (scene.landing.right() - end).abs() < 1e-3,
                    "{at}: the landing keeps the rest"
                );
            }
        }
    }
}

#[test]
fn a_large_cell_hold_shows_the_graveyard_and_the_head_of_the_queue() {
    // An 1100-wide hold with the Envoy live, kept at px 3.5 as its queue grows.
    let mut plan = super::rooms::RoomPlan::default();
    let rect = Rect::from_min_size(pos2(17.0, 31.0), vec2(1100.0, 1000.0));
    // The waiting dwarves share one repo, so a longer queue adds no room.
    let queued = |count: usize, n: usize| {
        let mut clan = queued_clan(count, n, true);
        for dwarf in &mut clan.nodes {
            if dwarf.id.as_str().starts_with("waiting-") {
                dwarf.worktree_path = Some(format!("/x/orca/workspaces/queue/{}", dwarf.id));
            }
        }
        clan
    };
    super::rooms_tests::frame_in(&queued(5, 2), &mut plan, 0, rect);
    // And one fitted to 20 dwarves across 4 repos.
    let spread = |n: usize| {
        let mut clan = queued(0, n);
        for i in 0..20 {
            let mut dwarf = node(
                &format!("dwarf-{i}"),
                NodeKind::Terminal,
                None,
                NodeState::Working,
            );
            dwarf.worktree_path = Some(format!("/x/orca/workspaces/repo-{}/wt-{i}", i % 4));
            clan.nodes.push(dwarf);
        }
        scene_sized(&clan, 1100.0, 900.0)
    };
    for waiting in [2, 8] {
        let large = super::rooms_tests::frame_in(&queued(5, waiting), &mut plan, 0, rect);
        assert_eq!(large.px, 3.5);
        for scene in [large, spread(waiting)] {
            let at = format!("px {}, {waiting} waiting", scene.px);
            assert_plot_clear(&scene, &at);
            assert!(
                !super::landing::visible_ids(&scene).is_empty(),
                "{at}: the head of the queue"
            );
            if waiting == 8 {
                assert!(!scene.landing_overflow.is_empty(), "{at}: the +N chip");
            }
        }
    }
}

#[test]
fn answered_dwarf_returns_to_tunnel_with_its_report_still_open() {
    let mut raw = ClanSnapshot::default();
    raw.nodes.push(node(
        "reporter",
        NodeKind::Terminal,
        None,
        NodeState::NeedsInput,
    ));
    raw.add_king();
    let mut report = crate::agent_reports::Report::new(
        &serde_json::json!({"kind":"question", "summary":"Which tunnel?"}),
        crate::review::Origin {
            terminal_handle: Some("reporter".into()),
            ..Default::default()
        },
        0,
    )
    .unwrap();
    report.node_id = "reporter".into();
    let entries = [crate::attention::Entry {
        node_id: "reporter".into(),
        handle: "reporter".into(),
        label: "reporter".into(),
        slot: 0,
        queued_at_ms: 0,
        report: Some(report),
    }];
    let mut plan = super::rooms::RoomPlan::default();
    let mut frame = |state, now_ms| {
        raw.nodes[0].state = state;
        let mut snapshot = raw.clone();
        snapshot.apply_reports(&entries);
        if state == NodeState::Working {
            assert_eq!(snapshot.node(&id("reporter")).unwrap().state, state);
        }
        let scene = layout_in(
            &FarmInput {
                snapshot: &snapshot,
                attention: &entries,
                hidden: &BTreeSet::new(),
                pr_ready: &HashSet::new(),
                building: &HashSet::new(),
                now_ms,
            },
            RECT,
            &mut plan,
        );
        assert!(snapshot.pending_reports.contains_key(&id("reporter")));
        assert!(!entries[0].report.as_ref().unwrap().acknowledged);
        scene.dwarf(&id("reporter")).unwrap().spot.clone()
    };
    assert!(matches!(frame(NodeState::NeedsInput, 0), Spot::Landing(_)));
    assert!(
        matches!(frame(NodeState::Working, 100), Spot::Landing(_)),
        "debounce a tool blip"
    );
    assert!(matches!(
        frame(NodeState::NeedsInput, 500),
        Spot::Landing(_)
    ));
    assert!(matches!(frame(NodeState::Working, 1000), Spot::Landing(_)));
    assert!(matches!(frame(NodeState::Working, 2999), Spot::Landing(_)));
    assert!(
        matches!(frame(NodeState::Working, 3000), Spot::Chamber(..)),
        "resumed work must leave the surface even with an open report"
    );
    assert!(
        matches!(frame(NodeState::Idle, 4000), Spot::Landing(_)),
        "unanswered idle dwarf still waits"
    );
    assert!(
        matches!(frame(NodeState::Done, 5000), Spot::Landing(_)),
        "unanswered done dwarf still waits"
    );
}
