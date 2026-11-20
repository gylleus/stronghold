//! Open Envoy asks: the app's check whether the user already replied in an ask's thread, and
//! the Envoy's tools that list asks, read their threads and close them.

use super::*;
use crate::agent_reports::envoy::asks::{canonical_thread, is_open_ask, no_roots};
use crate::agent_reports::{ExpiryReason, Report, Store};
use crate::attention::{AttentionQueue, Entry};
use crate::envoy::settings::Source;
use crate::envoy::worker::ThreadRead;

/// An open ask's thread is read at most this often without new activity in it.
const READ_EVERY_MS: i64 = 30 * 60_000;
/// Thread reads are this far apart at least, across all asks.
const READ_SPACING_MS: i64 = 2_000;
const MAX_NOTE_CHARS: usize = 300;

#[derive(Default)]
pub(super) struct ReplyChecks {
    /// When each open ask's thread was last read, by item id.
    read_ms: HashMap<String, i64>,
    /// Canonical thread keys with activity since their asks were last read.
    pub(super) due: HashSet<String>,
    /// A thread read is running.
    reading: bool,
    next_ms: i64,
    /// A Slack poll arrived since start, so the user's id is as resolved as it gets.
    pub(super) polled: bool,
    /// Reads waiting to be applied to the store.
    pub(super) done: Vec<ThreadRead>,
}

pub(super) fn open_asks(entries: &[Entry]) -> impl Iterator<Item = &Report> {
    entries
        .iter()
        .filter_map(|e| e.report.as_ref())
        .filter(|r| is_open_ask(r))
}

/// An open ask's thread, unless its answer waits for delivery.
fn ask_thread(report: &Report) -> Option<&str> {
    let item = report.envoy.as_ref().filter(|i| i.answer.is_none())?;
    item.thread.as_deref()
}

/// Whether `thread` holds the user's own reply after `since_ms`.
fn replied(since_ms: i64, user: &str, thread: &[InboundEvent], drafts: &[Draft]) -> bool {
    !user.is_empty()
        && thread.iter().any(|e| {
            e.user.eq_ignore_ascii_case(user)
                && timestamp_us(&e.ts).is_some_and(|ts| ts > since_ms.saturating_mul(1_000))
                && users_own(e, drafts)
        })
}

/// A message under the user's id is their own reply when it is a draft they sent, or no agent
/// signed it: automatic replies and agents posting as the user carry the AI-agent signature,
/// which a cut text may have lost.
fn users_own(message: &InboundEvent, drafts: &[Draft]) -> bool {
    let ts = timestamp_us(&message.ts);
    let sent = drafts.iter().find(|d| {
        d.receipt
            .as_ref()
            .is_some_and(|r| r.conversation == message.conversation && timestamp_us(&r.ts) == ts)
    });
    match sent {
        Some(draft) => !draft.automatic,
        None => {
            let plain = |text: &str| text.replace('’', "'").to_lowercase();
            let signature = plain(&format!("{}'s AI agent", crate::user::name()));
            !message.text.ends_with(crate::envoy::slack::flatten::CUT)
                && !plain(&message.text).contains(&signature)
        }
    }
}

impl AppEnvoy {
    /// Starts the next due read of an open ask's thread: never read this run, read over
    /// [`READ_EVERY_MS`] ago, or active since; one at a time, [`READ_SPACING_MS`] apart.
    pub(super) fn read_ask_threads(&mut self, entries: &[Entry], now: i64) {
        if self.handle.is_none()
            || self.user_id().is_empty()
            || self.replies.reading
            || now < self.replies.next_ms
        {
            return;
        }
        // Nothing due or a failed submit waits like a read, sparing a rescan every frame.
        self.replies.next_ms = now + READ_SPACING_MS;
        let threads: HashMap<&str, &str> = open_asks(entries)
            .filter_map(|r| Some((r.id.as_str(), ask_thread(r)?)))
            .collect();
        let checks = &mut self.replies;
        checks
            .read_ms
            .retain(|id, _| threads.contains_key(id.as_str()));
        checks
            .due
            .retain(|key| threads.values().any(|t| *t == key.as_str()));
        let checks = &self.replies;
        let Some((id, thread)) = threads
            .iter()
            .filter_map(|(id, thread)| {
                let active = checks.due.contains(*thread);
                let read = checks.read_ms.get(*id).copied();
                (active || read.is_none_or(|at| now - at >= READ_EVERY_MS))
                    .then_some(((!active, read.unwrap_or(i64::MIN)), (*id, *thread)))
            })
            .min()
            .map(|(_, ask)| ask)
        else {
            return;
        };
        let (item, thread) = (id.to_owned(), thread.to_owned());
        let work = Work::AskThread {
            item: item.clone(),
            thread: thread.clone(),
        };
        if self.worker().and_then(|w| w.submit(work)).is_err() {
            return;
        }
        self.replies.due.remove(&thread);
        self.replies.read_ms.insert(item, now);
        self.replies.reading = true;
    }

