//! UI hiding is independent of every source's acknowledgement or delivery state.
use super::needs::NeedsItem;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::Path};

pub const FILE: &str = "needs-dismissals.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dismissals(BTreeMap<String, String>);

impl Dismissals {
    pub fn load(path: &Path) -> io::Result<Self> {
        crate::envoy::inbox::load(path)
    }

    pub fn contains(&self, item: &NeedsItem) -> bool {
        self.matches(&item.key, &item.revision)
    }

    pub fn matches(&self, key: &str, revision: &str) -> bool {
        self.0.get(key).is_some_and(|r| r == revision)
    }

    /// Commit the file before changing the view; a failed write leaves the item visible.
    pub fn dismiss(&mut self, path: &Path, item: &NeedsItem) -> io::Result<()> {
        let mut next = self.clone();
        next.0.insert(item.key.clone(), item.revision.clone());
        crate::envoy::inbox::save(path, &next)?;
        *self = next;
        Ok(())
    }

    pub fn undo(&mut self, path: &Path, item: &NeedsItem) -> io::Result<()> {
        let mut next = self.clone();
        if next.contains(item) {
            next.0.remove(&item.key);
        }
        crate::envoy::inbox::save(path, &next)?;
        *self = next;
        Ok(())
    }
}
