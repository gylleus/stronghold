//! Archive in place. The manifest is the recovery record: once marked, a
//! remaining soul is unfinished deletion, never an invitation to recapture.
mod checks;
mod stats;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

use super::{ArchiveStats, Graveyard, IndexEntry, Manifest, cli, store};

const AGE: i64 = 14 * 86_400_000;
const ENABLED: &str = "daily-archive-v1";

struct Candidate {
    entry: IndexEntry,
    dir: PathBuf,
    manifest: Manifest,
    bytes: u64,
    fingerprint: String,
}

#[derive(Default)]
pub(super) struct Plan {
    moves: Vec<Candidate>,
    held: BTreeMap<&'static str, usize>,
    digest: String,
}

impl Plan {
    pub(super) fn print(&self) {
        let mut bytes = 0;
        for c in &self.moves {
            bytes += c.bytes;
            let reason = if c.manifest.archived_at_ms.is_some() {
                "finish interrupted archive"
            } else {
                "14 days elapsed, checks clear"
            };
            // Character names only. A label or summary can contain private task details.
            let name = c
                .entry
                .name
                .as_deref()
                .filter(|n| super::epitaph::plausible_name(n))
                .unwrap_or("Unnamed dwarf");
            println!(
                "{}  {name}  {} ({} bytes)  {reason}  {}",
                super::epitaph::local_time(c.entry.died_at_ms),
                cli::mb(c.bytes),
                c.bytes,
                c.entry.ghost_id.escape_default()
            );
        }
        for (reason, n) in &self.held {
            println!("Stay  {n}  {reason}");
        }
        println!(
            "Would archive {} dwarves, {} ({} bytes). Deletion is final.",
            self.moves.len(),
            cli::mb(bytes),
            bytes
        );
        println!("plan_digest {}", self.digest);
    }
}

impl Graveyard {
    pub(super) fn archive_plan(&self, now: i64, data: &Path) -> Result<Plan> {
        let mut checks = checks::Checks::load(data).map_err(|_| {
            anyhow::anyhow!("could not verify live, parked and risen dwarves or repos")
        })?;
        self.plan(now, |m| checks.hold(m))
    }

    fn plan(
        &self,
        now: i64,
        mut hold: impl FnMut(&Manifest) -> Option<&'static str>,
    ) -> Result<Plan> {
        let mut plan = Plan::default();
        let mut digest = Sha256::new();
        digest.update(b"stronghold-catacombs-v1");
        let root = self.root.canonicalize()?;
        ensure!(
            !self.root.is_symlink()
                && !root
                    .components()
                    .any(|part| part.as_os_str() == ".claude" || part.as_os_str() == ".codex"),
            "unsafe graveyard root"
        );
        ensure!(
            fs::symlink_metadata(root.join(store::INDEX_FILE))?.is_file(),
            "unsafe graveyard index"
        );
        digest.update(root.as_os_str().as_encoded_bytes());
        for entry in self.list()? {
            let reason = if entry.pinned {
                "pinned"
            } else if entry.died_at_ms <= 0 || now.saturating_sub(entry.died_at_ms) < AGE {
                "recent or unknown death"
            } else {
                match self.candidate(&entry) {
                    Ok(None) => continue, // already finished
                    Err(_) => "inconsistent or unreadable records",
                    Ok(Some(c)) => {
                        if !idle(&self.root, &entry.ghost_id) {
                            "summoning or consulting"
                        } else if let Some(reason) = hold(&c.manifest) {
                            reason
                        } else {
                            digest.update(c.fingerprint.as_bytes());
                            plan.moves.push(c);
                            continue;
                        }
                    }
                }
            };
            *plan.held.entry(reason).or_default() += 1;
        }
        plan.digest = format!("{:x}", digest.finalize());
        Ok(plan)
    }

    fn candidate(&self, entry: &IndexEntry) -> Result<Option<Candidate>> {
        let dir = self.ghost_dir(entry)?.context("missing ghost")?;
        ensure!(dir == self.root.canonicalize()?.join(&entry.dir));
        let path = dir.join("manifest.json");
        ensure!(fs::symlink_metadata(&path)?.is_file());
        let raw = fs::read(path)?;
        // A missing pin is accepted by the general reader for compatibility.
        // Destructive operations require an explicit false in both records.
        let value: serde_json::Value = serde_json::from_slice(&raw)?;
        ensure!(value["pinned"] == false && !entry.pinned);
        let m: Manifest = serde_json::from_value(value)?;
        ensure!(
            m.ghost_id == entry.ghost_id
                && m.schema == super::manifest::SCHEMA
                && m.death.at_ms == entry.died_at_ms
                && m.orca.node_id == entry.node_id
        );
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(entry)?);
        hash.update(&raw);
        let soul = dir.join("soul");
        let present = match fs::symlink_metadata(&soul) {
            Ok(meta) => {
                ensure!(meta.is_dir());
                true
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
        };
        if m.archived_at_ms.is_some() {
            ensure!(m.stats.is_some() && !m.soul_kept);
            if !present && *entry == IndexEntry::of(&m, &entry.dir) {
                return Ok(None);
            }
        } else {
            ensure!(entry.archived_at_ms.is_none() && m.soul_kept == entry.soul_kept);
        }
        let bytes = if present {
            inventory(&soul, &mut hash)?
        } else {
            0
        };
        if m.archived_at_ms.is_none() {
            ensure!(bytes == m.soul_bytes && (bytes > 0) == m.soul_kept);
        }
        Ok(Some(Candidate {
            entry: entry.clone(),
            dir,
            manifest: m,
            bytes,
            fingerprint: format!("{:x}", hash.finalize()),
        }))
    }

