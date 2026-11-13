//! Burying dwarves: a death certificate wherever Stronghold closes one, the embalmer ticked
//! every frame, and the `graveyard_bury` control method.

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
            live_handles: data.terminals.iter().map(|t| t.handle.clone()).collect(),
            live_panes: data
                .terminals
                .iter()
                .filter_map(HookMappings::pane_key)
                .collect(),
            fresh: data.failed_polls == 0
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
                inputs.parked.push(cert.clone());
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
    /// whole tab it closes. Dwarves already gone are left to the reconciler, which knows more.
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
                handles.extend(tab_handles(handle, &data.terminals));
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
        let mut handles = vec![handle.to_owned()];
        if tab && let Some(data) = &self.data {
            handles.extend(tab_handles(handle, &data.terminals));
        }
        self.embalmer.cancel_closed(&handles, now_ms());
    }

    /// `graveyard_bury`: certifies live dwarves now (cause `manual`) without closing them.
    pub(super) fn control_graveyard_bury(
        &mut self,
        agents: &[String],
        note: Option<&str>,
    ) -> Result<Value, ControlError> {
        let mut results = Vec::new();
        let mut certs = Vec::new();
        for key in agents {
            let node = match self.control_node(key) {
                Ok(node) => node.clone(),
                Err(e) => {
                    results.push(json!({ "agent": key, "ok": false, "error": e.message }));
                    continue;
                }
            };
            let mut row = json!({ "agent": key, "id": node.id, "label": node.label });
            let cert = self.death_certificate(&node, Cause::Manual, None);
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
            let errors: Vec<&str> = results.iter().filter_map(|r| r["error"].as_str()).collect();
            return Err(ControlError::new(ErrorCode::NotFound, errors.join("; ")));
        }
        let queued = certs.len();
        self.embalmer.enqueue(certs, now_ms());
        Ok(json!({ "results": results, "queued": queued }))
    }
}

/// Every other terminal in `handle`'s Orca tab.
fn tab_handles(handle: &str, terminals: &[crate::orca::Terminal]) -> Vec<String> {
    let tab = terminals
        .iter()
        .find(|t| t.handle == handle)
        .and_then(|t| t.tab_id.as_deref());
    terminals
        .iter()
        .filter(|t| tab.is_some() && t.tab_id.as_deref() == tab && t.handle != handle)
        .map(|t| t.handle.clone())
        .collect()
}
