//! The Settings window: a section list on the left (King, Envoy, Whip, Notifications, Voice,
//! Keyboard, Art, General) and the
//! chosen section's form. It owns the settings file: every save writes the whole file with the
//! edited section replaced. Opened from the top bar's gear, the palette's "Settings…" and ⌘,;
//! the "Whip…" button and "Whip settings…" open it on the Whip section.

pub mod art;
pub mod envoy;
pub mod general;
pub mod gmail;
pub mod inspector;
pub mod keyboard;
pub mod king;
pub mod lorekeeper;
pub mod mcp_servers;
pub mod notifications;
pub mod voice;
pub mod whip;
pub mod worktrees;

use std::path::PathBuf;

use eframe::egui::{self, RichText};

use crate::chat::settings::KingSettings;
use crate::notify::{NotifySettings, Severity, Sound};
use crate::spawn::{DwarfSettings, SpawnSettings};
use crate::voice::settings::VoiceSettings;
use crate::whip::{Settings, WhipSettings, WhipStatus};

pub use general::GeneralInfo;
pub use king::KingStatus;
pub use notifications::NotifyStatus;
pub use voice::{ModelStatus, VoiceModel, VoiceStatus};

/// A section of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    King,
    Envoy,
    McpServers,
    Lorekeeper,
    Inspector,
    Whip,
    Notifications,
    Voice,
    Keyboard,
    Art,
    Worktrees,
    General,
}

impl Section {
    pub const ALL: [Section; 12] = [
        Section::King,
        Section::Envoy,
        Section::McpServers,
        Section::Lorekeeper,
        Section::Inspector,
        Section::Whip,
        Section::Notifications,
        Section::Voice,
        Section::Keyboard,
        Section::Art,
        Section::Worktrees,
        Section::General,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::King => "King",
            Section::Envoy => "Envoy",
            Section::McpServers => "MCP servers",
            Section::Lorekeeper => "Lorekeeper",
            Section::Inspector => "Inspector",
            Section::Whip => "Whip",
            Section::Notifications => "Notifications",
            Section::Voice => "Voice",
            Section::Keyboard => "Keyboard",
            Section::Art => "Art",
            Section::Worktrees => "Worktrees",
            Section::General => "General",
        }
    }
}

/// What the window shows besides the settings themselves.
pub struct PaneContext<'a> {
    pub whip_status: &'a WhipStatus,
    pub now_ms: i64,
    pub king: KingStatus<'a>,
    /// Paths and versions for the General section.
    pub general: &'a GeneralInfo,
    /// Voices and speech model states for the Voice section.
    pub voice: VoiceStatus<'a>,
    /// Delivery state and sound names for the Notifications section.
    pub notify: NotifyStatus<'a>,
    pub cleanup: worktrees::Status<'a>,
}

/// What the user changed this frame.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PaneOutput {
    /// Run the automatic cleanup policy once, regardless of the schedule switch.
    pub run_cleanup: bool,
    /// Saved Envoy preferences; safety ON also applies to the current session.
    pub envoy: Option<crate::envoy::settings::EnvoySettings>,
    /// Saved whip settings.
    pub whip: Option<WhipSettings>,
    /// Saved King settings (the King restarts when his model or effort changed).
    pub king: Option<KingSettings>,
    /// Saved default model and effort of new dwarves (applies to the next spawn).
    pub dwarves: Option<DwarfSettings>,
    /// The King's auto mode switch was flipped (applies at once, like the chat header's).
    pub auto_mode: Option<bool>,
    /// Saved voice settings (from the Voice section, or the King's "Speak replies").
    pub voice: Option<VoiceSettings>,
    /// "Test voice": speak a sample with these (unsaved) settings.
    pub test_voice: Option<VoiceSettings>,
    /// A speech model's download button.
    pub download: Option<VoiceModel>,
    /// "Whip all stalled now" was clicked.
    pub whip_stalled: bool,
    /// Saved notification settings.
    pub notifications: Option<NotifySettings>,
    /// A sound's "Test": play it at this volume (percent).
    pub test_sound: Option<(Sound, u8)>,
    /// "Send a test notification" of this severity, delivered with these (unsaved) settings.
    pub test_notification: Option<(Severity, NotifySettings)>,
}

