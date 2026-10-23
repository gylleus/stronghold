//! The notification inbox: every notification the dispatcher accepted, newest last, with
//! read/unread state. Saved to `<data dir>/notifications.json` so it survives restarts.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Source;
use super::settings::Severity;

/// File the inbox is saved to, in the data dir.
pub const HISTORY_FILE: &str = "notifications.json";
/// Most entries kept; the oldest go first.
pub const MAX_ENTRIES: usize = 200;

/// One notification in the inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// When it last arrived (a collapsed duplicate moves it).
    pub at_ms: i64,
    pub first_at_ms: i64,
    pub source: Source,
    pub severity: Severity,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_badge: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What a click selects: a node id, a terminal handle or a PR URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Who raised it, for rate limits and duplicates (an agent's terminal handle or pane key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    /// The agent's name when it was raised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    /// How many identical notifications were collapsed into this one.
    #[serde(default = "one")]
    pub count: u32,
    #[serde(default)]
    pub read: bool,
}

impl Entry {
    pub fn display_title(&self) -> String {
        match &self.report_badge {
            Some(badge) => format!(
                "{} {}",
                badge,
                self.agent_label
                    .as_deref()
                    .and_then(crate::model::label::display_label)
                    .unwrap_or("Dwarf")
            ),
            None => self.title.clone(),
        }
    }

    fn repair_report_title(&mut self) {
        if self.report_badge.is_none() && matches!(self.source, Source::Agent | Source::Review) {
            self.report_badge =
                super::agent::legacy_report_badge(&self.title, self.sender.as_deref())
                    .map(str::to_owned);
        }
        if let Some(badge) = &self.report_badge {
            self.title = badge.clone();
            self.agent_label = Some(
                self.agent_label
                    .as_deref()
                    .filter(|label| Some(*label) != self.sender.as_deref())
                    .and_then(crate::model::label::display_label)
                    .unwrap_or("Dwarf")
                    .into(),
            );
        }
    }
}

fn one() -> u32 {
    1
}

/// The inbox, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct History {
    entries: Vec<Entry>,
    next_id: u64,
    /// Bumped on every change, so views know when to rebuild.
    generation: u64,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    next_id: u64,
    entries: Vec<Entry>,
}

impl History {
    /// `<data dir>/notifications.json`; `None` in unit tests so they never touch the real file.
    pub fn default_path() -> Option<PathBuf> {
        if cfg!(test) {
            return None;
        }
        Some(crate::claude::hook::data_dir().join(HISTORY_FILE))
    }

