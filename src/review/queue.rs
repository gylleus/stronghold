//! The review queue: PRs agents marked ready, keyed by PR URL, with their latest GitHub status
//! and what the user did with them. Pure state; the app feeds it marks and statuses, and saves it
//! to `<data dir>/review-queue.json`.
//!
//! An entry is shown until the user dismisses it or marks it reviewed (a later mark shows it
//! again, and so does a new push after "reviewed"), or until GitHub says it merged or closed
//! and [`GONE_GRACE_MS`] passed. Drafts are never shown. Legacy bus marks and marks with
//! dispatched worker identities are ignored, including when loading a saved queue.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::review::github::{GhError, PrStatus, same_sha};
use crate::review::mark::{MarkSource, Origin, ReadyMark};
use crate::review::pr::PrRef;

/// File the queue is saved to, in the data dir.
pub const QUEUE_FILE: &str = "review-queue.json";
/// How long a merged or closed PR stays listed.
pub const GONE_GRACE_MS: i64 = 5 * 60_000;
/// Dismissed or reviewed entries are forgotten this long after.
pub const RESOLVED_TTL_MS: i64 = 14 * 24 * 3_600_000;
/// Most entries kept; the oldest marks go first.
pub const MAX_ENTRIES: usize = 200;

/// What the user did with an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Resolution {
    Dismissed {
        at_ms: i64,
    },
    /// Reviewed at `head_sha` (when known): a push after it shows the entry again.
    Reviewed {
        at_ms: i64,
        #[serde(default)]
        head_sha: Option<String>,
    },
}

impl Resolution {
    pub fn at_ms(&self) -> i64 {
        match self {
            Self::Dismissed { at_ms } | Self::Reviewed { at_ms, .. } => *at_ms,
        }
    }
}

/// One PR in the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub pr: PrRef,
    /// The title the agent gave, if any (GitHub's title wins once known).
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    /// Who marked it most recently.
    #[serde(default)]
    pub origin: Origin,
    pub source: MarkSource,
    pub first_marked_ms: i64,
    /// Time of the newest mark.
    pub marked_ms: i64,
    #[serde(default)]
    pub status: Option<PrStatus>,
    /// The last `gh` error for this PR, cleared by the next good read.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub resolution: Option<Resolution>,
    /// When GitHub first said merged or closed.
    #[serde(default)]
    pub gone_since_ms: Option<i64>,
    /// A notification went out (or was deliberately skipped) for the current mark.
    #[serde(default)]
    pub notified: bool,
    #[serde(default)]
    pub review_hold_released: bool,
    /// A later ordinary mark takes ownership away from the Inspector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspector_correction_id: Option<String>,
}

impl Entry {
    fn new(mark: &ReadyMark) -> Self {
        Self {
            pr: mark.pr.clone(),
            title: mark.title.clone(),
            summary: mark.summary.clone(),
            origin: mark.origin.clone(),
            source: mark.source.clone(),
            first_marked_ms: mark.at_ms,
            marked_ms: mark.at_ms,
            status: None,
            error: None,
            resolution: None,
            gone_since_ms: None,
            notified: false,
            review_hold_released: false,
            inspector_correction_id: None,
        }
    }

    pub fn url(&self) -> String {
        self.pr.url()
    }

    /// GitHub's title, else the agent's, else empty.
    pub fn title(&self) -> &str {
        self.status
            .as_ref()
            .map(|s| s.title.as_str())
            .filter(|t| !t.is_empty())
            .or(self.title.as_deref())
            .unwrap_or_default()
    }

    /// The user dismissed or reviewed it after its newest mark, and no push followed the review.
    pub fn is_resolved(&self) -> bool {
        match &self.resolution {
            None => false,
            Some(r) if r.at_ms() < self.marked_ms => false,
            Some(Resolution::Dismissed { .. }) => true,
            Some(Resolution::Reviewed { head_sha, .. }) => match (head_sha, self.status.as_ref()) {
                (Some(reviewed), Some(status)) if !status.head_sha.is_empty() => {
                    same_sha(reviewed, &status.head_sha)
                }
                _ => true,
            },
        }
    }

    /// Reviewed, then pushed to: shown again with a note.
    pub fn updated_since_review(&self) -> bool {
        matches!(self.resolution, Some(Resolution::Reviewed { .. }))
            && !self.is_resolved()
            && self
                .resolution
                .as_ref()
                .is_some_and(|r| r.at_ms() >= self.marked_ms)
    }

    fn gone_past_grace(&self, now_ms: i64) -> bool {
        self.gone_since_ms
            .is_some_and(|t| now_ms - t >= GONE_GRACE_MS)
    }
}

