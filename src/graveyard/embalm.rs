//! The embalmer: turns queued death certificates into ghosts on a background thread, retries
//! what fails, buries deaths nobody reported (see [`super::reconcile`]) and prunes once a day.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::queue::{Entry, Queue, State};
use super::reconcile::{self, Inputs};
use super::{
    AlreadyBuried, Cause, DeathCertificate, Forgotten, GhostRef, Graveyard, OnlyHelpers,
    RetentionPolicy, Sources,
};

/// A death is buried this long after it at the earliest, so the terminal close that follows
/// the certificate lands first. Snapshots and manual burials go at once.
pub const GRACE_MS: i64 = 30_000;
/// Held by the job draining the queue, so two apps on one data dir don't bury twice.
const DRAIN_LOCK: &str = "graveyard-embalmer.lock";
/// A held entry whose worktree removal never reported back is settled after this.
const HELD_FOR_MS: i64 = 60 * 60 * 1000;
/// Attempts before an entry fails for good.
pub const MAX_ATTEMPTS: u32 = 5;
/// How often the queue is checked.
const DRAIN_EVERY: Duration = Duration::from_secs(30);
const RECONCILE_EVERY_MS: i64 = 10 * 60 * 1000;
const PRUNE_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
const GIT_DEADLINE: Duration = Duration::from_secs(2);

/// The retry delay after `attempts` failures: 1, 2, 4, then 8 minutes.
pub fn backoff_ms(attempts: u32) -> i64 {
    60_000 << attempts.saturating_sub(1).min(3)
}

/// The app's handle on the background embalming work. It never touches the disk itself:
/// certificates and cancels wait in memory for the next job, so a close never waits on the
/// queue's lock.
pub struct Embalmer {
    data_dir: PathBuf,
    last_launch: Option<Instant>,
    /// Run the next job without waiting for the interval: something was just queued.
    kicked: bool,
    running: Option<mpsc::Receiver<()>>,
    queued: Vec<Entry>,
    cancels: Vec<Cancel>,
}

/// The `closed` certificates of `handles` are cancelled: their close failed, they live on.
#[derive(Debug, Clone)]
pub struct Cancel {
    pub handles: Vec<String>,
    pub at_ms: i64,
}

impl Embalmer {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            last_launch: None,
            kicked: false,
            running: None,
            queued: Vec::new(),
            cancels: Vec::new(),
        }
    }

    /// Cancels the `closed` certificates of `handles`, whose close failed.
    pub fn cancel_closed(&mut self, handles: Vec<String>, now_ms: i64) {
        self.cancels.push(Cancel {
            handles,
            at_ms: now_ms,
        });
        self.kicked = true;
    }

    /// Queues certificates; the next job writes them.
    pub fn enqueue(&mut self, certs: Vec<DeathCertificate>, now_ms: i64) {
        if certs.is_empty() {
            return;
        }
        self.queued
            .extend(certs.into_iter().map(|c| Entry::new(c, now_ms)));
        self.kicked = true;
    }

    /// Whether a job should start now: none is running, and the interval passed or something
    /// was just queued.
    pub fn due(&mut self) -> bool {
        if let Some(done) = &self.running {
            match done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                _ => self.running = None,
            }
        }
        self.kicked
            || self
                .last_launch
                .is_none_or(|at| at.elapsed() >= DRAIN_EVERY)
    }

    /// Starts a background job with what the app sees now.
    pub fn launch(&mut self, inputs: Inputs, now_ms: i64, wake: impl FnOnce() + Send + 'static) {
        self.kicked = false;
        self.last_launch = Some(Instant::now());
        let job = Job {
            data_dir: self.data_dir.clone(),
            root: super::default_root(),
            sources: Sources::from_env(),
            inputs,
            queued: std::mem::take(&mut self.queued),
            cancels: std::mem::take(&mut self.cancels),
            now_ms,
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("graveyard".into())
            .spawn(move || {
                let report = run(&job);
                if report != Report::default() {
                    log::info!("graveyard: {report:?}");
                }
                let _ = tx.send(());
                wake();
            });
        match spawned {
            Ok(_) => self.running = Some(rx),
            Err(e) => log::warn!("graveyard: could not start the embalmer: {e}"),
        }
    }
}

/// One job's inputs.
pub struct Job {
    pub data_dir: PathBuf,
    /// `None` when there is no home directory for the default graveyard.
    pub root: Option<PathBuf>,
    pub sources: Sources,
    pub inputs: Inputs,
    /// Certificates and cancels from the app, written first.
    pub queued: Vec<Entry>,
    pub cancels: Vec<Cancel>,
    pub now_ms: i64,
}

