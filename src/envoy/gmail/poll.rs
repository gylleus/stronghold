//! The Gmail poller: history since the cursor, then each new message fetched, filtered and turned
//! into an event. It writes into the inbox it is lent, so events and the cursor save together.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use super::noise::{self, NoiseConfig, Verdict};
use super::parse::{self, ParsedMessage};
use super::{
    FilteredMail, GmailConfig, GmailError, GmailHealth, GmailIo, conversation, is_id, link,
    thread_of, ts,
};
use crate::envoy::channel::{EmailMeta, EventKind, InboundEvent};
use crate::envoy::inbox::Inbox;

/// Messages fetched per poll, at most two GETs each; the rest wait in `pending`.
const FETCH_PER_POLL: usize = 10;
const MAX_FILTERED: usize = 500;
const FILTERED_KEEP_MS: i64 = 7 * 86_400_000;
const RESYNC_OVERLAP_SECS: i64 = 600;
/// The next poll comes sooner while mail is pending, later after a rate limit.
const PENDING_DELAY_MS: i64 = 5_000;
const RATE_LIMIT_DELAY_MS: i64 = 300_000;
/// Failed reads of one message, while history reads work, before it is given up.
const MAX_MESSAGE_FAILURES: u32 = 5;

pub struct GmailSource<G: GmailIo> {
    io: G,
    config: Option<GmailConfig>,
    health: GmailHealth,
    /// The last poll's problems, repeated until the next poll so they don't flicker.
    notices: Vec<String>,
    next_poll_ms: i64,
    /// The profile is read again after each configure, in case the account changed.
    profile_checked: bool,
    /// Thread id to its first message's ts.
    roots: HashMap<String, String>,
    failures: HashMap<String, u32>,
    /// Events saved but not yet taken.
    unsent: Vec<InboundEvent>,
}

#[derive(Default)]
struct Counts {
    fetched: usize,
    new: usize,
    filtered: usize,
    own: usize,
    skipped: usize,
}

impl<G: GmailIo> GmailSource<G> {
    pub fn new(io: G) -> Self {
        Self {
            io,
            config: None,
            health: GmailHealth::Off,
            notices: Vec::new(),
            next_poll_ms: 0,
            profile_checked: false,
            roots: HashMap::new(),
            failures: HashMap::new(),
            unsent: Vec::new(),
        }
    }

    /// `None` turns Gmail off.
    pub fn configure(&mut self, config: Option<GmailConfig>) {
        self.next_poll_ms = 0;
        self.profile_checked = false;
        if config.is_none() {
            self.health = GmailHealth::Off;
            self.notices.clear();
        }
        self.config = config;
    }

    pub fn health(&self) -> GmailHealth {
        self.health
    }

    pub fn notices(&self) -> &[String] {
        &self.notices
    }

    /// Events saved since the last call.
    pub fn take_events(&mut self) -> Vec<InboundEvent> {
        std::mem::take(&mut self.unsent)
    }

    /// Polls when due. Failures become health and notices, never an error, so they can't stop
    /// another source.
    pub fn poll(&mut self, inbox: &mut Inbox, path: &Path, now_ms: i64) {
        let Some(config) = self.config.clone() else {
            return;
        };
        if now_ms < self.next_poll_ms {
            return;
        }
        let old = inbox.clone();
        let queued = self.unsent.len();
        let mut counts = Counts::default();
        let result = self.sync(inbox, &config, now_ms, &mut counts);
        let previous = self.health;
        self.notices.clear();
        self.health = match &result {
            Ok(()) => GmailHealth::Ok,
            Err(e) => health(e),
        };
        if let Err(e) = &result {
            if self.health != previous {
                log::warn!("envoy: {}", describe(e));
            }
            self.notices.push(describe(e));
        }
        if *inbox != old
            && let Err(e) = inbox.save(path)
        {
            let notice = format!("Gmail: Cannot save Envoy inbox: {}", e.kind());
            log::warn!("envoy: {notice}");
            *inbox = old;
            self.unsent.truncate(queued);
            self.health = GmailHealth::Error;
            self.notices = vec![notice];
        } else if counts.fetched > 0 {
            log::info!(
                "envoy: gmail poll: {} new, {} filtered, {} own, {} skipped, {} pending",
                counts.new,
                counts.filtered,
                counts.own,
                counts.skipped,
                inbox.gmail.pending.len()
            );
        }
        let mut delay = config.poll_secs.clamp(30, 3_600) as i64 * 1000;
        if result.is_ok() && !inbox.gmail.pending.is_empty() {
            delay = PENDING_DELAY_MS;
        }
        if matches!(result, Err(GmailError::RateLimited)) {
            delay = delay.max(RATE_LIMIT_DELAY_MS);
        }
        self.next_poll_ms = now_ms + delay;
    }