/// Window state: the applied settings, a draft per section and the file they live in.
pub struct SettingsPane {
    pub open: bool,
    pub mcp_servers: crate::mcp_servers::Runtime,
    pub mcp_auth: crate::mcp_auth::ui::Runtime,
    mcp_visible: bool,
    pub section: Section,
    /// Settings as loaded or last saved.
    applied: Settings,
    path: Option<PathBuf>,
    /// Result of the last load or save: `(is_error, text)`.
    message: Option<(bool, String)>,
    whip_draft: WhipSettings,
    king_draft: king::KingDraft,
    dwarves_draft: king::KingDraft,
    dwarves_codex_draft: KingSettings,
    dwarves_agent_draft: crate::spawn::Agent,
    voice_draft: VoiceSettings,
    keyboard_draft: crate::ui::keys::bindings::Settings,
    bindings: crate::ui::keys::bindings::Bindings,
    notify_draft: NotifySettings,
    envoy_draft: envoy::EnvoyDraft,
    gmail: gmail::Gmail,
    lorekeeper_draft: lorekeeper::Draft,
    pub run_lorekeeper: bool,
    pub lorekeeper_busy: bool,
    pub lorekeeper_last: Option<crate::schedule::Run>,
    pub lorekeeper_error: Option<String>,
    pub lorekeeper_drain: Option<String>,
    pub lorekeeper_draining: bool,
    pub stop_lorekeeper_drain: bool,
    inspector_draft: inspector::Draft,
    pub inspect_now: bool,
    pub inspector_undo: Option<String>,
    pub inspector_corrections: Vec<serde_json::Value>,
    pub inspector_status: String,
    pub inspector_busy: bool,
    /// The General section's name field.
    user_draft: String,
    palette_editor: art::PaletteEditor,
    /// "Whip all stalled now" was clicked; see [`SettingsPane::take_whip_stalled`].
    whip_stalled: bool,
}

impl SettingsPane {
    /// Loads the settings from `path` (defaults when `None` or missing).
    pub fn load(path: Option<PathBuf>) -> Self {
        let (applied, message) = match &path {
            Some(p) => {
                let loaded = Settings::load_from(p);
                (loaded.settings, loaded.warning.map(|w| (true, w)))
            }
            None => (
                Settings::default(),
                Some((true, "no config directory; settings are not saved".into())),
            ),
        };
        Self {
            open: false,
            mcp_servers: crate::mcp_servers::Runtime::default(),
            mcp_auth: crate::mcp_auth::ui::Runtime::default(),
            mcp_visible: false,
            section: Section::default(),
            whip_draft: applied.whip.clone(),
            king_draft: king::KingDraft::new(&applied.king),
            dwarves_draft: king::KingDraft::new(&applied.dwarves.as_king()),
            dwarves_codex_draft: applied.dwarves.codex.clone(),
            dwarves_agent_draft: applied.spawn.default_agent,
            voice_draft: applied.voice.clone(),
            keyboard_draft: applied.keyboard.clone(),
            bindings: applied
                .keyboard
                .compile(&applied.voice.talk_hotkey)
                .unwrap_or_default(),
            notify_draft: applied.notifications.clone(),
            envoy_draft: envoy::EnvoyDraft::new(&applied.envoy),
            gmail: gmail::Gmail::default(),
            lorekeeper_draft: lorekeeper::Draft::new(&applied.lorekeeper),
            run_lorekeeper: false,
            lorekeeper_busy: false,
            lorekeeper_last: None,
            lorekeeper_error: None,
            lorekeeper_drain: None,
            lorekeeper_draining: false,
            stop_lorekeeper_drain: false,
            inspector_draft: inspector::Draft::new(&applied.inspector),
            inspect_now: false,
            inspector_undo: None,
            inspector_corrections: vec![],
            inspector_status: String::new(),
            inspector_busy: false,
            user_draft: applied.user.name.clone().unwrap_or_default(),
            palette_editor: art::PaletteEditor::load(
                path.as_ref().map(|p| p.with_file_name("palettes.json")),
            ),
            applied,
            path,
            message,
            whip_stalled: false,
        }
    }

    /// The whip settings in effect.
    pub fn whip(&self) -> &WhipSettings {
        &self.applied.whip
    }

    /// The saved King settings.
    pub fn king(&self) -> &KingSettings {
        &self.applied.king
    }

    pub fn inspector(&self) -> &crate::inspector::settings::Settings {
        &self.applied.inspector
    }

    pub fn lorekeeper(&self) -> &crate::lorekeeper::Settings {
        &self.applied.lorekeeper
    }

