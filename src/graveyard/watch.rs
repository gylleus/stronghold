//! The graveyard as the hold shows it, read on a background thread: the living ghosts newest
//! first, how each one ended, and the first line of each written eulogy.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime};

use crossbeam_channel::{Receiver, Sender, bounded};

use super::{Cause, EulogyState, Graveyard, IndexEntry, store};
use crate::finish::FinishOutcome;

/// How often the index is checked for changes.
const INTERVAL: Duration = Duration::from_secs(2);
/// Longest eulogy line kept.
const MAX_LINE: usize = 160;
/// The model-written eulogy in a ghost's folder.
pub const EULOGY_FILE: &str = "eulogy.md";

/// How a dwarf's life ended: its cause of death, told apart by its finish outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Finished,
    HandedOver,
    Abandoned,
    Closed,
    WorktreeRemoved,
    Vanished,
    Aging,
    Manual,
    Snapshot,
    Unknown,
}

impl Ending {
    pub fn of(cause: Cause, outcome: Option<FinishOutcome>) -> Self {
        match (cause, outcome) {
            (Cause::Finished, Some(FinishOutcome::HandedOver)) => Self::HandedOver,
            (Cause::Finished, Some(FinishOutcome::Abandoned)) => Self::Abandoned,
            (Cause::Finished, _) => Self::Finished,
            (Cause::Closed, _) => Self::Closed,
            (Cause::WorktreeRemoved, _) => Self::WorktreeRemoved,
            (Cause::Vanished, _) => Self::Vanished,
            (Cause::Aging, _) => Self::Aging,
            (Cause::Manual, _) => Self::Manual,
            (Cause::Snapshot, _) => Self::Snapshot,
            (Cause::Unknown, _) => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::HandedOver => "handed over",
            Self::Abandoned => "abandoned",
            Self::Closed => "closed",
            Self::WorktreeRemoved => "worktree removed",
            Self::Vanished => "vanished",
            Self::Aging => "buried while idle",
            Self::Manual => "buried by hand",
            Self::Snapshot => "snapshot",
            Self::Unknown => "unknown",
        }
    }
}

/// One dead dwarf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grave {
    pub entry: IndexEntry,
    pub ending: Ending,
    /// The eulogy's first line, once it is written.
    pub eulogy_line: Option<String>,
}

impl Grave {
    /// The character name, else the label.
    pub fn name(&self) -> &str {
        self.entry.name.as_deref().unwrap_or(&self.entry.label)
    }

    /// The eulogy's first line, else the summary.
    pub fn line(&self) -> &str {
        self.eulogy_line.as_deref().unwrap_or(&self.entry.summary)
    }
}

/// Every living ghost, newest death first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plot {
    pub graves: Vec<Grave>,
}

impl Plot {
    pub fn get(&self, ghost_id: &str) -> Option<&Grave> {
        self.graves.iter().find(|g| g.entry.ghost_id == ghost_id)
    }
}

/// The text of `eulogy.md` in a ghost's folder, when it has one.
pub fn eulogy(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join(EULOGY_FILE))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// The first line of prose in a eulogy, without a heading, shortened.
fn first_line(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))?;
    Some(match line.char_indices().nth(MAX_LINE) {
        Some((cut, _)) => format!("{}…", line[..cut].trim_end()),
        None => line.to_owned(),
    })
}

/// Reads the plot, reusing what `cache` read for ghosts whose index line hasn't changed, and
/// says whether every ghost's folder could be read. One that couldn't isn't cached, so the next
/// read tries it again.
fn read(graveyard: &Graveyard, cache: &mut HashMap<String, Grave>) -> anyhow::Result<(Plot, bool)> {
    let entries = graveyard.list()?;
    let mut graves = Vec::with_capacity(entries.len());
    let mut kept = HashMap::new();
    let mut whole = true;
    for entry in entries {
        let (grave, read) = match cache.remove(&entry.ghost_id) {
            Some(grave) if grave.entry == entry => (grave, true),
            _ => grave(graveyard, entry),
        };
        if read {
            kept.insert(grave.entry.ghost_id.clone(), grave.clone());
        }
        whole &= read;
        graves.push(grave);
    }
    *cache = kept;
    Ok((Plot { graves }, whole))
}