    fn sync(
        &mut self,
        inbox: &mut Inbox,
        config: &GmailConfig,
        now_ms: i64,
        counts: &mut Counts,
    ) -> Result<(), GmailError> {
        if inbox.gmail.history_id.is_none() || !self.profile_checked {
            let (address, history_id) = self.profile()?;
            self.profile_checked = true;
            let state = &mut inbox.gmail;
            if state.history_id.is_some() && state.address != address {
                log::info!("envoy: gmail account changed; starting over");
                **state = Default::default();
                self.roots.clear();
            }
            if let Some(aliases) = self.aliases() {
                state.aliases = aliases;
            }
            if state.history_id.is_none() {
                // First enable: start from now and backfill nothing.
                state.address = address;
                state.history_id = Some(history_id);
                state.enabled_ms.get_or_insert(now_ms);
                state.synced_ms = Some(now_ms);
                return Ok(());
            }
        }
        self.history(inbox, now_ms)?;
        let noise = NoiseConfig::new(
            &inbox.gmail.own(),
            config.allow.clone(),
            config.mute.clone(),
        );
        while counts.fetched < FETCH_PER_POLL {
            let Some(id) = inbox.gmail.pending.first().cloned() else {
                break;
            };
            counts.fetched += 1;
            match self.ingest(inbox, &id, &noise, counts) {
                // Deleted since it arrived.
                Ok(()) | Err(GmailError::NotFound) => {}
                Err(GmailError::Other(e)) => {
                    let failures = self.failures.entry(id.clone()).or_default();
                    *failures += 1;
                    // History just answered, so only this message keeps failing.
                    if *failures < MAX_MESSAGE_FAILURES {
                        return Err(GmailError::Other(e));
                    }
                    log::warn!("envoy: gmail message {id} given up after {failures} failed reads");
                }
                Err(e) => return Err(e),
            }
            self.failures.remove(&id);
            inbox.gmail.pending.remove(0);
        }
        let filtered = &mut inbox.gmail.filtered;
        filtered.retain(|f| now_ms - f.at_ms < FILTERED_KEEP_MS);
        let excess = filtered.len().saturating_sub(MAX_FILTERED);
        filtered.drain(..excess);
        Ok(())
    }

    fn profile(&mut self) -> Result<(String, u64), GmailError> {
        let v = self.io.get("users/me/profile", &[])?;
        let address = v["emailAddress"]
            .as_str()
            .filter(|a| a.contains('@'))
            .ok_or_else(|| GmailError::Other("profile without an address".into()))?;
        Ok((address.to_ascii_lowercase(), history_id(&v)?))
    }

    /// The user's send-as addresses; `None` when they can't be read.
    fn aliases(&mut self) -> Option<Vec<String>> {
        match self.io.get("users/me/settings/sendAs", &[]) {
            Ok(v) => Some(
                v["sendAs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a["sendAsEmail"].as_str())
                    .filter(|a| a.contains('@'))
                    .map(str::to_ascii_lowercase)
                    .collect(),
            ),
            Err(e) => {
                log::info!("envoy: could not read send-as addresses: {}", describe(&e));
                None
            }
        }
    }

    /// Queues the message ids added since the cursor; an expired cursor resyncs.
    fn history(&mut self, inbox: &mut Inbox, now_ms: i64) -> Result<(), GmailError> {
        let start = inbox.gmail.history_id.unwrap_or_default().to_string();
        let mut ids = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![
                ("startHistoryId", start.as_str()),
                ("historyTypes", "messageAdded"),
                ("maxResults", "500"),
            ];
            if let Some(token) = &page {
                query.push(("pageToken", token));
            }
            let v = match self.io.get("users/me/history", &query) {
                Err(GmailError::NotFound) => return self.resync(inbox, now_ms),
                result => result?,
            };
            let added = v["history"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|h| h["messagesAdded"].as_array().into_iter().flatten())
                .map(|added| &added["message"])
                .filter(|m| {
                    !m["labelIds"].as_array().is_some_and(|labels| {
                        labels
                            .iter()
                            .any(|l| matches!(l.as_str(), Some("SPAM" | "TRASH" | "DRAFT")))
                    })
                })
                .filter_map(|m| m["id"].as_str().filter(|id| is_id(id)));
            ids.extend(added.map(str::to_owned));
            match next_page(&v) {
                Some(token) => page = Some(token),
                None => {
                    queue(inbox, ids, history_id(&v)?, now_ms);
                    return Ok(());
                }
            }
        }
    }

