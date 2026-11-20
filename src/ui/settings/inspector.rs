//! Inspection controls and the reversible correction history.
use super::{
    SettingsPane, form,
    king::{KingDraft, maintenance_model_picker},
    lorekeeper::agent_picker,
};
use crate::inspector::settings::{Mode, Settings};
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, space, ty};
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

    /// The settings a save writes: the model and effort come from the model picker's draft.
    pub fn value(&self) -> Settings {
        let model = self.model.settings.model.clone();
        let model = model.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| {
            if self.settings.agent == "claude" {
                "haiku".into()
            } else {
                String::new()
            }
        });
        Settings {
            model,
            effort: self.model.settings.effort.clone(),
            ..self.settings.clone()
        }
    }
}

pub(super) fn section(pane: &mut SettingsPane, ui: &mut egui::Ui) {
    let t = tokens::of(ui);
    let busy = pane.inspector_busy;
    let mut inspect = false;
    form::status_line(
        ui,
        busy.then_some(Tone::Info),
        &pane.inspector_status,
        "",
        |ui| {
            inspect = ui
                .add_enabled(
                    !busy,
                    kit::button(kit::Kind::Secondary, "Inspect now").small(),
                )
                .clicked();
        },
    );
    pane.inspect_now |= inspect;
    ui.add_space(space::LG);
    let draft = &mut pane.inspector_draft;
    form::card(ui, "inspector_settings", |ui| {
        form::row(ui, "Agent", None, |ui| {
            if agent_picker(ui, &mut draft.settings.agent) {
                draft.model.settings.effort = None;
                draft
                    .model
                    .pick((draft.settings.agent == "claude").then_some("haiku"));
            }
        });
        form::row(ui, "Model", None, |ui| {
            maintenance_model_picker(ui, "inspector", &mut draft.model, &draft.settings.agent)
        });
        form::row(ui, "Mode", None, |ui| {
            form::segmented(
                ui,
                &mut draft.settings.mode,
                &[(Mode::DryRun, "Dry run"), (Mode::Live, "Live")],
            )
        });
        form::toggle_row(ui, "Schedule", None, &mut draft.settings.enabled);
        form::row(ui, "Interval", None, |ui| {
            form::unit_field(ui, &mut draft.settings.interval_min, 1..=1440, " min")
        });
        form::row(ui, "Dwarves per pass", None, |ui| {
            form::unit_field(ui, &mut draft.settings.max_per_pass, 1..=100, "")
        });
    });
    form::note(
        ui,
        "Dry run records proposed changes. Live can correct local state and send limited \
         reporting nudges. Scheduling runs while Stronghold is open.",
    );
    form::note(
        ui,
        "Inspect now uses saved settings, including the mode above.",
    );
    form::group(ui, "Corrections");
    let mut undo = None;
    form::card(ui, "inspector_corrections", |ui| {
        egui::ScrollArea::vertical()
            .id_salt("inspector_corrections")
            .max_height(300.0)
            .show(ui, |ui| {
                if pane.inspector_corrections.is_empty() {
                    form::block(ui, |ui| {
                        kit::text(ui, "No corrections recorded.", ty::UI, t.p.text_tertiary);
                    });
                }
                for row in &pane.inspector_corrections {
                    ui.push_id(row["id"].as_str().unwrap_or(""), |ui| {
                        let label = row["agent"]["label"].as_str().unwrap_or("Dwarf");
                        let action = row["action"]["kind"].as_str().unwrap_or("correction");
                        let title = format!("{label}: {}", action.replace('_', " "));
                        let evidence = row["evidence"].as_str().unwrap_or("");
                        let help = (!evidence.is_empty()).then_some(evidence);
                        let undone = !row["undone_at_ms"].is_null();
                        form::row(ui, &title, help, |ui| {
                            if row["applied"] == true && !undone {
                                if kit::button(kit::Kind::Ghost, "Undo")
                                    .small()
                                    .show(ui)
                                    .clicked()
                                {
                                    undo = row["id"].as_str().map(str::to_owned);
                                }
                            } else if !undone && row["mode"] == "dry_run" {
                                kit::pill(ui, Tone::Warning, false, "Dry run");
                            } else {
                                let state = if undone { "Undone" } else { "Not applied" };
                                kit::pill(ui, Tone::Neutral, false, state);
                            }
                        });
                    });
                }
            });
    });
    if undo.is_some() {
        pane.inspector_undo = undo;
    }
}
