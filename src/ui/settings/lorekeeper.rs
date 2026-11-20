//! Model, mode and schedule for future Ledger maintenance runs.

use super::{
    SettingsPane,
    king::{KingDraft, maintenance_model_picker},
    save_row,
};
use crate::lorekeeper::{Interval, Mode, Settings};
use eframe::egui;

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
}

pub(super) fn section(pane: &mut SettingsPane, ui: &mut egui::Ui) {
    ui.label("The Lorekeeper verifies, folds and forgets Ledger entries. Each run is a drain: sessions one after another, each with a batch of due entries, until nothing is due.");
    egui::Grid::new("lorekeeper_settings")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Agent");
            let draft = &mut pane.lorekeeper_draft;
            egui::ComboBox::from_id_salt("lorekeeper_agent")
                .selected_text(&draft.settings.agent)
                .show_ui(ui, |ui| {
                    for agent in ["claude", "codex"] {
                        if ui
                            .selectable_value(&mut draft.settings.agent, agent.into(), agent)
                            .changed()
                        {
                            draft.model.settings.effort = None;
                            draft.model.pick((agent == "claude").then_some("sonnet"));
                        }
                    }
                });
            ui.end_row();
            ui.label("Model");
            maintenance_model_picker(ui, "lorekeeper", &mut draft.model, &draft.settings.agent);
            ui.end_row();
            ui.label("Mode");
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut pane.lorekeeper_draft.settings.mode,
                    Mode::DryRun,
                    "Dry run",
                );
                ui.selectable_value(&mut pane.lorekeeper_draft.settings.mode, Mode::Live, "Live");
            });
            ui.end_row();
            ui.label("Schedule");
            ui.horizontal(|ui| {
                let draft = &mut pane.lorekeeper_draft.settings;
                if ui.selectable_label(!draft.enabled, "Off").clicked() {
                    draft.enabled = false;
                }
                for (value, label) in [(Interval::Daily, "Daily"), (Interval::Weekly, "Weekly")] {
                    if ui
                        .selectable_label(draft.enabled && draft.interval == value, label)
                        .clicked()
                    {
                        draft.enabled = true;
                        draft.interval = value;
                    }
                }
            });
            ui.end_row();
            let draft = &mut pane.lorekeeper_draft.settings;
            ui.label("Batch");
            ui.add(
                egui::DragValue::new(&mut draft.batch)
                    .range(1..=200)
                    .suffix(" entries per session"),
            );
            ui.end_row();
            ui.label("Max sessions");
            ui.add(
                egui::DragValue::new(&mut draft.max_sessions)
                    .range(1..=100)
                    .suffix(" per drain"),
            );
            ui.end_row();
        });
    ui.weak("Dry run reports proposed changes. Live can update or delete entries; a snapshot is kept before every run. Scheduling runs while Stronghold is open.");
    pane.lorekeeper_draft.settings.model = pane
        .lorekeeper_draft
        .model
        .settings
        .model
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| {
            if pane.lorekeeper_draft.settings.agent == "claude" {
                "sonnet".into()
            } else {
                String::new()
            }
        });
    pane.lorekeeper_draft.settings.effort = pane.lorekeeper_draft.model.settings.effort.clone();
    let changed = pane.lorekeeper_draft.settings != pane.applied.lorekeeper;
    let (save, revert) = save_row(ui, pane, changed, "Save for future runs");
    if revert {
        pane.lorekeeper_draft = Draft::new(&pane.applied.lorekeeper);
    }
    if save {
        let mut next = pane.applied.clone();
        next.lorekeeper = pane.lorekeeper_draft.settings.clone();
        pane.commit(next);
        pane.lorekeeper_draft = Draft::new(&pane.applied.lorekeeper);
    }
    ui.separator();
    if pane.lorekeeper_busy {
        ui.label("Lorekeeper is already tending the Ledger.");
    }
    if let Some(progress) = &pane.lorekeeper_drain {
        ui.label(progress);
    }
    if pane.lorekeeper_draining && ui.button("Stop drain").clicked() {
        pane.stop_lorekeeper_drain = true;
    }
    if let Some(last) = &pane.lorekeeper_last {
        let time = jiff::Timestamp::from_millisecond(last.at_ms)
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|_| "unknown".into());
        ui.label(format!("Last run: {time}"));
        ui.label(&last.summary);
    } else {
        ui.weak("Last run: never");
    }
    if let Some(error) = &pane.lorekeeper_error {
        ui.label(error);
    }
    if ui
        .add_enabled(!pane.lorekeeper_busy, egui::Button::new("Run now"))
        .on_disabled_hover_text("Lorekeeper is already tending the Ledger.")
        .clicked()
    {
        pane.run_lorekeeper = true;
    }
    ui.weak("Run now uses the saved settings, even with the schedule off. It keeps the next scheduled run due at the same time. Stop drain lets the current session finish and starts no more.");
}
