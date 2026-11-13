//! Pruning deletes only `soul/`; the manifest, epitaph and index entry stay, so a séance still
//! works. Pinned ghosts are never pruned.

use std::fs;

use anyhow::Result;

use super::{Graveyard, IndexEntry, drop_soul, store};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Souls of dwarves dead longer than this are pruned.
    pub soul_max_age_ms: i64,
    /// Then the oldest unpinned souls are pruned while the kept total exceeds this.
    pub soul_cap_bytes: u64,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            soul_max_age_ms: 180 * DAY_MS,
            soul_cap_bytes: 10_000_000_000,
        }
    }
}

/// What a prune removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pruned {
    pub ghosts: Vec<String>,
    pub freed_bytes: u64,
    /// Ghosts that could not be pruned, with why; the rest went ahead.
    pub failed: Vec<String>,
}

impl Graveyard {
    /// Prunes souls past `policy`'s age, then the oldest unpinned ones while the kept souls
    /// exceed its cap.
    pub fn prune(&self, now_ms: i64, policy: &RetentionPolicy) -> Result<Pruned> {
        let mut pruned = Pruned::default();
        if !self.root.exists() {
            return Ok(pruned);
        }
        let _lock = store::lock_ghosts(&self.root)?;
        let mut kept: Vec<IndexEntry> = self.list()?.into_iter().filter(|e| e.soul_kept).collect();
        kept.sort_by_key(|e| e.died_at_ms);
        let mut total: u64 = kept.iter().map(|e| e.soul_bytes).sum();
        for entry in kept.iter().filter(|e| !e.pinned) {
            let too_old = now_ms - entry.died_at_ms > policy.soul_max_age_ms;
            if !too_old && total <= policy.soul_cap_bytes {
                continue;
            }
            // A folder deleted by hand has no soul left to prune; the index learns that.
            if fs::symlink_metadata(store::inside(&self.root, &entry.dir)?).is_err() {
                self.index().append(&IndexEntry {
                    soul_kept: false,
                    soul_bytes: 0,
                    ..entry.clone()
                })?;
                total = total.saturating_sub(entry.soul_bytes);
                pruned.ghosts.push(entry.ghost_id.clone());
                continue;
            }
            let result = self.ghost_dir(entry).and_then(|dir| {
                let mut manifest = super::read_manifest(&dir)?;
                drop_soul(&dir, &mut manifest)?;
                self.save(&dir, &entry.dir, &manifest)
            });
            if let Err(e) = result {
                pruned.failed.push(format!("{}: {e:#}", entry.ghost_id));
                continue;
            }
            total = total.saturating_sub(entry.soul_bytes);
            pruned.freed_bytes += entry.soul_bytes;
            pruned.ghosts.push(entry.ghost_id.clone());
        }
        Ok(pruned)
    }
}
