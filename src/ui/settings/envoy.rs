//! Envoy preferences and its immediate dry-run safety switch.

use eframe::egui;

use super::{SettingsPane, king, save_row};
use crate::envoy::settings::EnvoySettings;

pub(super) struct EnvoyDraft {
    settings: EnvoySettings,
    model: king::KingDraft,
    channels: String,
    owned_channels: String,
}

impl EnvoyDraft {
    pub(super) fn new(settings: &EnvoySettings) -> Self {
        Self {
            settings: settings.clone(),
            model: king::KingDraft::new(&crate::chat::settings::KingSettings {
                model: settings.model.clone(),
                ..Default::default()
            }),
            channels: settings.channels.join("\n"),
            owned_channels: settings.owned_channels.join("\n"),
        }
    }

    fn value(&self) -> EnvoySettings {
        EnvoySettings {
            poll_secs: self
                .settings
                .poll_secs
                .max(crate::envoy::settings::MIN_POLL_SECS),
            model: self.model.settings.normalized().model,
            channels: ids(&self.channels),
            owned_channels: ids(&self.owned_channels),
            fact_model: self.settings.fact_model.trim().to_owned(),
            user_id: self.settings.user_id.trim().to_owned(),
            github_owner: self.settings.github_owner.trim().to_owned(),
            ..self.settings.clone()
        }
    }
}