    /// After the cursor expired: mail since the last complete read, with a fresh cursor taken
    /// first so nothing arriving meanwhile is missed.
    fn resync(&mut self, inbox: &mut Inbox, now_ms: i64) -> Result<(), GmailError> {
        let (_, latest) = self.profile()?;
        // Overlap the last read: mail seen twice is deduplicated, a gap is lost.
        let since = inbox.gmail.synced_ms.unwrap_or(now_ms) / 1000 - RESYNC_OVERLAP_SECS;
        let q = format!("{{in:inbox in:sent}} after:{since}");
        let mut ids = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![("q", q.as_str()), ("maxResults", "500")];
            if let Some(token) = &page {
                query.push(("pageToken", token));
            }
            let v = self.io.get("users/me/messages", &query)?;
            ids.extend(
                v["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m["id"].as_str().filter(|id| is_id(id)))
                    .map(str::to_owned),
            );
            match next_page(&v) {
                Some(token) => page = Some(token),
                None => break,
            }
        }
        log::info!(
            "envoy: gmail cursor expired; resynced {} message id(s)",
            ids.len()
        );
        // The listing is newest first.
        ids.reverse();
        queue(inbox, ids, latest, now_ms);
        Ok(())
    }

    fn ingest(
        &mut self,
        inbox: &mut Inbox,
        id: &str,
        noise: &NoiseConfig,
        counts: &mut Counts,
    ) -> Result<(), GmailError> {
        let v = self
            .io
            .get(&format!("users/me/messages/{id}"), &[("format", "full")])?;
        let m = match parse::message(&v) {
            Ok(m) => m,
            Err(e) => {
                log::warn!("envoy: gmail message {id} dropped: {e}");
                counts.skipped += 1;
                return Ok(());
            }
        };
        if inbox
            .gmail
            .enabled_ms
            .is_some_and(|start| m.internal_ms < start)
        {
            counts.skipped += 1;
            return Ok(());
        }
        match noise::classify(&m, noise) {
            Verdict::Skip if noise::is_own(&m, noise) => {
                // The user's own mail only marks the thread as theirs.
                let root = self.root(&m)?;
                inbox
                    .user_threads
                    .insert(format!("{}:{root}", conversation(&m.thread_id)));
                counts.own += 1;
            }
            Verdict::Skip => counts.skipped += 1,
            Verdict::Filter(reason) => {
                let shown = inbox
                    .get(&format!(
                        "{}:{}",
                        conversation(&m.thread_id),
                        ts(m.internal_ms)
                    ))
                    .is_some();
                let state = &mut inbox.gmail;
                if !shown && !state.filtered.iter().any(|f| f.message_id == m.id) {
                    state.filtered.push(FilteredMail {
                        message_id: m.id.clone(),
                        thread_id: m.thread_id.clone(),
                        from: m.from.address.clone(),
                        from_name: m.from.name.clone(),
                        subject: m.subject.clone(),
                        reason,
                        at_ms: m.internal_ms,
                    });
                }
                counts.filtered += 1;
            }
            Verdict::Show => {
                let root = self.root(&m)?;
                let event = event(&m, &root, &inbox.gmail.address);
                if inbox.insert(event.clone()) {
                    self.unsent.push(event);
                    counts.new += 1;
                }
            }
        }
        Ok(())
    }

