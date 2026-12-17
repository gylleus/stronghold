//! The needs summary, rebuilt each frame, and where opening an item leads.

use super::StrongholdApp;
use crate::attention::needs::{self, NeedsInputs, NeedsKind, NeedsSummary, NeedsTarget};
use crate::model::ClanSnapshot;
use crate::ui::needs_panel::NeedsPanel;
use eframe::egui;

pub(super) struct AppNeeds {
    pub summary: NeedsSummary,
    pub all: NeedsSummary,
    pub dismissals: crate::attention::dismissals::Dismissals,
    error: Option<String>,
    undo: Vec<needs::NeedsItem>,
    pub panel: NeedsPanel,
}

impl Default for AppNeeds {
    fn default() -> Self {
        let (dismissals, error) =
            match crate::attention::dismissals::Dismissals::load(&dismissal_path()) {
                Ok(value) => (value, None),
                Err(e) => (
                    Default::default(),
                    Some(format!("Cannot read dismissed items: {e}")),
                ),
            };
        Self {
            summary: Default::default(),
            all: Default::default(),
            panel: Default::default(),
            dismissals,
            error,
            undo: Vec::new(),
        }
    }
}

fn dismissal_path() -> std::path::PathBuf {
    crate::claude::hook::data_dir().join(crate::attention::dismissals::FILE)
}

impl StrongholdApp {
    pub(super) fn open_attention_dwarf(&mut self, target: &str) {
        use crate::attention::navigation::destination;
        let to = destination(self.snapshot.as_ref(), self.graveyard.poll(), target);
        self.open_dwarf_at(to);
    }

    /// Opens a live dwarf's conversation or its Graveyard entry, or says it's gone.
    pub(super) fn open_dwarf_at(&mut self, to: crate::attention::navigation::Destination) {
        use crate::attention::navigation::Destination;
        match to {
            Destination::Live(id) => {
                self.select_and_focus(id);
                self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
            }
            Destination::Grave(id) => self.graveyard_panel.request(Some(id)),
            Destination::Missing => self.result_notice(
                "Dwarf unavailable",
                Err("This dwarf is no longer live and has no Graveyard entry.".into()),
            ),
        }
    }

    pub(super) fn refresh_needs(&mut self, now_ms: i64) {
        let default = ClanSnapshot::default();
        let dismissed = self.envoy_core.dismissed_requests();
        let mut all = needs::collect(
            &NeedsInputs {
                dismissals: &self.needs.dismissals,
                drafts: self.envoy_core.drafts(),
                hidden_drafts: self.envoy_core.hidden_drafts(),
                requests: self.envoy_core.requests(),
                dismissed_requests: &dismissed,
                reports: self.attention.ordered_entries(),
                asks: self.attention.asks(),
                snapshot: self.snapshot.as_ref().unwrap_or(&default),
                gates: self
                    .data
                    .iter()
                    .flat_map(|d| d.gates.values().flatten())
                    .collect(),
            },
            now_ms,
        );
        if let Some(panel) = self.input.messages.as_ref().filter(|p| p.ready) {
            crate::ui::messages::model::merge_needs(
                &mut all,
                &panel.model,
                Some(self.snapshot.as_ref().unwrap_or(&default)),
                &self.needs.dismissals,
                now_ms,
            );
        }
        if self.needs.all != all {
            self.control.invalidate();
        }
        self.needs.summary = all.clone().visible();
        self.needs.all = all;
        self.envoy_panel
            .set_needs_dismissals(self.needs.dismissals.clone());
    }

    pub(super) fn dismiss_need(&mut self, key: &str) {
        if self.needs.error.is_some() {
            return;
        }
        let item = self
            .needs
            .all
            .items
            .iter()
            .find(|i| i.key == key)
            .cloned()
            .or_else(|| {
                key.strip_prefix("draft:")
                    .and_then(|id| self.envoy_core.drafts().iter().find(|d| d.id == id))
                    .map(needs::draft_item)
            })
            .or_else(|| {
                key.strip_prefix("request:")
                    .and_then(|id| self.envoy_core.requests().iter().find(|r| r.id == id))
                    .map(needs::request_item)
            });
        let Some(item) = item else {
            return;
        };
        match self.needs.dismissals.dismiss(&dismissal_path(), &item) {
            Ok(()) => {
                self.needs.undo.push(item);
                self.refresh_needs(super::now_ms());
            }
            Err(e) => self.result_notice("Dismiss", Err(e.to_string())),
        }
    }

    pub(super) fn open_needs(&mut self, target: NeedsTarget) {
        match target {
            NeedsTarget::Message { dwarf, id } => self.open_message(&dwarf, &id),
            NeedsTarget::Dismiss(key) => self.dismiss_need(&key),
            NeedsTarget::Dwarf(id) => self.open_attention_dwarf(&id),
            NeedsTarget::EnvoyDraft(ref id) => {
                let pending = self
                    .needs
                    .summary
                    .find(&target)
                    .filter(|item| item.kind == NeedsKind::Draft)
                    .map(|item| item.key.clone());
                match pending {
                    Some(key) => self.needs.panel.open_at(&key),
                    None => self.open_envoy_draft(Some(id.clone())),
                }
            }
            NeedsTarget::EnvoyItem(_) => {
                if let Some(key) = self.needs.summary.find(&target).map(|i| i.key.clone()) {
                    self.needs.panel.open_at(&key);
                }
            }
            NeedsTarget::Node(id) => {
                self.open_attention_dwarf(id.as_str());
            }
            NeedsTarget::Gate(owner) => self.open_attention_dwarf(owner.as_str()),
            NeedsTarget::EnvoyPane => self.envoy_core.open_request = true,
        }
    }

    pub(super) fn needs_panel(&mut self, ctx: &egui::Context) {
        if let Some(error) = &self.needs.error {
            egui::Window::new("Needs you storage").show(ctx, |ui| {
                ui.label(error);
            });
        }
        if let Some(item) = self.needs.undo.last().cloned() {
            let (undo, close) = crate::ui::needs_panel::undo_notice(ctx);
            if undo {
                match self.needs.dismissals.undo(&dismissal_path(), &item) {
                    Ok(()) => {
                        self.needs.undo.pop();
                        self.refresh_needs(super::now_ms());
                    }
                    Err(e) => self.result_notice("Undo dismiss", Err(e.to_string())),
                }
            } else if close {
                self.needs.undo.clear();
            }
        }
        if !self.needs.panel.is_open() {
            return;
        }
        let default = ClanSnapshot::default();
        let response = self.needs.panel.show(
            ctx,
            &self.needs.summary,
            crate::ui::agent_reports::EnvoyReview {
                panel: &mut self.envoy_panel,
                drafts: self.envoy_core.drafts(),
                inbox: self.envoy_core.inbox(),
                dry_run: self.envoy_core.settings().dry_run,
            },
            self.attention.ordered_entries(),
            self.attention.asks(),
            self.snapshot.as_ref().unwrap_or(&default),
            self.reports_panel.error.as_deref(),
        );
        self.report_actions(ctx, response.report);
        if let Some(target) = response.open {
            self.open_needs(target);
        }
    }
}
