//! Top-bar chips showing each provider's most constrained plan quota window.

use eframe::egui;

use crate::quota::{Quotas, Severity};
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, ty};

/// One chip per provider, colored amber at 80% and red at 95%; hover lists every window.
pub fn quota_chips(ui: &mut egui::Ui, quotas: &Quotas, now_ms: i64) {
    let t = tokens::of(ui);
    for chip in quotas.chips(now_ms) {
        let color = match chip.severity {
            Severity::Normal => t.p.text_secondary,
            Severity::Warn => t.tone_text(Tone::Warning),
            Severity::Critical => t.tone_text(Tone::Danger),
        };
        let mut hover = chip.hover;
        if let Some(error) = &quotas.error {
            hover.push_str(&format!("\nLast refresh failed: {error}"));
        }
        kit::text_line(ui, &chip.text, ty::SMALL, color).on_hover_text(hover);
    }
}