/// What a job did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub queued: usize,
    pub buried: Vec<String>,
    pub settled: usize,
    pub retried: usize,
    pub failed: usize,
    pub pruned: usize,
}

/// Reconciles when due, drains the queue and prunes when due.
pub fn run(job: &Job) -> Report {
    let mut report = Report::default();
    let queue = Queue::in_dir(&job.data_dir);
    if !job.queued.is_empty() {
        match queue.push(job.queued.clone()) {
            Ok(n) => log::info!("graveyard: {n} death certificate(s) queued"),
            Err(e) => log::warn!("graveyard: could not queue death certificates: {e}"),
        }
    }
    for cancel in &job.cancels {
        if let Err(e) = queue.modify(|entries| cancelled(entries, cancel)) {
            log::warn!("graveyard: cancelling certificates: {e}");
        }
    }
    let Some(root) = &job.root else {
        log::warn!("graveyard: no home directory, so nothing is buried");
        return report;
    };
    static OPEN_FAILED: AtomicBool = AtomicBool::new(false);
    let graveyard = match Graveyard::open(root) {
        Ok(g) => g,
        Err(e) => {
            if !OPEN_FAILED.swap(true, Ordering::Relaxed) {
                log::error!("graveyard: {e:#}");
            }
            return report;
        }
    };
    let Ok(lock) = super::store::lock(&job.data_dir, DRAIN_LOCK) else {
        log::warn!("graveyard: no embalmer lock in {}", job.data_dir.display());
        return report;
    };
    if lock.try_lock().is_err() {
        return report;
    }
    let mut state = reconcile::State::load(&job.data_dir, job.now_ms);
    let reconcile_due = job.now_ms - state.last_reconcile_ms >= RECONCILE_EVERY_MS;
    let read = || {
        queue.latest().unwrap_or_else(|e| {
            log::warn!("graveyard: reading the queue: {e}");
            Vec::new()
        })
    };
    let mut entries = read();
    let found = reconcile::reconcile(
        &mut state,
        &job.inputs,
        &entries,
        &graveyard,
        &job.sources,
        reconcile_due,
        job.now_ms,
    );
    if reconcile_due {
        state.last_reconcile_ms = job.now_ms;
    }
    if !found.is_empty() {
        match queue.push(found) {
            Ok(n) => report.queued = n,
            Err(e) => log::warn!("graveyard: queueing what the reconciler found: {e}"),
        }
        entries = read();
    }
    if settle_held(&queue, &entries, job.now_ms) {
        entries = read();
    }
    drain(
        &queue,
        &graveyard,
        &job.sources,
        &entries,
        job.now_ms,
        &mut report,
    );
    if job.now_ms - state.last_prune_ms >= PRUNE_EVERY_MS {
        match graveyard.prune(job.now_ms, &RetentionPolicy::default()) {
            Ok(pruned) => {
                report.pruned = pruned.ghosts.len();
                for failure in &pruned.failed {
                    log::warn!("graveyard: prune: {failure}");
                }
                state.last_prune_ms = job.now_ms;
            }
            Err(e) => log::warn!("graveyard: prune: {e:#}"),
        }
    }
    if let Err(e) = state.save(&job.data_dir) {
        log::warn!("graveyard: saving the reconciler state: {e}");
    }
    report
}

