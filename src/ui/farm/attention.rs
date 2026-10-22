//! The Audience room beside the throne, and the numbers on its waiting dwarves.

use eframe::egui::{Align2, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::{
    Placed,
    layout::{ROW, Scene, Spot},
    sprites::{Palette, Sprites},
    world::{GOLD, Prop, RED},
};
use crate::attention::Entry;

pub(super) const FIRST_ROW_Y: f32 = 1.8;
pub(super) const PER_ROW: usize = 3;
const THRONE_AND_SHAFTS: f32 = 7.2;
const MIN_WIDTH: f32 = 3.0;
pub(super) const MIN_COURT_WIDTH: f32 = THRONE_AND_SHAFTS + MIN_WIDTH;

pub(super) fn width(size: Vec2, a: f32, occupants: usize) -> f32 {
    let columns = occupants.clamp(1, PER_ROW);
    let wanted = MIN_WIDTH + (columns - 1) as f32 * super::layout::SLOT;
    (wanted * a).min((size.x - THRONE_AND_SHAFTS * a).max(MIN_WIDTH * a))
}

pub(super) fn per_row(width: f32, a: f32) -> usize {
    (((width / a - 2.0) / super::layout::SLOT).floor() as usize + 1).min(PER_ROW)
}

pub(super) fn height(slots: usize, width: f32, a: f32) -> f32 {
    (3.2 + slots.div_ceil(per_row(width, a)).saturating_sub(1) as f32 * ROW) * a
}

pub(super) fn entrance_x(room: Rect, a: f32) -> f32 {
    room.left() + 0.45 * a
}

pub(super) fn row_at(room: Rect, y: f32, a: f32) -> usize {
    ((y - room.top() - FIRST_ROW_Y * a) / (ROW * a))
        .round()
        .max(0.0) as usize
}

pub(super) fn position(room: Rect, row: usize, col: usize, a: f32) -> Pos2 {
    pos2(
        room.right() - (1.0 + col as f32 * super::layout::SLOT) * a,
        room.top() + (FIRST_ROW_Y + row as f32 * ROW) * a,
    )
}

pub(super) fn paint_access(painter: &Painter, sprites: &Sprites, scene: &Scene) {
    let Some(shaft) = scene.audience_shaft() else {
        return;
    };
    sprites.passage(painter, shaft, scene.px);
    sprites.ladder(painter, shaft, scene.px);
}

pub(super) fn paint_room(painter: &Painter, sprites: &Sprites, scene: &Scene, palette: Palette) {
    let Some(room) = scene.audience else { return };
    let a = scene.cell();
    let px = scene.px;
    sprites.masonry(painter, room);
    if let Some(shaft) = scene.audience_shaft() {
        sprites.ladder(painter, shaft.intersect(room.shrink(px)), px);
    }
    for row in 0.. {
        let floor = room.top() + (FIRST_ROW_Y + 0.5 + row as f32 * ROW) * a;
        if floor >= room.bottom() {
            break;
        }
        let end = if row == 0 {
            scene.throne_hall.center().x - 0.5 * a
        } else {
            room.right() - 0.3 * a
        };
        let carpet = Rect::from_min_max(
            pos2(room.left() + 0.3 * a, floor - 0.1 * a),
            pos2(end, floor + 0.08 * a),
        );
        painter.rect_filled(carpet, 0.0, RED);
        painter.line_segment(
            [carpet.left_bottom(), carpet.right_bottom()],
            Stroke::new(px, GOLD),
        );
    }
    for x in [room.left() + 0.9 * a, room.right() - 0.6 * a] {
        sprites.standing(
            painter,
            Prop::Banner,
            pos2(x, room.top() + 1.0 * a),
            px * 0.65,
            1.0,
        );
    }
    painter.text(
        room.center_top() + vec2(0.0, 0.25 * a),
        Align2::CENTER_TOP,
        crate::attention::ROOM,
        FontId::proportional((0.28 * a).max(11.0)),
        palette.label,
    );
}

pub(super) fn paint_slots(painter: &Painter, scene: &Scene, entries: &[Entry], palette: Palette) {
    for dwarf in &scene.dwarves {
        if !matches!(dwarf.spot, Spot::Audience(_)) {
            continue;
        }
        let Some(entry) = entries
            .iter()
            .find(|e| e.is_slot() && e.node_id == dwarf.id.as_str())
        else {
            continue;
        };
        let center = dwarf.pos + vec2(0.75, 0.38) * dwarf.size;
        let rect = Rect::from_center_size(
            center,
            (vec2(0.44, 0.35) * dwarf.size).max(vec2(16.0, 14.0)),
        );
        painter.rect_filled(rect, 2.0, palette.label_shadow);
        painter.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.0, palette.label),
            StrokeKind::Inside,
        );
        painter.text(
            center,
            Align2::CENTER_CENTER,
            entry.slot.to_string(),
            FontId::monospace((dwarf.size * 0.24).max(11.0)),
            palette.label,
        );
    }
}

pub(super) fn paint_badges(
    painter: &Painter,
    scene: &Scene,
    placed: &[Placed],
    entries: &[Entry],
    palette: Palette,
) {
    for (dwarf, at) in scene.dwarves.iter().zip(placed) {
        let Some(entry) = entries.iter().find(|e| e.node_id == dwarf.id.as_str()) else {
            continue;
        };
        let center = at.pos + vec2(-0.42, -0.45) * dwarf.size;
        let radius = (dwarf.size * 0.22).max(8.0);
        painter.rect_filled(
            Rect::from_center_size(center, Vec2::splat(radius * 2.0)),
            3.0,
            palette.label_shadow,
        );
        painter.text(
            center,
            Align2::CENTER_CENTER,
            entry
                .report
                .as_ref()
                .map_or_else(|| entry.slot.to_string(), |r| r.badge().to_owned()),
            FontId::monospace((radius * 1.5).max(12.0)),
            palette.label,
        );
    }
}

/// A separate green mark preserves the distinction between a done report and safe work.
pub(super) fn paint_ready(
    ui: &eframe::egui::Ui,
    painter: &Painter,
    scene: &Scene,
    placed: &[Placed],
    ids: &std::collections::BTreeSet<crate::model::NodeId>,
    palette: Palette,
) {
    for (dwarf, at) in scene
        .dwarves
        .iter()
        .zip(placed)
        .filter(|(d, _)| ids.contains(&d.id))
    {
        let center = at.pos + vec2(0.72, -0.45) * dwarf.size;
        let radius = (dwarf.size * 0.22).max(8.0);
        let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
        painter.rect_filled(rect, 3.0, palette.label_shadow);
        painter.text(
            center,
            Align2::CENTER_CENTER,
            "↗",
            FontId::monospace((radius * 1.5).max(12.0)),
            eframe::egui::Color32::from_rgb(155, 205, 140),
        );
        ui.interact(
            rect,
            ui.id().with(("ready_to_wrap", &dwarf.id)),
            eframe::egui::Sense::hover(),
        )
        .on_hover_text(
            "Ready to wrap: idle, done, clean worktree; merged or pushed with no open PR",
        );
    }
}
