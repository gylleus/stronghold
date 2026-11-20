//! The health menu the status bar opens: the list of checks, each with what was found and a
//! one-line fix.

use eframe::egui::Ui;

use crate::health::{HealthReport, Level};
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, space, ty};

/// The tone of a level.
pub fn level_tone(level: Level) -> Tone {
    match level {
        Level::Ok => Tone::Success,
        Level::Off => Tone::Neutral,
        Level::Warn => Tone::Warning,
        Level::Error => Tone::Danger,
    }
}

/// What the user did in the health menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthAction {
    /// Run the slow checks again now.
    CheckNow,
    OpenLog,
}

/// The checks, then "Check now" and "Open log"; returns what was clicked.
pub fn menu(ui: &mut Ui, report: &HealthReport, now_ms: i64) -> Option<HealthAction> {
    let t = tokens::of(ui);
    let mut action = None;
    ui.set_min_width(360.0);
    ui.spacing_mut().item_spacing.y = space::SM;
    kit::caption(ui, "Health");
    for check in &report.checks {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::XXS;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                kit::dot(ui, level_tone(check.level));
                kit::text_line(ui, &check.name, ty::LABEL, t.p.text);
                kit::text_line(ui, &check.detail, ty::UI, t.p.text_secondary);
            });
            if let Some(fix) = &check.fix {
                ui.horizontal(|ui| {
                    // Under the name, past the dot.
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(kit::DOT + space::SM);
                    kit::text(ui, &format!("Fix: {fix}"), ty::SMALL, t.p.text_tertiary);
                });
            }
        });
    }
    kit::hairline(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        let checked = report.checked_at_ms.map_or_else(
            || "checking…".to_owned(),
            |at| {
                format!(
                    "checked {} ago",
                    crate::ui::clan_view::format_age(now_ms - at)
                )
            },
        );
        kit::text_line(ui, &checked, ty::SMALL, t.p.text_tertiary);
        if kit::button(kit::Kind::Ghost, "Check now")
            .small()
            .show(ui)
            .clicked()
        {
            action = Some(HealthAction::CheckNow);
        }
        if kit::button(kit::Kind::Ghost, "Open log")
            .small()
            .show(ui)
            .clicked()
        {
            action = Some(HealthAction::OpenLog);
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::Check;

    fn report(levels: &[Level]) -> HealthReport {
        HealthReport {
            level: levels.iter().copied().max().unwrap_or_default(),
            checked_at_ms: Some(0),
            window_commit: "test".into(),
            checks: levels
                .iter()
                .map(|&level| Check {
                    key: "k".into(),
                    name: "Check".into(),
                    level,
                    detail: "detail".into(),
                    fix: Some("do this".into()),
                })
                .collect(),
        }
    }

    #[test]
    fn menu_buttons_report_their_action() {
        let report = report(&[Level::Warn, Level::Ok]);
        let click = |label| crate::ui::test_util::click_label(label, |ui| menu(ui, &report, 5_000));
        assert_eq!(click("Check now"), Some(HealthAction::CheckNow));
        assert_eq!(click("Open log"), Some(HealthAction::OpenLog));
    }
}
