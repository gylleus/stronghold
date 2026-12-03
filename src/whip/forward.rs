//! Event forwarder: wakes a Run's coordinator when something it must act on happens.
//!
//! Coordinators never watch the bus themselves (every wake replays their whole context). The
//! forwarder does it for them at no token cost: each tick it picks the Run's real events out of
//! the polled inbox (`worker_done`, `merge_ready`, `question`, `escalation`, never heartbeats)
//! plus tasks Orca failed while their worker kept working, and types one line per batch into
//! the coordinator's terminal (a long backlog becomes one digest line). A report Orca refused
//! only because it revoked the dispatch after misreporting its start
//! ([`ClanData::is_misreported_launch_report`]) is forwarded as the worker's report. It types only into a live Claude session
//! ([`claude_session_live`]): a coordinator that exited leaves a shell, where the line would run
//! as a command. If the coordinator stays unreachable, the user gets one notification per Run.
//!
//! At-least-once: an event counts as forwarded only once its line was typed (see
//! [`Forwarder::record`]). A failed send keeps it pending and retries with a backoff
//! ([`retry_delay_ms`]); after [`ALERT_AFTER_FAILURES`] failures in a row the user gets one
//! notification per Run. Forwarding is live even when the whip is in dry run: it only delivers
//! facts. The forwarded set survives restarts ([`load_forwarded`] / [`save_forwarded`],
//! `forwarded.json` next to `settings.json`), so events that arrived while Stronghold was down are
//! forwarded on start. Pending bus events survive inbox eviction and age limits; newly discovered
//! events are considered up to [`MAX_EVENT_AGE_MS`] old. Failure digests are revalidated each tick. Without that file the first tick counts
//! events older than [`STARTUP_REPLAY_MS`] as already handled. Runs with an attendant (see
//! [`crate::clan::RunRoles`]) leave bus events to it; synthetic failure digests still reach the coordinator.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::clan::ClanData;
use crate::detect::claude_session_live;
use crate::orca::{InboxMessage, MessageType, Timestamp};
use crate::whip::actions::WhipAction;
use crate::whip::progress::ProgressReport;
use crate::whip::rules::failures as task_failures;
use crate::whip::rules::{StallFinding, StallReason, StallTarget};

/// Events older than this are history, never forwarded.
pub const MAX_EVENT_AGE_MS: i64 = 6 * 60 * 60_000;
/// Without a saved forwarded set, events younger than this are still forwarded on the first
/// tick (they may have arrived while Stronghold was restarting); older ones count as handled.
pub const STARTUP_REPLAY_MS: i64 = 10 * 60_000;
/// How long a Run's events may wait for an unreachable coordinator before the user is told.
pub const UNREACHABLE_GRACE_MS: i64 = 5 * 60_000;
/// Longest wait between two attempts to forward a Run's events after failed sends; also how
/// long a handed-out forward may go without an outcome before it is retried.
pub const RETRY_MAX_MS: i64 = 10 * 60_000;
/// Failed sends in a row for a Run before the user is told.
pub const ALERT_AFTER_FAILURES: u32 = 3;
/// File holding the forwarded set, next to `settings.json`.
pub const FORWARDED_FILE: &str = "forwarded.json";
/// Most bus events a forwarded line lists; failure digests are always included.
pub const MAX_LISTED: usize = 5;
/// Prefix of every forwarded line.
pub const EVENT_PREFIX: &str = "Clan event:";

/// Bus message types a coordinator must act on.
const FORWARDED: &[MessageType] = &[
    MessageType::WorkerDone,
    MessageType::MergeReady,
    MessageType::Question,
    MessageType::Escalation,
];

/// One thing a coordinator must hear about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Dedupe key: a message id, revived/unreported task attempt, or failed-run episode.
    pub key: String,
    pub run_id: String,
    pub at_ms: i64,
    /// One line without the prefix, e.g. `worker_done from fix-login: PR open — msg msg_1`.
    pub line: String,
}

/// Wait before the next attempt after `failures` failed sends in a row: the next tick, then
/// 1, 2, 4, 8 minutes, capped at [`RETRY_MAX_MS`].
pub fn retry_delay_ms(failures: u32) -> i64 {
    match failures {
        0 | 1 => 0,
        n => (60_000i64 << (n - 2).min(10)).min(RETRY_MAX_MS),
    }
}

/// Failed sends of one Run's events.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Failures {
    count: u32,
    retry_at_ms: i64,
    handle: String,
    error: String,
    alerted: bool,
}

/// Forwarding state. Owned by the [`crate::whip::WhipEngine`]; pure apart from its memory.
#[derive(Debug, Default)]
pub struct Forwarder {
    seeded: bool,
    failure_episodes: task_failures::Episodes,
    /// Unsent events retained even after they leave the inbox or age out.
    pending: BTreeMap<String, Event>,
    /// Keys forwarded (or seeded) with their event time, pruned to events still visible or
    /// younger than [`MAX_EVENT_AGE_MS`].
    sent: BTreeMap<String, i64>,
    /// Keys handed out in a `Forward` and not yet [`Forwarder::record`]ed: event time, and when
    /// they were handed out.
    in_flight: BTreeMap<String, (i64, i64)>,
    /// Runs whose last send failed.
    failures: BTreeMap<String, Failures>,
    /// Runs with events waiting on an unreachable coordinator, since when.
    waiting: BTreeMap<String, i64>,
    /// Runs the user has been told about; cleared once the coordinator is reachable again.
    alerted: BTreeSet<String>,
    /// `sent` changed since the last [`Forwarder::take_changed`].
    changed: bool,
}

