//! Burials around a worktree removal. Before the worktree goes, every dwarf that ran in it gets
//! a `worktree_removed` certificate, held until the removal is known to have happened. Runs in
//! the app and in the MCP process, so it only appends to the queue.

use std::collections::BTreeSet;
use std::path::Path;

use super::manifest::Cause;
use super::queue::{Entry, Queue, State};
use super::reconcile::{self, Pane};
use super::{DeathCertificate, Graveyard};
use crate::claude::hook::{SESSION_MAP_FILE, hook_records};
use crate::codex::rollouts::in_worktree;

/// The worktree about to be removed.
#[derive(Debug)]
pub struct Removing<'a> {
    pub path: &'a str,
    pub orca_id: &'a str,
    pub branch: Option<&'a str>,
    pub archive: Option<&'a str>,
}

/// The session-map panes that ran in `w`, leaving out the dedicated homes.
pub fn panes_in(data_dir: &Path, w: &Removing) -> Vec<Pane> {
    let text = std::fs::read_to_string(data_dir.join(SESSION_MAP_FILE)).unwrap_or_default();
    let mut here = BTreeSet::new();
    let records: Vec<_> = hook_records(&text)
        .inspect(|r| {
            let in_w = r.cwd.as_deref().is_some_and(|c| in_worktree(c, w.path))
                || (!w.orca_id.is_empty() && r.worktree_id.as_deref() == Some(w.orca_id));
            if in_w && let Some(key) = &r.pane_key {
                here.insert(key.clone());
            }
        })
        .collect();
    reconcile::panes(records.into_iter())
        .into_iter()
        .filter(|p| here.contains(&p.key))
        .collect()
}

/// The certificates for `panes` dying with the worktree.
fn certificates(
    w: &Removing,
    head: Option<String>,
    panes: &[Pane],
    now_ms: i64,
) -> Vec<DeathCertificate> {
    let label = super::cli::folder_name(Path::new(w.path));
    panes
        .iter()
        .map(|p| DeathCertificate {
            label: label.clone(),
            repo: crate::model::repo_of(w.path),
            worktree: Some(w.path.to_owned()),
            orca_worktree_id: Some(w.orca_id.to_owned()).filter(|i| !i.is_empty()),
            branch: w.branch.map(str::to_owned),
            head: head.clone(),
            archive: w.archive.map(str::to_owned),
            ..reconcile::pane_certificate(p, Cause::WorktreeRemoved, now_ms)
        })
        .collect()
}

/// Queues `held` certificates for those of `panes` (from [`panes_in`]) that are not live and
/// either hold a session a ghost has, which then gets the archive path, or were active since
/// the graveyard began; returns their ids for [`release`]. Best effort: a failure is logged and
/// never stops the removal.
pub fn hold(
    data_dir: &Path,
    root: Option<&Path>,
    w: &Removing,
    panes: Vec<Pane>,
    live_panes: &BTreeSet<String>,
    now_ms: i64,
) -> Vec<String> {
    let panes: Vec<Pane> = panes
        .into_iter()
        .filter(|p| !live_panes.contains(&p.key))
        .collect();
    if panes.is_empty() {
        return Vec::new();
    }
    let burying = Burying::load(data_dir, root, now_ms);
    let panes: Vec<Pane> = panes.into_iter().filter(|p| burying.holds(p)).collect();
    if panes.is_empty() {
        return Vec::new();
    }
    let head = super::embalm::head_of(w.path);
    let entries: Vec<Entry> = certificates(w, head, &panes, now_ms)
        .into_iter()
        .map(|c| Entry {
            state: State::Held,
            ..Entry::new(c, now_ms)
        })
        .collect();
    let ids = entries.iter().map(|e| e.id.clone()).collect();
    match Queue::in_dir(data_dir).push(entries) {
        Ok(_) => ids,
        Err(e) => {
            log::warn!("graveyard: certificates for {}: {e}", w.path);
            Vec::new()
        }
    }
}

/// Which dead panes a worktree removal buries: those active since the graveyard began, and
/// those holding a session a ghost already has.
pub struct Burying {
    since_ms: i64,
    buried: BTreeSet<String>,
    recovery: crate::recovery::store::Holds,
}

impl Burying {
    /// When the graveyard began and the sessions its ghosts hold; with no state yet, only panes
    /// holding a buried session qualify.
    pub fn load(data_dir: &Path, root: Option<&Path>, now_ms: i64) -> Self {
        Self {
            since_ms: reconcile::State::load(data_dir, now_ms).since_ms,
            recovery: crate::recovery::store::Holds::load(data_dir),
            buried: root
                .and_then(|r| Graveyard::open(r).ok())
                .and_then(|g| g.all_entries().ok())
                .into_iter()
                .flatten()
                .flat_map(|e| e.sessions)
                .collect(),
        }
    }

    /// Whether a removal buries `pane`, which is no longer live.
    pub fn holds(&self, pane: &Pane) -> bool {
        let cert = reconcile::pane_certificate(pane, Cause::WorktreeRemoved, pane.last_at_ms);
        !self.recovery.holds(&cert)
            && !self.recovery.retired(&cert)
            && (pane.last_at_ms >= self.since_ms
                || pane.session_ids.iter().any(|s| self.buried.contains(s)))
    }
}

/// Lets the held certificates go to burial if the worktree is gone, or settles them if it was
/// kept.
pub fn release(data_dir: &Path, ids: &[String], removed: bool, now_ms: i64) {
    if ids.is_empty() {
        return;
    }
    let release = |entries: &[Entry]| {
        entries
            .iter()
            .filter(|e| e.state == State::Held && ids.contains(&e.id))
            .map(|e| e.clone().released(removed, now_ms))
            .collect()
    };
    if let Err(e) = Queue::in_dir(data_dir).modify(release) {
        log::warn!("graveyard: releasing certificates: {e}");
    }
}
