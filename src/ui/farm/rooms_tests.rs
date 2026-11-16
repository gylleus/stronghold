use std::collections::{BTreeSet, HashSet};

use eframe::egui::{Pos2, Rect, vec2};

use super::layout::*;
use super::layout_tests::{id, node, run};
use super::rooms::{GRACE_MS, RoomPlan};
use super::{FarmView, GLIDE_S};
use crate::model::{ClanSnapshot, NodeId, NodeKind, NodeState};

const RECT: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1280.0, 800.0));

#[test]
fn occupied_rest_room_shares_its_row_with_a_tunnel_to_its_right() {
    let mut s = clan(1, 1);
    let mut sleeper = node("sleeper", NodeKind::Terminal, None, NodeState::Idle);
    sleeper.parked_at_ms = Some(1);
    s.nodes.push(sleeper);
    let mut plan = RoomPlan::default();
    let scene = frame(&s, &mut plan, 0);
    let rest = plan.room(&TunnelKey::RestingArea).unwrap();
    assert!(rest.span < super::rooms::COLUMNS);
    assert!(
        plan.rooms
            .iter()
            .any(|room| room.key != TunnelKey::RestingArea
                && room.level == rest.level
                && room.col >= rest.col + rest.span),
        "occupied rest room must leave usable cells to its right: {:?}",
        plan.rooms
    );
    assert_laid_out(&scene);

    // Saved plans from before this fix must not preserve a private bottom row forever.
    let mut saved = serde_json::to_value(&plan).unwrap();
    let fit = saved["fit"].as_object_mut().unwrap();
    fit.remove("resting_slots");
    fit.remove("resting_collapsed");
    fit.insert("resting".into(), true.into());
    saved["packed_tunnels"]["levels"] = 2.into();
    let height = saved["packed_tunnels"]["heights"][0].clone();
    saved["packed_tunnels"]["heights"] = serde_json::json!([height, height]);
    let rest = saved["rooms"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["key"] == "RestingArea")
        .unwrap();
    rest["level"] = 1.into();
    rest["col"] = 0.into();
    let mut loaded: RoomPlan = serde_json::from_value(saved).unwrap();
    frame(&s, &mut loaded, 1);
    assert_eq!(loaded.rooms, plan.rooms);
    assert_eq!(loaded.grid(), plan.grid());
}

#[test]
fn collapsed_rest_room_releases_its_cells_immediately_and_waking_restores_the_dwarf() {
    for width in [640.0, 1280.0, 2400.0] {
        let mut s = clan(2, 2);
        for i in 0..8 {
            let mut sleeper = node(
                &format!("sleeper-{i}"),
                NodeKind::Terminal,
                None,
                NodeState::Idle,
            );
            sleeper.parked_at_ms = Some(1);
            s.nodes.push(sleeper);
        }
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(width, 1000.0));
        let mut plan = RoomPlan::default();
        let expanded = frame_in(&s, &mut plan, 0, rect);
        assert_eq!(
            expanded.beds.iter().filter(|b| b.sleeper.is_some()).count(),
            8
        );
        plan.resting_collapsed = true;
        let collapsed = frame_in(&s, &mut plan, 1, rect);
        assert!(
            plan.room(&TunnelKey::RestingArea).is_none(),
            "no empty-room grace on collapse"
        );
        assert!(collapsed.beds.is_empty());
        assert!(
            !collapsed
                .dwarves
                .iter()
                .any(|d| d.id.as_str().starts_with("sleeper"))
        );
        assert_eq!(
            s.parked_nodes().count(),
            8,
            "display preference keeps sleepers reachable"
        );
        assert_laid_out(&collapsed);
        // No cells, scale or row heights are reserved for the invisible resting area.
        let mut clean = RoomPlan::default();
        clean.resting_collapsed = true;
        let mut awake_only = s.clone();
        awake_only.nodes.retain(|n| !n.is_parked());
        let expected = frame_in(&awake_only, &mut clean, 1, rect);
        assert_eq!(plan.grid(), clean.grid());
        assert_eq!(plan.rooms, clean.rooms);
        assert_kept(&expected, &collapsed);
        // The same parked flag update produced by either wake path brings the dwarf back.
        s.nodes
            .iter_mut()
            .find(|n| n.id == id("sleeper-0"))
            .unwrap()
            .parked_at_ms = None;
        let woken = frame_in(&s, &mut plan, 2, rect);
        assert!(woken.dwarf(&id("sleeper-0")).is_some());
        assert!(plan.resting_collapsed);
        plan.resting_collapsed = false;
        let restored = frame_in(&s, &mut plan, 3, rect);
        assert_eq!(
            restored.beds.iter().filter(|b| b.sleeper.is_some()).count(),
            7
        );
        assert_laid_out(&restored);
    }
}