impl Forwarder {
    pub fn new() -> Self {
        Self::default()
    }

    /// A forwarder that starts from a saved forwarded set (see [`load_forwarded`]) instead of
    /// the startup replay window.
    pub fn restored(sent: BTreeMap<String, i64>) -> Self {
        Self {
            seeded: true,
            sent,
            ..Self::default()
        }
    }

    /// The forwarded set, when it changed since the last call; for [`save_forwarded`].
    pub fn take_changed(&mut self) -> Option<ForwardedState> {
        std::mem::take(&mut self.changed).then(|| ForwardedState {
            sent: self.sent.clone(),
            pending: self.pending.clone(),
            failure_episodes: self.failure_episodes.clone(),
        })
    }

    pub fn from_state(state: ForwardedState) -> Self {
        Self {
            seeded: true,
            sent: state.sent,
            pending: state.pending,
            failure_episodes: state.failure_episodes,
            ..Self::default()
        }
    }

    fn mark_sent(&mut self, key: &str, at_ms: i64) {
        self.changed |= self.pending.remove(key).is_some();
        if self.sent.insert(key.to_string(), at_ms).is_none() {
            self.changed = true;
        }
    }

    /// Decides this tick's forwards and alerts. A forwarded event stays pending until
    /// [`Forwarder::record`] reports its send.
    pub fn tick(
        &mut self,
        data: &ClanData,
        report: &ProgressReport,
        findings: &[StallFinding],
        now_ms: i64,
    ) -> Vec<WhipAction> {
        let previous = self.failure_episodes.clone();
        task_failures::reconcile(&mut self.failure_episodes, data);
        self.changed |= previous != self.failure_episodes;
        let mut events = collect_events(data, report, findings, now_ms);
        let mut current_failure_keys = BTreeSet::new();
        let mut due_failure_keys = BTreeSet::new();
        for (run, episode) in &self.failure_episodes {
            current_failure_keys.insert(episode.key.clone());
            let failures: Vec<_> = task_failures::for_run(data, run)
                .into_iter()
                .filter(|f| f.overdue(now_ms, task_failures::DIGEST_AFTER_MS))
                .collect();
            if failures.is_empty() {
                continue;
            }
            due_failure_keys.insert(episode.key.clone());
            if data.errors.is_empty() {
                events.push(Event {
                    key: episode.key.clone(),
                    run_id: run.clone(),
                    at_ms: now_ms,
                    line: task_failures::summary(&failures),
                });
            }
        }
        // Unlike bus facts, an unsent digest is obsolete as soon as its failures are handled.
        if data.errors.is_empty() {
            let before = self.pending.len();
            self.pending.retain(|key, event| {
                !key.starts_with("failed-run:")
                    || due_failure_keys.contains(key)
                    || (current_failure_keys.contains(key)
                        && !data.tasks.contains_key(&event.run_id))
            });
            self.changed |= before != self.pending.len();
        }
        for pending in self.pending.values() {
            if !pending.key.starts_with("failed-run:")
                && !events.iter().any(|e| e.key == pending.key)
            {
                events.push(pending.clone());
            }
        }
        let visible: BTreeSet<&str> = events.iter().map(|e| e.key.as_str()).collect();
        let before = self.sent.len();
        self.sent.retain(|k, at| {
            visible.contains(k.as_str())
                || current_failure_keys.contains(k)
                || now_ms - *at <= MAX_EVENT_AGE_MS
        });
        self.changed |= self.sent.len() != before;
        self.in_flight.retain(|k, _| visible.contains(k.as_str()));
        if !self.seeded {
            self.seeded = true;
            for e in &events {
                if now_ms - e.at_ms > STARTUP_REPLAY_MS {
                    self.mark_sent(&e.key, e.at_ms);
                }
            }
        }

        for e in events.iter().filter(|e| !self.sent.contains_key(&e.key)) {
            if !self.pending.contains_key(&e.key) {
                self.pending.insert(e.key.clone(), e.clone());
                self.changed = true;
            }
        }
        let mut by_run: BTreeMap<String, Vec<&Event>> = BTreeMap::new();
        for e in events.iter().filter(|e| !self.sent.contains_key(&e.key)) {
            by_run.entry(e.run_id.clone()).or_default().push(e);
        }
        self.waiting.retain(|run, _| by_run.contains_key(run));
        self.failures.retain(|run, _| by_run.contains_key(run));

        let mut actions = Vec::new();
        for (run_id, f) in &mut self.failures {
            if f.count >= ALERT_AFTER_FAILURES && !f.alerted {
                f.alerted = true;
                actions.push(WhipAction::ForwardFailing {
                    run_id: run_id.clone(),
                    handle: f.handle.clone(),
                    failures: f.count,
                    error: f.error.clone(),
                });
            }
        }

        let mut per_coordinator: BTreeMap<String, Vec<&Event>> = BTreeMap::new();
        for (run_id, run_events) in by_run {
            let roles = data.run_roles(&run_id);
            let run_events: Vec<_> = run_events
                .into_iter()
                .filter(|e| {
                    if roles.attendant.is_some() && !e.key.starts_with("failed-run:") {
                        self.mark_sent(&e.key, e.at_ms);
                        false
                    } else {
                        true
                    }
                })
                .collect();
            if run_events.is_empty() {
                continue;
            }
            let reachable = roles
                .coordinator
                .clone()
                .filter(|h| data.terminal(h).is_some_and(claude_session_live));
            match reachable {
                Some(handle) => {
                    self.waiting.remove(&run_id);
                    self.alerted.remove(&run_id);
                    let backing_off = self
                        .failures
                        .get(&run_id)
                        .is_some_and(|f| now_ms < f.retry_at_ms);
                    if backing_off {
                        continue;
                    }
                    let due: Vec<&Event> = run_events
                        .into_iter()
                        .filter(|e| {
                            self.in_flight
                                .get(&e.key)
                                .is_none_or(|(_, since)| now_ms - since >= RETRY_MAX_MS)
                        })
                        .collect();
                    if !due.is_empty() {
                        per_coordinator.entry(handle).or_default().extend(due);
                    }
                }
                None => {
                    let since = *self.waiting.entry(run_id.clone()).or_insert(now_ms);
                    if now_ms - since >= UNREACHABLE_GRACE_MS && self.alerted.insert(run_id.clone())
                    {
                        let reason =
                            coordinator_unavailable_reason(data, roles.coordinator.as_deref());
                        actions.push(WhipAction::CoordinatorUnreachable {
                            reason,
                            run_id,
                            waiting: run_events.len(),
                            first: run_events[0].line.clone(),
                        });
                    }
                }
            }
        }

        for (handle, mut batch) in per_coordinator {
            batch.sort_by_key(|e| e.at_ms);
            for e in &batch {
                self.in_flight.insert(e.key.clone(), (e.at_ms, now_ms));
            }
            let run_ids: BTreeSet<String> = batch.iter().map(|e| e.run_id.clone()).collect();
            actions.push(WhipAction::Forward {
                text: forward_text(&batch, &run_ids),
                handle,
                run_ids: run_ids.into_iter().collect(),
                keys: batch.iter().map(|e| e.key.clone()).collect(),
            });
        }
        actions
    }