/// How [`ReviewQueue::add`] changed the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddOutcome {
    New,
    /// A newer mark of a known PR.
    Updated,
    /// The mark is not newer than what the queue has.
    Unchanged,
}

/// Every PR marked ready, by canonical URL.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewQueue {
    entries: BTreeMap<String, Entry>,
    pub shipments: super::shipments::Shipments,
    /// Permanent receipts survive queue pruning and Inspector undo.
    celebrated: BTreeSet<String>,
    /// Why no PR can be read from GitHub (gh missing or logged out); `None` when it works.
    github_unavailable: Option<String>,
}

impl ReviewQueue {
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    pub fn get(&self, url: &str) -> Option<&Entry> {
        self.entries.get(&canonical(url))
    }

    /// A gone PR may remain listed during its grace period, but no longer holds its agent.
    pub fn holds_review(&self, entry: &Entry, now_ms: i64) -> bool {
        self.is_visible(entry, now_ms)
            && crate::review::view::section(entry).0 != crate::review::view::ReviewSection::NotReady
            && !entry.review_hold_released
            && !entry.status.as_ref().is_some_and(|s| s.state.is_gone())
    }

    pub fn set_review_hold(&mut self, url: &str, released: bool) -> bool {
        let Some(entry) = self.entries.get_mut(&canonical(url)) else {
            return false;
        };
        let changed = entry.review_hold_released != released;
        entry.review_hold_released = released;
        changed
    }

    pub fn add_inspector(&mut self, mark: &ReadyMark, correction_id: &str) -> bool {
        if self.get(&mark.pr.url()).is_some() || self.add(mark) != AddOutcome::New {
            return false;
        }
        self.entries
            .get_mut(&mark.pr.url())
            .unwrap()
            .inspector_correction_id = Some(correction_id.to_owned());
        true
    }

    pub fn remove_inspector(&mut self, url: &str, correction_id: &str) -> bool {
        let key = canonical(url);
        if self
            .entries
            .get(&key)
            .is_some_and(|e| e.inspector_correction_id.as_deref() == Some(correction_id))
        {
            self.entries.remove(&key);
            true
        } else {
            false
        }
    }

    pub fn github_unavailable(&self) -> Option<&str> {
        self.github_unavailable.as_deref()
    }

    /// Records a mark. A mark newer than the entry's refreshes it and shows it again.
    pub fn add(&mut self, mark: &ReadyMark) -> AddOutcome {
        if matches!(mark.source, MarkSource::Bus { .. })
            || (mark.origin.is_dispatched_worker() && mark.source != MarkSource::Discovered)
        {
            return AddOutcome::Unchanged;
        }
        let key = mark.pr.url();
        let Some(entry) = self.entries.get_mut(&key) else {
            self.entries.insert(key, Entry::new(mark));
            return AddOutcome::New;
        };
        // Discovery is observation, not a new handover. Preserve dismissals, review holds,
        // attribution and explicit summaries across every poll and report replay.
        if mark.source == MarkSource::Discovered {
            if entry.origin.is_empty() && !mark.origin.is_empty() {
                entry.origin.clone_from(&mark.origin);
                return AddOutcome::Updated;
            }
            return AddOutcome::Unchanged;
        }
        if mark.at_ms <= entry.marked_ms {
            if entry.title.is_none() {
                entry.title.clone_from(&mark.title);
            }
            if entry.summary.is_none() {
                entry.summary.clone_from(&mark.summary);
            }
            return AddOutcome::Unchanged;
        }
        let was_resolved = entry.is_resolved();
        entry.marked_ms = mark.at_ms;
        entry.review_hold_released = false;
        entry.inspector_correction_id = None;
        entry.source = mark.source.clone();
        if !mark.origin.is_empty() {
            entry.origin = mark.origin.clone();
        }
        if mark.title.is_some() {
            entry.title.clone_from(&mark.title);
        }
        if mark.summary.is_some() {
            entry.summary.clone_from(&mark.summary);
        }
        if was_resolved && !entry.is_resolved() {
            entry.notified = false;
        }
        AddOutcome::Updated
    }

