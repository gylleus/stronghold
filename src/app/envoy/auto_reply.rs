use super::*;
use crate::envoy::auto_reply::{self, Context, Identity, Record, Request, Status, Store, Verified};
use crate::envoy::settings::Rule;

/// How long a reply awaiting its re-check waits for a starting or replacement session or the
/// user's Slack id.
const RESUME_WAIT_MS: i64 = 120_000;
/// A reply last changed longer ago may have been answered by a person meanwhile.
const RESUME_MAX_AGE_MS: i64 = 30 * 60_000;

fn scan_values(value: &Value) -> Result<(), String> {
    match value {
        Value::String(s) => crate::envoy::secrets::scan(s),
        Value::Array(a) => a.iter().try_for_each(scan_values),
        Value::Object(o) => o.values().try_for_each(scan_values),
        _ => Ok(()),
    }
}

impl AppEnvoy {
    pub fn auto_replies(&self) -> &[Record] {
        self.auto_replies.as_ref().map_or(&[], Store::records)
    }

    pub(super) fn check_auto_reply(
        &self,
        event: &InboundEvent,
        draft: &Draft,
    ) -> Result<(), String> {
        if self.handle.is_none() || self.dispatch_blocked {
            return Err("Envoy is stopped or paused".into());
        }
        let request = draft
            .auto_reply
            .as_ref()
            .ok_or("auto-reply was not requested")?;
        let store = self
            .auto_replies
            .as_ref()
            .ok_or("auto-reply store unavailable")?;
        if store.was_refused(&event.id()) {
            return Err(
                "an earlier draft on this event was refused for a secret-shaped value".into(),
            );
        }
        let thread = self.inbox.thread(event);
        let thread: Vec<_> = thread.iter().collect();
        let findings = self.findings_for(event, now_ms());
        let context = Context {
            settings: &self.settings,
            user_id: self.user_id(),
            user_name: &crate::user::name(),
            addressed: self.addressee(event, &thread, &[]).addressee == addressee::Addressee::User,
            first: store.first(&event.id(), request.attempt),
            now_ms: now_ms(),
            findings: &findings,
            thread: &thread,
        };
        auto_reply::check(event, draft, &request.sources, &context)
    }

