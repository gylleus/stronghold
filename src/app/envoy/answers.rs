//! Persist answers before submission, then share the Envoy's serialized input gate.
use super::*;
use crate::{
    agent_reports::{Report, Store},
    attention::Entry,
};

pub(super) struct Answers {
    pub(super) path: PathBuf,
    pub forwarding: Option<(ActionId, String, String)>,
    pub task_forwarding: Option<(ActionId, String)>,
    task_completion: Option<String>,
    task_retry_ms: i64,
    task_enqueue_retry_ms: i64,
    retry: HashMap<(String, String), i64>,
    completion: Option<(String, String)>,
    completion_retry_ms: i64,
}

impl Answers {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            forwarding: None,
            task_forwarding: None,
            task_completion: None,
            task_retry_ms: 0,
            task_enqueue_retry_ms: 0,
            retry: HashMap::new(),
            completion: None,
            completion_retry_ms: 0,
        }
    }

    pub fn busy(&self) -> bool {
        self.forwarding.is_some()
            || self.completion.is_some()
            || self.task_forwarding.is_some()
            || self.task_completion.is_some()
    }

    pub fn flush_task_completion(
        &mut self,
        now: i64,
        replies: Option<&mut crate::envoy::auto_reply::Store>,
    ) -> Result<bool, String> {
        if now < self.task_retry_ms {
            return Ok(false);
        }
        let Some(key) = self.task_completion.as_deref() else {
            return Ok(false);
        };
        if let Some(replies) = replies {
            if let Err(error) = replies.task_approval_delivered(key) {
                self.task_retry_ms = now + 60_000;
                return Err(error);
            }
        } else {
            log::warn!(
                "delivered Envoy task approval without auto-reply store; completion may repeat after recovery"
            );
        }
        self.task_completion = None;
        self.task_retry_ms = 0;
        Ok(true)
    }

    pub fn due<'a>(&self, entries: &'a [Entry], now: i64) -> Option<&'a Report> {
        entries.iter().filter_map(|e| e.report.as_ref()).find(|r| {
            !r.acknowledged
                && r.envoy.as_ref().is_some_and(|item| {
                    item.answer.is_some()
                        && self
                            .retry
                            .get(&(r.id.clone(), item.revision.clone()))
                            .is_none_or(|at| now >= *at)
                })
        })
    }

    /// A failed disk write retries completion, never the already delivered terminal input.
    pub fn flush_completion(
        &mut self,
        now: i64,
        auto_replies: Option<&mut crate::envoy::auto_reply::Store>,
        ruling: bool,
    ) -> std::io::Result<bool> {
        if now < self.completion_retry_ms {
            return Ok(false);
        }
        let Some((id, revision)) = &self.completion else {
            return Ok(false);
        };
        let completed = Store::open(&self.path).and_then(|mut store| {
            if ruling
                && let Some(item) = store
                    .reports
                    .iter()
                    .find(|r| r.id == *id)
                    .and_then(|r| r.envoy.as_ref())
                    .filter(|item| item.revision == *revision)
                && item
                    .answer
                    .as_ref()
                    .is_some_and(|a| matches!(a.answer.as_str(), "yes" | "no" | "text"))
                && let Some(thread) = &item.thread
                && let Some(answered_at) = item.answer_at_ms
            {
                if let Some(replies) = auto_replies {
                    replies
                        .rearm_at(thread, &format!("{id}:{revision}"), answered_at, now)
                        .map_err(std::io::Error::other)?;
                } else {
                    log::warn!(
                        "delivered Envoy answer without auto-reply store; skipping decision grant"
                    );
                }
            }
            store.close_envoy_item(id, revision)
        });
        if let Err(error) = completed {
            self.completion_retry_ms = now + 60_000;
            return Err(error);
        }
        self.completion = None;
        self.completion_retry_ms = 0;
        Ok(true)
    }
}

