//! Small decorations shared by the panes: the app title, the primary button, the input focus
//! ring, state pills, section labels, fold headers, hints and text callouts. Colours and type come from
//! [`super::tokens`].

use eframe::egui::{self, Color32, Response, RichText, Ui};

use super::icons;
use super::kit;
use super::tokens::{self, Tone, Weight, radius, ty};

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

/// Draws the accent ring and its soft glow around a text box while it has focus.
pub fn focus_ring(ui: &Ui, response: &Response) {
    if response.has_focus() {
        kit::focus_ring(ui, response.rect, radius::MD);
    }
}

/// A small rounded badge tinted with `color`, e.g. a node state.
pub fn state_pill(ui: &mut Ui, color: Color32, text: &str) -> Response {
    kit::tint_pill(ui, color, false, text)
}

/// An uppercase section header, for sidebars and panels.
pub fn section_label(ui: &mut Ui, text: &str) -> Response {
    ui.add_space(2.0);
    kit::caption(ui, text)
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

/// A collapsing header in the kit's label type, with the kit's caret instead of egui's
/// triangle; callers chain `id_salt`, `default_open` and `show`.
pub fn fold(ui: &Ui, title: &str) -> egui::CollapsingHeader {
    let t = tokens::of(ui);
    let title = kit::job(
        ui.ctx(),
        title,
        ty::LABEL.weight(Weight::Semibold),
        t.p.text_secondary,
        f32::INFINITY,
    );
    egui::CollapsingHeader::new(title).icon(|ui, openness, response| {
        let t = tokens::of(ui);
        let glyph = if openness > 0.5 {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        kit::paint_icon(
            ui.painter(),
            response.rect.center(),
            glyph,
            12.0,
            t.p.text_tertiary,
        );
    })
}

/// Small, dim wrapping text.
pub fn hint(ui: &mut Ui, text: &str) -> Response {
    let t = tokens::of(ui);
    kit::text(ui, text, ty::SMALL, t.p.text_tertiary)
}

/// A callout holding one line of text, its icon picked by tone; returns the text's response.
pub fn callout_text(ui: &mut Ui, tone: Tone, text: &str) -> Option<Response> {
    let glyph = match tone {
        Tone::Danger => icons::WARNING_CIRCLE,
        Tone::Warning => icons::WARNING,
        _ => icons::INFO,
    };
    let mut label = None;
    kit::callout(ui, tone, glyph, |ui| {
        let t = tokens::of(ui);
        label = Some(kit::text(ui, text, ty::UI, t.p.text));
    });
    label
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
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let mut accent = Color32::PLACEHOLDER;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            accent = tokens::of(ui).p.accent;
            ui.add(primary_button(ui, true, "Send"));
        });
        output.textures_delta.clear();
        assert!(
            output
                .shapes
                .iter()
                .any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == accent))
        );
    }
}
