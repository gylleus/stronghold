//! Queue numbers remain attached to their dwarf while the line moves.

use eframe::egui::{Align2, FontId, Painter, Rect, Stroke, StrokeKind, Vec2, vec2};

use super::{
    Placed,
    layout::{Scene, Spot, TunnelKey},
    sprites::Palette,
};
use crate::attention::Entry;

pub(super) fn paint_slots(painter: &Painter, scene: &Scene, entries: &[Entry], palette: Palette) {
    for dwarf in &scene.dwarves {
        if !matches!(dwarf.spot, Spot::Chamber(TunnelKey::AttentionQueue, _)) {
            continue;
        }
        let Some(entry) = entries.iter().find(|e| e.node_id == dwarf.id.as_str()) else {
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
            entry.slot.to_string(),
            FontId::monospace((radius * 1.5).max(12.0)),
            palette.label,
        );
    }
}