#[test]
fn empty_rest_room_expands_on_arrival_and_shrinks_when_the_last_sleeper_leaves() {
    let mut s = clan(1, 1);
    let mut plan = RoomPlan::default();
    let empty = frame(&s, &mut plan, 0);
    let initial = plan.room(&TunnelKey::RestingArea).unwrap().clone();
    assert_eq!(initial.rows, 1);
    assert!(initial.span < super::rooms::COLUMNS / 2);
    assert!(
        plan.rooms
            .iter()
            .any(|r| r.key != TunnelKey::RestingArea && r.level == initial.level),
        "the empty room uses spare space beside work rooms"
    );
    assert_eq!(empty.beds.len(), 1);
    assert!(empty.beds[0].sleeper.is_none());
    for i in 0..12 {
        let mut sleeper = node(
            &format!("sleeper-{i}"),
            NodeKind::Terminal,
            None,
            NodeState::Idle,
        );
        sleeper.parked_at_ms = Some(1);
        s.nodes.push(sleeper);
    }
    let occupied = frame(&s, &mut plan, 1_000);
    let expanded = plan.room(&TunnelKey::RestingArea).unwrap();
    assert!(expanded.span > initial.span || expanded.rows > initial.rows);
    assert_eq!(
        occupied.beds.iter().filter(|b| b.sleeper.is_some()).count(),
        12
    );
    assert_laid_out(&occupied);
    s.nodes.retain(|n| !n.is_parked());
    let after = frame(&s, &mut plan, 2_000);
    assert_eq!(plan.room(&TunnelKey::RestingArea), Some(&initial));
    assert_eq!(
        after.beds.len(),
        1,
        "shrink immediately, without an empty-room grace"
    );
    assert_kept(&empty, &after);
    let rearranges = plan.rearranges;
    let later = frame(&s, &mut plan, 2_000 + GRACE_MS);
    assert_kept(&after, &later);
    assert_eq!(
        plan.rearranges, rearranges,
        "an idle empty room does not keep refitting"
    );
}

/// The King and `runs` runs of `workers` working workers each.
fn clan(runs: usize, workers: usize) -> ClanSnapshot {
    let mut s = ClanSnapshot::default();
    s.nodes
        .push(node("king", NodeKind::King, None, NodeState::Working));
    for r in 0..runs {
        add_run(&mut s, r, workers);
    }
    s
}

fn add_run(s: &mut ClanSnapshot, r: usize, workers: usize) {
    let name = format!("r{r}");
    s.runs.push(run(&name, 0, 0));
    for w in 0..workers {
        add_worker(s, r, w);
    }
}

fn add_worker(s: &mut ClanSnapshot, r: usize, w: usize) {
    s.nodes.push(node(
        &format!("r{r}-w{w}"),
        NodeKind::Worker,
        Some(&format!("r{r}")),
        NodeState::Working,
    ));
}

fn drop_run(s: &mut ClanSnapshot, r: usize) {
    let name = format!("r{r}");
    s.nodes.retain(|n| n.run_id.as_deref() != Some(&name));
    s.runs.retain(|run| run.id != name);
}

fn frame(s: &ClanSnapshot, plan: &mut RoomPlan, now_ms: i64) -> Scene {
    frame_in(s, plan, now_ms, RECT)
}

pub(super) fn frame_in(s: &ClanSnapshot, plan: &mut RoomPlan, now_ms: i64, rect: Rect) -> Scene {
    let input = FarmInput {
        attention: &[],
        snapshot: s,
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &HashSet::new(),
        now_ms,
    };
    layout_in(&input, rect, plan)
}

fn tunnel(scene: &Scene, r: usize) -> &Tunnel {
    let key = TunnelKey::Run(format!("r{r}"));
    scene
        .tunnels
        .iter()
        .find(|t| t.key == key)
        .unwrap_or_else(|| panic!("r{r} has a room"))
}

/// Every room of `before` is where it was in `after`.
fn assert_kept(before: &Scene, after: &Scene) {
    for t in &before.tunnels {
        let u = after
            .tunnels
            .iter()
            .find(|u| u.key == t.key)
            .unwrap_or_else(|| panic!("{:?} kept", t.key));
        assert_eq!(t.chamber, u.chamber, "{:?} chamber moved", t.key);
        assert_eq!(t.label_top, u.label_top, "{:?} label moved", t.key);
    }
    assert_eq!(before.px, after.px, "the scale is kept");
}

