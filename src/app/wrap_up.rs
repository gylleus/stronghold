//! Done-report plans are read-only until Karl confirms. Re-evaluate before acting.
use super::{StrongholdApp, now_ms};
use crate::{
    actions::{Action, ActionId, ActionResult},
    attention::Entry,
    model::NodeId,
    orca::{OrcaClient, TerminalInput, TerminalStatus},
    wrap_up::{self, Plan, Step, TerminalState},
};
use crossbeam_channel::Receiver;
use eframe::egui;
use std::collections::BTreeMap;

struct Evidence {
    states: BTreeMap<String, TerminalState>,
    cleanup: crate::worktrees::Plan,
}
enum Stage {
    Reading {
        rx: Receiver<Result<Evidence, String>>,
        entries: Vec<Entry>,
        confirmed: Option<Plan>,
    },
    Review(Plan),
    Message(String),
}
#[derive(Default)]
pub(super) struct WrapUp {
    stage: Option<Stage>,
    pending: BTreeMap<ActionId, (NodeId, String, bool)>,
}

impl StrongholdApp {
    pub(super) fn request_wrap_up(&mut self, ids: &[NodeId]) {
        if self.wrap_up.stage.is_some() {
            return;
        }
        let entries = self
            .attention
            .ordered_entries()
            .iter()
            .filter(|e| ids.iter().any(|id| id.as_str() == e.node_id) && wrap_up::is_done(e))
            .cloned()
            .collect();
        self.read_wrap_plan(entries, None);
    }

