//! The app side of the command palette: the state its actions read, and running an action
//! through the same code path as its shortcut or button.

use eframe::egui;

use super::StrongholdApp;
use crate::ui::commands::{self, ActionContext, ActionId, Dispatch};
use crate::ui::selection::{close_targets, whip_targets};
use crate::ui::sidebar::ClanFilter;

impl StrongholdApp {
    /// What the palette's actions need to know about the app now.
    pub(super) fn palette_context(&self) -> ActionContext {
        let current = self.selected.as_ref();
        let selection = self.clan.selection();
        let selected_terminal = current
            .and_then(|id| self.snapshot.as_ref()?.node(id))
            .and_then(crate::ui::terminal::watch_handle)
            .is_some();
        ActionContext {
            bindings: self.whip_window.bindings().clone(),
            quick_commands: self.quick_commands.entries.clone(),
            quick_commands_hint: self.quick_commands.hint.clone(),
            has_data: self.snapshot.is_some(),
            whip_targets: whip_targets(current, &selection).len(),
            close_targets: close_targets(current, &selection).len(),
            selected_terminal,
            dry_run: self.whip_window.whip().dry_run,
            filters_active: self.filter != ClanFilter::default(),
            show_loose: self.filter.show_loose,
            show_released: self.filter.show_released,
            chat_ready: self.chat_ready(),
            talk_hotkey: self.talk_hotkey_label(),
            speaking: self.is_speaking(),
            selected_callable: current
                .and_then(|id| self.snapshot.as_ref()?.node(id))
                .is_some_and(super::call::callable),
            on_call: self.talk.call.is_open(),
            speak_replies: self.speak_replies(),
            can_back: self.history.can_back(current),
            can_forward: self.history.can_forward(),
            envoy: self.envoy_status().session,
        }
    }

    /// Runs a palette action unless it is disabled.
    pub(super) fn run_palette_action(&mut self, ctx: &egui::Context, id: ActionId) {
        if let Some(reason) = commands::disabled_reason(id, &self.palette_context()) {
            log::debug!("palette: {id:?} is disabled: {reason}");
            return;
        }
        log::info!("palette: running {id:?}");
        match commands::dispatch(id) {
            Dispatch::Key(command) => self.run_key_command(ctx, command),
            Dispatch::OpenChat => self.open_chat(),
            Dispatch::Automations => self.automations.open = true,
            Dispatch::OpenLedger => self.ledger_panel.open_requested = true,
            Dispatch::OpenGraveyard => self.graveyard_panel.request(None),
            Dispatch::OpenLinear => self.open_linear(None),
            Dispatch::Dictate => self.start_dictation(),
            Dispatch::TalkToKing => self.start_talk(),
            Dispatch::CallSelected => {
                if let Some(id) = self.selected.clone() {
                    self.connect(&id, None);
                }
            }
            Dispatch::HangUp => self.hang_up(None),
            Dispatch::StopSpeaking => self.stop_speaking(),
            Dispatch::ToggleSpeakReplies => self.toggle_speak_replies(),
            Dispatch::StatusReport => self.status_report(),
            Dispatch::WhipStalled => self.request_whip_stalled(None),
            Dispatch::Broadcast => {
                self.select_king();
                self.king.open_broadcast = true;
            }
            Dispatch::ReviewQueue => self.panes.toggle_reviews(),
            Dispatch::DiffInOrca | Dispatch::PrInOrca => {
                if let Some(node) = self.selected.clone() {
                    let what = if id == ActionId::DiffInOrca {
                        crate::orca::review::OpenWhat::Diff
                    } else {
                        crate::orca::review::OpenWhat::Pr
                    };
                    self.open_node_review(&node, what);
                }
            }
            Dispatch::LinkInOrca => {
                if let Some(node) = self.selected.clone() {
                    self.apply_review_action(crate::ui::review::ReviewAction::LinkInOrca(node));
                }
            }
            Dispatch::WhipSettings => self.whip_window.open_window(),
            Dispatch::OpenSettings => self.open_settings(),
            Dispatch::ToggleDryRun => self.toggle_whip_dry_run(),
            Dispatch::ResetPanes => self.reset_panes(),
            Dispatch::ToggleNotifications => self.toggle_notifications(),
            Dispatch::ClearFilters => self.clear_filters(),
            Dispatch::ShowOnly(state) => {
                self.filter.states = [state].into();
                self.apply_filter();
            }
            Dispatch::ToggleLoose => {
                self.filter.show_loose = !self.filter.show_loose;
                self.apply_filter();
            }
            Dispatch::NewSession => self.open_spawn_dialog(None),
            Dispatch::OpenLog => {
                std::thread::spawn(crate::logfile::open_in_console);
            }
            Dispatch::ToggleReleased => {
                self.filter.show_released = !self.filter.show_released;
                self.apply_filter();
            }
            Dispatch::Refresh => self.poller.send(crate::poller::PollerCommand::RefreshNow),
            Dispatch::OpenChronicle => self.panes.open_chronicle(),
            Dispatch::ToggleEnvoy => self.toggle_envoy(ctx),
            Dispatch::OpenEnvoy => self.envoy_core.open_request = true,
            Dispatch::OpenReports => self.reports_panel.open(),
        }
    }

    /// Starts the Envoy's session, or asks to close its terminal, as its Start/Stop button does.
    fn toggle_envoy(&mut self, ctx: &egui::Context) {
        if self.envoy_status().session == crate::envoy::SessionState::Stopped {
            if let Err(error) = self
                .envoy_session
                .start(self.whip_window.envoy(), super::repaint_once(ctx))
            {
                self.envoy_session.error = Some(error);
            }
            self.overlays_changed = true;
        } else if let Some(handle) = self.envoy_session.handle() {
            self.request_close(vec![crate::model::NodeId::terminal(handle)]);
        }
    }

    /// Hides what the filter excludes, as a sidebar filter change does.
    fn apply_filter(&mut self) {
        if let Some(snapshot) = &self.snapshot {
            self.clan.set_hidden(&self.filter.hidden(snapshot));
        }
    }

    /// Saves and applies the whip settings with dry-run flipped, like the settings window.
    fn toggle_whip_dry_run(&mut self) {
        let mut next = self.whip_window.whip().clone();
        next.dry_run = !next.dry_run;
        match self.whip_window.apply(next) {
            Ok(_) => self.whip.update_settings(self.whip_window.whip().clone()),
            Err(err) => log::warn!("palette: could not toggle dry-run: {err}"),
        }
    }
}
