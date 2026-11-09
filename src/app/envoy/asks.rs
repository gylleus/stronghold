//! Open Envoy asks: the app's check whether the user already replied in an ask's thread, and
//! the Envoy's tools that list asks, read their threads and close them.

use super::*;
use crate::agent_reports::envoy::asks::{canonical_thread, is_open_ask, no_roots};
use crate::agent_reports::{ExpiryReason, Report, Store};
use crate::attention::{AttentionQueue, Entry};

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
    /// The item whose thread is being read.
    reading: Option<String>,
    next_ms: i64,
    /// `(conversation, reply ts) -> root ts` (µs) the reads found.
    roots: HashMap<(String, i64), i64>,
    /// Reads waiting to be applied to the store.
    pub(super) done: Vec<ThreadRead>,
}

pub(super) struct ThreadRead {
    pub item: String,
    pub conversation: String,
    pub ts: String,
    pub result: Result<Vec<InboundEvent>, String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Replied,
    /// The ask is keyed on a reply; its thread starts at this root ts (µs).
    Root(i64),
    Open,
}

pub(super) fn open_asks(entries: &[Entry]) -> impl Iterator<Item = &Report> {
    entries
        .iter()
        .filter_map(|e| e.report.as_ref())
        .filter(|r| is_open_ask(r))
}

/// What a read of an ask's thread at `key_ts` shows: the user's reply after `since_ms`, the
/// thread's root when `key_ts` is a reply, or neither.
fn judge(
    key_ts: &str,
    since_ms: i64,
    user: &str,
    thread: &[InboundEvent],
    drafts: &[Draft],
) -> Verdict {
    let key = timestamp_us(key_ts);
    if let Some(root) = thread
        .iter()
        .find(|e| timestamp_us(&e.ts) == key)
        .and_then(|e| timestamp_us(e.thread_ts.as_deref()?))
        .filter(|root| Some(*root) != key)
    {
        return Verdict::Root(root);
    }
    let replied = thread.iter().any(|e| {
        !user.is_empty()
            && e.user.eq_ignore_ascii_case(user)
            && timestamp_us(&e.ts).is_some_and(|ts| ts > since_ms.saturating_mul(1_000))
            && users_own(e, drafts)
    });
    if replied {
        Verdict::Replied
    } else {
        Verdict::Open
    }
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
        let threads: HashMap<&str, &str> = open_asks(entries)
            .filter_map(|r| {
                let item = r.envoy.as_ref()?;
                item.answer.is_none().then_some(())?;
                Some((r.id.as_str(), item.thread.as_deref()?))
            })
            .collect();
        let checks = &mut self.replies;
        checks
            .read_ms
            .retain(|id, _| threads.contains_key(id.as_str()));
        checks
            .due
            .retain(|key| threads.values().any(|t| *t == key.as_str()));
        if self.handle.is_none()
            || self.user_id().is_empty()
            || self.replies.reading.is_some()
            || now < self.replies.next_ms
        {
            return;
        }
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
        let Some((conversation, ts)) = thread.split_once(':') else {
            return;
        };
        let work = Work::AskThread {
            item: id.to_owned(),
            conversation: conversation.to_owned(),
            ts: ts.to_owned(),
        };
        let (id, thread) = (id.to_owned(), thread.to_owned());
        if self.worker().and_then(|w| w.submit(work)).is_err() {
            return;
        }
        self.replies.due.remove(&thread);
        self.replies.read_ms.insert(id.clone(), now);
        self.replies.reading = Some(id);
        self.replies.next_ms = now + READ_SPACING_MS;
    }

    /// Every open ask's thread was read once this run, so a recheck starts from current asks.
    pub(super) fn first_reads_done(&self, entries: &[Entry]) -> bool {
        self.handle.is_none()
            || self.user_id().is_empty()
            || (self.replies.reading.is_none()
                && self.replies.done.is_empty()
                && open_asks(entries).all(|r| {
                    r.envoy.as_ref().is_none_or(|i| {
                        i.thread.is_none()
                            || i.answer.is_some()
                            || self.replies.read_ms.contains_key(&r.id)
                    })
                }))
    }

    pub(super) fn thread_read(&mut self, read: ThreadRead) {
        self.replies.reading.take_if(|id| *id == read.item);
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
        let mut replied = Vec::new();
        let mut rekey = false;
        for read in std::mem::take(&mut self.replies.done) {
            let thread = match read.result {
                Ok(thread) => thread,
                Err(error) => {
                    log::warn!("envoy: reading ask {}'s thread: {error}", read.item);
                    continue;
                }
            };
            let key = format!("{}:{}", read.conversation, read.ts);
            let Some(report) = store.reports.iter().find(|r| {
                r.id == read.item
                    && is_open_ask(r)
                    && r.envoy
                        .as_ref()
                        .is_some_and(|i| i.answer.is_none() && i.thread.as_deref() == Some(&key))
            }) else {
                continue;
            };
            let meta = store.asks.meta(report);
            let since = report.at_ms.max(meta.restored_ms.unwrap_or(i64::MIN));
            match judge(&read.ts, since, self.user_id(), &thread, self.drafts()) {
                Verdict::Replied => replied.push(read.item),
                Verdict::Root(root) => {
                    if let Some(ts) = timestamp_us(&read.ts) {
                        self.replies
                            .roots
                            .insert((read.conversation.clone(), ts), root);
                    }
                    self.replies.due.insert(format!(
                        "{}:{}.{:06}",
                        read.conversation,
                        root / 1_000_000,
                        root % 1_000_000
                    ));
                    rekey = true;
                }
                Verdict::Open => {}
            }
        }
        let mut alerts = Vec::new();
        let mut changed = false;
        if rekey {
            let roots = &self.replies.roots;
            let roots = |conversation: &str, ts: i64| -> Option<i64> {
                roots.get(&(conversation.to_owned(), ts)).copied()
            };
            if let Some(retired) = store.sweep(now, 0, &roots, &[])? {
                alerts.extend(retired);
                changed = true;
            }
        }
        for id in replied {
            match store.expire(&id, ExpiryReason::KarlReplied, None, now) {
                Ok(alert) => {
                    alerts.extend(alert);
                    changed = true;
                }
                // Folded into another ask by the re-key above.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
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
        let include_expired = match args.get("include_expired") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(include)) => *include,
            Some(_) => return Err("include_expired must be a boolean".into()),
        };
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
                    .map(|e| {
                        let item = e.report.envoy.as_ref();
                        crate::control::view::ExpiredAskView {
                            item_id: e.report.id.clone(),
                            revision: e.revision().to_owned(),
                            summary: e.report.summary.clone(),
                            key: item.map(|i| i.key.clone()).unwrap_or_default(),
                            thread: item.and_then(|i| i.thread.clone()),
                            reason: e.reason,
                            note: e.note.clone(),
                            expired_at_ms: e.expired_at_ms,
                            created_ms: e.meta.created_ms,
                            last_activity_ms: e.meta.last_activity_ms,
                            restorable: !e.absorbed,
                        }
                    })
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
            let key = canonical_thread(thread, &no_roots)
                .filter(|k| {
                    k.split_once(':').is_some_and(|(conversation, _)| {
                        crate::envoy::slack::validate_conversation(conversation).is_ok()
                    })
                })
                .ok_or("thread must be <conversation>:<ts>")?;
            let mut asks = attention
                .ordered_entries()
                .iter()
                .filter_map(|e| e.report.as_ref())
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
