//! A single ground row. Keep room for bodies and badges before collapsing the tail.
use super::{
    layout::{Dwarf, SLOT, Scene, Spot},
    sprites::Palette,
};
use crate::{
    model::{NodeId, NodeState},
    ui::clan_view::ClanView,
};
use eframe::egui::{self, Align2, FontId, Rect, pos2};

/// A short tool call must not send a waiting dwarf down and straight back up.
const RETURN_TO_WORK_MS: i64 = 2_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct SurfaceWait {
    /// None while blocked; Some when continuous work was first observed.
    working_since: std::collections::BTreeMap<NodeId, Option<i64>>,
}

impl SurfaceWait {
    pub fn sync(&mut self, snapshot: &crate::model::ClanSnapshot, now_ms: i64) {
        self.working_since = snapshot
            .nodes
            .iter()
            .filter(|n| !n.is_parked() && !n.is_history())
            .filter_map(|n| {
                let since = match n.state {
                    NodeState::NeedsInput => None,
                    NodeState::Working => {
                        let since = self.working_since.get(&n.id)?.unwrap_or(now_ms);
                        if now_ms.saturating_sub(since) >= RETURN_TO_WORK_MS {
                            return None;
                        }
                        Some(since.min(now_ms))
                    }
                    _ => return None,
                };
                Some((n.id.clone(), since))
            })
            .collect();
    }

    pub fn contains(&self, id: &NodeId) -> bool {
        self.working_since.contains_key(id)
    }
}

pub(super) struct Row {
    pub visible: usize,
    pub step: f32,
    pub marker_width: f32,
}

impl Row {
    pub fn new(width: f32, size: f32, count: usize) -> Self {
        let minimum = 1.5 * size;
        let marker_width = CHIP_W.min(width);
        let capacity = (width / minimum).floor() as usize;
        let visible = if count <= capacity {
            count
        } else {
            ((width - marker_width).max(0.0) / minimum).floor() as usize
        };
        let available = width - if visible < count { marker_width } else { 0.0 };
        let step = if visible == 0 {
            minimum
        } else {
            (available / visible as f32).min(SLOT * size)
        };
        Self {
            visible,
            step,
            marker_width,
        }
    }
}

/// The `+N` chip's width.
const CHIP_W: f32 = 32.0;
/// The narrowest landing that shows the head of the line: the chip and one 16-pt place.
pub(super) const MIN_WIDTH: f32 = CHIP_W + 16.0;

fn body_size(scene: &Scene) -> f32 {
    // Surface residents keep the buildings' scale. A narrow pane still shows the head
    // of the line beside its count chip; this size never depends on the crowd count.
    scene
        .cell()
        .min(scene.ledger.map_or(scene.cell(), |r| r.height() / 3.0))
        .min((scene.landing.width().max(MIN_WIDTH) - CHIP_W) / 1.5)
}

pub(super) fn arrange(scene: &mut Scene) {
    use std::collections::{HashMap, HashSet};
    scene.dwarves.append(&mut scene.landing_overflow);
    // Apprentices share the row rather than trailing across the next body or the heap.
    let landing_order: HashMap<_, _> = scene
        .dwarves
        .iter()
        .filter_map(|d| match d.spot {
            Spot::Landing(k) => Some((d.id.clone(), k)),
            _ => None,
        })
        .collect();
    let mut line: Vec<_> = scene
        .dwarves
        .iter()
        .enumerate()
        .filter_map(|(i, d)| match &d.spot {
            Spot::Landing(k) => Some((*k, 0, i)),
            Spot::Trail(parent, k) => landing_order.get(parent).map(|parent| (*parent, k + 1, i)),
            _ => None,
        })
        .collect();
    line.sort_unstable();
    let size = body_size(scene);
    let row = Row::new(scene.landing.width(), size, line.len());
    let mut collapsed = HashSet::new();
    for (rank, (_, _, i)) in line.into_iter().enumerate() {
        let d = &mut scene.dwarves[i];
        d.size = d.size.min(size);
        let x = if rank < row.visible {
            scene.landing.left() + (rank as f32 + 0.5) * row.step
        } else {
            collapsed.insert(d.id.clone());
            scene.landing.right() - row.marker_width / 2.0
        };
        d.pos = pos2(x, scene.surface_y - d.size / 2.0);
    }
    let (mut landing_overflow, dwarves): (Vec<Dwarf>, Vec<Dwarf>) =
        std::mem::take(&mut scene.dwarves)
            .into_iter()
            .partition(|d| collapsed.contains(&d.id));
    landing_overflow.sort_by_key(|d| match &d.spot {
        Spot::Landing(k) => (*k, 0),
        Spot::Trail(parent, k) => (landing_order[parent], k + 1),
        _ => unreachable!("only surface dwarves collapse"),
    });
    scene.dwarves = dwarves;
    scene.landing_overflow = landing_overflow;
}