/// Every chamber in `scene` is in its view, clear of the others and the shared ladder, and holds
/// its dwarves.
fn assert_laid_out(scene: &Scene) {
    let tunnels = &scene.tunnels;
    for gallery in scene.work_galleries() {
        assert_eq!(
            tunnels
                .iter()
                .filter(|t| t.chamber.intersects(gallery))
                .count(),
            1,
            "a gallery must stay within one workspace during growth and rearrangement"
        );
    }
    for (i, t) in tunnels.iter().enumerate() {
        assert!(
            scene.rect.contains_rect(t.chamber),
            "{:?} in the view",
            t.key
        );
        for u in tunnels.iter().skip(i + 1) {
            assert!(!t.chamber.intersects(u.chamber), "{:?}, {:?}", t.key, u.key);
            assert!(
                !scene.work_ladder().intersects(u.chamber),
                "{:?} crosses {:?}",
                t.key,
                u.key
            );
            assert!(
                !scene.work_ladder().intersects(t.chamber),
                "{:?} crosses {:?}",
                u.key,
                t.key
            );
        }
    }
    for a in scene.dwarves.iter().filter(|a| a.kind == NodeKind::Worker) {
        let Spot::Chamber(key, _) = &a.spot else {
            continue;
        };
        let t = tunnels.iter().find(|t| &t.key == key).unwrap();
        assert!(t.chamber.contains(a.pos), "{} in its chamber", a.id);
    }
}

/// A new room lays the farm out afresh, once, with no spare cells kept for it.
#[test]
fn a_new_room_lays_the_farm_out_again() {
    let mut s = clan(3, 2);
    let mut plan = RoomPlan::default();
    frame(&s, &mut plan, 0);
    assert_eq!(plan.rearranges, 1, "the first frame lays the plan out");
    let cells = |plan: &RoomPlan| {
        plan.rooms
            .iter()
            .filter(|r| r.key != TunnelKey::RestingArea)
            .count()
    };
    assert_eq!(cells(&plan), 3, "no spare cells");
    add_run(&mut s, 3, 2);
    let after = frame(&s, &mut plan, 1_000);
    assert_eq!(plan.rearranges, 2, "laid out again");
    assert_eq!(cells(&plan), 4);
    assert_laid_out(&after);
    frame(&s, &mut plan, 2_000);
    assert_eq!(plan.rearranges, 2, "once");
}

/// Dwarves joining a room within its spare slots move nothing: no room, no other dwarf, no
/// change of scale. The dwarf after that lays the farm out again, once, with spare slots
/// anew.
#[test]
fn growth_within_the_margin_moves_nothing() {
    let mut s = clan(3, 2);
    let mut plan = RoomPlan::default();
    let before = frame(&s, &mut plan, 0);
    let mut w = 2;
    while plan.rearranges == 1 {
        add_worker(&mut s, 1, w);
        w += 1;
        let after = frame(&s, &mut plan, w as i64);
        if plan.rearranges > 1 {
            break;
        }
        assert_eq!(after.px, before.px, "the scale is kept with {w} dwarves");
        for t in before
            .tunnels
            .iter()
            .filter(|t| t.key != TunnelKey::Run("r1".into()))
        {
            let u = after.tunnels.iter().find(|u| u.key == t.key).unwrap();
            assert_eq!(
                (t.chamber, t.label_top),
                (u.chamber, u.label_top),
                "{:?} moved",
                t.key
            );
        }
        for a in before
            .dwarves
            .iter()
            .filter(|a| !a.id.as_str().starts_with("r1-"))
        {
            assert_eq!(after.dwarf(&a.id).unwrap().pos, a.pos, "{} moved", a.id);
        }
        assert_laid_out(&after);
    }
    // The last dwarf added is the one that did not fit.
    let joined = w - 3;
    assert!(joined >= 1, "a spare slot at least");
    assert_eq!(plan.rearranges, 2);
    add_worker(&mut s, 1, w);
    let after = frame(&s, &mut plan, 1_000);
    assert_eq!(plan.rearranges, 2, "spare slots again");
    assert_laid_out(&after);
}

#[test]
fn an_dwarf_within_the_room_s_capacity_moves_no_room() {
    let mut s = clan(3, 2);
    let mut plan = RoomPlan::default();
    let before = frame(&s, &mut plan, 0);
    let rows = plan.room(&TunnelKey::Run("r1".into())).unwrap().rows;
    add_worker(&mut s, 1, 2);
    let after = frame(&s, &mut plan, 1_000);
    assert_eq!(plan.room(&TunnelKey::Run("r1".into())).unwrap().rows, rows);
    assert_kept(&before, &after);
    assert_eq!(plan.rearranges, 1);
    // The others' dwarves did not move either.
    for a in before.dwarves.iter().filter(|a| a.kind == NodeKind::Worker) {
        assert_eq!(after.dwarf(&a.id).unwrap().pos, a.pos, "{}", a.id);
    }
}

