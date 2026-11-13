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
#[derive(Debug, Clone, Default)]
pub struct Removing<'a> {
    pub path: &'a str,
    pub orca_id: &'a str,
    pub branch: Option<&'a str>,
    pub archive: Option<&'a str>,
}

/// The panes that ran in `w`: not live, not a dedicated home, and either holding a session a
/// ghost already has (so it gets the archive path) or active since the graveyard began (so
/// nothing older is backfilled).
pub fn panes_in(
    data_dir: &Path,
    w: &Removing,
    live_panes: &BTreeSet<String>,
    buried: &BTreeSet<String>,
    since_ms: i64,
) -> Vec<Pane> {
    let text = std::fs::read_to_string(data_dir.join(SESSION_MAP_FILE)).unwrap_or_default();
    let here: BTreeSet<String> = hook_records(&text)
        .filter(|r| {
            r.cwd.as_deref().is_some_and(|c| in_worktree(c, w.path))
                || (!w.orca_id.is_empty() && r.worktree_id.as_deref() == Some(w.orca_id))
        })
        .filter_map(|r| r.pane_key)
        .collect();
    reconcile::panes(hook_records(&text))
        .into_iter()
        .filter(|p| here.contains(&p.key) && !live_panes.contains(&p.key))
        .filter(|p| p.last_at_ms >= since_ms || p.session_ids.iter().any(|s| buried.contains(s)))
        .collect()
}

/// The certificates for `panes` dying with the worktree.
pub fn certificates(
    w: &Removing,
    head: Option<String>,
    panes: &[Pane],
    now_ms: i64,
) -> Vec<DeathCertificate> {
    panes
        .iter()
        .map(|p| DeathCertificate {
            label: Path::new(w.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| w.path.to_owned()),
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

/// Queues `held` certificates for the dwarves of `w`; returns their ids for
/// [`release`]. Best effort: a failure is logged and never stops the removal.
pub fn hold(
    data_dir: &Path,
    root: Option<&Path>,
    w: &Removing,
    live_panes: &BTreeSet<String>,
    now_ms: i64,
) -> Vec<String> {
    let buried: BTreeSet<String> = root
        .and_then(|r| Graveyard::open(r).ok())
        .and_then(|g| g.all_entries().ok())
        .into_iter()
        .flatten()
        .flat_map(|e| e.sessions)
        .collect();
    // Before the graveyard's first run nothing new is buried.
    let since = reconcile::since_ms(data_dir).unwrap_or(now_ms);
    let panes = panes_in(data_dir, w, live_panes, &buried, since);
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

/// Lets the held certificates go to burial if the worktree is gone, or settles them if it was
/// kept.
pub fn release(data_dir: &Path, ids: &[String], removed: bool, now_ms: i64) {
    if ids.is_empty() {
        return;
    }
    let queue = Queue::in_dir(data_dir);
    let entries: Vec<Entry> = queue
        .latest()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.state == State::Held && ids.contains(&e.id))
        .map(|e| Entry {
            state: if removed { State::Pending } else { State::Done },
            note: (!removed).then(|| "the worktree was kept".to_owned()),
            at_ms: now_ms,
            ..e
        })
        .collect();
    if let Err(e) = queue.update(entries) {
        log::warn!("graveyard: releasing certificates: {e}");
    }
}