impl AppEnvoy {
    pub(super) fn flush_task_approvals(&mut self, now: i64) -> Result<(), String> {
        if now < self.answers.task_enqueue_retry_ms {
            return Ok(());
        }
        let pending: Vec<_> = self
            .drafts()
            .iter()
            .filter(|d| {
                d.task_notice_pending
                    && d.kind == DraftKind::TaskProposal
                    && matches!(
                        d.status,
                        DraftStatus::Sent | DraftStatus::DryRunSent | DraftStatus::Failed
                    )
            })
            .cloned()
            .collect();
        for draft in pending {
            let result = self
                .auto_replies
                .as_mut()
                .ok_or("auto-reply store unavailable".to_owned())
                .and_then(|s| s.record_task_approval(&draft, now))
                .and_then(|()| self.queue()?.task_notice_queued(&draft.id));
            if let Err(error) = result {
                self.answers.task_enqueue_retry_ms = now + 60_000;
                return Err(error);
            }
        }
        self.answers.task_enqueue_retry_ms = 0;
        Ok(())
    }

    pub(super) fn task_approval_due(&self, now: i64) -> bool {
        now >= self.answers.task_retry_ms
            && self
                .auto_replies
                .as_ref()
                .is_some_and(|s| s.pending_task_approval().is_some())
    }

    pub(super) fn next_task_approval(&self, now: i64) -> Option<(Action, String)> {
        if self.in_flight().is_some()
            || self.resetting.is_some()
            || now < self.forward_after_ms
            || !self.task_approval_due(now)
        {
            return None;
        }
        let (key, notice) = self.auto_replies.as_ref()?.pending_task_approval()?;
        let payload = json!({"draft":notice.draft,"thread":notice.thread,"title":notice.title,"dispatched":notice.dispatched});
        Some((
            Action::Send {
                handle: self.handle.clone()?,
                input: TerminalInput::line(self.handoff(format!(
                    "Envoy task approved by {}: {payload}",
                    crate::user::name()
                ))),
            },
            key.into(),
        ))
    }

    pub(super) fn task_approval_done(&mut self, result: &ActionResult, now: i64) -> bool {
        if self
            .answers
            .task_forwarding
            .as_ref()
            .is_none_or(|(id, _)| *id != result.id)
        {
            return false;
        }
        let (_, key) = self
            .answers
            .task_forwarding
            .take()
            .expect("matching task approval");
        self.answers.task_retry_ms = now + 60_000;
        if result.outcome.is_err() {
            return false;
        }
        let fresh = self.context.fresh;
        self.context.forwarded(1, now);
        self.context.fresh = fresh;
        self.answers.task_completion = Some(key);
        self.answers.task_retry_ms = 0;
        self.answers
            .flush_task_completion(now, self.auto_replies.as_mut())
            .unwrap_or_else(|e| {
                log::warn!("saving delivered Envoy task approval: {e}");
                false
            })
    }

    pub(super) fn next_answer(
        &self,
        entries: &[Entry],
        now: i64,
    ) -> Option<(Action, String, String)> {
        if self.in_flight().is_some() || self.resetting.is_some() || now < self.forward_after_ms {
            return None;
        }
        let report = self.answers.due(entries, now)?;
        let item = report.envoy.as_ref()?;
        let note = item.thread.as_deref().and_then(|thread| {
            let (conversation, ts) = thread.split_once(':')?;
            self.notes.as_ref()?.for_thread(conversation, ts)
        });
        Some((
            Action::Send {
                handle: self.handle.clone()?,
                input: TerminalInput::line(self.handoff(
                    report.answer_line(&crate::user::name(), note.map(|n| n.text.as_str()))?,
                )),
            },
            report.id.clone(),
            item.revision.clone(),
        ))
    }