    /// A whip safety hold postponed input before any send. Keep the durable events queued
    /// without counting it as a delivery failure or leaving an in-flight attempt behind.
    pub fn defer(&mut self, keys: &[String]) {
        for key in keys {
            self.in_flight.remove(key);
        }
    }

    /// Records how a `Forward` of `keys` to `handle` went. Sent marks the events forwarded and
    /// clears the Runs' failures; an error keeps them pending and backs the Runs off.
    pub fn record(
        &mut self,
        handle: &str,
        keys: &[String],
        run_ids: &[String],
        result: Result<(), &str>,
        now_ms: i64,
    ) {
        for key in keys {
            if let Some((at_ms, _)) = self.in_flight.remove(key)
                && result.is_ok()
            {
                self.mark_sent(key, at_ms);
            }
        }
        for run_id in run_ids {
            let Err(error) = result else {
                self.failures.remove(run_id);
                continue;
            };
            let f = self
                .failures
                .entry(run_id.clone())
                .or_insert_with(|| Failures {
                    count: 0,
                    retry_at_ms: now_ms,
                    handle: handle.to_string(),
                    error: String::new(),
                    alerted: false,
                });
            f.count += 1;
            f.retry_at_ms = now_ms + retry_delay_ms(f.count);
            f.handle = handle.to_string();
            f.error = error.to_string();
        }
    }
}

fn coordinator_unavailable_reason(data: &ClanData, handle: Option<&str>) -> String {
    let Some(handle) = handle else {
        return "no coordinator resolved".into();
    };
    let reason = data
        .terminal(handle)
        .map_or(
            Some("coordinator terminal is missing"),
            crate::detect::claude_session_unavailable,
        )
        .unwrap_or("live input could not be verified");
    format!("{handle}: {reason}")
}

/// Durable delivery state. Older files contain only `sent`; missing `pending` defaults empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardedState {
    pub sent: BTreeMap<String, i64>,
    #[serde(default)]
    pending: BTreeMap<String, Event>,
    #[serde(default)]
    failure_episodes: task_failures::Episodes,
}

/// Reads the forwarded set saved at `path`. `None` when there is none or it is unreadable
/// (logged), so the forwarder falls back to the startup replay window.
pub fn load_forwarded(path: &Path) -> Option<ForwardedState> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!("whip: cannot read {}: {e}", path.display());
            return None;
        }
    };
    serde_json::from_str::<ForwardedState>(&text)
        .inspect_err(|e| log::warn!("whip: ignoring invalid {}: {e}", path.display()))
        .ok()
}

/// Writes the forwarded set to `path` atomically.
pub fn save_forwarded(path: &Path, state: &ForwardedState) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string(state)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

/// The line typed into the coordinator: failure digests, up to [`MAX_LISTED`] bus events,
/// then a count and how to read the remaining bus events in full. Synthetic digests must
/// stay in the line because they cannot be read from the bus.
pub fn forward_text(batch: &[&Event], run_ids: &BTreeSet<String>) -> String {
    let digests = batch.iter().filter(|e| e.key.starts_with("failed-run:"));
    let bus = batch.iter().filter(|e| !e.key.starts_with("failed-run:"));
    let mut lines: Vec<String> = digests
        .chain(bus.take(MAX_LISTED))
        .map(|e| e.line.clone())
        .collect();
    if batch.len() > lines.len() {
        lines.push(format!("and {} more", batch.len() - lines.len()));
    }
    let read: Vec<String> = run_ids
        .iter()
        .map(|r| format!("`orca orchestration check --run {r} --all`"))
        .collect();
    format!(
        "{EVENT_PREFIX} {}. Read in full with {}.",
        lines.join(" | "),
        read.join(" / ")
    )
}