#[test]
fn an_emptied_room_waits_out_its_grace() {
    let mut s = clan(3, 2);
    let mut plan = RoomPlan::default();
    let before = frame(&s, &mut plan, 0);
    drop_run(&mut s, 1);
    let empty = frame(&s, &mut plan, 1_000);
    assert_kept(&before, &empty);
    assert!(
        empty
            .tunnels
            .iter()
            .any(|t| t.key == TunnelKey::Run("r1".into()))
    );
    // Its dwarves come back within the grace: the same room.
    add_run(&mut s, 1, 2);
    let back = frame(&s, &mut plan, 30_000);
    assert_kept(&before, &back);
    drop_run(&mut s, 1);
    frame(&s, &mut plan, 40_000);
    let gone = frame(&s, &mut plan, 40_000 + GRACE_MS);
    assert!(
        !gone
            .tunnels
            .iter()
            .any(|t| t.key == TunnelKey::Run("r1".into()))
    );
    assert_eq!(plan.rearranges, 2, "its ground is given back");
    assert_laid_out(&gone);
}

#[test]
fn filled_in_rooms_give_their_ground_back() {
    let mut s = clan(8, 1);
    let mut plan = RoomPlan::default();
    frame(&s, &mut plan, 0);
    for r in 0..6 {
        drop_run(&mut s, r);
    }
    frame(&s, &mut plan, 1_000);
    assert_eq!(plan.rearranges, 1, "rooms wait out their grace first");
    let after = frame(&s, &mut plan, 1_000 + GRACE_MS);
    assert_eq!(plan.rearranges, 2, "then the grid is laid out again");
    assert_eq!(
        after.tunnels.len(),
        3,
        "two work rooms and the empty rest room"
    );
    assert_eq!(plan.rooms.len(), 3);
}

#[test]
fn the_same_history_lays_out_the_same() {
    let history = |plan: &mut RoomPlan| {
        let mut s = clan(2, 1);
        let mut scenes = vec![frame(&s, plan, 0)];
        add_run(&mut s, 2, 3);
        scenes.push(frame(&s, plan, 10));
        for w in 1..9 {
            add_worker(&mut s, 0, w);
            scenes.push(frame(&s, plan, 20 + w as i64));
        }
        drop_run(&mut s, 1);
        scenes.push(frame(&s, plan, 100));
        add_run(&mut s, 3, 1);
        scenes.push(frame(&s, plan, 200 + GRACE_MS));
        scenes
    };
    let (mut a, mut b) = (RoomPlan::default(), RoomPlan::default());
    assert_eq!(history(&mut a), history(&mut b));
    assert_eq!(a, b);
    // A plan saved and restored carries on alike.
    let saved: RoomPlan = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
    let s = clan(4, 1);
    assert_eq!(
        frame(&s, &mut a.clone(), 1_000_000),
        frame(&s, &mut saved.clone(), 1_000_000)
    );
}

/// A resize fits the farm to the new view, the rooms in the same order.
#[test]
fn a_resize_fits_the_farm_to_the_view() {
    let s = clan(4, 2);
    let mut plan = RoomPlan::default();
    frame(&s, &mut plan, 0);
    let keys: Vec<_> = plan.rooms.iter().map(|r| r.key.clone()).collect();
    let small = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0));
    let scene = frame_in(&s, &mut plan, 0, small);
    let after: Vec<_> = plan.rooms.iter().map(|r| r.key.clone()).collect();
    assert_eq!(keys, after);
    assert_eq!(plan.rearranges, 2);
    assert_laid_out(&scene);
    assert!(
        plan.rooms
            .iter()
            .all(|r| r.col + r.span <= super::rooms::COLUMNS)
    );
}

/// Rooms and dwarves glide to a rearranged plan's places; with Reduce motion they snap.
#[test]
fn a_rearrange_glides_unless_motion_is_reduced() {
    for still in [false, true] {
        let mut farm = FarmView::new();
        farm.set_reduce_motion(still);
        let mut s = clan(1, 1);
        let mut plan = RoomPlan::default();
        let mut before = frame(&s, &mut plan, 0);
        farm.glide_rooms(&mut before, 0.0);
        farm.advance(&before, 0.0);
        // Add groups until this room actually moves; neighbours can now fit beside it.
        let mut r = 1;
        let mut after = before.clone();
        while tunnel(&after, 0).chamber == tunnel(&before, 0).chamber {
            assert!(r < 20, "a crowded plan eventually moves the first room");
            add_run(&mut s, r, 1);
            r += 1;
            after = frame(&s, &mut plan, r as i64);
            farm.glide_rooms(&mut after.clone(), 0.0);
            farm.advance(&after, 0.0);
        }
        let target = tunnel(&after, 0).chamber;
        let from = tunnel(&before, 0).chamber;
        assert_ne!(target, from, "r0 moved");
        let mut mid = after.clone();
        farm.glide_rooms(&mut mid, GLIDE_S / 2.0);
        let shown = tunnel(&mid, 0).chamber;
        let i = after
            .dwarves
            .iter()
            .position(|a| a.id == id("r0-w0"))
            .unwrap();
        let dwarf = farm.advance(&after, GLIDE_S / 2.0)[i];
        if still {
            assert_eq!(shown, target, "snaps");
            assert_eq!(dwarf.pos, after.dwarves[i].pos);
        } else {
            assert!(shown != target && shown != from, "on its way");
            assert!(dwarf.heading.is_some(), "the dwarf glides along");
            let mut end = after.clone();
            farm.glide_rooms(&mut end, GLIDE_S * 2.0);
            assert_eq!(tunnel(&end, 0).chamber, target);
        }
    }
}

