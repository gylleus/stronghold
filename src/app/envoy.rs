//! App integration for ingestion, approvals, relays and event forwarding.

use eframe::egui;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use super::{StrongholdApp, now_ms};
use crate::actions::{Action, ActionId, ActionResult};
use crate::control::{ControlError, ErrorCode, Reply};
use crate::envoy::addressee::{self, Verdict};
use crate::envoy::channel::{EventKind, InboundEvent};
use crate::envoy::context::{CLEAR_COMMAND, ContextBudget, ResetReason, handoff_preamble};
use crate::envoy::control::EnvoyCommand;
use crate::envoy::drafts::{Draft, DraftKind, DraftQueue, DraftStatus, DraftUpdate, ReplyTo};
use crate::envoy::inbox::{Inbox, timestamp_us};
use crate::envoy::matching::{self, Dwarf};
use crate::envoy::notes::ThreadNotes;
use crate::envoy::relay::{RelayLimiter, RelayRequest};
use crate::envoy::settings::EnvoySettings;
use crate::envoy::worker::{Update, Work, Worker};
use crate::envoy::{
    BridgeStatus, EnvoyBlockReason, EnvoyFix, EnvoyIdentity, EnvoyStatus, EnvoyStuck,
    POLL_STALE_MS, STUCK_AFTER_MS,
};
use crate::model::NodeKind;
use crate::notify::{Incoming, Severity, Source};
use crate::orca::TerminalInput;
use crate::traffic::{AgentMessage, MessageKind};

mod answers;
mod asks;
mod auto_reply;
mod cleanup;
mod facts;
mod feedback;
mod gateway;
mod items;
mod ledger;
mod proposals;
mod recheck;
mod relays;
#[doc(hidden)]
pub mod replay;
use crate::envoy::requests::{Requester, Requests};
use gateway::GatewayAction;

pub const DRAFTS_TARGET: &str = "envoy:drafts";
const DISPATCH_PAUSED: &str =
    "Dispatch paused after settings persistence failure; save settings again";
const SHAKE_COOLDOWN_MS: i64 = 8_000;
/// A stuck or stale warning is repeated this often while the condition lasts.
const RENOTIFY_MS: i64 = 30 * 60_000;
/// Ingest-age threshold at restart; Slack age cannot hide a late arrival.
const BACKLOG_AFTER_MS: i64 = 30 * 60_000;

pub struct AppEnvoy {
    handle: Option<String>,
    settings: EnvoySettings,
    inbox: Inbox,
    cleanup: cleanup::Cleanup,
    cleanup_path: PathBuf,
    drafts: Option<DraftQueue>,
    auto_replies: Option<crate::envoy::auto_reply::Store>,
    pending_record_links: std::collections::BTreeSet<String>,
    ledger_jobs: Vec<ledger::WriteJob>,
    ledger_resolutions: Vec<ledger::ResolveJob>,
    ledger_wake: Option<egui::Context>,
    requests: Option<Requests>,
    notes: Option<ThreadNotes>,
    notes_path: PathBuf,
    /// What the session's context holds since its last fresh start.
    context: ContextBudget,
    /// The `/clear` in flight.
    resetting: Option<ActionId>,
    watches: Option<Vec<crate::envoy::slack::threads::Watch>>,
    watches_pending: bool,
    watch_retry_ms: i64,
    cleanup_retry_ms: i64,
    dispatch_blocked: bool,
    gateway_actions: HashMap<ActionId, GatewayAction>,
    gateway_retry_ms: i64,
    worker: Option<Worker>,
    event_deletion_pending: bool,
    bridge: BridgeStatus,
    bridge_seen: bool,
    gmail: crate::envoy::gmail::GmailHealth,
    error_notified: Option<String>,
    acknowledged: HashSet<String>,
    relays: RelayLimiter,
    relay_path: PathBuf,
    pending: VecDeque<InboundEvent>,
    backlog: HashSet<String>,
    forwarding: Option<(ActionId, Vec<InboundEvent>)>,
    feedback_forwarding: Option<(ActionId, String, u64)>,
    feedback_retry: HashMap<(String, u64), i64>,
    answers: answers::Answers,
    pub(crate) facts: facts::FactState,
    items_retry_ms: i64,
    /// `(thread key, at_ms)` of new inbox events, for open asks' activity.
    ask_activity: Vec<(String, i64)>,
    /// When the ask expiry sweep may next run.
    asks_due_ms: i64,
    /// The idle rule waits for the first poll since start (or ten minutes), so replies that
    /// arrived while the app was closed count first.
    ask_idle_from_ms: Option<i64>,
    replies: asks::ReplyChecks,
    recheck: recheck::Recheck,
    relay_actions: HashMap<ActionId, (String, AgentMessage)>,
    relay_notice_ids: Vec<String>,
    relay_dirty: bool,
    outgoing: HashMap<String, String>,
    traffic_handle: Option<String>,
    forward_after_ms: i64,
    notices: HashSet<String>,
    /// The user's member id as Slack reported it; the settings' id until then.
    user_id: Option<String>,
    blocked: Option<EnvoyBlockReason>,
    blocked_detail: String,
    /// Since when events have waited with nothing typed (see [`STUCK_AFTER_MS`]).
    pending_since_ms: Option<i64>,
    /// The last poll result's time, or the session's enabling; a silent loop is stale.
    last_polled_ms: Option<i64>,
    stuck_notified_ms: Option<i64>,
    stale_notified_ms: Option<i64>,
    last_tick_ms: Option<i64>,
    wake_grace_until_ms: i64,
    /// The session the user stopped, and the terminal whose close ends it: the core stays off
    /// until that session goes or the close fails.
    stopped: Option<(String, String)>,
    /// The session went away without a Stop; replies wait up to two minutes for the next.
    session_lost: bool,
    pub shake_started_ms: Option<i64>,
    pub open_request: bool,
    pub open_draft: Option<String>,
    pub error: Option<String>,
}

impl EnvoyIdentity for AppEnvoy {
    fn envoy_handle(&self) -> Option<&str> {
        self.handle.as_deref()
    }
}

impl AppEnvoy {
    pub fn start(ctx: &egui::Context) -> Self {
        Self::at_with(
            crate::claude::hook::data_dir(),
            ctx,
            crate::envoy::slack::SlackCli,
            crate::envoy::gmail::Live::default(),
            crate::envoy::slack::bridge_dir(),
        )
    }

    pub fn at(
        dir: PathBuf,
        ctx: &egui::Context,
        io: impl crate::envoy::slack::SlackIo + 'static,
        bridge: PathBuf,
    ) -> Self {
        Self::at_with(dir, ctx, io, crate::envoy::gmail::Offline, bridge)
    }

    pub fn at_with(
        dir: PathBuf,
        ctx: &egui::Context,
        io: impl crate::envoy::slack::SlackIo + 'static,
        gmail: impl crate::envoy::gmail::GmailIo + 'static,
        bridge: PathBuf,
    ) -> Self {
        let mut core = Self::load(dir.clone());
        core.ledger_wake = Some(ctx.clone());
        let wake = ctx.clone();
        if core.error.is_none() {
            core.worker = Some(Worker::spawn_with(
                dir.join(crate::envoy::inbox::INBOX_FILE),
                core.inbox.clone(),
                io,
                gmail,
                bridge,
                move || wake.request_repaint(),
            ));
        }
        if let Err(e) = core.reconcile_requests() {
            core.error = Some(e);
        }
        core
    }

    fn load(dir: PathBuf) -> Self {
        let inbox_path = dir.join(crate::envoy::inbox::INBOX_FILE);
        let loaded = Inbox::load(&inbox_path);
        let cleanup_path = dir.join("envoy-inbox-cleanup.json");
        let cleanup = crate::envoy::inbox::load::<cleanup::Cleanup>(&cleanup_path);
        let drafts = DraftQueue::load(dir.join(crate::envoy::drafts::DRAFTS_FILE));
        let auto_replies =
            crate::envoy::auto_reply::Store::load(dir.join(crate::envoy::auto_reply::FILE));
        let requests = Requests::load(dir.join(crate::envoy::requests::REQUESTS_FILE));
        let relay_path = dir.join("envoy-relays.json");
        let relays = RelayLimiter::load(&relay_path);
        let notes_path = dir.join(crate::envoy::notes::NOTES_FILE);
        let notes = ThreadNotes::load(&notes_path)
            .map_err(|e| format!("Cannot read {}: {e}", notes_path.display()));
        let error = loaded
            .as_ref()
            .err()
            .map(|e| e.to_string())
            .or_else(|| drafts.as_ref().err().cloned())
            .or_else(|| {
                auto_replies
                    .as_ref()
                    .err()
                    .map(|e| format!("Cannot read auto-reply store: {e}"))
            })
            .or_else(|| relays.as_ref().err().cloned())
            .or_else(|| requests.as_ref().err().cloned())
            .or_else(|| cleanup.as_ref().err().map(ToString::to_string))
            .or_else(|| notes.as_ref().err().cloned());
        let inbox = loaded.unwrap_or_default();
        let mut core = Self {
            handle: None,
            cleanup: cleanup.unwrap_or_default(),
            cleanup_path,
            settings: EnvoySettings::default(),
            backlog: inbox
                .events()
                .iter()
                .filter(|event| {
                    inbox
                        .ingested_ms
                        .get(&event.id())
                        .is_none_or(|at| *at < now_ms() - BACKLOG_AFTER_MS)
                })
                .map(InboundEvent::id)
                .collect(),
            inbox,
            drafts: drafts.ok(),
            pending_record_links: Default::default(),
            auto_replies: auto_replies.ok(),
            ledger_jobs: Vec::new(),
            ledger_resolutions: Vec::new(),
            ledger_wake: None,
            requests: requests.ok(),
            notes: notes.ok(),
            notes_path,
            context: ContextBudget::default(),
            resetting: None,
            watches: None,
            watches_pending: false,
            watch_retry_ms: 0,
            cleanup_retry_ms: 0,
            dispatch_blocked: false,
            gateway_actions: HashMap::new(),
            gateway_retry_ms: 0,
            worker: None,
            event_deletion_pending: false,
            bridge: BridgeStatus::Missing,
            bridge_seen: false,
            gmail: Default::default(),
            error_notified: None,
            acknowledged: HashSet::new(),
            relays: relays.unwrap_or_default(),
            relay_path,
            pending: VecDeque::new(),
            forwarding: None,
            feedback_forwarding: None,
            feedback_retry: HashMap::new(),
            answers: answers::Answers::new(dir.join(crate::agent_reports::FILE)),
            facts: facts::FactState::load(&dir, now_ms()),
            items_retry_ms: 0,
            ask_activity: Vec::new(),
            asks_due_ms: 0,
            ask_idle_from_ms: None,
            replies: Default::default(),
            recheck: recheck::Recheck::load(dir.join(recheck::FILE)),
            relay_actions: HashMap::new(),
            relay_notice_ids: Vec::new(),
            relay_dirty: false,
            outgoing: HashMap::new(),
            traffic_handle: None,
            forward_after_ms: 0,
            notices: HashSet::new(),
            user_id: None,
            blocked: None,
            blocked_detail: String::new(),
            pending_since_ms: None,
            last_polled_ms: None,
            stuck_notified_ms: None,
            stale_notified_ms: None,
            last_tick_ms: None,
            wake_grace_until_ms: 0,
            stopped: None,
            session_lost: false,
            shake_started_ms: None,
            open_request: false,
            open_draft: None,
            error,
        };
        core.inbox.delete(
            &core
                .cleanup
                .deleted_events
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
        );
        if let Err(error) = core.reconcile_auto_replies(true) {
            core.error = Some(error);
        }
        core.resolve_handled();
        core.recover_relays(now_ms());
        core
    }

