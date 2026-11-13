//! Risen dwarves: agents summoned back from the graveyard. A risen dwarf runs in a new terminal,
//! so it has a new node id; this overlay links that id to the dwarf it was, so the hold draws it
//! with its old face, undead.
//!
//! The risen set lives in `<data dir>/risen.json`, keyed by the new node id (`term:<handle>`),
//! like [`crate::park`]'s `parked.json`, so it survives restarts. Another process may write the
//! file; it is reread when it changes. An entry whose terminal is gone is dropped.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::clan::ClanData;
use crate::model::NodeId;

/// The risen set's file in the data dir.
pub const FILE: &str = "risen.json";

/// One risen agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RisenAgent {
    /// The new node, `term:<handle>`.
    pub node_id: String,
    pub handle: String,
    /// The ghost it was summoned from, in the graveyard.
    pub ghost_id: String,
    /// The node it was before it died; seeds its face.
    pub original_node_id: String,
    /// Its character name.
    pub name: String,
    pub label: String,
    pub risen_at_ms: i64,
    pub died_at_ms: i64,
}

impl RisenAgent {
    /// "Risen 13 Nov · was closed 2 Oct", in local time.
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
        format!(
            "Risen {} · was closed {}",
            day(self.risen_at_ms),
            day(self.died_at_ms)
        )
    }
}

/// The risen agents, mirrored to [`FILE`].
#[derive(Debug, Default)]
pub struct Risings {
    path: Option<PathBuf>,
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
            path: Some(path),
        }
    }

    /// Rereads the file if something else changed it since it was last read or written.
    pub fn refresh(&mut self) {
        let Some(path) = &self.path else { return };
        let now = modified(path);
        if now != self.modified {
            self.entries = read(path);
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
    pub fn mark(&mut self, entry: RisenAgent) {
        self.refresh();
        self.entries.retain(|e| e.node_id != entry.node_id);
        self.entries.push(entry);
        self.save();
    }

    /// Rereads a changed file, then drops agents whose terminal is no longer in a clean poll's
    /// terminal list, and returns them. A poll with errors or no terminals at all proves
    /// nothing and drops none.
    pub fn prune_gone(&mut self, data: &ClanData) -> Vec<RisenAgent> {
        self.refresh();
        if !data.errors.is_empty() || data.terminals.is_empty() {
            return Vec::new();
        }
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| !data.terminals.iter().any(|t| t.handle == e.handle));
        self.entries = kept;
        if !gone.is_empty() {
            self.save();
        }
        gone
    }

    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write(path, &self.entries) {
            log::warn!("{}: {e}", path.display());
        }
        self.modified = modified(path);
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn read(path: &Path) -> Vec<RisenAgent> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write(path: &Path, entries: &[RisenAgent]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(entries).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::orca::Terminal;

    fn entry(handle: &str, risen_at_ms: i64) -> RisenAgent {
        RisenAgent {
            node_id: NodeId::terminal(handle).to_string(),
            handle: handle.into(),
            ghost_id: format!("ghost-{handle}"),
            original_node_id: format!("term:old-{handle}"),
            name: "Grimdok Coalbeard".into(),
            label: format!("dwarf {handle}"),
            risen_at_ms,
            died_at_ms: 1,
        }
    }

    fn data(handles: &[&str]) -> ClanData {
        ClanData {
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
        risings.mark(entry("t1", 5));
        risings.mark(entry("t2", 6));
        risings.mark(entry("t1", 7));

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

    /// An entry written by another process shows up, and isn't lost to a later save.
    #[test]
    fn a_file_changed_elsewhere_is_reread_before_saving() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        let mut risings = Risings::load(path.clone());
        risings.mark(entry("t1", 1));

        let mut other = Risings::load(path.clone());
        other.mark(entry("t2", 2));
        // Filesystem clocks can be coarse: make the change visible.
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + std::time::Duration::from_secs(5))
            .unwrap();

        risings.prune_gone(&data(&["t1", "t2"]));
        assert!(risings.is_risen(&NodeId::terminal("t2")));
        risings.mark(entry("t3", 3));
        assert_eq!(Risings::load(path).entries().len(), 3);
    }

    #[test]
    fn agents_whose_terminal_closed_are_dropped_on_a_clean_poll_only() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(FILE);
        let mut risings = Risings::load(path.clone());
        risings.mark(entry("t1", 1));
        risings.mark(entry("t2", 1));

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
        assert_eq!(Risings::load(path).entries(), &[entry("t1", 1)]);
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
    }
}