    /// Every open threaded ask was read once this run, or no read can run: no session, or no
    /// user id once Slack was polled.
    pub(super) fn first_reads_done(&self, entries: &[Entry]) -> bool {
        self.handle.is_none()
            || (self.user_id().is_empty() && self.replies.polled)
            || (!self.user_id().is_empty()
                && !self.replies.reading
                && self.replies.done.is_empty()
                && open_asks(entries)
                    .filter(|r| ask_thread(r).is_some())
                    .all(|r| self.replies.read_ms.contains_key(&r.id)))
    }

    pub(super) fn thread_read(&mut self, read: ThreadRead) {
        self.replies.reading = false;
        self.replies.done.push(read);
    }

    /// Applies finished thread reads: re-keys asks keyed on a reply to their root and expires
    /// asks the user replied to. `Some` with the alerts to retire when the store changed.
    pub(super) fn apply_thread_reads(
        &mut self,
        attention: &mut AttentionQueue,
        now: i64,
    ) -> std::io::Result<Option<Vec<u64>>> {
        if self.replies.done.is_empty() {
            return Ok(None);
        }
        let mut store = Store::open(&self.answers.path)?;
        let mut expired = Vec::new();
        // `(conversation, reply ts) -> root ts`, in µs.
        let mut roots = HashMap::new();
        for read in std::mem::take(&mut self.replies.done) {
            let (root, thread) = match read.result {
                Ok(read) => read,
                Err(error) => {
                    log::warn!("envoy: reading ask {}'s thread: {error}", read.item);
                    continue;
                }
            };
            let Some(report) = store.reports.iter().find(|r| {
                r.id == read.item && is_open_ask(r) && ask_thread(r) == Some(read.thread.as_str())
            }) else {
                continue;
            };
            let (conversation, ts) = read.thread.split_once(':').expect("thread key");
            match (timestamp_us(ts), timestamp_us(&root)) {
                // Keyed on a reply: move to the root, which is read next.
                (Some(ts), Some(root)) if ts != root => {
                    roots.insert((conversation.to_owned(), ts), root);
                    self.replies
                        .due
                        .extend(canonical_thread(&read.thread, &|_, _| Some(root)));
                }
                _ => {
                    let meta = store.asks.meta(report);
                    let since = report.at_ms.max(meta.restored_ms.unwrap_or(i64::MIN));
                    let user = if Source::of_conversation(conversation) == Source::Gmail {
                        &self.inbox.gmail.address
                    } else {
                        self.user_id()
                    };
                    if replied(since, user, &thread, self.drafts()) {
                        expired.push(read.item);
                    }
                }
            }
        }
        let mut alerts = Vec::new();
        let mut changed = false;
        if !roots.is_empty() {
            let roots = |conversation: &str, ts: i64| -> Option<i64> {
                roots.get(&(conversation.to_owned(), ts)).copied()
            };
            if let Some(retired) = store.sweep(now, 0, &roots, &[])? {
                alerts.extend(retired);
                changed = true;
            }
        }
        for id in expired {
            match store.expire(&id, ExpiryReason::KarlReplied, None, now) {
                Ok(alert) => {
                    alerts.extend(alert);
                    changed = true;
                }
                // Folded into another ask by the re-key above.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => log::warn!("envoy: expiring ask {id}: {e}"),
            }
        }
        if !changed {
            return Ok(None);
        }
        attention.set_store(store);
        Ok(Some(alerts))
    }

    /// `envoy_asks`: open asks oldest first and, when asked, the expired ones still kept.
    pub(super) fn list_asks(&self, args: &Value, now: i64) -> Result<Value, String> {
        let include_expired = crate::control::protocol::Params::new(args)
            .bool("include_expired")
            .map_err(|e| e.to_string())?
            .unwrap_or(false);
        let store = Store::open(&self.answers.path).map_err(|e| e.to_string())?;
        let mut asks: Vec<_> = store.open_asks().collect();
        asks.sort_by_key(|(_, meta)| meta.created_ms);
        let asks: Vec<_> = asks
            .into_iter()
            .map(|(report, meta)| {
                let item = report.envoy.as_ref().expect("open ask");
                json!({
                    "item_id": report.id, "revision": item.revision, "question": report.summary,
                    "context": item.context, "key": item.key, "thread": item.thread,
                    "url": report.url, "created_ms": meta.created_ms,
                    "last_activity_ms": meta.last_activity_ms, "deadline_ms": meta.deadline_ms,
                    "age": meta.describe(now), "answer_queued": item.answer.is_some(),
                })
            })
            .collect();
        let mut out = json!({ "asks": asks });
        if include_expired {
            out["expired"] = json!(
                store
                    .asks
                    .expired
                    .iter()
                    .filter(|e| e.kept(now))
                    .map(crate::control::view::ExpiredAskView::from)
                    .collect::<Vec<_>>()
            );
        }
        Ok(out)
    }