    /// The ts of the thread's first message, read once per thread.
    fn root(&mut self, m: &ParsedMessage) -> Result<String, GmailError> {
        if let Some(root) = self.roots.get(&m.thread_id) {
            return Ok(root.clone());
        }
        let v = self.io.get(
            &format!("users/me/threads/{}", m.thread_id),
            &[("format", "minimal")],
        )?;
        let first = v["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| !unsent_or_junk(m))
            .filter_map(|m| m["internalDate"].as_str()?.parse::<i64>().ok())
            .chain([m.internal_ms])
            .min()
            .unwrap_or(m.internal_ms);
        let root = ts(first);
        self.roots.insert(m.thread_id.clone(), root.clone());
        Ok(root)
    }

    /// The thread's root ts and messages, oldest first. Sent mail carries the account address as
    /// `user`, so a reply from an alias still counts.
    pub fn read_thread(
        &mut self,
        inbox: &Inbox,
        conversation: &str,
    ) -> Result<(String, Vec<InboundEvent>), String> {
        if self.config.is_none() {
            return Err("Gmail is off".into());
        }
        let thread = thread_of(conversation).ok_or("Not a Gmail thread")?;
        let v = self
            .io
            .get(&format!("users/me/threads/{thread}"), &[("format", "full")])
            .map_err(|e| describe(&e))?;
        let mut messages: Vec<ParsedMessage> = v["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| !unsent_or_junk(m))
            .filter_map(|m| parse::message(m).ok())
            .collect();
        messages.sort_by_key(|m| m.internal_ms);
        let first = ts(messages.first().ok_or("Gmail thread is empty")?.internal_ms);
        let root = self.roots.entry(thread.to_owned()).or_insert(first).clone();
        let address = &inbox.gmail.address;
        let events = messages
            .iter()
            .map(|m| {
                let mut e = event(m, &root, address);
                if m.has_label("SENT") {
                    e.user.clone_from(address);
                }
                e
            })
            .collect();
        Ok((root, events))
    }

    /// Inserts and saves filtered message `id`, and drops its filtered entry. Refused when the
    /// inbox can no longer take it, so the entry stays.
    pub fn show(&mut self, inbox: &mut Inbox, path: &Path, id: &str) -> Result<(), String> {
        if self.config.is_none() {
            return Err("Gmail is off".into());
        }
        let at = inbox
            .gmail
            .filtered
            .iter()
            .position(|f| f.message_id == id)
            .ok_or("Not in the filtered list")?;
        let m = self
            .io
            .get(&format!("users/me/messages/{id}"), &[("format", "full")])
            .and_then(|v| parse::message(&v).map_err(GmailError::Other))
            .map_err(|e| describe(&e))?;
        let root = self.root(&m).map_err(|e| describe(&e))?;
        let old = inbox.clone();
        let event = event(&m, &root, &inbox.gmail.address);
        let inserted = inbox.insert(event.clone());
        if !inserted && inbox.get(&event.id()).is_none() {
            return Err("Gmail: the Envoy inbox can no longer take this message".into());
        }
        inbox.gmail.filtered.remove(at);
        if let Err(e) = inbox.save(path) {
            *inbox = old;
            return Err(format!("Gmail: Cannot save Envoy inbox: {}", e.kind()));
        }
        if inserted {
            self.unsent.push(event);
        }
        Ok(())
    }
}

/// Drafts, spam and trash: never part of a thread the Envoy reads.
fn unsent_or_junk(message: &Value) -> bool {
    message["labelIds"].as_array().is_some_and(|labels| {
        labels
            .iter()
            .any(|l| matches!(l.as_str(), Some("DRAFT" | "SPAM" | "TRASH")))
    })
}

fn next_page(v: &Value) -> Option<String> {
    v["nextPageToken"]
        .as_str()
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// Adds `ids` to the pending queue once each and moves the cursor.
fn queue(inbox: &mut Inbox, ids: Vec<String>, history_id: u64, now_ms: i64) {
    let state = &mut inbox.gmail;
    for id in ids {
        if !state.pending.contains(&id) {
            state.pending.push(id);
        }
    }
    state.history_id = Some(history_id);
    state.synced_ms = Some(now_ms);
}

fn history_id(v: &Value) -> Result<u64, GmailError> {
    v["historyId"]
        .as_str()
        .and_then(|h| h.parse().ok())
        .or_else(|| v["historyId"].as_u64())
        .ok_or_else(|| GmailError::Other("response without historyId".into()))
}

pub(crate) fn event(m: &ParsedMessage, root: &str, address: &str) -> InboundEvent {
    let ts = ts(m.internal_ms);
    let addresses = |list: &[parse::Mailbox]| list.iter().map(|b| b.address.clone()).collect();
    InboundEvent {
        channel_kind: "gmail".into(),
        conversation: conversation(&m.thread_id),
        thread_ts: (root != ts).then(|| root.to_owned()),
        ts,
        user: m.from.address.clone(),
        user_name: if m.from.name.is_empty() {
            m.from.address.clone()
        } else {
            m.from.name.clone()
        },
        text: m.text.clone(),
        kind: EventKind::Email,
        permalink: Some(link(&m.thread_id, address)),
        email: Some(Box::new(EmailMeta {
            message_id: m.id.clone(),
            from: m.from.address.clone(),
            to: addresses(&m.to),
            cc: addresses(&m.cc),
            subject: m.subject.clone(),
            labels: m.labels.clone(),
            attachments: m.attachments.clone(),
        })),
    }
}

fn health(e: &GmailError) -> GmailHealth {
    match e {
        GmailError::NeedsLogin => GmailHealth::NeedsLogin,
        GmailError::Unavailable => GmailHealth::Unavailable,
        GmailError::RateLimited => GmailHealth::RateLimited,
        GmailError::NotFound | GmailError::Other(_) => GmailHealth::Error,
    }
}

/// A notice for `e`: statuses and ids only.
pub(crate) fn describe(e: &GmailError) -> String {
    match e {
        GmailError::NeedsLogin => "Gmail: login needed".into(),
        GmailError::Unavailable => "Gmail: Keychain unavailable".into(),
        GmailError::RateLimited => "Gmail: rate limited".into(),
        GmailError::NotFound => "Gmail: not found".into(),
        GmailError::Other(detail) => format!("Gmail: error ({detail})"),
    }
}

#[cfg(test)]
#[path = "poll_tests.rs"]
mod tests;