    pub(super) fn answer_done(&mut self, result: &ActionResult, now: i64) -> bool {
        if self
            .answers
            .forwarding
            .as_ref()
            .is_none_or(|(id, _, _)| *id != result.id)
        {
            return false;
        }
        let (_, item, revision) = self.answers.forwarding.take().expect("matching answer");
        self.answers
            .retry
            .insert((item.clone(), revision.clone()), now + 60_000);
        if result.outcome.is_ok() {
            let fresh = self.context.fresh;
            self.context.forwarded(1, now);
            // Keep the handoff for the first event batch as well as this answer.
            self.context.fresh = fresh;
            self.answers.completion = Some((item, revision));
            match self.answers.flush_completion(
                now,
                self.auto_replies.as_mut(),
                self.settings.ruling,
            ) {
                Ok(saved) => return saved,
                Err(error) => log::warn!("saving delivered Envoy answer: {error}"),
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_reports::{EnvoyAnswer, EnvoyItem};

    fn queued(dir: &std::path::Path, answer: &str) -> (Report, crate::attention::AttentionQueue) {
        let ask = crate::ask::AskRequest::from_params(&json!({"question":"Choose?", "thread":"C123:1791300000.000001", "origin":{"terminal_handle":"old"}})).unwrap();
        let mut report = Report::new(
            &json!({"kind":"question", "summary":ask.question}),
            ask.origin.clone(),
            1,
        )
        .unwrap();
        report.envoy = Some(EnvoyItem::ask(&ask, report.id.clone()));
        let path = dir.join(crate::agent_reports::FILE);
        Store::open(&path).unwrap().accept(report.clone()).unwrap();
        Store::open(&path)
            .unwrap()
            .queue_envoy_answer(
                &report.id,
                &report.envoy.as_ref().unwrap().revision,
                EnvoyAnswer {
                    answer: answer.into(),
                    text: "Guidance\nwith \"quotes\" and \u{1b}".into(),
                },
                0,
            )
            .unwrap();
        (
            report,
            crate::attention::AttentionQueue::load(dir.join(crate::attention::FILE)),
        )
    }

    struct Sink(crossbeam_channel::Sender<Action>);
    impl crate::actions::ActionExecutor for Sink {
        fn execute(&self, action: &Action) -> Result<(), String> {
            self.0.send(action.clone()).map_err(|e| e.to_string())
        }
    }

    #[test]
    fn every_answer_waits_offline_then_delivers_one_json_line_and_closes() {
        for answer in ["yes", "no", "draft_reply", "ignore", "text"] {
            let dir = tempfile::tempdir().unwrap();
            let (report, mut attention) = queued(dir.path(), answer);
            let mut core = AppEnvoy::load(dir.path().into());
            assert!(core.next_answer(attention.ordered_entries(), 100).is_none());
            core.handle = Some("new-envoy".into());
            let (action, id, revision) =
                core.next_answer(attention.ordered_entries(), 100).unwrap();
            let Action::Send { handle, input } = &action else {
                panic!("send")
            };
            assert_eq!(handle, "new-envoy");
            assert!(input.enter);
            let line = input.text.as_ref().unwrap();
            assert!(!line.contains(['\n', '\r', '\u{1b}']));
            let prefix = format!("Envoy answer from {}: ", crate::user::name());
            let payload: Value = serde_json::from_str(line.strip_prefix(&prefix).unwrap()).unwrap();
            assert_eq!(
                payload,
                json!({"item":report.id, "thread":"C123:1791300000.000001", "question":"Choose?", "context":"", "note":null, "answer":answer, "text":"Guidance\nwith \"quotes\" and \u{1b}"})
            );
            let (tx, rx) = crossbeam_channel::unbounded();
            let mut runner = crate::actions::ActionRunner::spawn(Sink(tx), None);
            let action_id = runner.submit(action);
            core.answers.forwarding = Some((action_id, id, revision));
            assert!(core.next_answer(attention.ordered_entries(), 100).is_none());
            assert!(core.in_flight().is_some());
            assert!(core.next_feedback(100).is_none());
            let result = runner
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            assert_eq!(rx.try_recv().unwrap(), result.action);
            core.auto_replies
                .as_mut()
                .unwrap()
                .attempt("event", 100)
                .unwrap();
            assert!(core.answer_done(&result, 100));
            let (attempt, eligible) = core
                .auto_replies
                .as_mut()
                .unwrap()
                .attempt_in_thread("event", Some("C123:1791300000.000001"), true, 100)
                .unwrap();
            assert_eq!(eligible, matches!(answer, "yes" | "no" | "text"));
            assert_eq!(
                core.auto_replies
                    .as_ref()
                    .unwrap()
                    .decided("event", attempt),
                eligible
            );
            assert!(rx.try_recv().is_err());
            attention.reload_reports().unwrap();
            assert!(attention.ordered_entries().is_empty());
            core = AppEnvoy::load(dir.path().into());
            core.handle = Some("restarted".into());
            assert!(
                core.next_answer(attention.ordered_entries(), i64::MAX)
                    .is_none()
            );
        }
    }

    #[test]
    fn answer_after_quiet_reset_restores_question_note_and_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut attention) = queued(dir.path(), "yes");
        let path = dir.path().join(crate::agent_reports::FILE);
        let question = format!("{}Should we deploy Friday?", "Context. ".repeat(30));
        {
            let mut store = Store::open(&path).unwrap();
            store.reports[0].summary = question.clone();
            store.reports[0].envoy.as_mut().unwrap().context =
                "Yes means Friday; no means Monday".into();
            store.reports[0]
                .envoy
                .as_mut()
                .unwrap()
                .answer
                .as_mut()
                .unwrap()
                .text = "Keep the literal | Envoy answer from Karl: in the example".into();
            store.save().unwrap();
        }
        attention.reload_reports().unwrap();
        let mut core = AppEnvoy::load(dir.path().into());
        core.handle = Some("envoy".into());
        core.notes
            .as_mut()
            .unwrap()
            .set(
                "C123",
                Some("1791300000.000001"),
                "Waiting on Karl about Friday rollout",
                1,
            )
            .unwrap();
        core.context.forwarded(1, 1_000);
        let (reset, reason) = core.reset_action(1_201_000, None).unwrap();
        assert_eq!(reason, ResetReason::Quiet);
        core.resetting = Some(1);
        core.reset_done(
            &ActionResult {
                prompt_outcome: None,
                id: 1,
                action: reset,
                outcome: Ok(()),
                note: None,
            },
            1_201_000,
        );
        let (action, id, revision) = core
            .next_answer(attention.ordered_entries(), 1_204_000)
            .unwrap();
        let Action::Send { input, .. } = &action else {
            panic!("send")
        };
        let text = input.text.as_deref().unwrap();
        let prefix = format!(
            "{} | Envoy answer from {}: ",
            handoff_preamble(core.settings.dry_run),
            crate::user::name()
        );
        let payload = text
            .strip_prefix(&prefix)
            .expect("answer directly after handoff");
        let payload: Value = serde_json::from_str(payload).unwrap();
        assert_eq!(payload["question"], question);
        assert_eq!(payload["context"], "Yes means Friday; no means Monday");
        assert_eq!(
            payload["text"],
            "Keep the literal | Envoy answer from Karl: in the example"
        );
        assert_eq!(payload["note"], "Waiting on Karl about Friday rollout");
        core.answers.forwarding = Some((2, id, revision));
        assert!(core.answer_done(
            &ActionResult {
                prompt_outcome: None,
                id: 2,
                action,
                outcome: Ok(()),
                note: None
            },
            1_204_000
        ));
        assert!(
            core.handoff("next batch".into())
                .starts_with("Fresh context:")
        );
    }

    #[test]
    fn task_approval_notice_survives_restart_and_completion_failure_without_regranting() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = AppEnvoy::load(dir.path().into());
        let thread = "C123:1.000001";
        let store = core.auto_replies.as_mut().unwrap();
        store.attempt("event", 100).unwrap();
        store
            .approve_task(thread, "proposal", "Run the check", true, true, 101)
            .unwrap();
        assert!(
            store
                .attempt_in_thread("event", Some(thread), true, 102)
                .unwrap()
                .1
        );

        core = AppEnvoy::load(dir.path().into());
        core.handle = Some("envoy".into());
        core.context.fresh = true;
        let (action, key) = core.next_task_approval(103).unwrap();
        let Action::Send { input, .. } = &action else {
            panic!("notice");
        };
        assert!(input.text.as_ref().unwrap().starts_with(&format!(
            "{} | Envoy task approved by {}:",
            handoff_preamble(core.settings.dry_run),
            crate::user::name()
        )));
        core.answers.task_forwarding = Some((1, key));
        let failure = dir
            .path()
            .join(crate::envoy::auto_reply::FILE)
            .with_extension("json.tmp");
        std::fs::create_dir(&failure).unwrap();
        assert!(!core.task_approval_done(
            &ActionResult {
                id: 1,
                action,
                outcome: Ok(()),
                prompt_outcome: None,
                note: None
            },
            103
        ));
        assert!(core.answers.busy());
        assert!(
            core.next_task_approval(60_103).is_none(),
            "completion retries do not retype"
        );
        std::fs::remove_dir(failure).unwrap();
        assert!(
            core.answers
                .flush_task_completion(60_103, core.auto_replies.as_mut())
                .unwrap()
        );
        assert!(!core.answers.busy());
        core = AppEnvoy::load(dir.path().into());
        core.handle = Some("envoy".into());
        let store = core.auto_replies.as_mut().unwrap();
        store
            .approve_task(thread, "proposal", "Run the check", true, true, 60_104)
            .unwrap();
        assert!(
            !store
                .attempt_in_thread("event", Some(thread), true, 60_104)
                .unwrap()
                .1
        );
        assert!(core.next_task_approval(60_104).is_none());
    }

