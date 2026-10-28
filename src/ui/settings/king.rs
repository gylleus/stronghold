//! The King section: his model and effort (saving restarts his `claude` process on the same
//! conversation), auto mode, speaking his replies aloud, and the default model and effort of
//! the dwarves he (or the user) spawns.

use eframe::egui;

use super::{PaneOutput, SettingsPane, save_row};
use crate::chat::config::MODEL_ENV;
use crate::chat::settings::{EFFORT_LEVELS, KingSettings, MODEL_ALIASES, MODEL_IDS};
use crate::spawn::Agent;

/// Label of the "no `--model`" / "no `--effort`" choice.
pub const CLI_DEFAULT: &str = "Default (CLI default)";
/// Label of the free-text model choice.
pub const CUSTOM: &str = "Custom…";

/// What the King section shows about the running chat.
#[derive(Debug, Clone, Copy, Default)]
pub struct KingStatus<'a> {
    pub auto_mode: bool,
    /// The model the chat header shows (from the CLI's `system/init`, or the one requested).
    pub running_model: Option<&'a str>,
    /// `STRONGHOLD_CHAT_MODEL`, when set: it wins over the saved model.
    pub env_model: Option<&'a str>,
}

/// The edited King settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct KingDraft {
    pub(super) settings: KingSettings,
    /// "Custom…" is picked: the model comes from `custom_text`.
    pub(super) custom: bool,
    custom_text: String,
}

impl KingDraft {
    pub(super) fn new(saved: &KingSettings) -> Self {
        let model = saved.model.as_deref();
        let custom = model.is_some_and(|m| !is_listed(m));
        Self {
            settings: saved.clone(),
            custom,
            custom_text: if custom {
                model.unwrap_or_default().to_owned()
            } else {
                String::new()
            },
        }
    }

    /// Picks a listed model (`None`: the CLI default).
    pub(super) fn pick(&mut self, model: Option<&str>) {
        self.custom = false;
        self.settings.model = model.map(str::to_owned);
    }

    /// Picks "Custom…" with `text`.
    pub(super) fn pick_custom(&mut self, text: &str) {
        self.custom = true;
        self.custom_text = text.to_owned();
        self.settings.model = Some(text.to_owned());
    }
}

fn is_listed(model: &str) -> bool {
    MODEL_ALIASES.contains(&model) || MODEL_IDS.contains(&model)
}

pub(super) fn section(
    pane: &mut SettingsPane,
    ui: &mut egui::Ui,
    status: &KingStatus<'_>,
    out: &mut PaneOutput,
) {
    ui.label("The King is the Claude Code session behind the chat.");
    ui.add_space(4.0);
    egui::Grid::new("king_settings")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Model");
            model_picker(ui, "king", &mut pane.king_draft);
            ui.end_row();

            ui.label("Effort");
            effort_picker(ui, "king", &mut pane.king_draft.settings.effort);
            ui.end_row();

            ui.label("Running");
            ui.label(status.running_model.unwrap_or("CLI default"))
                .on_hover_text("As the chat header shows it; the CLI reports the full model id with its next reply");
            ui.end_row();
        });
    if let Some(env) = status.env_model {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "Overridden by env: {MODEL_ENV}={env}. The King runs {env}; the model above \
                 applies once the variable is unset."
            ),
        );
    }

    let changed = pane.king_draft.settings.normalized() != pane.applied.king;
    let (save, revert) = save_row(ui, pane, changed, "Save and restart the King");
    if revert {
        pane.king_draft = KingDraft::new(&pane.applied.king);
    }
    if save {
        out.king = pane.save_king();
    }
    ui.weak("Saving restarts his claude process and resumes the same conversation.");

    ui.separator();
    dwarves_section(pane, ui, out);

    ui.separator();
    let mut auto = status.auto_mode;
    if ui
        .checkbox(&mut auto, "Auto mode: his actions run without asking")
        .on_hover_text("The same switch as Auto in the chat header; applies at once")
        .changed()
    {
        out.auto_mode = Some(auto);
    }
    let mut speak = pane.voice().speak_replies;
    if ui
        .checkbox(&mut speak, "Speak replies")
        .on_hover_text("Read every reply aloud with his voice; applies at once")
        .changed()
    {
        out.voice = Some(pane.set_speak_replies(speak));
    }
    ui.weak(format!(
        "Replies to voice messages (hold {}) are always spoken. Voice, speed and the models \
         are in the Voice section.",
        pane.voice().talk_hotkey_label()
    ));
}

