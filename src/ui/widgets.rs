//! Small decorations shared by the panes: the app title, the primary and Open in Orca buttons,
//! the input focus ring, state pills and section labels. Colours and type come from
//! [`super::tokens`].

use eframe::egui::{
    self, Color32, CornerRadius, Response, RichText, Sense, Stroke, StrokeKind, Ui, text::LayoutJob,
};

use super::tokens::{self, Weight, radius, ty};

/// A primary action button: accent-filled while `enabled`, plain otherwise. Interaction is
/// still gated by `add_enabled`; this only styles the affordance.
pub fn primary_button(ui: &Ui, enabled: bool, text: &str) -> egui::Button<'static> {
    if enabled {
        let p = tokens::of(ui).p;
        egui::Button::new(RichText::new(text.to_owned()).color(p.on_accent)).fill(p.accent)
    } else {
        egui::Button::new(text.to_owned())
    }
}

/// The top bar's title: the King's avatar and the app name.
pub fn app_title(ui: &mut Ui) {
    let size = ui.text_style_height(&egui::TextStyle::Heading) + 4.0;
    ui.add(crate::ui::art::king_avatar(ui.ctx(), size));
    ui.heading(crate::APP_NAME);
}

/// Draws the accent ring and its soft glow around a text box while it has focus.
pub fn focus_ring(ui: &Ui, response: &Response) {
    if !response.has_focus() {
        return;
    }
    let t = tokens::of(ui);
    let rect = response.rect;
    ui.painter().rect_stroke(
        rect.expand(3.0),
        CornerRadius::same(radius::MD + 3),
        Stroke::new(3.0, t.p.accent.gamma_multiply(0.22)),
        StrokeKind::Inside,
    );
    ui.painter().rect_stroke(
        rect.expand(1.0),
        CornerRadius::same(radius::MD + 1),
        t.focus_ring(),
        StrokeKind::Inside,
    );
}

/// A small rounded badge tinted with `color`, e.g. a node state.
pub fn state_pill(ui: &mut Ui, color: Color32, text: &str) -> Response {
    let t = tokens::of(ui);
    let font = ty::SMALL.weight(Weight::Medium).resolve(ui.ctx());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, t.tint_text(color));
    let size = egui::vec2(galley.size().x + 16.0, 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius::PILL), t.tint_bg(color));
    let at = egui::pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(at, galley, t.p.text);
    response
}

/// An uppercase section header, for sidebars and panels.
pub fn section_label(ui: &mut Ui, text: &str) -> Response {
    ui.add_space(2.0);
    let font = ty::CAPTION;
    let job = LayoutJob::single_section(
        text.to_uppercase(),
        egui::TextFormat {
            font_id: font.resolve(ui.ctx()),
            extra_letter_spacing: font.tracking,
            line_height: font.line_height,
            color: tokens::of(ui).p.text_tertiary,
            ..Default::default()
        },
    );
    ui.label(job)
}

/// Teal of the "Open in Orca" button: apart from the accent, the King's gold and the state
/// colours, so the most-pressed button is easy to find.
pub fn orca_color(dark_mode: bool) -> egui::Color32 {
    if dark_mode {
        egui::Color32::from_rgb(0x3e, 0xb8, 0xa6)
    } else {
        egui::Color32::from_rgb(0x1c, 0x7c, 0x70)
    }
}

/// The "Open in Orca" button: teal-filled while `enabled`, plain otherwise.
pub fn orca_button(ui: &Ui, enabled: bool) -> egui::Button<'static> {
    let text = "Open in Orca";
    if !enabled {
        return egui::Button::new(text);
    }
    let dark = ui.visuals().dark_mode;
    let ink = if dark {
        ui.visuals().extreme_bg_color
    } else {
        egui::Color32::WHITE
    };
    egui::Button::new(RichText::new(text).strong().color(ink)).fill(orca_color(dark))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::texts;

    /// Every widget draws on a bare context (headless pane tests) and on an installed one.
    #[test]
    fn widgets_draw_with_and_without_the_theme_fonts() {
        for installed in [false, true] {
            let ctx = egui::Context::default();
            if installed {
                crate::ui::theme::install(&ctx);
            }
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.add(primary_button(ui, true, "Send"));
                    ui.add(primary_button(ui, false, "Send"));
                    ui.add(orca_button(ui, true));
                    state_pill(ui, Color32::from_rgb(0x5b, 0x9b, 0xd5), "working");
                    section_label(ui, "Repo");
                    let response = ui.text_edit_singleline(&mut String::new());
                    response.request_focus();
                    focus_ring(ui, &response);
                });
                output.textures_delta.clear();
                let drawn = texts(&output);
                for label in ["working", "REPO"] {
                    assert!(drawn.iter().any(|t| t == label), "{label}: {drawn:?}");
                }
            }
        }
    }

    #[test]
    fn primary_button_fills_with_the_accent() {
        fn fills(shape: &egui::Shape, out: &mut Vec<Color32>) {
            match shape {
                egui::Shape::Rect(r) => out.push(r.fill),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| fills(s, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        for _ in 0..2 {
            let mut accent = Color32::PLACEHOLDER;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                accent = tokens::of(ui).p.accent;
                ui.add(primary_button(ui, true, "Send"));
            });
            output.textures_delta.clear();
            let mut drawn = Vec::new();
            output
                .shapes
                .iter()
                .for_each(|c| fills(&c.shape, &mut drawn));
            assert!(drawn.contains(&accent), "{drawn:?}");
        }
    }
}
