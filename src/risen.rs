//! Risen dwarves: agents summoned back from the graveyard. A risen dwarf runs in a new terminal,
//! so it has a new node id; this overlay links that id to the dwarf it was, so the hold draws it
//! with its old face, undead.
//!
//! The risen set lives in `<data dir>/risen.json`, keyed by the new node id (`term:<handle>`),
//! like [`crate::park`]'s `parked.json`, so it survives restarts. Other processes may mark
//! agents too: every change rereads, edits and saves the file under an exclusive lock on
//! `risen.json.lock`, and the app rereads it when it changes. An entry whose terminal is gone
//! is dropped.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::clan::ClanData;
use crate::model::NodeId;

/// The risen set's file in the data dir.
pub const FILE: &str = "risen.json";

/// Only a terminal poll that started this long after an agent was marked proves its terminal
/// gone: a poll already under way may not list a terminal that just spawned.
const PRUNE_GRACE_MS: i64 = 30_000;

/// One risen agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RisenAgent {
    /// The new node, `term:<handle>`.
    pub node_id: String,
    pub handle: String,
    /// The ghost it was summoned from, in the graveyard.
    #[serde(default)]
    pub ghost_id: String,
    /// The node it was before it died; seeds its face.
    pub original_node_id: String,
    /// Its character name.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub label: String,
    pub risen_at_ms: i64,
    /// 0 when unknown.
    #[serde(default)]
    pub died_at_ms: i64,
    /// When [`Risings::mark`] saved it; 0 in a hand-written entry, which counts from
    /// `risen_at_ms` instead.
    #[serde(default)]
    pub marked_at_ms: i64,
}

impl RisenAgent {
    /// "Risen 13 Nov · was closed 2 Oct", in local time; "Risen 13 Nov" when it is not known
    /// when it died.
    pub fn caption(&self) -> String {
        self.caption_in(&TimeZone::system())
    }

    fn caption_in(&self, tz: &TimeZone) -> String {
        let day = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms).map_or_else(
                |_| "?".to_owned(),
                |t| t.to_zoned(tz.clone()).strftime("%-d %b").to_string(),
            )
        };
        let risen = format!("Risen {}", day(self.risen_at_ms));
        if self.died_at_ms > 0 {
            format!("{risen} · was closed {}", day(self.died_at_ms))
        } else {
            risen
        }
    }
}

/// A risen agent for tests: terminal `handle`, once `term:old-<handle>`.
#[cfg(test)]
pub(crate) fn fixture(handle: &str) -> RisenAgent {
    RisenAgent {
        node_id: NodeId::terminal(handle).to_string(),
        handle: handle.into(),
        ghost_id: format!("ghost-{handle}"),
        original_node_id: format!("term:old-{handle}"),
        name: "Grimdok Coalbeard".into(),
        label: format!("dwarf {handle}"),
        risen_at_ms: 2,
        died_at_ms: 1,
        marked_at_ms: 0,
    }
}

/// The risen agents, mirrored to [`FILE`].
#[derive(Debug)]
pub struct Risings {
    path: PathBuf,
    entries: Vec<RisenAgent>,
    /// The file's modification time when last read or written.
    modified: Option<SystemTime>,
}

impl Risings {
    /// `<data dir>/risen.json`.
    pub fn default_path() -> PathBuf {
        crate::claude::hook::data_dir().join(FILE)
    }

    /// The risen set saved at `path` (empty when missing or unreadable); changes are saved
    /// there.
    pub fn load(path: PathBuf) -> Self {
        Self {
            modified: modified(&path),
            entries: read(&path),
            path,
        }
    }

    /// Rereads the file if something else changed it since it was last read or written.
    pub fn refresh(&mut self) {
        let now = modified(&self.path);
        if now != self.modified {
            self.entries = read(&self.path);
            self.modified = now;
        }
    }

    pub fn entries(&self) -> &[RisenAgent] {
        &self.entries
    }

    pub fn get(&self, id: &NodeId) -> Option<&RisenAgent> {
        self.entries.iter().find(|e| e.node_id == id.as_str())
    }

    pub fn is_risen(&self, id: &NodeId) -> bool {
        self.get(id).is_some()
    }

    /// Marks `entry`'s node risen, replacing an earlier entry for the same node.
    pub fn mark(&mut self, mut entry: RisenAgent) -> Result<(), String> {
        entry.marked_at_ms = crate::control::server::now_ms();
        if let Some(dir) = self.path.parent()
            && let Err(e) = crate::messages::Store::new(dir).risen(&entry)
        {
            log::warn!("mirroring risen dwarf: {e}");
        }
        self.update(|entries| {
            entries.retain(|e| e.node_id != entry.node_id);
            entries.push(entry);
            true
        })
    }

