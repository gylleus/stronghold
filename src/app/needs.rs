//! The needs-you pill, its floating approve panel and the dock badge, all read one summary.

use super::StrongholdApp;
use crate::attention::needs::{self, NeedsInputs, NeedsKind, NeedsSummary, NeedsTarget};
use crate::model::ClanSnapshot;
use crate::ui::needs_panel::NeedsPanel;
use eframe::egui;

#[derive(Default)]
pub(super) struct AppNeeds {
    pub summary: NeedsSummary,
    pub panel: NeedsPanel,
}

impl StrongholdApp {
    pub(super) fn refresh_needs(&mut self, now_ms: i64) {
        let default = ClanSnapshot::default();
        let dismissed = self.envoy_core.dismissed_requests();
        self.needs.summary = needs::collect(
            &NeedsInputs {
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
    }

    pub(super) fn open_needs(&mut self, target: NeedsTarget) {
        match target {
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
                self.select_and_focus(id);
                self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
            }
            NeedsTarget::Gate(owner) => self.select_and_focus(owner),
            NeedsTarget::EnvoyPane => self.envoy_core.open_request = true,
        }
    }

    pub(super) fn needs_panel(&mut self, ctx: &egui::Context) {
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
