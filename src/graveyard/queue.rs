//! Death certificates waiting to become ghosts, in `<data dir>/graveyard-queue.jsonl`. Several
//! processes append under a lock file; one drains it. The last line per id wins.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::manifest::DeathCertificate;
use super::store;

const QUEUE_FILE: &str = "graveyard-queue.jsonl";
const LOCK_FILE: &str = "graveyard-queue.lock";
/// Below this size the file is never compacted.
const COMPACT_MIN: usize = 64 * 1024;
/// Settled tombstones older than this go at compaction; they stop a dead pane from being
/// certified again.
const KEEP_SETTLED_MS: i64 = 90 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Written before a worktree removal; pending once the removal succeeds.
    Held,
    Pending,
    /// Buried, or nothing to bury; `note` says which.
    Done,
    /// No death after all: the close failed or the worktree was kept.
    Cancelled,
    /// Gave up after the last retry.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub cert: DeathCertificate,
    pub state: State,
    #[serde(default)]
    pub attempts: u32,
    /// When a pending entry may next be tried.
    #[serde(default)]
    pub next_at_ms: i64,
    /// The ghost it went to, or why not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub at_ms: i64,
}

impl Entry {
    /// A pending entry for `cert`, its id from the cause, agent, node and time of death.
    pub fn new(cert: DeathCertificate, now_ms: i64) -> Self {
        let cause = serde_json::to_value(cert.cause)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let id = format!(
            "{cause}:{}:{}:{}",
            cert.agent.as_str(),
            cert.node_id,
            cert.died_at_ms
        );
        Self::with_id(id, cert, now_ms)
    }

    pub fn with_id(id: String, cert: DeathCertificate, now_ms: i64) -> Self {
        Self {
            id,
            cert,
            state: State::Pending,
            attempts: 0,
            next_at_ms: 0,
            note: None,
            at_ms: now_ms,
        }
    }

    /// The same entry, cancelled at `now_ms` for `why`.
    pub fn cancelled(self, why: &str, now_ms: i64) -> Self {
        Self {
            state: State::Cancelled,
            note: Some(why.to_owned()),
            at_ms: now_ms,
            ..self
        }
    }

    /// A held entry let go after its worktree's removal: pending if the worktree is gone,
    /// cancelled if it was kept.
    pub fn released(self, removed: bool, now_ms: i64) -> Self {
        if removed {
            Self {
                state: State::Pending,
                at_ms: now_ms,
                ..self
            }
        } else {
            self.cancelled("the worktree was kept", now_ms)
        }
    }

    /// Whether it stands for a death that happened or will be buried.
    pub fn counts(&self) -> bool {
        self.state != State::Cancelled
    }

    fn settled(&self) -> bool {
        !matches!(self.state, State::Pending | State::Held)
    }

    /// What a settled entry keeps at compaction: who died, of what and when, without the
    /// rest of the certificate or the note (a failure's can be a long error chain).
    fn tombstone(&self) -> Self {
        let c = &self.cert;
        Self {
            cert: DeathCertificate {
                node_id: c.node_id.clone(),
                handle: c.handle.clone(),
                label: c.label.clone(),
                name: None,
                kind: None,
                agent: c.agent,
                repo: None,
                worktree: None,
                orca_worktree_id: None,
                branch: None,
                head: None,
                run_id: None,
                task_id: None,
                dispatch_id: None,
                pane_key: c.pane_key.clone(),
                session_ids: Vec::new(),
                cause: c.cause,
                finish: None,
                last_status: None,
                archive: None,
                previous_ghost: None,
                note: None,
                died_at_ms: c.died_at_ms,
            },
            note: None,
            ..self.clone()
        }
    }
}

#[derive(Debug, Clone)]
pub struct Queue {
    path: PathBuf,
}

impl Queue {
    /// The queue in `data_dir`.
    pub fn in_dir(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(QUEUE_FILE),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn lock(&self) -> io::Result<fs::File> {
        let dir = self.path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        store::lock(dir, LOCK_FILE)
    }

    /// The last line per id, in the order the ids first appeared.
    pub fn latest(&self) -> io::Result<Vec<Entry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let lock = self.lock()?;
        lock.lock_shared()?;
        Ok(parse(&fs::read(&self.path)?).0)
    }

    /// Appends the entries whose id isn't queued yet; returns how many were new.
    pub fn push(&self, entries: Vec<Entry>) -> io::Result<usize> {
        self.write(|known| {
            let mut ids: BTreeSet<String> = known.iter().map(|e| e.id.clone()).collect();
            entries
                .into_iter()
                .filter(|e| ids.insert(e.id.clone()))
                .collect()
        })
    }

    /// Appends the new states `change` makes from the current entries, all under the lock, so
    /// nothing written meanwhile is overwritten.
    pub fn modify(&self, change: impl FnOnce(&[Entry]) -> Vec<Entry>) -> io::Result<()> {
        self.write(change).map(|_| ())
    }

