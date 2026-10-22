//! Plain terminals sit on a compact lantern shelf, outside dwarf layout and hit targets.
use super::{layout::Scene, sprites::Sprites, world};
use crate::model::ClanSnapshot;
use eframe::egui::{self, Align2, FontId, Pos2, Rect, Ui, vec2};

pub(super) fn paint(
    ui: &Ui,
    painter: &egui::Painter,
    sprites: &Sprites,
    scene: &Scene,
    snapshot: &ClanSnapshot,
    pointer: Option<Pos2>,
) {
    let px = scene.px;
    let columns = ((scene.rect.width() / (32.0 * px)).floor() as usize).max(1);
    for (i, object) in snapshot.objects.iter().enumerate() {
        let pos = scene.rect.right_top()
            + vec2(
                -22.0 - (i % columns) as f32 * 32.0,
                12.0 + (i / columns) as f32 * 30.0,
            ) * px;
        let rect = Rect::from_center_size(pos, vec2(8.0, 10.0) * px);
        painter.rect_filled(
            Rect::from_min_size(
                rect.left_bottom() + vec2(-2.0, 0.0) * px,
                vec2(12.0, 2.0) * px,
            ),
            0.0,
            world::WOOD_DARK,
        );
        sprites
            .world
            .borrow_mut()
            .paint(painter, world::Prop::Lantern, rect, px, 0, 1.0);
        let name = object.label.rsplit('/').next().unwrap_or(&object.label);
        painter.text(
            rect.center_bottom() + vec2(0.0, 2.0) * px,
            Align2::CENTER_TOP,
            if name.chars().count() > 12 {
                format!("{}…", name.chars().take(11).collect::<String>())
            } else {
                name.to_owned()
            },
            FontId::proportional((4.0 * px).max(9.0)),
            world::PARCHMENT,
        );
        if pointer.is_some_and(|p| rect.expand(5.0 * px).contains(p)) {
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                egui::Id::new(("plain_terminal", &object.id)),
                egui::PopupAnchor::Pointer,
            )
            .show(|ui| {
                ui.label(&object.label);
                ui.weak("Plain terminal");
            });
        }
    }
}