    pub(super) fn create_reply(&mut self, args: &Value) -> Result<Value, String> {
        let target: ReplyTo = serde_json::from_value(args["in_reply_to"].clone())
            .map_err(|_| "in_reply_to requires conversation and ts")?;
        self.settings.check_write(&target.conversation)?;
        let event = self
            .inbox
            .get(&format!("{}:{}", target.conversation, target.ts))
            .ok_or("Draft must reply to a retained inbox event")?
            .clone();
        let requested = match args.get("auto_reply") {
            None => false,
            Some(v) => v.as_bool().ok_or("auto_reply must be a boolean")?,
        };
        let thread_key = auto_reply::decision_thread(&event);
        let mark = self
            .auto_replies
            .as_mut()
            .ok_or("auto-reply store unavailable".to_owned())
            .and_then(|s| {
                s.attempt_in_thread(
                    &event.id(),
                    Some(&thread_key),
                    self.settings.ruling,
                    now_ms(),
                )
            });
        if requested
            && let Err(reason) =
                scan_values(args).and_then(|()| crate::envoy::secrets::scan(&event.text))
        {
            let record = Record {
                draft_id: format!("refused-{}", mark.as_ref().map_or(0, |(n, _)| *n)),
                event_id: event.id(),
                conversation: event.conversation.clone(),
                thread_root: auto_reply::thread_root(&event),
                asker: event.user.clone(),
                asker_name: event.user.clone(),
                asker_is_bot: false,
                question: String::new(),
                text: String::new(),
                sources: vec![],
                thread_link: event
                    .permalink
                    .clone()
                    .filter(|link| crate::envoy::secrets::scan(link).is_ok())
                    .unwrap_or_default(),
                status: Status::Refused,
                created_ms: now_ms(),
                updated_ms: now_ms(),
                notified: false,
                reason: Some(reason.clone()),
                findings: vec![],
                rule: if self.settings.ruling {
                    Rule::Ruling
                } else {
                    Rule::Factual
                },
                requester: None,
                karl_asked: None,
            };
            let id = record.draft_id.clone();
            let missing_link = record.thread_link.is_empty();
            if let Some(store) = &mut self.auto_replies {
                store.refuse(record)?;
            }
            if missing_link
                && self
                    .worker()
                    .and_then(|w| {
                        w.submit(Work::RecordLink {
                            id: id.clone(),
                            event,
                        })
                    })
                    .is_ok()
            {
                self.pending_record_links.insert(id);
            }
            return Err(format!("Auto-reply refused: {reason}"));
        }
        let thread = optional(args, "thread_ts")?
            .map(str::to_owned)
            .or_else(|| event.thread_ts.clone())
            .or_else(|| {
                (requested && !event.conversation.starts_with('D')).then(|| event.ts.clone())
            });
        let mut draft = Draft::reply(
            target,
            thread,
            required(args, "text")?.into(),
            required(args, "rationale")?.into(),
            now_ms(),
        );
        draft.content_kind = crate::envoy::content::ContentKind::from_args(args)?;
        draft.manual_approval = match args.get("manual_approval") {
            None => false,
            Some(v) => v.as_bool().ok_or("manual_approval must be a boolean")?,
        };
        draft.question = optional(args, "question")?.map(str::to_owned);
        draft.slack_link = event.permalink.clone();
        let refused = self
            .auto_replies
            .as_ref()
            .is_some_and(|s| s.was_refused(&event.id()));
        if requested || refused {
            let sources = args
                .get("sources")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map(|v| v.unwrap_or_default());
            let malformed = sources.is_err();
            let mut request = Request {
                sources: sources.unwrap_or_default(),
                attempt: mark.as_ref().map_or(0, |(n, _)| *n),
                decided: mark.as_ref().is_ok_and(|(attempt, _)| {
                    self.auto_replies
                        .as_ref()
                        .is_some_and(|s| s.decided(&event.id(), *attempt))
                }),
                ..Default::default()
            };
            let oversized = request.sources.len() > 20
                || request
                    .sources
                    .iter()
                    .any(|s| s.reference.chars().count() > 1000);
            if oversized {
                request.sources.clear();
            }
            draft.auto_reply = Some(request);
            let result = if refused {
                Err("an earlier draft on this event was refused for a secret-shaped value".into())
            } else if self.settings.ruling
                && let Some(reason) = draft.manual_hold()
            {
                Err(reason.into())
            } else if mark.is_err() {
                Err("auto-reply store unavailable".into())
            } else if malformed {
                Err("sources must have a recognized kind and string ref".into())
            } else if oversized && self.settings.ruling {
                // Cleared sources would otherwise pass the ruling, which needs none.
                Err("supply at most 20 bounded sources".into())
            } else {
                self.check_auto_reply(&event, &draft)
            };
            let request = draft.auto_reply.as_mut().unwrap();
            match result {
                Ok(()) => request.verifying = true,
                Err(reason) => request.hold = Some(reason),
            }
        }
        let draft = self.queue()?.create(draft)?;
        if draft.auto_reply.as_ref().is_some_and(|r| r.verifying) {
            let result = self.worker().and_then(|w| {
                w.submit(Work::VerifyAutoReply {
                    id: draft.id.clone(),
                    revision: draft.revision,
                    event,
                })
            });
            if let Err(reason) = result {
                self.hold_auto_reply(&draft.id, &reason)?;
            }
        }
        Ok(json!({"draft":self.queue()?.get(&draft.id)}))
    }

    pub(super) fn hold_auto_reply(&mut self, id: &str, reason: &str) -> Result<(), String> {
        if self
            .queue()?
            .get(id)
            .is_none_or(|d| d.status != DraftStatus::Pending)
        {
            return Ok(());
        }
        self.queue()?.cancel_auto_reply(id, reason, false)?;
        if let Some(store) = &mut self.auto_replies {
            store.finish(id, Status::Cancelled, now_ms())?;
        }
        Ok(())
    }

    pub(super) fn verified_auto_reply(
        &mut self,
        id: &str,
        revision: u64,
        result: Result<Identity, String>,
    ) -> Result<Option<Incoming>, String> {
        let Some(mut draft) = self.queue()?.get(id).cloned() else {
            return Ok(None);
        };
        // Results wait for the resume's own re-check: one seen while no session runs would hold
        // the reply.
        if draft.status != DraftStatus::Pending
            || draft.revision != revision
            || !draft.auto_reply.as_ref().is_some_and(|r| r.verifying)
            || self.drafts.as_ref().is_some_and(|q| q.resuming(id))
        {
            return Ok(None);
        }
        let attempt = (|| {
            let event = self.reply_event(&draft)?;
            self.check_auto_reply(&event, &draft)?;
            let identity = result?;
            let request = draft.auto_reply.as_mut().unwrap();
            request.verifying = false;
            request.verified = Some(Verified {
                revision,
                thread: draft.thread_ts.clone(),
            });
            let (rule, _) = self.settings.auto_send(&draft, self.user_id(), true)?;
            let record = Record {
                draft_id: id.into(),
                event_id: event.id(),
                conversation: event.conversation.clone(),
                thread_root: auto_reply::thread_root(&event),
                asker: event.user.clone(),
                asker_name: identity.asker_name,
                asker_is_bot: identity.asker_is_bot,
                question: event.text.chars().take(300).collect(),
                text: crate::envoy::message::body(&draft.text).into(),
                sources: draft.auto_reply.as_ref().unwrap().sources.clone(),
                thread_link: identity.thread_link,
                status: Status::Reserved,
                created_ms: now_ms(),
                updated_ms: now_ms(),
                notified: false,
                reason: None,
                findings: self.evidence(&draft.auto_reply.as_ref().unwrap().sources),
                rule,
                requester: None,
                karl_asked: None,
            };
            self.auto_replies
                .as_mut()
                .ok_or("auto-reply store unavailable")?
                .reserve(record)?;
            self.queue()?
                .auto_reply_state(id, draft.auto_reply.clone().unwrap())?;
            self.schedule_draft(id)
        })();
        attempt.err().map_or(Ok(None), |reason| {
            self.hold_with_notice(id, &reason).map(Some)
        })
    }