    fn read_wrap_plan(&mut self, entries: Vec<Entry>, confirmed: Option<Plan>) {
        let handles: Vec<_> = entries
            .iter()
            .map(|e| e.handle.clone())
            .filter(|h| !h.is_empty())
            .collect();
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let client = OrcaClient::new().without_sender_identity();
            let result = (|| {
                let cleanup = crate::worktrees::evaluate_stale(&client, now_ms())?;
                let terminals = client.terminal_list().map_err(|e| e.to_string())?;
                if terminals.truncated {
                    return Err("Terminal list was truncated".into());
                }
                let mut states = BTreeMap::new();
                for h in handles {
                    let state = if !terminals.terminals.iter().any(|t| t.handle == h) {
                        TerminalState::Gone
                    } else {
                        match client.terminal_read(&h, None, Some(1)) {
                            Ok(read) => match read.status {
                                Some(TerminalStatus::Running) => TerminalState::Live,
                                Some(TerminalStatus::Exited) => TerminalState::Dead,
                                _ => TerminalState::Unknown("no process status".into()),
                            },
                            Err(e) => TerminalState::Unknown(e.to_string()),
                        }
                    };
                    states.insert(h, state);
                }
                Ok(Evidence { states, cleanup })
            })();
            let _ = tx.send(result);
        });
        self.wrap_up.stage = Some(Stage::Reading {
            rx,
            entries,
            confirmed,
        });
    }

    pub(super) fn wrap_up_ui(&mut self, ctx: &egui::Context) {
        if let Some(Stage::Reading { rx, .. }) = &self.wrap_up.stage {
            match rx.try_recv() {
                Ok(result) => {
                    let Some(Stage::Reading {
                        entries, confirmed, ..
                    }) = self.wrap_up.stage.take()
                    else {
                        unreachable!()
                    };
                    let fresh = self.data.as_ref().is_some_and(|d| {
                        d.errors.is_empty()
                            && d.fresh_at_ms
                                .is_some_and(|at| now_ms().saturating_sub(at) < 30_000)
                    });
                    match (result, self.snapshot.as_ref().filter(|_| fresh)) {
                        (Ok(evidence), Some(snapshot)) => {
                            // A replaced or acknowledged report never inherits an old confirmation.
                            let current: Vec<_> = entries
                                .into_iter()
                                .filter(|e| {
                                    self.attention.ordered_entries().iter().any(|n| {
                                        n.report.as_ref().map(|r| &r.id)
                                            == e.report.as_ref().map(|r| &r.id)
                                    })
                                })
                                .collect();
                            let plan = wrap_up::plan(
                                &current,
                                snapshot,
                                &evidence.states,
                                &evidence.cleanup,
                            );
                            if confirmed.as_ref() == Some(&plan) {
                                self.execute_wrap_up(plan);
                            } else {
                                self.wrap_up.stage = Some(Stage::Review(plan));
                            }
                        }
                        (Err(e), _) => {
                            self.wrap_up.stage =
                                Some(Stage::Message(format!("Cannot plan wrap up: {e}")))
                        }
                        (_, None) => {
                            self.wrap_up.stage = Some(Stage::Message(
                                "Clan data is stale or incomplete; retry after a successful poll"
                                    .into(),
                            ))
                        }
                    }
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.wrap_up.stage = Some(Stage::Message(
                        "Wrap-up evaluation stopped; nothing changed".into(),
                    ))
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }
        let Some(stage) = &self.wrap_up.stage else {
            return;
        };
        let mut response = crate::ui::wrap_up::Response::None;
        egui::Window::new("Wrap up")
            .collapsible(false)
            .resizable(true)
            .default_width(620.0)
            .show(ctx, |ui| match stage {
                Stage::Reading { confirmed, .. } => {
                    ui.spinner();
                    ui.label(if confirmed.is_some() {
                        "Rechecking the plan… If anything changed, confirm the new plan."
                    } else {
                        "Checking terminals and worktrees…"
                    });
                    if ui.button("Cancel").clicked() {
                        response = crate::ui::wrap_up::Response::Cancel;
                    }
                }
                Stage::Review(plan) => response = crate::ui::wrap_up::plan(ui, plan),
                Stage::Message(message) => {
                    ui.label(message);
                    if ui.button("Close").clicked() {
                        response = crate::ui::wrap_up::Response::Cancel;
                    }
                }
            });
        match response {
            crate::ui::wrap_up::Response::Cancel => self.wrap_up.stage = None,
            crate::ui::wrap_up::Response::Confirm => {
                if let Some(Stage::Review(plan)) = self.wrap_up.stage.take() {
                    let entries = self
                        .attention
                        .ordered_entries()
                        .iter()
                        .filter(|e| {
                            plan.rows.iter().any(|r| {
                                r.node_id.as_str() == e.node_id
                                    && e.report.as_ref().is_some_and(|p| p.id == r.report_id)
                            })
                        })
                        .cloned()
                        .collect();
                    self.read_wrap_plan(entries, Some(plan));
                }
            }
            _ => {}
        }
    }

    fn execute_wrap_up(&mut self, plan: Plan) {
        let mut cleanup = Vec::new();
        let mut certs = Vec::new();
        for row in plan.rows.into_iter().filter(|r| r.refused.is_none()) {
            if let Some(path) = row.cleanup {
                cleanup.push(path);
            }
            let close = matches!(row.step, Step::Close(_));
            if close && let Some(node) = self.snapshot.as_ref().and_then(|s| s.node(&row.node_id)) {
                let node = node.clone();
                certs.extend(self.death_certificate(&node, crate::graveyard::Cause::Closed, None));
            }
            let action = match row.step {
                Step::Tell(handle) => Some(Action::Send {
                    handle,
                    input: TerminalInput::line(wrap_up::PROTOCOL),
                }),
                Step::Close(handle) => Some(Action::CloseTerminal { handle, tab: false }),
                Step::None => None,
            };
            if let Some(action) = action {
                self.attention_input(&action);
                self.farm.prepare_wrap_up(row.node_id.clone());
                let id = self.actions.submit(action);
                self.wrap_up
                    .pending
                    .insert(id, (row.node_id, row.report_id, close));
            }
        }
        self.embalmer
            .enqueue(certs, crate::control::server::now_ms());
        self.worktrees.queue_wrap_cleanup(cleanup);
        self.wrap_up.stage = Some(Stage::Message("Wrap-up requested. Live dwarves keep their reports until they finish; guarded worktrees wait in the cleanup queue.".into()));
    }

    pub(super) fn wrap_up_result(&mut self, result: &ActionResult) {
        let Some((node, report_id, close)) = self.wrap_up.pending.remove(&result.id) else {
            return;
        };
        if result.outcome.is_ok() {
            self.farm.confirm_wrap_up(&node);
        }
        if let Err(error) = &result.outcome {
            self.farm.cancel_wrap_up(&node);
            self.wrap_up.stage = Some(Stage::Message(format!(
                "Wrap up failed for {node}: {error}. Its report is kept."
            )));
        } else if close {
            if let Some(path) = crate::agent_reports::default_path()
                && let Err(e) = crate::agent_reports::Store::open(&path)
                    .and_then(|store| store.wrapped(&report_id))
            {
                log::warn!("archiving wrap-up report: {e}");
            }
            if self
                .attention
                .ordered_entries()
                .iter()
                .any(|e| e.report.as_ref().is_some_and(|r| r.id == report_id))
            {
                self.attention.acknowledge(&node);
                self.farm.set_attention(self.attention.ordered_entries());
                self.overlays_changed = true;
            }
        }
    }
}
