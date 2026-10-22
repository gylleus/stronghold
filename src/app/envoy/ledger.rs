use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) struct WriteJob {
    id: String,
    result: Receiver<Result<(), String>>,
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
        let mut completed = Vec::new();
        self.ledger_jobs.retain(|job| {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => Err("Ledger writer stopped".into()),
            };
            completed.push((job.id.clone(), result));
            false
        });
        for (id, result) in completed {
            let failed = result.is_err();
            if let Err(error) = self.queue().and_then(|q| q.finish(&id, result, now_ms())) {
                self.error = Some(error);
            } else if failed {
                let mut notice = cleanup::draft_notice(&json!({"id":id}));
                notice.severity = Severity::Warn;
                notice.message =
                    "Ledger write not confirmed. Check the entry before approving again.".into();
                notices.push(notice);
            }
        }
        notices
    }

    pub(super) fn ledger_request(&mut self, method: &str, args: &Value) -> Result<Value, String> {
        let (proposal, rationale, link) = crate::envoy::ledger::Proposal::parse(args)?;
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