/// Buries every pending entry of `entries` (the queue as read) that is due, and records each
/// outcome.
pub fn drain(
    queue: &Queue,
    graveyard: &Graveyard,
    sources: &Sources,
    entries: &[Entry],
    now_ms: i64,
    report: &mut Report,
) {
    let mut due: Vec<Entry> = entries
        .iter()
        .filter(|e| {
            let grace = if matches!(e.cert.cause, Cause::Manual | Cause::Snapshot) {
                0
            } else {
                GRACE_MS
            };
            e.state == State::Pending
                && e.next_at_ms <= now_ms
                && e.cert.died_at_ms + grace <= now_ms
        })
        .cloned()
        .collect();
    due.sort_by_key(|e| e.cert.died_at_ms);
    for mut entry in due {
        let read_at = entry.at_ms;
        // Resolved once and kept, so a retry minutes later doesn't read a moved HEAD.
        if entry.attempts == 0 {
            fill_git(&mut entry.cert);
        }
        let cert = entry.cert.clone();
        entry.at_ms = now_ms;
        // A panic is a failed attempt, never an entry stuck pending forever.
        let buried = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            graveyard.bury(&cert, sources)
        }))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("the burial panicked")));
        match buried {
            Ok(ghost) => {
                log::info!(
                    "graveyard: buried {} ({}) as {}",
                    cert.label,
                    entry.id,
                    ghost.ghost_id
                );
                entry.state = State::Done;
                entry.note = Some(ghost.ghost_id.clone());
                report.buried.push(ghost.ghost_id.clone());
                after_burial(&ghost);
            }
            Err(e) if e.is::<AlreadyBuried>() || e.is::<Forgotten>() || e.is::<OnlyHelpers>() => {
                log::info!("graveyard: {}: {e}", entry.id);
                entry.state = State::Done;
                entry.note = Some(e.to_string());
                report.settled += 1;
            }
            Err(e) => {
                entry.attempts += 1;
                entry.note = Some(format!("{e:#}"));
                if entry.attempts >= MAX_ATTEMPTS {
                    log::error!("graveyard: giving up on {}: {e:#}", entry.id);
                    entry.state = State::Failed;
                    report.failed += 1;
                } else {
                    log::warn!(
                        "graveyard: {} (attempt {}): {e:#}",
                        entry.id,
                        entry.attempts
                    );
                    entry.next_at_ms = now_ms + backoff_ms(entry.attempts);
                    report.retried += 1;
                }
            }
        }
        match queue.settle(entry, read_at) {
            Ok(true) => {}
            Ok(false) => log::info!("graveyard: an entry changed while it was buried"),
            Err(e) => log::warn!("graveyard: recording a burial: {e}"),
        }
    }
}

/// The pending `closed` entries `cancel` covers, cancelled.
fn cancelled(entries: &[Entry], cancel: &Cancel) -> Vec<Entry> {
    entries
        .iter()
        .filter(|e| e.state == State::Pending && e.cert.cause == Cause::Closed)
        .filter(|e| {
            e.cert
                .handle
                .as_ref()
                .is_some_and(|h| cancel.handles.contains(h))
        })
        .map(|e| {
            e.clone()
                .cancelled("the close failed; it lives on", cancel.at_ms)
        })
        .collect()
}

/// Held entries whose removal never reported back (the process died): pending when the
/// worktree is gone, else cancelled. Returns whether any were settled.
fn settle_held(queue: &Queue, entries: &[Entry], now_ms: i64) -> bool {
    let expired = |e: &Entry| e.state == State::Held && e.at_ms + HELD_FOR_MS <= now_ms;
    if !entries.iter().any(expired) {
        return false;
    }
    let settle = |entries: &[Entry]| {
        entries
            .iter()
            .filter(|e| expired(e))
            .map(|e| {
                let worktree = e.cert.worktree.as_deref();
                let gone = worktree.is_some_and(|w| !Path::new(w).exists());
                e.clone().released(gone, now_ms)
            })
            .collect()
    };
    if let Err(e) = queue.modify(settle) {
        log::warn!("graveyard: settling held entries: {e}");
    }
    true
}

/// Runs inside the drain after each burial; anything slow belongs on its own thread.
pub fn after_burial(ghost: &GhostRef) {
    log::debug!("graveyard: {} is buried", ghost.ghost_id);
}

/// Fills a missing branch and HEAD from the worktree, while it still exists.
fn fill_git(cert: &mut DeathCertificate) {
    let Some(worktree) = cert.worktree.clone() else {
        return;
    };
    let branch = git_in(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    // Someone checked out another branch since: its HEAD isn't the dwarf's.
    if cert.branch.is_some() && branch.is_some() && cert.branch != branch {
        return;
    }
    if cert.head.is_none() {
        cert.head = head_of(&worktree);
    }
    if cert.branch.is_none() {
        cert.branch = branch;
    }
}

/// HEAD of the git worktree at `path`, best effort.
pub fn head_of(path: &str) -> Option<String> {
    git_in(path, &["rev-parse", "--short", "HEAD"])
}

/// A git query in `worktree` with a short deadline; `None` on any failure.
fn git_in(worktree: &str, args: &[&str]) -> Option<String> {
    if !Path::new(worktree).is_dir() {
        return None;
    }
    let mut command = Command::new("git");
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("-C")
        .arg(worktree)
        .args(args);
    let out = crate::subprocess::output(&mut command, &[], GIT_DEADLINE).ok()?;
    let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (out.status.success() && !text.is_empty()).then_some(text)
}
