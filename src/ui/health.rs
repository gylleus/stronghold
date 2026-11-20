//! The health menu the status bar opens: the list of checks, each with what was found and a
//! one-line fix.

use eframe::egui::{self, Color32, RichText, Ui};

use crate::health::{HealthReport, Level};

/// Green of a passing check (as the review queue's passing CI).
const OK_GREEN: Color32 = Color32::from_rgb(0x2d, 0xa4, 0x4e);

/// The color of a level.
pub fn level_color(level: Level, ui: &Ui) -> Color32 {
    match level {
        Level::Ok => OK_GREEN,
        Level::Off => ui.visuals().weak_text_color(),
        Level::Warn => ui.visuals().warn_fg_color,
        Level::Error => ui.visuals().error_fg_color,
    }
}

/// What the user did in the badge's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthAction {
    /// Run the slow checks again now.
    CheckNow,
    OpenLog,
}

/// The checks, then "Check now" and "Open log"; returns what was clicked.
pub fn menu(ui: &mut Ui, report: &HealthReport, now_ms: i64) -> Option<HealthAction> {
    let mut action = None;
    ui.set_min_width(360.0);
    ui.strong("Health");
    ui.add_space(4.0);
    egui::Grid::new("health_checks")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            for check in &report.checks {
                ui.label(RichText::new("●").color(level_color(check.level, ui)));
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.strong(&check.name);
                        ui.label(RichText::new(&check.detail).weak());
                    });
                    if let Some(fix) = &check.fix {
                        ui.label(RichText::new(format!("Fix: {fix}")).small());
                    }
                });
                ui.end_row();
            }
        });
    ui.separator();
    ui.horizontal(|ui| {
        let checked = report.checked_at_ms.map_or_else(
            || "checking…".to_owned(),
            |at| {
                format!(
                    "checked {} ago",
                    crate::ui::clan_view::format_age(now_ms - at)
                )
            },
        );
        ui.label(RichText::new(checked).small().weak());
        if ui.button("Check now").clicked() {
            action = Some(HealthAction::CheckNow);
        }
        if ui.button("Open log").clicked() {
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
