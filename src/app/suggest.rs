//! The app side of suggested replies: which questions get one, and the model's download.

use std::collections::HashMap;

use super::{StrongholdApp, repaint_once};
use crate::model::NodeState;
use crate::suggest::install::{self, Install};
use crate::suggest::{Question, Service};
use crate::ui::settings::{ModelStatus, ReplyStatus};
use crate::voice::models::DownloadStatus;

pub(super) struct AppSuggest {
    service: Service,
    install: Option<Install>,
}

impl AppSuggest {
    pub(super) fn new(ctx: &eframe::egui::Context) -> Self {
        Self {
            service: Service::new(repaint_once(ctx)),
            install: None,
        }
    }

    pub(super) fn download(&mut self, model: &str, ctx: &eframe::egui::Context) {
        if self.install.as_ref().is_some_and(Install::is_running) {
            return;
        }
        log::info!("downloading the reply model {model}");
        self.install = Some(Install::start(install::catalog(model), repaint_once(ctx)));
    }

    /// The General section's model row.
    pub(super) fn status(&self, model: &str) -> ReplyStatus {
        let dir = install::dir();
        let download = self.install.as_ref().map(Install::status);
        let model_status = match download {
            Some(DownloadStatus::Extracting) => ModelStatus::Unpacking,
            Some(DownloadStatus::Downloading { done, total }) => ModelStatus::Downloading(
                total
                    .filter(|t| *t > 0)
                    .map(|t| (done as f64 / t as f64) as f32),
            ),
            _ if install::installed(&dir, model) => ModelStatus::Installed("Installed".into()),
            Some(DownloadStatus::Failed(e)) => ModelStatus::Failed(e),
            _ => ModelStatus::Missing,
        };
        ReplyStatus {
            models: install::models(&dir),
            model: model_status,
            to_download: install::to_download(&dir, model),
        }
    }
}

impl StrongholdApp {
    /// Hands the open questions of live dwarves to the suggestion service.
    pub(super) fn sync_suggestions(&mut self) {
        let settings = self.whip_window.suggest();
        let mut questions = HashMap::new();
        if let (Some(data), Some(snapshot)) = (&self.data, &self.snapshot)
            && settings.enabled
            && install::installed(&install::dir(), &settings.model)
        {
            let claude = self.claude_data.as_ref();
            for (handle, text) in self.asks.waiting(data, claude) {
                let waits = snapshot.nodes.iter().any(|n| {
                    n.terminal_handle.as_deref() == Some(handle.as_str())
                        && n.state == NodeState::NeedsInput
                        && n.agent.is_some()
                        && !n.is_parked()
                });
                let at_ms = self
                    .asks
                    .get(&handle)
                    .map(|a| a.at_ms)
                    .or_else(|| Some(claude?.turn(&handle)?.question.as_ref()?.at_ms));
                if let Some(at_ms) = at_ms.filter(|_| waits) {
                    let transcript = claude
                        .and_then(|c| c.conversation_path(&handle))
                        .map(std::path::Path::to_owned);
                    questions.insert(
                        handle,
                        Question {
                            text,
                            at_ms,
                            transcript,
                        },
                    );
                }
            }
        }
        self.suggest.service.sync(questions, &settings.model);
        self.input
            .set_suggestions(self.suggest.service.suggestions());
    }

    pub(super) fn poll_suggestions(&mut self) {
        if self.suggest.service.poll() {
            self.input
                .set_suggestions(self.suggest.service.suggestions());
        }
    }
}
