//! Inspection controls and the reversible correction history.
use super::{
    SettingsPane,
    king::{KingDraft, maintenance_model_picker},
    save_row,
};
use crate::inspector::settings::{Mode, Settings};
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
    ui.label(
        "The Inspector checks each dwarf’s room, review state and reports against its activity.",
    );
    egui::Grid::new("inspector_settings")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Agent");
            let draft = &mut pane.inspector_draft;
            egui::ComboBox::from_id_salt("inspector_agent")
                .selected_text(&draft.settings.agent)
                .show_ui(ui, |ui| {
                    for agent in ["claude", "codex"] {
                        if ui
                            .selectable_value(&mut draft.settings.agent, agent.into(), agent)
                            .changed()
                        {
                            draft.model.settings.effort = None;
                            draft.model.pick((agent == "claude").then_some("haiku"));
                        }
                    }
                });
            ui.end_row();
            ui.label("Model");
            maintenance_model_picker(ui, "inspector", &mut draft.model, &draft.settings.agent);
            ui.end_row();
            ui.label("Mode");
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut pane.inspector_draft.settings.mode,
                    Mode::DryRun,
                    "Dry run",
                );
                ui.selectable_value(&mut pane.inspector_draft.settings.mode, Mode::Live, "Live");
            });
            ui.end_row();
            ui.label("Schedule");
            ui.checkbox(&mut pane.inspector_draft.settings.enabled, "Enabled");
            ui.end_row();
            ui.label("Interval (minutes)");
            ui.add(
                egui::DragValue::new(&mut pane.inspector_draft.settings.interval_min)
                    .range(1..=1440),
            );
            ui.end_row();
            ui.label("Dwarves per pass");
            ui.add(
                egui::DragValue::new(&mut pane.inspector_draft.settings.max_per_pass)
                    .range(1..=100),
            );
            ui.end_row();
        });
    ui.weak("Dry run records proposed changes. Live can correct local state and send limited reporting nudges. Scheduling runs while Stronghold is open.");
    pane.inspector_draft.settings.model = pane
        .inspector_draft
        .model
        .settings
        .model
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| {
            if pane.inspector_draft.settings.agent == "claude" {
                "haiku".into()
            } else {
                String::new()
            }
        });
    pane.inspector_draft.settings.effort = pane.inspector_draft.model.settings.effort.clone();
    let changed = pane.inspector_draft.settings != pane.applied.inspector;
    let (save, revert) = save_row(ui, pane, changed, "Save for future passes");
    if revert {
        pane.inspector_draft = Draft::new(&pane.applied.inspector);
    }
    if save {
        let mut next = pane.applied.clone();
        next.inspector = pane.inspector_draft.settings.clone();
        pane.commit(next);
        pane.inspector_draft = Draft::new(&pane.applied.inspector);
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!pane.inspector_busy, egui::Button::new("Inspect now"))
            .clicked()
        {
            pane.inspect_now = true;
        }
        ui.label(&pane.inspector_status);
    });
    ui.weak("Inspect now uses saved settings, including the mode above.");
    ui.separator();
    ui.label("Corrections");
    egui::ScrollArea::vertical()
        .id_salt("inspector_corrections")
        .max_height(300.0)
        .show(ui, |ui| {
            if pane.inspector_corrections.is_empty() {
                ui.weak("No corrections recorded.");
            }
            for row in &pane.inspector_corrections {
                ui.push_id(row["id"].as_str().unwrap_or(""), |ui| {
                    ui.horizontal(|ui| {
                        let label = row["agent"]["label"].as_str().unwrap_or("Dwarf");
                        let action = row["action"]["kind"].as_str().unwrap_or("correction");
                        ui.label(format!("{label}: {}", action.replace('_', " ")));
                        if row["applied"] == true && row["undone_at_ms"].is_null() {
                            if ui.button("Undo").clicked() {
                                pane.inspector_undo = row["id"].as_str().map(str::to_owned);
                            }
                        } else {
                            ui.weak(
                                if row["undone_at_ms"].is_null() && row["mode"] == "dry_run" {
                                    "Dry run"
                                } else if !row["undone_at_ms"].is_null() {
                                    "Undone"
                                } else {
                                    "Not applied"
                                },
                            );
                        }
                    });
                    ui.weak(row["evidence"].as_str().unwrap_or(""));
                });
            }
        });
}
