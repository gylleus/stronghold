//! The embalmer: turns queued death certificates into ghosts on a background thread, retries
//! what fails, buries deaths nobody reported (see [`super::reconcile`]), has each new ghost's
//! eulogy written and prunes once a day.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::eulogy::{self, Alive, Voice};
use super::queue::{Entry, Queue, State};
use super::reconcile::{self, Inputs};
use super::{
    AlreadyBuried, Cause, DeathCertificate, Forgotten, Graveyard, OnlyHelpers, RetentionPolicy,
    Sources,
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
/// Ghosts still owed a eulogy that a reconcile tick takes on, besides those just buried.
const EULOGY_BACKLOG: usize = 3;
/// Only deaths this recent are retried: an old graveyard isn't eulogized all over again.
const EULOGY_WINDOW_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// The retry delay after `attempts` failures: 1, 2, 4, then 8 minutes.
pub fn backoff_ms(attempts: u32) -> i64 {
    60_000 << attempts.saturating_sub(1).min(3)
}

/// The app's handle on the background embalming work. The UI thread never touches the disk:
/// certificates and cancels go, in order, to a writer thread that owns every queue write,
/// burials run on a job thread, and eulogies on a eulogist thread, so burials never wait on
/// Haiku.
pub struct Embalmer {
    data_dir: PathBuf,
    last_launch: Option<Instant>,
    /// Run the next job without waiting for the interval: something was just queued.
    kicked: bool,
    running: Option<mpsc::Receiver<()>>,
    writer: Option<mpsc::Sender<Op>>,
    eulogist: mpsc::Sender<Vec<String>>,
}

/// The `closed` certificates of `handles`, dated up to `at_ms`, are cancelled: their close
/// failed, they live on.
#[derive(Debug, Clone)]
pub struct Cancel {
    pub handles: Vec<String>,
    pub at_ms: i64,
}

/// One queue write, applied by the writer thread in the order the app made them.
enum Op {
    Push(Vec<Entry>),
    Cancel(Cancel),
    /// Answers once every earlier write is on disk.
    Flush(mpsc::Sender<()>),
}

impl Embalmer {
    pub fn new(data_dir: &Path) -> Self {
        let queue = Queue::in_dir(data_dir);
        let (tx, rx) = mpsc::channel::<Op>();
        let writer = std::thread::Builder::new()
            .name("graveyard-writer".into())
            .spawn(move || {
                for op in rx {
                    apply(&queue, op);
                }
            });
        if let Err(e) = &writer {
            log::error!("graveyard: no writer thread ({e}); certificates are written inline");
        }
        let (eulogies, owed) = mpsc::channel();
        let dir = data_dir.to_path_buf();
        let eulogist = std::thread::Builder::new()
            .name("graveyard-eulogist".into())
            .spawn(move || eulogist(&dir, owed));
        if let Err(e) = eulogist {
            log::error!("graveyard: no eulogist thread ({e}); no eulogies are written");
        }
        Self {
            data_dir: data_dir.to_path_buf(),
            last_launch: None,
            kicked: false,
            running: None,
            writer: writer.ok().map(|_| tx),
            eulogist: eulogies,
        }
    }

    /// Hands `op` to the writer thread, or writes it here if there is none: it is never
    /// dropped.
    fn send(&mut self, op: Op) {
        let op = match &self.writer {
            Some(tx) => match tx.send(op) {
                Ok(()) => return,
                Err(mpsc::SendError(op)) => op,
            },
            None => op,
        };
        log::error!("graveyard: the writer thread is gone; writing inline");
        self.writer = None;
        apply(&Queue::in_dir(&self.data_dir), op);
    }

    /// Cancels the `closed` certificates of `handles`, whose close failed.
    pub fn cancel_closed(&mut self, handles: Vec<String>, now_ms: i64) {
        self.send(Op::Cancel(Cancel {
            handles,
            at_ms: now_ms,
        }));
        self.kicked = true;
    }

    /// Queues certificates.
    pub fn enqueue(&mut self, certs: Vec<DeathCertificate>, now_ms: i64) {
        if certs.is_empty() {
            return;
        }
        let entries = certs.into_iter().map(|c| Entry::new(c, now_ms)).collect();
        self.send(Op::Push(entries));
        self.kicked = true;
    }

    /// Waits up to `timeout` for every write sent so far to land; false if it didn't.
    pub fn flush(&self, timeout: Duration) -> bool {
        self.writer.as_ref().is_none_or(|tx| flush(tx, timeout))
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
            now_ms,
        };
        let writer = self.writer.clone();
        let eulogist = self.eulogist.clone();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("graveyard".into())
            .spawn(move || {
                // The job reads what the app wrote before it started.
                if let Some(writer) = &writer {
                    flush(writer, Duration::from_secs(5));
                }
                let report = guarded("the job", || run(&job)).unwrap_or_default();
                if report != Report::default() {
                    log::info!("graveyard: {report:?}");
                }
                if !report.eulogies.is_empty() {
                    let _ = eulogist.send(report.eulogies);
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

/// Applies one write to the queue.
fn apply(queue: &Queue, op: Op) {
    match op {
        Op::Push(entries) => match queue.push(entries) {
            Ok(n) => log::info!("graveyard: {n} death certificate(s) queued"),
            Err(e) => log::error!("graveyard: could not queue death certificates: {e}"),
        },
        Op::Cancel(cancel) => {
            if let Err(e) = queue.modify(|entries| cancelled(entries, &cancel)) {
                log::error!("graveyard: cancelling certificates: {e}");
            }
        }
        Op::Flush(done) => {
            let _ = done.send(());
        }
    }
}

/// Waits up to `timeout` for the writer behind `tx` to get through everything sent so far.
fn flush(tx: &mpsc::Sender<Op>, timeout: Duration) -> bool {
    let (done, flushed) = mpsc::channel();
    tx.send(Op::Flush(done)).is_ok() && flushed.recv_timeout(timeout).is_ok()
}

/// Runs `f`, logging instead of unwinding if it panics.
fn guarded<T>(what: &str, f: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .map_err(|_| log::error!("graveyard: {what} panicked"))
        .ok()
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

/// What a job did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub queued: usize,
    pub buried: Vec<String>,
    pub settled: usize,
    pub retried: usize,
    pub failed: usize,
    pub pruned: usize,
    /// Ghosts owed a eulogy, for the eulogist.
    pub eulogies: Vec<String>,
}

/// Reconciles when due, drains the queue, prunes when due and finds the ghosts owed a eulogy.
/// Each step is guarded, so a panic in one never keeps the state from being saved.
pub fn run(job: &Job) -> Report {
    let mut report = Report::default();
    let queue = Queue::in_dir(&job.data_dir);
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
    let Ok(Some(_drain)) = super::store::first_free(vec![lock]) else {
        return report;
    };
    let mut state = reconcile::State::load(&job.data_dir, job.now_ms);
    let reconcile_due = job.now_ms - state.last_reconcile_ms >= RECONCILE_EVERY_MS;
    let read = || {
        queue.latest().unwrap_or_else(|e| {
            log::warn!("graveyard: reading the queue: {e}");
            Vec::new()
        })
    };
    let mut entries = read();
    let found = guarded("the reconciler", || {
        reconcile::reconcile(
            &mut state,
            &job.inputs,
            &entries,
            &graveyard,
            &job.sources,
            reconcile_due,
            job.now_ms,
        )
    })
    .unwrap_or_default();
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
    if guarded("settling held entries", || {
        settle_held(&queue, &entries, job.now_ms)
    })
    .unwrap_or(false)
    {
        entries = read();
    }
    guarded("the drain", || {
        drain(
            &queue,
            &graveyard,
            &job.sources,
            &entries,
            job.now_ms,
            &mut report,
        )
    });
    if job.now_ms - state.last_prune_ms >= PRUNE_EVERY_MS {
        match guarded("pruning", || {
            graveyard.prune(job.now_ms, &RetentionPolicy::default())
        }) {
            Some(Ok(pruned)) => {
                report.pruned = pruned.ghosts.len();
                for failure in &pruned.failed {
                    log::warn!("graveyard: prune: {failure}");
                }
                state.last_prune_ms = job.now_ms;
            }
            Some(Err(e)) => log::warn!("graveyard: prune: {e:#}"),
            None => {}
        }
    }
    if let Err(e) = state.save(&job.data_dir) {
        log::warn!("graveyard: saving the reconciler state: {e}");
    }
    // Whether a snapshot's dwarf still lives is only known from a current terminal list.
    let alive = job.inputs.fresh.then(|| Alive {
        nodes: job.inputs.live.iter().map(|c| c.node_id.clone()).collect(),
        sessions: job.inputs.live_sessions.clone(),
        worktrees: job
            .inputs
            .live
            .iter()
            .filter_map(|c| c.worktree.clone())
            .collect(),
    });
    let buried = &report.buried;
    report.eulogies = guarded("finding eulogies", || {
        owed(
            &graveyard,
            buried,
            reconcile_due,
            alive.as_ref(),
            job.now_ms,
        )
    })
    .unwrap_or_default();
    report
}

/// The ghosts owed a eulogy: of those just buried and, when `backlog`, a few more whose latest
/// burial is recent (failed tries, or ones the app quit before writing). Ghosts that aren't
/// are settled on the way.
pub(super) fn owed(
    graveyard: &Graveyard,
    buried: &[String],
    backlog: bool,
    alive: Option<&Alive>,
    now_ms: i64,
) -> Vec<String> {
    let since = now_ms - EULOGY_WINDOW_MS;
    let mut ids: Vec<String> = Vec::new();
    for id in buried {
        if ids.contains(id) {
            continue;
        }
        match graveyard.eulogy_owed(id, alive, since) {
            Ok(true) => ids.push(id.clone()),
            Ok(false) => {}
            Err(e) => log::warn!("graveyard: eulogy of {id}: {e:#}"),
        }
    }
    if backlog {
        match graveyard.eulogies_due(EULOGY_BACKLOG + ids.len(), alive, since) {
            Ok(due) => {
                let more: Vec<String> = due
                    .into_iter()
                    .filter(|id| !ids.contains(id))
                    .take(EULOGY_BACKLOG)
                    .collect();
                ids.extend(more);
            }
            Err(e) => log::warn!("graveyard: finding eulogies due: {e:#}"),
        }
    }
    ids
}

/// Writes the eulogies jobs hand over, one at a time.
fn eulogist(data_dir: &Path, owed: mpsc::Receiver<Vec<String>>) {
    for ids in owed {
        let Some(graveyard) = super::default_root().and_then(|r| Graveyard::open(r).ok()) else {
            continue;
        };
        let Some(voice) = Voice::find(data_dir) else {
            // Nothing will write them: settled, so no quill waits for good.
            static WARNED: AtomicBool = AtomicBool::new(false);
            if !WARNED.swap(true, Ordering::Relaxed) {
                log::warn!("graveyard: no Claude CLI, so ghosts go without eulogies");
            }
            for id in &ids {
                if let Err(e) = graveyard.settle_eulogy(id) {
                    log::debug!("graveyard: eulogy of {id}: {e:#}");
                }
            }
            continue;
        };
        guarded("the eulogies", || eulogize(&graveyard, &voice, &ids));
    }
}

/// Writes the eulogies of `ids` still owed one (the job already left out living dwarves and
/// old burials). Haiku failing, or no call being allowed (the hour's limit, or its log
/// unusable), ends the batch, and a later tick retries; a failure of one ghost's own skips just
/// that ghost.
pub(super) fn eulogize(graveyard: &Graveyard, voice: &Voice, ids: &[String]) {
    for id in ids.iter().filter(|id| graveyard.eulogy_pending(id)) {
        match graveyard.write_eulogy(id, voice) {
            Ok(Some(_)) => {}
            Ok(None) => log::info!("graveyard: {id} was buried again before its eulogy landed"),
            Err(e) if e.is::<eulogy::NoCall>() => {
                log::warn!("graveyard: {e:#}; the rest wait");
                break;
            }
            Err(e) if e.is::<eulogy::Unspoken>() => {
                log::warn!("graveyard: {e:#}");
                break;
            }
            Err(e) => log::warn!("graveyard: {e:#}"),
        }
    }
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
    let recovery = crate::recovery::store::Holds::load(&sources.data_dir);
    let mut due: Vec<Entry> = entries
        .iter()
        .filter(|e| {
            if matches!(e.cert.cause, Cause::Vanished | Cause::Aging)
                && (recovery.holds(&e.cert) || recovery.retired(&e.cert))
            {
                return false;
            }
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

/// The pending `closed` entries `cancel` covers, cancelled: never one dated after it, which a
/// later, successful close wrote.
fn cancelled(entries: &[Entry], cancel: &Cancel) -> Vec<Entry> {
    entries
        .iter()
        .filter(|e| e.state == State::Pending && e.cert.cause == Cause::Closed)
        .filter(|e| e.cert.died_at_ms <= cancel.at_ms)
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
