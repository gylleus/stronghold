//! The temple and archive share a compact surface strip, independent of tunnel scale. The
//! graveyard stands at the far end of the landing while the queue leaves it room.
use super::{
    layout::{CELL, CommsRoom, Scene},
    sprites::Sprites,
    world::{GOLD, STONE, STONE_DARK, WOOD, WOOD_DARK},
};
use eframe::egui::{Painter, Rect, Shape, Stroke, Vec2, pos2, vec2};

pub(super) fn height() -> f32 {
    64.0
}

pub(super) fn width(envoy: bool) -> f32 {
    if envoy { 262.0 } else { 98.0 }
}

pub(super) fn scale(size: Vec2, px: f32, envoy: bool) -> f32 {
    let available = (size.x - 6.5 * CELL * px).max(size.x * 0.45);
    px.clamp(1.0, 2.0)
        .min(available / width(envoy))
        .min(size.y * 0.35 / height())
        .max(0.01)
}

pub(super) fn buildings(
    rect: Rect,
    ground: f32,
    px: f32,
    envoy: bool,
) -> (Option<CommsRoom>, Option<Rect>) {
    let left = rect.left() + 8.0 * px;
    let room = |x, w| Rect::from_min_max(pos2(x, ground - 48.0 * px), pos2(x + w * px, ground));
    let comms = envoy.then(|| {
        // Leave room for the stone's orbiting runes between both roof overhangs.
        let chamber = room(left + 166.0 * px, 80.0);
        CommsRoom {
            chamber,
            receiver: pos2(left + 124.0 * px, ground),
            px,
        }
    });
    let archive = room(left, 82.0);
    (comms, Some(archive))
}

/// The fenced graveyard plot, in texels.
pub(super) const GRAVEYARD_W: f32 = 96.0;
pub(super) const GRAVEYARD_H: f32 = 30.0;
/// Between the landing's last place and the plot, in texels.
const GRAVEYARD_GAP: f32 = 8.0;

/// The graveyard at the far end of `scene`'s landing, at the surface scale `px`, when the
/// landing left of it still holds everyone waiting with places to spare: two while it stands,
/// three for it to come back (`shown` says whether it stood last time), so a queue at the edge
/// doesn't make it flicker.
pub(super) fn graveyard(scene: &Scene, px: f32, shown: bool) -> Option<Rect> {
    let right = scene.landing.right();
    let left = right - GRAVEYARD_W * px;
    let landing = left - GRAVEYARD_GAP * px - scene.landing.left();
    let spare = if shown { 2 } else { 3 };
    (landing > 0.0
        && super::landing::capacity(scene, landing) >= super::landing::queue_len(scene) + spare)
        .then(|| {
            Rect::from_min_max(
                pos2(left, scene.surface_y - GRAVEYARD_H * px),
                pos2(right, scene.surface_y),
            )
        })
}

/// The landing left of `plot`.
pub(super) fn landing_beside(landing: Rect, plot: Rect, px: f32) -> Rect {
    Rect::from_min_max(
        landing.min,
        pos2(plot.left() - GRAVEYARD_GAP * px, landing.max.y),
    )
}

