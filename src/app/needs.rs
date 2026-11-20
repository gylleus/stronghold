//! The needs-you pill, its floating approve panel and the dock badge, all read one summary.

use super::StrongholdApp;
use crate::attention::needs::{self, NeedsInputs, NeedsKind, NeedsSummary, NeedsTarget};
use crate::model::{ClanSnapshot, NodeId};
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

    pub(super) fn needs_pill(&mut self, ui: &mut egui::Ui) {
        if let Some(target) = crate::ui::needs_pill::needs_pill(ui, &self.needs.summary) {
            self.open_needs(target);
        }
    }

    pub(super) fn open_needs(&mut self, target: NeedsTarget) {
        let in_place = self
            .needs
            .summary
            .find(&target)
            .filter(|item| {
                matches!(
                    item.kind,
                    NeedsKind::Draft | NeedsKind::Ask | NeedsKind::Stuck
                )
            })
            .map(|item| item.key.clone());
        if let Some(key) = in_place {
            self.needs.panel.open_at(&key);
            return;
        }
        match target {
            NeedsTarget::EnvoyDraft(id) => self.open_envoy_draft(Some(id)),
            NeedsTarget::EnvoyItem(key) => self.reports_panel.open_envoy_item(&key),
            NeedsTarget::Node(id) => {
                self.select_and_focus(id);
                self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
            }
            NeedsTarget::Gate { run, .. } => {
                // The coordinator's details, or the King's, list the run's decisions.
                let node = self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.run(&run))
                    .and_then(|r| r.coordinator.clone())
                    .unwrap_or_else(NodeId::king);
                self.select_and_focus(node);
            }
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