    /// Drops agents that `data` proves gone ([`proven_gone`]), and returns them.
    pub fn prune_gone(&mut self, data: &ClanData) -> Vec<RisenAgent> {
        self.refresh();
        if !self.entries.iter().any(|e| proven_gone(e, data)) {
            return Vec::new();
        }
        let mut gone = Vec::new();
        let updated = self.update(|entries| {
            let kept;
            (gone, kept) = std::mem::take(entries)
                .into_iter()
                .partition(|e| proven_gone(e, data));
            *entries = kept;
            !gone.is_empty()
        });
        if let Err(e) = updated {
            log::warn!("{e}");
        }
        gone
    }

    /// Rereads the file, applies `change` and saves if it reports a change, holding the lock
    /// throughout. Without the lock, nothing changes.
    fn update(&mut self, change: impl FnOnce(&mut Vec<RisenAgent>) -> bool) -> Result<(), String> {
        let lock = lock(&self.path)
            .map_err(|e| format!("{}: not saved, no lock: {e}", self.path.display()))?;
        self.entries = read(&self.path);
        let saved = if change(&mut self.entries) {
            write(&self.path, &self.entries).map_err(|e| format!("{}: {e}", self.path.display()))
        } else {
            Ok(())
        };
        self.modified = modified(&self.path);
        drop(lock);
        saved
    }
}

/// Whether `data`, a clean terminal poll that started [`PRUNE_GRACE_MS`] after `agent` was
/// marked, lacks its terminal. A poll with errors or no terminals at all proves nothing.
fn proven_gone(agent: &RisenAgent, data: &ClanData) -> bool {
    let marked = agent.marked_at_ms.max(agent.risen_at_ms);
    data.errors.is_empty()
        && !data.terminals.is_empty()
        && data
            .terminals_polled_at_ms
            .is_some_and(|start| start > marked.saturating_add(PRUNE_GRACE_MS))
        && !data.terminals.iter().any(|t| t.handle == agent.handle)
}

/// An exclusive lock on `<path>.lock`, held until the file is dropped.
fn lock(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("json.lock"))?;
    file.lock()?;
    Ok(file)
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The entries saved at `path`: none when it is missing. An unreadable file, or an entry that
/// doesn't parse, is skipped with a warning.
fn read(path: &Path) -> Vec<RisenAgent> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                log::warn!("{}: {e}", path.display());
            }
            return Vec::new();
        }
    };
    let values: Vec<serde_json::Value> = match serde_json::from_str(&text) {
        Ok(values) => values,
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            return Vec::new();
        }
    };
    values
        .into_iter()
        .filter_map(|value| {
            serde_json::from_value(value)
                .inspect_err(|e| log::warn!("{}: skipped an entry: {e}", path.display()))
                .ok()
        })
        .collect()
}