/// A re-layout that draws the dwarves smaller zooms out smoothly: the scale, the gallery and
/// the dwarves' size pass through the sizes between. With Reduce motion it snaps.
#[test]
fn a_new_scale_is_a_smooth_camera_move() {
    for still in [false, true] {
        let mut farm = FarmView::new();
        farm.set_reduce_motion(still);
        let mut plan = RoomPlan::default();
        let mut before = frame(&clan(1, 1), &mut plan, 0);
        farm.glide_rooms(&mut before, 0.0);
        let after = frame(&clan(8, 4), &mut plan, 1);
        assert!(after.px < before.px, "{} then {}", before.px, after.px);
        farm.glide_rooms(&mut after.clone(), 0.0);
        let mut mid = after.clone();
        farm.glide_rooms(&mut mid, GLIDE_S / 2.0);
        let dwarf = |scene: &Scene| scene.dwarf(&id("r0-w0")).unwrap().size;
        if still {
            assert_eq!(mid, after, "snaps");
        } else {
            assert!(after.px < mid.px && mid.px < before.px, "{}", mid.px);
            let (from, to) = (before.gallery.top(), after.gallery.top());
            let shown = mid.gallery.top();
            assert!(shown < from.max(to) && shown > from.min(to), "{shown}");
            assert!(dwarf(&after) < dwarf(&mid) && dwarf(&mid) < dwarf(&before));
            let mut end = after.clone();
            farm.glide_rooms(&mut end, GLIDE_S * 2.0);
            assert_eq!(end, after, "there at the end");
        }
    }
}

/// A dwarf going up to wait on Karl leaves its room as dug, the others where they were.
#[test]
fn an_dwarf_leaving_its_room_moves_no_room() {
    let mut s = clan(3, 3);
    let mut plan = RoomPlan::default();
    let before = frame(&s, &mut plan, 0);
    let worker = s.nodes.iter_mut().find(|n| n.id == id("r0-w2")).unwrap();
    worker.state = NodeState::NeedsInput;
    let after = frame(&s, &mut plan, 1_000);
    assert_kept(&before, &after);
    assert_eq!(plan.rearranges, 1);
}

#[test]
fn saved_column_and_band_plans_are_refitted_as_packed_tunnels() {
    let s = clan(3, 2);
    let mut plan = RoomPlan::default();
    let expected = frame(&s, &mut plan, 0);
    let mut saved = serde_json::to_value(&plan).unwrap();
    saved.as_object_mut().unwrap().remove("packed_tunnels");
    saved["workspace_bands"] = serde_json::json!({
        "px": 3.0, "levels": 3, "widths": [1280.0], "depths": [3], "heights": [100.0, 100.0, 100.0]
    });
    saved["fitted"] = serde_json::json!({
        "px": 3.0, "levels": 1, "widths": [400.0, 400.0, 480.0], "depths": [1, 1, 1]
    });
    for (col, room) in saved["rooms"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        room["level"] = 0.into();
        room["col"] = col.into();
        room.as_object_mut().unwrap().remove("span");
    }
    let mut restored: RoomPlan = serde_json::from_value(saved).unwrap();
    assert_eq!(frame(&s, &mut restored, 0), expected);
    assert_eq!(restored.rearranges, 1);
}

#[test]
fn small_groups_pack_side_by_side_and_keep_their_cells() {
    let mut s = clan(9, 1);
    let mut plan = RoomPlan::default();
    let before = frame(&s, &mut plan, 0);
    let rows: std::collections::BTreeSet<_> = plan.rooms.iter().map(|r| r.level).collect();
    assert!(rows.len() < 9, "small groups must share rows");
    assert!(before.tunnels.iter().any(|a| {
        before
            .tunnels
            .iter()
            .any(|b| a.key != b.key && a.chamber.top() == b.chamber.top())
    }));
    add_worker(&mut s, 0, 1);
    let after = frame(&s, &mut plan, 1);
    assert_kept(&before, &after);
    s.nodes.reverse();
    assert_eq!(frame(&s, &mut plan, 2).tunnels, after.tunnels);
    assert_laid_out(&after);
}

