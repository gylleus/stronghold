//! The window chrome around the panes: the top bar and the status bar, built from app state
//! and drawn by [`ui::top_bar`] and [`ui::status_bar`].

use eframe::egui;

use super::StrongholdApp;
use crate::model::NodeState;
use crate::notify::Severity;
use crate::poller::PollerCommand;
use crate::ui::{
    self,
    commands::ActionId,
    dock::Pane,
    keys::KeyCommand,
    status_bar::{StatusBar, StatusClick, WhipMode},
    tokens::Tone,
    top_bar::{Bell, Hints, NeedsSlot, TopBar, TopBarAction},
};

impl StrongholdApp {
    /// The one-row top bar; each control runs the same code as its palette action or shortcut.
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let bar = self.top_bar_model(now_ms);
        let Some(action) = ui::top_bar::top_bar(ui, &bar) else {
            return;
        };
        let ctx = ui.ctx().clone();
        let palette = match action {
            TopBarAction::Back => ActionId::HistoryBack,
            TopBarAction::Forward => ActionId::HistoryForward,
            TopBarAction::Hold => ActionId::ShowHold,
            TopBarAction::Files => ActionId::ShowFiles,
            TopBarAction::Broadcast => ActionId::Broadcast,
            TopBarAction::Whip => ActionId::WhipSettings,
            TopBarAction::Notifications => ActionId::ToggleNotifications,
            TopBarAction::Settings => ActionId::Settings,
            TopBarAction::King if self.shows_chat() => {
                self.toggle_chat();
                return;
            }
            TopBarAction::King => ActionId::OpenChat,
            TopBarAction::Search => {
                self.search.open();
                self.load_quick_commands(&ctx);
                return;
            }
            TopBarAction::Needs => {
                self.panes.activate(Pane::Sidebar);
                return;
            }
        };
        self.run_palette_action(&ctx, palette);
    }

    fn top_bar_model(&self, now_ms: i64) -> TopBar {
        let bindings = self.whip_window.bindings();
        let key = |command| bindings.label(command);
        let whip = self.whip_window.whip();
        let unread: Vec<_> = self
            .notifications
            .entries()
            .iter()
            .filter(|e| !e.read)
            .collect();
        TopBar {
            can_back: self.history.can_back(self.selected.as_ref()),
            can_forward: self.history.can_forward(),
            files: self.files.focused,
            needs: self.needs_slot(now_ms),
            meters: ui::top_bar::meters(&self.quotas, now_ms),
            bell: Bell {
                unread: unread.len(),
                tone: unread.iter().map(|e| e.severity).max().map(|s| match s {
                    Severity::Urgent => Tone::Danger,
                    Severity::Warn => Tone::Warning,
                    Severity::Info => Tone::Info,
                }),
                quiet: self.whip_window.notifications().quiet,
                open: self.panes.is_visible(Pane::Notifications),
            },
            king_open: self.shows_chat(),
            hints: Hints {
                back: format!(
                    "Back to the previous selection — {}",
                    key(KeyCommand::HistoryBack)
                ),
                forward: format!("Forward — {}", key(KeyCommand::HistoryForward)),
                views: format!(
                    "{}: Hold · {}: Files",
                    key(KeyCommand::ShowHold),
                    key(KeyCommand::ShowFiles)
                ),
                search: "Search dwarves, files and commands (⌘K or /)".into(),
                whip: format!(
                    "Whip settings (now {})",
                    WhipMode::of(whip.enabled, whip.dry_run).label()
                ),
                settings: format!(
                    "Settings: King model, whip, voice, keyboard, paths ({})",
                    key(KeyCommand::OpenSettings)
                ),
                king: format!(
                    "The King's chat: open it and put the cursor in it, or hide it ({})",
                    key(KeyCommand::ToggleChat)
                ),
            },
        }
    }

    /// Reports, to-dos and Envoy drafts waiting on Karl, for the needs-you slot.
    fn needs_slot(&self, now_ms: i64) -> NeedsSlot {
        let waiting = self
            .attention
            .ordered_entries()
            .iter()
            .filter_map(|e| e.report.as_ref())
            .filter(|r| !r.is_todo() || !r.snoozed(now_ms))
            .count();
        NeedsSlot {
            n: waiting + self.envoy_core.pending_count(),
            urgent: 0,
        }
    }

    /// The status bar; its menus are the ones the old top bar opened.
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let bar = self.status_bar_model(now_ms);
        let out = ui::status_bar::status_bar(ui, &bar);
        match out.clicked {
            Some(StatusClick::Refresh) => self.poller.send(PollerCommand::RefreshNow),
            Some(StatusClick::Whip) => self.run_palette_action(ui.ctx(), ActionId::WhipSettings),
            Some(StatusClick::Reviews) => self.open_review_queue(),
            None => {}
        }
        if let (Some(anchor), Some(data)) = (&out.worktrees, &self.data) {
            egui::Popup::menu(anchor).show(|ui| self.worktrees.menu(ui, &data.worktrees));
        }
        egui::Popup::menu(&out.health).show(|ui| self.health_menu(ui, now_ms));
        if let Some(anchor) = &out.update {
            egui::Popup::menu(anchor).show(|ui| self.updates.menu(ui));
        }
        if let Some(anchor) = &out.closed {
            egui::Popup::menu(anchor).show(|ui| self.close.log_menu(ui, now_ms));
        }
    }

    fn status_bar_model(&self, now_ms: i64) -> StatusBar {
        let count = |state: NodeState| {
            self.snapshot
                .as_ref()
                .map_or(0, |s| s.agent_nodes().filter(|n| n.state == state).count())
        };
        let mut hover: Vec<String> = ui::clan_view::ALL_STATES
            .iter()
            .map(|state| format!("{} {}", count(*state), ui::clan_view::state_label(*state)))
            .collect();
        if let Some(data) = &self.data {
            hover.push(format!("{} terminals", data.terminals.len()));
        }
        let whip = self.whip_window.whip();
        let (ready, needs_look) = self.review_counts(now_ms);
        let report = &self.health.report;
        StatusBar {
            working: count(NodeState::Working),
            idle: count(NodeState::Idle),
            counts_hover: hover.join(" · "),
            updated: self
                .data
                .as_ref()
                .zip(self.freshness(now_ms))
                .map(|(data, f)| {
                    ui::status_bar::updated(f, data.fresh_at_ms.map(|at| (now_ms - at).max(0)))
                }),
            error: self.data.as_ref().and_then(|data| {
                let first = data.errors.first()?;
                let shown = match data.errors.len() {
                    1 => first.clone(),
                    n => format!("{first} (+{} more)", n - 1),
                };
                Some((shown, data.errors.join("\n")))
            }),
            worktrees: self
                .data
                .as_ref()
                .map(|data| self.worktrees.summary(&data.worktrees)),
            whip: WhipMode::of(whip.enabled, whip.dry_run),
            review: (ready + needs_look > 0).then_some((ready, needs_look)),
            closed: self.close.log_summary(),
            health: match report.problems().count() {
                0 => None,
                n => Some((
                    n,
                    if report.level == crate::health::Level::Error {
                        Tone::Danger
                    } else {
                        Tone::Warning
                    },
                )),
            },
            update: self.updates.label(),
        }
    }
}