fn ids(text: &str) -> Vec<String> {
    text.split(['\n', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn fact_finder_rows(ui: &mut egui::Ui, draft: &mut EnvoyDraft) {
    let s = &mut draft.settings;
    ui.label("Fact-finder model");
    ui.text_edit_singleline(&mut s.fact_model).on_hover_text(
        "Model alias for fact-finders; haiku once Claude weekly quota passes the spawn threshold.",
    );
    ui.end_row();
    ui.label("Fact-finder effort");
    egui::ComboBox::from_id_salt("envoy_fact_effort")
        .selected_text(&s.fact_effort)
        .show_ui(ui, |ui| {
            for effort in crate::chat::settings::EFFORT_LEVELS {
                ui.selectable_value(&mut s.fact_effort, (*effort).into(), *effort);
            }
        });
    ui.end_row();
    ui.label("Fact-finder timeout (seconds)");
    ui.add(egui::DragValue::new(&mut s.fact_timeout_secs).range(30..=3600));
    ui.end_row();
    ui.label("Fact-finder max turns");
    ui.add(egui::DragValue::new(&mut s.fact_max_turns).range(1..=200));
    ui.end_row();
    ui.label("Fact-finder budget (cents)")
        .on_hover_text("Per-run spending cap; 0 turns it off.");
    ui.add(egui::DragValue::new(&mut s.fact_budget_cents).range(0..=10_000));
    ui.end_row();
    ui.label("Owned channels (IDs, one per line)").on_hover_text(crate::user::fill(
        "Channels that are {user}'s area, such as their alerts: events there count for triage and fact-finders even when nobody tags {user}.",
    ));
    ui.add(egui::TextEdit::multiline(&mut draft.owned_channels).desired_rows(2));
    ui.end_row();
}

pub(super) fn section(pane: &mut SettingsPane, ui: &mut egui::Ui, out: &mut super::PaneOutput) {
    ui.weak("Policies, fact-finder settings, owned channels, ask expiry and recheck, Slack write, and dry run ON apply when saved. Other changes apply on the next Start.");
    let draft = &mut pane.envoy_draft;
    egui::Grid::new("envoy_settings")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Agent");
            egui::ComboBox::from_id_salt("envoy_agent")
                .selected_text(&draft.settings.agent)
                .show_ui(ui, |ui| {
                    for agent in ["claude", "codex"] {
                        if ui
                            .selectable_value(&mut draft.settings.agent, agent.into(), agent)
                            .changed()
                        {
                            draft.model.pick(if agent == "claude" {
                                Some("sonnet")
                            } else {
                                None
                            });
                        }
                    }
                });
            ui.end_row();
            ui.label("Model");
            ui.push_id("envoy", |ui| {
                king::model_picker(ui, "envoy", &mut draft.model)
            });
            ui.end_row();
            ui.label("Poll interval (seconds)");
            ui.add(
                egui::DragValue::new(&mut draft.settings.poll_secs)
                    .range(crate::envoy::settings::MIN_POLL_SECS..=86400),
            );
            ui.end_row();
            ui.label("Channels (IDs, one per line)");
            ui.add(egui::TextEdit::multiline(&mut draft.channels).desired_rows(3));
            ui.end_row();
            ui.label(crate::user::fill("{user}'s Slack member id"))
                .on_hover_text(crate::user::fill(
                    "Whose mentions and DMs are pings to {user}. Slack's auth.test replaces it at start.",
                ));
            ui.text_edit_singleline(&mut draft.settings.user_id);
            ui.end_row();
            ui.label("GitHub owner")
                .on_hover_text("Owner of the repos Slack names as repo#N, used to look up their PR branches; empty turns the lookup off.");
            ui.text_edit_singleline(&mut draft.settings.github_owner);
            ui.end_row();
            ui.label("Fresh context after quiet (seconds)")
                .on_hover_text("A batch typed after this much quiet starts from a cleared context; 0 clears before every batch. Bursts share one context.");
            ui.add(egui::DragValue::new(&mut draft.settings.fresh_after_secs).range(0..=86400));
            ui.end_row();
            ui.label("Reset after events")
                .on_hover_text("Clear the context at the next idle point once this many events went into it; 0 turns the guard off.");
            ui.add(egui::DragValue::new(&mut draft.settings.reset_after_events).range(0..=10_000));
            ui.end_row();
            ui.label("Reset after tokens")
                .on_hover_text("Clear the context at the next idle point once the last turn's context passed this many tokens; 0 turns the guard off.");
            ui.add(
                egui::DragValue::new(&mut draft.settings.reset_after_tokens)
                    .range(0..=1_000_000)
                    .speed(1_000),
            );
            ui.end_row();
            fact_finder_rows(ui, draft);
        });
    ui.separator();
    ui.strong("Sources");
    source_rows(
        ui,
        &mut draft.settings,
        super::gmail::connected(&pane.mcp_auth),
    );
    super::gmail::section(ui, &mut pane.mcp_auth, &mut pane.gmail);
    ui.separator();
    ui.strong("Asks");
    egui::Grid::new("envoy_ask_settings")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Expire idle asks after").on_hover_text(
                "Days without activity before an open Envoy ask moves to Reports → Expired. 0 = never.",
            );
            ui.add(
                egui::DragValue::new(&mut draft.settings.ask_idle_days)
                    .range(0..=365)
                    .suffix(" days"),
            );
            ui.end_row();
            ui.label("Daily recheck (local hour)")
                .on_hover_text("Once a day from this hour, when asks are open, the Envoy rereads their threads and closes the answered or moot ones. A recheck missed while Stronghold was closed runs at the next chance.");
            ui.horizontal(|ui| {
                ui.checkbox(&mut draft.settings.ask_recheck, "");
                ui.add_enabled(
                    draft.settings.ask_recheck,
                    egui::DragValue::new(&mut draft.settings.ask_recheck_hour)
                        .range(0..=23)
                        .suffix(":00"),
                );
            });
            ui.end_row();
        });
    ui.separator();
    ui.strong("Approval policies");
    approval_rows(ui, &mut draft.settings);
    ui.weak("Other destinations: exact destination, then dm, then *. Commitments always require approval.");
    let mut remove = None;
    for (i, policy) in draft.settings.policies.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut policy.destination).desired_width(120.0));
                let mut auto = matches!(
                    policy.mode,
                    crate::envoy::settings::ApprovalMode::Auto { .. }
                );
                if ui.checkbox(&mut auto, "Auto").changed() {
                    policy.mode = if auto {
                        crate::envoy::settings::ApprovalMode::Auto { veto_secs: 120 }
                    } else {
                        crate::envoy::settings::ApprovalMode::Approve
                    };
                }
                if let crate::envoy::settings::ApprovalMode::Auto { veto_secs } = &mut policy.mode {
                    ui.add(
                        egui::DragValue::new(veto_secs)
                            .range(0..=86400)
                            .suffix("s veto"),
                    );
                }
                if ui.button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        draft.settings.policies.remove(i);
    }
    if ui.button("Add policy").clicked() {
        draft
            .settings
            .policies
            .push(crate::envoy::settings::Policy {
                destination: "*".into(),
                mode: Default::default(),
            });
    }
    ui.checkbox(
        &mut draft.settings.dry_run,
        "Dry run (record approvals and relays without sending)",
    );
    if !draft.settings.dry_run {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Live mode: approved drafts post to Slack and relays reach agents.",
        );
    }
    if draft.settings.agent == "codex" {
        ui.weak("Codex Envoy starts are unavailable: its MCP tool restrictions are not supported. Choose Claude.");
    }
    let changed = draft.value() != pane.applied.envoy;
    let (save, revert) = save_row(ui, pane, changed, "Save Envoy settings");
    if revert {
        pane.envoy_draft = EnvoyDraft::new(&pane.applied.envoy);
    }
    if save {
        out.envoy = pane.save_envoy();
    }
}