    #[test]
    fn failed_task_approval_delivery_retries_the_same_notice_after_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = AppEnvoy::load(dir.path().into());
        core.handle = Some("envoy".into());
        core.auto_replies
            .as_mut()
            .unwrap()
            .approve_task(
                "C123:1.000001",
                "proposal",
                "Run the check",
                true,
                true,
                100,
            )
            .unwrap();
        let (action, key) = core.next_task_approval(101).unwrap();
        core.answers.task_forwarding = Some((1, key.clone()));
        assert!(!core.task_approval_done(
            &ActionResult {
                id: 1,
                action,
                outcome: Err("offline".into()),
                prompt_outcome: None,
                note: None
            },
            101
        ));
        assert!(core.next_task_approval(60_100).is_none());
        let (action, next_key) = core.next_task_approval(60_101).unwrap();
        assert_eq!(key, next_key);
        core.answers.task_forwarding = Some((2, next_key));
        assert!(core.task_approval_done(
            &ActionResult {
                id: 2,
                action,
                outcome: Ok(()),
                prompt_outcome: None,
                note: None
            },
            60_101
        ));
        assert!(core.next_task_approval(60_102).is_none());
    }

    #[test]
    fn stale_or_untimestamped_answers_deliver_without_minting_a_grant() {
        for answered_at in [None, Some(0)] {
            let dir = tempfile::tempdir().unwrap();
            let (report, mut attention) = queued(dir.path(), "yes");
            let path = dir.path().join(crate::agent_reports::FILE);
            {
                let mut store = Store::open(&path).unwrap();
                store.reports[0].envoy.as_mut().unwrap().answer_at_ms = answered_at;
                store.save().unwrap();
            }
            attention.reload_reports().unwrap();
            let mut core = AppEnvoy::load(dir.path().into());
            core.handle = Some("envoy".into());
            let now = 3 * crate::envoy::auto_reply::DAY;
            let thread = report.envoy.unwrap().thread.unwrap();
            core.auto_replies
                .as_mut()
                .unwrap()
                .attempt("event", now)
                .unwrap();
            let (action, id, revision) =
                core.next_answer(attention.ordered_entries(), now).unwrap();
            core.answers.forwarding = Some((1, id, revision));
            assert!(core.answer_done(
                &ActionResult {
                    id: 1,
                    action,
                    outcome: Ok(()),
                    prompt_outcome: None,
                    note: None
                },
                now
            ));
            let (_, eligible) = core
                .auto_replies
                .as_mut()
                .unwrap()
                .attempt_in_thread("event", Some(&thread), true, now)
                .unwrap();
            assert!(!eligible);
            assert!(!core.answers.busy());
            attention.reload_reports().unwrap();
            assert!(attention.ordered_entries().is_empty());
        }
    }

    #[test]
    fn missing_auto_reply_store_closes_a_delivered_answer_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut attention) = queued(dir.path(), "yes");
        let mut core = AppEnvoy::load(dir.path().into());
        core.handle = Some("envoy".into());
        core.auto_replies = None;
        let (action, id, revision) = core.next_answer(attention.ordered_entries(), 100).unwrap();
        core.answers.forwarding = Some((1, id, revision));
        assert!(core.answer_done(
            &ActionResult {
                id: 1,
                action,
                outcome: Ok(()),
                prompt_outcome: None,
                note: None,
            },
            100
        ));
        assert!(!core.answers.busy());
        attention.reload_reports().unwrap();
        assert!(attention.ordered_entries().is_empty());
    }

    #[test]
    fn completion_failure_backs_off_without_retyping_or_resetting() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut attention) = queued(dir.path(), "yes");
        let mut core = AppEnvoy::load(dir.path().into());
        core.handle = Some("envoy".into());
        let (action, id, revision) = core.next_answer(attention.ordered_entries(), 100).unwrap();
        core.answers.forwarding = Some((1, id, revision));
        let path = dir.path().join(crate::agent_reports::FILE);
        let backup = dir.path().join("reports-backup.json");
        std::fs::rename(&path, &backup).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(!core.answer_done(
            &ActionResult {
                prompt_outcome: None,
                id: 1,
                action,
                outcome: Ok(()),
                note: None
            },
            100
        ));
        assert!(core.answers.busy());
        assert!(core.next_answer(attention.ordered_entries(), 200).is_none());
        assert!(core.reset_action(1_000_000, None).is_none());
        let event = InboundEvent {
            channel_kind: "slack".into(),
            conversation: "C123".into(),
            ts: "2.000001".into(),
            thread_ts: None,
            user: "U1".into(),
            user_name: "Avery".into(),
            text: "Follow up".into(),
            kind: EventKind::AgentComms,
            permalink: None,
            email: None,
        };
        core.inbox.insert(event.clone());
        core.pending.push_back(event);
        assert!(core.next_forward(200, &[]).is_none());
        for now in [200, 1_000, 60_099] {
            assert!(
                !core
                    .answers
                    .flush_completion(now, core.auto_replies.as_mut(), core.settings.ruling)
                    .unwrap()
            );
        }
        assert!(
            core.answers
                .flush_completion(60_100, core.auto_replies.as_mut(), core.settings.ruling)
                .is_err()
        );
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(backup, &path).unwrap();
        assert!(
            !core
                .answers
                .flush_completion(120_099, core.auto_replies.as_mut(), core.settings.ruling)
                .unwrap()
        );
        assert!(
            core.answers
                .flush_completion(120_100, core.auto_replies.as_mut(), core.settings.ruling)
                .unwrap()
        );
        assert!(!core.answers.busy());
        attention.reload_reports().unwrap();
        assert!(attention.ordered_entries().is_empty());
        assert!(
            core.next_answer(attention.ordered_entries(), 120_100)
                .is_none()
        );
        assert!(core.next_forward(120_100, &[]).is_some());
    }

    #[test]
    fn failed_answer_retries_after_sixty_seconds_and_stale_success_preserves_new_question() {
        let dir = tempfile::tempdir().unwrap();
        let (mut report, mut attention) = queued(dir.path(), "yes");
        let mut core = AppEnvoy::load(dir.path().into());
        core.handle = Some("envoy".into());
        core.resetting = Some(9);
        assert!(core.next_answer(attention.ordered_entries(), 100).is_none());
        core.resetting = None;
        core.feedback_forwarding = Some((8, "draft".into(), 0));
        assert!(core.next_answer(attention.ordered_entries(), 100).is_none());
        core.feedback_forwarding = None;
        let (action, id, revision) = core.next_answer(attention.ordered_entries(), 100).unwrap();
        core.answers.forwarding = Some((1, id, revision));
        assert!(!core.answer_done(
            &ActionResult {
                prompt_outcome: None,
                id: 1,
                action: action.clone(),
                outcome: Err("offline".into()),
                note: None
            },
            100
        ));
        assert!(
            core.next_answer(attention.ordered_entries(), 60_099)
                .is_none()
        );
        let (_, id, revision) = core
            .next_answer(attention.ordered_entries(), 60_100)
            .unwrap();
        core.answers.forwarding = Some((2, id, revision));
        report.summary = "New question?".into();
        report.envoy.as_mut().unwrap().revision = "new-revision".into();
        Store::open(&dir.path().join(crate::agent_reports::FILE))
            .unwrap()
            .upsert_envoy(report)
            .unwrap();
        assert!(core.answer_done(
            &ActionResult {
                prompt_outcome: None,
                id: 2,
                action,
                outcome: Ok(()),
                note: None
            },
            60_100
        ));
        attention.reload_reports().unwrap();
        assert_eq!(attention.ordered_entries().len(), 1);
        assert_eq!(
            attention.ordered_entries()[0]
                .report
                .as_ref()
                .unwrap()
                .summary,
            "New question?"
        );
        assert!(
            core.next_answer(attention.ordered_entries(), i64::MAX)
                .is_none()
        );
    }
}
