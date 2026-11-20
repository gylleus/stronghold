//! Model, mode and schedule for future Ledger maintenance runs.

use super::{
    SettingsPane, form,
    king::{KingDraft, maintenance_model, maintenance_model_picker},
};
use crate::lorekeeper::{Interval, Mode, Settings};
use crate::ui::tokens::{Tone, space};
use eframe::egui;

/// The model a Claude Lorekeeper runs when none is picked.
const CLAUDE_MODEL: &str = "sonnet";

pub(super) struct Draft {
    pub settings: Settings,
    pub model: KingDraft,
}

impl Draft {
    pub fn new(settings: &Settings) -> Self {
        Self {
            settings: settings.clone(),
            model: KingDraft::new(&crate::chat::settings::KingSettings {
                model: (!settings.model.trim().is_empty()).then(|| settings.model.clone()),
                effort: settings.effort.clone(),
            }),
        }
    }

    /// The settings a save writes: the model and effort come from the model picker's draft.
    pub fn value(&self) -> Settings {
        Settings {
            model: maintenance_model(&self.model, &self.settings.agent, CLAUDE_MODEL),
            effort: self.model.settings.effort.clone(),
            ..self.settings.clone()
        }
    }
}

const BUSY: &str = "Lorekeeper is already tending the Ledger.";

pub(super) fn section(pane: &mut SettingsPane, ui: &mut egui::Ui) {
    let lead = form::last_run(pane.lorekeeper_last.as_ref().map(|l| l.at_ms));
    let (busy, draining) = (pane.lorekeeper_busy, pane.lorekeeper_draining);
    let (mut run, mut stop) = (false, false);
    form::status_line(ui, busy.then_some(Tone::Info), &lead, "", |ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        if draining {
            stop = form::action("Stop drain").show(ui).clicked();
        }
        run = ui
            .add_enabled(!busy, form::action("Run now"))
            .on_disabled_hover_text(BUSY)
            .clicked();
    });
    pane.run_lorekeeper |= run;
    pane.stop_lorekeeper_drain |= stop;
    for line in [
        busy.then_some(BUSY),
        pane.lorekeeper_drain.as_deref(),
        pane.lorekeeper_last.as_ref().map(|l| l.summary.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        form::hint(ui, line);
    }
    if let Some(error) = &pane.lorekeeper_error {
        form::callout(ui, Tone::Danger, error);
    }
    form::note(
        ui,
        "Run now uses the saved settings, even with the schedule off. It keeps the next scheduled \
         run due at the same time. Stop drain lets the current session finish and starts no more.",
    );
    ui.add_space(space::LG);
    let draft = &mut pane.lorekeeper_draft;
    form::card(ui, "lorekeeper_settings", |ui| {
        form::row(ui, "Agent", None, |ui| {
            if form::agent_picker(ui, &mut draft.settings.agent) {
                draft.model.settings.effort = None;
                draft
                    .model
                    .pick((draft.settings.agent == "claude").then_some(CLAUDE_MODEL));
            }
        });
        form::row(ui, "Model", None, |ui| {
            maintenance_model_picker(ui, "lorekeeper", &mut draft.model, &draft.settings.agent)
        });
        form::row(ui, "Mode", None, |ui| {
            form::segmented(
                ui,
                &mut draft.settings.mode,
                &[(Mode::DryRun, "Dry run"), (Mode::Live, "Live")],
            )
        });
        form::row(ui, "Schedule", None, |ui| {
            let s = &mut draft.settings;
            let mut picked = if s.enabled { Some(s.interval) } else { None };
            let items = [
                (None, "Off"),
                (Some(Interval::Daily), "Daily"),
                (Some(Interval::Weekly), "Weekly"),
            ];
            if form::segmented(ui, &mut picked, &items) {
                s.enabled = picked.is_some();
                if let Some(interval) = picked {
                    s.interval = interval;
                }
            }
        });
        form::row(ui, "Batch", Some("Entries per session."), |ui| {
            form::unit_field(ui, &mut draft.settings.batch, 1..=200, "")
        });
        form::row(ui, "Max sessions", Some("Per drain."), |ui| {
            form::unit_field(ui, &mut draft.settings.max_sessions, 1..=100, "")
        });
    });
    form::note(
        ui,
        "Dry run reports proposed changes. Live can update or delete entries; a snapshot is kept \
         before every run. Scheduling runs while Stronghold is open.",
    );
}