#[test]
fn audience_shrinks_with_occupants_and_keeps_only_a_small_empty_room_during_grace() {
    let mut s = clan(1, 4);
    let mut queue = crate::attention::AttentionQueue::default();
    for node in s.nodes.iter_mut().filter(|n| n.kind == NodeKind::Worker) {
        node.terminal_handle = Some(node.id.to_string());
        queue.enqueue(node, 1, 0);
    }
    let mut plan = RoomPlan::default();
    let mut draw = |entries: &[crate::attention::Entry], now_ms| {
        layout_in(
            &FarmInput {
                snapshot: &s,
                attention: entries,
                hidden: &BTreeSet::new(),
                pr_ready: &HashSet::new(),
                building: &HashSet::new(),
                now_ms,
            },
            RECT,
            &mut plan,
        )
    };
    assert!(draw(&[], 0).audience.is_none());
    let occupied = draw(queue.ordered_entries(), 1).audience.unwrap();
    queue.remove(&NodeId(queue.ordered_entries()[0].node_id.clone()));
    let smaller = draw(queue.ordered_entries(), 2).audience.unwrap();
    assert!(smaller.width() < occupied.width());
    let empty = draw(&[], 3).audience.unwrap();
    assert!(empty.width() < smaller.width());
    assert_eq!(draw(&[], 3 + GRACE_MS - 1).audience, Some(empty));
    assert!(draw(&[], 3 + GRACE_MS).audience.is_none());
}

#[test]
fn saved_attention_tunnel_is_removed_when_the_court_is_built() {
    let mut s = clan(1, 1);
    let mut plan = RoomPlan::default();
    frame(&s, &mut plan, 0);
    let mut old = plan.rooms[0].clone();
    old.key = TunnelKey::AttentionQueue;
    plan.rooms.push(old);
    let mut plan: RoomPlan = serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
    let node = s
        .nodes
        .iter_mut()
        .find(|n| n.kind == NodeKind::Worker)
        .unwrap();
    node.terminal_handle = Some(node.id.to_string());
    let mut queue = crate::attention::AttentionQueue::default();
    queue.enqueue(node, 1, 0);
    let scene = layout_in(
        &FarmInput {
            snapshot: &s,
            attention: queue.ordered_entries(),
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 1,
        },
        RECT,
        &mut plan,
    );
    assert!(scene.audience.is_some());
    assert!(plan.room(&TunnelKey::AttentionQueue).is_none());
    assert!(
        scene
            .tunnels
            .iter()
            .all(|t| t.key != TunnelKey::AttentionQueue)
    );
}

#[test]
fn audience_remains_joined_to_the_throne() {
    let mut snapshot = clan(1, 4);
    let mut queue = crate::attention::AttentionQueue::default();
    for n in snapshot
        .nodes
        .iter_mut()
        .filter(|n| n.kind == NodeKind::Worker)
    {
        n.terminal_handle = Some(n.id.to_string());
        queue.enqueue(n, 1, 0);
    }
    let mut plan = RoomPlan::default();
    let mut view = FarmView::new();
    view.set_reduce_motion(false);
    let mut before = frame(&snapshot, &mut plan, 0);
    view.glide_rooms(&mut before, 0.0);
    let input = FarmInput {
        snapshot: &snapshot,
        attention: queue.ordered_entries(),
        hidden: &BTreeSet::new(),
        pr_ready: &HashSet::new(),
        building: &HashSet::new(),
        now_ms: 1,
    };
    let target = layout_in(&input, RECT, &mut plan);
    for time in [1.0, 1.1, 1.4, 1.9] {
        let mut scene = target.clone();
        view.glide_rooms(&mut scene, time);
        let room = scene.audience.unwrap();
        assert!((room.right() - scene.throne_hall.left()).abs() < 0.01);
        assert!(!room.shrink(0.01).intersects(scene.throne_hall));
    }
    let room = target.audience.unwrap();
    let from = super::attention::position(room, 0, 0, target.court_cell());
    let to = super::attention::position(room, 0, 2, target.court_cell());
    let path = super::motion::route(from, to, &Spot::Audience(3), &Spot::Audience(2), &target);
    assert!(path.iter().all(|p| room.contains(*p)));
    assert_eq!(path.first(), Some(&from));
    assert_eq!(path.last(), Some(&to));
}