/// A grave for `entry`, from its manifest and eulogy, and whether its folder could be read; one
/// that couldn't keeps its cause and summary.
fn grave(graveyard: &Graveyard, entry: IndexEntry) -> (Grave, bool) {
    let (loaded, read) = match graveyard.load(&entry) {
        Ok(loaded) => (loaded, true),
        Err(e) => {
            log::warn!("graveyard: {e:#}");
            (None, false)
        }
    };
    let outcome = loaded
        .as_ref()
        .and_then(|(_, m)| m.death.finish.as_ref())
        .and_then(|f| f.outcome);
    let eulogy_line = match (&loaded, entry.eulogy) {
        (Some((dir, _)), EulogyState::Written) => eulogy(dir).as_deref().and_then(first_line),
        _ => None,
    };
    let grave = Grave {
        ending: Ending::of(entry.cause, outcome),
        entry,
        eulogy_line,
    };
    (grave, read)
}

/// The index file's modification time and size: what changes with every burial, pin, eulogy and
/// forget.
fn stamp(root: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(root.join(store::INDEX_FILE)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The newest [`Plot`], read on a background thread whenever the index changes.
pub struct Watch {
    rx: Receiver<Plot>,
    plot: Arc<Plot>,
}

impl Watch {
    /// Starts watching the graveyard at `root`; without one the plot stays empty.
    pub fn spawn(root: Option<PathBuf>, repaint: Box<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = bounded(1);
        let graveyard = root.and_then(|root| {
            Graveyard::open(root)
                .inspect_err(|e| log::warn!("graveyard not watched: {e:#}"))
                .ok()
        });
        if let Some(graveyard) = graveyard
            && let Err(e) = thread::Builder::new()
                .name("graveyard-watch".into())
                .spawn(move || run(&graveyard, &tx, &*repaint))
        {
            log::warn!("graveyard reader not started: {e}");
        }
        Self {
            rx,
            plot: Arc::default(),
        }
    }

    /// Takes the thread's newest read, if it sent one, and returns the plot.
    pub fn poll(&mut self) -> &Arc<Plot> {
        if let Ok(plot) = self.rx.try_recv() {
            self.plot = Arc::new(plot);
        }
        &self.plot
    }
}

fn run(graveyard: &Graveyard, tx: &Sender<Plot>, repaint: &(dyn Fn() + Send + Sync)) {
    let mut cache = HashMap::new();
    let mut seen = None;
    let mut retried = false;
    let mut last: Option<Plot> = None;
    loop {
        let now = stamp(graveyard.root());
        if seen != Some(now) {
            match read(graveyard, &mut cache) {
                Ok((plot, whole)) => {
                    // A folder caught mid-write gets one more read; one still unreadable waits
                    // for the next change to the index.
                    if whole || retried {
                        seen = Some(now);
                    }
                    retried = !whole && !retried;
                    if last.as_ref() != Some(&plot) {
                        if tx.send(plot.clone()).is_err() {
                            return;
                        }
                        repaint();
                        last = Some(plot);
                    }
                }
                Err(e) => log::warn!("graveyard: {e:#}"),
            }
        }
        thread::sleep(INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Writes a ghost's manifest and appends its index line, eulogy pending.
    fn ghost(root: &Path, id: &str, died: i64, cause: &str, outcome: Option<&str>) -> PathBuf {
        let rel = format!("2026/11/2026-11-10-{id}");
        let dir = root.join(&rel);
        fs::create_dir_all(&dir).unwrap();
        let finish = outcome.map(|o| json!({"outcome": o, "summary": "Merged."}));
        let manifest = json!({
            "schema": 1, "ghost_id": id, "name": format!("Sir {id}"), "label": id,
            "agent": "claude", "repo": "app", "worktree": {}, "orca": {"node_id": "term:t"},
            "links": {"prs": [], "beads": [], "ledger_notes": []},
            "death": {"at_ms": died, "cause": cause, "finish": finish},
            "sessions": [], "soul_kept": true, "soul_bytes": 0, "summary": "Fixed it.",
            "buried_at_ms": died, "captured_by": "test",
        });
        fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
        index(root, id, died, cause, &rel, "pending");
        dir
    }

    fn index(root: &Path, id: &str, died: i64, cause: &str, rel: &str, eulogy: &str) {
        let line = json!({
            "ghost_id": id, "name": format!("Sir {id}"), "label": id, "repo": "app",
            "branch": null, "died_at_ms": died, "cause": cause, "agent": "claude", "dir": rel,
            "soul_kept": true, "soul_bytes": 0, "pinned": false, "eulogy": eulogy,
            "summary": "Fixed it.", "node_id": "term:t",
        });
        let mut text = fs::read_to_string(root.join(store::INDEX_FILE)).unwrap_or_default();
        text.push_str(&format!("{line}\n"));
        fs::write(root.join(store::INDEX_FILE), text).unwrap();
    }

    #[test]
    fn reads_endings_and_eulogy_lines_newest_first() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let graveyard = Graveyard::open_with_home(root.clone(), None).unwrap();
        ghost(&root, "old", 1_000, "closed", None);
        let dir = ghost(&root, "new", 2_000, "finished", Some("handed_over"));
        ghost(&root, "done", 1_500, "finished", Some("done"));
        fs::write(
            dir.join(EULOGY_FILE),
            "# Here lies Sir new\n\n  Here lies Sir new, who fixed the login bug.\nMore.\n",
        )
        .unwrap();
        let mut cache = HashMap::new();
        let (plot, _) = read(&graveyard, &mut cache).unwrap();
        let ids: Vec<_> = plot
            .graves
            .iter()
            .map(|g| g.entry.ghost_id.as_str())
            .collect();
        assert_eq!(ids, ["new", "done", "old"]);
        assert_eq!(
            plot.graves
                .iter()
                .map(|g| g.ending.label())
                .collect::<Vec<_>>(),
            ["handed over", "finished", "closed"]
        );
        // The eulogy is only read once the index says it is written.
        assert_eq!(plot.get("new").unwrap().line(), "Fixed it.");
        index(
            &root,
            "new",
            2_000,
            "finished",
            "2026/11/2026-11-10-new",
            "written",
        );
        let (plot, _) = read(&graveyard, &mut cache).unwrap();
        assert_eq!(
            plot.get("new").unwrap().line(),
            "Here lies Sir new, who fixed the login bug."
        );
        assert_eq!(plot.get("new").unwrap().name(), "Sir new");
    }

    #[test]
    fn a_ghost_whose_folder_is_gone_keeps_its_cause() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let graveyard = Graveyard::open_with_home(root.clone(), None).unwrap();
        let dir = ghost(&root, "lost", 1_000, "finished", Some("abandoned"));
        fs::remove_dir_all(dir).unwrap();
        let (plot, whole) = read(&graveyard, &mut HashMap::new()).unwrap();
        assert_eq!(plot.graves[0].ending, Ending::Finished);
        assert!(whole, "a folder that is gone stays gone");
        let missing = Graveyard::open_with_home(root.join("missing"), None).unwrap();
        assert!(
            read(&missing, &mut HashMap::new())
                .unwrap()
                .0
                .graves
                .is_empty()
        );
    }

    #[test]
    fn an_unreadable_manifest_is_read_again() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let graveyard = Graveyard::open_with_home(root.clone(), None).unwrap();
        let dir = ghost(&root, "torn", 1_000, "finished", Some("handed_over"));
        let manifest = fs::read_to_string(dir.join("manifest.json")).unwrap();
        fs::write(dir.join("manifest.json"), "{").unwrap();
        let mut cache = HashMap::new();
        let (plot, whole) = read(&graveyard, &mut cache).unwrap();
        assert!(!whole);
        assert_eq!(plot.graves[0].ending, Ending::Finished);
        fs::write(dir.join("manifest.json"), manifest).unwrap();
        let (plot, whole) = read(&graveyard, &mut cache).unwrap();
        assert!(whole);
        assert_eq!(plot.graves[0].ending, Ending::HandedOver);
    }

    #[test]
    fn long_eulogy_lines_are_cut_on_a_char_boundary() {
        let line = "é".repeat(MAX_LINE + 20);
        let cut = first_line(&line).unwrap();
        assert_eq!(cut.chars().count(), MAX_LINE + 1);
        assert!(cut.ends_with('…'));
        assert_eq!(first_line("# Title only\n\n"), None);
    }
}