/// The Runs' real events still in the polled inbox, plus one per task that Orca failed while
/// its worker kept working, and one per worker that looks finished but never reported (a
/// [`StallReason::MissingReport`] finding).
pub fn collect_events(
    data: &ClanData,
    report: &ProgressReport,
    findings: &[StallFinding],
    now_ms: i64,
) -> Vec<Event> {
    let mut events: Vec<Event> = data
        .inbox
        .iter()
        .filter_map(|m| message_event(data, m, now_ms))
        .collect();
    for task in report.tasks.iter().filter(|t| t.failed_but_alive) {
        let worker = task.owner_handle.as_deref().unwrap_or("its worker");
        events.push(Event {
            key: format!("revived:{}", task.task_id),
            run_id: task.run_id.clone(),
            at_ms: now_ms,
            line: format!(
                "task {} is marked failed in Orca but {worker} is still working on it; Orca \
                 rejects its heartbeats and worker_done, so read its terminal for the result",
                task_label(data, &task.run_id, &task.task_id)
            ),
        });
    }
    for f in findings
        .iter()
        .filter(|f| f.reason == StallReason::MissingReport)
    {
        let StallTarget::Worker {
            handle,
            task_id,
            run_id,
        } = &f.target
        else {
            continue;
        };
        let dispatch = report
            .tasks
            .iter()
            .find(|t| &t.task_id == task_id)
            .and_then(|t| t.dispatch_id.as_deref())
            .unwrap_or("");
        events.push(Event {
            key: format!("unreported:{task_id}:{dispatch}"),
            run_id: run_id.clone(),
            at_ms: now_ms,
            line: format!(
                "worker {handle} looks finished on task {} but never reported: idle at its \
                 prompt and no worker_done/merge_ready on the bus; read its terminal",
                task_label(data, run_id, task_id)
            ),
        });
    }
    events
}

fn message_event(data: &ClanData, m: &InboxMessage, now_ms: i64) -> Option<Event> {
    let kind = m.message_type.as_ref().filter(|k| FORWARDED.contains(k))?;
    let revoked = data.is_misreported_launch_report(m);
    if is_rejected(m) && !revoked {
        return None;
    }
    let run_id = m.run_id.clone()?;
    let at_ms = m.created_at.as_ref().and_then(Timestamp::epoch_ms)?;
    if now_ms - at_ms > MAX_EVENT_AGE_MS {
        return None;
    }
    let from = m.from_handle.as_deref().unwrap_or("?");
    if data.effective_coordinator(&run_id).as_deref() == Some(from) {
        return None;
    }
    let source = m
        .parsed_payload()
        .and_then(|p| p.task_id)
        .map(|t| task_label(data, &run_id, &t))
        .unwrap_or_else(|| from.to_string());
    let mut subject = m
        .subject
        .as_deref()
        .map(|s| s.replace(['\n', '\r'], " "))
        .unwrap_or_default();
    if revoked {
        let original = subject.strip_prefix("Rejected ").unwrap_or(&subject);
        let original = original
            .split_once(": ")
            .map_or(original, |(_, rest)| rest)
            .to_string();
        subject = format!(
            "{original} (rejected by Orca on a dispatch it revoked after a misreported launch; \
             the report stands, its body has the original)"
        );
    }
    Some(Event {
        key: m.id.clone(),
        run_id,
        at_ms,
        line: format!("{} from {source}: {subject} — msg {}", kind.as_str(), m.id),
    })
}

fn task_label(data: &ClanData, run_id: &str, task_id: &str) -> String {
    data.tasks
        .get(run_id)
        .and_then(|ts| ts.iter().find(|t| t.id == task_id))
        .map_or_else(|| task_id.to_string(), |t| t.label().to_string())
}

