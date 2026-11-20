//! The Settings window: the sections grouped in a nav on the left, the chosen section's cards
//! of settings on the right and a save bar under them. It owns the settings file: every save
//! writes the whole file with the edited section replaced. Opened from the top bar's gear, the
//! palette's "Settings…" and ⌘,; the "Whip…" button and "Whip settings…" open it on the Whip
//! section.

pub mod art;
pub mod envoy;
mod form;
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

use std::path::{Path, PathBuf};

use eframe::egui;

use crate::ui::icons;
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, Weight, space, ty};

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

    fn icon(self) -> char {
        match self {
            Section::King => icons::CROWN,
            Section::Envoy => icons::ENVELOPE_SIMPLE,
            Section::McpServers => icons::PLUG,
            Section::Lorekeeper => icons::SCROLL,
            Section::Inspector => icons::SHIELD,
            Section::Whip => icons::LIGHTNING,
            Section::Notifications => icons::BELL_SIMPLE,
            Section::Voice => icons::SPEAKER_HIGH,
            Section::Keyboard => icons::KEYBOARD,
            Section::Art => icons::PALETTE,
            Section::Worktrees => icons::TREE_STRUCTURE,
            Section::General => icons::GEAR,
        }
    }

    /// The nav's first group: the agents; the rest is the app.
    fn clan(self) -> bool {
        matches!(
            self,
            Section::King
                | Section::Envoy
                | Section::McpServers
                | Section::Lorekeeper
                | Section::Inspector
                | Section::Whip
        )
    }

    fn description(self) -> &'static str {
        match self {
            Section::King => "The King is the Claude Code session behind the chat.",
            Section::Envoy => "The Envoy's agent, sources, asks and approval policies.",
            Section::McpServers => "Servers from your Claude and Codex user configs.",
            Section::Lorekeeper => {
                "The Lorekeeper tends Ledger entries in drains: one session per batch of due \
                 entries, until nothing is due or Max sessions is reached."
            }
            Section::Inspector => {
                "The Inspector checks each dwarf’s room, review state and reports against its \
                 activity."
            }
            Section::Whip => "Nudges dwarves that go quiet, and tells you when one stays stuck.",
            Section::Notifications => "Pop-ups, a sound per severity, and quiet mode.",
            Section::Voice => "Talking to the King, his voice, and the speech models on this Mac.",
            Section::Keyboard => {
                "Type a shortcut, such as Cmd+], Option+Down or F6. Separate alternatives with ;. \
                 Leave a field empty to disable it."
            }
            Section::Art => "How the hold's pixel art is drawn. Changes apply at once.",
            Section::Worktrees => "Scheduled cleanup of merged worktrees.",
            Section::General => "Interface colours, your name, spawning, paths and the build.",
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
        let t = tokens::of_ctx(ctx);
        let screen = ctx.content_rect();
        let size = egui::vec2(880.0, 840.0)
            .min(screen.size() - egui::vec2(48.0, 48.0))
            .max(MIN_SIZE);
        let frame = egui::Frame::new()
            .fill(t.p.panel)
            .stroke(t.border())
            .corner_radius(tokens::radius::XL)
            .shadow(t.popover_shadow());
        let mut open = true;
        let mut footer = FooterAction::default();
        // Its own id: windows remember their size, and the old one was too small for this layout.
        egui::Window::new("Settings")
            .id(egui::Id::new("settings_window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .frame(frame)
            .default_size(size)
            .min_size(MIN_SIZE)
            .default_pos(screen.center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                let nav = egui::Panel::left("settings_nav")
                    .exact_size(NAV_WIDTH)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(if t.dark { t.p.canvas } else { t.p.sunken })
                            .corner_radius(egui::CornerRadius {
                                nw: tokens::radius::XL - 1,
                                sw: tokens::radius::XL - 1,
                                ne: 0,
                                se: 0,
                            })
                            .inner_margin(egui::Margin::symmetric(10, 14)),
                    )
                    .show(ui, |ui| self.nav(ui, cx))
                    .response
                    .rect;
                ui.painter()
                    .vline(nav.right() - 0.5, nav.y_range(), t.hairline());
                let foot = egui::Panel::bottom("settings_footer")
                    .exact_size(FOOTER_HEIGHT)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(28, 0)))
                    .show(ui, |ui| footer = self.footer(ui))
                    .response
                    .rect;
                ui.painter()
                    .hline(foot.x_range(), foot.top() + 0.5, t.hairline());
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().inner_margin(egui::Margin {
                        left: 28,
                        right: 0,
                        top: 22,
                        bottom: 0,
                    }))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                right: 28,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                if self.header(ui, cx) {
                                    open = false;
                                }
                            });
                        egui::ScrollArea::vertical()
                            .id_salt(("settings_scroll", self.section.title()))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Frame::new()
                                    .inner_margin(egui::Margin {
                                        right: 28,
                                        top: space::XL as i8,
                                        bottom: space::XXXL as i8,
                                        ..Default::default()
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        self.section_ui(ui, cx, &mut out);
                                    });
                            });
                    });
            });
        let save_key = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S);
        let dirty = self.dirty();
        if dirty && ctx.input_mut(|i| i.consume_shortcut(&save_key)) {
            footer.save = true;
        }
        // After the section drew, as each section's own Save row did.
        if footer.save && dirty {
            self.save_section(&mut out);
        }
        if footer.revert && dirty {
            self.revert_section();
        }
        let mcp_visible = open && self.section == Section::McpServers;
        if mcp_visible && !self.mcp_visible {
            self.mcp_servers.refresh();
        }
        self.mcp_visible = mcp_visible;
        self.open = open;
        out
    }

    fn nav(&mut self, ui: &mut egui::Ui, cx: &PaneContext<'_>) {
        let t = tokens::of(ui);
        // kit::row's title is a label; selectable, it would take the row's clicks.
        ui.style_mut().interaction.selectable_labels = false;
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.horizontal(|ui| {
            ui.add_space(space::MD);
            kit::text_line(ui, "Settings", ty::TITLE, t.p.text);
        });
        for (caption, clan) in [("Clan", true), ("App", false)] {
            ui.add_space(space::XL);
            ui.horizontal(|ui| {
                ui.add_space(space::MD);
                kit::caption(ui, caption);
            });
            ui.add_space(space::XS);
            for section in Section::ALL.into_iter().filter(|s| s.clan() == clan) {
                let on = self.section == section;
                let attention = self.needs_attention(section, cx);
                let row = kit::row(
                    ui,
                    kit::Row {
                        title: section.title(),
                        subtitle: None,
                        selected: on,
                        hovered: false,
                        height: 30.0,
                    },
                    |ui| {
                        let color = if on {
                            t.p.accent_text
                        } else {
                            t.p.text_tertiary
                        };
                        kit::icon_text(ui, section.icon(), 16.0, color);
                    },
                    |ui| {
                        if attention {
                            kit::dot(ui, Tone::Warning);
                        }
                    },
                );
                if row.clicked() {
                    self.section = section;
                }
            }
        }
    }

    /// Something in `section` wants a look, from what the window already knows.
    fn needs_attention(&self, section: Section, cx: &PaneContext<'_>) -> bool {
        use crate::mcp_servers::Status;
        match section {
            Section::McpServers => {
                let snapshot = &self.mcp_servers.snapshot;
                !snapshot.errors.is_empty()
                    || snapshot.servers.iter().any(|s| {
                        s.endpoints
                            .iter()
                            .any(|e| matches!(e.status, Status::Failed | Status::OAuthRequired))
                    })
            }
            Section::Notifications => cx.notify.last_failure.is_some(),
            Section::Voice => {
                cx.voice.hotkey_error.is_some()
                    || [&cx.voice.speech_model, &cx.voice.voice_model]
                        .iter()
                        .any(|m| matches!(m, ModelStatus::Failed(_)))
            }
            Section::General => !cx.general.socket_listening || cx.general.playbook_dir.is_err(),
            _ => false,
        }
    }

    /// The section's title, state pill and close button, and its description. Returns whether
    /// close was clicked.
    fn header(&self, ui: &mut egui::Ui, cx: &PaneContext<'_>) -> bool {
        let t = tokens::of(ui);
        let mut close = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::MD;
            kit::text_line(ui, self.section.title(), ty::DISPLAY, t.p.text);
            if let Some((tone, label)) = self.state_pill(cx) {
                kit::pill(ui, tone, tone != Tone::Neutral, label);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = kit::icon_button(icons::X)
                    .show(ui)
                    .on_hover_text("Close")
                    .clicked();
            });
        });
        ui.add_space(space::XS);
        kit::text(ui, self.section.description(), ty::UI, t.p.text_secondary);
        close
    }

    /// The applied mode of the section, when it has one worth a glance.
    fn state_pill(&self, cx: &PaneContext<'_>) -> Option<(Tone, &'static str)> {
        let mode = |dry_run: bool| {
            if dry_run {
                (Tone::Warning, "Dry run")
            } else {
                (Tone::Success, "Live")
            }
        };
        let a = &self.applied;
        match self.section {
            Section::Whip if !a.whip.enabled => Some((Tone::Neutral, "Off")),
            Section::Whip => Some(mode(a.whip.dry_run)),
            Section::Envoy => Some(mode(a.envoy.dry_run)),
            Section::Lorekeeper => Some(mode(a.lorekeeper.mode == crate::lorekeeper::Mode::DryRun)),
            Section::Inspector => Some(mode(
                a.inspector.mode == crate::inspector::settings::Mode::DryRun,
            )),
            Section::King if cx.king.auto_mode => Some((Tone::Warning, "Auto mode")),
            Section::Notifications if a.notifications.quiet => Some((Tone::Neutral, "Quiet")),
            Section::Worktrees if a.worktrees.enabled => Some((Tone::Success, "Automatic")),
            _ => None,
        }
    }

    /// The save bar: the save state and the settings path, then Revert and Save when the
    /// section keeps a draft.
    fn footer(&self, ui: &mut egui::Ui) -> FooterAction {
        let t = tokens::of(ui);
        let mut action = FooterAction::default();
        let rect = ui.available_rect_before_wrap();
        let dirty = self.dirty();
        let mut buttons_w = 0.0;
        if let Some(label) = self.save_label() {
            let mut right = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            right.spacing_mut().item_spacing.x = space::SM;
            action.save = right
                .add_enabled(dirty, kit::button(kit::Kind::Primary, label).kbd("⌘S"))
                .clicked();
            action.revert = right
                .add_enabled(dirty, kit::button(kit::Kind::Ghost, "Revert"))
                .clicked();
            buttons_w = right.min_rect().width() + space::XL;
        }
        let (tone, status) = match &self.message {
            Some((true, error)) => (Some(Tone::Danger), error.as_str()),
            _ if dirty => (Some(Tone::Warning), "Unsaved changes"),
            Some((false, text)) => (Some(Tone::Success), text.as_str()),
            None if matches!(self.section, Section::Art | Section::Worktrees) => {
                (None, "Changes apply at once")
            }
            None => (None, ""),
        };
        let path = match &self.path {
            Some(p) => home_relative(p),
            None => "no settings file".to_owned(),
        };
        let left = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(rect.right() - buttons_w, rect.bottom()),
        );
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        left.spacing_mut().item_spacing.x = space::SM;
        if let Some(tone) = tone {
            kit::dot(&mut left, tone);
        }
        let mut job = egui::text::LayoutJob::default();
        let format = |color| egui::TextFormat {
            font_id: ty::SMALL.weight(Weight::Medium).resolve(ui.ctx()),
            line_height: ty::SMALL.line_height,
            color,
            ..Default::default()
        };
        if !status.is_empty() {
            job.append(status, 0.0, format(t.p.text_secondary));
            job.append("  ·  ", 0.0, format(t.p.text_tertiary));
        }
        job.append(&path, 0.0, format(t.p.text_tertiary));
        job.wrap.max_width = left.available_width();
        job.wrap.max_rows = 2;
        left.add(egui::Label::new(job).wrap()).on_hover_text(status);
        action
    }

    fn section_ui(&mut self, ui: &mut egui::Ui, cx: &PaneContext<'_>, out: &mut PaneOutput) {
        match self.section {
            Section::King => king::section(self, ui, &cx.king, out),
            Section::Envoy => envoy::section(self, ui),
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
                if whip::section(self, ui, cx.whip_status, cx.now_ms) {
                    self.whip_stalled = true;
                    out.whip_stalled = true;
                }
            }
            Section::Notifications => notifications::section(self, ui, &cx.notify, out),
            Section::Voice => voice::voice_section(ui, &mut self.voice_draft, &cx.voice, out),
            Section::Art => {
                if let Some(next) = self.palette_editor.section(ui, &self.applied.art) {
                    let mut settings = self.applied.clone();
                    settings.art = next;
                    self.commit(settings);
                }
            }
            Section::Keyboard => keyboard::section(self, ui),
            Section::Worktrees => worktrees::section(self, ui, &cx.cleanup, out),
            Section::General => general::section(self, ui, cx.general),
        }
    }

    /// The footer's Save label for the section's draft; `None` where changes apply at once.
    fn save_label(&self) -> Option<&'static str> {
        Some(match self.section {
            Section::King if !self.king_dirty() && self.dwarves_dirty() => "Save for new dwarves",
            Section::King => "Save and restart the King",
            Section::Envoy => "Save Envoy settings",
            Section::Lorekeeper => "Save for future runs",
            Section::Inspector => "Save for future passes",
            Section::Whip | Section::Notifications | Section::Voice => "Save",
            Section::Keyboard => "Save keybindings",
            Section::General => "Save name",
            Section::McpServers | Section::Art | Section::Worktrees => return None,
        })
    }

    /// The section's draft differs from the applied settings.
    fn dirty(&self) -> bool {
        let a = &self.applied;
        match self.section {
            Section::King => self.king_dirty() || self.dwarves_dirty(),
            Section::Envoy => self.envoy_draft.value() != a.envoy,
            Section::Lorekeeper => self.lorekeeper_draft.value() != a.lorekeeper,
            Section::Inspector => self.inspector_draft.value() != a.inspector,
            Section::Whip => self.whip_draft != a.whip,
            Section::Notifications => self.notify_draft != a.notifications,
            Section::Voice => self.voice_draft != a.voice,
            Section::Keyboard => self.keyboard_draft != a.keyboard,
            Section::General => self.user_draft.trim() != a.user.name.as_deref().unwrap_or(""),
            Section::McpServers | Section::Art | Section::Worktrees => false,
        }
    }

    fn king_dirty(&self) -> bool {
        self.king_draft.settings.normalized() != self.applied.king
    }

    fn dwarves_dirty(&self) -> bool {
        let a = &self.applied;
        self.dwarves_draft.settings.normalized() != a.dwarves.as_king()
            || self.dwarves_agent_draft != a.spawn.default_agent
            || self.dwarves_codex_draft.normalized() != a.dwarves.codex
    }

    /// The footer's Save: validates and writes the section's draft and reports what the app
    /// applies.
    fn save_section(&mut self, out: &mut PaneOutput) {
        match self.section {
            Section::King => {
                // The King first: when his settings are refused, the error stays on screen.
                if self.king_dirty() {
                    out.king = self.save_king();
                    if out.king.is_none() {
                        return;
                    }
                }
                if self.dwarves_dirty() {
                    out.dwarves = self.save_dwarves();
                }
            }
            Section::Envoy => out.envoy = self.save_envoy(),
            Section::Lorekeeper => {
                let mut next = self.applied.clone();
                next.lorekeeper = self.lorekeeper_draft.value();
                self.commit(next);
                self.lorekeeper_draft = lorekeeper::Draft::new(&self.applied.lorekeeper);
            }
            Section::Inspector => {
                let mut next = self.applied.clone();
                next.inspector = self.inspector_draft.value();
                self.commit(next);
                self.inspector_draft = inspector::Draft::new(&self.applied.inspector);
            }
            Section::Whip => out.whip = self.save_whip(),
            Section::Notifications => out.notifications = self.save_notifications(),
            Section::Voice => out.voice = self.save_voice(),
            Section::Keyboard => {
                self.save_keyboard();
            }
            Section::General => self.save_user_name(),
            Section::McpServers | Section::Art | Section::Worktrees => {}
        }
    }

    /// The footer's Revert: the section's draft back to the applied settings.
    fn revert_section(&mut self) {
        let a = &self.applied;
        match self.section {
            Section::King => {
                self.king_draft = king::KingDraft::new(&a.king);
                self.dwarves_draft = king::KingDraft::new(&a.dwarves.as_king());
                self.dwarves_agent_draft = a.spawn.default_agent;
                self.dwarves_codex_draft = a.dwarves.codex.clone();
            }
            Section::Envoy => self.envoy_draft = envoy::EnvoyDraft::new(&a.envoy),
            Section::Lorekeeper => self.lorekeeper_draft = lorekeeper::Draft::new(&a.lorekeeper),
            Section::Inspector => self.inspector_draft = inspector::Draft::new(&a.inspector),
            Section::Whip => self.whip_draft = a.whip.clone(),
            Section::Notifications => self.notify_draft = a.notifications.clone(),
            Section::Voice => self.voice_draft = a.voice.clone(),
            Section::Keyboard => self.keyboard_draft = a.keyboard.clone(),
            Section::General => self.user_draft = a.user.name.clone().unwrap_or_default(),
            Section::McpServers | Section::Art | Section::Worktrees => {}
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

    /// Writes the name draft (empty: back to the account's name) and makes it current.
    fn save_user_name(&mut self) {
        let mut next = self.applied.clone();
        let name = self.user_draft.trim();
        next.user.name = (!name.is_empty()).then(|| name.to_owned());
        self.commit(next);
        self.user_draft = self.applied.user.name.clone().unwrap_or_default();
        crate::user::set(&self.applied.user);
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

const NAV_WIDTH: f32 = 216.0;
const FOOTER_HEIGHT: f32 = 60.0;
const MIN_SIZE: egui::Vec2 = egui::vec2(640.0, 420.0);

/// What the save bar's buttons asked for this frame.
#[derive(Default)]
struct FooterAction {
    save: bool,
    revert: bool,
}

/// `path` with the home directory shown as `~`.
fn home_relative(path: &std::path::Path) -> String {
    let home = directories::BaseDirs::new().map(|d| d.home_dir().to_owned());
    match home.and_then(|h| path.strip_prefix(h).ok().map(Path::to_owned)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests;
