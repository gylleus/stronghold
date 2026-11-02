use eframe::egui;

use super::{StrongholdApp, repaint_once};
use crate::linear::{Cache, LinearPoller, king_request};
use crate::ui::{
    dock::Pane,
    linear::{Action, LinearPane},
};

pub(super) struct AppLinear {
    pub cache: Cache,
    poller: LinearPoller,
    pane: LinearPane,
    error: Option<String>,
    open_requested: bool,
}

impl AppLinear {
    pub fn start(ctx: &egui::Context) -> Self {
        let path = crate::claude::hook::data_dir().join("linear-issues.json");
        let (cache, error) = match Cache::load(&path) {
            Ok(cache) => (cache, None),
            Err(error) => (Cache::default(), Some(error)),
        };
        Self {
            cache,
            error,
            poller: LinearPoller::spawn(path, repaint_once(ctx)),
            pane: LinearPane::default(),
            open_requested: false,
        }
    }

    pub fn poll(&mut self) {
        for update in self.poller.updates() {
            if let Some(cache) = update.cache {
                self.cache = cache;
            }
            self.error = update.error;
        }
    }
}

impl StrongholdApp {
    pub(super) fn open_linear(&mut self, key: Option<String>) {
        if let Some(key) = key {
            self.linear.pane.select(key);
        }
        self.linear.open_requested = true;
        self.linear.poller.refresh();
        self.bring_forward = Some(Pane::Linear);
    }

    pub(super) fn sync_linear_pane(&mut self) {
        if std::mem::take(&mut self.linear.open_requested) {
            self.panes.open_linear();
        }
    }

    pub(super) fn linear_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let action =
            self.linear
                .pane
                .show(ui, &self.linear.cache, self.linear.error.as_deref(), now_ms);
        match action {
            Some(Action::Refresh) => {
                self.linear.pane.notice = None;
                self.linear.poller.refresh();
            }
            Some(Action::Open(url)) => super::open_in_browser(&url),
            Some(Action::StartDwarf(key)) => {
                if let Some(issue) = self
                    .linear
                    .cache
                    .issues
                    .iter()
                    .find(|i| i.identifier == key)
                {
                    self.spawn
                        .dialog
                        .open_kickoff(crate::spawn::kickoff::Kickoff::linear(issue));
                }
            }
            Some(Action::SendToKing(key)) => {
                let Some(issue) = self
                    .linear
                    .cache
                    .issues
                    .iter()
                    .find(|issue| issue.identifier == key)
                else {
                    return;
                };
                let text = king_request(issue);
                if self.chat_ready() && self.chat.session_mut().send(&text) {
                    self.traffic.push(super::chat::user_to_king());
                    self.linear.pane.notice = Some(format!("Sent {key} to the King."));
                } else {
                    let draft = self.chat.draft_mut();
                    if !draft.is_empty() {
                        draft.push_str("\n\n");
                    }
                    draft.push_str(&text);
                    self.linear.pane.notice = Some(format!(
                        "{key} added to your chat draft. Press Enter when the King is ready."
                    ));
                }
                self.open_chat();
            }
            None => {}
        }
    }
}