    fn reply_event(&self, draft: &Draft) -> Result<InboundEvent, String> {
        let target = draft.in_reply_to.as_ref().ok_or("reply target missing")?;
        self.inbox
            .get(&format!("{}:{}", target.conversation, target.ts))
            .cloned()
            .ok_or_else(|| "event is no longer retained".into())
    }

    pub(super) fn hold_with_notice(&mut self, id: &str, reason: &str) -> Result<Incoming, String> {
        self.hold_auto_reply(id, reason)?;
        let draft = self.queue()?.get(id).cloned().ok_or("draft disappeared")?;
        Ok(self.draft_notice(&json!(draft)))
    }

    /// Holds the drafts `stale` picks and cancels their queued sends: automatic ones, or all if
    /// `manual`.
    pub(super) fn cancel_automatic(
        &mut self,
        reason: &str,
        manual: bool,
        stale: impl Fn(&Draft) -> bool,
    ) -> Result<(), String> {
        let drafts: Vec<_> = self
            .drafts()
            .iter()
            .filter(|d| {
                stale(d) && matches!(d.status, DraftStatus::Pending | DraftStatus::Approved)
            })
            .cloned()
            .collect();
        // Signal every queued send before a failed persistence write can stop cancellation.
        if let Some(worker) = &self.worker {
            for draft in &drafts {
                if draft.status == DraftStatus::Approved && (draft.automatic || manual) {
                    worker.cancel_send(&draft.id);
                }
            }
        }
        let mut error = None;
        for draft in drafts {
            if draft.status == DraftStatus::Pending
                && let Err(e) = self.hold_auto_reply(&draft.id, reason)
            {
                error.get_or_insert(e);
            }
        }
        error.map_or(Ok(()), Err)
    }

    /// Asks the worker for the permalink of an automatic ask's thread once it has posted.
    pub(super) fn link_ask_record(
        &mut self,
        id: &str,
        receipt: &crate::envoy::channel::SendReceipt,
    ) {
        let unlinked = self.auto_replies().iter().any(|r| {
            r.draft_id == id
                && r.requester.is_some()
                && r.thread_link.is_empty()
                && r.status == Status::Sent
        });
        if !unlinked {
            return;
        }
        let thread_ts = self.queue().ok().and_then(|q| q.get(id)?.thread_ts.clone());
        let event = InboundEvent {
            channel_kind: "slack".into(),
            conversation: receipt.conversation.clone(),
            ts: receipt.ts.clone(),
            thread_ts,
            user: String::new(),
            user_name: String::new(),
            text: String::new(),
            kind: crate::envoy::channel::EventKind::ThreadReply,
            permalink: None,
            email: None,
        };
        if self
            .worker()
            .and_then(|w| {
                w.submit(Work::RecordLink {
                    id: id.into(),
                    event,
                })
            })
            .is_ok()
        {
            self.pending_record_links.insert(id.into());
        }
    }

    pub(super) fn reconcile_auto_replies(&mut self, restarting: bool) -> Result<(), String> {
        let records: Vec<_> = self
            .auto_replies()
            .iter()
            .filter(|r| r.status == Status::Reserved)
            .cloned()
            .collect();
        for record in records {
            let status = match self.drafts().iter().find(|d| d.id == record.draft_id) {
                Some(d) if d.status == DraftStatus::Sent && d.automatic => Some(Status::Sent),
                Some(d) if d.status == DraftStatus::DryRunSent && d.automatic => {
                    Some(Status::DryRun)
                }
                Some(d) if d.status == DraftStatus::Failed => Some(Status::Failed),
                // A verifying draft keeps its reservation until its re-check settles.
                Some(d)
                    if d.status == DraftStatus::Rejected
                        || (d.status == DraftStatus::Pending
                            && !d.automatic
                            && !d.auto_reply.as_ref().is_some_and(|r| r.verifying)) =>
                {
                    Some(Status::Cancelled)
                }
                None if restarting => Some(Status::Failed),
                _ => None,
            };
            if let Some(status) = status
                && let Some(store) = &mut self.auto_replies
            {
                store.finish(&record.draft_id, status, now_ms())?;
            }
        }
        Ok(())
    }

