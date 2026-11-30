//! The King section: his model and effort (saving restarts his `claude` process on the same
//! conversation), auto mode, speaking his replies aloud, and the default model and effort of
//! the dwarves he (or the user) spawns.

use eframe::egui;

use super::{PaneOutput, SettingsPane, form};
use crate::chat::config::MODEL_ENV;
use crate::chat::settings::{EFFORT_LEVELS, KingSettings, MODEL_ALIASES, MODEL_IDS};
use crate::spawn::Agent;
use crate::ui::kit;
use crate::ui::tokens::Tone;

/// Label of the "no `--model`" / "no `--effort`" choice.
pub const CLI_DEFAULT: &str = "Default (CLI default)";
/// Label of the free-text model choice.
pub const CUSTOM: &str = "Custom…";
const PICKER_WIDTH: f32 = 220.0;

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
    form::card(ui, "king", |ui| {
        form::row(
            ui,
            "Model",
            Some("Saving restarts his claude process and resumes the same conversation."),
            |ui| model_picker(ui, "king", &mut pane.king_draft),
        );
        form::row(ui, "Effort", None, |ui| {
            effort_picker(ui, "king", &mut pane.king_draft.settings.effort)
        });
        form::row(ui, "Running", None, |ui| {
            form::value(ui, status.running_model.unwrap_or("CLI default")).on_hover_text(
                "As the chat header shows it; the CLI reports the full model id with its next \
                 reply",
            );
        });
    });
    if let Some(env) = status.env_model {
        form::callout(
            ui,
            Tone::Warning,
            &format!(
                "Overridden by env: {MODEL_ENV}={env}. The King runs {env}; the model above \
                 applies once the variable is unset."
            ),
        );
    }

    form::group(ui, "Dwarves");
    dwarves_section(pane, ui);

    form::group(ui, "Chat");
    form::card(ui, "king_chat", |ui| {
        let mut auto = status.auto_mode;
        if form::toggle_row(
            ui,
            "Auto mode",
            Some("His actions run without asking."),
            &mut auto,
        )
        .on_hover_text("The same switch as Auto in the chat header; applies at once")
        .changed()
        {
            out.auto_mode = Some(auto);
        }
        let mut speak = pane.voice().speak_replies;
        if form::toggle_row(ui, "Speak replies", None, &mut speak)
            .on_hover_text("Read every reply aloud with his voice; applies at once")
            .changed()
        {
            out.voice = Some(pane.set_speak_replies(speak));
        }
    });
    form::note(
        ui,
        &format!(
            "Replies to voice messages (hold {}) are always spoken. Voice, speed and the models \
             are in the Voice section.",
            pane.voice().talk_hotkey_label()
        ),
    );
}

/// Defaults for new sessions, coordinators and workers, shared with `spawn_session`.
fn dwarves_section(pane: &mut SettingsPane, ui: &mut egui::Ui) {
    form::card(ui, "king_dwarves", |ui| {
        form::row(ui, "Default agent", None, |ui| {
            let items = Agent::ALL.map(|a| (a, a.label()));
            form::segmented(ui, &mut pane.dwarves_agent_draft, &items);
        });
        if pane.dwarves_agent_draft == Agent::Claude {
            form::row(ui, "Model", None, |ui| {
                model_picker(ui, "dwarves", &mut pane.dwarves_draft)
            });
            form::row(ui, "Effort", None, |ui| {
                effort_picker(ui, "dwarves", &mut pane.dwarves_draft.settings.effort)
            });
        } else {
            form::row(ui, "Model", None, |ui| {
                let draft = &mut pane.dwarves_codex_draft;
                crate::ui::codex_model::picker(ui, "dwarves", &mut draft.model, &mut draft.effort);
            });
        }
    });
    form::note(
        ui,
        "The default agent for new sessions, workers and coordinators. Explicit spawn choices \
         win. Each agent keeps its own model and effort defaults.",
    );
    form::note(
        ui,
        &format!(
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
        ),
    );
    form::note(
        ui,
        "With Claude selected, the quota rule in General can switch workers to Codex and \
         coordinators to Sonnet at medium effort. With Codex selected, both stay on Codex.",
    );
}

/// `id` keeps the King's and the dwarves' combo boxes apart on one screen.
pub(super) fn model_picker(ui: &mut egui::Ui, id: &str, draft: &mut KingDraft) {
    /// A choice in the list; the custom text lives in the draft.
    #[derive(Clone, Copy, PartialEq)]
    enum Pick {
        Default,
        Listed(&'static str),
        Custom,
    }
    ui.vertical(|ui| {
        let mut pick = match (&draft.settings.model, draft.custom) {
            (_, true) => Pick::Custom,
            (None, false) => Pick::Default,
            (Some(m), false) => MODEL_ALIASES
                .iter()
                .chain(MODEL_IDS)
                .find(|listed| **listed == m.as_str())
                .map_or(Pick::Custom, |listed| Pick::Listed(listed)),
        };
        let aliases: Vec<_> = MODEL_ALIASES
            .iter()
            .map(|m| (Pick::Listed(m), *m))
            .collect();
        let ids: Vec<_> = MODEL_IDS.iter().map(|m| (Pick::Listed(m), *m)).collect();
        let groups: [(&str, &[(Pick, &str)]); 4] = [
            ("", &[(Pick::Default, CLI_DEFAULT)]),
            ("Aliases (latest of each family)", &aliases),
            ("Model ids", &ids),
            ("", &[(Pick::Custom, CUSTOM)]),
        ];
        if kit::select_groups(
            ui,
            format!("{id}_model"),
            PICKER_WIDTH,
            &mut pick,
            &groups,
            "",
        ) {
            match pick {
                Pick::Default => draft.pick(None),
                Pick::Listed(m) => draft.pick(Some(m)),
                Pick::Custom => {
                    let text = draft.custom_text.clone();
                    draft.pick_custom(&text);
                }
            }
        }
        if draft.custom {
            let mut text = draft.custom_text.clone();
            if kit::field(&mut text, "e.g. claude-opus-5-5")
                .width(PICKER_WIDTH)
                .show(ui)
                .changed()
            {
                draft.pick_custom(&text);
            }
        }
    });
}

/// The model a maintenance agent saves: the picked one, else `claude_default` for Claude and
/// none (the CLI's default) for Codex.
pub(super) fn maintenance_model(draft: &KingDraft, agent: &str, claude_default: &str) -> String {
    let picked = draft.settings.model.clone();
    picked.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| {
        if agent == "claude" {
            claude_default.into()
        } else {
            String::new()
        }
    })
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
    let mut options = vec![(None, CLI_DEFAULT)];
    options.extend(EFFORT_LEVELS.iter().map(|l| (Some((*l).to_owned()), *l)));
    kit::select(ui, format!("{id}_effort"), PICKER_WIDTH, effort, &options);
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
