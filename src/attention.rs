//! The user's persisted priority line, independent of an agent's reported state.

use std::{fs, io, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::clan::ClanData;
use crate::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};

pub const FILE: &str = "attention-queue.json";
pub const ROOM: &str = "Audience";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub node_id: String,
    pub handle: String,
    pub label: String,
    pub slot: u8,
    pub queued_at_ms: i64,
}

pub fn eligible(node: &Node) -> bool {
    node.live
        && node.terminal_handle.is_some()
        && !matches!(node.kind, NodeKind::King | NodeKind::Subagent)
        && !node.is_parked()
        && !matches!(node.state, NodeState::Done | NodeState::Failed)
}

#[derive(Debug, Default)]
pub struct AttentionQueue {
    path: Option<PathBuf>,
    entries: Vec<Entry>,
}

impl AttentionQueue {
    pub fn default_path() -> PathBuf {
        crate::claude::hook::data_dir().join(FILE)
    }

    pub fn load(path: PathBuf) -> Self {
        let mut entries: Vec<Entry> = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        entries.retain(|e| (1..=9).contains(&e.slot));
        entries.sort_by_key(|e| (e.slot, e.queued_at_ms));
        Self {
            path: Some(path),
            entries,
        }
    }

    /// Front first; ties within a slot keep their enqueue order.
    pub fn ordered_entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn get(&self, id: &NodeId) -> Option<&Entry> {
        self.entries.iter().find(|e| e.node_id == id.as_str())
    }

    /// A slot shortcut toggles membership; zero is the explicit leave command.
    pub fn toggle_slot(&mut self, node: &Node, slot: u8, now_ms: i64) -> bool {
        if slot == 0 || self.get(&node.id).is_some_and(|e| e.slot == slot) {
            self.remove(&node.id)
        } else {
            self.enqueue(node, slot, now_ms)
        }
    }

    pub fn enqueue(&mut self, node: &Node, slot: u8, now_ms: i64) -> bool {
        if !(1..=9).contains(&slot)
            || !eligible(node)
            || self.get(&node.id).is_some_and(|e| e.slot == slot)
        {
            return false;
        }
        // A clock rollback or two presses in one millisecond must still append.
        let queued_at_ms = self
            .entries
            .iter()
            .map(|e| e.queued_at_ms)
            .max()
            .map_or(now_ms, |last| now_ms.max(last.saturating_add(1)));
        self.entries.retain(|e| e.node_id != node.id.as_str());
        self.entries.push(Entry {
            node_id: node.id.to_string(),
            handle: node.terminal_handle.clone().unwrap_or_default(),
            label: node.label.clone(),
            slot,
            queued_at_ms,
        });
        self.entries.sort_by_key(|e| (e.slot, e.queued_at_ms));
        self.save();
        true
    }

    pub fn remove(&mut self, id: &NodeId) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.node_id != id.as_str());
        self.save_if_changed(before)
    }

    /// An absent, failed or empty poll proves nothing about saved terminals.
    pub fn reconcile(&mut self, data: Option<&ClanData>, snapshot: &ClanSnapshot) -> bool {
        let Some(data) = data.filter(|d| d.errors.is_empty() && !d.terminals.is_empty()) else {
            return false;
        };
        let before = self.entries.len();
        self.entries.retain(|e| {
            data.terminals.iter().any(|t| t.handle == e.handle)
                && snapshot
                    .node(&NodeId(e.node_id.clone()))
                    .is_none_or(eligible)
        });
        self.save_if_changed(before)
    }

    fn save_if_changed(&self, before: usize) -> bool {
        let changed = self.entries.len() != before;
        if changed {
            self.save();
        }
        changed
    }

    fn save(&self) {
        if let Some(path) = &self.path
            && let Err(error) = self.write(path)
        {
            log::warn!("{}: {error}", path.display());
        }
    }

    fn write(&self, path: &std::path::Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(&self.entries).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests;
