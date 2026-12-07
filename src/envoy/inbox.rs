//! Inbox and source checkpoints commit together so a restart cannot skip unsaved events.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::channel::InboundEvent;

pub const MAX_EVENTS: usize = 2_000;
pub const INBOX_FILE: &str = "envoy-inbox.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub inode: u64,
    pub offset: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inbox {
    events: Vec<InboundEvent>,
    floor_us: i64,
    // Thread reply capture can revisit messages below the display-history floor.
    deleted: BTreeSet<String>,
    /// App-owned resolution overlay; ingestion checkpoints remain worker-owned.
    #[serde(skip)]
    resolved: BTreeSet<String>,
    forwarded: BTreeSet<String>,
    /// Ingestion never backfills messages from before the first activation.
    pub first_enabled_ms: Option<i64>,
    pub subscription_errors: BTreeMap<String, String>,
    pub cursors: BTreeMap<String, Cursor>,
    pub poll_watermarks: BTreeMap<String, i64>,
    pub ingested_ms: BTreeMap<String, i64>,
    pub user_threads: BTreeSet<String>,
    pub user_groups: BTreeSet<String>,
    pub recovery_needed_through: BTreeMap<String, i64>,
    pub backfills: BTreeMap<String, super::slack::backfill::Backfill>,
    pub searches: BTreeMap<String, super::slack::backfill::SearchProgress>,
    pub thread_watches: BTreeMap<String, super::slack::threads::WatchState>,
    pub pending_replies: Vec<super::slack::threads::MatchedReply>,
    /// Pinned messages already seen (`conversation:ts`); `None` until the first pin poll.
    pub pins_seen: Option<BTreeSet<String>>,
    /// Head branches of PRs events named (`repo#N` → branch; empty when there is no such PR).
    pub pr_heads: BTreeMap<String, String>,
    /// Boxed so `Inbox` stays small; it moves by value.
    pub gmail: Box<super::gmail::GmailState>,
}

pub fn timestamp_us(ts: &str) -> Option<i64> {
    let (seconds, fraction) = ts.split_once('.').unwrap_or((ts, "0"));
    if fraction.len() > 6 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if seconds.is_empty() || !seconds.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: i64 = seconds.parse().ok()?;
    let fraction: i64 = format!("{fraction:0<6}").parse().ok()?;
    seconds.checked_mul(1_000_000)?.checked_add(fraction)
}

impl Inbox {
    pub fn insert(&mut self, event: InboundEvent) -> bool {
        let Some(ts) = timestamp_us(&event.ts) else {
            return false;
        };
        if self.deleted.contains(&event.id())
            || ts <= self.floor_us
            || self
                .events
                .iter()
                .any(|e| e.conversation == event.conversation && e.ts == event.ts)
        {
            return false;
        }
        self.ingested_ms
            .insert(event.id(), crate::control::server::now_ms());
        self.events.push(event);
        self.events
            .sort_by_key(|e| timestamp_us(&e.ts).unwrap_or_default());
        if self.events.len() > MAX_EVENTS {
            let removed = self.events.remove(0);
            self.forwarded.remove(&removed.id());
            self.ingested_ms.remove(&removed.id());
            self.floor_us = timestamp_us(&removed.ts).unwrap_or(self.floor_us);
        }
        true
    }

    pub fn is_deleted(&self, id: &str) -> bool {
        self.deleted.contains(id)
    }

    pub fn delete(&mut self, ids: &[String]) {
        self.deleted.extend(ids.iter().cloned());
        self.events.retain(|e| !self.deleted.contains(&e.id()));
        self.forwarded.retain(|id| !self.deleted.contains(id));
        self.resolved.retain(|id| !self.deleted.contains(id));
        self.ingested_ms.retain(|id, _| !self.deleted.contains(id));
        self.pending_replies
            .retain(|r| !self.deleted.contains(&r.event.id()));
    }

    pub fn unforwarded(&self) -> Vec<InboundEvent> {
        self.open_events()
            .filter(|e| !self.forwarded.contains(&e.id()))
            .cloned()
            .collect()
    }

    pub fn mark_forwarded(&mut self, ids: &[String]) {
        for id in ids {
            if self.get(id).is_some() {
                self.forwarded.insert(id.clone());
            }
        }
    }

    /// Delivery acknowledgement, independent of whether the event has been resolved.
    pub fn is_forwarded(&self, id: &str) -> bool {
        self.forwarded.contains(id)
    }

    pub fn resolve(&mut self, ids: impl IntoIterator<Item = String>) {
        self.resolved.extend(ids);
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.get(id).is_some() && !self.resolved.contains(id)
    }

    pub fn open_events(&self) -> impl DoubleEndedIterator<Item = &InboundEvent> {
        self.events
            .iter()
            .filter(|e| !self.resolved.contains(&e.id()))
    }