impl SettingsPane {
    /// Adds `sender` (an address or `@domain`) to Gmail's allow list and saves it, keeping the
    /// pane's unsaved edits. `None` when there is nothing to add.
    pub fn allow_gmail_sender(&mut self, sender: &str) -> Option<EnvoySettings> {
        let sender = sender.trim().to_ascii_lowercase();
        if sender.is_empty() || self.applied.envoy.sources.gmail.allow.contains(&sender) {
            return None;
        }
        let mut next = self.applied.clone();
        next.envoy.sources.gmail.allow.push(sender.clone());
        self.commit(next);
        let draft = &mut self.envoy_draft.settings.sources.gmail.allow;
        if !draft.contains(&sender) {
            draft.push(sender);
        }
        Some(self.applied.envoy.clone())
    }

    fn save_envoy(&mut self) -> Option<EnvoySettings> {
        let settings = self.envoy_draft.value();
        if let Err(e) = settings.validate_policies() {
            self.message = Some((true, e));
            return None;
        }
        if let Some(model) = &settings.model
            && !crate::spawn::valid_model(model)
        {
            self.message = Some((true, "Invalid model ID".into()));
            return None;
        }
        let mut next = self.applied.clone();
        next.envoy = settings;
        self.commit(next);
        self.envoy_draft = EnvoyDraft::new(&self.applied.envoy);
        Some(self.applied.envoy.clone())
    }
}

/// What the Envoy may write to, per source. Gmail can be turned on once it is connected, and off
/// at any time.
pub fn source_rows(ui: &mut egui::Ui, settings: &mut EnvoySettings, gmail_connected: bool) {
    egui::Grid::new("envoy_sources")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Slack");
            ui.checkbox(&mut settings.sources.slack.write, "Envoy can write to Slack")
                .on_hover_text(crate::user::fill("Turning this off holds pending Slack drafts and refuses new drafts, routes and approvals until it's back on. The Envoy still reads, triages and asks {user}."));
            ui.end_row();
            ui.label("Gmail");
            ui.horizontal(|ui| {
                ui.weak("Read only");
                let enabled = &mut settings.sources.gmail.enabled;
                ui.add_enabled(
                    gmail_connected || *enabled,
                    egui::Checkbox::new(enabled, "Enabled"),
                )
                .on_disabled_hover_text("Connect Gmail first");
            });
            ui.end_row();
        });
}

/// The ruling and the automatic-send and fact-finder switches.
pub fn approval_rows(ui: &mut egui::Ui, settings: &mut EnvoySettings) {
    ui.checkbox(&mut settings.ruling, "Ruling: auto-send routine messages")
        .on_hover_text(crate::user::fill("Replies to coworkers and their agents, and dwarves' asks in #agent-comms or in a thread their request already posted in, send after a veto window. Turning this off cancels pending ruling sends immediately when saved."));
    ui.weak(crate::user::fill("Still waits for {user}: commitments, decisions or opinions in their name, anything outside the company, and anything sensitive or uncertain."));
    auto_reply_checkbox(ui, settings);
    covered(ui, settings);
    ui.checkbox(&mut settings.fact_finders, "Fact-finders")
        .on_hover_text("Lets the Envoy start read-only helpers that look facts up in code, PRs, tickets, logs, metrics and Slack. Turning this off stops running ones when saved.");
    ui.checkbox(&mut settings.auto_agent_facts, "Auto-send dwarves' asks in #agent-comms")
        .on_hover_text("Verbatim factual reach_out asks from dwarves use a 15-second veto window in #agent-comms. Replies use the separate factual-answer gate. Commitments and asks requested by the user require approval.");
    if settings.ruling {
        ui.weak("Used for asks the ruling doesn't send.");
    }
}

