//! Scheduled cleanup controls and the last batch's quiet summary.

use eframe::egui;

use super::{PaneOutput, SettingsPane, form};
use crate::ui::kit;
use crate::ui::tokens::{Tone, space};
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
    let last_run = form::last_run(status.last.map(|l| l.at_ms));
    let lead = if status.running {
        "Auto-cleanup running…"
    } else {
        &last_run
    };
    form::status_line(ui, status.running.then_some(Tone::Info), lead, "", |ui| {
        if ui
            .add_enabled(!status.busy, form::action("Run now"))
            .on_hover_text("Run these same checks once, even when the schedule is off.")
            .clicked()
        {
            out.run_cleanup = true;
        }
    });
    if status.running && status.last.is_some() {
        form::hint(ui, &last_run);
    }
    if let Some(last) = status.last {
        form::hint(ui, &last.summary);
    }
    ui.add_space(space::LG);
    let mut settings = pane.applied.worktrees;
    form::card(ui, "worktrees_cleanup", |ui| {
        form::toggle_row(ui, "Automatic cleanup", None, &mut settings.enabled);
        form::row(ui, "Every", None, |ui| {
            let options = Interval::ALL.map(|i| (i, i.label()));
            kit::select(
                ui,
                "cleanup_interval",
                140.0,
                &mut settings.interval,
                &options,
            );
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