    pub fn events(&self) -> &[InboundEvent] {
        &self.events
    }

    pub fn get(&self, id: &str) -> Option<&InboundEvent> {
        self.events.iter().find(|e| e.id() == id)
    }

    pub fn since(&self, since: Option<&str>, limit: usize) -> Vec<InboundEvent> {
        let floor = since.and_then(timestamp_us).unwrap_or_default();
        let events: Vec<_> = self
            .open_events()
            .filter(|e| timestamp_us(&e.ts).unwrap_or_default() > floor)
            .collect();
        let limit = limit.min(MAX_EVENTS);
        let start = if since.is_none() {
            events.len().saturating_sub(limit)
        } else {
            0
        };
        events
            .into_iter()
            .skip(start)
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn thread(&self, event: &InboundEvent) -> Vec<InboundEvent> {
        self.thread_at(
            &event.conversation,
            event.thread_ts.as_deref().unwrap_or(&event.ts),
        )
    }

    /// The retained events of thread `root` in `conversation`.
    pub fn thread_at(&self, conversation: &str, root: &str) -> Vec<InboundEvent> {
        self.events
            .iter()
            .filter(|e| {
                e.conversation == conversation
                    && (e.ts == root || e.thread_ts.as_deref() == Some(root))
            })
            .cloned()
            .collect()
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        load(path)
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        save(path, self)
    }
}

pub(crate) fn load<T: serde::de::DeserializeOwned + Default>(path: &Path) -> io::Result<T> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}

pub(crate) fn save(path: &Path, value: &impl Serialize) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut out = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    serde_json::to_writer(&mut out, value).map_err(io::Error::other)?;
    out.flush()?;
    out.sync_all()?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envoy::channel::EventKind;

    pub fn event(ts: &str) -> InboundEvent {
        InboundEvent {
            channel_kind: "slack".into(),
            conversation: "C123".into(),
            ts: ts.into(),
            thread_ts: None,
            user: "U123".into(),
            user_name: "Avery".into(),
            text: "Hello".into(),
            kind: EventKind::AgentComms,
            permalink: None,
            email: None,
        }
    }

    #[test]
    fn inbox_files_without_mail_fields_still_load() {
        let old = r#"{"events":[{"channel_kind":"slack","conversation":"C1","ts":"1.000001",
            "thread_ts":null,"user":"U1","user_name":"a","text":"hi","kind":"dm","permalink":null}],
            "first_enabled_ms":5}"#;
        let inbox: Inbox = serde_json::from_str(old).unwrap();
        assert_eq!(inbox.events()[0].email, None);
        assert_eq!(inbox.gmail, Default::default());
        assert!(!serde_json::to_string(&inbox).unwrap().contains("\"email\""));
    }

    #[test]
    fn rework_deletion_discards_ingest_timestamp() {
        let mut inbox = Inbox::default();
        let event = event("1.000001");
        inbox.insert(event.clone());
        assert!(inbox.ingested_ms.contains_key(&event.id()));
        inbox.delete(&[event.id()]);
        assert!(!inbox.ingested_ms.contains_key(&event.id()));
    }

    #[test]
    fn deleted_events_keep_only_tombstones_and_never_reingest_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(INBOX_FILE);
        let mut inbox = Inbox::default();
        let event = event("10.000001");
        inbox.insert(event.clone());
        inbox.mark_forwarded(&[event.id()]);
        inbox
            .pending_replies
            .push(super::super::slack::threads::MatchedReply {
                request_id: "request".into(),
                event: event.clone(),
            });
        inbox.delete(&[event.id()]);
        inbox.save(&path).unwrap();
        let mut loaded = Inbox::load(&path).unwrap();
        assert!(loaded.events().is_empty());
        assert!(loaded.pending_replies.is_empty());
        assert!(!loaded.insert(event.clone()));
        assert!(loaded.forwarded.is_empty());
        assert!(loaded.is_deleted(&event.id()));
    }

    #[test]
    fn bounded_deduplication_survives_restart_and_eviction() {
        let mut inbox = Inbox::default();
        for n in 1..=MAX_EVENTS + 1 {
            assert!(inbox.insert(event(&format!("{n}.000001"))));
        }
        assert_eq!(inbox.events().len(), MAX_EVENTS);
        assert!(!inbox.insert(event("1.000001")));
        assert!(!inbox.insert(event("2.000001")));
        assert!(
            inbox.insert(event("2.000002")),
            "late messages inside retained window survive"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(INBOX_FILE);
        inbox.save(&path).unwrap();
        let mut loaded = Inbox::load(&path).unwrap();
        assert!(!loaded.insert(event("1.000001")));
        assert_eq!(loaded.since(Some("1999"), 1).len(), 1);
        assert_eq!(
            loaded.since(None, 1)[0].ts,
            format!("{}.000001", MAX_EVENTS + 1)
        );
    }
}
