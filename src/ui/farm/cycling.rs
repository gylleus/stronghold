//! Dwarf cycling follows the hold's settled layout, independent of walking and camera pan.

use super::{
    FarmView,
    layout::{FarmInput, Scene, layout_in},
};
use crate::{
    model::{ClanSnapshot, NodeId},
    ui::clan_view::ClanView,
};

impl FarmView {
    /// Use the same room plan, filters and Audience slots as the rendered hold. Rebuild
    /// from the current snapshot so removed or newly hidden dwarves cannot be selected.
    pub fn dwarf_order(&self, snapshot: &ClanSnapshot, clan: &ClanView) -> Vec<NodeId> {
        let (rect, mut rooms) = if self.three_d.enabled {
            (
                eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, super::three_d::CANVAS),
                self.three_d.rooms.clone(),
            )
        } else {
            let Some(rect) = self.shown_rect else {
                return Vec::new();
            };
            (rect, self.rooms.clone())
        };
        let input = FarmInput {
            snapshot,
            hidden: clan.hidden(),
            pr_ready: clan.pr_ready(),
            building: clan.building(),
            attention: &self.attention,
            now_ms: super::now_ms(),
        };
        let scene = layout_in(&input, rect, &mut rooms);
        scene_order(&scene)
    }
}

/// The live Inspector has a fixed last slot; the idle sprite is not selectable. Order other dwarves by
/// destination rather than animation position, with the id breaking coincident ties.
fn scene_order(scene: &Scene) -> Vec<NodeId> {
    let mut dwarves: Vec<_> = scene
        .dwarves
        .iter()
        .chain(&scene.landing_overflow)
        .filter(|d| d.kind != crate::model::NodeKind::Inspector)
        .collect();
    dwarves.sort_by(|a, b| {
        a.pos
            .y
            .total_cmp(&b.pos.y)
            .then_with(|| a.pos.x.total_cmp(&b.pos.x))
            .then_with(|| a.id.cmp(&b.id))
    });
    dwarves
        .into_iter()
        .chain(scene.dwarves.iter().filter(|d| {
            d.kind == crate::model::NodeKind::Inspector
                && d.id.as_str() != super::inspector::IDLE_ID
        }))
        .map(|d| d.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::layout_tests::{id, node, scene};
    use super::*;
    use crate::{
        model::{Edge, EdgeKind, NodeKind, NodeState},
        ui::keys::step_node,
    };
    use eframe::egui::{Rect, pos2, vec2};

    #[test]
    fn preview_cycles_current_visible_dwarves_before_the_2d_view_has_been_shown() {
        let snapshot = super::super::layout_tests::snapshot();
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        let mut farm = FarmView::new();
        farm.three_d.enabled = true;
        assert!(farm.dwarf_order(&snapshot, &clan).contains(&id("working")));
        clan.set_hidden(&[id("working")].into());
        assert!(!farm.dwarf_order(&snapshot, &clan).contains(&id("working")));
        assert!(
            farm.rooms.rooms.is_empty(),
            "3D must not mutate the 2D plan"
        );
    }

    #[test]
    fn inspector_never_changes_cycling_order_as_it_patrols_or_finishes() {
        let mut snapshot = ClanSnapshot::default();
        snapshot.inspector_enabled = true;
        snapshot.nodes = vec![
            node("a", NodeKind::Terminal, None, NodeState::Working),
            node("b", NodeKind::Terminal, None, NodeState::Working),
            node("pass", NodeKind::Inspector, None, NodeState::Working),
        ];
        let mut s = scene(&snapshot);
        let order = scene_order(&s);
        assert_eq!(order.last(), Some(&id("pass")));
        assert_eq!(
            step_node(&order, Some(&id("pass")), 1),
            order.first().cloned()
        );
        assert_eq!(
            step_node(&order, Some(&id("pass")), -1),
            order.get(order.len() - 2).cloned()
        );
        for pos in [pos2(-500.0, -500.0), pos2(9000.0, 9000.0)] {
            s.dwarves
                .iter_mut()
                .find(|d| d.kind == NodeKind::Inspector)
                .unwrap()
                .pos = pos;
            assert_eq!(scene_order(&s), order);
        }
        snapshot.nodes.pop();
        let order = &order[..order.len() - 1];
        assert_eq!(scene_order(&scene(&snapshot)), order);
        snapshot.inspector_enabled = false;
        assert_eq!(scene_order(&scene(&snapshot)), order);
    }

    #[test]
    fn hold_order_is_top_to_bottom_then_left_to_right_and_wraps() {
        let mut snapshot = ClanSnapshot::default();
        snapshot.nodes = ["bottom", "right", "left"]
            .map(|name| node(name, NodeKind::Terminal, None, NodeState::Idle))
            .into();
        let mut scene = scene(&snapshot);
        for dwarf in &mut scene.dwarves {
            dwarf.pos = match dwarf.id.as_str() {
                "left" => pos2(10.0, 20.0),
                "right" => pos2(50.0, 20.0),
                _ => pos2(0.0, 80.0),
            };
        }
        let order = scene_order(&scene);
        assert_eq!(order, [id("left"), id("right"), id("bottom")]);
        assert_eq!(step_node(&order, Some(&id("left")), 1), Some(id("right")));
        assert_eq!(step_node(&order, Some(&id("bottom")), 1), Some(id("left")));
        assert_eq!(step_node(&order, Some(&id("left")), -1), Some(id("bottom")));
        assert_eq!(step_node(&order, None, 1), Some(id("left")));
        assert_eq!(step_node(&order, None, -1), Some(id("left")));
        assert_eq!(step_node(&order, Some(&id("gone")), -1), Some(id("left")));
    }

    #[test]
    fn cycling_uses_current_filters_and_keeps_parked_and_selectable_subagents() {
        let mut snapshot = ClanSnapshot::default();
        let mut parked = node("parked", NodeKind::Worker, None, NodeState::Idle);
        parked.parked_at_ms = Some(1);
        snapshot.nodes = vec![
            node("parent", NodeKind::Terminal, None, NodeState::Working),
            node("child", NodeKind::Subagent, None, NodeState::Working),
            parked,
            node("hidden", NodeKind::Terminal, None, NodeState::Working),
        ];
        snapshot.edges = vec![Edge {
            from: id("parent"),
            to: id("child"),
            kind: EdgeKind::Subagent,
        }];
        let mut farm = FarmView {
            shown_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))),
            ..Default::default()
        };
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        clan.set_hidden(&[id("hidden")].into());
        let order = farm.dwarf_order(&snapshot, &clan);
        assert_eq!(order.len(), 3);
        for name in ["parent", "child", "parked"] {
            assert!(order.contains(&id(name)), "{name}");
        }
        farm.toggle_resting_area();
        let collapsed = farm.dwarf_order(&snapshot, &clan);
        assert_eq!(collapsed.len(), 2);
        assert!(!collapsed.contains(&id("parked")));
        for delta in [-1, 1] {
            assert_ne!(
                step_node(&collapsed, Some(&id("parked")), delta),
                Some(id("parked"))
            );
        }
        farm.toggle_resting_area();
        assert_eq!(farm.dwarf_order(&snapshot, &clan), order);
        // Filter changes and disappearing dwarves apply before the next hold repaint.
        clan.set_hidden(&[id("hidden"), id("child"), id("parent")].into());
        assert_eq!(farm.dwarf_order(&snapshot, &clan), [id("parked")]);
        assert_eq!(
            step_node(&[id("parked")], Some(&id("parked")), 1),
            Some(id("parked"))
        );
        snapshot.nodes.clear();
        assert!(farm.dwarf_order(&snapshot, &clan).is_empty());
        assert_eq!(step_node(&[], None, -1), None);
    }
}