#[test]
fn replacing_an_audience_occupant_keeps_the_work_room_plan() {
    let mut s = clan(1, 4);
    let mut queue = crate::attention::AttentionQueue::default();
    let workers: Vec<_> = s
        .nodes
        .iter_mut()
        .filter(|n| n.kind == NodeKind::Worker)
        .map(|n| {
            n.terminal_handle = Some(n.id.to_string());
            n.clone()
        })
        .collect();
    let mut plan = RoomPlan::default();
    let mut previous = None;
    for worker in workers.iter().take(3) {
        queue.enqueue(worker, 1, 0);
    }
    for replacement in [None, Some(&workers[3])] {
        if let Some(worker) = replacement {
            queue.remove(&workers[0].id);
            queue.enqueue(worker, 1, 0);
        }
        layout_in(
            &FarmInput {
                snapshot: &s,
                attention: queue.ordered_entries(),
                hidden: &BTreeSet::new(),
                pr_ready: &HashSet::new(),
                building: &HashSet::new(),
                now_ms: 0,
            },
            RECT,
            &mut plan,
        );
        if let Some(count) = previous {
            assert_eq!(plan.rearranges, count);
        }
        previous = Some(plan.rearranges);
    }
}

#[test]
fn new_audience_appears_in_reserved_space_throughout_the_transition() {
    for width in [176.0, 420.0, 1280.0] {
        for envoy in [false, true] {
            let mut snapshot = clan(1, 4);
            if envoy {
                snapshot
                    .nodes
                    .push(node("envoy", NodeKind::Envoy, None, NodeState::Working));
            }
            let mut queue = crate::attention::AttentionQueue::default();
            for n in snapshot
                .nodes
                .iter_mut()
                .filter(|n| n.kind == NodeKind::Worker)
            {
                n.terminal_handle = Some(n.id.to_string());
                queue.enqueue(n, 1, 0);
            }
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(width, 800.0));
            let mut plan = RoomPlan::default();
            let hidden = BTreeSet::new();
            let pr_ready = HashSet::new();
            let building = HashSet::new();
            let mut input = FarmInput {
                snapshot: &snapshot,
                attention: &[],
                hidden: &hidden,
                pr_ready: &pr_ready,
                building: &building,
                now_ms: 0,
            };
            let mut before = layout_in(&input, rect, &mut plan);
            let mut view = FarmView::new();
            view.set_reduce_motion(false);
            view.glide_rooms(&mut before, 0.0);
            view.advance(&before, 0.0);
            input.attention = queue.ordered_entries();
            let target = layout_in(&input, rect, &mut plan);
            for time in [1.0, 1.1, 1.4, 1.9] {
                let mut drawn = target.clone();
                view.glide_rooms(&mut drawn, time);
                let placed = view.advance(&drawn, time);
                for (dwarf, at) in drawn.dwarves.iter().zip(&placed) {
                    if dwarf.spot == Spot::King {
                        assert!(at.pos.distance(dwarf.pos) < 0.01);
                    }
                    if time == 1.0 && matches!(dwarf.spot, Spot::Audience(_)) {
                        assert!(at.heading.is_some());
                        assert!(drawn.tunnels.iter().any(|t| t.chamber.contains(at.pos)));
                    }
                }
                let room = drawn.audience.unwrap();
                assert!(room.left() >= rect.left(), "{width} {envoy}: {room:?}");
                assert!(!room.intersects(drawn.storage));
                for (actual, expected) in drawn.tunnels.iter().zip(&target.tunnels) {
                    assert_eq!(actual.chamber, expected.chamber);
                    assert_eq!(actual.label_top, expected.label_top);
                    assert!(actual.chamber.top() >= drawn.gallery.bottom());
                }
                if let Some(comms) = drawn.comms {
                    assert!(!room.intersects(comms.chamber));
                }
                assert!((room.right() - drawn.throne_hall.left()).abs() < 0.01);
            }
        }
    }
}

