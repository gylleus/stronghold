//! Envoy lifecycle controls alongside the King's quick actions.

use super::{StrongholdApp, repaint_once};
use crate::envoy::{EnvoyIdentity, EnvoyStatus, SessionState};

impl StrongholdApp {
    pub(super) fn apply_envoy_settings(
        &mut self,
        settings: &crate::envoy::settings::EnvoySettings,
    ) {
        let applied = self.envoy_session.apply_policies(settings).and_then(|()| {
            self.envoy_core
                .configure(self.envoy_session.settings().clone())
        });
        self.envoy_core.block_dispatch(applied.is_err());
        if let Err(error) = applied {
            self.envoy_session.error = Some(error);
        }
        self.overlays_changed = true;
    }

    /// Always shows mail from `sender` (an address or `@domain`) to the Envoy.
    pub fn allow_gmail_sender(&mut self, sender: &str) {
        let sender = sender.trim().to_ascii_lowercase();
        let mut settings = self.whip_window.envoy().clone();
        let allow = &mut settings.sources.gmail.allow;
        if sender.is_empty() || allow.contains(&sender) {
            return;
        }
        allow.push(sender);
        let saved = self.whip_window.set_envoy(settings);
        self.apply_envoy_settings(&saved);
    }

    pub(super) fn envoy_status(&self) -> EnvoyStatus {
        let mut status = self.envoy_session.status();
        if self.envoy_core.envoy_handle().is_some() {
            self.envoy_core.apply_status(&mut status);
        }
        status
    }

    pub(super) fn sync_envoy_core(&mut self) {
        let starting = self.envoy_session.state() == SessionState::Starting;
        let running = self.envoy_session.running_handle();
        let lost = running.is_none() && self.envoy_core.envoy_handle().is_some();
        let dwarves = if lost {
            self.envoy_dwarves()
        } else {
            Vec::new()
        };
        let (error, notices) = self.envoy_core.follow_session(
            self.envoy_session.handle(),
            running,
            self.envoy_session.settings(),
            starting,
            &dwarves,
            super::now_ms(),
        );
        if let Some(error) = error {
            self.envoy_session.error = Some(error);
        }
        for notice in notices {
            self.raise(notice);
        }
    }

    /// A Stronghold close that ends the Envoy's terminal is a Stop: it cancels automatic replies
    /// and helpers before the terminal goes. An Orca close counts as a lost session.
    pub(super) fn stop_envoy_if_closed(&mut self, plan: &crate::close::ClosePlan) {
        let Some(handle) = self.envoy_session.handle() else {
            return;
        };
        let terminals = self.data.as_ref().map_or(&[][..], |d| &d.terminals[..]);
        if let Some(closing) = plan.closing_step(handle, terminals) {
            let (handle, closing) = (handle.to_owned(), closing.to_owned());
            self.envoy_core.stop_session(&handle, &closing);
        }
    }

    pub(super) fn envoy_quick_actions(&mut self, ui: &mut eframe::egui::Ui) {
        let mut status = self.envoy_status();
        if status.session == SessionState::Stopped {
            status.dry_run = self.whip_window.envoy().dry_run;
        }
        if let Some(start) = crate::ui::king::envoy_control(ui, status) {
            if start {
                if let Err(error) = self
                    .envoy_session
                    .start(self.whip_window.envoy(), repaint_once(ui.ctx()))
                {
                    self.envoy_session.error = Some(error);
                }
                self.overlays_changed = true;
            } else if let Some(handle) = self.envoy_session.handle() {
                self.request_close(vec![crate::model::NodeId::terminal(handle)]);
            }
        }
        if let Some(error) = &self.envoy_session.error {
            ui.colored_label(ui.visuals().error_fg_color, "Envoy error")
                .on_hover_text(error);
        }
    }
}
