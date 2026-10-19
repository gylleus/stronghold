//! Decision resolution jobs and their UI feedback.

use super::StrongholdApp;
use crate::control::{ControlError, commands::Reply};
use crate::orca::{OrcaClient, gates::ResolvedGate};
use crate::ui::gates::{GatePanel, Resolution};
use crossbeam_channel::Receiver;
use std::collections::{BTreeMap, BTreeSet};

type GateReply = Result<ResolvedGate, String>;
#[derive(Default)]
pub(super) struct AppGates {
    pub panel: GatePanel,
    /// Persisted notification deduplication.
    pub seen: BTreeSet<String>,
    /// Confirmed resolutions override older snapshots still in flight.
    pub resolved: BTreeSet<String>,
    /// Control callers receive the same eventual result as UI clicks.
    jobs: BTreeMap<String, (Receiver<GateReply>, Option<Reply>, bool)>,
}

impl StrongholdApp {
    /// The same decisions are available from the King and coordinator details.
    pub(super) fn gate_section(&mut self, ui: &mut eframe::egui::Ui, run: Option<&str>) {
        let action = self
            .data
            .as_ref()
            .and_then(|data| self.gates.panel.show(ui, data, run));
        if let Some(action) = action {
            self.resolve_gate(action, None, true);
        }
    }

    /// Duplicate clicks share no mutation; a pending job rejects the second request.
    pub(super) fn resolve_gate(
        &mut self,
        action: Resolution,
        reply: Option<Reply>,
        attended: bool,
    ) {
        let gate = self
            .data
            .as_ref()
            .into_iter()
            .flat_map(|d| d.gates.values())
            .flatten()
            .find(|g| g.id == action.gate_id && g.pending())
            .cloned();
        let error = if self.gates.jobs.contains_key(&action.gate_id) {
            Some("This gate is already being resolved".to_string())
        } else if action.resolution.trim().is_empty() {
            Some("Resolution must not be empty".to_string())
        } else if gate.is_none() {
            Some("Pending gate not found; refresh and try again".to_string())
        } else {
            None
        };
        if let Some(error) = error {
            if let Some(reply) = reply {
                reply.send(Err(ControlError::failed(&error)));
            }
            self.gates.panel.errors.insert(action.gate_id, error);
            return;
        }
        let gate = gate.unwrap();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let id = gate.id.clone();
        let spawned = std::thread::Builder::new()
            .name("resolve-gate".into())
            .spawn(move || {
                let _ = tx.send(OrcaClient::new().resolve_gate(&gate, &action.resolution));
            });
        if let Err(e) = spawned {
            if let Some(reply) = reply {
                reply.send(Err(ControlError::failed(e.to_string())));
            }
            self.gates.panel.errors.insert(id, e.to_string());
            return;
        }
        self.gates.panel.errors.remove(&id);
        self.gates.panel.busy.insert(id.clone());
        self.gates.jobs.insert(id, (rx, reply, attended));
    }

    /// Applies only completed jobs, leaving the UI thread free while Orca responds.
    pub(super) fn poll_gates(&mut self) {
        let finished: Vec<_> = self
            .gates
            .jobs
            .iter()
            .filter_map(|(id, (rx, _, _))| match rx.try_recv() {
                Ok(result) => Some((id.clone(), result)),
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    Some((id.clone(), Err("Gate resolver stopped".into())))
                }
                Err(crossbeam_channel::TryRecvError::Empty) => None,
            })
            .collect();
        for (id, result) in finished {
            let (_, reply, attended) = self.gates.jobs.remove(&id).unwrap();
            self.gates.panel.busy.remove(&id);
            match result {
                Ok(result) => {
                    if attended && let Some(snapshot) = &self.snapshot {
                        for id in super::attention::gate_targets(snapshot, &result.gate) {
                            self.remove_attention(&id);
                        }
                    }
                    self.gates.panel.resolved(&result);
                    self.gates.resolved.insert(id.clone());
                    if let Some(data) = &mut self.data {
                        for gates in data.gates.values_mut() {
                            gates.retain(|g| g.id != id);
                        }
                    }
                    if let Some(reply) = reply {
                        reply.send(Ok(
                            serde_json::to_value(result).expect("serializable gate resolution")
                        ));
                    }
                    self.poller.send(crate::poller::PollerCommand::RefreshNow);
                }
                Err(error) => {
                    if let Some(reply) = reply {
                        reply.send(Err(ControlError::failed(&error)));
                    }
                    self.gates.panel.errors.insert(id, error);
                }
            }
        }
    }

    /// Uses the normal notification delivery and click routing.
    pub(super) fn notify_gates(&mut self) {
        let notices = self
            .data
            .as_ref()
            .map(|d| crate::notify::gates::new_gates(d, &mut self.gates.seen))
            .unwrap_or_default();
        for notice in notices {
            self.raise(notice);
        }
    }
}