#[test]
fn court_relocations_move_rooms_and_occupants_together() {
    for width in [176.0, 420.0, 576.0, 640.0, 1280.0, 2400.0] {
        let mut snapshot = clan(1, 4);
        let mut queue = crate::attention::AttentionQueue::default();
        let worker = snapshot
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Worker)
            .unwrap();
        worker.terminal_handle = Some(worker.id.to_string());
        queue.enqueue(worker, 1, 0);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(width, 800.0));
        let mut plan = RoomPlan::default();
        let hidden = BTreeSet::new();
        let ready = HashSet::new();
        let building = HashSet::new();
        let draw = |s: &ClanSnapshot, plan: &mut RoomPlan| {
            layout_in(
                &FarmInput {
                    snapshot: s,
                    attention: queue.ordered_entries(),
                    hidden: &hidden,
                    pr_ready: &ready,
                    building: &building,
                    now_ms: 0,
                },
                rect,
                plan,
            )
        };
        let before = draw(&snapshot, &mut plan);
        snapshot
            .nodes
            .push(node("envoy", NodeKind::Envoy, None, NodeState::Working));
        let after = draw(&snapshot, &mut plan);
        let mut empty_input = FarmInput {
            snapshot: &snapshot,
            attention: &[],
            hidden: &hidden,
            pr_ready: &ready,
            building: &building,
            now_ms: 1,
        };
        let empty_court = layout_in(&empty_input, rect, &mut plan);
        empty_input.now_ms += GRACE_MS;
        let expired = layout_in(&empty_input, rect, &mut plan);
        assert!(empty_court.audience.is_some());
        assert!(expired.audience.is_none());
        for (from, target) in [
            (&before, &after),
            (&after, &before),
            (&empty_court, &expired),
        ] {
            let mut view = FarmView::new();
            view.set_reduce_motion(false);
            view.glide_rooms(&mut from.clone(), 0.0);
            view.advance(from, 0.0);
            for dwarf in &from.dwarves {
                view.tracks.get_mut(&dwarf.id).unwrap().walk = Some(super::motion::Walk::new(
                    &[dwarf.pos - vec2(40.0, 0.0), dwarf.pos],
                    rect,
                    0.9,
                ));
            }
            for time in [1.0, 1.1, 1.4, 1.9] {
                let mut drawn = target.clone();
                view.glide_rooms(&mut drawn, time);
                assert_eq!(super::FrameShape::of(&drawn), super::FrameShape::of(target));
                let placed = view.advance(&drawn, time);
                for (dwarf, at) in drawn.dwarves.iter().zip(&placed) {
                    if from.dwarf(&dwarf.id).is_some() {
                        assert!(
                            at.pos.distance(dwarf.pos) < 0.01,
                            "{} at {width}: {:?} != {:?}",
                            dwarf.id,
                            at.pos,
                            dwarf.pos
                        );
                    }
                }
                for (actual, expected) in drawn.tunnels.iter().zip(&target.tunnels) {
                    assert_eq!(actual.chamber, expected.chamber);
                    assert_eq!(actual.label_top, expected.label_top);
                }
            }
        }
    }
}

#[test]
fn compact_audience_tracks_current_slots_even_after_a_large_saved_crowd() {
    let mut snapshot = clan(1, 18);
    let mut queue = crate::attention::AttentionQueue::default();
    let mut reports = Vec::new();
    for node in snapshot
        .nodes
        .iter_mut()
        .filter(|n| n.kind == NodeKind::Worker)
    {
        node.terminal_handle = Some(node.id.to_string());
        let report = crate::agent_reports::Report::new(
            &serde_json::json!({"kind":"done", "summary":"Finished"}),
            crate::review::mark::Origin {
                terminal_handle: node.terminal_handle.clone(),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        reports.push(crate::attention::Entry {
            node_id: node.id.to_string(),
            handle: node.id.to_string(),
            label: node.label.clone(),
            slot: 0,
            queued_at_ms: 1,
            report: Some(report),
        });
    }
    let workers: Vec<_> = snapshot
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Worker)
        .collect();
    let mut plan = RoomPlan::default();
    let draw = |queue: &crate::attention::AttentionQueue, plan: &mut RoomPlan, now_ms| {
        let entries: Vec<_> = reports
            .iter()
            .chain(queue.ordered_entries())
            .cloned()
            .collect();
        layout_in(
            &FarmInput {
                snapshot: &snapshot,
                attention: &entries,
                hidden: &BTreeSet::new(),
                pr_ready: &HashSet::new(),
                building: &HashSet::new(),
                now_ms,
            },
            RECT,
            plan,
        )
    };
    assert!(
        draw(&queue, &mut plan, 0).audience.is_none(),
        "reports need no Audience room"
    );
    queue.toggle_slot(workers[0], 2, 1);
    let one = draw(&queue, &mut plan, 1);
    assert!(
        one.audience.unwrap().width() / RECT.width() <= 3.0 / 13.0 + 0.001,
        "one slot gets its proportional share"
    );
    assert!(one.audience.unwrap().width() < RECT.width() * 0.28);
    for node in &workers[1..] {
        queue.enqueue(node, 2, 2);
    }
    let full = draw(&queue, &mut plan, 2);
    assert!(
        full.audience.unwrap().width() / full.court_cell()
            > one.audience.unwrap().width() / one.court_cell()
    );
    plan = serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
    for node in &workers[1..] {
        queue.remove(&node.id);
    }
    let small = draw(&queue, &mut plan, 3);
    let room = small.audience.unwrap();
    assert!((room.width() - one.audience.unwrap().width()).abs() < 0.01);
    assert!(
        room.height() <= 3.21 * small.court_cell(),
        "old capacity must shrink with the occupied slots"
    );
    queue.remove(&workers[0].id);
    let empty = draw(&queue, &mut plan, 4);
    if let Some(room) = empty.audience {
        assert!((room.width() - one.audience.unwrap().width()).abs() < 0.01);
        assert!(room.height() <= 3.21 * empty.court_cell());
    }
    assert!(draw(&queue, &mut plan, 4 + GRACE_MS).audience.is_none());
}