    /// The lifecycle owner supplies the handle after persisting it.
    pub fn set_enabled(&mut self, handle: String, settings: EnvoySettings) -> Result<(), String> {
        if handle.trim().is_empty() {
            return Err("Envoy terminal handle is empty".into());
        }
        if self.handle.as_deref() == Some(&handle) && self.settings == settings {
            return Ok(());
        }
        self.worker()?
            .submit(Work::Configure(Some(settings.clone())))?;
        if self.handle.as_deref() != Some(&handle) {
            self.session_lost = false;
            // A new session starts from its launch prompt: nothing to clear yet.
            self.context = ContextBudget::default();
            self.resetting = None;
            self.last_polled_ms = Some(now_ms());
            self.pending_since_ms = None;
            self.stuck_notified_ms = None;
            self.stale_notified_ms = None;
        }
        if self.handle.is_none() {
            self.bridge_seen = false;
            self.pending = self
                .inbox
                .unforwarded()
                .into_iter()
                .filter(|e| {
                    !self.acknowledged.contains(&e.id())
                        && self
                            .forwarding
                            .as_ref()
                            .is_none_or(|(_, batch)| !batch.iter().any(|b| b.id() == e.id()))
                })
                .collect();
        }
        self.traffic_handle = Some(handle.clone());
        self.handle = Some(handle);
        settings.validate_policies()?;
        self.settings = settings;
        self.reconcile_requests()?;
        Ok(())
    }

    pub fn stop(&mut self) {
        let ruling = Some(crate::envoy::settings::Rule::Ruling);
        if let Err(error) = self.cancel_automatic("Envoy stopped", false, |d| {
            automatic_reply(d) || (d.kind == DraftKind::Outgoing && d.rule == ruling)
        }) {
            self.error = Some(error);
        }
        self.stop_fact_finders(false);
        self.session_lost = false;
        self.detach();
    }

    /// A Stop: the close of `closing` ends session `handle`.
    pub(super) fn stop_session(&mut self, handle: &str, closing: &str) {
        self.stopped = Some((handle.into(), closing.into()));
        self.stop();
    }

    /// The confirmed close of `closing` failed, so its session runs on.
    pub(super) fn close_failed(&mut self, closing: &str) {
        self.stopped.take_if(|(_, c)| c == closing);
    }

    /// Follows the session `identity` and its `running` handle: enables a new handle, detaches
    /// from a lost one without cancelling, and re-checks replies waiting since a restart or a
    /// loss. `dwarves` are only read on a loss.
    pub(super) fn follow_session(
        &mut self,
        identity: Option<&str>,
        running: Option<&str>,
        settings: &EnvoySettings,
        starting: bool,
        dwarves: &[Dwarf],
        now: i64,
    ) -> (Option<String>, Vec<Incoming>) {
        self.stopped.take_if(|(h, _)| identity != Some(h.as_str()));
        let mut error = None;
        // Public task proposals also use the queue when no Envoy session is running.
        if self.handle.is_none()
            && running.is_none()
            && !self.dispatch_blocked
            && self.settings != *settings
        {
            error = self.configure(settings.clone()).err();
            self.block_dispatch(error.is_some());
        }
        let stopped = self.stopped.as_ref().map(|(h, _)| h.as_str());
        match running {
            Some(handle) if self.handle.as_deref() != Some(handle) && stopped != Some(handle) => {
                error = self.set_enabled(handle.to_owned(), settings.clone()).err();
            }
            None if self.handle.is_some() => self.suspend(now, dwarves),
            _ => {}
        }
        (error, self.resume_auto_replies(starting, now))
    }

    fn suspend(&mut self, now: i64, dwarves: &[Dwarf]) {
        if let Err(error) = self.queue().and_then(DraftQueue::requeue_auto_replies) {
            self.error = Some(error);
        }
        self.flush_untriaged(now, true, dwarves);
        self.session_lost = true;
        self.detach();
    }

    fn detach(&mut self) {
        self.handle = None;
        if let Some(worker) = &self.worker {
            let _ = worker.submit(Work::Configure(None));
        }
        self.pending.clear();
        self.context = ContextBudget::default();
        self.resetting = None;
        self.pending_since_ms = None;
        self.last_polled_ms = None;
    }

    /// Starts or clears the stuck clock as events wait or stop waiting.
    fn note_pending(&mut self, now: i64) {
        if self.pending.is_empty() {
            self.pending_since_ms = None;
        } else if self.pending_since_ms.is_none() {
            self.pending_since_ms = Some(now);
        }
    }

    /// Events that have waited past [`STUCK_AFTER_MS`] with nothing typed in between.
    pub fn stuck_events(&self, now: i64) -> usize {
        if self.handle.is_none() {
            return 0;
        }
        match self.pending_since_ms {
            Some(since) if now.saturating_sub(since) >= STUCK_AFTER_MS => self.pending.len(),
            _ => 0,
        }
    }

    /// No poll result for [`POLL_STALE_MS`] while the Envoy is enabled.
    pub fn poll_stale(&self, now: i64) -> bool {
        self.handle.is_some()
            && now >= self.wake_grace_until_ms
            && self
                .last_polled_ms
                .is_some_and(|at| now.saturating_sub(at) >= POLL_STALE_MS)
    }

    /// Warnings for a stall, once when it starts and again every [`RENOTIFY_MS`].
    fn stall_notices(&mut self, now: i64) -> Vec<Incoming> {
        if self
            .last_tick_ms
            .is_some_and(|at| now.saturating_sub(at) > 30_000)
        {
            self.wake_grace_until_ms =
                now + self.settings.poll_secs.clamp(10, 86_400) as i64 * 1000;
        }
        self.last_tick_ms = Some(now);
        let mut out = Vec::new();
        let due = |notified: Option<i64>| notified.is_none_or(|at| now - at >= RENOTIFY_MS);
        let stuck = self.stuck_events(now);
        if stuck > 0 {
            if due(self.stuck_notified_ms) {
                let waited = now.saturating_sub(self.pending_since_ms.unwrap_or(now)) / 60_000;
                let why = self.blocked.unwrap_or(EnvoyBlockReason::Waiting).label();
                let events = if stuck == 1 {
                    "event has"
                } else {
                    "events have"
                };
                let mut notice = Incoming::new(
                    Source::Envoy,
                    Severity::Urgent,
                    "Envoy events stuck",
                    &format!(
                        "{stuck} {events} waited {waited} min to reach the Envoy because {why}."
                    ),
                );
                if let Some(handle) = self.handle.as_deref() {
                    notice.target = Some(crate::model::NodeId::terminal(handle).0);
                }
                notice.agent_label = Some("Envoy".into());
                out.push(notice);
                log::warn!(
                    "envoy: {stuck} events stuck for {waited} min: {why}; {}",
                    self.blocked_detail
                );
                self.stuck_notified_ms = Some(now);
            }
        } else {
            self.stuck_notified_ms = None;
        }
        if self.poll_stale(now) {
            if due(self.stale_notified_ms) {
                let quiet = now.saturating_sub(self.last_polled_ms.unwrap_or(now)) / 60_000;
                out.push(Incoming::new(
                    Source::Envoy,
                    Severity::Warn,
                    "Envoy poll stale",
                    &format!(
                        "No Slack poll result for {quiet} min: the Envoy's ingestion loop is wedged, so mentions, DMs and channel events are not being read."
                    ),
                ));
                self.stale_notified_ms = Some(now);
            }
        } else {
            self.stale_notified_ms = None;
        }
        out
    }

    pub fn context(&self) -> &ContextBudget {
        &self.context
    }

    /// The note for an event's thread, else its conversation.
    pub(super) fn note_for(
        &self,
        event: &InboundEvent,
    ) -> Option<&crate::envoy::notes::ThreadNote> {
        self.notes.as_ref()?.for_event(event)
    }

    /// ` — note: …` for a typed event line, when its thread has one.
    fn note_suffix(&self, event: &InboundEvent) -> String {
        self.note_for(event)
            .map(|n| format!(" — note: {}", n.text))
            .unwrap_or_default()
    }

    /// The first line typed after a reset, so a fresh context knows where it stands.
    pub(super) fn handoff(&self, text: String) -> String {
        if self.context.fresh {
            format!("{} | {text}", handoff_preamble(self.settings.dry_run))
        } else {
            text
        }
    }