    /// The expensive stats pass holds no global lock. Rebuild the whole plan
    /// afterwards, before committing even the first dwarf.
    pub(super) fn archive(&self, now: i64, data: &Path, approved: &str) -> Result<usize> {
        let plan = self.archive_plan(now, data)?;
        self.apply(plan, approved, || self.archive_plan(now, data))
    }

    fn apply(
        &self,
        plan: Plan,
        approved: &str,
        refresh: impl FnOnce() -> Result<Plan>,
    ) -> Result<usize> {
        ensure!(
            approved == plan.digest,
            "archive plan changed, run --dry-run again"
        );
        if plan.moves.is_empty() {
            return Ok(0);
        }
        let measurements: Vec<_> = plan
            .moves
            .iter()
            .map(|c| {
                c.manifest
                    .stats
                    .filter(|_| c.manifest.archived_at_ms.is_some())
                    .or_else(|| stats::count(&c.dir, &c.manifest).ok())
            })
            .collect();
        let current = refresh()?;
        ensure!(
            current.digest == approved,
            "archive plan changed during counting, run --dry-run again"
        );
        let _locks = current
            .moves
            .iter()
            .map(|c| store::try_summon_lock(&self.root, &c.entry.ghost_id)?.context("ghost in use"))
            .collect::<Result<Vec<_>>>()?;
        let _lock = store::lock_ghosts(&self.root)?;
        let entries = self.list()?;
        for c in &current.moves {
            ensure!(
                entries.contains(&c.entry)
                    && self
                        .candidate(&c.entry)?
                        .is_some_and(|now| now.fingerprint == c.fingerprint),
                "archive plan changed"
            );
        }
        let mut count = 0;
        let total = current.moves.len();
        for (c, stats) in current.moves.into_iter().zip(measurements) {
            let Some(stats) = stats else { continue };
            if self.mark(&c, stats).is_ok() && remove_soul(&c.dir).is_ok() {
                count += 1;
            }
        }
        ensure!(
            count == total,
            "archived {count} of {total}, retry with a fresh dry run"
        );
        store::write_private(&self.root.join(ENABLED), approved.as_bytes())?;
        Ok(count)
    }

    fn mark(&self, c: &Candidate, stats: ArchiveStats) -> Result<()> {
        let mut m = c.manifest.clone();
        m.archived_at_ms
            .get_or_insert_with(crate::control::server::now_ms);
        m.stats = Some(stats);
        m.soul_kept = false;
        m.soul_bytes = 0;
        // Don't regenerate a historical epitaph or eulogy. Sync the rename
        // before the durable index append, and only then allow deletion.
        store::write_private(
            &c.dir.join("manifest.json"),
            &serde_json::to_vec_pretty(&m)?,
        )?;
        File::open(&c.dir)?.sync_all()?;
        self.index().append(&IndexEntry::of(&m, &c.entry.dir))
    }

    pub(super) fn daily_enabled(&self) -> bool {
        let path = self.root.join(ENABLED);
        fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            && fs::read(path).is_ok_and(|v| v.len() == 64 && v.iter().all(u8::is_ascii_hexdigit))
    }

    pub(super) fn daily_archive(&self, now: i64, data: &Path) -> Result<usize> {
        if !self.daily_enabled() {
            return Ok(0);
        }
        let plan = self.archive_plan(now, data)?;
        let approved = plan.digest.clone();
        self.apply(plan, &approved, || self.archive_plan(now, data))
    }
}

/// A read-only probe. The commit acquires and holds the corresponding locks.
fn idle(root: &Path, id: &str) -> bool {
    match File::open(root.join(store::summon_file(id))) {
        Ok(file) => file.try_lock().is_ok(),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

fn inventory(dir: &Path, hash: &mut Sha256) -> Result<u64> {
    let mut files = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    files.sort_by_key(|e| e.file_name());
    let mut bytes = 0;
    for file in files {
        let meta = file.metadata()?;
        hash.update(file.path().as_os_str().as_encoded_bytes());
        if meta.is_dir() {
            bytes += inventory(&file.path(), hash)?;
        } else {
            ensure!(meta.is_file());
            hash.update(meta.len().to_le_bytes());
            hash.update(
                meta.modified()?
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos()
                    .to_le_bytes(),
            );
            bytes += meta.len();
        }
    }
    Ok(bytes)
}

fn remove_soul(dir: &Path) -> Result<()> {
    let soul = dir.join("soul");
    if soul.try_exists()? {
        ensure!(soul.canonicalize()? == soul);
        fs::remove_dir_all(soul)?;
    }
    Ok(())
}
