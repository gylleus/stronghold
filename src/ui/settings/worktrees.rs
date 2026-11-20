//! Scheduled cleanup controls and the last batch's quiet summary.

use eframe::egui;

use super::{PaneOutput, SettingsPane, form};
use crate::ui::tokens::{self, Tone, space, ty};
use crate::worktrees::automatic::{Interval, Run};

#[derive(Default)]
pub struct Status<'a> {
    pub last: Option<&'a Run>,
    pub running: bool,
    pub busy: bool,
}

pub(super) fn section(
    pane: &mut SettingsPane,
    ui: &mut egui::Ui,
    status: &Status<'_>,
    out: &mut PaneOutput,
) {
    let t = tokens::of(ui);
    let lead = if status.running {
        "Auto-cleanup running…".to_owned()
    } else {
        match status.last {
            Some(last) => format!("Last run: {}", local_time(last.at_ms)),
            None => "Last run: never".to_owned(),
        }
    };
    let dot = status.running.then_some(Tone::Info);
    form::status_line(ui, dot, &lead, "", |ui| {
        if ui
            .add_enabled(
                !status.busy,
                crate::ui::kit::button(crate::ui::kit::Kind::Secondary, "Run now").small(),
            )
            .on_hover_text("Run these same checks once, even when the schedule is off.")
            .clicked()
        {
            out.run_cleanup = true;
        }
    });
    if status.running
        && let Some(last) = status.last
    {
        crate::ui::kit::text(
            ui,
            &format!("Last run: {}", local_time(last.at_ms)),
            ty::SMALL,
            t.p.text_tertiary,
        );
    }
    if let Some(last) = status.last {
        crate::ui::kit::text(ui, &last.summary, ty::SMALL, t.p.text_tertiary);
    }
    ui.add_space(space::LG);
    let mut settings = pane.applied.worktrees;
    form::card(ui, "worktrees_cleanup", |ui| {
        form::toggle_row(ui, "Automatic cleanup", None, &mut settings.enabled);
        form::row(ui, "Every", None, |ui| {
            egui::ComboBox::from_id_salt("cleanup_interval")
                .selected_text(settings.interval.label())
                .show_ui(ui, |ui| {
                    for interval in Interval::ALL {
                        ui.selectable_value(&mut settings.interval, interval, interval.label());
                    }
                });
        });
    });
    if settings != pane.applied.worktrees {
        let mut next = pane.applied.clone();
        next.worktrees = settings;
        pane.commit(next);
    }
    form::note(
        ui,
        "While Stronghold is open, remove only merged worktrees that pass the cleanup checks. \
         Work needing an archive decision stays. Live or parked agents, running processes, open \
         PRs, pins and protected recent work stay.",
    );
}

/// `at_ms` as local `YYYY-MM-DD HH:MM`.
pub(super) fn local_time(at_ms: i64) -> String {
    jiff::Timestamp::from_millisecond(at_ms)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| "unknown".into())
}