    /// The saved inbox; empty when the file is missing or unreadable.
    pub fn load(path: &Path) -> Self {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    log::warn!("notifications {}: {e}", path.display());
                }
                return Self::default();
            }
        };
        match serde_json::from_str::<Saved>(&text) {
            Ok(saved) => {
                let max_id = saved.entries.iter().map(|e| e.id).max().unwrap_or(0);
                let mut history = Self {
                    entries: saved.entries,
                    next_id: saved.next_id.max(max_id + 1),
                    generation: 0,
                };
                for entry in &mut history.entries {
                    entry.repair_report_title();
                }
                history.trim();
                history
            }
            Err(e) => {
                log::warn!(
                    "notifications {}: unreadable, starting empty: {e}",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Writes the inbox (0600) through a temporary file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        let saved = Saved {
            version: 1,
            next_id: self.next_id,
            entries: self.entries.clone(),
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

    /// Every entry, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Refresh report names after a poll, including legacy entries loaded before the snapshot.
    pub fn resolve_report_labels(&mut self, snapshot: &crate::model::ClanSnapshot) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            if entry.report_badge.is_none() {
                continue;
            }
            let node = entry
                .target
                .as_deref()
                .and_then(|id| snapshot.node(&crate::model::NodeId(id.into())))
                .or_else(|| {
                    snapshot.agent_nodes().find(|node| {
                        node.terminal_handle.is_some() && node.terminal_handle == entry.sender
                    })
                });
            if let Some(label) = node.and_then(|n| crate::model::label::display_label(&n.label))
                && entry.agent_label.as_deref() != Some(label)
            {
                entry.agent_label = Some(label.into());
                changed = true;
            }
        }
        if changed {
            self.generation += 1;
        }
        changed
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.generation += 1;
        self.entries.iter_mut().find(|e| e.id == id)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn unread(&self) -> usize {
        self.entries.iter().filter(|e| !e.read).count()
    }

    /// Adds `entry` under a fresh id (its own id is replaced) and returns the id.
    pub fn push(&mut self, mut entry: Entry) -> u64 {
        self.next_id = self.next_id.max(1);
        entry.id = self.next_id;
        self.next_id += 1;
        self.entries.push(entry);
        self.trim();
        self.generation += 1;
        self.next_id - 1
    }

    fn trim(&mut self) {
        let excess = self.entries.len().saturating_sub(MAX_ENTRIES);
        self.entries.drain(..excess);
    }

    /// Marks the entries `pick` chooses read; returns how many changed.
    pub fn mark_read_where(&mut self, mut pick: impl FnMut(&Entry) -> bool) -> usize {
        let mut changed = 0;
        for e in self.entries.iter_mut().filter(|e| !e.read) {
            if pick(e) {
                e.read = true;
                changed += 1;
            }
        }
        if changed > 0 {
            self.generation += 1;
        }
        changed
    }

    pub fn mark_read(&mut self, id: u64) -> bool {
        self.mark_read_where(|e| e.id == id) > 0
    }

    pub fn mark_all_read(&mut self) -> usize {
        self.mark_read_where(|_| true)
    }

    /// Deletes entry `id`; returns whether it was there.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        let removed = self.entries.len() < before;
        if removed {
            self.generation += 1;
        }
        removed
    }

    pub fn clear(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            self.generation += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn entry(title: &str, at_ms: i64) -> Entry {
        Entry {
            id: 0,
            at_ms,
            first_at_ms: at_ms,
            source: Source::Agent,
            severity: Severity::Warn,
            title: title.into(),
            message: "m".into(),
            url: None,
            target: Some("term_a".into()),
            sender: Some("term_a".into()),
            agent_label: Some("fix-login".into()),
            report_badge: None,
            count: 1,
            read: false,
        }
    }

    #[test]
    fn legacy_report_titles_are_repaired_and_follow_the_resolved_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut history = History::default();
        let mut old = entry("✓ term_old", 1);
        old.source = Source::Agent;
        old.sender = Some("term_old".into());
        old.agent_label = Some("Envoy DM scope fix".into());
        history.push(old);
        let mut unresolved = entry("! term_gone", 2);
        unresolved.source = Source::Agent;
        unresolved.agent_label = Some("term_gone".into());
        history.push(unresolved);
        history.push(entry("A custom alert", 3));
        history.save(&path).unwrap();
        let mut loaded = History::load(&path);
        assert_eq!(loaded.entries()[0].title, "✓");
        assert_eq!(loaded.entries()[0].display_title(), "✓ Envoy DM scope fix");
        assert_eq!(loaded.entries()[1].display_title(), "! Dwarf");
        assert_eq!(loaded.entries()[2].display_title(), "A custom alert");
        let snapshot = crate::model::ClanSnapshot::build(
            &crate::clan::ClanData {
                terminals: vec![crate::orca::Terminal {
                    handle: "term_old".into(),
                    title: Some("New objective".into()),
                    connected: true,
                    agent_identity: Some(crate::orca::AgentIdentity::Claude),
                    ..Default::default()
                }],
                ..Default::default()
            },
            4,
        );
        assert!(loaded.resolve_report_labels(&snapshot));
        assert!(!loaded.resolve_report_labels(&snapshot));
        assert_eq!(loaded.entries()[0].display_title(), "✓ New objective");
        loaded.save(&path).unwrap();
        assert_eq!(History::load(&path).entries(), loaded.entries());
    }

    #[test]
    fn ids_are_fresh_and_the_oldest_go_first() {
        let mut h = History::default();
        let a = h.push(entry("a", 1));
        let b = h.push(entry("b", 2));
        assert_eq!((a, b), (1, 2));
        for i in 0..MAX_ENTRIES {
            h.push(entry("x", i as i64));
        }
        assert_eq!(h.entries().len(), MAX_ENTRIES);
        assert!(h.get(a).is_none() && h.get(b).is_none());
        assert_eq!(h.entries().last().unwrap().id, (MAX_ENTRIES + 2) as u64);
    }

    #[test]
    fn read_state_changes_and_counts() {
        let mut h = History::default();
        let a = h.push(entry("a", 1));
        h.push(entry("b", 2));
        assert_eq!(h.unread(), 2);
        let generation = h.generation();
        assert!(h.mark_read(a));
        assert!(!h.mark_read(a), "already read");
        assert!(h.generation() > generation);
        assert_eq!(h.unread(), 1);
        assert_eq!(h.mark_all_read(), 1);
        assert_eq!(h.unread(), 0);
        h.clear();
        assert!(h.entries().is_empty());
    }

    #[test]
    fn a_removed_entry_leaves_the_unread_count_and_stays_gone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut h = History::default();
        let a = h.push(entry("a", 1));
        let b = h.push(entry("b", 2));
        let generation = h.generation();
        assert!(h.remove(a));
        assert!(h.generation() > generation);
        assert!(!h.remove(a), "already gone");
        assert_eq!(h.unread(), 1);
        assert!(h.get(a).is_none());
        h.save(&path).unwrap();
        let mut loaded = History::load(&path);
        assert_eq!(
            loaded.entries().iter().map(|e| e.id).collect::<Vec<_>>(),
            [b]
        );
        assert_eq!(loaded.unread(), 1);
        assert_eq!(loaded.push(entry("c", 3)), 3, "a removed id is not reused");
    }

    #[test]
    fn saved_inbox_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(HISTORY_FILE);
        let mut h = History::default();
        let a = h.push(entry("a", 1));
        let mut b = entry("b", 2);
        b.url = Some("https://example.com".into());
        h.push(b);
        h.mark_read(a);
        h.save(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = History::load(&path);
        assert_eq!(loaded.entries(), h.entries());
        let mut loaded = loaded;
        assert_eq!(
            loaded.push(entry("c", 3)),
            3,
            "ids continue after a restart"
        );

        fs::write(&path, "not json").unwrap();
        assert!(History::load(&path).entries().is_empty());
        assert!(
            History::load(&dir.path().join("missing.json"))
                .entries()
                .is_empty()
        );
    }
}