/// Saves `entries` through a temp file of its own, renamed into place.
fn write(path: &Path, entries: &[RisenAgent]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("risen.json has no parent dir"))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, entries)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::orca::Terminal;

    fn entry(handle: &str, risen_at_ms: i64) -> RisenAgent {
        RisenAgent {
            risen_at_ms,
            ..fixture(handle)
        }
    }

    /// A clean poll of `handles` that started long after every mark.
    fn data(handles: &[&str]) -> ClanData {
        polled(handles, i64::MAX)
    }

    /// A clean poll of `handles` that started at `started_ms`.
    fn polled(handles: &[&str], started_ms: i64) -> ClanData {
        ClanData {
            terminals_polled_at_ms: Some(started_ms),
            terminals: handles
                .iter()
                .map(|h| Terminal {
                    handle: (*h).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_risen_set_survives_a_reload_and_marking_again_replaces() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        let mut risings = Risings::load(path.clone());
        risings.mark(entry("t1", 5)).unwrap();
        risings.mark(entry("t2", 6)).unwrap();
        risings.mark(entry("t1", 7)).unwrap();

        let reloaded = Risings::load(path);
        assert_eq!(reloaded.entries().len(), 2);
        let t1 = reloaded.get(&NodeId::terminal("t1")).unwrap();
        assert_eq!(t1.risen_at_ms, 7);
        assert_eq!(t1.original_node_id, "term:old-t1");
        assert!(reloaded.is_risen(&NodeId::terminal("t2")));
        assert!(!reloaded.is_risen(&NodeId::terminal("t3")));
    }

    #[test]
    fn a_hand_written_file_loads_and_an_unreadable_one_loads_empty() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        fs::write(
            &path,
            r#"[{"node_id":"term:t9","handle":"t9","ghost_id":"g","original_node_id":"term:old",
                "name":"Thrarik Flintbrow","label":"risen","risen_at_ms":2,"died_at_ms":1}]"#,
        )
        .unwrap();
        assert!(Risings::load(path.clone()).is_risen(&NodeId::terminal("t9")));
        fs::write(&path, "not json").unwrap();
        assert!(Risings::load(path).entries().is_empty());
    }

    /// One bad entry is skipped; the rest load, and optional fields default.
    #[test]
    fn a_bad_entry_does_not_empty_the_set() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        fs::write(
            &path,
            r#"[{"node_id":"term:t1","handle":"t1","original_node_id":"term:old","risen_at_ms":2},
                {"node_id":"term:t2","handle":"t2"}]"#,
        )
        .unwrap();
        let risings = Risings::load(path);
        assert_eq!(risings.entries().len(), 1);
        let t1 = risings.get(&NodeId::terminal("t1")).unwrap();
        assert_eq!((t1.died_at_ms, t1.ghost_id.as_str()), (0, ""));
    }

    /// Two processes marking at once both keep their entry.
    #[test]
    fn concurrent_marks_from_two_handles_all_survive() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        let marks = |prefix: &'static str| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut risings = Risings::load(path);
                for i in 0..40 {
                    risings.mark(entry(&format!("{prefix}{i}"), 1)).unwrap();
                }
            })
        };
        let (a, b) = (marks("a"), marks("b"));
        a.join().unwrap();
        b.join().unwrap();
        assert_eq!(Risings::load(path).entries().len(), 80);
    }

    /// A poll that started before (or just after) an agent was marked may predate its terminal,
    /// so it proves nothing; a later poll without the terminal drops it. The grace counts from
    /// the mark even when the summoner stamped an earlier rising time.
    #[test]
    fn a_fresh_mark_survives_polls_older_than_it() {
        let dir = TempDir::new().unwrap();
        let mut risings = Risings::load(dir.path().join(FILE));
        risings.mark(entry("new", 1)).unwrap();
        let marked = risings.entries()[0].marked_at_ms;
        assert!(marked > 1);
        assert!(
            risings
                .prune_gone(&polled(&["other"], marked - 1))
                .is_empty()
        );
        assert!(
            risings
                .prune_gone(&polled(&["other"], marked + PRUNE_GRACE_MS))
                .is_empty()
        );
        let gone = risings.prune_gone(&polled(&["other"], marked + PRUNE_GRACE_MS + 1));
        assert_eq!(gone.len(), 1);
        assert!(risings.entries().is_empty());
    }

    /// A hand-written entry has no mark time: its grace counts from its rising.
    #[test]
    fn a_hand_written_entry_counts_its_grace_from_its_rising() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        fs::write(
            &path,
            r#"[{"node_id":"term:t1","handle":"t1","original_node_id":"term:old","risen_at_ms":100000}]"#,
        )
        .unwrap();
        let mut risings = Risings::load(path);
        let grace = 100_000 + PRUNE_GRACE_MS;
        assert!(risings.prune_gone(&polled(&["other"], grace)).is_empty());
        assert_eq!(risings.prune_gone(&polled(&["other"], grace + 1)).len(), 1);
    }

    /// An entry written by another process shows up, and isn't lost to a later save.
    #[test]
    fn a_file_changed_elsewhere_is_reread_before_saving() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        let mut risings = Risings::load(path.clone());
        risings.mark(entry("t1", 1)).unwrap();

        let mut other = Risings::load(path.clone());
        other.mark(entry("t2", 2)).unwrap();
        // Filesystem clocks can be coarse: make the change visible.
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + std::time::Duration::from_secs(5))
            .unwrap();

        risings.prune_gone(&data(&["t1", "t2"]));
        assert!(risings.is_risen(&NodeId::terminal("t2")));
        risings.mark(entry("t3", 3)).unwrap();
        assert_eq!(Risings::load(path).entries().len(), 3);
    }

    #[test]
    fn agents_whose_terminal_closed_are_dropped_on_a_clean_poll_only() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        let mut risings = Risings::load(path.clone());
        risings.mark(entry("t1", 1)).unwrap();
        risings.mark(entry("t2", 1)).unwrap();

        let mut failed = data(&["t1"]);
        failed.errors.push("terminal list: timeout".into());
        assert!(risings.prune_gone(&failed).is_empty());
        assert!(
            risings.prune_gone(&data(&[])).is_empty(),
            "no terminals proves nothing"
        );

        let gone = risings.prune_gone(&data(&["t1", "other"]));
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].handle, "t2");
        let kept = Risings::load(path);
        let handles: Vec<&str> = kept.entries().iter().map(|e| e.handle.as_str()).collect();
        assert_eq!(handles, ["t1"]);
    }

    #[test]
    fn the_caption_names_both_days() {
        let mut risen = entry("t1", 0);
        // 2026-11-13 12:00 and 2026-10-02 12:00 UTC.
        risen.risen_at_ms = 1_794_571_200_000;
        risen.died_at_ms = 1_790_942_400_000;
        assert_eq!(
            risen.caption_in(&TimeZone::UTC),
            "Risen 13 Nov · was closed 2 Oct"
        );
        risen.died_at_ms = 0;
        assert_eq!(risen.caption_in(&TimeZone::UTC), "Risen 13 Nov");
    }
}
