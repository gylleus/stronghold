//! How long souls are kept (Karl's decision, 2026-11-13): 180 days, within a 10 GB cap.
//! Pruning deletes only `soul/`; the manifest, epitaph, eulogy and index entry stay, so a
//! séance still works. Pinned ghosts are never pruned.

use anyhow::Result;

use super::{Graveyard, IndexEntry, drop_soul, store};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Souls of dwarves dead longer than this are pruned.
    pub soul_max_age_ms: i64,
    /// Then the oldest souls are pruned until the kept ones fit.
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
            let dir = self.ghost_dir(entry)?;
            let mut manifest = super::read_manifest(&dir)?;
            drop_soul(&dir, &mut manifest)?;
            self.save(&dir, &entry.dir, &manifest)?;
            total = total.saturating_sub(entry.soul_bytes);
            pruned.freed_bytes += entry.soul_bytes;
            pruned.ghosts.push(entry.ghost_id.clone());
        }
        Ok(pruned)
    }
}