    /// Re-checks replies that were automatic at a restart or a session loss; once
    /// [`RESUME_WAIT_MS`] passes without a running Envoy, the check holds them.
    pub fn resume_auto_replies(&mut self, starting: bool, now: i64) -> Vec<Incoming> {
        let Some(since) = self.drafts.as_mut().and_then(|q| q.resume_since(now)) else {
            return Vec::new();
        };
        // A starting or replacement session, or the user's Slack id still resolving, gets a
        // moment.
        let unready = (self.handle.is_none() && (starting || self.session_lost))
            || (self.handle.is_some() && self.user_id().is_empty());
        if unready && now.saturating_sub(since) < RESUME_WAIT_MS {
            return Vec::new();
        }
        let ids = self
            .drafts
            .as_mut()
            .map(DraftQueue::take_resume)
            .unwrap_or_default();
        let mut notices = Vec::new();
        for id in ids {
            let Some(draft) = self
                .drafts()
                .iter()
                .find(|d| {
                    d.id == id
                        && d.status == DraftStatus::Pending
                        && d.auto_reply.as_ref().is_some_and(|r| r.verifying)
                })
                .cloned()
            else {
                continue;
            };
            let result = if now.saturating_sub(draft.updated_ms) > RESUME_MAX_AGE_MS {
                Err("automatic reply paused: too long passed before its re-check".into())
            } else {
                self.reply_event(&draft).and_then(|event| {
                    self.check_auto_reply(&event, &draft)?;
                    self.worker()?.submit(Work::VerifyAutoReply {
                        id: id.clone(),
                        revision: draft.revision,
                        event,
                    })
                })
            };
            if let Err(reason) = result {
                match self.hold_with_notice(&id, &reason) {
                    Ok(notice) => notices.push(notice),
                    Err(error) => self.error = Some(error),
                }
            }
        }
        notices
    }

    pub(super) fn auto_reply_notices(&mut self) -> Vec<Incoming> {
        let records: Vec<_> = self
            .auto_replies()
            .iter()
            .filter(|r| {
                !r.notified
                    && !self.pending_record_links.contains(&r.draft_id)
                    && matches!(r.status, Status::Sent | Status::DryRun | Status::Refused)
            })
            .cloned()
            .collect();
        let mut notices = Vec::new();
        for record in records {
            let refused = record.status == Status::Refused;
            let title = if refused {
                format!("Envoy refused a draft for {}", record.asker_name)
            } else if record.requester.is_some() {
                format!("Envoy sent an ask to {}", record.asker_name)
            } else {
                format!("Envoy replied to {}", record.asker_name)
            };
            let status = match (record.status, record.rule) {
                (Status::DryRun, Rule::Ruling) => "Would have sent under the ruling (dry run)",
                (Status::DryRun, _) => "Would have sent (dry run)",
                (_, Rule::Ruling) => "Sent under the ruling",
                _ => "Sent",
            };
            let body = if refused {
                format!(
                    "{} in {}: {}",
                    record.asker_name,
                    record.conversation,
                    record.reason.as_deref().unwrap_or("secret-shaped value")
                )
            } else if let Some(requester) = &record.requester {
                format!("Asked by {requester}\n{status}: {}", record.text)
            } else {
                let evidence: String = record
                    .findings
                    .iter()
                    .map(|e| format!("Evidence: {}#{} ({})\n", e.job, e.fact, e.transcript))
                    .collect();
                format!(
                    "{evidence}{} asked: {}\n{status}: {}",
                    record.asker_name, record.question, record.text
                )
            };
            let mut notice = Incoming::new(
                Source::Envoy,
                if refused {
                    Severity::Warn
                } else {
                    Severity::Info
                },
                &title,
                &body.chars().take(1000).collect::<String>(),
            );
            notice.url = (!record.thread_link.is_empty()).then_some(record.thread_link.clone());
            notice.target = Some(format!("envoy:auto-reply:{}", record.draft_id));
            notice.sender = notice.target.clone();
            if let Some(store) = &mut self.auto_replies
                && let Err(error) = store.notified(&record.event_id, &record.draft_id)
            {
                self.error = Some(error);
                continue;
            }
            notices.push(notice);
        }
        notices
    }
}

#[cfg(test)]
#[path = "auto_reply_tests.rs"]
mod tests;