    /// Records `entry`'s new state unless its line changed since it was read at `read_at_ms`
    /// (a cancel landed meanwhile); returns whether it was recorded.
    pub fn settle(&self, entry: Entry, read_at_ms: i64) -> io::Result<bool> {
        self.write(|known| {
            let unchanged = known
                .iter()
                .any(|e| e.id == entry.id && e.at_ms == read_at_ms);
            if unchanged { vec![entry] } else { Vec::new() }
        })
        .map(|n| n > 0)
    }

    /// Appends what `choose` picks given the current entries, under the lock, compacting a
    /// large file first.
    fn write(&self, choose: impl FnOnce(&[Entry]) -> Vec<Entry>) -> io::Result<usize> {
        let lock = self.lock()?;
        lock.lock()?;
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (current, sizes) = parse(&bytes);
        let chosen = choose(&current);
        if chosen.is_empty() {
            return Ok(0);
        }
        let mut lines = Vec::new();
        let mut sizes = sizes;
        let mut latest: BTreeMap<&str, &Entry> =
            current.iter().map(|e| (e.id.as_str(), e)).collect();
        for entry in &chosen {
            let before = lines.len();
            serde_json::to_writer(&mut lines, entry)?;
            lines.push(b'\n');
            sizes.insert(entry.id.clone(), lines.len() - before);
            latest.insert(&entry.id, entry);
        }
        // Compacted, the file would hold active entries whole and settled ones as tombstones;
        // it is rewritten once it has grown to twice that.
        let compacted: usize = latest
            .values()
            .map(|e| match e.settled() {
                true => serde_json::to_vec(&e.tombstone()).map_or(0, |t| t.len() + 1),
                false => sizes[&e.id],
            })
            .sum();
        let size = bytes.len() + lines.len();
        if size > COMPACT_MIN && size > 2 * compacted {
            self.rewrite(current, &chosen)?;
        } else {
            // Keep a torn last line from swallowing these.
            if bytes.last().is_some_and(|b| *b != b'\n') {
                lines.insert(0, b'\n');
            }
            file.write_all(&lines)?;
            file.sync_all()?;
        }
        Ok(chosen.len())
    }

    /// Rewrites the file with one line per entry, the newest state of each: settled ones as
    /// tombstones, those settled long ago and lines this build can't read left out.
    fn rewrite(&self, current: Vec<Entry>, newer: &[Entry]) -> io::Result<()> {
        let now = newer.iter().map(|e| e.at_ms).max().unwrap_or(0);
        let mut merged: BTreeMap<String, Entry> =
            current.into_iter().map(|e| (e.id.clone(), e)).collect();
        for entry in newer {
            merged.insert(entry.id.clone(), entry.clone());
        }
        let dir = self.path.parent().unwrap_or(Path::new("."));
        let mut tmp = tempfile::Builder::new().prefix(".").tempfile_in(dir)?;
        for entry in merged.values() {
            let line = match entry.settled() {
                false => entry.clone(),
                true if now - entry.at_ms < KEEP_SETTLED_MS => entry.tombstone(),
                true => continue,
            };
            serde_json::to_writer(&mut tmp, &line)?;
            tmp.write_all(b"\n")?;
        }
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}

/// The last readable line per id, in first-seen order, with each latest line's size; torn
/// or unreadable lines are skipped.
fn parse(bytes: &[u8]) -> (Vec<Entry>, BTreeMap<String, usize>) {
    let mut order: Vec<String> = Vec::new();
    let mut by_id: BTreeMap<String, Entry> = BTreeMap::new();
    let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
    for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        if let Ok(entry) = serde_json::from_slice::<Entry>(line) {
            if !by_id.contains_key(&entry.id) {
                order.push(entry.id.clone());
            }
            sizes.insert(entry.id.clone(), line.len() + 1);
            by_id.insert(entry.id.clone(), entry);
        }
    }
    let entries = order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect();
    (entries, sizes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_drops_tombstones_after_ninety_days() {
        let dir = tempfile::tempdir().unwrap();
        let queue = Queue::in_dir(dir.path());
        let now = 200 * 24 * 60 * 60 * 1000;
        let cert: DeathCertificate = serde_json::from_value(serde_json::json!({
            "node_id": "term:t1", "label": "x", "agent": "claude", "cause": "closed",
            "died_at_ms": 1}))
        .unwrap();
        let entry = |id: &str, state: State, at_ms: i64| Entry {
            state,
            ..Entry::with_id(id.into(), cert.clone(), at_ms)
        };
        let current = vec![
            entry("old", State::Done, now - KEEP_SETTLED_MS - 1),
            entry("recent", State::Cancelled, now - 1),
            entry("waiting", State::Pending, 0),
        ];
        queue
            .rewrite(current, &[entry("new", State::Pending, now)])
            .unwrap();
        let ids: Vec<String> = queue.latest().unwrap().into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["new", "recent", "waiting"]);
    }
}