pub(super) fn paint_building(
    painter: &Painter,
    sprites: &Sprites,
    room: Rect,
    px: f32,
    temple: bool,
) {
    sprites.masonry(painter, room);
    let roof = if temple { STONE_DARK } else { WOOD_DARK };
    let trim = if temple { GOLD } else { WOOD };
    painter.add(Shape::convex_polygon(
        vec![
            room.left_top() - vec2(4.0, 0.0) * px,
            room.center_top() - vec2(0.0, 13.0) * px,
            room.right_top() + vec2(4.0, 0.0) * px,
        ],
        roof,
        Stroke::new(px, trim),
    ));
    for x in [room.left(), room.right() - 3.0 * px] {
        painter.rect_filled(
            Rect::from_min_size(pos2(x, room.top()), vec2(3.0 * px, room.height())),
            0.0,
            if temple { STONE } else { WOOD },
        );
    }
    painter.line_segment(
        [room.left_top(), room.right_top()],
        Stroke::new(2.0 * px, trim),
    );
    painter.line_segment(
        [room.left_bottom(), room.right_bottom()],
        Stroke::new(2.0 * px, trim),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{NodeKind, NodeState},
        ui::{
            clan_view::ClanView,
            farm::{
                FarmView,
                layout::{FarmInput, layout},
                layout_tests::{node, typical_clan},
            },
        },
    };
    use eframe::egui::{self, Event, PointerButton, Pos2};
    use std::collections::{BTreeSet, HashSet};

    #[test]
    fn buildings_roofs_receivers_and_residents_fit_short_and_narrow_panes() {
        for size in [
            vec2(176.0, 180.0),
            vec2(320.0, 240.0),
            vec2(480.0, 360.0),
            vec2(1280.0, 800.0),
        ] {
            for count in [0, 5, 30, 100] {
                for state in [NodeState::Idle, NodeState::Working, NodeState::NeedsInput] {
                    let mut clan = typical_clan(count);
                    clan.nodes.retain(|n| n.kind != NodeKind::Envoy);
                    clan.nodes.push(node("envoy", NodeKind::Envoy, None, state));
                    clan.nodes.push(node(
                        "librarian",
                        NodeKind::Lorekeeper,
                        None,
                        NodeState::Idle,
                    ));
                    let scene = layout(
                        &FarmInput {
                            snapshot: &clan,
                            attention: &[],
                            hidden: &BTreeSet::new(),
                            pr_ready: &HashSet::new(),
                            building: &HashSet::new(),
                            now_ms: 0,
                        },
                        Rect::from_min_size(pos2(17.0, 31.0), size),
                    );
                    let temple = scene.comms.unwrap();
                    let archive = scene.ledger.unwrap();
                    for room in [temple.chamber, archive] {
                        // Include roof overhangs, ridge and foundation stroke.
                        let visual = Rect::from_min_max(
                            room.min - vec2(5.0, 14.0) * temple.px,
                            room.max + Vec2::splat(temple.px),
                        );
                        assert!(
                            scene.rect.contains_rect(visual),
                            "{size:?}, {count}: {visual:?}"
                        );
                        assert!(room.bottom() <= scene.surface_y);
                        assert!(!room.intersects(scene.landing));
                        assert!(!room.intersects(scene.throne_hall));
                    }
                    assert!(!temple.chamber.intersects(archive));
                    let receiver = temple.receiver_rect();
                    assert!(scene.rect.contains_rect(receiver));
                    assert_eq!(receiver.bottom(), archive.bottom());
                    assert_eq!(receiver.bottom(), temple.chamber.bottom());
                    assert!(archive.right() + 5.0 * temple.px < receiver.left());
                    assert!(receiver.right() < temple.chamber.left() - 5.0 * temple.px);
                    assert!(!receiver.intersects(scene.landing));
                    assert!(!receiver.intersects(scene.throne_hall));
                    for dwarf in scene
                        .dwarves
                        .iter()
                        .filter(|d| matches!(d.kind, NodeKind::Envoy | NodeKind::Lorekeeper))
                    {
                        assert!(scene.rect.contains_rect(Rect::from_center_size(
                            dwarf.pos,
                            Vec2::splat(dwarf.size)
                        )));
                    }
                }
            }
        }
    }

    #[test]
    fn single_surface_row_reclaims_height_for_the_hold() {
        for size in [vec2(176.0, 180.0), vec2(480.0, 360.0), vec2(1280.0, 800.0)] {
            let px = scale(size, 1.0, true);
            let band = super::super::layout::band(
                size,
                CELL,
                super::super::layout::Crowd {
                    envoy: true,
                    ..Default::default()
                },
            );
            // At the same tunnel scale, the old two-row surface needed 106 texels.
            let old_px = 1.0_f32
                .min((size.x - 6.5 * CELL).max(size.x * 0.45) / 190.0)
                .min(size.y * 0.35 / 106.0);
            let old_surface = (2.4 * CELL).max(106.0 * old_px);
            let new_surface = (2.4 * CELL).max(height() * px);
            assert!(new_surface < old_surface, "{size:?}");
            let old_gallery = old_surface + 1.4 * CELL + 3.2 * CELL + 0.6 * CELL;
            assert!(band.gallery_top(CELL) < old_gallery, "{size:?}");
        }
    }

    #[test]
    fn small_pane_buildings_and_dwarves_keep_distinct_click_targets() {
        for size in [
            vec2(176.0, 180.0),
            vec2(320.0, 240.0),
            vec2(480.0, 360.0),
            vec2(1280.0, 800.0),
        ] {
            let mut snapshot = typical_clan(5);
            snapshot.nodes.retain(|n| n.kind != NodeKind::Envoy);
            snapshot
                .nodes
                .push(node("envoy", NodeKind::Envoy, None, NodeState::NeedsInput));
            snapshot.nodes.push(node(
                "librarian",
                NodeKind::Lorekeeper,
                None,
                NodeState::Idle,
            ));
            let ctx = egui::Context::default();
            let mut farm = FarmView::new();
            let mut clan = ClanView::new();
            clan.sync(&snapshot);
            let mut time = 0.0;
            let mut frame = |events| {
                time += 0.1;
                let mut rect = Rect::NOTHING;
                let mut response = None;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        rect = ui.available_rect_before_wrap();
                        response = Some(farm.show(ui, &snapshot, &mut clan));
                    },
                );
                output.textures_delta.clear();
                (rect, response.unwrap())
            };
            let (rect, _) = frame(vec![]);
            let scene = layout(
                &FarmInput {
                    snapshot: &snapshot,
                    attention: &[],
                    hidden: &BTreeSet::new(),
                    pr_ready: &HashSet::new(),
                    building: &HashSet::new(),
                    now_ms: 0,
                },
                rect,
            );
            let temple = scene.comms.unwrap();
            let targets = [
                (temple.chamber.min + vec2(4.0, 20.0) * temple.px, 0),
                (temple.tray_rect().center(), 0),
                (temple.receiver_rect().center(), 0),
                (scene.ledger.unwrap().left_top() + vec2(5.0, 5.0), 1),
                (temple.dwarf_position(), 2),
            ];
            for (at, kind) in targets {
                let button = |pressed| Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(vec![Event::PointerMoved(at)]);
                frame(vec![button(true)]);
                let (_, response) = frame(vec![button(false)]);
                assert!(!response.clicked_empty, "{size:?}, target {kind}");
                assert_eq!(response.open_envoy, kind == 0, "{size:?}, target {kind}");
                assert_eq!(response.open_ledger, kind == 1, "{size:?}, target {kind}");
                assert_eq!(
                    response.clicked.as_ref().map(|id| id.as_str()),
                    (kind == 2).then_some("envoy")
                );
            }
        }
    }
}