    pub fn envoy(&self) -> &crate::envoy::settings::EnvoySettings {
        &self.applied.envoy
    }

    pub fn voice(&self) -> &VoiceSettings {
        &self.applied.voice
    }

    pub fn bindings(&self) -> &crate::ui::keys::bindings::Bindings {
        &self.bindings
    }

    pub fn spawn(&self) -> &SpawnSettings {
        &self.applied.spawn
    }

    /// Whether confirmed plain terminal lanterns are hidden in the hold.
    pub fn hide_plain_terminals(&self) -> bool {
        self.applied.hide_plain_terminals
    }

    /// The saved default model and effort of new dwarves.
    pub fn dwarves(&self) -> &DwarfSettings {
        &self.applied.dwarves
    }

    pub fn worktree_settings(&self) -> &crate::worktrees::automatic::Settings {
        &self.applied.worktrees
    }

    pub fn art(&self) -> &crate::ui::farm::art::ArtSettings {
        &self.applied.art
    }

    pub fn interface_palette(&self) -> crate::ui::tokens::Direction {
        self.applied.interface_palette
    }

    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// Opens the window on `section` with fresh drafts of the applied settings.
    pub fn open_section(&mut self, section: Section) {
        self.mcp_visible = false;
        self.whip_draft = self.applied.whip.clone();
        self.king_draft = king::KingDraft::new(&self.applied.king);
        self.dwarves_draft = king::KingDraft::new(&self.applied.dwarves.as_king());
        self.dwarves_codex_draft = self.applied.dwarves.codex.clone();
        self.dwarves_agent_draft = self.applied.spawn.default_agent;
        self.voice_draft = self.applied.voice.clone();
        self.keyboard_draft = self.applied.keyboard.clone();
        self.notify_draft = self.applied.notifications.clone();
        self.envoy_draft = envoy::EnvoyDraft::new(&self.applied.envoy);
        self.lorekeeper_draft = lorekeeper::Draft::new(&self.applied.lorekeeper);
        self.inspector_draft = inspector::Draft::new(&self.applied.inspector);
        self.section = section;
        self.open = true;
    }

    /// Opens the window on the Whip section (the old whip window's entry points).
    pub fn open_window(&mut self) {
        self.open_section(Section::Whip);
    }

    /// Opens the window on the section it showed last (gear button, ⌘,, "Settings…").
    pub fn open_settings(&mut self) {
        self.open_section(self.section);
    }

    /// Whether "Whip all stalled now" was clicked since the last call.
    pub fn take_whip_stalled(&mut self) -> bool {
        std::mem::take(&mut self.whip_stalled)
    }

    /// Validates, saves and applies `whip` as if saved from the window. Returns the status
    /// message on success; on a validation error nothing changes.
    pub fn apply(&mut self, whip: WhipSettings) -> Result<String, String> {
        let draft = std::mem::replace(&mut self.whip_draft, whip);
        if self.save_whip().is_some() {
            Ok(self
                .message
                .as_ref()
                .map(|m| m.1.clone())
                .unwrap_or_default())
        } else {
            self.whip_draft = draft;
            Err(self
                .message
                .as_ref()
                .map_or_else(|| "invalid settings".into(), |m| m.1.clone()))
        }
    }

