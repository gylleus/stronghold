//! The embalmer: turns queued death certificates into ghosts on a background thread, retries
//! what fails, buries deaths nobody reported (see [`super::reconcile`]) and prunes once a day.
//! The app owns one [`Embalmer`] and ticks it every frame; the work itself runs in [`run`].

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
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
pub const RECONCILE_EVERY_MS: i64 = 10 * 60 * 1000;
pub const PRUNE_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
const GIT_DEADLINE: Duration = Duration::from_secs(2);

/// The retry delay after `attempts` failures: 1, 2, 4, then 8 minutes.
pub fn backoff_ms(attempts: u32) -> i64 {
    60_000 << attempts.saturating_sub(1).min(3)
}

/// The app's handle on the background embalming work.
pub struct Embalmer {
    data_dir: PathBuf,
    last_launch: Instant,
    /// Run the next job without waiting for the interval: something was just queued.
    kicked: bool,
    running: Option<mpsc::Receiver<()>>,
}

impl Embalmer {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            last_launch: Instant::now() - DRAIN_EVERY,
            kicked: false,
            running: None,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Settles the pending `closed` certificates of `handles` whose close failed: they live on.
    pub fn cancel_closed(&mut self, handles: &[String], now_ms: i64) {
        let queue = Queue::in_dir(&self.data_dir);
        let cancelled: Vec<Entry> = queue
            .latest()
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.state == State::Pending && e.cert.cause == Cause::Closed)
            .filter(|e| e.cert.handle.as_ref().is_some_and(|h| handles.contains(h)))
            .map(|e| Entry {
                state: State::Done,
                note: Some("the close failed; it lives on".into()),
                at_ms: now_ms,
                ..e
            })
            .collect();
        if !cancelled.is_empty()
            && let Err(e) = queue.update(cancelled)
        {
            log::warn!("graveyard: cancelling certificates: {e}");
        }
    }

    /// Queues certificates, logging rather than failing: a death must never block a close.
    pub fn enqueue(&mut self, certs: Vec<DeathCertificate>, now_ms: i64) {
        if certs.is_empty() {
            return;
        }
        let entries = certs.into_iter().map(|c| Entry::new(c, now_ms)).collect();
        match Queue::in_dir(&self.data_dir).push(entries) {
            Ok(n) => log::info!("graveyard: {n} death certificate(s) queued"),
            Err(e) => log::warn!("graveyard: could not queue a death certificate: {e}"),
        }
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
        self.kicked || self.last_launch.elapsed() >= DRAIN_EVERY
    }

    /// Starts a background job with what the app sees now.
    pub fn launch(&mut self, inputs: Inputs, now_ms: i64, wake: impl FnOnce() + Send + 'static) {
        self.kicked = false;
        self.last_launch = Instant::now();
        let job = Job {
            data_dir: self.data_dir.clone(),
            root: super::default_root(),
            sources: Sources::from_env(),
            inputs,
            now_ms,
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("graveyard".into())
            .spawn(move || {
                run(&job);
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
    pub now_ms: i64,
}

/// What a job did, for logs and tests.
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
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(job.data_dir.join(DRAIN_LOCK));
    let Ok(lock) = lock else {
        log::warn!("graveyard: no embalmer lock in {}", job.data_dir.display());
        return report;
    };
    if lock.try_lock().is_err() {
        return report;
    }
    let queue = Queue::in_dir(&job.data_dir);
    let mut state = reconcile::State::load(&job.data_dir, job.now_ms);
    let reconcile_due = job.now_ms - state.last_reconcile_ms >= RECONCILE_EVERY_MS;
    let entries = queue.latest().unwrap_or_else(|e| {
        log::warn!("graveyard: reading the queue: {e}");
        Vec::new()
    });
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
    match queue.push(found) {
        Ok(n) => report.queued = n,
        Err(e) => log::warn!("graveyard: queueing what the reconciler found: {e}"),
    }
    drain(&queue, &graveyard, &job.sources, job.now_ms, &mut report);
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

/// Buries every pending entry that is due, and records each outcome.
pub fn drain(
    queue: &Queue,
    graveyard: &Graveyard,
    sources: &Sources,
    now_ms: i64,
    report: &mut Report,
) {
    let mut due: Vec<Entry> = match queue.latest() {
        Ok(entries) => entries
            .into_iter()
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
            .collect(),
        Err(e) => {
            log::warn!("graveyard: reading the queue: {e}");
            return;
        }
    };
    settle_held(queue, now_ms);
    due.sort_by_key(|e| e.cert.died_at_ms);
    for mut entry in due {
        let read_at = entry.at_ms;
        // Resolved once and kept, so a retry minutes later doesn't read a moved HEAD.
        if entry.attempts == 0 {
            fill_git(&mut entry.cert);
        }
        let cert = entry.cert.clone();
        entry.at_ms = now_ms;
        match graveyard.bury(&cert, sources) {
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

/// Held entries whose removal never reported back (the process died): pending when the
/// worktree is gone, else done.
fn settle_held(queue: &Queue, now_ms: i64) {
    let stale: Vec<Entry> = queue
        .latest()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.state == State::Held && e.at_ms + HELD_FOR_MS <= now_ms)
        .map(|e| {
            let gone = e
                .cert
                .worktree
                .as_deref()
                .is_some_and(|w| !Path::new(w).exists());
            Entry {
                state: if gone { State::Pending } else { State::Done },
                note: (!gone).then(|| "the worktree was kept".to_owned()),
                at_ms: now_ms,
                ..e
            }
        })
        .collect();
    if !stale.is_empty()
        && let Err(e) = queue.update(stale)
    {
        log::warn!("graveyard: settling held entries: {e}");
    }
}

/// Called after each successful burial; the eulogy writer (P7) starts here. It runs inside the
/// drain, so anything slow belongs on its own thread.
pub fn after_burial(ghost: &GhostRef) {
    log::debug!("graveyard: {} awaits its eulogy", ghost.ghost_id);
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
