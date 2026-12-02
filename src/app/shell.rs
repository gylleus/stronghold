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
    status_bar::{StatusBar, StatusClick, StatusMenu, WhipMode},
    tokens::Tone,
    top_bar::{Bell, Hints, MainView, TopBar, TopBarAction},
};

impl StrongholdApp {
    /// The one-row top bar; each control runs the same code as its palette action or shortcut.
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let bar = self.top_bar_model(now_ms);
        let Some(action) = ui::top_bar::top_bar(ui, &bar, &self.needs.summary) else {
            return;
        };
        let ctx = ui.ctx().clone();
        let palette = match action {
            TopBarAction::Back => ActionId::HistoryBack,
            TopBarAction::Forward => ActionId::HistoryForward,
            TopBarAction::Hold => ActionId::ShowHold,
            TopBarAction::Files => ActionId::ShowFiles,
            TopBarAction::Board => ActionId::ShowBoard,
            TopBarAction::Broadcast => ActionId::Broadcast,
            TopBarAction::Whip => ActionId::WhipSettings,
            TopBarAction::Notifications => ActionId::ToggleNotifications,
            TopBarAction::Settings => ActionId::Settings,
            TopBarAction::OpenChronicle => ActionId::OpenChronicle,
            TopBarAction::DismissAway => {
                self.chronicle.away.dismiss();
                return;
            }
            TopBarAction::King => {
                self.toggle_chat();
                return;
            }
            TopBarAction::Search => {
                self.search.open();
                self.load_quick_commands(&ctx);
                return;
            }
            TopBarAction::Needs(target) => {
                // Whatever the pick opens or uncovers waits out the send cooldown.
                self.envoy_panel.note_interaction(&ctx);
                self.open_needs(target);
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
            view: if self.files.focused {
                MainView::Files
            } else if self.board.view.focused {
                MainView::Board
            } else {
                MainView::Hold
            },
            meters: ui::top_bar::meters(&self.quotas, now_ms),
            away: self.away_pill(now_ms),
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
            hints: Hints {
                back: format!(
                    "Back to the previous selection — {}",
                    key(KeyCommand::HistoryBack)
                ),
                forward: format!("Forward — {}", key(KeyCommand::HistoryForward)),
                views: format!(
                    "{}: Hold · {}: Files · {}: Board",
                    key(KeyCommand::ShowHold),
                    key(KeyCommand::ShowFiles),
                    key(KeyCommand::ShowBoard)
                ),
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

    /// The status bar, with each item's menu.
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let bar = self.status_bar_model(now_ms);
        let clicked = ui::status_bar::status_bar(ui, &bar, &mut |ui, menu| match menu {
            StatusMenu::Worktrees => {
                if let Some(data) = &self.data {
                    self.worktrees.menu(ui, &data.worktrees);
                }
            }
            StatusMenu::Health => self.health_menu(ui, now_ms),
            StatusMenu::Update => self.updates.menu(ui),
            StatusMenu::Closed => self.close.log_menu(ui, now_ms),
        });
        match clicked {
            Some(StatusClick::Refresh) => self.poller.send(PollerCommand::RefreshNow),
            Some(StatusClick::Whip) => self.run_palette_action(ui.ctx(), ActionId::WhipSettings),
            Some(StatusClick::Reviews) => self.open_review_queue(),
            None => {}
        }
    }

    fn status_bar_model(&self, now_ms: i64) -> StatusBar {
        let counts = self
            .snapshot
            .as_ref()
            .map(ui::sidebar::state_counts)
            .unwrap_or_default();
        let count = |state: NodeState| counts.get(&state).copied().unwrap_or(0);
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