/// Orca echoes a refused message (e.g. a report on a revoked dispatch) with this marker.
fn is_rejected(m: &InboxMessage) -> bool {
    m.payload
        .as_deref()
        .is_some_and(|p| p.contains(crate::orca::REJECTION_KEY))
        || m.subject
            .as_deref()
            .is_some_and(|s| s.starts_with("Rejected "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::{AgentIdentity, Run, Task, TaskStatus, Terminal, Worker};
    use crate::whip::progress::ProgressTracker;
    use serde_json::json;

    const RUN: &str = "run_1";
    const COORD: &str = "term_coord";
    const WORKER: &str = "term_worker";
    const MIN: i64 = 60_000;
    const NOW: i64 = 1_790_000_000_000;
    const CLAUDE_IDLE: &str = "⏺ Dispatched.\nnew task? /clear to save 120k tokens";
    const SHELL: &str = "~/orca/workspaces/x  main ✔        3m";

    fn coordinator(preview: &str) -> Terminal {
        Terminal {
            handle: COORD.into(),
            connected: true,
            agent_identity: Some(AgentIdentity::Claude),
            preview: Some(preview.into()),
            ..Default::default()
        }
    }

    fn msg(id: &str, from: &str, kind: &str, at: i64, subject: &str) -> InboxMessage {
        serde_json::from_value(json!({
            "id": id, "run_id": RUN, "from_handle": from, "to_handle": format!("run:{RUN}"),
            "type": kind, "subject": subject, "created_at": at,
            "payload": json!({"taskId": "t1", "dispatchId": "ctx_t1"}).to_string(),
        }))
        .unwrap()
    }

    fn clan(preview: &str, inbox: Vec<InboxMessage>) -> ClanData {
        let task: Task = serde_json::from_value(json!({
            "id": "t1", "run_id": RUN, "status": "dispatched", "display_name": "fix-login",
            "created_by_terminal_handle": COORD, "created_at": NOW - 60 * MIN,
        }))
        .unwrap();
        let worker: Worker = serde_json::from_value(json!({
            "dispatchId": "ctx_t1", "taskId": "t1", "runId": RUN,
            "dispatchStatus": "dispatched", "agentTerminalHandle": WORKER,
        }))
        .unwrap();
        ClanData {
            polled_at_ms: NOW,
            terminals: vec![
                coordinator(preview),
                Terminal {
                    handle: WORKER.into(),
                    ..Default::default()
                },
            ],
            runs: vec![
                serde_json::from_value::<Run>(json!({
                    "id": RUN, "coordinator_handle": COORD,
                    "created_at": NOW - 60 * MIN, "updated_at": NOW,
                }))
                .unwrap(),
            ],
            workers: vec![worker],
            tasks: [(RUN.to_string(), vec![task])].into(),
            inbox,
            ..Default::default()
        }
    }

    fn tick(f: &mut Forwarder, data: &ClanData, now: i64) -> Vec<WhipAction> {
        let report = ProgressTracker::new().update(data, now);
        f.tick(data, &report, &[], now)
    }

    fn forwards(actions: &[WhipAction]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|a| match a {
                WhipAction::Forward { handle, text, .. } => Some(format!("{handle}: {text}")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn bus_backlog_never_hides_a_failure_digest_that_is_not_on_the_bus() {
        let mut events: Vec<_> = (0..10)
            .map(|i| Event {
                key: format!("msg{i}"),
                run_id: RUN.into(),
                at_ms: NOW,
                line: format!("question {i}"),
            })
            .collect();
        events.push(Event {
            key: "failed-run:episode".into(),
            run_id: RUN.into(),
            at_ms: NOW,
            line: "2 failed, no retry: checkout: build failed".into(),
        });
        let text = forward_text(&events.iter().collect::<Vec<_>>(), &[RUN.to_owned()].into());
        assert!(text.contains("2 failed, no retry: checkout: build failed"));
        assert!(text.contains("and 5 more"));
    }

    #[test]
    fn failed_run_digest_is_once_per_episode_and_survives_restart() {
        let mut data = clan(CLAUDE_IDLE, vec![]);
        let task = &mut data.tasks.get_mut(RUN).unwrap()[0];
        task.status = TaskStatus::Failed;
        task.completed_at = Some(Timestamp::Millis(NOW));
        task.result = Some("tests failed".into());
        let mut other = task.clone();
        other.id = "t2".into();
        data.tasks.get_mut(RUN).unwrap().push(other);
        let mut f = Forwarder::new();
        assert!(tick(&mut f, &data, NOW + 15 * MIN - 1).is_empty());
        // A later coordinator message must not erase unhandled failures.
        data.inbox
            .push(msg("coord", COORD, "heartbeat", NOW + 15 * MIN, "working"));
        let actions = tick(&mut f, &data, NOW + 15 * MIN);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, WhipAction::Forward {text, ..}
            if text.contains("2 failed, no retry") && text.contains("tests failed")))
        );
        assert!(actions.iter().all(WhipAction::live_in_dry_run));
        let (handle, keys, runs) = forward_of(&actions);
        f.record(&handle, &keys, &runs, Ok(()), NOW + 15 * MIN);
        let state = f.take_changed().unwrap();
        let encoded = serde_json::to_string(&state).unwrap();
        let mut f = Forwarder::from_state(serde_json::from_str(&encoded).unwrap());
        data.tasks.get_mut(RUN).unwrap()[0].status = TaskStatus::Ready;
        assert!(tick(&mut f, &data, NOW + 8 * 60 * MIN).is_empty());
        data.tasks.get_mut(RUN).unwrap()[1].status = TaskStatus::Completed;
        assert!(tick(&mut f, &data, NOW + 8 * 60 * MIN + 1).is_empty());
        let task = &mut data.tasks.get_mut(RUN).unwrap()[0];
        task.status = TaskStatus::Failed;
        task.completed_at = Some(Timestamp::Millis(NOW + 8 * 60 * MIN));
        let actions = tick(&mut f, &data, NOW + 8 * 60 * MIN + 15 * MIN);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, WhipAction::Forward {text, ..}
            if text.contains("1 failed, no retry")))
        );
        assert_ne!(forward_of(&actions).1, keys);
    }

    #[test]
    fn pending_failed_digest_clears_on_retry_but_send_failure_retries() {
        let mut data = clan(CLAUDE_IDLE, vec![]);
        let task = &mut data.tasks.get_mut(RUN).unwrap()[0];
        task.status = TaskStatus::Failed;
        task.completed_at = Some(Timestamp::Millis(NOW - 20 * MIN));
        task.result = Some("build failed".into());
        let mut f = Forwarder::new();
        let (handle, keys, runs) = forward_of(&tick(&mut f, &data, NOW));
        f.record(&handle, &keys, &runs, Err("offline"), NOW);
        assert_eq!(forward_of(&tick(&mut f, &data, NOW + 1)).1, keys);
        f.record(&handle, &keys, &runs, Err("offline"), NOW + 1);
        data.tasks.get_mut(RUN).unwrap()[0].status = TaskStatus::Ready;
        assert!(tick(&mut f, &data, NOW + 2 * MIN).is_empty());
        assert!(f.take_changed().unwrap().pending.is_empty());
    }

    #[test]
    fn hook_identity_forwards_and_outages_name_the_handle_and_failed_check() {
        let mut data = clan(
            "⏵⏵ auto mode on",
            vec![msg("m1", WORKER, "question", NOW - MIN, "approval needed")],
        );
        data.terminals[0].agent_identity = None;
        data.terminals[0].session_identity = Some(AgentIdentity::Claude);
        assert!(
            tick(&mut Forwarder::new(), &data, NOW)
                .iter()
                .any(|a| matches!(a, WhipAction::Forward { .. }))
        );
        for (identity, preview, reason) in [
            (AgentIdentity::Codex, "⏵⏵ auto mode on", "not Claude"),
            (AgentIdentity::Claude, "", "empty preview"),
            (
                AgentIdentity::Claude,
                "⏵⏵ auto mode on\n~/repo %",
                "screen ends in a shell prompt",
            ),
        ] {
            data.terminals[0].agent_identity = Some(identity);
            data.terminals[0].preview = Some(preview.into());
            let mut f = Forwarder::new();
            assert!(tick(&mut f, &data, NOW).is_empty());
            let actions = tick(&mut f, &data, NOW + UNREACHABLE_GRACE_MS);
            assert!(
                actions.iter().any(|a| matches!(a,
                WhipAction::CoordinatorUnreachable { reason: actual, .. }
                if actual == &format!("{COORD}: {reason}"))),
                "{actions:?}"
            );
        }
        assert_eq!(
            coordinator_unavailable_reason(&data, None),
            "no coordinator resolved"
        );
    }

    #[test]
    fn pending_events_survive_detection_outage_restart_and_inbox_eviction() {
        use crate::orca::processes::AgentProcess;
        let mut data = clan(
            "",
            vec![msg("m1", WORKER, "question", NOW - MIN, "approval needed")],
        );
        data.terminals[0].orphaned = true;
        data.terminals[0].agent_identity = None;
        let mut f = Forwarder::new();
        assert!(tick(&mut f, &data, NOW).is_empty());
        let path = tempfile::tempdir().unwrap();
        let file = path.path().join("forwarded.json");
        save_forwarded(&file, &f.take_changed().unwrap()).unwrap();
        let mut restarted = Forwarder::from_state(load_forwarded(&file).unwrap());
        data.inbox.clear();
        data.terminals[0].connected = true;
        data.terminals[0].writable = true;
        data.terminals[0].agent_process = AgentProcess::Running {
            agent: AgentIdentity::Claude,
            foreground: true,
        };
        let now = NOW + MAX_EVENT_AGE_MS + MIN;
        let (handle, keys, runs) = forward_of(&tick(&mut restarted, &data, now));
        assert_eq!(keys, ["m1"]);
        restarted.record(&handle, &keys, &runs, Err("transient send failure"), now);
        let (handle, keys, runs) = forward_of(&tick(&mut restarted, &data, now + MIN));
        restarted.record(&handle, &keys, &runs, Ok(()), now + MIN);
        let saved = restarted.take_changed().unwrap();
        assert!(saved.pending.is_empty());
        assert!(saved.sent.contains_key("m1"));
        assert!(tick(&mut restarted, &data, now + 2 * MIN).is_empty());
    }

    #[test]
    fn inspector_sparse_preview_is_reachable_with_foreground_claude() {
        let mut data = clan(
            "launch-script.sh\n8",
            vec![msg("m1", WORKER, "worker_done", NOW - MIN, "done")],
        );
        data.terminals[0].writable = true;
        data.terminals[0].agent_process = crate::orca::processes::AgentProcess::Running {
            agent: AgentIdentity::Claude,
            foreground: true,
        };
        assert_eq!(forwards(&tick(&mut Forwarder::new(), &data, NOW)).len(), 1);
    }

    #[test]
    fn forwards_real_events_once_and_skips_heartbeats() {
        let data = clan(
            CLAUDE_IDLE,
            vec![
                msg("m2", WORKER, "merge_ready", NOW - MIN, "PR #9 green"),
                msg("m1", WORKER, "heartbeat", NOW - 2 * MIN, "alive"),
            ],
        );
        let mut f = Forwarder::new();
        let first = forwards(&tick(&mut f, &data, NOW));
        assert_eq!(
            first,
            vec![
                "term_coord: Clan event: merge_ready from fix-login: PR #9 green — msg m2. \
                 Read in full with `orca orchestration check --run run_1 --all`."
            ]
        );
        assert!(tick(&mut f, &data, NOW + MIN).is_empty());
    }

    #[test]
    fn batches_events_in_time_order() {
        let data = clan(
            CLAUDE_IDLE,
            vec![
                msg("m2", WORKER, "question", NOW - MIN, "A or B?"),
                msg("m1", WORKER, "escalation", NOW - 2 * MIN, "CI on fire"),
            ],
        );
        let out = forwards(&tick(&mut Forwarder::new(), &data, NOW));
        assert_eq!(out.len(), 1);
        let (esc, q) = (
            out[0].find("escalation").unwrap(),
            out[0].find("question").unwrap(),
        );
        assert!(esc < q, "{}", out[0]);
    }

    #[test]
    fn startup_skips_old_events_and_never_forwards_history() {
        let data = clan(
            CLAUDE_IDLE,
            vec![
                msg(
                    "old",
                    WORKER,
                    "worker_done",
                    NOW - 30 * MIN,
                    "done long ago",
                ),
                msg("new", WORKER, "worker_done", NOW - 2 * MIN, "just done"),
                msg(
                    "ancient",
                    WORKER,
                    "worker_done",
                    NOW - 7 * 60 * MIN,
                    "yesterday",
                ),
            ],
        );
        let out = forwards(&tick(&mut Forwarder::new(), &data, NOW));
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("msg new") && !out[0].contains("msg old"));
    }

    #[test]
    fn ignores_the_coordinators_own_and_rejected_messages() {
        let mut rejected = msg(
            "m2",
            WORKER,
            "worker_done",
            NOW - MIN,
            "Rejected worker_done: x",
        );
        rejected.payload = Some(json!({"_orcaLifecycleRejection": "revoked"}).to_string());
        let data = clan(
            CLAUDE_IDLE,
            vec![msg("m1", COORD, "question", NOW - MIN, "my own"), rejected],
        );
        assert!(tick(&mut Forwarder::new(), &data, NOW).is_empty());
    }

    #[test]
    fn forwards_a_report_rejected_on_a_revoked_dispatch() {
        let mut revoked = msg(
            "m1",
            WORKER,
            "worker_done",
            NOW - MIN,
            "Rejected worker_done: PR 8118 open",
        );
        revoked.payload = Some(
            json!({"taskId": "t1", "dispatchId": "ctx_1", "_orcaLifecycleRejection": {
                "code": "dispatch_capability_invalid",
                "reason": "Dispatch ctx_1 capability is revoked."}})
            .to_string(),
        );
        let mut data = clan(CLAUDE_IDLE, vec![revoked]);
        let task = &mut data.tasks.get_mut(RUN).unwrap()[0];
        task.status = TaskStatus::Failed;
        task.dispatch_id = Some("ctx_1".into());
        let out = forwards(&tick(&mut Forwarder::new(), &data, NOW));
        assert_eq!(out.len(), 1);
        assert!(
            out[0].contains(": PR 8118 open (rejected by Orca"),
            "{}",
            out[0]
        );
        assert!(out[0].contains("the report stands"));

        // A dispatch the coordinator replaced stays ignored.
        data.tasks.get_mut(RUN).unwrap()[0].dispatch_id = Some("ctx_2".into());
        assert!(tick(&mut Forwarder::new(), &data, NOW).is_empty());
    }

    #[test]
    fn a_backlog_is_one_digest_line() {
        let inbox = (0..8)
            .map(|i| {
                let id = format!("m{i}");
                msg(
                    &id,
                    WORKER,
                    "worker_done",
                    NOW - MIN + i,
                    &format!("done {i}"),
                )
            })
            .collect();
        let out = forwards(&tick(&mut Forwarder::new(), &clan(CLAUDE_IDLE, inbox), NOW));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].matches("worker_done from").count(), MAX_LISTED);
        assert!(out[0].contains("| and 3 more."), "{}", out[0]);
    }

    #[test]
    fn never_types_into_a_shell_and_alerts_once() {
        let data = clan(
            SHELL,
            vec![msg("m1", WORKER, "worker_done", NOW - MIN, "done")],
        );
        let mut f = Forwarder::new();
        assert!(tick(&mut f, &data, NOW).is_empty());
        let later = tick(&mut f, &data, NOW + UNREACHABLE_GRACE_MS);
        assert!(matches!(
            later.as_slice(),
            [WhipAction::CoordinatorUnreachable { run_id, waiting: 1, .. }] if run_id == RUN
        ));
        assert!(tick(&mut f, &data, NOW + 2 * UNREACHABLE_GRACE_MS).is_empty());

        // The coordinator comes back: the queued event goes through.
        let back = clan(
            CLAUDE_IDLE,
            vec![msg("m1", WORKER, "worker_done", NOW - MIN, "done")],
        );
        let out = forwards(&tick(&mut f, &back, NOW + 2 * UNREACHABLE_GRACE_MS + MIN));
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("msg m1"));
    }

    #[test]
    fn tells_the_coordinator_about_a_failed_task_whose_worker_kept_going() {
        let mut data = clan(
            CLAUDE_IDLE,
            vec![msg("hb", WORKER, "heartbeat", NOW - MIN, "implementing")],
        );
        let task = &mut data.tasks.get_mut(RUN).unwrap()[0];
        task.status = crate::orca::TaskStatus::Failed;
        task.completed_at = Some(Timestamp::Millis(NOW - 20 * MIN));
        data.workers[0].dispatch_status = Some(crate::orca::DispatchStatus::Failed);
        let mut f = Forwarder::new();
        let out = forwards(&tick(&mut f, &data, NOW));
        assert_eq!(out.len(), 1);
        assert!(
            out[0].contains(
                "task fix-login is marked failed in Orca but term_worker is still working"
            ),
            "{}",
            out[0]
        );
        assert!(tick(&mut f, &data, NOW + MIN).is_empty());
    }

    /// The keys and run ids of the single `Forward` in `actions`.
    fn forward_of(actions: &[WhipAction]) -> (String, Vec<String>, Vec<String>) {
        match actions {
            [
                WhipAction::Forward {
                    handle,
                    keys,
                    run_ids,
                    ..
                },
            ] => (handle.clone(), keys.clone(), run_ids.clone()),
            other => panic!("expected one forward, got {other:?}"),
        }
    }

    #[test]
    fn retry_delay_backs_off_to_ten_minutes() {
        let delays: Vec<i64> = (1..=7).map(retry_delay_ms).collect();
        assert_eq!(
            delays,
            vec![0, MIN, 2 * MIN, 4 * MIN, 8 * MIN, 10 * MIN, 10 * MIN]
        );
    }

    #[test]
    fn success_marks_events_sent() {
        let data = clan(
            CLAUDE_IDLE,
            vec![msg("m1", WORKER, "worker_done", NOW - MIN, "done")],
        );
        let mut f = Forwarder::new();
        let (handle, keys, runs) = forward_of(&tick(&mut f, &data, NOW));
        assert_eq!(keys, vec!["m1"]);
        // Handed out but not yet confirmed: not sent again meanwhile.
        assert!(tick(&mut f, &data, NOW + MIN).is_empty());
        f.record(&handle, &keys, &runs, Ok(()), NOW + MIN);
        assert!(f.take_changed().is_some_and(|s| s.sent.contains_key("m1")));
        assert!(tick(&mut f, &data, NOW + 30 * MIN).is_empty());
    }

    #[test]
    fn unconfirmed_forward_is_retried_after_the_retry_cap() {
        let data = clan(
            CLAUDE_IDLE,
            vec![msg("m1", WORKER, "worker_done", NOW - MIN, "done")],
        );
        let mut f = Forwarder::new();
        forward_of(&tick(&mut f, &data, NOW));
        assert!(tick(&mut f, &data, NOW + RETRY_MAX_MS - 1).is_empty());
        forward_of(&tick(&mut f, &data, NOW + RETRY_MAX_MS));
    }

    #[test]
    fn failed_send_is_retried_with_backoff_and_alerts_once() {
        let data = clan(
            CLAUDE_IDLE,
            vec![msg("m1", WORKER, "worker_done", NOW - MIN, "done")],
        );
        let mut f = Forwarder::new();
        let fail = |f: &mut Forwarder, now: i64| {
            let (handle, keys, runs) = forward_of(&tick(f, &data, now));
            f.record(&handle, &keys, &runs, Err("failed: orca down"), now);
        };
        let mut now = NOW;
        // First failure: retried on the next tick.
        fail(&mut f, now);
        now += MIN;
        // Second failure: next try a minute later.
        fail(&mut f, now);
        assert!(tick(&mut f, &data, now + MIN - 1).is_empty());
        now += MIN;
        // Third failure: Karl is told once, on the next tick, while retries go on.
        fail(&mut f, now);
        let alert = tick(&mut f, &data, now + 1);
        assert!(
            matches!(
                alert.as_slice(),
                [WhipAction::ForwardFailing { run_id, handle, failures: 3, error }]
                    if run_id == RUN && handle == COORD && error.contains("orca down")
            ),
            "{alert:?}"
        );
        now += 2 * MIN;
        fail(&mut f, now);
        assert!(tick(&mut f, &data, now + 4 * MIN - 1).is_empty());
        now += 4 * MIN;
        let (handle, keys, runs) = forward_of(&tick(&mut f, &data, now));
        assert!(
            f.take_changed()
                .is_some_and(|s| s.pending.contains_key("m1")),
            "pending event is durable before sending"
        );
        f.record(&handle, &keys, &runs, Ok(()), now);
        assert!(f.take_changed().is_some_and(|s| s.sent.contains_key("m1")));
        assert!(tick(&mut f, &data, now + MIN).is_empty());
    }

    #[test]
    fn restored_set_forwards_what_arrived_while_down() {
        let data = clan(
            CLAUDE_IDLE,
            vec![
                msg("seen", WORKER, "worker_done", NOW - 3 * 60 * MIN, "old"),
                msg(
                    "missed",
                    WORKER,
                    "merge_ready",
                    NOW - 2 * 60 * MIN,
                    "while down",
                ),
                msg(
                    "ancient",
                    WORKER,
                    "worker_done",
                    NOW - 7 * 60 * MIN,
                    "history",
                ),
            ],
        );
        let saved: BTreeMap<String, i64> = [("seen".to_string(), NOW - 3 * 60 * MIN)].into();
        let mut f = Forwarder::restored(saved);
        let (_, keys, _) = forward_of(&tick(&mut f, &data, NOW));
        assert_eq!(keys, vec!["missed"]);

        // A fresh forwarder without a saved set replays only the startup window.
        assert!(tick(&mut Forwarder::new(), &data, NOW).is_empty());
    }

    #[test]
    fn forwarded_set_round_trips_and_prunes_old_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(FORWARDED_FILE);
        assert_eq!(load_forwarded(&path), None);
        let sent: BTreeMap<String, i64> = [
            ("m1".to_string(), NOW - MIN),
            ("gone".to_string(), NOW - 7 * 60 * MIN),
        ]
        .into();
        save_forwarded(
            &path,
            &ForwardedState {
                sent: sent.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(load_forwarded(&path).unwrap().sent, sent.clone());

        // A key no longer visible and older than the event window is dropped.
        let mut f = Forwarder::restored(sent);
        tick(&mut f, &clan(CLAUDE_IDLE, vec![]), NOW);
        let kept = f.take_changed().expect("pruned");
        assert_eq!(kept.sent.keys().collect::<Vec<_>>(), vec!["m1"]);

        fs::write(&path, "not json").unwrap();
        assert_eq!(load_forwarded(&path), None);
    }
}