    /// Applies one `gh` read of `url`; true for a new merge celebration this week.
    pub fn apply_status(
        &mut self,
        url: &str,
        result: Result<PrStatus, GhError>,
        now_ms: i64,
    ) -> bool {
        let mut celebrate = false;
        match result {
            Err(GhError::Unavailable(e)) => self.github_unavailable = Some(e),
            Err(GhError::Failed(e)) => {
                if let Some(entry) = self.entries.get_mut(&canonical(url)) {
                    entry.error = Some(e);
                }
            }
            Ok(status) => {
                self.github_unavailable = None;
                let Some(entry) = self.entries.get_mut(&canonical(url)) else {
                    return false;
                };
                let was_ready = crate::review::view::section(entry).0
                    == crate::review::view::ReviewSection::Ready;
                let first = entry.status.is_none();
                if status.state == super::github::PrState::Merged {
                    let at = status
                        .merged_at
                        .as_deref()
                        .and_then(|s| s.parse::<jiff::Timestamp>().ok())
                        .map_or_else(
                            || entry.gone_since_ms.unwrap_or(now_ms),
                            |t| t.as_millisecond(),
                        );
                    let fresh = self.shipments.record(entry.url(), at);
                    celebrate = fresh
                        && self.shipments.contains_this_week(&entry.url(), now_ms)
                        && entry
                            .status
                            .as_ref()
                            .is_some_and(|s| s.state == super::github::PrState::Open);
                    self.shipments.prune(now_ms);
                }
                if !status.state.is_gone() {
                    entry.gone_since_ms = None;
                } else if entry.gone_since_ms.is_none() {
                    // Already merged the first time we look: nothing to review, drop it now.
                    entry.gone_since_ms = Some(if first {
                        now_ms - GONE_GRACE_MS
                    } else {
                        now_ms
                    });
                    if first {
                        entry.notified = true;
                    }
                }
                entry.status = Some(status);
                entry.error = None;
                if !was_ready
                    && crate::review::view::section(entry).0
                        == crate::review::view::ReviewSection::Ready
                {
                    entry.notified = false;
                }
            }
        }
        celebrate
    }

    /// Whether `entry` is listed: not resolved, not gone for long. Drafts remain in Not ready.
    pub fn is_visible(&self, entry: &Entry, now_ms: i64) -> bool {
        !entry.is_resolved() && !entry.gone_past_grace(now_ms)
    }

    /// The listed entries, oldest mark first.
    pub fn visible(&self, now_ms: i64) -> Vec<&Entry> {
        let mut list: Vec<&Entry> = self
            .entries
            .values()
            .filter(|e| self.is_visible(e, now_ms))
            .collect();
        list.sort_by(|a, b| a.marked_ms.cmp(&b.marked_ms).then(a.pr.cmp(&b.pr)));
        list
    }

    /// Listed entries that were never notified; they are marked notified.
    pub fn take_new(&mut self, now_ms: i64) -> Vec<Entry> {
        let urls: Vec<String> = self
            .visible(now_ms)
            .into_iter()
            .filter(|e| {
                !e.notified
                    && crate::review::view::section(e).0
                        == crate::review::view::ReviewSection::Ready
            })
            .map(Entry::url)
            .collect();
        urls.iter()
            .filter_map(|u| {
                let e = self.entries.get_mut(u)?;
                e.notified = true;
                Some(e.clone())
            })
            .collect()
    }