fn covered(ui: &mut egui::Ui, settings: &EnvoySettings) {
    if settings.ruling {
        ui.weak("Covered by the ruling.");
    }
}

pub fn auto_reply_checkbox(ui: &mut egui::Ui, settings: &mut EnvoySettings) {
    ui.checkbox(&mut settings.auto_reply_facts, "Auto-send factual answers")
        .on_hover_text("Checked factual answers to internal coworkers and bots addressed to you can send after a veto window. Never sends commitments, offers, opinions, sensitive information or replies to external users. Turning this off cancels pending automatic replies immediately when saved.");
}

impl SettingsPane {
    pub fn turn_off_auto_reply(&mut self) -> EnvoySettings {
        let mut next = self.applied.clone();
        next.envoy.auto_reply_facts = false;
        next.envoy.ruling = false;
        next.envoy.auto_agent_facts = false;
        next.envoy.fact_finders = false;
        self.commit(next);
        self.envoy_draft = EnvoyDraft::new(&self.applied.envoy);
        self.applied.envoy.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_preserves_other_sections() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut pane = SettingsPane::load(Some(path.clone()));
        pane.envoy_draft.settings.agent = "codex".into();
        pane.envoy_draft.settings.dry_run = false;
        pane.envoy_draft.settings.auto_agent_facts = false;
        pane.envoy_draft.settings.ruling = false;
        pane.envoy_draft.settings.poll_secs = 30;
        pane.envoy_draft.settings.sources.slack.write = false;
        pane.envoy_draft.channels = " C_TEST \n C_OTHER\n".into();
        pane.envoy_draft.model.pick_custom("test-model");
        let applied = pane.save_envoy().unwrap();
        assert_eq!(&applied, pane.envoy());
        let loaded = SettingsPane::load(Some(path));
        assert_eq!(loaded.envoy(), pane.envoy());
        assert_eq!(loaded.envoy().channels, ["C_TEST", "C_OTHER"]);
        assert_eq!(loaded.envoy().model.as_deref(), Some("test-model"));
        assert_eq!(loaded.king(), pane.king());
        assert!(!loaded.envoy().dry_run);
        assert!(!loaded.envoy().auto_agent_facts);
        assert!(!loaded.envoy().ruling);
        assert!(!loaded.envoy().sources.slack.write);
    }

    #[test]
    fn an_allowed_sender_survives_the_panes_next_save_and_keeps_its_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut pane = SettingsPane::load(Some(path.clone()));
        pane.envoy_draft.settings.ruling = false;
        assert!(pane.allow_gmail_sender("  Avery@Example.org ").is_some());
        assert_eq!(pane.allow_gmail_sender("avery@example.org"), None, "once");
        assert_eq!(pane.allow_gmail_sender("  "), None);
        assert!(!pane.envoy_draft.settings.ruling, "an unsaved edit stays");
        assert_eq!(
            crate::whip::Settings::load_from(&path)
                .settings
                .envoy
                .sources
                .gmail
                .allow,
            ["avery@example.org"],
            "saved at once"
        );
        let saved = pane.save_envoy().unwrap();
        assert_eq!(saved.sources.gmail.allow, ["avery@example.org"]);
        assert!(!saved.ruling);
    }

    #[test]
    fn the_kill_switch_turns_off_every_automatic_send() {
        let dir = tempfile::tempdir().unwrap();
        let mut pane = SettingsPane::load(Some(dir.path().join("settings.json")));
        assert!(pane.envoy().ruling && pane.envoy().auto_agent_facts);
        let off = pane.turn_off_auto_reply();
        assert!(!off.ruling && !off.auto_reply_facts && !off.auto_agent_facts);
        assert!(!off.fact_finders);
        assert!(
            !SettingsPane::load(Some(dir.path().join("settings.json")))
                .envoy()
                .ruling
        );
    }

    #[test]
    fn draft_cannot_save_a_poll_interval_below_thirty() {
        let mut draft = EnvoyDraft::new(&EnvoySettings::default());
        draft.settings.poll_secs = 1;
        assert_eq!(draft.value().poll_secs, 30);
    }
}