pub(super) fn visible_ids(scene: &Scene) -> Vec<NodeId> {
    let mut line: Vec<_> = scene
        .dwarves
        .iter()
        .filter(|d| matches!(scene.destination(d), Spot::Landing(_)))
        .collect();
    line.sort_by(|a, b| a.pos.x.total_cmp(&b.pos.x));
    line.into_iter().map(|d| d.id.clone()).collect()
}

pub(super) fn marker(scene: &Scene) -> Option<Rect> {
    if scene.landing_overflow.is_empty() {
        return None;
    }
    let width = Row::new(scene.landing.width(), scene.cell(), usize::MAX).marker_width;
    Some(Rect::from_min_max(
        pos2(
            scene.landing.right() - width,
            scene.surface_y - body_size(scene),
        ),
        pos2(scene.landing.right(), scene.surface_y),
    ))
}

/// Only the surface queue calls for attention jumps, never a report badge alone.
pub(super) fn waiting(dwarf: &Dwarf) -> bool {
    matches!(dwarf.spot, Spot::Landing(_))
        && (dwarf.state == NodeState::NeedsInput || dwarf.has_open_question)
}

/// Short hop followed by a rest, in dwarf heights; no layout or hit-target movement.
/// Stable ids keep jumps staggered even as entries ahead leave the queue.
pub(super) fn lift(dwarf: &Dwarf, time: f64, still: bool) -> f32 {
    if still || !waiting(dwarf) {
        return 0.0;
    }
    let phase = crate::ui::dwarf::seed_of(dwarf.id.as_str()) % 1009;
    let phase = phase as f64 / 1009.0;
    let t = (time / 1.8 + phase).rem_euclid(1.0) as f32;
    if t >= 0.45 {
        0.0
    } else {
        let t = t / 0.45;
        0.32 * 4.0 * t * (1.0 - t)
    }
}