    /// First visible arrival, independent of readiness notifications and CI updates.
    pub fn take_celebrations(&mut self, now_ms: i64) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .visible(now_ms)
            .into_iter()
            .filter(|e| !self.celebrated.contains(&e.url().to_ascii_lowercase()))
            .cloned()
            .collect();
        entries.retain(|e| self.celebrated.insert(e.url().to_ascii_lowercase()));
        entries
    }

    /// A failed save must not consume a receipt or play an effect that can replay on restart.
    pub fn retry_celebrations(&mut self, entries: &[Entry]) {
        for entry in entries {
            self.celebrated.remove(&entry.url().to_ascii_lowercase());
        }
    }

    /// Marks every current entry as notified (the first bus read after start: those messages
    /// are history, not news).
    pub fn silence(&mut self, urls: &[String]) {
        for url in urls {
            if let Some(e) = self.entries.get_mut(&canonical(url)) {
                e.notified = true;
            }
        }
    }

    pub fn dismiss(&mut self, url: &str, now_ms: i64) -> bool {
        self.resolve(url, Resolution::Dismissed { at_ms: now_ms })
    }

    pub fn mark_reviewed(&mut self, url: &str, now_ms: i64) -> bool {
        let head_sha = self
            .get(url)
            .and_then(|e| e.status.as_ref())
            .map(|s| s.head_sha.clone())
            .filter(|h| !h.is_empty());
        self.resolve(
            url,
            Resolution::Reviewed {
                at_ms: now_ms,
                head_sha,
            },
        )
    }

    fn resolve(&mut self, url: &str, resolution: Resolution) -> bool {
        let Some(entry) = self.entries.get_mut(&canonical(url)) else {
            return false;
        };
        entry.resolution = Some(resolution);
        entry.notified = true;
        true
    }

    /// Drops merged/closed entries past the grace period, long-resolved ones and the oldest
    /// beyond [`MAX_ENTRIES`]. Returns whether anything was dropped.
    pub fn prune(&mut self, now_ms: i64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|_, e| {
            let long_resolved = e.is_resolved()
                && e.resolution
                    .as_ref()
                    .is_some_and(|r| now_ms - r.at_ms() > RESOLVED_TTL_MS);
            !e.gone_past_grace(now_ms) && !long_resolved
        });
        if self.entries.len() > MAX_ENTRIES {
            let mut by_age: Vec<(i64, String)> = self
                .entries
                .iter()
                .map(|(k, e)| (e.marked_ms, k.clone()))
                .collect();
            by_age.sort();
            for (_, key) in by_age.iter().take(self.entries.len() - MAX_ENTRIES) {
                self.entries.remove(key);
            }
        }
        self.entries.len() != before
    }

    /// Persist verified merges before pruning can discard their only source record.
    pub fn archive_merges(&self, history: &crate::history::History, now_ms: i64) -> io::Result<()> {
        history.append(
            &self
                .entries
                .values()
                .filter_map(|e| crate::history::Event::merge(e, now_ms))
                .collect::<Vec<_>>(),
        )
    }

    /// PRs to read from GitHub: everything not merged/closed and not dismissed.
    pub fn poll_urls(&self) -> Vec<String> {
        self.entries
            .values()
            .filter(|e| e.gone_since_ms.is_none())
            .filter(|e| {
                !(e.is_resolved() && matches!(e.resolution, Some(Resolution::Dismissed { .. })))
            })
            .map(Entry::url)
            .collect()
    }

    // -----------------------------------------------------------------------
    // Saving

    /// `<data dir>/review-queue.json`.
    pub fn default_path() -> PathBuf {
        crate::claude::hook::data_dir().join(QUEUE_FILE)
    }

    /// The saved queue; empty when the file is missing or unreadable.
    pub fn load(path: &Path) -> Self {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    log::warn!("review queue {}: {e}", path.display());
                }
                return Self::default();
            }
        };
        match serde_json::from_str::<Saved>(&text) {
            Ok(saved) => Self {
                // Upgrade old queues quietly; their existing PRs are not new arrivals.
                celebrated: saved.celebrated.unwrap_or_else(|| {
                    saved
                        .entries
                        .iter()
                        .map(|e| e.url().to_ascii_lowercase())
                        .collect()
                }),
                entries: saved
                    .entries
                    .into_iter()
                    .filter(|e| {
                        !matches!(e.source, MarkSource::Bus { .. })
                            && (!e.origin.is_dispatched_worker()
                                || e.source == MarkSource::Discovered)
                    })
                    .map(|e| (e.url(), e))
                    .collect(),
                github_unavailable: None,
                shipments: saved.shipments,
            },
            Err(e) => {
                log::warn!(
                    "review queue {}: unreadable, starting empty: {e}",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Writes the queue (0600) through a temporary file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        let saved = Saved {
            version: 1,
            entries: self.entries.values().cloned().collect(),
            shipments: self.shipments.clone(),
            celebrated: Some(self.celebrated.clone()),
        };
        let json = serde_json::to_vec_pretty(&saved).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(&json)?;
        }
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp, path)
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    #[serde(default)]
    celebrated: Option<BTreeSet<String>>,
    #[serde(default)]
    shipments: super::shipments::Shipments,
    entries: Vec<Entry>,
}