    /// `envoy_close_ask`: expires an open ask, restorable from the Reports panel. Returns the
    /// result and the alert to retire.
    pub(super) fn close_ask(
        &self,
        args: &Value,
        attention: &mut AttentionQueue,
        now: i64,
    ) -> Result<(Value, Option<u64>), String> {
        let id = required(args, "item_id")?;
        let reason = match required(args, "reason")? {
            "answered" => ExpiryReason::Answered,
            "moot" => ExpiryReason::Moot,
            "superseded" => ExpiryReason::Superseded,
            _ => return Err("reason must be answered, moot or superseded".into()),
        };
        let note = optional(args, "note")?
            .map(str::trim)
            .filter(|n| !n.is_empty());
        if note.is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS) {
            return Err(format!("note must be at most {MAX_NOTE_CHARS} characters"));
        }
        let mut store = Store::open(&self.answers.path).map_err(|e| e.to_string())?;
        // A newer question can take over the id between listing and closing.
        if let Some(revision) = optional(args, "revision")?
            && store
                .reports
                .iter()
                .any(|r| r.id == id && r.envoy.as_ref().is_some_and(|i| i.revision != revision))
        {
            return Err("The ask changed since you listed it; read envoy_asks again".into());
        }
        let alert = store
            .expire(id, reason, note.map(str::to_owned), now)
            .map_err(|e| e.to_string())?;
        attention.set_store(store);
        Ok((json!({"closed": id, "reason": reason.name()}), alert))
    }

    /// `envoy_thread`: the worker reads an open or expired ask's thread and answers `reply`.
    pub(super) fn envoy_thread(&self, args: &Value, attention: &AttentionQueue, reply: Reply) {
        let thread = required(args, "thread").and_then(|thread| {
            let key =
                canonical_thread(thread, &no_roots).ok_or("thread must be <conversation>:<ts>")?;
            let mut asks = open_asks(attention.ordered_entries())
                .chain(attention.expired().iter().map(|e| &e.report));
            if !asks.any(|r| r.envoy.as_ref().and_then(|i| i.thread.as_deref()) == Some(&key)) {
                return Err("Not an ask's thread: pass a thread from envoy_asks".into());
            }
            Ok(key)
        });
        let key = match thread {
            Ok(key) => key,
            Err(error) => return reply.send(Err(ControlError::invalid_params(error))),
        };
        let (conversation, ts) = key.split_once(':').expect("canonical thread");
        let note = self
            .notes
            .as_ref()
            .and_then(|n| n.for_thread(conversation, ts))
            .cloned();
        match self.worker() {
            Ok(worker) => {
                let _ = worker.submit(Work::ThreadAt {
                    conversation: conversation.to_owned(),
                    ts: ts.to_owned(),
                    note,
                    reply,
                });
            }
            Err(error) => reply.send(Err(ControlError::new(ErrorCode::Unavailable, error))),
        }
    }
}

impl StrongholdApp {
    /// Reads open asks' threads as they come due and applies the finished reads.
    pub(super) fn poll_ask_threads(&mut self) {
        let now = now_ms();
        self.envoy_core
            .read_ask_threads(self.attention.ordered_entries(), now);
        match self.envoy_core.apply_thread_reads(&mut self.attention, now) {
            Ok(Some(retired)) => {
                self.notifications.retire(&retired);
                self.overlays_changed = true;
            }
            Ok(None) => {}
            Err(error) => log::warn!("Envoy ask replies: {error}"),
        }
    }

    /// `envoy_asks` and `envoy_close_ask`.
    pub(super) fn envoy_ask_tool(&mut self, command: &EnvoyCommand) -> Result<Value, String> {
        if command.method == "envoy_asks" {
            return self.envoy_core.list_asks(&command.args, now_ms());
        }
        let (value, alert) =
            self.envoy_core
                .close_ask(&command.args, &mut self.attention, now_ms())?;
        self.notifications.retire(alert.as_slice());
        self.overlays_changed = true;
        Ok(value)
    }
}

#[cfg(test)]
mod tests;
