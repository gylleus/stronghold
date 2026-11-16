//! Death certificates for the dwarves Stronghold closes or buries by hand.

use serde_json::{Value, json};

use super::{StrongholdApp, now_ms};
use crate::claude::sessions::{HookMappings, SessionMatch};
use crate::close::{ClosePlan, CloseStep};
use crate::control::protocol::{ControlError, ErrorCode};
use crate::graveyard::reconcile::Inputs;
use crate::graveyard::{Agent, Cause, DeathCertificate, Evidence, FinishInfo, certify};
use crate::model::Node;

/// How fresh the terminal list must be for a missing dwarf to count as gone.
const FRESH_MS: i64 = 60_000;

impl StrongholdApp {
    /// A summon from the Graveyard window ran: selects the new dwarf once it's drawn (a
    /// resurrected one climbs out of its grave first) and says how it went.
    pub(super) fn graveyard_summoned(&mut self, summoned: crate::ui::graveyard::Summoned) {
        if let Some(handle) = &summoned.handle {
            self.select_when_drawn(handle);
        }
        let severity = if summoned.ok {
            crate::notify::Severity::Info
        } else {
            crate::notify::Severity::Warn
        };
        self.raise(crate::notify::Incoming::new(
            crate::notify::Source::Agent,
            severity,
            "Graveyard",
            &summoned.text,
        ));
    }

    /// Starts the embalmer's background job when one is due.
    pub(super) fn poll_graveyard(&mut self, ctx: &eframe::egui::Context) {
        if !self.embalmer.due() {
            return;
        }
        let now = now_ms();
        let inputs = self.graveyard_inputs(now);
        let ctx = ctx.clone();
        self.embalmer
            .launch(inputs, now, move || ctx.request_repaint());
    }

    /// What the reconciler needs to know about the live clan.
    fn graveyard_inputs(&self, now: i64) -> Inputs {
        let (Some(snapshot), Some(data)) = (self.snapshot.as_ref(), self.data.as_ref()) else {
            return Inputs::default();
        };
        let mut inputs = Inputs {
            live_panes: data
                .terminals
                .iter()
                .filter_map(HookMappings::pane_key)
                .collect(),
            fresh: data.failed_polls == 0
                && !data.terminals_truncated
                && data.terminals_polled_at_ms.is_some()
                && data.fresh_at_ms.is_some_and(|at| now - at < FRESH_MS),
            ..Inputs::default()
        };
        if let Some(claude) = &self.claude_data {
            inputs.live_sessions.extend(
                claude
                    .session_by_handle
                    .values()
                    .filter_map(SessionMatch::session)
                    .map(|s| s.session_id.clone()),
            );
            inputs.live_sessions.extend(
                claude
                    .codex
                    .values()
                    .map(|c| c.rollout.rollout.session_id.clone()),
            );
        }
        for node in snapshot.nodes.iter().filter(|n| n.live) {
            let Some(cert) = certify(
                node,
                snapshot,
                Cause::Unknown,
                self.graveyard_evidence(node, now),
            ) else {
                continue;
            };
            if node.is_parked() {
                inputs.parked.insert(cert.node_id.clone());
            }
            inputs.live.push(cert);
        }
        inputs
    }

    /// What Stronghold knows about `node` beyond the node: its pane, Orca worktree and the
    /// sessions mapped to it with certainty.
    fn graveyard_evidence(&self, node: &Node, now: i64) -> Evidence {
        let handle = node.terminal_handle.as_deref();
        let terminal = handle.and_then(|h| self.data.as_ref()?.terminal(h));
        let mut ev = Evidence {
            pane_key: terminal.and_then(HookMappings::pane_key),
            orca_worktree_id: terminal.and_then(|t| t.worktree_id.clone()),
            died_at_ms: now,
            ..Evidence::default()
        };
        if let (Some(claude), Some(handle)) = (&self.claude_data, handle) {
            if let Some(SessionMatch::Unique(s)) = claude.session_by_handle.get(handle) {
                ev.session_ids.push(s.session_id.clone());
                ev.agent = Some(Agent::Claude);
            } else if let Some(codex) = claude.codex.get(handle).filter(|c| !c.rollout.ambiguous) {
                ev.session_ids
                    .push(codex.rollout.rollout.session_id.clone());
                ev.agent = Some(Agent::Codex);
            }
        }
        ev
    }