/// A selectable list retains access to every collapsed dwarf and its normal tooltip.
pub(super) fn overflow_ui(
    ui: &mut egui::Ui,
    rect: Rect,
    scene: &Scene,
    clan: &ClanView,
) -> (bool, Option<NodeId>) {
    let palette = Palette::new(crate::ui::daylight::daylight());
    let response = ui.interact(
        rect,
        ui.id().with("attention_overflow"),
        egui::Sense::click(),
    );
    ui.painter().rect_filled(rect, 3.0, palette.label_shadow);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        format!("+{}", scene.landing_overflow.len()),
        FontId::monospace(12.0),
        palette.label,
    );
    response.clone().on_hover_ui(|ui| {
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                for dwarf in &scene.landing_overflow {
                    ui.label(dwarf.tag.as_deref().unwrap_or(dwarf.id.as_str()));
                }
            });
        ui.label("Click to select a waiting dwarf");
    });
    let mut selected = None;
    egui::Popup::menu(&response).show(|ui| {
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .show(ui, |ui| {
                for dwarf in &scene.landing_overflow {
                    let item = ui.button(dwarf.tag.as_deref().unwrap_or(dwarf.id.as_str()));
                    if item.clicked() {
                        selected = Some(dwarf.id.clone());
                        ui.close();
                    }
                    item.on_hover_ui(|ui| clan.node_tooltip_ui(ui, &dwarf.id));
                }
            });
    });
    (response.hovered(), selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{ClanSnapshot, NodeKind, NodeState},
        ui::farm::{
            layout::{FarmInput, Pose, layout},
            layout_tests::node,
        },
    };
    use egui::{Pos2, Vec2, vec2};
    use std::collections::{BTreeSet, HashSet};

    #[test]
    fn spacing_compresses_before_the_tail_collapses() {
        let roomy = Row::new(200.0, 20.0, 4);
        let compressed = Row::new(140.0, 20.0, 4);
        let collapsed = Row::new(100.0, 20.0, 4);
        assert_eq!((roomy.visible, compressed.visible), (4, 4));
        assert!(compressed.step < roomy.step);
        assert!(compressed.step >= 30.0);
        assert_eq!(collapsed.visible, 2);
        assert!(collapsed.visible as f32 * collapsed.step + collapsed.marker_width <= 100.0);
    }

    fn fixture(count: usize) -> ClanSnapshot {
        let mut s = ClanSnapshot::default();
        for (name, kind) in [
            ("king", NodeKind::King),
            ("envoy", NodeKind::Envoy),
            ("ledger", NodeKind::Lorekeeper),
        ] {
            s.nodes.push(node(name, kind, None, NodeState::Idle));
        }
        for i in 0..count {
            s.nodes.push(node(
                &format!("wait-{i}"),
                NodeKind::Terminal,
                None,
                NodeState::NeedsInput,
            ));
        }
        for n in &mut s.nodes {
            n.worktree_path = Some("/x/orca/workspaces/queue/wt".into());
        }
        s
    }

    fn draw(s: &ClanSnapshot, size: Vec2) -> Scene {
        draw_with_reports(s, size, &[])
    }

    fn draw_with_reports(
        s: &ClanSnapshot,
        size: Vec2,
        attention: &[crate::attention::Entry],
    ) -> Scene {
        layout(
            &FarmInput {
                snapshot: s,
                attention,
                hidden: &BTreeSet::new(),
                pr_ready: &HashSet::new(),
                building: &HashSet::new(),
                now_ms: 0,
            },
            Rect::from_min_size(pos2(17.0, 31.0), size),
        )
    }

    #[test]
    fn attention_jumps_require_surface_placement_and_an_open_answer_request() {
        for (state, kind, acknowledged, expected) in [
            (NodeState::Idle, "question", false, true),
            (NodeState::Idle, "blocked", false, true),
            (NodeState::Idle, "done", false, false),
            (NodeState::Idle, "question", true, false),
            (NodeState::Working, "done", false, false),
            (NodeState::Done, "done", false, false),
            (NodeState::NeedsInput, "done", false, true),
        ] {
            let mut s = fixture(1);
            let node = s.nodes.last_mut().unwrap();
            node.state = state;
            let mut report = crate::agent_reports::Report::new(
                &serde_json::json!({"kind": kind, "summary": "Waiting report"}),
                crate::review::mark::Origin {
                    terminal_handle: Some("wait-0".into()),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
            report.acknowledged = acknowledged;
            report.node_id = node.id.to_string();
            let attention = [crate::attention::Entry {
                node_id: node.id.to_string(),
                handle: "wait-0".into(),
                label: node.label.clone(),
                slot: 0,
                queued_at_ms: 1,
                report: Some(report),
            }];
            // The badge also appears for done reports; it cannot imply a jump.
            s.waiting_on_karl.nodes.insert(node.id.clone());
            let scene = draw_with_reports(&s, vec2(1280.0, 800.0), &attention);
            let mut dwarf = scene.dwarf(&NodeId("wait-0".into())).unwrap().clone();
            dwarf.spot = Spot::Landing(0);
            assert_eq!(waiting(&dwarf), expected, "{state:?} {kind} {acknowledged}");
            // Leaving the queue stops the same dwarf immediately, without a timer.
            for spot in [Spot::Audience(0), Spot::King, Spot::Storage(0)] {
                dwarf.spot = spot;
                assert!(!waiting(&dwarf), "{state:?} {kind} {:?}", dwarf.spot);
                for tick in 0..180 {
                    assert_eq!(lift(&dwarf, tick as f64 / 100.0, false), 0.0);
                }
            }
        }
    }

    #[test]
    fn attention_jumps_exclude_tunnel_needs_input_and_parked_dwarves() {
        let mut s = fixture(1);
        let scene = draw(&s, vec2(1280.0, 800.0));
        let mut dwarf = scene.dwarf(&NodeId("wait-0".into())).unwrap().clone();
        assert!(waiting(&dwarf));
        dwarf.spot = Spot::Chamber(super::super::layout::TunnelKey::Repo("queue".into()), 0);
        assert!(!waiting(&dwarf), "needs_input in a tunnel must stay still");

        let node = s.nodes.last_mut().unwrap();
        node.parked_at_ms = Some(1);
        s.waiting_on_karl.nodes.insert(node.id.clone());
        let scene = draw(&s, vec2(1280.0, 800.0));
        let dwarf = scene.dwarf(&NodeId("wait-0".into())).unwrap();
        assert_eq!(dwarf.pose, Pose::Sleep);
        assert!(
            !waiting(dwarf),
            "parked needs_input with a waiting badge stays still"
        );
    }

    #[test]
    fn queue_and_overflow_avoid_every_surface_reservation_and_keep_order() {
        for size in [
            vec2(176.0, 180.0),
            vec2(320.0, 240.0),
            vec2(480.0, 360.0),
            vec2(1280.0, 800.0),
        ] {
            for count in [1, 4, 24, 100] {
                let s = fixture(count);
                let scene = draw(&s, size);
                let shown: Vec<_> = scene
                    .dwarves
                    .iter()
                    .filter(|d| matches!(d.spot, Spot::Landing(_)))
                    .collect();
                let ids: Vec<_> = shown
                    .iter()
                    .copied()
                    .chain(&scene.landing_overflow)
                    .map(|d| d.id.as_str())
                    .collect();
                let expected: Vec<_> = s.nodes.iter().skip(3).map(|n| n.id.as_str()).collect();
                assert_eq!(ids, expected);
                if count >= 24 {
                    assert!(!scene.landing_overflow.is_empty());
                }
                let mut regions: Vec<_> = shown
                    .iter()
                    .map(|d| Rect::from_center_size(d.pos, Vec2::splat(d.size)))
                    .collect();
                regions.extend(marker(&scene));
                for (i, region) in regions.iter().enumerate() {
                    assert!(scene.rect.contains_rect(*region), "{size:?}: {region:?}");
                    assert!((region.bottom() - scene.surface_y).abs() < 0.01);
                    assert!(
                        region.left()
                            > scene.user_portal().x
                                + super::super::layout::PORTAL_W * scene.px / 2.0
                    );
                    assert!(!region.intersects(scene.rubble_space()));
                    assert!(!region.intersects(scene.throne_hall));
                    assert!(!region.intersects(scene.ledger.unwrap()));
                    assert!(!region.intersects(scene.comms.unwrap().chamber));
                    assert!(!region.intersects(scene.comms.unwrap().receiver_rect()));
                    for other in &regions[i + 1..] {
                        assert!(!region.intersects(*other));
                    }
                }
                let one = draw(&fixture(1), size);
                assert_eq!(scene.surface_y, one.surface_y, "crowds never grow sky rows");
            }
        }
    }

    #[test]
    fn jumps_are_bounded_staggered_and_static_with_reduced_motion() {
        let scene = draw(&fixture(4), vec2(1280.0, 800.0));
        let dwarves: Vec<_> = scene.dwarves.iter().filter(|d| waiting(d)).collect();
        let mut different = false;
        let mut airborne = false;
        for i in 0..180 {
            let t = i as f64 / 100.0;
            for d in &dwarves {
                let h = lift(d, t, false);
                assert!((0.0..=0.32).contains(&h));
                airborne |= h > 0.2;
                assert_eq!(lift(d, t, true), 0.0);
            }
            different |= (lift(dwarves[0], t, false) - lift(dwarves[1], t, false)).abs() > 0.05;
        }
        assert!(airborne && different);
    }

    #[test]
    fn jumping_dwarves_keep_ground_and_airborne_click_targets() {
        let scene = draw(&fixture(4), vec2(1280.0, 800.0));
        let mut farm = crate::ui::farm::FarmView::new();
        let placed = farm.advance(&scene, 0.0);
        for (d, at) in scene
            .dwarves
            .iter()
            .zip(&placed)
            .filter(|(d, _)| waiting(d))
        {
            for y in [0.0, -0.7 * d.size] {
                assert_eq!(
                    super::super::hit(&scene, &placed, at.pos + vec2(0.0, y)),
                    Some(d.id.clone())
                );
            }
        }
    }

    #[test]
    fn overflow_menu_selects_hidden_dwarves_and_shows_names() {
        let snapshot = fixture(24);
        let scene = draw(&snapshot, vec2(480.0, 360.0));
        let ctx = egui::Context::default();
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(50.0, 24.0));
        let mut time = 0.0;
        let mut frame = |events| {
            time += 0.2;
            let mut selected = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(480.0, 360.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    selected = overflow_ui(ui, rect, &scene, &clan).1;
                },
            );
            output.textures_delta.clear();
            (output, selected)
        };
        frame(vec![]);
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![
            egui::Event::PointerMoved(rect.center()),
            click(rect.center(), true),
        ]);
        frame(vec![click(rect.center(), false)]);
        let (output, _) = frame(vec![]);
        let target = &scene.landing_overflow[0];
        let at = crate::ui::test_util::text_center(&output, target.tag.as_deref().unwrap())
            .expect("hidden dwarf in menu");
        frame(vec![egui::Event::PointerMoved(at), click(at, true)]);
        let (_, selected) = frame(vec![click(at, false)]);
        assert_eq!(selected, Some(target.id.clone()));
    }
}
