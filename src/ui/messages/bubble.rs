//! Shared Karl message surface for dwarf threads and Board cards.
use crate::ui::{
    kit,
    tokens::{self, space, ty},
};
use eframe::egui;

/// Filled, indented Karl bubble. The caller supplies message content and actions;
/// this component owns no selection, draft, delivery or dwarf-pane state.
pub fn karl_bubble<R>(
    ui: &mut egui::Ui,
    time: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let t = tokens::of(ui);
    ui.scope(|ui| {
        let inset = (ui.available_width() * 0.08).min(space::HUGE);
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: inset as i8,
                ..Default::default()
            })
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(t.p.active)
                    .corner_radius(tokens::radius::LG)
                    .inner_margin(egui::Margin::same(space::LG as i8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        kit::text(ui, &format!("Karl {time}"), ty::SMALL, t.p.text_tertiary);
                        ui.add_space(space::XS);
                        content(ui)
                    })
                    .inner
            })
            .inner
    })
}