    /// Top-bar gear that opens the window.
    pub fn gear_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .button("⚙")
            .on_hover_text(format!(
                "Settings: King model, whip, voice, keyboard, paths ({})",
                self.bindings
                    .label(crate::ui::keys::KeyCommand::OpenSettings)
            ))
            .clicked()
        {
            self.open_settings();
        }
    }

    /// Top-bar "Whip…" button plus mode badge; opens the window on the Whip section.
    pub fn button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Whip…").clicked() {
            self.open_window();
        }
        whip::mode_badge(ui, &self.applied.whip);
    }

    /// Draws the window if open.
    pub fn show(&mut self, ctx: &egui::Context, cx: &PaneContext<'_>) -> PaneOutput {
        let mut out = PaneOutput::default();
        if !self.open {
            self.mcp_visible = false;
            return out;
        }
        let mut open = true;
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(680.0)
            .default_height(460.0)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        // Grows to the longest title rather than breaking one mid-word.
                        ui.set_min_width(110.0);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        for section in Section::ALL {
                            let text = RichText::new(section.title()).size(15.0);
                            ui.selectable_value(&mut self.section, section, text);
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, true])
                            .show(ui, |ui| self.section_ui(ui, cx, &mut out));
                    });
                });
            });
        let mcp_visible = open && self.section == Section::McpServers;
        if mcp_visible && !self.mcp_visible {
            self.mcp_servers.refresh();
        }
        self.mcp_visible = mcp_visible;
        self.open = open;
        out
    }

    fn section_ui(&mut self, ui: &mut egui::Ui, cx: &PaneContext<'_>, out: &mut PaneOutput) {
        ui.heading(self.section.title());
        ui.add_space(4.0);
        match self.section {
            Section::King => king::section(self, ui, &cx.king, out),
            Section::Envoy => envoy::section(self, ui, out),
            Section::McpServers => {
                let actions = mcp_servers::section_with_actions(
                    ui,
                    &self.mcp_servers.snapshot,
                    self.mcp_servers.busy(),
                    cx.now_ms,
                    |ui, server| self.mcp_auth.row(ui, server),
                );
                if actions.refresh {
                    self.mcp_servers.refresh();
                }
                if let Some(name) = actions.test {
                    self.mcp_servers.test(&name);
                }
            }
            Section::Lorekeeper => lorekeeper::section(self, ui),
            Section::Inspector => inspector::section(self, ui),
            Section::Whip => {
                out.whip = whip::form(self, ui);
                ui.separator();
                whip::status_view(ui, cx.whip_status, cx.now_ms);
                if crate::ui::whip_now::whip_stalled_button(ui) {
                    self.whip_stalled = true;
                    out.whip_stalled = true;
                }
            }
            Section::Notifications => notifications::section(self, ui, &cx.notify, out),
            Section::Voice => {
                voice::voice_section(ui, &mut self.voice_draft, &cx.voice, out);
                ui.separator();
                let changed = self.voice_draft != self.applied.voice;
                let (save, revert) = save_row(ui, self, changed, "Save");
                if save {
                    out.voice = self.save_voice();
                }
                if revert {
                    self.voice_draft = self.applied.voice.clone();
                }
            }
            Section::Art => {
                if let Some(next) = self.palette_editor.section(ui, &self.applied.art) {
                    let mut settings = self.applied.clone();
                    settings.art = next;
                    self.commit(settings);
                }
            }
            Section::Keyboard => keyboard::section(self, ui),
            Section::Worktrees => worktrees::section(self, ui, &cx.cleanup, out),
            Section::General => {
                if let Some(palette) =
                    general::interface_colours(ui, self.applied.interface_palette)
                {
                    let mut next = self.applied.clone();
                    next.interface_palette = palette;
                    self.commit(next);
                }
                let mut show = !self.applied.hide_plain_terminals;
                if ui.checkbox(&mut show, "Show plain terminals").on_hover_text(
                    "Show known shell processes as small lanterns in the hold. They are not dwarves."
                ).changed() {
                    let mut settings = self.applied.clone();
                    settings.hide_plain_terminals = !show;
                    self.commit(settings);
                }
                self.user_name_ui(ui);
                if let Some(spawn) =
                    general::section(ui, cx.general, self.path.as_deref(), &self.applied.spawn)
                {
                    let mut next = self.applied.clone();
                    next.spawn = spawn;
                    self.commit(next);
                }
            }
        }
        self.message_ui(ui);
    }

    fn message_ui(&self, ui: &mut egui::Ui) {
        if let Some((is_error, text)) = &self.message {
            let color = if *is_error {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().weak_text_color()
            };
            ui.colored_label(color, text);
        }
    }

    /// Writes `next` to the file and makes it the applied settings.
    fn commit(&mut self, next: Settings) {
        self.message = match &self.path {
            Some(path) => match next.save_to(path) {
                Ok(()) => Some((false, "Saved.".into())),
                Err(e) => Some((true, format!("Applied, but saving failed: {e}"))),
            },
            None => Some((
                true,
                "Applied for this session only (no settings path).".into(),
            )),
        };
        self.applied = next;
    }

    /// Validates and writes the whip draft, then makes it the applied settings.
    fn save_whip(&mut self) -> Option<WhipSettings> {
        if let Err(e) = whip::validate_draft(&self.whip_draft) {
            self.message = Some((true, e));
            return None;
        }
        let mut next = self.applied.clone();
        next.whip = self.whip_draft.clone();
        self.commit(next);
        Some(self.applied.whip.clone())
    }

    /// Validates and writes the King draft, then makes it the applied settings.
    fn save_king(&mut self) -> Option<KingSettings> {
        let king = self.king_draft.settings.normalized();
        if let Err(e) = king.validate() {
            self.message = Some((true, e));
            return None;
        }
        let mut next = self.applied.clone();
        next.king = king;
        self.commit(next);
        self.king_draft = king::KingDraft::new(&self.applied.king);
        Some(self.applied.king.clone())
    }

    /// Validates and writes the dwarves draft, then makes it the applied settings.
    fn save_dwarves(&mut self) -> Option<DwarfSettings> {
        let king = self.dwarves_draft.settings.normalized();
        if let Err(e) = king.validate() {
            self.message = Some((true, e));
            return None;
        }
        let mut next = self.applied.clone();
        next.spawn.default_agent = self.dwarves_agent_draft;
        next.dwarves = DwarfSettings {
            codex: self.dwarves_codex_draft.normalized(),
            model: king.model,
            effort: king.effort,
        };
        self.commit(next);
        self.dwarves_draft = king::KingDraft::new(&self.applied.dwarves.as_king());
        self.dwarves_codex_draft = self.applied.dwarves.codex.clone();
        Some(self.applied.dwarves.clone())
    }

    /// Saves "Speak replies" at once (the King section's switch and the palette), keeping
    /// the rest of the voice draft.
    pub fn set_speak_replies(&mut self, on: bool) -> VoiceSettings {
        let mut next = self.applied.clone();
        next.voice.speak_replies = on;
        self.commit(next);
        self.voice_draft.speak_replies = on;
        self.applied.voice.clone()
    }

    /// The name agents and the King call the user, with its Save and Revert.
    fn user_name_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Your name");
            ui.add(
                egui::TextEdit::singleline(&mut self.user_draft)
                    .hint_text(crate::user::name())
                    .desired_width(160.0),
            )
            .on_hover_text(
                "What the King, the Envoy, the playbook and agents call you. Empty: the first \
                 word of your macOS account's full name. Sessions already running keep the \
                 name they started with.",
            );
        });
        let saved = self.applied.user.name.clone().unwrap_or_default();
        let (save, revert) = save_row(ui, self, self.user_draft.trim() != saved, "Save name");
        if save {
            let mut next = self.applied.clone();
            let name = self.user_draft.trim();
            next.user.name = (!name.is_empty()).then(|| name.to_owned());
            self.commit(next);
            self.user_draft = self.applied.user.name.clone().unwrap_or_default();
            crate::user::set(&self.applied.user);
        }
        if revert {
            self.user_draft = saved;
        }
        ui.separator();
    }

    /// Saves Envoy settings changed outside the pane, so the pane's next save keeps them.
    pub fn set_envoy(
        &mut self,
        settings: crate::envoy::settings::EnvoySettings,
    ) -> crate::envoy::settings::EnvoySettings {
        let mut next = self.applied.clone();
        next.envoy = settings;
        self.commit(next);
        self.envoy_draft = envoy::EnvoyDraft::new(&self.applied.envoy);
        self.applied.envoy.clone()
    }

    /// Saves "Focus new dwarves when they're spawned" at once.
    pub fn set_focus_new(&mut self, on: bool) -> SpawnSettings {
        let mut next = self.applied.clone();
        next.spawn.focus_new = on;
        self.commit(next);
        self.applied.spawn.clone()
    }

    fn save_voice(&mut self) -> Option<VoiceSettings> {
        if let Err(e) = self.voice_draft.validate() {
            self.message = Some((true, e));
            return None;
        }
        if let Err(e) = self.applied.keyboard.compile(&self.voice_draft.talk_hotkey) {
            self.message = Some((true, e));
            return None;
        }
        let mut next = self.applied.clone();
        next.voice = self.voice_draft.clone();
        self.commit(next);
        Some(self.applied.voice.clone())
    }
}

/// A Save / Revert row, enabled when `changed`, with the settings path. Returns
/// `(save clicked, revert clicked)`.
fn save_row(
    ui: &mut egui::Ui,
    pane: &SettingsPane,
    changed: bool,
    save_label: &str,
) -> (bool, bool) {
    ui.horizontal(|ui| {
        let save = ui
            .add_enabled(changed, egui::Button::new(save_label))
            .clicked();
        let revert = ui
            .add_enabled(changed, egui::Button::new("Revert"))
            .clicked();
        if let Some(path) = &pane.path {
            ui.weak(path.display().to_string());
        }
        (save, revert)
    })
    .inner
}

#[cfg(test)]
mod tests;
