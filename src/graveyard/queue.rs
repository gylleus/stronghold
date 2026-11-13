//! The embalming queue: death certificates waiting to become ghosts, in
//! `<data dir>/graveyard-queue.jsonl`. The app and the MCP process both append to it under a
//! separate lock file; only the app drains it. Every line is a whole entry and the last line per
//! id wins, so a state change is one more line.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::manifest::DeathCertificate;

pub const QUEUE_FILE: &str = "graveyard-queue.jsonl";
const LOCK_FILE: &str = "graveyard-queue.lock";
/// Past this size the file is rewritten with one line per entry.
const COMPACT_AT: u64 = 512 * 1024;
/// Settled entries older than this go at compaction.
const KEEP_SETTLED_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Written before a worktree removal; pending once the removal succeeds.
    Held,
    Pending,
    /// Buried, or nothing to bury (already buried, forgotten, helpers only); see the note.
    Done,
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

    fn lock(&self) -> io::Result<File> {
        let dir = self.path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(dir.join(LOCK_FILE))
    }

    /// The last line per id, in the order the ids first appeared.
    pub fn latest(&self) -> io::Result<Vec<Entry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let lock = self.lock()?;
        lock.lock_shared()?;
        Ok(latest(&fs::read(&self.path)?))
    }

    /// Appends the entries whose id isn't queued yet; returns how many were new.
    pub fn push(&self, entries: Vec<Entry>) -> io::Result<usize> {
        self.write(|known| {
            let mut ids: BTreeSet<String> = known.keys().cloned().collect();
            entries
                .into_iter()
                .filter(|e| ids.insert(e.id.clone()))
                .collect()
        })
    }

    /// Records a new state for queued entries.
    pub fn update(&self, entries: Vec<Entry>) -> io::Result<()> {
        self.write(|_| entries).map(|_| ())
    }

    /// Records `entry`'s new state unless its line changed since it was read at `read_at_ms`
    /// (a cancel landed meanwhile); returns whether it was recorded.
    pub fn settle(&self, entry: Entry, read_at_ms: i64) -> io::Result<bool> {
        self.write(|known| {
            let unchanged = known.get(&entry.id).is_some_and(|e| e.at_ms == read_at_ms);
            if unchanged { vec![entry] } else { Vec::new() }
        })
        .map(|n| n > 0)
    }

    /// Appends what `choose` picks given the current entries, under the lock, compacting a
    /// large file first.
    fn write(
        &self,
        choose: impl FnOnce(&BTreeMap<String, Entry>) -> Vec<Entry>,
    ) -> io::Result<usize> {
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
        let current = latest(&bytes);
        // Lines a newer build wrote survive compaction untouched.
        let foreign: Vec<&[u8]> = bytes
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty() && serde_json::from_slice::<Entry>(l).is_err())
            .collect();
        let known: BTreeMap<String, Entry> =
            current.iter().map(|e| (e.id.clone(), e.clone())).collect();
        let chosen = choose(&known);
        if chosen.is_empty() {
            return Ok(0);
        }
        let mut lines = Vec::new();
        for entry in &chosen {
            serde_json::to_writer(&mut lines, entry)?;
            lines.push(b'\n');
        }
        if bytes.len() as u64 + lines.len() as u64 > COMPACT_AT {
            self.rewrite(current, &chosen, &foreign)?;
        } else {
            // Keep a torn last line from swallowing these.
            if bytes.last().is_some_and(|b| *b != b'\n') {
                file.seek(SeekFrom::End(0))?;
                file.write_all(b"\n")?;
            }
            file.write_all(&lines)?;
            file.sync_all()?;
        }
        Ok(chosen.len())
    }

    /// Rewrites the file with one line per entry, the newest state of each, leaving out
    /// entries settled more than a month ago.
    fn rewrite(&self, current: Vec<Entry>, newer: &[Entry], foreign: &[&[u8]]) -> io::Result<()> {
        let now = newer.iter().map(|e| e.at_ms).max().unwrap_or(0);
        let mut merged: Vec<Entry> = current;
        for entry in newer {
            match merged.iter_mut().find(|e| e.id == entry.id) {
                Some(slot) => *slot = entry.clone(),
                None => merged.push(entry.clone()),
            }
        }
        merged.retain(|e| {
            matches!(e.state, State::Pending | State::Held) || now - e.at_ms < KEEP_SETTLED_MS
        });
        let dir = self.path.parent().unwrap_or(Path::new("."));
        let mut tmp = tempfile::Builder::new().prefix(".").tempfile_in(dir)?;
        for line in foreign {
            tmp.write_all(line)?;
            tmp.write_all(b"\n")?;
        }
        for entry in &merged {
            serde_json::to_writer(&mut tmp, entry)?;
            tmp.write_all(b"\n")?;
        }
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}

/// The last readable line per id, in first-seen order; a torn line is skipped.
fn latest(bytes: &[u8]) -> Vec<Entry> {
    let mut order: Vec<String> = Vec::new();
    let mut by_id: BTreeMap<String, Entry> = BTreeMap::new();
    for entry in bytes
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Entry>(line).ok())
    {
        if !by_id.contains_key(&entry.id) {
            order.push(entry.id.clone());
        }
        by_id.insert(entry.id.clone(), entry);
    }
    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}