    /// The certificate for `node` dying of `cause` now, if it is a dwarf to bury.
    pub(super) fn death_certificate(
        &self,
        node: &Node,
        cause: Cause,
        finish: Option<FinishInfo>,
    ) -> Option<DeathCertificate> {
        let snapshot = self.snapshot.as_ref()?;
        let ev = Evidence {
            finish,
            ..self.graveyard_evidence(node, now_ms())
        };
        certify(node, snapshot, cause, ev)
    }

    /// Certifies every live dwarf a confirmed close plan kills, including the other panes of a
    /// whole tab it closes. Handles Orca no longer lists are skipped.
    pub(super) fn certify_closing(&mut self, plan: &ClosePlan) {
        let (Some(snapshot), Some(data)) = (self.snapshot.as_ref(), self.data.as_ref()) else {
            return;
        };
        let mut handles: Vec<String> = plan
            .targets
            .iter()
            .filter_map(|t| snapshot.node(&t.id)?.terminal_handle.clone())
            .collect();
        for step in &plan.steps {
            if let CloseStep::CloseTerminal { handle, tab: true } = step {
                handles.extend(with_tab(handle, &data.terminals));
            }
        }
        handles.sort();
        handles.dedup();
        let certs: Vec<DeathCertificate> = handles
            .iter()
            .filter(|h| data.terminal(h).is_some())
            .filter_map(|h| snapshot.node(&crate::model::NodeId::terminal(h)))
            .filter_map(|node| self.death_certificate(node, Cause::Closed, None))
            .collect();
        self.embalmer.enqueue(certs, now_ms());
    }

    /// A close that failed leaves its dwarves alive: their `closed` certificates are cancelled.
    pub(super) fn graveyard_close_failed(&mut self, handle: &str, tab: bool) {
        let handles = match &self.data {
            Some(data) if tab => with_tab(handle, &data.terminals),
            _ => vec![handle.to_owned()],
        };
        self.embalmer.cancel_closed(handles, now_ms());
    }

    /// `graveyard_bury`: certifies live dwarves now (cause `manual`) without closing them.
    pub(super) fn control_graveyard_bury(
        &mut self,
        agents: &[String],
        note: Option<&str>,
    ) -> Result<Value, ControlError> {
        let mut results = Vec::new();
        let mut certs = Vec::new();
        let mut resolved = 0;
        for key in agents {
            let node = match self.control_node(key) {
                Ok(node) => node,
                Err(e) => {
                    results.push(json!({ "agent": key, "ok": false, "error": e.message }));
                    continue;
                }
            };
            resolved += 1;
            let mut row = json!({ "agent": key, "id": node.id, "label": node.label });
            let cert = self.death_certificate(node, Cause::Manual, None);
            match cert {
                Some(cert) => {
                    certs.push(DeathCertificate {
                        note: note.map(str::to_owned),
                        ..cert
                    });
                    row["ok"] = json!(true);
                }
                None => {
                    row["ok"] = json!(false);
                    row["error"] = json!(
                        "not a dwarf to bury: the King, subagents, the Envoy, maintenance passes \
                         and plain shells are never buried"
                    );
                }
            }
            results.push(row);
        }
        if certs.is_empty() {
            let errors = results
                .iter()
                .filter_map(|r| r["error"].as_str())
                .collect::<Vec<_>>()
                .join("; ");
            // Ids that resolved but name no dwarf are refused, not missing.
            return Err(if resolved == 0 {
                ControlError::not_found(errors)
            } else {
                ControlError::new(ErrorCode::Refused, errors)
            });
        }
        let queued = certs.len();
        self.embalmer.enqueue(certs, now_ms());
        Ok(json!({ "results": results, "queued": queued }))
    }
}

/// `handle` and the other terminals in its Orca tab.
fn with_tab(handle: &str, terminals: &[crate::orca::Terminal]) -> Vec<String> {
    std::iter::once(handle.to_owned())
        .chain(
            crate::close::tab_siblings(handle, terminals)
                .into_iter()
                .map(|t| t.handle.clone()),
        )
        .collect()
}