/// Defaults for new sessions, coordinators and workers, shared with `spawn_session`.
fn dwarves_section(pane: &mut SettingsPane, ui: &mut egui::Ui, out: &mut PaneOutput) {
    ui.strong("Dwarves");
    ui.label(
        "The default agent for new sessions, workers and coordinators. Explicit spawn choices \
         win. Each agent keeps its own model and effort defaults.",
    );
    ui.add_space(4.0);
    egui::Grid::new("dwarves_settings")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Default agent");
            ui.horizontal(|ui| {
                for agent in Agent::ALL {
                    ui.radio_value(&mut pane.dwarves_agent_draft, agent, agent.label());
                }
            });
            ui.end_row();
            if pane.dwarves_agent_draft == Agent::Claude {
                ui.label("Model");
                model_picker(ui, "dwarves", &mut pane.dwarves_draft);
                ui.end_row();

                ui.label("Effort");
                effort_picker(ui, "dwarves", &mut pane.dwarves_draft.settings.effort);
                ui.end_row();
            } else {
                ui.label("Model");
                let draft = &mut pane.dwarves_codex_draft;
                crate::ui::codex_model::picker(ui, "dwarves", &mut draft.model, &mut draft.effort);
                ui.end_row();
            }
        });
    let changed = pane.dwarves_draft.settings.normalized() != pane.applied.dwarves.as_king()
        || pane.dwarves_agent_draft != pane.applied.spawn.default_agent
        || pane.dwarves_codex_draft.normalized() != pane.applied.dwarves.codex;
    let (save, revert) = save_row(ui, pane, changed, "Save for new dwarves");
    if revert {
        pane.dwarves_draft = KingDraft::new(&pane.applied.dwarves.as_king());
        pane.dwarves_agent_draft = pane.applied.spawn.default_agent;
        pane.dwarves_codex_draft = pane.applied.dwarves.codex.clone();
    }
    if save {
        out.dwarves = pane.save_dwarves();
    }
    ui.weak(format!(
        "Saved default: {} — {}.",
        pane.applied.spawn.default_agent.label(),
        if pane.applied.spawn.default_agent == Agent::Claude {
            pane.applied.dwarves.describe()
        } else {
            pane.applied
                .dwarves
                .codex
                .model
                .clone()
                .unwrap_or_else(|| "Codex default".into())
        }
    ));
    ui.weak("With Claude selected, the quota rule in General can switch workers to Codex and coordinators to Sonnet at medium effort. With Codex selected, both stay on Codex.");
}

/// `id` keeps the King's and the dwarves' combo boxes apart on one screen.
pub(super) fn model_picker(ui: &mut egui::Ui, id: &str, draft: &mut KingDraft) {
    ui.vertical(|ui| {
        let selected = if draft.custom {
            CUSTOM.to_owned()
        } else {
            draft
                .settings
                .model
                .clone()
                .unwrap_or_else(|| CLI_DEFAULT.to_owned())
        };
        egui::ComboBox::from_id_salt(format!("{id}_model"))
            .selected_text(selected)
            .width(220.0)
            .show_ui(ui, |ui| {
                let current = (!draft.custom).then(|| draft.settings.model.clone());
                if ui
                    .selectable_label(current == Some(None), CLI_DEFAULT)
                    .clicked()
                {
                    draft.pick(None);
                }
                ui.separator();
                ui.weak("Aliases (latest of each family)");
                for (i, list) in [MODEL_ALIASES, MODEL_IDS].into_iter().enumerate() {
                    if i == 1 {
                        ui.separator();
                        ui.weak("Model ids");
                    }
                    for model in list {
                        let on = current.as_ref().and_then(|m| m.as_deref()) == Some(*model);
                        if ui.selectable_label(on, *model).clicked() {
                            draft.pick(Some(model));
                        }
                    }
                }
                ui.separator();
                if ui.selectable_label(draft.custom, CUSTOM).clicked() {
                    let text = draft.custom_text.clone();
                    draft.pick_custom(&text);
                }
            });
        if draft.custom {
            let mut text = draft.custom_text.clone();
            let edit = egui::TextEdit::singleline(&mut text)
                .hint_text("e.g. claude-opus-5-5")
                .desired_width(220.0);
            if ui.add(edit).changed() {
                draft.pick_custom(&text);
            }
        }
    });
}

/// Codex accepts an optional model id; Claude's aliases aren't Codex choices.
pub(super) fn maintenance_model_picker(
    ui: &mut egui::Ui,
    id: &str,
    draft: &mut KingDraft,
    agent: &str,
) {
    if agent != "codex" {
        model_picker(ui, id, draft);
        return;
    }
    crate::ui::codex_model::picker(
        ui,
        id,
        &mut draft.settings.model,
        &mut draft.settings.effort,
    );
}

fn effort_picker(ui: &mut egui::Ui, id: &str, effort: &mut Option<String>) {
    egui::ComboBox::from_id_salt(format!("{id}_effort"))
        .selected_text(effort.clone().unwrap_or_else(|| CLI_DEFAULT.to_owned()))
        .width(220.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(effort.is_none(), CLI_DEFAULT).clicked() {
                *effort = None;
            }
            for level in EFFORT_LEVELS {
                if ui
                    .selectable_label(effort.as_deref() == Some(*level), *level)
                    .clicked()
                {
                    *effort = Some((*level).to_owned());
                }
            }
        });
}

/// Reuse the Claude settings picker in the spawn dialog, including its custom editor state.
pub(crate) fn spawn_model_picker(
    ui: &mut egui::Ui,
    model: &mut Option<String>,
    effort: &mut Option<String>,
) {
    let id = ui.make_persistent_id("spawn_claude_draft");
    let settings = KingSettings {
        model: model.clone(),
        effort: effort.clone(),
    };
    let mut draft = ui
        .data_mut(|d| d.get_temp::<KingDraft>(id))
        .unwrap_or_else(|| KingDraft::new(&settings));
    if draft.settings.normalized() != settings.normalized() {
        draft = KingDraft::new(&settings);
    }
    ui.vertical(|ui| {
        model_picker(ui, "spawn", &mut draft);
        effort_picker(ui, "spawn", &mut draft.settings.effort);
    });
    *model = draft.settings.model.clone();
    *effort = draft.settings.effort.clone();
    ui.data_mut(|d| d.insert_temp(id, draft));
}