    /// Why the context must not be cleared right now, or `None`.
    pub(super) fn in_flight(&self) -> Option<&'static str> {
        if self.typing() || self.answers.busy() {
            Some("batch in flight")
        } else if !self.gateway_actions.is_empty() {
            Some("gateway send in flight")
        } else if !self.relay_actions.is_empty() {
            Some("relay in flight")
        } else if !self.outgoing.is_empty() {
            Some("Slack send in flight")
        } else if self
            .drafts()
            .iter()
            .any(|d| d.status == DraftStatus::Approved)
        {
            Some("approved draft being sent")
        } else {
            None
        }
    }

    /// A batch, feedback, fact-finder result or recheck is being typed.
    pub(super) fn typing(&self) -> bool {
        self.forwarding.is_some()
            || self.feedback_forwarding.is_some()
            || self.facts.forwarding.is_some()
            || self.recheck.forwarding.is_some()
    }

    /// The `/clear` to type before the next batch when a reset is due and nothing is in
    /// flight. `context_tokens` is the session's context size as of its last turn.
    pub(super) fn reset_action(
        &self,
        now: i64,
        context_tokens: Option<u64>,
    ) -> Option<(Action, ResetReason)> {
        if self.resetting.is_some() || self.in_flight().is_some() {
            return None;
        }
        let handle = self.handle.clone()?;
        let reason = self
            .context
            .reset_due(now, &self.settings, context_tokens)?;
        Some((
            Action::Send {
                handle,
                input: TerminalInput::line(CLEAR_COMMAND),
            },
            reason,
        ))
    }

    /// The `/clear` finished: a cleared context gets the handoff with its next batch, a
    /// failed one is retried after a backoff while batches go into the old context.
    pub(super) fn reset_done(&mut self, result: &ActionResult, now: i64) {
        if self.resetting != Some(result.id) {
            return;
        }
        self.resetting = None;
        let ok = result.outcome.is_ok();
        self.context.reset_done(ok, now);
        // Let the cleared prompt settle before the batch, or hold back after a failure.
        let delay = if ok { 2_000 } else { 30_000 };
        self.forward_after_ms = self.forward_after_ms.max(now + delay);
        self.gateway_retry_ms = self.gateway_retry_ms.max(now + delay);
        if let Err(error) = &result.outcome {
            log::warn!("envoy: context reset failed, keeping the old context: {error}");
        }
    }

    fn merge_polled(&mut self, mut inbox: Inbox, events: Vec<InboundEvent>) {
        inbox.delete(
            &self
                .cleanup
                .deleted_events
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
        );
        inbox.resolve(self.cleanup.events.iter().cloned());
        self.acknowledged.retain(|id| inbox.get(id).is_some());
        inbox.mark_forwarded(&self.acknowledged.iter().cloned().collect::<Vec<_>>());
        let canonical = |thread: &str| {
            crate::agent_reports::envoy::asks::canonical_thread(
                thread,
                &crate::agent_reports::envoy::asks::no_roots,
            )
        };
        // The worker never batches the user's own messages (src/envoy/slack.rs `ingest`).
        let activity: Vec<_> = events
            .iter()
            .filter_map(|e| {
                let root = e.thread_ts.as_deref().unwrap_or(&e.ts);
                let key = canonical(&format!("{}:{root}", e.conversation))?;
                Some((key, crate::envoy::inbox::timestamp_us(&e.ts)? / 1_000))
            })
            .collect();
        // Threads with new events, or that the user or the app newly posted in, may hold a reply.
        self.replies.due.extend(
            activity.iter().map(|(key, _)| key.clone()).chain(
                inbox
                    .user_threads
                    .difference(&self.inbox.user_threads)
                    .filter_map(|t| canonical(t)),
            ),
        );
        self.ask_activity.extend(activity);
        self.replies.polled = true;
        self.ask_idle_from_ms = Some(0);
        self.inbox = inbox;
        self.resolve_handled();
        self.error = None;
        self.error_notified = None;
        if self.handle.is_some() {
            self.pending
                .extend(events.into_iter().filter(|e| self.inbox.is_open(&e.id())));
            while self.pending.len() > 2000 {
                self.pending.pop_front();
            }
        }
        self.note_pending(now_ms());
    }

    fn acknowledge(&mut self, batch: &[InboundEvent]) {
        let ids: Vec<_> = batch.iter().map(InboundEvent::id).collect();
        self.acknowledged.extend(ids.iter().cloned());
        self.inbox.mark_forwarded(&ids);
        if let Some(worker) = &self.worker {
            let _ = worker.submit(Work::Forwarded(ids));
        }
    }

    fn forward_done(
        &mut self,
        result: &ActionResult,
        now: i64,
        mut delivered: impl FnMut(AgentMessage),
    ) {
        if self
            .forwarding
            .as_ref()
            .is_none_or(|(id, _)| *id != result.id)
        {
            return;
        }
        let (_, batch) = self.forwarding.take().expect("matching action");
        if result.outcome.is_ok() {
            self.typed();
            self.context.forwarded(batch.len(), now);
            // Progress: whatever still waits is measured from now.
            self.pending_since_ms = None;
            if self
                .shake_started_ms
                .is_none_or(|start| now - start >= SHAKE_COOLDOWN_MS)
            {
                self.shake_started_ms = Some(now);
            }
            for _ in &batch {
                delivered(AgentMessage::new(
                    "slack",
                    result.action.handle(),
                    MessageKind::Relay,
                ));
            }
            self.acknowledge(&batch);
            self.relays.acknowledge_notices(&self.relay_notice_ids);
            if !self.relay_notice_ids.is_empty() {
                self.save_relays();
            }
        }
        self.relay_notice_ids.clear();
        self.facts.typing.clear();
        if result.outcome.is_err() && self.handle.is_some() {
            for event in batch
                .into_iter()
                .rev()
                .filter(|e| self.inbox.is_open(&e.id()))
            {
                self.pending.push_front(event);
            }
            self.forward_after_ms = now + 30_000;
        }
        self.note_pending(now);
    }

    fn observe_bridge(&mut self, bridge: BridgeStatus) -> bool {
        let notify = self.handle.is_some()
            && (!self.bridge_seen || self.bridge != bridge)
            && bridge != BridgeStatus::Ok;
        self.bridge = bridge;
        self.bridge_seen = self.handle.is_some();
        notify
    }

    pub fn apply_status(&self, status: &mut EnvoyStatus) {
        status.bridge = self.bridge;
        status.gmail = self.gmail;
        status.pending_drafts = self.pending_count();
        status.dry_run = self.settings.dry_run;
        let now = now_ms();
        status.stuck_events = self.stuck_events(now);
        status.poll_stale = self.poll_stale(now);
        status.fact_finders = self.facts.running();
    }

    pub fn pending_count(&self) -> usize {
        self.drafts.as_ref().map_or(0, DraftQueue::pending_count)
    }

    /// Drafts the user hid from the pane.
    pub(in crate::app) fn hidden_drafts(&self) -> &std::collections::BTreeSet<String> {
        &self.cleanup.drafts
    }

    /// Whose mentions and DMs are for the user: resolved from Slack, else the settings' id.
    pub fn user_id(&self) -> &str {
        self.user_id.as_deref().unwrap_or(&self.settings.user_id)
    }
    pub fn drafts(&self) -> &[Draft] {
        self.drafts.as_ref().map_or(&[], DraftQueue::drafts)
    }
    pub fn relays(&self) -> &[crate::envoy::relay::RelayRecord] {
        self.relays.records()
    }
    pub fn inbox(&self) -> &Inbox {
        &self.inbox
    }
    /// Mail the noise filter kept from the Envoy, oldest first.
    pub fn filtered_mail(&self) -> &[crate::envoy::gmail::FilteredMail] {
        &self.inbox.gmail.filtered
    }
    pub fn show_filtered(&self, id: &str) -> Result<(), String> {
        self.worker()?.submit(Work::ShowFiltered(id.to_owned()))
    }
    pub fn settings(&self) -> &EnvoySettings {
        &self.settings
    }
    pub(super) fn block_dispatch(&mut self, blocked: bool) {
        self.dispatch_blocked = blocked;
        if blocked {
            self.settings.dry_run = true;
            self.stop();
        }
    }

    pub fn configure(&mut self, settings: EnvoySettings) -> Result<(), String> {
        let slack = crate::envoy::settings::Source::Slack;
        if self.settings.can_write(slack) && !settings.can_write(slack) {
            self.settings.sources.slack.write = false;
            // Queued manual sends too: turning write off overrides an earlier approval.
            self.cancel_automatic(slack.held(), true, |d| {
                settings.draft_read_only(d).is_some()
            })?;
        }
        if self.settings.fact_finders && !settings.fact_finders {
            self.settings.fact_finders = false;
            self.stop_fact_finders(true);
        }
        settings.validate_policies()?;
        let ruling = Some(crate::envoy::settings::Rule::Ruling);
        if !settings.ruling {
            self.settings.ruling = false;
            self.cancel_automatic("the ruling is off", false, |d| d.rule == ruling)?;
        }
        if !settings.auto_reply_facts {
            self.settings.auto_reply_facts = false;
            // Ruling replies don't need auto_reply_facts.
            self.cancel_automatic("automatic factual replies are off", false, |d| {
                automatic_reply(d)
                    && !(settings.ruling
                        && (d.rule == ruling || d.auto_reply.as_ref().is_some_and(|r| r.verifying)))
            })?;
        }
        let user_id = self.user_id().to_owned();
        let cancel: Vec<_> = self
            .drafts()
            .iter()
            .filter(|d| d.status == DraftStatus::Pending && d.auto_at_ms.is_some())
            .filter_map(|d| {
                let reason = settings.auto_send(d, &user_id, d.rule == ruling).err()?;
                Some((
                    d.id.clone(),
                    (d.rule == ruling && d.kind == DraftKind::Outgoing).then_some(reason),
                ))
            })
            .collect();
        for (id, ruling_hold) in cancel {
            self.queue()?.schedule(&id, None)?;
            if let Some(reason) = ruling_hold {
                self.queue()?.hold(&id, &reason)?;
            }
        }
        if self.handle.is_some() {
            self.worker()?
                .submit(Work::Configure(Some(settings.clone())))?;
        } else if let Some(worker) = &self.worker {
            let _ = worker.submit(Work::Policy(settings.clone()));
        }
        self.settings = settings;
        Ok(())
    }
    fn worker(&self) -> Result<&Worker, String> {
        self.worker.as_ref().ok_or_else(|| {
            self.error
                .clone()
                .unwrap_or("Envoy worker unavailable".into())
        })
    }
    fn request(&mut self, command: &EnvoyCommand) -> Result<Value, String> {
        if crate::envoy::control::PUBLIC_METHODS.contains(&command.method.as_str()) {
            return self.gateway_request(command, Requester::from_origin(command.origin.clone())?);
        }
        crate::envoy::authorize(self, &command.origin)?;
        if [
            "envoy_request",
            "envoy_route",
            "envoy_decline",
            "envoy_link_reply",
        ]
        .contains(&command.method.as_str())
        {
            return self.gateway_envoy_request(command);
        }
        let method = command.method.as_str();
        let args = &command.args;
        match method {
            "envoy_inbox" => {
                let since = optional(args, "since")?;
                if let Some(ts) = since {
                    crate::envoy::slack::validate_ts(ts)?;
                }
                let limit = match args.get("limit") {
                    None => 20,
                    Some(v) => v
                        .as_u64()
                        .filter(|n| (1..=2000).contains(n))
                        .ok_or("limit must be between 1 and 2000")?
                        as usize,
                };
                let events = self.inbox.since(since, limit);
                let mut notes: Vec<_> = events.iter().filter_map(|e| self.note_for(e)).collect();
                notes.sort_by_key(|n| n.key());
                notes.dedup_by_key(|n| n.key());
                Ok(json!({"events":events, "notes":notes, "relays":self.relays.records()}))
            }
            "envoy_note" => {
                let conversation = required(args, "conversation")?;
                let thread_ts = optional(args, "thread_ts")?.filter(|s| !s.trim().is_empty());
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or("text must be a string")?;
                let notes = self.notes.as_mut().ok_or("Envoy note store unavailable")?;
                let note = notes.set(conversation, thread_ts, text, now_ms())?;
                notes
                    .save(&self.notes_path)
                    .map_err(|e| format!("Cannot save {}: {e}", self.notes_path.display()))?;
                Ok(json!({"note":note, "notes":notes.len()}))
            }
            "envoy_drafts" => {
                let status = optional(args, "status")?
                    .map(|s| {
                        serde_json::from_value::<DraftStatus>(json!(s))
                            .map_err(|_| "Unknown draft status")
                    })
                    .transpose()?;
                Ok(
                    json!({"drafts":self.drafts().iter().filter(|d| status.map_or_else(|| self.cleanup.draft_open(d), |s| s==d.status)).collect::<Vec<_>>()}),
                )
            }
            "envoy_propose_ledger" | "envoy_revise_ledger" => self.ledger_request(method, args),
            "envoy_revise" => {
                if let Some(source) = self.read_only_by_id(required(args, "id")?) {
                    return Err(source.refusal());
                }
                self.hold_auto_reply(required(args, "id")?, "draft was revised")?;
                let revision = args["revision"]
                    .as_u64()
                    .ok_or("revision must be an integer")?;
                let draft = self.queue()?.revise(
                    required(args, "id")?,
                    revision,
                    DraftUpdate {
                        text: required(args, "text")?,
                        rationale: required(args, "rationale")?,
                        question: optional(args, "question")?,
                    },
                    now_ms(),
                )?;
                Ok(json!({"draft": draft}))
            }
            "envoy_draft" => self.create_reply(args),
            "envoy_propose_task" => {
                let (link, event) = self.task_source(args)?;
                let mut draft = Draft::proposal(
                    required(args, "summary")?.into(),
                    optional(args, "repo")?.map(str::to_owned),
                    required(args, "why")?.into(),
                    link,
                    now_ms(),
                );
                draft.event = event;
                draft.question = optional(args, "question")?.map(str::to_owned);
                let draft = self.queue()?.create(draft)?;
                Ok(json!({"draft":draft}))
            }
            _ => Err("Unknown Envoy method".into()),
        }
    }

    fn envoy_approve(
        &mut self,
        id: &str,
        edited_text: Option<&str>,
        king_ready: bool,
        king: impl FnOnce(&str) -> bool,
    ) -> Result<bool, String> {
        if self.dispatch_blocked {
            return Err(DISPATCH_PAUSED.into());
        }
        self.reconcile_requests()?;
        let draft = self.queue()?.get(id).cloned().ok_or("Unknown draft")?;
        if draft.kind == DraftKind::LedgerProposal {
            return Err("Use the Ledger approval action with its displayed revision".into());
        }
        if let Some(source) = self.settings.draft_read_only(&draft) {
            return Err(source.approval_refused().into());
        }
        if let Some(link) = &draft.request {
            let request = self.requests_mut()?.get(&link.id)?;
            request.next_turn(Some(link.turn_id))?;
            if let Some(thread) = &request.thread
                && (draft.conversation.as_deref() != Some(&thread.conversation)
                    || draft.thread_ts.as_deref() != Some(&thread.ts))
            {
                return Err(
                    "Draft conflicts with the confirmed request thread; decline this turn".into(),
                );
            }
            if request.requires_thread(link.turn_id)
                && request.thread.is_none()
                && !self.settings.dry_run
            {
                return Err("Follow-up requires a confirmed live thread".into());
            }
        }
        let proposal = draft.kind == DraftKind::TaskProposal;
        if !self.settings.dry_run {
            if proposal && !king_ready {
                return Err("King chat is busy; try approval when he is ready".into());
            }
            if !proposal {
                self.worker()?;
            }
        }
        let queue = self
            .drafts
            .as_mut()
            .ok_or("Envoy draft store unavailable")?;
        let result = apply_approval(
            queue,
            id,
            edited_text,
            self.settings.dry_run,
            self.settings.ruling,
            now_ms(),
            |draft| {
                if draft.kind == DraftKind::TaskProposal {
                    if king(&draft.king_request()) {
                        Ok(true)
                    } else {
                        Err("King chat refused the request".into())
                    }
                } else {
                    submit_send(&self.settings, self.worker.as_ref(), id, draft)?;
                    if let Some(from) = &self.traffic_handle {
                        self.outgoing.insert(id.into(), from.clone());
                    }
                    Ok(false)
                }
            },
        )?;
        if let Err(error) = self.flush_task_approvals(now_ms()) {
            log::warn!("queueing approved Envoy task: {error}");
        }
        Ok(result)
    }

    fn poll_updates(&mut self) -> (Vec<Incoming>, Vec<AgentMessage>) {
        if let Err(error) = self.flush_task_approvals(now_ms()) {
            log::warn!("queueing approved Envoy task: {error}");
        }
        self.poll_facts();
        let mut notifications = self.poll_ledger();
        if self
            .drafts
            .as_mut()
            .is_some_and(|q| q.take_restarted_automatic() > 0)
        {
            notifications.push(
                Incoming::new(
                    Source::Envoy,
                    Severity::Info,
                    "Envoy draft ready",
                    "Automatic drafts were paused after restart and need your approval.",
                )
                .with_target(DRAFTS_TARGET),
            );
        }
        let mut traffic = Vec::new();
        let updates = self.worker.as_ref().map_or_else(Vec::new, Worker::updates);
        for update in updates {
            match update {
                Update::RecordLink { id, result } => {
                    self.pending_record_links.remove(&id);
                    if let Ok(link) = result
                        && let Some(store) = &mut self.auto_replies
                        && let Err(error) = store.record_link(&id, link)
                    {
                        self.error = Some(error);
                    }
                }
                Update::AutoReplyVerified {
                    id,
                    revision,
                    result,
                } => match self.verified_auto_reply(&id, revision, result) {
                    Ok(Some(notice)) => notifications.push(notice),
                    Ok(None) => {}
                    Err(error) => self.error = Some(error),
                },
                Update::SendCancelled { id } => {
                    if let Some(worker) = &self.worker {
                        worker.clear_cancelled(&id);
                    }
                    self.outgoing.remove(&id);
                    if let Some(store) = &mut self.auto_replies
                        && let Err(error) =
                            store.finish(&id, crate::envoy::auto_reply::Status::Cancelled, now_ms())
                    {
                        self.error = Some(error);
                    }
                    // Only turning write off cancels a manual send, even if write is back by now.
                    let reason = self
                        .drafts()
                        .iter()
                        .find(|d| d.id == id)
                        .and_then(|d| {
                            let to = d.destination()?;
                            (!d.automatic || self.settings.read_only(to).is_some())
                                .then(|| crate::envoy::settings::Source::of_conversation(to).held())
                        })
                        .unwrap_or("automatic send cancelled");
                    if let Err(error) = self
                        .queue()
                        .and_then(|q| q.cancel_auto_reply(&id, reason, true))
                    {
                        self.error = Some(error);
                    }
                }
                Update::DeletedEvents { ids, result } => {
                    self.event_deletion_pending = false;
                    if let Err(error) = result.and_then(|()| self.events_deleted(&ids)) {
                        self.error = Some(error);
                    }
                }
                Update::Polled {
                    inbox,
                    events,
                    bridge,
                    notices,
                    polled_at_ms,
                } => {
                    if self.handle.is_some() {
                        self.last_polled_ms = Some(polled_at_ms);
                    }
                    let reply_error = self.record_replies(&inbox).err();
                    self.merge_polled(inbox, events);
                    if let Some(error) = reply_error {
                        self.error = Some(error);
                    }
                    if self.observe_bridge(bridge) {
                        notifications.push(Incoming::new(
                            Source::Envoy,
                            Severity::Warn,
                            "Envoy bridge down",
                            "Slack channel ingestion is falling back to polling.",
                        ));
                    }
                    let current: HashSet<String> = notices.into_iter().collect();
                    for notice in current
                        .difference(&self.notices)
                        .cloned()
                        .collect::<Vec<_>>()
                    {
                        notifications.push(Incoming::new(
                            Source::Envoy,
                            Severity::Warn,
                            "Envoy ingestion",
                            &notice,
                        ));
                    }
                    self.notices = current;
                }
                Update::Sent { id, result } => {
                    if let Some(store) = &mut self.auto_replies {
                        let status = if result.is_ok() {
                            crate::envoy::auto_reply::Status::Sent
                        } else {
                            crate::envoy::auto_reply::Status::Failed
                        };
                        if let Err(error) = store.finish(&id, status, now_ms()) {
                            self.error = Some(error);
                        }
                    }
                    if let Ok(receipt) = &result {
                        self.link_ask_record(&id, receipt);
                    }
                    if let Some(worker) = &self.worker {
                        worker.clear_cancelled(&id);
                    }
                    if self.queue().is_ok_and(|q| q.get(&id).is_none()) {
                        continue;
                    }
                    if let Err(error) = &result {
                        notifications.push(
                            Incoming::new(
                                Source::Envoy,
                                Severity::Warn,
                                "Envoy reply failed",
                                error,
                            )
                            .with_target(DRAFTS_TARGET),
                        );
                    }
                    if let Some(from) = self.outgoing.remove(&id)
                        && result.is_ok()
                    {
                        traffic.push(AgentMessage::new(from, "slack", MessageKind::Relay));
                    }
                    if let Err(e) = self
                        .queue()
                        .and_then(|q| q.finish_receipt(&id, result, now_ms()))
                    {
                        self.error = Some(e);
                    }
                }
                Update::Watches { watches, result } => {
                    self.watches_pending = false;
                    match result {
                        Ok(()) => self.watches = Some(watches),
                        Err(e) => {
                            self.watch_retry_ms = now_ms() + 30_000;
                            self.error = Some(e);
                        }
                    }
                }
                Update::Removed { thread, result } => {
                    match result.and_then(|()| {
                        self.requests_mut()?.change_deletions(|records| {
                            for record in records {
                                if record.thread.as_ref() == Some(&thread) {
                                    record.thread = None;
                                }
                            }
                        })?;
                        let ids: Vec<_> = self
                            .requests()
                            .iter()
                            .filter(|r| r.settled && r.thread.as_ref() == Some(&thread))
                            .map(|r| r.id.clone())
                            .collect();
                        for id in ids {
                            self.requests_mut()?.change(&id, |r| {
                                r.close_requested = false;
                                Ok(())
                            })?;
                        }
                        Ok(())
                    }) {
                        Ok(()) => {}
                        Err(e) => self.error = Some(e),
                    }
                }
                Update::Adopted(result) => {
                    match result.and_then(|threads| {
                        self.reconcile_requests()?;
                        for (thread, label) in threads {
                            self.requests_mut()?.adopt(thread, label, now_ms())?;
                        }
                        self.reconcile_requests()
                    }) {
                        Ok(()) => {}
                        Err(e) => self.error = Some(e),
                    }
                }
                Update::Resolved {
                    command,
                    reply,
                    result,
                } => {
                    let result = crate::envoy::authorize(self, &command.origin)
                        .and(result)
                        .and_then(|destination| self.route(&command.args, &destination));
                    if let Ok(value) = &result {
                        notifications.push(self.draft_notice(&value["draft"]));
                    }
                    reply.send(result.map_err(ControlError::invalid_params));
                }
                Update::BindingPreview {
                    command,
                    requester,
                    reply,
                    result,
                } => {
                    let result = crate::envoy::authorize(self, &command.origin)
                        .and(result)
                        .and_then(|preview| {
                            self.propose_binding(&command.args, *requester, preview)?;
                            self.gateway_envoy_request(&command)
                        });
                    if result.is_ok() {
                        notifications.push(
                            Incoming::new(
                                Source::Envoy,
                                Severity::Info,
                                "Envoy reply routing proposal",
                                "Review the proposed reply recipient in the Envoy Inbox.",
                            )
                            .with_target(DRAFTS_TARGET),
                        );
                    }
                    reply.send(result.map_err(ControlError::invalid_params));
                }
                Update::AskThread(read) => self.thread_read(read),
                Update::UserId(id) => {
                    self.user_id = Some(id);
                }
                Update::Gmail(health) => self.gmail = health,
                Update::GmailError(error) => notifications.push(Incoming::new(
                    Source::Envoy,
                    Severity::Warn,
                    "Envoy mail not shown",
                    &error,
                )),
                Update::PollError {
                    error,
                    polled_at_ms,
                } => {
                    if self.handle.is_some() {
                        self.last_polled_ms = Some(polled_at_ms);
                    }
                    self.error = Some(error);
                }
                Update::Error(error) => {
                    self.error = Some(error);
                }
            }
        }
        match self.auto_approve(now_ms()) {
            Ok(notices) => notifications.extend(notices),
            Err(e) => self.error = Some(e),
        }
        self.resolve_handled();
        if let Err(error) = self.reconcile_auto_replies(false) {
            self.error = Some(error);
        }
        notifications.extend(self.auto_reply_notices());
        notifications.extend(self.stall_notices(now_ms()));
        if self.error != self.error_notified {
            if let Some(error) = self.error.clone() {
                notifications.push(Incoming::new(
                    Source::Envoy,
                    Severity::Warn,
                    "Envoy storage unavailable",
                    &error,
                ));
            }
            self.error_notified = self.error.clone();
        }
        (notifications, traffic)
    }

    /// Who `event` is for. The user's side owns a thread when a dwarf opened it (`reach_out`), the
    /// app watches it, or the Envoy posted in it.
    fn addressee(
        &self,
        event: &InboundEvent,
        thread: &[&InboundEvent],
        dwarves: &[Dwarf],
    ) -> Verdict {
        let root = event.thread_ts.as_deref().unwrap_or(&event.ts);
        let key = format!("{}:{root}", event.conversation);
        let users_thread = self.inbox.user_threads.contains(&key)
            || self
                .requests()
                .iter()
                .any(|r| r.thread.as_ref().is_some_and(|t| t.key() == key))
            || dwarves.iter().any(|a| a.threads.contains(&key))
            || self.inbox.thread_watches.values().any(|w| {
                w.watch.thread.conversation == event.conversation && w.watch.thread.ts == root
            })
            || self
                .drafts()
                .iter()
                .any(|d| d.posted_in(&event.conversation, root));
        if let Some(email) = &event.email {
            return addressee::email(email, &self.inbox.gmail.own(), users_thread);
        }
        addressee::classify(
            event,
            thread,
            self.user_id(),
            users_thread,
            &self.inbox.user_groups,
        )
    }

    fn next_forward(&mut self, now: i64, dwarves: &[Dwarf]) -> Option<(Action, Vec<InboundEvent>)> {
        if (self.pending.is_empty() && !self.relay_notices_due())
            || self.forwarding.is_some()
            || self.answers.busy()
            || now < self.forward_after_ms
        {
            return None;
        }
        let handle = self.handle.clone()?;
        let mut threads: HashMap<(&str, &str), Vec<&InboundEvent>> = HashMap::new();
        for event in self.inbox.events() {
            let key = (
                event.conversation.as_str(),
                event.thread_ts.as_deref().unwrap_or(&event.ts),
            );
            threads.entry(key).or_default().push(event);
        }
        // Classify each complete thread once, including the event itself.
        let protected: HashSet<_> = threads
            .iter()
            .filter_map(|(key, thread)| {
                (self.addressee(thread[0], thread, dwarves).addressee == addressee::Addressee::User)
                    .then_some(*key)
            })
            .collect();
        let pending = std::mem::take(&mut self.pending);
        let (old, fresh): (Vec<_>, Vec<_>) = pending.into_iter().partition(|e| {
            self.backlog.contains(&e.id())
                && e.kind != EventKind::Pin
                && !protected.contains(&(
                    e.conversation.as_str(),
                    e.thread_ts.as_deref().unwrap_or(&e.ts),
                ))
        });
        self.pending = fresh.into();
        let mut batch: Vec<_> = self.pending.drain(..self.pending.len().min(20)).collect();
        self.facts.typing = batch.iter().map(|e| (e.id(), now)).collect();
        let mut lines: Vec<String> = batch
            .iter()
            .map(|e| {
                let root = e.thread_ts.as_deref().unwrap_or(&e.ts);
                let thread: Vec<&InboundEvent> = threads
                    .get(&(e.conversation.as_str(), root))
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|t| t.ts != e.ts)
                    .collect();
                let thread = &thread[thread.len().saturating_sub(20)..];
                e.summary()
                    + &self.addressee(e, thread, dwarves).annotation()
                    + &matching::annotation(&matching::candidates(
                        e,
                        thread,
                        dwarves,
                        &self.inbox.pr_heads,
                    ))
                    + if self.settings.read_only(&e.conversation).is_some() {
                        " — read-only source"
                    } else {
                        ""
                    }
                    + &self.note_suffix(e)
            })
            .collect();
        self.relay_notice_ids = self
            .relays
            .records()
            .iter()
            .filter(|r| r.notice_pending())
            .take(20)
            .map(|r| r.id.clone())
            .collect();
        lines.extend(
            self.relays
                .records()
                .iter()
                .filter(|r| self.relay_notice_ids.contains(&r.id))
                .map(|r| r.notice()),
        );
        if !old.is_empty() {
            lines.insert(
                0,
                format!(
                    "Envoy backlog: {} old or undated event(s) from before restart were not typed; envoy_inbox has them if you need them",
                    old.len()
                ),
            );
            batch.extend(old);
        }
        Some((
            Action::Send {
                handle,
                input: TerminalInput::line(self.handoff(lines.join(" | "))),
            },
            batch,
        ))
    }

    fn reserve_relay(
        &mut self,
        request: RelayRequest,
    ) -> Result<crate::envoy::relay::RelayRecord, String> {
        if self.relay_dirty {
            return Err("Relay storage unavailable".into());
        }
        let mut limiter = self.relays.clone();
        let record = limiter.reserve(request, self.settings.dry_run, now_ms())?;
        limiter.save(&self.relay_path)?;
        self.relays = limiter;
        Ok(record)
    }

    fn task_source(&self, args: &Value) -> Result<(String, Option<String>), String> {
        use crate::envoy::settings::Source;
        let given = |key| optional(args, key).map(|v| v.filter(|s| !s.trim().is_empty()));
        match (given("slack_link")?, given("event")?) {
            (Some(link), None) if Source::of_reference(link) == Source::Gmail => {
                Err("slack_link must be a Slack link; use event for email".into())
            }
            (Some(link), None) => Ok((link.into(), None)),
            (None, Some(id)) => {
                let event = self.inbox.get(id).ok_or("Unknown retained event")?;
                let link = event
                    .permalink
                    .clone()
                    .ok_or("Event has no link; pass slack_link")?;
                Ok((link, Some(event.id())))
            }
            _ => Err("Pass exactly one of slack_link or event".into()),
        }
    }

    /// The source of draft `id`'s destination when the Envoy can't write there.
    fn read_only_by_id(&self, id: &str) -> Option<crate::envoy::settings::Source> {
        let draft = self.drafts().iter().find(|d| d.id == id)?;
        self.settings.draft_read_only(draft)
    }

    fn envoy_edit(&mut self, id: &str, text: &str) -> Result<(), String> {
        self.hold_auto_reply(id, "draft was edited or sent manually")?;
        self.queue()?.edit(id, text, now_ms())
    }

    fn panel_action(
        &mut self,
        action: crate::ui::envoy::DraftAction,
        king_ready: bool,
        king: impl FnOnce(&str) -> bool,
    ) -> (String, Result<bool, String>) {
        match action {
            crate::ui::envoy::DraftAction::TurnOffAutoReply => (
                "auto-reply".into(),
                Err("Settings action requires the application".into()),
            ),
            crate::ui::envoy::DraftAction::OpenDwarf(_)
            | crate::ui::envoy::DraftAction::DismissNeeds(_)
            | crate::ui::envoy::DraftAction::OpenProposer(_)
            | crate::ui::envoy::DraftAction::ShowFiltered(_)
            | crate::ui::envoy::DraftAction::AllowSender(_) => (
                "filtered".into(),
                Err("Filtered email actions require the application".into()),
            ),
            crate::ui::envoy::DraftAction::StartDwarf(_) => (
                String::new(),
                Err("Launch drafts belong to the New dwarf dialog".into()),
            ),
            crate::ui::envoy::DraftAction::DeleteRequest(id) => {
                let result = self.delete_request(&id).map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::DeleteDraft(id) => {
                let result = self.delete_draft(&id).map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::DeleteEvent(id) => {
                let result = self.delete_event(&id).map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::DeleteItems(items) => {
                ("cleanup".into(), self.delete_items(items).map(|()| false))
            }
            crate::ui::envoy::DraftAction::DismissRequest(id) => {
                let result = self.dismiss_request(&id).map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::DismissEvent(id) => {
                let result = self.dismiss_event(&id).map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::DismissDraft(id) => {
                let result = self.dismiss_draft(&id).map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::ClearHandled => {
                ("cleanup".into(), self.clear_handled().map(|()| false))
            }
            crate::ui::envoy::DraftAction::Pause(id) => {
                let result = self
                    .queue()
                    .and_then(|q| q.schedule(&id, None))
                    .map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::Adopt => (
                "adopt".into(),
                self.worker()
                    .and_then(|w| w.submit(Work::Adopt))
                    .map(|()| false),
            ),
            crate::ui::envoy::DraftAction::Binding {
                id,
                proposal_id,
                accept,
            } => {
                let result = self
                    .decide_binding(&id, proposal_id, accept)
                    .map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::Keep(id) => {
                let result = self
                    .requests_mut()
                    .and_then(|s| {
                        s.change(&id, |r| {
                            r.orphan_kept = true;
                            Ok(())
                        })
                    })
                    .map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::Settle(id) => {
                let result = (|| {
                    let request = self.requests_mut()?.get(&id)?.clone();
                    if request.turns.iter().any(|t| {
                        matches!(
                            t.status,
                            crate::envoy::requests::Status::Queued
                                | crate::envoy::requests::Status::Drafted
                                | crate::envoy::requests::Status::Approved
                        )
                    }) {
                        return Err(
                            "Send or delete pending drafts before marking this request done".into(),
                        );
                    }
                    let dry_run = self.settings.dry_run;
                    let borrowed = request
                        .thread
                        .as_ref()
                        .is_some_and(|t| self.borrowed_thread(t));
                    self.requests_mut()?.change(&id, |r| {
                        r.close_requested =
                            r.thread.is_some() && r.reply_after_us.is_some() && !borrowed;
                        if !dry_run || !r.close_requested {
                            r.settled = true;
                        }
                        Ok(())
                    })?;
                    self.reconcile_requests()?;
                    Ok(false)
                })();
                (id, result)
            }
            crate::ui::envoy::DraftAction::Feedback { id, revision, text } => {
                let result = self
                    .hold_auto_reply(&id, "feedback requires manual approval")
                    .and_then(|()| self.queue())
                    .and_then(|q| q.feedback(&id, revision, &text, now_ms()))
                    .map(|()| false);
                (id, result)
            }
            crate::ui::envoy::DraftAction::ApproveLedger { id, revision } => {
                let result = self.approve_ledger(&id, revision);
                (id, result)
            }
            crate::ui::envoy::DraftAction::Approve { id, revision, text } => {
                let result = self
                    .validate_review(&id, revision)
                    .and_then(|()| {
                        if self.dispatch_blocked {
                            return Err(DISPATCH_PAUSED.into());
                        }
                        let draft = self
                            .drafts()
                            .iter()
                            .find(|d| d.id == id)
                            .expect("validated draft");
                        // Before the edit, so a refused click leaves the draft as it was.
                        if let Some(source) = self.settings.draft_read_only(draft) {
                            return Err(source.approval_refused().into());
                        }
                        if draft.request.as_ref().is_some_and(|r| r.agent) && draft.text != text {
                            return Err("Agent requests must keep their original text".into());
                        }
                        self.envoy_edit(&id, &text)
                    })
                    .and_then(|()| self.envoy_approve(&id, None, king_ready, king));
                (id, result)
            }
            crate::ui::envoy::DraftAction::Reject { id, revision } => {
                let result = self
                    .validate_review(&id, revision)
                    .and_then(|()| self.hold_auto_reply(&id, "draft was declined"))
                    .and_then(|()| {
                        let dry_run = self.settings.dry_run;
                        self.queue()?.reject_with_mode(&id, dry_run, now_ms())
                    })
                    .map(|()| self.resolve_handled())
                    .map(|()| false);
                (id, result)
            }
        }
    }

    fn validate_review(&self, id: &str, revision: u64) -> Result<(), String> {
        let draft = self
            .drafts()
            .iter()
            .find(|d| d.id == id)
            .ok_or("Draft is no longer available")?;
        if draft.status != DraftStatus::Pending || draft.revision != revision {
            return Err("Draft changed; review the current version before acting".into());
        }
        Ok(())
    }

    /// Types the next line due, in order: an answer, a fact-finder result, draft feedback, the
    /// next event batch, then the daily ask recheck.
    pub(super) fn type_next(
        &mut self,
        entries: &[crate::attention::Entry],
        dwarves: &[Dwarf],
        now: i64,
        mut submit: impl FnMut(Action) -> ActionId,
    ) {
        if let Some((action, item, revision)) = self.next_answer(entries, now) {
            let id = self.submit_line(action, dwarves, now, &mut submit);
            self.answers.forwarding = Some((id, item, revision));
        } else if let Some((action, key)) = self.next_task_approval(now) {
            let id = self.submit_line(action, dwarves, now, &mut submit);
            self.answers.task_forwarding = Some((id, key));
        } else if let Some((action, job)) = self.next_fact_result(now) {
            let id = self.submit_line(action, dwarves, now, &mut submit);
            self.facts.forwarding = Some((id, job));
        } else if let Some((action, draft, revision)) = self.next_feedback(now) {
            let id = self.submit_line(action, dwarves, now, &mut submit);
            self.feedback_forwarding = Some((id, draft, revision));
        } else if let Some((action, batch)) = self.next_forward(now, dwarves) {
            log::info!("envoy: typing {} event(s)", batch.len());
            let id = self.submit_line(action, dwarves, now, &mut submit);
            self.forwarding = Some((id, batch));
        } else if let Some((action, slot)) = self.next_recheck(entries, now) {
            log::info!("envoy: typing the daily ask recheck");
            let id = self.submit_line(action, dwarves, now, &mut submit);
            self.recheck.forwarding = Some((id, slot));
        }
    }

    /// A typed line ends the Envoy's previous turn, so its events without a verdict are logged
    /// first.
    fn submit_line(
        &mut self,
        action: Action,
        dwarves: &[Dwarf],
        now: i64,
        submit: &mut impl FnMut(Action) -> ActionId,
    ) -> ActionId {
        self.flush_untriaged(now, true, dwarves);
        submit(action)
    }

    /// Settles a typed line's action; true when it delivered an answer.
    pub(super) fn typed_done(
        &mut self,
        result: &ActionResult,
        now: i64,
        mut delivered: impl FnMut(AgentMessage),
    ) -> bool {
        self.gateway_done(result, &mut delivered);
        self.forward_done(result, now, &mut delivered);
        self.feedback_done(result, now);
        self.fact_done(result, now);
        self.recheck_done(result, now);
        let answered = self.answer_done(result, now);
        let task_approved = self.task_approval_done(result, now);
        self.reset_done(result, now);
        answered || task_approved
    }

    fn queue(&mut self) -> Result<&mut DraftQueue, String> {
        self.drafts
            .as_mut()
            .ok_or("Envoy draft store unavailable".into())
    }

    /// The worker fetches the event's thread and answers `reply`.
    fn envoy_event(&self, args: &Value, reply: Reply) {
        let result = required(args, "id")
            .and_then(|id| self.inbox.get(id).cloned().ok_or("Unknown event".into()));
        match result {
            Ok(event) => match self.worker() {
                Ok(worker) => {
                    let note = self.note_for(&event).cloned();
                    let fact_finders = self.fact_finders_for(&event);
                    let _ = worker.submit(Work::Thread {
                        event,
                        note,
                        fact_finders,
                        reply,
                    });
                }
                Err(error) => reply.send(Err(ControlError::new(ErrorCode::Unavailable, error))),
            },
            Err(error) => reply.send(Err(ControlError::invalid_params(error))),
        }
    }
}

impl StrongholdApp {
    pub(super) fn envoy_pane_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .button("Open Envoy pane")
            .on_hover_text("Review messages, requests, and drafts from the Envoy")
            .clicked()
        {
            self.envoy_core.open_request = true;
        }
    }

    pub(super) fn envoy_pane(&mut self, ui: &mut egui::Ui) {
        if let Some(id) = self.envoy_core.open_draft.take() {
            self.envoy_panel.open_draft(&id);
        }
        self.envoy_panel
            .set_cleanup(&self.envoy_core.cleanup.drafts);
        self.envoy_panel
            .set_dismissed_requests(self.envoy_core.dismissed_requests());
        self.envoy_panel.set_requests(self.envoy_core.requests());
        let settings = self.envoy_core.settings();
        self.envoy_panel.set_auto_replies(
            self.envoy_core.auto_replies(),
            settings.auto_reply_facts || settings.ruling,
        );
        self.envoy_panel
            .set_triage(self.envoy_core.triage_records());
        let action = self.envoy_panel.show(
            ui,
            self.envoy_core.drafts(),
            self.envoy_core.inbox(),
            self.envoy_core.settings().dry_run,
            self.envoy_core.error.as_deref(),
        );
        if let Some(action) = action {
            self.apply_envoy_panel_action(action);
        }
    }

    pub(super) fn open_envoy_draft(&mut self, id: Option<String>) {
        self.envoy_core.open_request = true;
        self.envoy_core.open_draft = id;
    }

    pub(super) fn apply_envoy_panel_action(&mut self, action: crate::ui::envoy::DraftAction) {
        if let crate::ui::envoy::DraftAction::OpenDwarf(id) = &action {
            self.open_attention_dwarf(id);
            return;
        }
        if let crate::ui::envoy::DraftAction::DismissNeeds(key) = &action {
            self.dismiss_need(key);
            return;
        }
        if action == crate::ui::envoy::DraftAction::TurnOffAutoReply {
            let settings = self.whip_window.turn_off_auto_reply();
            self.apply_envoy_settings(&settings);
            return;
        }
        if let crate::ui::envoy::DraftAction::OpenProposer(node) = &action {
            self.open_attention_dwarf(node.as_str());
            return;
        }
        if let crate::ui::envoy::DraftAction::StartDwarf(kickoff) = action {
            self.spawn.dialog.open_kickoff(kickoff);
            return;
        }
        if let crate::ui::envoy::DraftAction::ShowFiltered(id) = &action {
            let result = self.envoy_core.show_filtered(id);
            self.envoy_panel.result("filtered", result);
            return;
        }
        if let crate::ui::envoy::DraftAction::AllowSender(sender) = &action {
            self.allow_gmail_sender(sender);
            return;
        }
        let pause = matches!(action, crate::ui::envoy::DraftAction::Pause(_));
        let ready = self.chat_ready();
        let chat = &mut self.chat;
        let (id, result) = self
            .envoy_core
            .panel_action(action, ready, |text| chat.session_mut().send(text));
        if matches!(result, Ok(true)) {
            self.open_chat();
        }
        self.resolve_envoy_notifications();
        if !pause || result.is_err() {
            self.envoy_panel.result(&id, result.map(|_| ()));
        }
        if let Err(e) = self.envoy_core.reconcile_requests() {
            self.envoy_core.error = Some(e);
        }
        self.overlays_changed = true;
    }

    pub(super) fn control_envoy(
        &mut self,
        _ctx: &egui::Context,
        command: EnvoyCommand,
        reply: Reply,
    ) -> Result<(), ControlError> {
        if crate::envoy::control::PUBLIC_METHODS.contains(&command.method.as_str()) {
            let result = self
                .gateway_requester(command.origin.clone())
                .and_then(|who| self.envoy_core.gateway_request(&command, who));
            if command.method == "propose_task"
                && let Ok(value) = &result
            {
                self.raise(self.envoy_core.draft_notice(&value["draft"]));
            }
            if command.method == "reach_out"
                && result.as_ref().is_ok_and(|v| v["merged"] == false)
                && command.args["urgency"] == "blocking"
            {
                self.raise(
                    Incoming::new(
                        Source::Envoy,
                        Severity::Warn,
                        "Blocking request to Envoy",
                        "A dwarf is waiting for an external reply.",
                    )
                    .with_target(DRAFTS_TARGET),
                );
            }
            reply.send(result.map_err(ControlError::invalid_params));
            return Ok(());
        }
        if let Err(e) = crate::envoy::authorize(&self.envoy_core, &command.origin) {
            let error = ControlError::new(ErrorCode::Refused, e);
            reply.send(Err(error.clone()));
            return Err(error);
        }
        if matches!(
            command.method.as_str(),
            "envoy_propose_ledger" | "envoy_revise_ledger"
        ) && command.args["action"] == "edit"
        {
            self.envoy_core
                .resolve_ledger_with(command, reply, crate::ledger::search::call_tool);
            return Ok(());
        }
        if command.method == "envoy_route" {
            // Before the Slack lookup, which would refuse a Gmail id for the wrong reason.
            if let Err(error) = self.envoy_core.check_route(&command.args) {
                reply.send(Err(ControlError::invalid_params(error)));
                return Ok(());
            }
            match self.envoy_core.worker() {
                Ok(worker) => {
                    let thread = command.args["id"].as_str().and_then(|id| {
                        let requests = self.envoy_core.requests();
                        let request = requests.iter().find(|r| r.id == id)?;
                        request.reply_after_us.and(request.thread.clone())
                    });
                    let _ = worker.submit(Work::Resolve {
                        command,
                        thread,
                        reply,
                    });
                }
                Err(e) => reply.send(Err(ControlError::new(ErrorCode::Unavailable, e))),
            }
            return Ok(());
        }
        if command.method == "envoy_link_reply" && command.args.get("requester").is_some() {
            let result: Result<_, String> = (|| {
                let target = required(&command.args, "requester")?;
                let node = self.control_node(target).map_err(|e| e.to_string())?;
                if !node.live {
                    return Err("Requester must be live".into());
                }
                let handle = node
                    .terminal_handle
                    .clone()
                    .ok_or("Requester has no terminal")?;
                let who = self.gateway_requester(crate::review::mark::Origin {
                    terminal_handle: Some(handle),
                    ..Default::default()
                })?;
                let thread = self.envoy_core.binding_thread(&command.args, &who)?;
                Ok((who, thread))
            })();
            match result {
                Ok((requester, Some(thread))) => {
                    match self.envoy_core.worker() {
                        Ok(worker) => {
                            let _ = worker.submit(Work::BindingPreview {
                                command,
                                requester: Box::new(requester),
                                thread,
                                reply,
                            });
                        }
                        Err(e) => reply.send(Err(ControlError::new(ErrorCode::Unavailable, e))),
                    }
                    return Ok(());
                }
                Ok((_, None)) => {}
                Err(e) => {
                    reply.send(Err(ControlError::invalid_params(e)));
                    return Ok(());
                }
            }
        }
        if matches!(command.method.as_str(), "envoy_triage" | "envoy_find_facts") {
            let dwarves = self.envoy_dwarves();
            let result = if command.method == "envoy_triage" {
                self.envoy_core.triage(&command.args, &dwarves)
            } else {
                let quota = crate::envoy::facts::gate::Quota {
                    weekly_percent: self.quotas.claude_weekly().map(|w| w.used_percent),
                    over_threshold: self.whip_window.spawn().quota_active(&self.quotas),
                };
                self.envoy_core.find_facts(&command.args, &dwarves, quota)
            };
            let error = result
                .as_ref()
                .err()
                .cloned()
                .map(ControlError::invalid_params);
            reply.send(result.map_err(ControlError::invalid_params));
            return error.map_or(Ok(()), Err);
        }
        if command.method == "envoy_event" {
            self.envoy_core.envoy_event(&command.args, reply);
            return Ok(());
        }
        if command.method == "envoy_thread" {
            self.envoy_core
                .envoy_thread(&command.args, &self.attention, reply);
            return Ok(());
        }
        if matches!(command.method.as_str(), "envoy_asks" | "envoy_close_ask") {
            let result = self
                .envoy_ask_tool(&command)
                .map_err(ControlError::invalid_params);
            let error = result.as_ref().err().cloned();
            reply.send(result);
            return error.map_or(Ok(()), Err);
        }
        if command.method == "envoy_relay" {
            let result = serde_json::from_value::<RelayRequest>(command.args.clone())
                .map_err(|_| "Relay requires to, summary, slack_link and why".to_owned())
                .and_then(|mut request| {
                    if request.to == "coordinators" {
                        let snapshot = self.snapshot.as_ref().ok_or("Clan snapshot unavailable")?;
                        let selection = crate::broadcast::BroadcastSelection::new(
                            snapshot.runs.iter().map(|r| r.id.clone()),
                        );
                        if crate::broadcast::plan_broadcast(snapshot, &selection, &request.text())
                            .deliveries
                            .is_empty()
                        {
                            return Err("No live coordinators".into());
                        }
                    } else {
                        let node = self.control_node(&request.to).map_err(|e| e.to_string())?;
                        request.to = crate::ui::terminal::watch_handle(node)
                            .ok_or("Relay target has no live terminal")?
                            .into();
                    }
                    self.envoy_core.reserve_relay(request)
                });
            return match result {
                Ok(record) if record.dry_run => {
                    reply.send(Ok(json!({"dry_run":true,"relay":record})));
                    Ok(())
                }
                Ok(record) if record.request.to == "coordinators" => {
                    self.deliver_envoy_broadcast(&record.request, reply)
                }
                Ok(record) => {
                    reply.send(Ok(
                        json!({"status":"queued", "relay_id":record.id, "relay":record}),
                    ));
                    Ok(())
                }
                Err(error) => {
                    let error = ControlError::new(ErrorCode::Refused, error);
                    reply.send(Err(error.clone()));
                    Err(error)
                }
            };
        }
        let result = self
            .envoy_core
            .request(&command)
            .map_err(ControlError::invalid_params);
        if let Ok(value) = &result
            && serde_json::from_value::<Draft>(value["draft"].clone())
                .is_ok_and(|d| d.awaits_user())
            && matches!(
                command.method.as_str(),
                "envoy_draft"
                    | "envoy_propose_task"
                    | "envoy_revise"
                    | "envoy_propose_ledger"
                    | "envoy_revise_ledger"
            )
        {
            self.raise(self.envoy_core.draft_notice(&value["draft"]));
        }
        self.envoy_core.resolve_handled();
        self.resolve_envoy_notifications();
        let error = result.as_ref().err().cloned();
        reply.send(result);
        error.map_or(Ok(()), Err)
    }

    fn deliver_envoy_broadcast(
        &mut self,
        request: &RelayRequest,
        reply: Reply,
    ) -> Result<(), ControlError> {
        let from = self.envoy_core.handle.clone().expect("authorized Envoy");
        let Some(snapshot) = &self.snapshot else {
            let error = ControlError::new(ErrorCode::Unavailable, "Clan snapshot unavailable");
            reply.send(Err(error.clone()));
            return Err(error);
        };
        let selection =
            crate::broadcast::BroadcastSelection::new(snapshot.runs.iter().map(|r| r.id.clone()));
        let mut plan = crate::broadcast::plan_broadcast(snapshot, &selection, &request.text());
        crate::envoy::relay::attribute_broadcast(&mut plan, &from, &request.text());
        if plan.deliveries.is_empty() {
            let error = ControlError::not_found("No live coordinators");
            reply.send(Err(error.clone()));
            return Err(error);
        }
        let traffic = self.traffic.sender();
        std::thread::spawn(move || {
            let mut sender = crate::orca::OrcaClient::new();
            reply.send(Ok(crate::envoy::relay::deliver_broadcast(
                &mut sender,
                &plan,
                &traffic,
                &from,
            )));
        });
        Ok(())
    }

    pub(super) fn poll_envoy(&mut self) {
        let (notifications, traffic) = self.envoy_core.poll_updates();
        for notice in notifications {
            self.raise(notice);
        }
        for message in traffic {
            self.traffic.sender().send(message);
        }
        self.resolve_envoy_notifications();
        self.poll_ask_threads();
        self.forward_relays();
        self.forward_envoy();
        self.forward_gateway();
    }

    fn envoy_target_ready(&self, handle: &str) -> bool {
        self.target_blocked(handle).is_none()
    }

    /// Why `handle` can't take typed input now, or `None` when it can.
    fn target_blocked(&self, handle: &str) -> Option<EnvoyBlockReason> {
        target_blocked(
            self.data.as_ref(),
            self.snapshot.as_ref(),
            handle,
            input_pending(&self.input, self.control.typing_pending(handle), handle)
                || self
                    .envoy_core
                    .relay_actions
                    .values()
                    .any(|(_, m)| m.to == handle),
        )
    }

    pub fn envoy_stuck(&self, now: i64) -> Option<EnvoyStuck> {
        self.envoy_core.diagnose_stuck(now)
    }

    pub fn fix_envoy_stuck(&mut self, fix: EnvoyFix) {
        if let Some(node) = self.envoy_core.apply_stuck_fix(fix) {
            self.select_and_focus(node);
        }
        if fix == EnvoyFix::DeliverNow {
            self.forward_envoy();
        }
        self.resolve_envoy_notifications();
    }

    fn forward_envoy(&mut self) {
        if !self.envoy_core.pending.is_empty() {
            self.envoy_core.blocked_detail = self.envoy_core.delivery_detail(
                &self.input,
                self.control
                    .typing_since(self.envoy_core.handle.as_deref().unwrap_or_default()),
                now_ms(),
            );
        }
        let blocked = match self.envoy_core.handle.as_deref() {
            None => Some(EnvoyBlockReason::NoSession),
            Some(_) if !self.envoy_core.gateway_actions.is_empty() => {
                Some(EnvoyBlockReason::GatewayPending)
            }
            Some(_) if self.envoy_core.typing() => Some(EnvoyBlockReason::BatchPending),
            Some(_) if self.envoy_core.resetting.is_some() => {
                Some(EnvoyBlockReason::ContextResetPending)
            }
            Some(handle) => self.target_blocked(handle),
        };
        let answer_pending = self
            .envoy_core
            .answers
            .due(self.attention.ordered_entries(), now_ms())
            .is_some();
        if let Err(error) = self
            .envoy_core
            .answers
            .flush_task_completion(now_ms(), self.envoy_core.auto_replies.as_mut())
        {
            log::warn!("saving Envoy task approval completion: {error}");
        }
        if self
            .envoy_core
            .answers
            .flush_completion(
                now_ms(),
                self.envoy_core.auto_replies.as_mut(),
                self.envoy_core.settings.ruling,
            )
            .unwrap_or_else(|e| {
                log::warn!("saving Envoy answer completion: {e}");
                false
            })
        {
            let _ = self.attention.reload_reports();
            self.overlays_changed = true;
        }
        if self.envoy_core.answers.busy() {
            self.envoy_core.blocked = Some(EnvoyBlockReason::BatchPending);
            return;
        }
        if blocked.is_none() {
            self.flush_envoy_untriaged();
        }
        self.envoy_core.recheck.session_ready = self.envoy_session.has_tool("envoy_asks");
        let recheck_due = self
            .envoy_core
            .recheck_due(self.attention.ordered_entries(), now_ms());
        if (self.envoy_core.pending.is_empty()
            && !self.envoy_core.feedback_due(now_ms())
            && !self.envoy_core.fact_due(now_ms())
            && !answer_pending
            && !self.envoy_core.task_approval_due(now_ms())
            && !self.envoy_core.relay_notices_due()
            && !recheck_due)
            || blocked.is_some()
        {
            if !self.envoy_core.pending.is_empty() && blocked != self.envoy_core.blocked {
                log::info!(
                    "envoy: {} event(s) waiting: {}; {}",
                    self.envoy_core.pending.len(),
                    blocked.map(EnvoyBlockReason::label).unwrap_or_default(),
                    self.envoy_core.blocked_detail,
                );
            }
            self.envoy_core.blocked = blocked;
            return;
        }
        self.envoy_core.blocked = None;
        if self.envoy_reset() {
            return;
        }
        let dwarves = self.envoy_dwarves();
        let actions = &mut self.actions;
        self.envoy_core.type_next(
            self.attention.ordered_entries(),
            &dwarves,
            now_ms(),
            |action| actions.submit(action),
        );
    }

    fn flush_envoy_untriaged(&mut self) {
        if self.envoy_core.untriaged_due(now_ms()) {
            let dwarves = self.envoy_dwarves();
            self.envoy_core.flush_untriaged(now_ms(), false, &dwarves);
        }
    }

    /// Clears the Envoy's context when a reset is due before what is about to be typed;
    /// true when the `/clear` was submitted and the batch must wait.
    pub(super) fn envoy_reset(&mut self) -> bool {
        let now = now_ms();
        let tokens = self
            .envoy_core
            .handle
            .as_deref()
            .and_then(|h| self.claude_data.as_ref()?.context_for_handle(h));
        let Some((action, reason)) = self.envoy_core.reset_action(now, tokens) else {
            return false;
        };
        log::info!(
            "envoy: fresh context ({}): {} event(s) typed since the last one, context {} tokens, {} pending",
            reason.label(),
            self.envoy_core.context.events_since_reset,
            tokens.map_or("unknown".to_owned(), |t| t.to_string()),
            self.envoy_core.pending.len()
        );
        let id = self.actions.submit(action);
        self.envoy_core.resetting = Some(id);
        true
    }

    /// Live dwarves the Envoy may relay to, with what identifies their work.
    pub(super) fn envoy_dwarves(&self) -> Vec<Dwarf> {
        let Some(snapshot) = &self.snapshot else {
            return Vec::new();
        };
        snapshot
            .nodes
            .iter()
            .filter(|n| {
                n.live
                    && !n.is_parked()
                    && matches!(
                        n.kind,
                        NodeKind::Coordinator
                            | NodeKind::Attendant
                            | NodeKind::Worker
                            | NodeKind::Terminal
                    )
            })
            .map(|n| {
                let handle = n.terminal_handle.as_deref();
                let mine = |origin: &crate::review::mark::Origin| {
                    handle.is_some() && origin.terminal_handle.as_deref() == handle
                };
                let mut context = Vec::new();
                if let Some(run) = n.run_id.as_deref() {
                    context.extend(snapshot.run(run).and_then(|r| r.objective.clone()));
                    // A coordinator answers for every task in its run, a worker for its own.
                    let lead = matches!(n.kind, NodeKind::Coordinator | NodeKind::Attendant);
                    let tasks = self.data.as_ref().and_then(|d| d.tasks.get(run));
                    context.extend(
                        tasks
                            .into_iter()
                            .flatten()
                            .filter(|t| lead || Some(&t.id) == n.task_id.as_ref())
                            .filter_map(|t| t.task_title.clone()),
                    );
                }
                let mut prs = Vec::new();
                for entry in self.review.entries().filter(|e| mine(&e.origin)) {
                    prs.push(format!("{}#{}", entry.pr.repo, entry.pr.number));
                    context.extend(entry.title.clone());
                }
                let threads = self
                    .envoy_core
                    .requests()
                    .iter()
                    .filter(|r| !r.settled && r.bound_requester().is_some_and(|q| mine(&q.origin)))
                    .filter_map(|r| r.thread.as_ref())
                    .map(|t| format!("{}:{}", t.conversation, t.ts))
                    .collect();
                let repo = crate::model::node_repo(n, snapshot);
                Dwarf {
                    id: n.id.0.clone(),
                    label: n.label.clone(),
                    repo: (repo != crate::model::NO_REPO).then_some(repo),
                    branch: n.branch.clone().filter(|b| !b.is_empty()),
                    context,
                    prs,
                    threads,
                }
            })
            .collect()
    }

    pub(super) fn envoy_action_done(&mut self, result: &ActionResult) {
        if let Some(message) = self.envoy_core.relay_done(result, now_ms()) {
            self.traffic.sender().send(message);
        }
        let traffic = self.traffic.sender();
        if self
            .envoy_core
            .typed_done(result, now_ms(), |message| traffic.send(message))
        {
            let _ = self.attention.reload_reports();
            self.overlays_changed = true;
        }
    }
}

/// The last write check, so no send path reaches a read-only source.
fn submit_send(
    settings: &EnvoySettings,
    worker: Option<&Worker>,
    id: &str,
    draft: &Draft,
) -> Result<(), String> {
    let message = draft.outbound()?;
    if let Some(source) = settings.read_only(&message.conversation) {
        return Err(source.held().into());
    }
    worker
        .ok_or("Envoy worker unavailable")?
        .submit(Work::Send {
            id: id.into(),
            message,
        })
}

/// `deliver` runs only after a durable live approval; false means completion is asynchronous.
fn apply_approval(
    queue: &mut DraftQueue,
    id: &str,
    edited_text: Option<&str>,
    dry_run: bool,
    ruling: bool,
    now: i64,
    deliver: impl FnOnce(&Draft) -> Result<bool, String>,
) -> Result<bool, String> {
    let draft = queue.begin_approval_with_ruling(id, edited_text, dry_run, ruling, now)?;
    if draft.status == DraftStatus::DryRunSent {
        return Ok(false);
    }
    match deliver(&draft) {
        Ok(true) => {
            queue.finish(id, Ok(()), now)?;
            Ok(true)
        }
        Ok(false) => Ok(false),
        Err(error) => {
            queue.finish(id, Err(error.clone()), now)?;
            Err(error)
        }
    }
}

impl AppEnvoy {
    pub(super) fn current_stuck_fix(&self, fix: EnvoyFix, now: i64) -> Option<EnvoyFix> {
        self.diagnose_stuck(now)
            .filter(|stuck| stuck.fixes.contains(&fix))
            .map(|_| fix)
    }

    fn apply_stuck_fix(&mut self, fix: EnvoyFix) -> Option<crate::model::NodeId> {
        match fix {
            EnvoyFix::DeliverNow => self.forward_after_ms = 0,
            EnvoyFix::OpenEnvoy => {
                return self.handle.as_deref().map(crate::model::NodeId::terminal);
            }
        }
        None
    }

    fn delivery_detail(
        &self,
        input: &crate::ui::terminal::InputPanelState,
        control_since: Option<i64>,
        now: i64,
    ) -> String {
        let Some(handle) = self.handle.as_deref() else {
            return "No Envoy terminal is configured.".into();
        };
        let mut parts = vec![format!("Terminal {handle}.")];
        if let Some(at) = input.text_sends(handle).map(|(_, at)| at).min() {
            parts.push(format!(
                "UI text send queued {} s ago.",
                now.saturating_sub(at).max(0) / 1000
            ));
        }
        if let Some(at) = control_since {
            parts.push(format!(
                "Control text send queued {} s ago.",
                now.saturating_sub(at).max(0) / 1000
            ));
        }
        let ids = self
            .forwarding
            .as_ref()
            .map(|(id, _)| ("event batch", *id))
            .into_iter()
            .chain(
                self.feedback_forwarding
                    .as_ref()
                    .map(|(id, _, _)| ("feedback", *id)),
            )
            .chain(
                self.facts
                    .forwarding
                    .as_ref()
                    .map(|(id, _)| ("fact-finder result", *id)),
            )
            .chain(self.recheck.forwarding.map(|(id, _)| ("ask recheck", id)))
            .chain(self.resetting.map(|id| ("context reset", id)))
            .chain(self.gateway_actions.keys().map(|id| ("gateway send", *id)));
        for (kind, id) in ids {
            parts.push(format!("{kind} action {id} is pending."));
        }
        parts.join(" ")
    }

    fn diagnose_stuck(&self, now: i64) -> Option<EnvoyStuck> {
        let count = self.stuck_events(now);
        if count == 0 {
            return None;
        }
        let reason = self.blocked.unwrap_or(EnvoyBlockReason::Waiting);
        let fixes = if reason == EnvoyBlockReason::Waiting {
            vec![EnvoyFix::DeliverNow, EnvoyFix::OpenEnvoy]
        } else {
            vec![EnvoyFix::OpenEnvoy]
        };
        Some(EnvoyStuck {
            count,
            waited_ms: now.saturating_sub(self.pending_since_ms.unwrap_or(now)),
            reason,
            detail: self.blocked_detail.clone(),
            fixes,
        })
    }
}

pub(super) fn input_pending(
    input: &crate::ui::terminal::InputPanelState,
    control_pending: bool,
    handle: &str,
) -> bool {
    // Stronghold's local draft never reaches Orca with an event batch.
    input.text_pending(handle) || control_pending
}

/// Why a terminal cannot accept a queued event batch.
pub(super) fn target_blocked(
    data: Option<&crate::clan::ClanData>,
    snapshot: Option<&crate::model::ClanSnapshot>,
    handle: &str,
    input_pending: bool,
) -> Option<EnvoyBlockReason> {
    let Some(terminal) = data.and_then(|d| d.terminal(handle)) else {
        return Some(EnvoyBlockReason::TerminalMissing);
    };
    let idle = snapshot.is_some_and(|s| {
        s.nodes.iter().any(|n| {
            n.terminal_handle.as_deref() == Some(handle)
                && n.live
                && if n.kind == NodeKind::Envoy {
                    let inputs = crate::model::StateInputs {
                        needs_input: data.and_then(|d| d.screen_needs_input(handle)),
                        ..crate::model::StateInputs::new(Some(terminal), None, s.built_at_ms)
                    };
                    crate::model::derive_state(&inputs) == crate::model::NodeState::Idle
                } else {
                    n.state == crate::model::NodeState::Idle
                }
        })
    });
    if !idle {
        return Some(EnvoyBlockReason::Busy);
    }
    if input_pending {
        return Some(EnvoyBlockReason::InputPending);
    }
    let composer = data.and_then(|d| d.screen_composer(handle));
    (!can_forward(terminal, true, false, composer)).then_some(EnvoyBlockReason::PromptUnavailable)
}

/// Whether typed text would land in the agent's empty composer. `composer` is the sampled
/// screen's verdict and settles it; without one, the preview is read, which Orca builds from
/// a stale banner and the last redrawn fragment, so the composer line is often missing from
/// it and the answer errs towards `false`.
pub fn can_forward(
    terminal: &crate::orca::Terminal,
    idle: bool,
    typing: bool,
    composer: Option<crate::detect::ComposerState>,
) -> bool {
    if !idle
        || typing
        || !terminal.writable
        || (terminal.orphaned && terminal.agent_process.agent().is_none())
        || matches!(
            terminal.agent_process,
            crate::orca::processes::AgentProcess::Running {
                foreground: false,
                ..
            }
        )
    {
        return false;
    }
    if !matches!(
        terminal.effective_identity(),
        Some(crate::orca::AgentIdentity::Claude | crate::orca::AgentIdentity::Codex)
    ) {
        return false;
    }
    if let Some(composer) = composer {
        return composer == crate::detect::ComposerState::Empty;
    }
    let Some(preview) = terminal.preview.as_deref() else {
        return false;
    };
    if crate::detect::detect_in_preview(preview).is_some() {
        return false;
    }
    let live = match terminal.effective_identity() {
        Some(crate::orca::AgentIdentity::Claude) => crate::detect::claude_session_live(terminal),
        Some(crate::orca::AgentIdentity::Codex) => preview.lines().any(|l| l.trim() == "›"),
        _ => false,
    };
    let composer = preview
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with('❯') || l.starts_with('›'));
    live && composer.is_some_and(|l| l.chars().skip(1).all(char::is_whitespace))
}

fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    optional(args, key)?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("{key} is required"))
}
fn optional<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        _ => Err(format!("{key} must be a string")),
    }
}

#[cfg(test)]
mod email_tests;
#[cfg(test)]
mod gateway_tests;

/// A reply on its way to an automatic send: verifying, verified, scheduled or automatic.
fn automatic_reply(d: &Draft) -> bool {
    d.kind == DraftKind::Reply
        && d.auto_reply.as_ref().is_some_and(|r| {
            r.verifying || r.verified.is_some() || d.automatic || d.auto_at_ms.is_some()
        })
}

#[cfg(test)]
mod tests;