/// The queue's key for a URL: its canonical PR URL, or the text itself when it is not one.
fn canonical(url: &str) -> String {
    PrRef::parse(url).map_or_else(|| url.to_owned(), |p| p.url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::github::{Ci, Marker, MarkerKind, PrState};

    const URL: &str = "https://github.com/acme/api/pull/255";

    #[test]
    fn url_spelling_variants_share_one_receipt_even_in_the_same_batch() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 10));
        let mut other = mark(MarkSource::Discovered, 11);
        other.pr.owner = other.pr.owner.to_ascii_uppercase();
        other.pr.repo = other.pr.repo.to_ascii_uppercase();
        q.add(&other);
        assert_eq!(q.take_celebrations(12).len(), 1);
        assert!(q.take_celebrations(13).is_empty());
    }

    #[test]
    fn arrivals_fire_once_for_every_source_across_restart_ci_and_pruning() {
        for source in [MarkSource::Tool, MarkSource::Cli, MarkSource::Discovered] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("queue.json");
            let mut q = ReviewQueue::default();
            q.add(&mark(source.clone(), 10));
            assert_eq!(q.take_celebrations(10).len(), 1);
            q.save(&path).unwrap();
            let mut q = ReviewQueue::load(&path);
            q.add(&mark(source.clone(), 20));
            q.apply_status(URL, Ok(status(PrState::Open, "aaaaaaa")), 21);
            assert!(q.take_celebrations(21).is_empty());
            q.dismiss(URL, 22);
            q.prune(RESOLVED_TTL_MS + 23);
            q.save(&path).unwrap();
            let mut q = ReviewQueue::load(&path);
            q.add(&mark(source, RESOLVED_TTL_MS + 24));
            assert!(q.take_celebrations(RESOLVED_TTL_MS + 24).is_empty());
        }
    }

    #[test]
    fn inspector_undo_and_repair_cannot_replay_a_celebrated_pr() {
        let mut q = ReviewQueue::default();
        assert!(q.add_inspector(&mark(MarkSource::Tool, 10), "fix1"));
        assert_eq!(q.take_celebrations(10).len(), 1);
        assert!(q.remove_inspector(URL, "fix1"));
        assert!(q.add_inspector(&mark(MarkSource::Tool, 20), "fix2"));
        assert!(q.take_celebrations(20).is_empty());
    }

    #[test]
    fn legacy_queue_load_is_quiet_but_new_offline_marks_celebrate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue.json");
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "version": 1, "entries": [Entry::new(&mark(MarkSource::Tool, 10))]
            }))
            .unwrap(),
        )
        .unwrap();
        let mut q = ReviewQueue::load(&path);
        assert!(q.take_celebrations(11).is_empty());
        let mut next = mark(MarkSource::Discovered, 12);
        next.pr.number += 1;
        q.add(&next);
        let arrivals = q.take_celebrations(12);
        assert_eq!(arrivals.len(), 1);
        q.retry_celebrations(&arrivals);
        assert_eq!(q.take_celebrations(13), arrivals);
    }

    #[test]
    fn merge_receipt_survives_pruning_and_reload_without_replaying() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue.json");
        let now = jiff::Timestamp::now().as_millisecond();
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, now));
        assert!(!q.apply_status(URL, Ok(status(PrState::Open, "abc")), now));
        assert!(q.apply_status(URL, Ok(status(PrState::Merged, "abc")), now));
        assert!(!q.apply_status(URL, Ok(status(PrState::Merged, "abc")), now));
        assert_eq!(q.shipments.count(now), 1);
        q.prune(now + GONE_GRACE_MS + 1);
        assert!(q.get(URL).is_none());
        q.save(&path).unwrap();
        let mut q = ReviewQueue::load(&path);
        assert_eq!(q.shipments.count(now), 1);
        q.add(&mark(MarkSource::Tool, now + GONE_GRACE_MS + 2));
        q.apply_status(URL, Ok(status(PrState::Open, "abc")), now);
        assert!(!q.apply_status(URL, Ok(status(PrState::Merged, "abc")), now));
        assert_eq!(q.shipments.count(now), 1);
    }

    #[test]
    fn baseline_closed_failed_and_old_merges_do_not_celebrate() {
        let now = jiff::Timestamp::now().as_millisecond();
        for state in [PrState::Merged, PrState::Closed] {
            let mut q = ReviewQueue::default();
            q.add(&mark(MarkSource::Tool, now));
            assert!(!q.apply_status(URL, Ok(status(state, "abc")), now));
            assert_eq!(
                q.shipments.count(now),
                usize::from(state == PrState::Merged)
            );
        }
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, now));
        q.apply_status(URL, Ok(status(PrState::Open, "abc")), now);
        assert!(!q.apply_status(URL, Err(GhError::Failed("offline".into())), now));
        let mut old = status(PrState::Merged, "abc");
        old.merged_at = Some("2020-01-01T12:00:00Z".into());
        assert!(!q.apply_status(URL, Ok(old), now));
        assert_eq!(q.shipments.count(now), 0);
        // Missing GitHub timestamps use the original observation, never a later poll.
        let mut q = ReviewQueue::default();
        let old = now - 8 * 24 * 60 * 60 * 1000;
        q.add(&mark(MarkSource::Tool, old));
        q.apply_status(URL, Ok(status(PrState::Open, "abc")), old);
        q.apply_status(URL, Ok(status(PrState::Merged, "abc")), old);
        q.shipments.prune(now);
        assert!(!q.apply_status(URL, Ok(status(PrState::Merged, "abc")), now));
        assert_eq!(q.shipments.count(now), 0);
    }

    fn mark(source: MarkSource, at_ms: i64) -> ReadyMark {
        ReadyMark::new(
            URL,
            Some("gate legacy config retirement"),
            Some("green"),
            Origin {
                terminal_handle: Some("term_a".into()),
                ..Origin::default()
            },
            source,
            at_ms,
        )
        .unwrap()
    }

    fn bus(at_ms: i64) -> ReadyMark {
        mark(
            MarkSource::Bus {
                message_id: format!("msg_{at_ms}"),
            },
            at_ms,
        )
    }

    fn status(state: PrState, head: &str) -> PrStatus {
        PrStatus {
            number: 255,
            title: "recs: gate legacy config retirement".into(),
            url: URL.into(),
            state,
            head_sha: head.into(),
            ci: Ci::Passing { total: 3 },
            ankra: None,
            marker: None,
            review_decision: None,
            merged_at: None,
            fetched_at_ms: 0,
        }
    }

    fn urls(q: &ReviewQueue, now: i64) -> Vec<String> {
        q.visible(now).into_iter().map(Entry::url).collect()
    }

    #[test]
    fn worker_merge_ready_does_not_create_a_mark() {
        let mut q = ReviewQueue::default();
        assert_eq!(q.add(&bus(10)), AddOutcome::Unchanged);
        assert!(q.entries().next().is_none());
        assert!(q.take_new(10).is_empty());
    }

    #[test]
    fn tool_mark_shows_at_once_but_notifies_only_once_ready() {
        let mut q = ReviewQueue::default();
        assert_eq!(q.add(&mark(MarkSource::Tool, 10)), AddOutcome::New);
        assert_eq!(urls(&q, 10), [URL]);
        assert_eq!(q.get(URL).unwrap().title(), "gate legacy config retirement");
        assert!(q.take_new(10).is_empty(), "mark alone is not ready");
        q.apply_status(URL, Ok(status(PrState::Open, "abcdef1234")), 10);
        let new = q.take_new(10);
        assert_eq!(new.len(), 1);
        assert!(q.take_new(11).is_empty());
        assert_eq!(q.add(&mark(MarkSource::Tool, 10)), AddOutcome::Unchanged);
        assert_eq!(q.add(&mark(MarkSource::Cli, 20)), AddOutcome::Updated);
        assert!(
            q.take_new(20).is_empty(),
            "a refresh of a shown entry is not news"
        );
        q.apply_status(URL, Ok(status(PrState::Open, "abcdef1234")), 30);
        assert_eq!(
            q.get(URL).unwrap().title(),
            "recs: gate legacy config retirement",
            "GitHub's title wins"
        );
    }

    fn with_marker(state: PrState, head: &str, kind: MarkerKind, sha: &str) -> PrStatus {
        PrStatus {
            marker: Some(Marker {
                kind,
                note: None,
                sha: Some(sha.into()),
            }),
            ..status(state, head)
        }
    }

    #[test]
    fn ready_notifications_follow_section_transitions_and_survive_reload() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 1));
        for ci in [
            Ci::Pending {
                pending: 1,
                total: 3,
            },
            Ci::Failing {
                failed: 1,
                total: 3,
            },
        ] {
            let mut pending = status(PrState::Open, "aaaaaaa");
            pending.ci = ci;
            q.apply_status(URL, Ok(pending), 2);
            assert!(q.take_new(2).is_empty());
        }
        q.apply_status(URL, Ok(status(PrState::Open, "aaaaaaa")), 3);
        assert_eq!(q.take_new(3).len(), 1);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue.json");
        q.save(&path).unwrap();
        let mut q = ReviewQueue::load(&path);
        q.apply_status(URL, Ok(status(PrState::Open, "aaaaaaa")), 4);
        assert!(
            q.take_new(4).is_empty(),
            "reloading Ready is not a transition"
        );
        q.apply_status(
            URL,
            Ok(with_marker(
                PrState::Open,
                "aaaaaaa",
                MarkerKind::NotReady,
                "aaaaaaa",
            )),
            5,
        );
        assert!(q.take_new(5).is_empty());
        q.apply_status(URL, Ok(status(PrState::Open, "aaaaaaa")), 6);
        assert_eq!(q.take_new(6).len(), 1, "entering Ready again is news");
    }

    #[test]
    fn legacy_bus_marks_are_dropped_even_with_a_ready_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(QUEUE_FILE);
        let mut legacy = Entry::new(&bus(10));
        legacy.status = Some(with_marker(
            PrState::Open,
            "bbbbbbb222",
            MarkerKind::Ready,
            "bbbbbbb",
        ));
        let saved = Saved {
            version: 1,
            entries: vec![legacy],
            shipments: Default::default(),
            celebrated: None,
        };
        fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        let mut q = ReviewQueue::load(&path);
        assert!(q.entries().next().is_none());
        assert!(q.poll_urls().is_empty());
        assert!(q.take_new(20).is_empty());
        assert_eq!(q.add(&mark(MarkSource::Tool, 30)), AddOutcome::New);
        assert_eq!(urls(&q, 30), [URL]);
        assert_eq!(q.add(&bus(40)), AddOutcome::Unchanged);
        assert_eq!(q.get(URL).unwrap().source, MarkSource::Tool);
        assert_eq!(q.get(URL).unwrap().marked_ms, 30);
    }

    #[test]
    fn drafts_show_in_not_ready() {
        let draft = with_marker(PrState::Draft, "bbbbbbb222", MarkerKind::Ready, "bbbbbbb");
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 10));
        assert_eq!(urls(&q, 10), [URL], "before the first read");
        q.apply_status(URL, Ok(draft), 20);
        assert_eq!(urls(&q, 20), [URL]);
        assert_eq!(
            crate::review::view::section(q.get(URL).unwrap()).0,
            crate::review::view::ReviewSection::NotReady
        );
        assert!(q.take_new(20).is_empty());
        q.apply_status(URL, Ok(status(PrState::Open, "bbbbbbb222")), 30);
        assert_eq!(urls(&q, 30), [URL], "shown once out of draft");
    }

    #[test]
    fn mark_pr_ready_shows_whatever_the_marker_says() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 10));
        let not_ready = with_marker(PrState::Open, "bbbbbbb222", MarkerKind::NotReady, "aaaaaaa");
        q.apply_status(URL, Ok(not_ready), 20);
        assert_eq!(urls(&q, 20), [URL], "the coordinator's explicit mark wins");
        q.apply_status(URL, Err(GhError::Unavailable("gh auth login".into())), 30);
        assert_eq!(urls(&q, 30), [URL]);
    }

    #[test]
    fn merged_after_being_shown_leaves_after_the_grace_period() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 0));
        q.apply_status(URL, Ok(status(PrState::Open, "abcdef1")), 100);
        q.apply_status(URL, Ok(status(PrState::Merged, "abcdef1")), 1_000);
        assert_eq!(urls(&q, 1_000), [URL], "still listed right after merging");
        assert!(q.poll_urls().is_empty(), "merged PRs aren't polled");
        assert!(!q.prune(1_000 + GONE_GRACE_MS - 1));
        assert!(q.prune(1_000 + GONE_GRACE_MS));
        assert!(q.entries().next().is_none());

        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 0));
        q.apply_status(URL, Ok(status(PrState::Open, "a1b2c3d4")), 1);
        q.apply_status(URL, Ok(status(PrState::Closed, "a1b2c3d4")), 2);
        q.apply_status(URL, Ok(status(PrState::Open, "a1b2c3d4")), 3);
        assert_eq!(q.get(URL).unwrap().gone_since_ms, None, "reopened");
    }

    #[test]
    fn dismiss_hides_until_marked_again() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 10));
        q.take_new(10);
        assert!(q.dismiss(URL, 20));
        assert!(urls(&q, 20).is_empty());
        assert!(q.poll_urls().is_empty());
        assert_eq!(q.add(&mark(MarkSource::Tool, 15)), AddOutcome::Updated);
        assert!(
            urls(&q, 21).is_empty(),
            "a mark from before the dismissal keeps it hidden"
        );
        assert_eq!(q.add(&mark(MarkSource::Tool, 30)), AddOutcome::Updated);
        assert_eq!(urls(&q, 30), [URL]);
        assert!(q.take_new(30).is_empty());
        q.apply_status(URL, Ok(status(PrState::Open, "abcdef1234")), 30);
        assert_eq!(
            q.take_new(30).len(),
            1,
            "marked again and ready: news again"
        );
        assert!(!q.dismiss("https://github.com/o/r/pull/1", 40));
    }

    #[test]
    fn reviewed_reappears_after_a_push() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 10));
        q.apply_status(URL, Ok(status(PrState::Open, "aaaaaaa111")), 11);
        assert!(q.mark_reviewed(URL, 20));
        assert!(urls(&q, 20).is_empty());
        assert_eq!(q.poll_urls(), [URL], "still polled to see new pushes");
        q.apply_status(URL, Ok(status(PrState::Open, "aaaaaaa111")), 30);
        assert!(urls(&q, 30).is_empty());
        q.apply_status(URL, Ok(status(PrState::Open, "bbbbbbb222")), 40);
        assert_eq!(urls(&q, 40), [URL]);
        assert!(q.get(URL).unwrap().updated_since_review());
    }

    #[test]
    fn prune_forgets_long_resolved_and_caps_the_size() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 0));
        q.dismiss(URL, 1);
        assert!(!q.prune(RESOLVED_TTL_MS));
        assert!(q.prune(RESOLVED_TTL_MS + 2));

        let mut q = ReviewQueue::default();
        for n in 1..=(MAX_ENTRIES as u64 + 5) {
            let m = ReadyMark::new(
                &format!("https://github.com/o/r/pull/{n}"),
                None,
                None,
                Origin::default(),
                MarkSource::Tool,
                n as i64,
            )
            .unwrap();
            q.add(&m);
        }
        assert!(q.prune(0));
        assert_eq!(q.entries().count(), MAX_ENTRIES);
        assert!(
            q.get("https://github.com/o/r/pull/1").is_none(),
            "oldest go first"
        );
        assert!(q.get("https://github.com/o/r/pull/205").is_some());
    }

    #[test]
    fn per_pr_errors_and_silencing() {
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 10));
        q.apply_status(URL, Err(GhError::Failed("not found".into())), 11);
        assert_eq!(q.get(URL).unwrap().error.as_deref(), Some("not found"));
        assert_eq!(
            urls(&q, 11),
            [URL],
            "shown with its error rather than hidden"
        );
        q.silence(&[URL.to_owned()]);
        assert!(q.take_new(12).is_empty());
    }

    #[test]
    fn saves_and_loads_privately() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(QUEUE_FILE);
        let mut q = ReviewQueue::default();
        q.add(&mark(MarkSource::Tool, 10));
        q.apply_status(URL, Ok(status(PrState::Open, "abcdef1")), 11);
        q.mark_reviewed(URL, 12);
        q.save(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = ReviewQueue::load(&path);
        assert_eq!(loaded, q);
        assert_eq!(
            ReviewQueue::load(&dir.path().join("missing.json")),
            ReviewQueue::default()
        );
        fs::write(&path, "{not json").unwrap();
        assert_eq!(ReviewQueue::load(&path), ReviewQueue::default());
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;
    use crate::review::github::{Ci, PrState, PrStatus};

    const URL: &str = "https://github.com/o/r/pull/1";
    fn queue() -> ReviewQueue {
        let mut queue = ReviewQueue::default();
        queue
            .add(&ReadyMark::new(URL, None, None, Origin::default(), MarkSource::Tool, 1).unwrap());
        queue
    }

    #[test]
    fn holds_persist_but_do_not_change_queue_visibility() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(QUEUE_FILE);
        let mut q = queue();
        assert!(q.holds_review(q.get(URL).unwrap(), 2));
        assert!(q.set_review_hold(URL, true));
        assert_eq!(q.visible(2).len(), 1);
        assert!(!q.holds_review(q.get(URL).unwrap(), 2));
        q.save(&path).unwrap();
        let mut loaded = ReviewQueue::load(&path);
        assert_eq!(loaded, q);
        loaded.set_review_hold(URL, false);
        assert!(loaded.holds_review(loaded.get(URL).unwrap(), 3));
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        legacy["entries"][0]
            .as_object_mut()
            .unwrap()
            .remove("review_hold_released");
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let legacy = ReviewQueue::load(&path);
        assert!(legacy.holds_review(legacy.get(URL).unwrap(), 3));
    }

    #[test]
    fn resolved_draft_and_gone_entries_release_the_room() {
        for state in [PrState::Draft, PrState::Merged, PrState::Closed] {
            let mut q = queue();
            let status = |state| PrStatus {
                number: 1,
                title: "PR".into(),
                url: URL.into(),
                state,
                head_sha: "abcdef".into(),
                ci: Ci::Passing { total: 1 },
                ankra: None,
                marker: None,
                review_decision: None,
                merged_at: None,
                fetched_at_ms: 2,
            };
            q.apply_status(URL, Ok(status(PrState::Open)), 2);
            q.apply_status(URL, Ok(status(state)), 3);
            assert!(!q.holds_review(q.get(URL).unwrap(), 3), "{state:?}");
            if state.is_gone() {
                assert_eq!(q.visible(3).len(), 1, "grace remains in the list");
            }
        }
        for reviewed in [false, true] {
            let mut q = queue();
            if reviewed {
                q.mark_reviewed(URL, 2);
            } else {
                q.dismiss(URL, 2);
            }
            assert!(!q.holds_review(q.get(URL).unwrap(), 3));
        }
    }
}
