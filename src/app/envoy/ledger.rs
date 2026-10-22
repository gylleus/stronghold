use super::*;
use crate::envoy::ledger::{DeliveryError, LedgerAction, Proposal};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) struct WriteJob {
    id: String,
    result: Receiver<Result<(), DeliveryError>>,
}

pub(super) struct ResolveJob {
    command: EnvoyCommand,
    reply: Reply,
    result: Receiver<Result<Proposal, String>>,
}

impl AppEnvoy {
    pub(super) fn approve_ledger(&mut self, id: &str, revision: u64) -> Result<bool, String> {
        self.approve_ledger_with(id, revision, crate::ledger::search::call_tool)
    }

    pub(super) fn approve_ledger_with(
        &mut self,
        id: &str,
        revision: u64,
        client: impl FnMut(&str, Value) -> Result<Value, String> + Send + 'static,
    ) -> Result<bool, String> {
        if self.dispatch_blocked {
            return Err(
                "Dispatch paused after settings persistence failure; save settings again".into(),
            );
        }
        let dry_run = self.settings.dry_run;
        // Persist approval before starting the external write; restarts never replay it.
        let draft = self
            .queue()?
            .approve_ledger(id, revision, dry_run, now_ms())?;
        if dry_run {
            return Ok(false);
        }
        let (send, result) = mpsc::channel();
        let wake = self.ledger_wake.clone();
        match std::thread::Builder::new()
            .name("envoy-ledger".into())
            .spawn(move || {
                let result = crate::envoy::ledger::deliver(&draft, client);
                let _ = send.send(result);
                if let Some(wake) = wake {
                    wake.request_repaint();
                }
            }) {
            Ok(_) => self.ledger_jobs.push(WriteJob {
                id: id.into(),
                result,
            }),
            Err(_) => {
                self.queue()?
                    .finish(id, Err("Cannot start Ledger writer".into()), now_ms())?
            }
        }
        Ok(false)
    }

    pub(super) fn poll_ledger(&mut self) -> Vec<Incoming> {
        let mut notices = Vec::new();
        for job in std::mem::take(&mut self.ledger_resolutions) {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => {
                    self.ledger_resolutions.push(job);
                    continue;
                }
                Err(TryRecvError::Disconnected) => Err("Ledger lookup stopped".into()),
            };
            let result = crate::envoy::authorize(self, &job.command.origin)
                .and(result)
                .and_then(|proposal| {
                    self.store_ledger_request(&job.command.method, &job.command.args, proposal)
                });
            if let Ok(value) = &result {
                notices.push(cleanup::draft_notice(&value["draft"]));
            }
            job.reply.send(result.map_err(ControlError::invalid_params));
        }
        let mut completed = Vec::new();
        self.ledger_jobs.retain(|job| {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => {
                    Err(DeliveryError::Other("Ledger writer stopped".into()))
                }
            };
            completed.push((job.id.clone(), result));
            false
        });
        for (id, result) in completed {
            let failed = result.is_err();
            let edit_applied = matches!(result, Err(DeliveryError::ProvenanceAppend));
            if let Err(error) = self
                .queue()
                .and_then(|q| q.finish_ledger(&id, result, now_ms()))
            {
                self.error = Some(error);
            } else if failed {
                let mut notice = cleanup::draft_notice(&json!({"id":id}));
                notice.severity = Severity::Warn;
                notice.message = if edit_applied {
                    "Edit applied; source unconfirmed. Check the entry and request a revision."
                } else {
                    "Ledger write not confirmed. Check the entry before approving again."
                }
                .into();
                notices.push(notice);
            }
        }
        notices
    }

    pub(super) fn ledger_request(&mut self, method: &str, args: &Value) -> Result<Value, String> {
        let (proposal, _, _) = Proposal::parse(args)?;
        if proposal.action == LedgerAction::Edit {
            return Err("Ledger edit requires target resolution".into());
        }
        self.store_ledger_request(method, args, proposal)
    }

    pub(super) fn resolve_ledger_with(
        &mut self,
        command: EnvoyCommand,
        reply: Reply,
        client: impl FnMut(&str, Value) -> Result<Value, String> + Send + 'static,
    ) {
        let parsed = crate::envoy::authorize(self, &command.origin)
            .and_then(|_| Proposal::parse(&command.args));
        let (mut proposal, _, _) = match parsed {
            Ok(parsed) => parsed,
            Err(error) => {
                reply.send(Err(ControlError::invalid_params(error)));
                return;
            }
        };
        let (send, result) = mpsc::channel();
        let wake = self.ledger_wake.clone();
        match std::thread::Builder::new()
            .name("envoy-ledger-lookup".into())
            .spawn(move || {
                let result = proposal.resolve(client).map(|()| proposal);
                let _ = send.send(result);
                if let Some(wake) = wake {
                    wake.request_repaint();
                }
            }) {
            Ok(_) => self.ledger_resolutions.push(ResolveJob {
                command,
                reply,
                result,
            }),
            Err(_) => reply.send(Err(ControlError::invalid_params(
                "Cannot start Ledger lookup",
            ))),
        }
    }

    fn store_ledger_request(
        &mut self,
        method: &str,
        args: &Value,
        proposal: Proposal,
    ) -> Result<Value, String> {
        let (_, rationale, link) = Proposal::parse(args)?;
        proposal.validate(&rationale, &link)?;
        let draft = if method == "envoy_revise_ledger" {
            let revision = args["revision"]
                .as_u64()
                .ok_or("revision must be an integer")?;
            self.queue()?.revise_ledger(
                required(args, "id")?,
                revision,
                proposal,
                &rationale,
                &link,
                now_ms(),
            )?
        } else {
            self.queue()?
                .create(Draft::ledger(proposal, rationale, link, now_ms()))?
        };
        Ok(json!({"draft":draft}))
    }
}
