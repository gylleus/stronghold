//! Background thread that polls Orca and sends snapshots to the UI over a channel.
//!
//! Each call type runs on its own cadence ([`PollerConfig`]). Every cycle that polled anything
//! sends a complete [`ClanData`] holding the latest value of everything; a failed call keeps
//! its previous value and reports a message in `errors` until the call next succeeds.
//!
//! The screen of one watched terminal ([`PollerCommand::WatchScreen`]) is read on its own
//! thread and cadence, so slow clan calls never delay it; results arrive as [`ScreenUpdate`]s
//! on a separate channel ([`Poller::latest_screen`]). Every read spawns an Orca CLI process, so
//! [`ScreenWatch`] reads fast only while the screen changes and pauses while the window is
//! inactive.

mod cards;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError};

use crate::clan::ClanData;
use crate::detect::PromptKind;
use crate::orca::spawn::Worktree;
use crate::orca::{
    AgentIdentity, InboxMessage, OrcaClient, OrcaError, Run, Task, Terminal, TerminalRead,
    TerminalStatus, Worker,
};

/// How long after its last update a run stays active without any live terminal.
pub const ACTIVE_RUN_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

/// Snapshots buffered for the UI; when full, a cycle's snapshot is dropped (the next one is
/// complete anyway).
const SNAPSHOT_BUFFER: usize = 4;

/// Screen updates buffered for the UI; when full, the backlog is discarded in favour of the
/// newest update.
const SCREEN_BUFFER: usize = 4;

/// Poll intervals per call type.
#[derive(Debug, Clone, PartialEq)]
pub struct PollerConfig {
    pub terminals: Duration,
    /// `run-list` and `worker-list`.
    pub runs_workers: Duration,
    /// `task-list` and `gate-list` for each active run.
    pub tasks: Duration,
    pub inbox: Duration,
    pub inbox_limit: u64,
    /// `terminal read --screen` of the watched terminal while its screen changes.
    pub screen: Duration,
    /// Slowest screen cadence: the backoff ceiling while the watched screen stays unchanged, and
    /// the cadence of a dormant terminal ([`TerminalActivity::dormant`]).
    pub screen_idle: Duration,
    /// Background screen sampling of idle agents for NeedsInput ([`PromptSampler`]).
    pub prompt_sample: Duration,
    /// Most screens read per sampling cycle.
    pub prompt_sample_budget: usize,
    /// How long an agent must be silent before its screen is sampled.
    pub prompt_idle_after: Duration,
}

impl Default for PollerConfig {
    fn default() -> Self {
        Self {
            terminals: Duration::from_secs(2),
            runs_workers: Duration::from_secs(10),
            tasks: Duration::from_secs(10),
            inbox: Duration::from_secs(5),
            inbox_limit: 300,
            screen: Duration::from_millis(500),
            screen_idle: Duration::from_secs(5),
            prompt_sample: Duration::from_secs(10),
            prompt_sample_budget: 5,
            prompt_idle_after: Duration::from_secs(20),
        }
    }
}

/// Messages from the UI to the poller thread.
#[derive(Debug, Clone, PartialEq)]
pub enum PollerCommand {
    /// Poll everything now, regardless of cadence.
    RefreshNow,
    /// Latest session evidence, tied to the terminal incarnation that was scanned.
    SessionIdentities(Vec<Terminal>),
    /// Conversation paths already mapped to live terminal incarnations.
    PromptSources(BTreeMap<String, (crate::orca::AgentIdentity, crate::prompt::TranscriptRef)>),
    /// Read this terminal's screen on the screen cadence, starting now; `None` stops reading.
    WatchScreen(Option<String>),
    /// Read the watched screen now (e.g. right after sending input), then resume the fast cadence.
    RefreshScreen,
    /// Whether any Stronghold window is visible and focused. The screen watch reads nothing
    /// while it is not, and reads at once when it is again.
    WindowActive(bool),
    /// The latest `terminal list`, by handle; the clan poller sends it to the screen watch
    /// ([`PollState::with_activity`]).
    TerminalActivity(BTreeMap<String, TerminalActivity>),
    /// Forces a fresh prompt sample even when the terminal is busy.
    RefreshPrompt(String),
    /// Stop the thread.
    Shutdown,
}

/// The Orca calls the poller makes, abstracted for tests.
pub trait ClanSource: Send + 'static {
    fn runtime_id(&self) -> Option<String> {
        None
    }
    fn sweep_shells(&self, _sweeper: &mut crate::shells::Sweeper) -> Result<(), String> {
        Ok(())
    }
    /// Local foreground agent evidence; unsupported sources leave identity unresolved.
    fn agent_processes(
        &self,
        _terminals: &[Terminal],
    ) -> Result<BTreeMap<String, crate::orca::processes::Observation>, OrcaError> {
        Ok(BTreeMap::new())
    }
    fn terminals(&self) -> Result<Vec<Terminal>, OrcaError>;
    /// The terminal list and whether Orca truncated it.
    fn terminal_list(&self) -> Result<(Vec<Terminal>, bool), OrcaError> {
        self.terminals().map(|t| (t, false))
    }
    fn plain_commands(&self, _data: &ClanData) -> BTreeMap<String, String> {
        BTreeMap::new()
    }
    fn runs(&self) -> Result<Vec<Run>, OrcaError>;
    fn workers(&self) -> Result<Vec<Worker>, OrcaError>;
    fn tasks(&self, run_id: &str) -> Result<Vec<Task>, OrcaError>;
    fn inbox(&self, limit: u64) -> Result<Vec<InboxMessage>, OrcaError>;
    /// Pending decisions for one active run, fetched alongside its tasks.
    fn gates(&self, _run_id: &str) -> Result<Vec<crate::orca::gates::Gate>, OrcaError> {
        Ok(Vec::new())
    }
    /// Orca's worktrees, for the names chosen for them; none by default.
    fn worktrees(&self) -> Result<Vec<Worktree>, OrcaError> {
        Ok(Vec::new())
    }
    fn worktree_cards(&self) -> Result<Vec<Worktree>, OrcaError> {
        Ok(Vec::new())
    }
    fn linear_issue(
        &self,
        _issue: &str,
        _workspace: Option<&str>,
    ) -> Result<Option<crate::orca::cards::LinearIssue>, OrcaError> {
        Ok(None)
    }
}

impl ClanSource for OrcaClient {
    fn runtime_id(&self) -> Option<String> {
        crate::recovery::live::runtime(self).ok()
    }
    fn sweep_shells(&self, sweeper: &mut crate::shells::Sweeper) -> Result<(), String> {
        sweeper.tick(&mut self.clone().without_sender_identity())
    }
    fn plain_commands(&self, data: &ClanData) -> BTreeMap<String, String> {
        crate::plain_terminal::sample(self, data).unwrap_or_default()
    }
    fn gates(&self, run_id: &str) -> Result<Vec<crate::orca::gates::Gate>, OrcaError> {
        self.gate_list(run_id)
    }
    fn agent_processes(
        &self,
        terminals: &[Terminal],
    ) -> Result<BTreeMap<String, crate::orca::processes::Observation>, OrcaError> {
        OrcaClient::agent_observations(self, terminals)
    }

    fn terminals(&self) -> Result<Vec<Terminal>, OrcaError> {
        OrcaClient::terminal_list(self).map(|l| l.terminals)
    }
    fn terminal_list(&self) -> Result<(Vec<Terminal>, bool), OrcaError> {
        let mut list = OrcaClient::terminal_list(self)?;
        self.load_codex_reports(&mut list.terminals);
        Ok((list.terminals, list.truncated))
    }

    fn runs(&self) -> Result<Vec<Run>, OrcaError> {
        self.run_list()
    }

    fn workers(&self) -> Result<Vec<Worker>, OrcaError> {
        self.worker_list(None).map(|l| l.workers)
    }

    fn tasks(&self, run_id: &str) -> Result<Vec<Task>, OrcaError> {
        self.task_list(run_id)
    }

    fn worktrees(&self) -> Result<Vec<Worktree>, OrcaError> {
        self.worktree_list().map(|l| l.worktrees)
    }

    fn worktree_cards(&self) -> Result<Vec<Worktree>, OrcaError> {
        self.clone()
            .timeout(Duration::from_secs(5))
            .worktree_ps()
            .map(|l| l.worktrees)
    }
    fn linear_issue(
        &self,
        issue: &str,
        workspace: Option<&str>,
    ) -> Result<Option<crate::orca::cards::LinearIssue>, OrcaError> {
        self.clone()
            .timeout(Duration::from_secs(5))
            .linear_issue(issue, workspace)
    }

    fn inbox(&self, limit: u64) -> Result<Vec<InboxMessage>, OrcaError> {
        self.inbox(Some(limit), None)
    }
}

/// Reads a terminal's rendered screen, abstracted for tests.
pub trait ScreenSource: Send + 'static {
    fn read_screen(&self, handle: &str) -> Result<TerminalRead, OrcaError>;
}

impl ScreenSource for OrcaClient {
    fn read_screen(&self, handle: &str) -> Result<TerminalRead, OrcaError> {
        self.terminal_read_screen(handle)
    }
}

/// One read of the watched terminal's screen.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenUpdate {
    pub pending_prompt: Option<Box<crate::prompt::PendingPrompt>>,
    pub handle: String,
    /// Screen rows. On a failed read, the last good rows for this handle (if any).
    pub lines: Vec<String>,
    pub status: Option<TerminalStatus>,
    /// Wall-clock time of the read, epoch ms.
    pub read_at_ms: i64,
    /// Set when this read failed.
    pub error: Option<String>,
}

/// How long an orphaned terminal must be silent before the screen watch treats it as dormant.
const DORMANT_AFTER_MS: i64 = 10_000;

/// What the clan poller last saw of one terminal in `terminal list`; paces the screen watch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalActivity {
    /// Last agent activity, epoch ms.
    pub last_output_ms: Option<i64>,
    pub connected: bool,
    pub orphaned: bool,
}

impl TerminalActivity {
    pub fn of(terminal: &Terminal) -> Self {
        Self {
            last_output_ms: terminal.activity_ms(),
            connected: terminal.connected,
            orphaned: terminal.orphaned,
        }
    }

    /// Whether the screen is unlikely to change at `wall_ms`: disconnected, or orphaned and
    /// silent for [`DORMANT_AFTER_MS`]. Orphaned terminals often still run a working agent.
    pub fn dormant(&self, wall_ms: i64) -> bool {
        !self.connected
            || (self.orphaned
                && self
                    .last_output_ms
                    .is_none_or(|ms| wall_ms.saturating_sub(ms) > DORMANT_AFTER_MS))
    }
}

/// The screen watcher's state: which handle to read and when. Pure apart from the call into the
/// [`ScreenSource`], so tests can drive it with a fake source and clock.
///
/// Reads follow the `fast` cadence while the screen changes. Each unchanged read doubles the
/// wait, up to `idle`; a dormant terminal waits `idle` right after its first read. New output
/// in Orca's `lastOutputAt` ([`Self::observe`]), a new handle or [`Self::refresh`] read at
/// once. Nothing is read while paused ([`Self::set_active`]).
#[derive(Debug, Clone)]
pub struct ScreenWatch {
    identities: BTreeMap<String, crate::orca::AgentIdentity>,
    sources: BTreeMap<String, (crate::orca::AgentIdentity, crate::prompt::TranscriptRef)>,
    fast: Duration,
    idle: Duration,
    /// Wait after the latest read.
    interval: Duration,
    handle: Option<String>,
    next_due: Duration,
    /// No read of `handle` yet.
    fresh: bool,
    paused: bool,
    activity: BTreeMap<String, TerminalActivity>,
    /// Wall-clock start of the latest read of `handle`, epoch ms.
    last_read_ms: Option<i64>,
    /// Last good read of the current handle, reused when a read fails.
    last_good: Option<(Vec<String>, Option<TerminalStatus>)>,
}

impl ScreenWatch {
    pub fn new(fast: Duration, idle: Duration) -> Self {
        Self {
            fast,
            idle: idle.max(fast),
            interval: fast,
            identities: BTreeMap::new(),
            sources: BTreeMap::new(),
            handle: None,
            next_due: Duration::ZERO,
            fresh: true,
            paused: false,
            activity: BTreeMap::new(),
            last_read_ms: None,
            last_good: None,
        }
    }

    pub fn handle(&self) -> Option<&str> {
        self.handle.as_deref()
    }

    /// Watches `handle` (read due at `now`), or stops watching on `None`.
    pub fn set(&mut self, handle: Option<String>, now: Duration) {
        if handle != self.handle {
            self.last_good = None;
            self.last_read_ms = None;
            self.fresh = true;
        }
        self.handle = handle;
        self.interval = self.fast;
        self.next_due = now;
    }

    /// Makes the next read due at `now` and restores the fast cadence.
    pub fn refresh(&mut self, now: Duration) {
        self.interval = self.fast;
        self.next_due = self.next_due.min(now);
    }

    /// Pauses reads while the window is inactive; becoming active makes a read due at `now`.
    pub fn set_active(&mut self, active: bool, now: Duration) {
        if active && self.paused {
            self.next_due = self.next_due.min(now);
        }
        self.paused = !active;
    }

    /// Records the latest `terminal list`. Output on the watched terminal after its latest read
    /// makes a read due at `now`; that read decides the cadence.
    pub fn observe(&mut self, activity: BTreeMap<String, TerminalActivity>, now: Duration) {
        self.activity = activity;
        let unseen = self
            .handle
            .as_ref()
            .and_then(|h| self.activity.get(h)?.last_output_ms)
            .zip(self.last_read_ms)
            .is_some_and(|(output, read)| output > read);
        if unseen {
            self.next_due = self.next_due.min(now);
        }
    }

    /// When the next read is due; `None` while nothing is watched or reads are paused.
    pub fn next_due(&self) -> Option<Duration> {
        self.handle
            .as_ref()
            .filter(|_| !self.paused)
            .map(|_| self.next_due)
    }

    /// Reads the screen if a read is due at `now`.
    pub fn tick(
        &mut self,
        source: &dyn ScreenSource,
        now: Duration,
        wall_ms: i64,
    ) -> Option<ScreenUpdate> {
        if self.paused {
            return None;
        }
        let handle = self.handle.clone()?;
        if now < self.next_due {
            return None;
        }
        self.last_read_ms = Some(wall_ms);
        let result = source.read_screen(&handle);
        let changed = result.as_ref().is_ok_and(|read| {
            self.last_good
                .as_ref()
                .is_none_or(|(lines, status)| *lines != read.tail || *status != read.status)
        });
        let dormant = self
            .activity
            .get(&handle)
            .is_some_and(|a| a.dormant(wall_ms));
        self.interval = if self.fresh && dormant {
            self.idle
        } else if changed {
            self.fast
        } else {
            (self.interval * 2).min(self.idle)
        };
        self.fresh = false;
        self.next_due = now + self.interval;
        let update = match result {
            Ok(read) => {
                self.last_good = Some((read.tail.clone(), read.status.clone()));
                let mapped = self.sources.get(&handle);
                let agent = self
                    .identities
                    .get(&handle)
                    .or_else(|| mapped.map(|(a, _)| a));
                let reference = mapped.map(|(_, r)| r);
                let mut pending_prompt = (read.status == Some(TerminalStatus::Running))
                    .then(|| crate::prompt::load_pending(&read.tail, agent, reference))
                    .flatten();
                if read.limited
                    && let Some(p) = &mut pending_prompt
                {
                    p.answerability =
                        crate::prompt::Answerability::ViewOnly("Screen read was limited".into());
                }
                ScreenUpdate {
                    pending_prompt: pending_prompt.map(Box::new),
                    handle,
                    lines: read.tail,
                    status: read.status,
                    read_at_ms: wall_ms,
                    error: None,
                }
            }
            Err(err) => {
                let (lines, status) = self.last_good.clone().unwrap_or_default();
                ScreenUpdate {
                    pending_prompt: None,
                    handle,
                    lines,
                    status,
                    read_at_ms: wall_ms,
                    error: Some(describe_error("screen read", &err)),
                }
            }
        };
        Some(update)
    }
}

/// Terminals worth sampling for a prompt: live Claude or Codex terminals with no output for
/// `idle_after` (or none ever), sorted by handle.
pub fn prompt_sample_candidates(
    terminals: &[Terminal],
    now_ms: i64,
    idle_after: Duration,
) -> Vec<&Terminal> {
    let idle_ms = i64::try_from(idle_after.as_millis()).unwrap_or(i64::MAX);
    let mut candidates: Vec<&Terminal> = terminals
        .iter()
        .filter(|t| t.connected && (!t.orphaned || t.agent_process.agent().is_some()))
        .filter(|t| {
            matches!(
                t.effective_identity(),
                Some(AgentIdentity::Claude | AgentIdentity::Codex)
            )
        })
        .filter(|t| {
            t.activity_ms()
                .is_none_or(|ms| now_ms.saturating_sub(ms) > idle_ms)
        })
        .collect();
    candidates.sort_by(|a, b| a.handle.cmp(&b.handle));
    candidates
}

/// Up to `budget` of the sorted `candidates` to sample next: never-sampled ones first, then
/// round-robin starting after `cursor` (the last handle sampled).
pub fn pick_prompt_samples(
    candidates: &[&str],
    sampled: &BTreeMap<String, Option<PromptKind>>,
    cursor: Option<&str>,
    budget: usize,
) -> Vec<String> {
    let split = cursor.map_or(0, |c| candidates.partition_point(|h| *h <= c));
    let rotated = candidates[split..].iter().chain(&candidates[..split]);
    let (fresh, seen): (Vec<&str>, Vec<&str>) = rotated.partition(|h| !sampled.contains_key(**h));
    fresh
        .into_iter()
        .chain(seen)
        .take(budget)
        .map(str::to_string)
        .collect()
}

/// Background NeedsInput sampling: every `prompt_sample` interval, reads the screens of up to
/// `prompt_sample_budget` idle agents and records [`detect_prompt`]'s verdict. The UI's own
/// screen watch only covers the selected terminal; this covers the rest.
#[derive(Debug, Clone)]
pub struct PromptSampler {
    sources: BTreeMap<String, (crate::orca::AgentIdentity, crate::prompt::TranscriptRef)>,
    interval: Duration,
    budget: usize,
    idle_after: Duration,
    next_due: Duration,
    cursor: Option<String>,
    pending_prompts: BTreeMap<String, Option<crate::prompt::PendingPrompt>>,
    forced: BTreeSet<String>,
    network_errors: BTreeMap<String, String>,
}

impl PromptSampler {
    /// The first sample is due at time zero.
    pub fn new(config: &PollerConfig) -> Self {
        Self {
            sources: BTreeMap::new(),
            interval: config.prompt_sample,
            budget: config.prompt_sample_budget,
            idle_after: config.prompt_idle_after,
            next_due: Duration::ZERO,
            cursor: None,
            pending_prompts: BTreeMap::new(),
            forced: BTreeSet::new(),
            network_errors: BTreeMap::new(),
        }
    }

    pub fn next_due(&self) -> Duration {
        self.next_due
    }

    pub fn is_due(&self, now: Duration) -> bool {
        now >= self.next_due
    }

    /// Drops verdicts of terminals that are no longer candidates (output resumed, gone), then,
    /// if due at `now`, samples the next batch into `verdicts`. A failed read keeps the
    /// terminal's previous verdict.
    pub fn tick(
        &mut self,
        verdicts: &mut BTreeMap<String, Option<PromptKind>>,
        composers: &mut BTreeMap<String, crate::detect::ComposerState>,
        terminals: &[Terminal],
        screens: &dyn ScreenSource,
        now: Duration,
        wall_ms: i64,
    ) {
        let mut candidates = prompt_sample_candidates(terminals, wall_ms, self.idle_after);
        for terminal in terminals {
            if self.forced.contains(&terminal.handle)
                && terminal.connected
                && !candidates.iter().any(|t| t.handle == terminal.handle)
            {
                candidates.push(terminal);
            }
        }
        self.pending_prompts
            .retain(|handle, _| candidates.iter().any(|t| &t.handle == handle));
        verdicts.retain(|handle, _| candidates.iter().any(|t| &t.handle == handle));
        self.network_errors
            .retain(|handle, _| candidates.iter().any(|t| &t.handle == handle));
        composers.retain(|handle, _| candidates.iter().any(|t| &t.handle == handle));
        if !self.is_due(now) {
            return;
        }
        self.next_due = now + self.interval;
        let handles: Vec<&str> = candidates.iter().map(|t| t.handle.as_str()).collect();
        let mut picked =
            pick_prompt_samples(&handles, verdicts, self.cursor.as_deref(), self.budget);
        for handle in std::mem::take(&mut self.forced) {
            if handles.contains(&handle.as_str()) && !picked.contains(&handle) {
                picked.push(handle);
            }
        }
        for handle in &picked {
            let agent = candidates
                .iter()
                .find(|t| &t.handle == handle)
                .and_then(|t| t.effective_identity());
            match screens.read_screen(handle) {
                Ok(read) => {
                    self.network_errors.remove(handle);
                    if read.status == Some(TerminalStatus::Running)
                        && read.source == Some(crate::orca::ReadSource::Screen)
                        && !read.limited
                        && read.draft.as_deref().is_none_or(|d| d.trim().is_empty())
                        && let Some(error) = crate::detect::connection_error(&read.tail, agent)
                    {
                        self.network_errors.insert(handle.clone(), error);
                    }
                    let reference = self
                        .sources
                        .get(handle)
                        .filter(|_| read.status == Some(TerminalStatus::Running) && !read.limited)
                        .map(|(_, reference)| reference);
                    let mut prompt = crate::prompt::load_pending(&read.tail, agent, reference);
                    if read.limited
                        && let Some(p) = &mut prompt
                    {
                        p.answerability = crate::prompt::Answerability::ViewOnly(
                            "Screen read was limited".into(),
                        );
                    }
                    verdicts.insert(
                        handle.clone(),
                        crate::detect::detect_prompt(&read.tail, agent),
                    );
                    self.pending_prompts.insert(handle.clone(), prompt);
                    composers.insert(
                        handle.clone(),
                        crate::detect::composer_state(&read.tail, agent),
                    );
                }
                Err(err) => log::debug!("{}", describe_error("prompt sample", &err)),
            }
        }
        if let Some(last) = picked.last() {
            self.cursor = Some(last.clone());
        }
    }
}

/// Runs worth fetching tasks for: the coordinator terminal is live, a worker's terminal is live,
/// or the run was updated within `window` of `now_ms`.
pub fn active_run_ids(
    runs: &[Run],
    workers: &[Worker],
    terminals: &[Terminal],
    now_ms: i64,
    window: Duration,
) -> BTreeSet<String> {
    let live: BTreeSet<&str> = terminals.iter().map(|t| t.handle.as_str()).collect();
    let is_live = |handle: Option<&str>| handle.is_some_and(|h| live.contains(h));
    let runs_with_live_worker: BTreeSet<&str> = workers
        .iter()
        .filter(|w| {
            is_live(w.agent_terminal_handle.as_deref())
                || is_live(
                    w.resource
                        .as_ref()
                        .and_then(|r| r.terminal_handle.as_deref()),
                )
        })
        .filter_map(|w| w.run_id.as_deref())
        .collect();
    let cutoff = now_ms.saturating_sub(i64::try_from(window.as_millis()).unwrap_or(i64::MAX));
    runs.iter()
        .filter(|run| {
            is_live(run.coordinator_handle.as_deref())
                || runs_with_live_worker.contains(run.id.as_str())
                || run
                    .updated_at
                    .as_ref()
                    .and_then(|t| t.epoch_ms())
                    .is_some_and(|ms| ms >= cutoff)
        })
        .map(|run| run.id.clone())
        .collect()
}

/// A readable one-line description of a failed call.
pub fn describe_error(call: &str, err: &OrcaError) -> String {
    match err {
        OrcaError::Spawn { .. } => format!("{call}: orca CLI not found ({err})"),
        OrcaError::Timeout { after, .. } => format!("{call}: Orca timed out after {after:?}"),
        OrcaError::Exit { stderr, .. } => {
            let detail = stderr.trim();
            if detail.is_empty() {
                format!("{call}: Orca runtime not reachable")
            } else {
                format!("{call}: Orca runtime not reachable ({detail})")
            }
        }
        OrcaError::Api(api) => format!("{call}: {} ({})", api.message, api.code),
        OrcaError::Json { .. } | OrcaError::Io(_) => format!("{call}: {err}"),
    }
}

/// Which call groups are due in a cycle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Due {
    pub terminals: bool,
    pub runs_workers: bool,
    pub tasks: bool,
    pub inbox: bool,
}

impl Due {
    pub const ALL: Due = Due {
        terminals: true,
        runs_workers: true,
        tasks: true,
        inbox: true,
    };

    pub fn any(&self) -> bool {
        self.terminals || self.runs_workers || self.tasks || self.inbox
    }
}

/// Next-due times per call group, on a monotonic clock measured from poller start.
#[derive(Debug, Clone)]
pub struct Schedule {
    config: PollerConfig,
    next_terminals: Duration,
    next_runs_workers: Duration,
    next_tasks: Duration,
    next_inbox: Duration,
}

impl Schedule {
    /// Everything is due at time zero.
    pub fn new(config: PollerConfig) -> Self {
        Self {
            config,
            next_terminals: Duration::ZERO,
            next_runs_workers: Duration::ZERO,
            next_tasks: Duration::ZERO,
            next_inbox: Duration::ZERO,
        }
    }

    pub fn config(&self) -> &PollerConfig {
        &self.config
    }

    /// Groups due at `now`; each returned group is rescheduled one interval after `now`.
    pub fn take_due(&mut self, now: Duration) -> Due {
        let c = &self.config;
        Due {
            terminals: take(&mut self.next_terminals, now, c.terminals),
            runs_workers: take(&mut self.next_runs_workers, now, c.runs_workers),
            tasks: take(&mut self.next_tasks, now, c.tasks),
            inbox: take(&mut self.next_inbox, now, c.inbox),
        }
    }

    /// Makes every group due immediately.
    pub fn force_all(&mut self) {
        self.next_terminals = Duration::ZERO;
        self.next_runs_workers = Duration::ZERO;
        self.next_tasks = Duration::ZERO;
        self.next_inbox = Duration::ZERO;
    }

    /// The earliest time any group is due.
    pub fn next_due(&self) -> Duration {
        self.next_terminals
            .min(self.next_runs_workers)
            .min(self.next_tasks)
            .min(self.next_inbox)
    }
}

fn take(next: &mut Duration, now: Duration, interval: Duration) -> bool {
    if now >= *next {
        *next = now + interval;
        true
    } else {
        false
    }
}

/// Key for a retained error, so a failure is reported until that call next succeeds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum CallKey {
    Terminals,
    Runs,
    Workers,
    Tasks(String),
    Gates(String),
    Inbox,
    Worktrees,
    AgentProcesses,
}

/// The poller's merge state: latest values plus outstanding errors. Pure apart from the calls
/// into the [`ClanSource`], so tests can drive it with a fake source and clock.
pub struct PollState {
    schedule: Schedule,
    sampler: PromptSampler,
    data: ClanData,
    errors: BTreeMap<CallKey, String>,
    process_evidence: BTreeMap<String, Terminal>,
    session_evidence: BTreeMap<String, Terminal>,
    process_checked_ms: Option<i64>,
    next_runtime_check: Duration,
    /// Gets each successful `terminal list` as [`PollerCommand::TerminalActivity`] as soon as it
    /// arrives, ahead of the rest of the cycle, so the screen watch wakes on new output.
    activity: Option<Sender<PollerCommand>>,
}

impl PollState {
    pub fn new(config: PollerConfig) -> Self {
        Self {
            activity: None,
            sampler: PromptSampler::new(&config),
            schedule: Schedule::new(config),
            data: ClanData::default(),
            errors: BTreeMap::new(),
            process_evidence: BTreeMap::new(),
            session_evidence: BTreeMap::new(),
            process_checked_ms: None,
            next_runtime_check: Duration::ZERO,
        }
    }

    pub fn schedule(&self) -> &Schedule {
        &self.schedule
    }

    /// Sends every successful `terminal list` to `screen` (see [`Self::activity`]).
    pub fn with_activity(mut self, screen: Sender<PollerCommand>) -> Self {
        self.activity = Some(screen);
        self
    }

    pub fn force_all(&mut self) {
        self.schedule.force_all();
    }

    /// When the next call group or prompt sample is due.
    pub fn next_due(&self) -> Duration {
        self.schedule.next_due().min(self.sampler.next_due())
    }

    /// Polls whatever is due at monotonic time `now`; returns a snapshot if anything was polled.
    pub fn tick(
        &mut self,
        source: &dyn ClanSource,
        now: Duration,
        wall_ms: i64,
    ) -> Option<ClanData> {
        self.poll(source, None, now, wall_ms)
    }

    /// [`Self::tick`] plus background prompt sampling ([`PromptSampler`]) into
    /// [`ClanData::needs_input`].
    pub fn tick_with_screens(
        &mut self,
        source: &dyn ClanSource,
        screens: &dyn ScreenSource,
        now: Duration,
        wall_ms: i64,
    ) -> Option<ClanData> {
        self.poll(source, Some(screens), now, wall_ms)
    }

    fn poll(
        &mut self,
        source: &dyn ClanSource,
        screens: Option<&dyn ScreenSource>,
        now: Duration,
        wall_ms: i64,
    ) -> Option<ClanData> {
        let due = self.schedule.take_due(now);
        let sample_due = screens.is_some() && self.sampler.is_due(now);
        if !due.any() && !sample_due {
            return None;
        }
        if due.terminals {
            let check_runtime = take(&mut self.next_runtime_check, now, Duration::from_secs(15));
            let runtime_before = check_runtime.then(|| source.runtime_id()).flatten();
            let result = source.terminal_list();
            let runtime_after = check_runtime.then(|| source.runtime_id()).flatten();
            self.data.runtime_id = runtime_before.filter(|r| Some(r) == runtime_after.as_ref());
            self.apply(
                CallKey::Terminals,
                "terminal list",
                result,
                |d, (v, truncated)| {
                    d.agent_history.extend(
                        v.iter()
                            .filter(|t| t.agent_identity.is_some())
                            .map(|t| t.handle.clone()),
                    );
                    d.terminals = v;
                    d.terminals_truncated = truncated;
                    d.terminals_polled_at_ms = Some(wall_ms);
                },
            );
            if self.errors.contains_key(&CallKey::Terminals) {
                self.data.plain_commands.clear();
                self.data.failed_polls += 1;
            } else {
                self.data.failed_polls = 0;
                self.data.fresh_at_ms = Some(wall_ms);
            }
        }
        for terminal in &mut self.data.terminals {
            terminal.session_identity = None;
            terminal.codex_rollout = None;
            if let Some(observed) = self.session_evidence.get(&terminal.handle) {
                terminal.copy_session_identity(observed);
            }
        }
        if due.terminals
            && !self.errors.contains_key(&CallKey::Terminals)
            && let Some(screen) = &self.activity
        {
            let activity = self
                .data
                .terminals
                .iter()
                .map(|t| (t.handle.clone(), TerminalActivity::of(t)))
                .collect();
            let _ = screen.send(PollerCommand::TerminalActivity(activity));
        }
        if due.runs_workers {
            let result = source.runs();
            self.apply(CallKey::Runs, "run list", result, |d, v| d.runs = v);
            let result = source.workers();
            self.apply(CallKey::Workers, "worker list", result, |d, v| {
                d.workers = v
            });
            let result = source.worktrees();
            self.apply(CallKey::Worktrees, "worktree list", result, |d, v| {
                d.worktree_names = crate::clan::chosen_worktree_names(&v);
                d.worktrees = v;
            });
        }
        if due.runs_workers {
            // Clear on error: stale process evidence must never authorize input.
            self.process_evidence.clear();
            self.process_checked_ms = Some(wall_ms);
            match source.agent_processes(&self.data.terminals) {
                Ok(evidence) => {
                    self.errors.remove(&CallKey::AgentProcesses);
                    for terminal in &self.data.terminals {
                        if let Some(process) = evidence.get(&terminal.handle) {
                            let mut observed = terminal.clone();
                            (observed.agent_process, observed.agent_started_ms) = process.clone();
                            self.process_evidence
                                .insert(terminal.handle.clone(), observed);
                        }
                    }
                }
                Err(err) => {
                    self.errors.insert(
                        CallKey::AgentProcesses,
                        describe_error("agent processes", &err),
                    );
                }
            }
        }
        for terminal in &mut self.data.terminals {
            terminal.agent_process = crate::orca::processes::AgentProcess::Unknown;
            terminal.agent_started_ms = None;
            if self
                .process_checked_ms
                .is_some_and(|at| wall_ms.saturating_sub(at) <= 15_000)
                && let Some(observed) = self.process_evidence.get(&terminal.handle)
                && observed.incarnation_id == terminal.incarnation_id
                && observed.pty_id == terminal.pty_id
            {
                terminal.agent_process = observed.agent_process.clone();
                terminal.agent_started_ms = observed.agent_started_ms;
                match &terminal.agent_process {
                    crate::orca::processes::AgentProcess::Running { agent, .. } => {
                        terminal.agent_identity = Some(agent.clone())
                    }
                    crate::orca::processes::AgentProcess::Absent => terminal.agent_identity = None,
                    crate::orca::processes::AgentProcess::Unknown => {}
                }
            }
        }
        self.data.agent_history.extend(
            self.data
                .terminals
                .iter()
                .filter(|t| t.agent_identity.is_some())
                .map(|t| t.handle.clone()),
        );
        if due.tasks {
            self.poll_tasks(source, wall_ms);
        }
        if due.inbox {
            let result = source.inbox(self.schedule.config().inbox_limit);
            self.apply(CallKey::Inbox, "inbox", result, |d, v| d.inbox = v);
        }
        if let Some(screens) = screens {
            let data = &mut self.data;
            self.sampler.tick(
                &mut data.needs_input,
                &mut data.composers,
                &data.terminals,
                screens,
                now,
                wall_ms,
            );
            data.network_errors.clone_from(&self.sampler.network_errors);
            data.pending_prompts
                .clone_from(&self.sampler.pending_prompts);
        }
        self.data.polled_at_ms = wall_ms;
        self.data.errors = self.errors.values().cloned().collect();
        if due.terminals && !self.errors.contains_key(&CallKey::Terminals) {
            self.data.plain_commands = source.plain_commands(&self.data);
        }
        Some(self.data.clone())
    }

    fn poll_tasks(&mut self, source: &dyn ClanSource, wall_ms: i64) {
        let active = active_run_ids(
            &self.data.runs,
            &self.data.workers,
            &self.data.terminals,
            wall_ms,
            ACTIVE_RUN_WINDOW,
        );
        self.data.tasks.retain(|id, _| active.contains(id));
        self.data.gates.retain(|id, _| active.contains(id));
        self.errors
            .retain(|key, _| !matches!(key, CallKey::Tasks(id) | CallKey::Gates(id) if !active.contains(id)));
        for run_id in active {
            let gates = source.gates(&run_id);
            self.apply(
                CallKey::Gates(run_id.clone()),
                &format!("gate list for {run_id}"),
                gates,
                |d, v| {
                    d.gates.insert(run_id.clone(), v);
                },
            );
            match source.tasks(&run_id) {
                Ok(tasks) => {
                    self.errors.remove(&CallKey::Tasks(run_id.clone()));
                    self.data.tasks.insert(run_id, tasks);
                }
                Err(err) => {
                    let msg = describe_error(&format!("task list for {run_id}"), &err);
                    self.errors.insert(CallKey::Tasks(run_id), msg);
                }
            }
        }
    }

    fn apply<T>(
        &mut self,
        key: CallKey,
        call: &str,
        result: Result<T, OrcaError>,
        store: impl FnOnce(&mut ClanData, T),
    ) {
        match result {
            Ok(value) => {
                store(&mut self.data, value);
                self.errors.remove(&key);
            }
            Err(err) => {
                self.errors.insert(key, describe_error(call, &err));
            }
        }
    }
}

/// Callback that wakes the UI after a snapshot or screen update is sent.
pub type Repaint = Box<dyn Fn() + Send + Sync>;

/// Handle to the clan, screen and card pollers. Dropping it shuts down and joins them.
pub struct Poller {
    snapshots: Receiver<ClanData>,
    screens: Receiver<ScreenUpdate>,
    commands: Sender<PollerCommand>,
    screen_commands: Sender<PollerCommand>,
    threads: Vec<JoinHandle<()>>,
}

impl Poller {
    pub fn spawn(
        source: impl ClanSource + ScreenSource + Clone,
        config: PollerConfig,
        repaint: Option<Repaint>,
    ) -> Poller {
        let repaint = repaint.map(Arc::new);
        let (snap_tx, snap_rx) = crossbeam_channel::bounded(SNAPSHOT_BUFFER);
        let (screen_tx, screen_rx) = crossbeam_channel::bounded(SCREEN_BUFFER);
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        let (screen_cmd_tx, screen_cmd_rx) = crossbeam_channel::unbounded();

        let screen_source = source.clone();
        let screen_watch = ScreenWatch::new(config.screen, config.screen_idle);
        let screen_repaint = repaint.clone();
        let screen_backlog = screen_rx.clone();
        let screen_thread = std::thread::Builder::new()
            .name("orca-screen".into())
            .spawn(move || {
                screen_loop(
                    &screen_source,
                    screen_watch,
                    screen_repaint.as_deref(),
                    &screen_tx,
                    &screen_backlog,
                    &screen_cmd_rx,
                )
            })
            .expect("spawn screen poller thread");
        let cards = cards::CardPoller::spawn(source.clone());
        let state = PollState::new(config).with_activity(screen_cmd_tx.clone());
        let clan_thread = std::thread::Builder::new()
            .name("orca-poller".into())
            .spawn(move || {
                run_loop(
                    &source,
                    &source,
                    state,
                    repaint.as_deref(),
                    &snap_tx,
                    &cmd_rx,
                    cards,
                )
            })
            .expect("spawn poller thread");
        Poller {
            snapshots: snap_rx,
            screens: screen_rx,
            commands: cmd_tx,
            screen_commands: screen_cmd_tx,
            threads: vec![clan_thread, screen_thread],
        }
    }

    /// Snapshots from the poller, oldest first.
    pub fn rx(&self) -> &Receiver<ClanData> {
        &self.snapshots
    }

    /// The newest pending snapshot, discarding older ones; `None` if nothing new arrived.
    pub fn latest(&self) -> Option<ClanData> {
        self.snapshots.try_iter().last()
    }

    /// The newest pending screen update, discarding older ones; `None` if nothing new arrived.
    pub fn latest_screen(&self) -> Option<ScreenUpdate> {
        self.screens.try_iter().last()
    }

    pub fn send(&self, cmd: PollerCommand) {
        // The threads only exit on Shutdown or a dropped handle, so a failed send is moot.
        match cmd {
            PollerCommand::PromptSources(sources) => {
                let _ = self
                    .commands
                    .send(PollerCommand::PromptSources(sources.clone()));
                let _ = self
                    .screen_commands
                    .send(PollerCommand::PromptSources(sources));
            }
            PollerCommand::SessionIdentities(terminals) => {
                let _ = self
                    .screen_commands
                    .send(PollerCommand::SessionIdentities(terminals.clone()));
                let _ = self
                    .commands
                    .send(PollerCommand::SessionIdentities(terminals));
            }
            PollerCommand::WatchScreen(_)
            | PollerCommand::RefreshScreen
            | PollerCommand::WindowActive(_)
            | PollerCommand::TerminalActivity(_) => {
                let _ = self.screen_commands.send(cmd);
            }
            PollerCommand::RefreshNow | PollerCommand::RefreshPrompt(_) => {
                let _ = self.commands.send(cmd);
            }
            PollerCommand::Shutdown => {
                let _ = self.screen_commands.send(PollerCommand::Shutdown);
                let _ = self.commands.send(PollerCommand::Shutdown);
            }
        }
    }
}

impl Drop for Poller {
    fn drop(&mut self) {
        self.send(PollerCommand::Shutdown);
        for thread in self.threads.drain(..) {
            if thread.join().is_err() {
                log::error!("poller thread panicked");
            }
        }
    }
}

fn screen_loop(
    source: &dyn ScreenSource,
    mut watch: ScreenWatch,
    repaint: Option<&Repaint>,
    updates: &Sender<ScreenUpdate>,
    backlog: &Receiver<ScreenUpdate>,
    commands: &Receiver<PollerCommand>,
) {
    let start = Instant::now();
    loop {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            watch.tick(source, start.elapsed(), wall_clock_ms())
        }));
        match result {
            Ok(Some(update)) => {
                let mut pending = Some(update);
                while let Some(update) = pending.take() {
                    match updates.try_send(update) {
                        Ok(()) => {
                            if let Some(repaint) = repaint {
                                repaint();
                            }
                        }
                        // The UI is behind: drop the stale backlog, keep the newest.
                        Err(TrySendError::Full(update)) => {
                            while backlog.try_recv().is_ok() {}
                            pending = Some(update);
                        }
                        Err(TrySendError::Disconnected(_)) => return,
                    }
                }
            }
            Ok(None) => {}
            Err(_) => log::error!("screen read panicked; continuing"),
        }
        let command = match watch.next_due() {
            Some(due) => commands.recv_timeout(due.saturating_sub(start.elapsed())),
            None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match command {
            Ok(PollerCommand::PromptSources(sources)) => watch.sources = sources,
            Ok(PollerCommand::SessionIdentities(terminals)) => {
                watch.identities = terminals
                    .iter()
                    .filter_map(|t| {
                        t.effective_identity()
                            .cloned()
                            .map(|a| (t.handle.clone(), a))
                    })
                    .collect();
            }
            Ok(PollerCommand::WatchScreen(handle)) => watch.set(handle, start.elapsed()),
            Ok(PollerCommand::RefreshScreen) => watch.refresh(start.elapsed()),
            Ok(PollerCommand::WindowActive(active)) => watch.set_active(active, start.elapsed()),
            Ok(PollerCommand::TerminalActivity(activity)) => {
                watch.observe(activity, start.elapsed());
            }
            Ok(PollerCommand::RefreshNow | PollerCommand::RefreshPrompt(_))
            | Err(RecvTimeoutError::Timeout) => {}
            Ok(PollerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn run_loop(
    source: &dyn ClanSource,
    screens: &dyn ScreenSource,
    mut state: PollState,
    repaint: Option<&Repaint>,
    snapshots: &Sender<ClanData>,
    commands: &Receiver<PollerCommand>,
    mut cards: cards::CardPoller,
) {
    let start = Instant::now();
    let mut shell_sweeper = crate::shells::Sweeper::default();
    let mut next_shell_sweep = Duration::from_secs(30);
    loop {
        if start.elapsed() >= next_shell_sweep {
            if let Err(e) = source.sweep_shells(&mut shell_sweeper) {
                log::warn!("owned shell cleanup: {e}");
            }
            next_shell_sweep = start.elapsed() + Duration::from_secs(30);
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            state.tick_with_screens(source, screens, start.elapsed(), wall_clock_ms())
        }));
        match result {
            Ok(Some(mut snapshot)) => {
                cards.enrich(&mut snapshot.worktrees);
                match snapshots.try_send(snapshot) {
                    Ok(()) => {
                        if let Some(repaint) = repaint {
                            repaint();
                        }
                    }
                    Err(TrySendError::Full(_)) => log::debug!("UI behind; dropped a clan snapshot"),
                    Err(TrySendError::Disconnected(_)) => return,
                }
            }
            Ok(None) => {}
            Err(_) => log::error!("poll cycle panicked; continuing"),
        }
        let wait = state.next_due().saturating_sub(start.elapsed());
        match commands.recv_timeout(wait) {
            Ok(PollerCommand::RefreshNow) => state.force_all(),
            Ok(PollerCommand::RefreshPrompt(handle)) => {
                state.data.pending_prompts.remove(&handle);
                state.data.needs_input.remove(&handle);
                state.sampler.pending_prompts.remove(&handle);
                state.sampler.forced.insert(handle);
                state.sampler.next_due = Duration::ZERO;
                state.force_all();
            }
            Ok(PollerCommand::PromptSources(sources)) => state.sampler.sources = sources,
            Ok(PollerCommand::SessionIdentities(terminals)) => {
                state.session_evidence = terminals
                    .into_iter()
                    .map(|t| (t.handle.clone(), t))
                    .collect();
            }
            // Routed to the screen thread by `Poller::send`.
            Ok(
                PollerCommand::WatchScreen(_)
                | PollerCommand::RefreshScreen
                | PollerCommand::WindowActive(_)
                | PollerCommand::TerminalActivity(_),
            ) => {}
            Ok(PollerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn wall_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::orca::{ApiError, Timestamp, WorkerResource};

    const NOW_MS: i64 = 1_790_000_000_000;
    const HOUR_MS: i64 = 60 * 60 * 1000;

    fn terminal(handle: &str) -> Terminal {
        Terminal {
            handle: handle.into(),
            connected: true,
            ..Default::default()
        }
    }

    fn run(id: &str, coordinator: Option<&str>, updated_ms: Option<i64>) -> Run {
        Run {
            id: id.into(),
            coordinator_handle: coordinator.map(Into::into),
            updated_at: updated_ms.map(Timestamp::Millis),
            ..Default::default()
        }
    }

    fn worker(run_id: &str, handle: Option<&str>, resource_handle: Option<&str>) -> Worker {
        Worker {
            dispatch_id: format!("d-{run_id}"),
            task_id: None,
            run_id: Some(run_id.into()),
            worker_state: None,
            dispatch_status: None,
            agent_terminal_handle: handle.map(Into::into),
            terminal_state: None,
            resource: resource_handle.map(|h| WorkerResource {
                terminal_handle: Some(h.into()),
                ..Default::default()
            }),
        }
    }

    fn api_error(msg: &str) -> OrcaError {
        OrcaError::Api(ApiError {
            code: "runtime_unavailable".into(),
            message: msg.into(),
            data: serde_json::Value::Null,
        })
    }

    #[derive(Default)]
    struct Calls {
        terminals: usize,
        runs: usize,
        workers: usize,
        tasks: Vec<String>,
        gates: Vec<String>,
        inbox: usize,
        screens: Vec<String>,
    }

    /// Scripted source: returns the configured data, failing calls whose flag is set.
    #[derive(Default, Clone)]
    struct Fake {
        inner: Arc<Mutex<FakeInner>>,
    }

    #[derive(Default)]
    struct FakeInner {
        terminals: Vec<Terminal>,
        runs: Vec<Run>,
        workers: Vec<Worker>,
        process_evidence: BTreeMap<String, crate::orca::processes::AgentProcess>,
        fail_processes: bool,
        fail_terminals: bool,
        fail_runs: bool,
        fail_tasks_for: Option<String>,
        fail_screen: bool,
        fail_gates: bool,
        gates: Vec<crate::orca::gates::Gate>,
        /// Screen rows per handle; others get a generic line.
        screen_rows: BTreeMap<String, Vec<String>>,
        calls: Calls,
    }

    impl Fake {
        fn with<R>(&self, f: impl FnOnce(&mut FakeInner) -> R) -> R {
            f(&mut self.inner.lock().unwrap())
        }
    }

    impl ClanSource for Fake {
        fn agent_processes(
            &self,
            _: &[Terminal],
        ) -> Result<BTreeMap<String, crate::orca::processes::Observation>, OrcaError> {
            self.with(|s| {
                if s.fail_processes {
                    Err(api_error("process scan unavailable"))
                } else {
                    Ok(s.process_evidence
                        .iter()
                        .map(|(k, v)| (k.clone(), (v.clone(), None)))
                        .collect())
                }
            })
        }

        fn gates(&self, run: &str) -> Result<Vec<crate::orca::gates::Gate>, OrcaError> {
            self.with(|s| {
                s.calls.gates.push(run.into());
                if s.fail_gates {
                    Err(api_error("gate list failed"))
                } else {
                    Ok(s.gates.clone())
                }
            })
        }
        fn terminals(&self) -> Result<Vec<Terminal>, OrcaError> {
            self.with(|s| {
                s.calls.terminals += 1;
                if s.fail_terminals {
                    Err(api_error("Orca runtime not reachable"))
                } else {
                    Ok(s.terminals.clone())
                }
            })
        }

        fn runs(&self) -> Result<Vec<Run>, OrcaError> {
            self.with(|s| {
                s.calls.runs += 1;
                if s.fail_runs {
                    Err(OrcaError::Exit {
                        status: Some(1),
                        stderr: "connect ECONNREFUSED".into(),
                        stdout: String::new(),
                    })
                } else {
                    Ok(s.runs.clone())
                }
            })
        }

        fn workers(&self) -> Result<Vec<Worker>, OrcaError> {
            self.with(|s| {
                s.calls.workers += 1;
                Ok(s.workers.clone())
            })
        }

        fn tasks(&self, run_id: &str) -> Result<Vec<Task>, OrcaError> {
            self.with(|s| {
                s.calls.tasks.push(run_id.into());
                if s.fail_tasks_for.as_deref() == Some(run_id) {
                    Err(api_error("run gone"))
                } else {
                    Ok(Vec::new())
                }
            })
        }

        fn inbox(&self, _limit: u64) -> Result<Vec<InboxMessage>, OrcaError> {
            self.with(|s| {
                s.calls.inbox += 1;
                Ok(Vec::new())
            })
        }
    }

    impl ScreenSource for Fake {
        fn read_screen(&self, handle: &str) -> Result<TerminalRead, OrcaError> {
            self.with(|s| {
                s.calls.screens.push(handle.into());
                if s.fail_screen {
                    return Err(api_error("terminal gone"));
                }
                Ok(TerminalRead {
                    handle: handle.into(),
                    status: Some(TerminalStatus::Running),
                    tail: s.screen_rows.get(handle).cloned().unwrap_or_else(|| {
                        vec![format!("{handle} line {}", s.calls.screens.len())]
                    }),
                    truncated: false,
                    limited: false,
                    oldest_cursor: None,
                    next_cursor: None,
                    latest_cursor: None,
                    returned_line_count: None,
                    source: Some(crate::orca::ReadSource::Screen),
                    draft: None,
                })
            })
        }
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn process_recovery_survives_polls_and_restart_but_not_incarnation_changes_or_scan_failure() {
        use crate::orca::processes::AgentProcess;
        let fake = Fake::default();
        fake.with(|s| {
            s.terminals = vec![Terminal {
                handle: "coord".into(),
                pty_id: Some("pty".into()),
                incarnation_id: Some("one".into()),
                connected: true,
                writable: true,
                orphaned: true,
                ..Default::default()
            }];
            s.process_evidence.insert(
                "coord".into(),
                AgentProcess::Running {
                    agent: AgentIdentity::Claude,
                    foreground: true,
                },
            );
        });
        let mut poll = PollState::new(PollerConfig::default());
        for seconds in [0, 2] {
            let data = poll
                .tick(&fake, Duration::from_secs(seconds), seconds as i64 * 1000)
                .unwrap();
            assert_eq!(
                data.terminals[0].agent_identity,
                Some(AgentIdentity::Claude)
            );
            assert!(crate::detect::claude_session_live(&data.terminals[0]));
        }
        let restarted = PollState::new(PollerConfig::default())
            .tick(&fake, Duration::ZERO, 3000)
            .unwrap();
        assert!(crate::detect::claude_session_live(&restarted.terminals[0]));
        fake.with(|s| s.terminals[0].incarnation_id = Some("replacement".into()));
        let replaced = poll.tick(&fake, Duration::from_secs(4), 4000).unwrap();
        assert_eq!(replaced.terminals[0].agent_process, AgentProcess::Unknown);
        assert_eq!(replaced.terminals[0].agent_identity, None);
        fake.with(|s| s.fail_processes = true);
        let failed = poll.tick(&fake, Duration::from_secs(10), 10_000).unwrap();
        assert_eq!(failed.terminals[0].agent_process, AgentProcess::Unknown);
        assert!(!crate::detect::claude_session_live(&failed.terminals[0]));
        fake.with(|s| {
            s.fail_processes = false;
            s.terminals[0].agent_identity = Some(AgentIdentity::Claude);
            s.process_evidence
                .insert("coord".into(), AgentProcess::Absent);
        });
        let exited = poll.tick(&fake, Duration::from_secs(20), 20_000).unwrap();
        assert_eq!(exited.terminals[0].agent_identity, None);
        assert!(
            exited.agent_history.contains("coord"),
            "exited agents must never become objects"
        );
    }

    #[test]
    fn default_config_matches_spec() {
        let c = PollerConfig::default();
        assert_eq!(c.terminals, secs(2));
        assert_eq!(c.runs_workers, secs(10));
        assert_eq!(c.tasks, secs(10));
        assert_eq!(c.inbox, secs(5));
        assert_eq!(c.inbox_limit, 300);
        assert_eq!(c.screen, ms(500));
        assert_eq!(c.screen_idle, secs(5));
    }

    #[test]
    fn schedule_follows_cadence() {
        let mut s = Schedule::new(PollerConfig::default());
        assert_eq!(s.take_due(secs(0)), Due::ALL);
        assert!(!s.take_due(secs(1)).any());
        assert_eq!(s.next_due(), secs(2));
        let d = s.take_due(secs(2));
        assert!(d.terminals && !d.inbox && !d.runs_workers && !d.tasks);
        let d = s.take_due(secs(5));
        assert!(d.terminals && d.inbox && !d.runs_workers);
        let d = s.take_due(secs(10));
        assert_eq!(d, Due::ALL);
    }

    #[test]
    fn schedule_force_all_makes_everything_due() {
        let mut s = Schedule::new(PollerConfig::default());
        s.take_due(secs(0));
        s.force_all();
        assert_eq!(s.next_due(), Duration::ZERO);
        assert_eq!(s.take_due(secs(1)), Due::ALL);
        // Rescheduled relative to the forced poll.
        assert_eq!(s.next_due(), secs(3));
    }

    #[test]
    fn call_counts_over_twenty_seconds() {
        let fake = Fake::default();
        fake.with(|s| s.runs = vec![run("r1", None, Some(NOW_MS))]);
        let mut state = PollState::new(PollerConfig::default());
        let mut snapshots = 0;
        for ms in (0..20_000).step_by(100) {
            if state
                .tick(&fake, Duration::from_millis(ms), NOW_MS)
                .is_some()
            {
                snapshots += 1;
            }
        }
        fake.with(|s| {
            assert_eq!(s.calls.terminals, 10);
            assert_eq!(s.calls.runs, 2);
            assert_eq!(s.calls.workers, 2);
            assert_eq!(s.calls.tasks, vec!["r1", "r1"]);
            assert_eq!(s.calls.gates, vec!["r1", "r1"]);
            assert_eq!(s.calls.inbox, 4);
        });
        assert_eq!(snapshots, 12);
    }

    /// A screen watch with the default cadence: 500 ms while changing, backing off to 5 s.
    fn watch() -> ScreenWatch {
        let config = PollerConfig::default();
        ScreenWatch::new(config.screen, config.screen_idle)
    }

    /// Makes `handle`'s screen show `rows` on every read.
    fn show(fake: &Fake, handle: &str, rows: &[&str]) {
        let rows = rows.iter().map(|r| (*r).to_owned()).collect();
        fake.with(|s| s.screen_rows.insert(handle.into(), rows));
    }

    /// Read times of `updates`, in ms of the fake clock.
    fn read_times(updates: &[ScreenUpdate]) -> Vec<i64> {
        updates.iter().map(|u| u.read_at_ms - NOW_MS).collect()
    }

    /// A `terminal list` holding one terminal.
    fn listed(
        handle: &str,
        last_output_ms: Option<i64>,
        connected: bool,
        orphaned: bool,
    ) -> BTreeMap<String, TerminalActivity> {
        let activity = TerminalActivity {
            last_output_ms,
            connected,
            orphaned,
        };
        BTreeMap::from([(handle.to_owned(), activity)])
    }

    /// Ticks `watch` every 100 ms over `[from, to)`, returning the updates.
    fn run_watch(watch: &mut ScreenWatch, fake: &Fake, from: u64, to: u64) -> Vec<ScreenUpdate> {
        (from..to)
            .step_by(100)
            .filter_map(|t| watch.tick(fake, ms(t), NOW_MS + t as i64))
            .collect()
    }

    #[test]
    fn both_samplers_handle_unmapped_prompts_and_normal_screens() {
        let fake = Fake::default();
        let mut watch = ScreenWatch::new(ms(1), ms(1));
        watch.identities.insert("t1".into(), AgentIdentity::Claude);
        watch.set(Some("t1".into()), ms(0));
        let mut sampler = PromptSampler::new(&PollerConfig::default());
        let mut t = terminal("t1");
        t.agent_identity = Some(AgentIdentity::Claude);
        let mut verdicts = BTreeMap::new();
        let mut composers = BTreeMap::new();
        let mut screens = vec![];
        for file in std::fs::read_dir("tests/fixtures/screens")
            .unwrap()
            .flatten()
        {
            let name = file.file_name().to_string_lossy().to_string();
            if name.contains("idle") || name.contains("working") {
                screens.push((
                    std::fs::read_to_string(file.path())
                        .unwrap()
                        .lines()
                        .map(str::to_owned)
                        .collect(),
                    false,
                    if name.starts_with("codex") {
                        AgentIdentity::Codex
                    } else {
                        AgentIdentity::Claude
                    },
                ));
            }
        }
        for name in ["claude-initial", "claude-bypass", "claude-second"] {
            let read: TerminalRead = serde_json::from_str(
                &std::fs::read_to_string(format!("tests/fixtures/prompts/{name}.json")).unwrap(),
            )
            .unwrap();
            screens.push((read.tail, true, AgentIdentity::Claude));
        }
        for (i, (rows, pending, agent)) in screens.into_iter().enumerate() {
            watch.identities.insert("t1".into(), agent.clone());
            t.agent_identity = Some(agent);
            fake.with(|s| {
                s.screen_rows.insert("t1".into(), rows);
            });
            let update = watch.tick(&fake, ms(i as u64), NOW_MS).unwrap();
            assert_eq!(update.pending_prompt.is_some(), pending);
            sampler.next_due = Duration::ZERO;
            sampler.forced.insert("t1".into());
            sampler.tick(
                &mut verdicts,
                &mut composers,
                &[t.clone()],
                &fake,
                ms(i as u64),
                NOW_MS,
            );
            assert_eq!(sampler.pending_prompts["t1"].is_some(), pending);
        }
    }

    #[test]
    fn screen_watch_idle_until_a_handle_is_set() {
        let fake = Fake::default();
        let mut watch = watch();
        assert_eq!(watch.next_due(), None);
        assert!(run_watch(&mut watch, &fake, 0, 2000).is_empty());
        fake.with(|s| assert!(s.calls.screens.is_empty()));
    }

    #[test]
    fn screen_watch_reads_on_cadence() {
        let fake = Fake::default();
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        let updates = run_watch(&mut watch, &fake, 0, 2000);
        let times: Vec<i64> = updates.iter().map(|u| u.read_at_ms - NOW_MS).collect();
        assert_eq!(times, vec![0, 500, 1000, 1500]);
        assert!(
            updates
                .iter()
                .all(|u| u.handle == "t1" && u.error.is_none())
        );
        assert_eq!(updates[0].lines, vec!["t1 line 1"]);
        assert_eq!(updates[0].status, Some(TerminalStatus::Running));
    }

    #[test]
    fn screen_watch_switches_handle_immediately() {
        let fake = Fake::default();
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        run_watch(&mut watch, &fake, 0, 700);
        watch.set(Some("t2".into()), ms(700));
        assert_eq!(watch.next_due(), Some(ms(700)));
        let updates = run_watch(&mut watch, &fake, 700, 1300);
        let handles: Vec<&str> = updates.iter().map(|u| u.handle.as_str()).collect();
        assert_eq!(handles, vec!["t2", "t2"]);
        fake.with(|s| assert_eq!(s.calls.screens, vec!["t1", "t1", "t2", "t2"]));
    }

    #[test]
    fn screen_watch_refresh_reads_early() {
        let fake = Fake::default();
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        run_watch(&mut watch, &fake, 0, 200);
        watch.refresh(ms(200));
        let times: Vec<i64> = run_watch(&mut watch, &fake, 200, 1000)
            .iter()
            .map(|u| u.read_at_ms - NOW_MS)
            .collect();
        assert_eq!(times, vec![200, 700]);
        // Refreshing never delays a read that's already due sooner.
        watch.refresh(ms(5000));
        assert_eq!(watch.next_due(), Some(ms(1200)));
    }

    #[test]
    fn screen_watch_stops_on_none() {
        let fake = Fake::default();
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        run_watch(&mut watch, &fake, 0, 600);
        watch.set(None, ms(600));
        assert_eq!(watch.next_due(), None);
        assert!(run_watch(&mut watch, &fake, 600, 3000).is_empty());
        fake.with(|s| assert_eq!(s.calls.screens.len(), 2));
    }

    #[test]
    fn screen_watch_failure_keeps_last_lines_for_the_same_handle() {
        let fake = Fake::default();
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        let good = watch.tick(&fake, ms(0), NOW_MS).unwrap();
        fake.with(|s| s.fail_screen = true);
        let failed = watch.tick(&fake, ms(500), NOW_MS + 500).unwrap();
        assert_eq!(failed.lines, good.lines);
        assert!(failed.error.as_deref().unwrap().contains("terminal gone"));

        // A new handle starts without borrowed lines.
        watch.set(Some("t2".into()), ms(600));
        let other = watch.tick(&fake, ms(600), NOW_MS + 600).unwrap();
        assert!(other.lines.is_empty());
        assert!(other.error.is_some());
    }

    #[test]
    fn screen_watch_backs_off_while_the_screen_is_unchanged() {
        let fake = Fake::default();
        show(&fake, "t1", &["❯"]);
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        let updates = run_watch(&mut watch, &fake, 0, 20_000);
        // Each unchanged read doubles the wait, up to the 5 s ceiling.
        assert_eq!(
            read_times(&updates),
            vec![0, 500, 1500, 3500, 7500, 12_500, 17_500]
        );
        assert!(updates.iter().all(|u| u.lines == vec!["❯"]));
    }

    #[test]
    fn screen_watch_stays_fast_while_the_screen_changes_and_slows_after() {
        let fake = Fake::default();
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        // The fake's default rows change on every read.
        let busy = run_watch(&mut watch, &fake, 0, 3000);
        assert_eq!(read_times(&busy), vec![0, 500, 1000, 1500, 2000, 2500]);
        show(&fake, "t1", &["❯"]);
        // 3000 sees the new rows (a change); the ones after are unchanged.
        let quiet = run_watch(&mut watch, &fake, 3000, 12_000);
        assert_eq!(read_times(&quiet), vec![3000, 3500, 4500, 6500, 10_500]);
        show(&fake, "t1", &["working"]);
        let resumed = run_watch(&mut watch, &fake, 12_000, 17_000);
        assert_eq!(read_times(&resumed), vec![15_500, 16_000]);
    }

    #[test]
    fn screen_watch_reads_dormant_terminals_at_the_slow_cadence_from_the_start() {
        for (connected, orphaned) in [(false, false), (true, true)] {
            let fake = Fake::default();
            show(&fake, "t1", &["❯"]);
            let mut watch = watch();
            watch.observe(
                listed("t1", Some(NOW_MS - HOUR_MS), connected, orphaned),
                ms(0),
            );
            watch.set(Some("t1".into()), ms(0));
            let updates = run_watch(&mut watch, &fake, 0, 16_000);
            assert_eq!(read_times(&updates), vec![0, 5000, 10_000, 15_000]);
        }
    }

    #[test]
    fn orphaned_terminals_with_recent_output_are_not_dormant() {
        let quiet = TerminalActivity {
            last_output_ms: Some(NOW_MS - 60_000),
            connected: true,
            orphaned: true,
        };
        assert!(quiet.dormant(NOW_MS));
        let never = TerminalActivity {
            last_output_ms: None,
            ..quiet
        };
        assert!(never.dormant(NOW_MS));
        let working = TerminalActivity {
            last_output_ms: Some(NOW_MS - 2000),
            ..quiet
        };
        assert!(!working.dormant(NOW_MS));
        let attached = TerminalActivity {
            orphaned: false,
            ..quiet
        };
        assert!(!attached.dormant(NOW_MS));
        let gone = TerminalActivity {
            connected: false,
            ..working
        };
        assert!(gone.dormant(NOW_MS));

        let fake = Fake::default();
        let mut watch = watch();
        watch.observe(listed("t1", Some(NOW_MS - 2000), true, true), ms(0));
        watch.set(Some("t1".into()), ms(0));
        let updates = run_watch(&mut watch, &fake, 0, 1200);
        assert_eq!(read_times(&updates), vec![0, 500, 1000]);
    }

    #[test]
    fn screen_watch_reads_at_once_on_new_output() {
        let fake = Fake::default();
        show(&fake, "t1", &["❯"]);
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        run_watch(&mut watch, &fake, 0, 8000);
        assert_eq!(watch.next_due(), Some(ms(12_500)));

        // Output from before the latest read (7500) is already on screen.
        watch.observe(listed("t1", Some(NOW_MS + 7000), true, false), ms(8000));
        assert_eq!(watch.next_due(), Some(ms(12_500)));

        // Newer output: read now; the changed screen restores the fast cadence.
        show(&fake, "t1", &["output", "❯"]);
        watch.observe(listed("t1", Some(NOW_MS + 7900), true, false), ms(8000));
        assert_eq!(watch.next_due(), Some(ms(8000)));
        let updates = run_watch(&mut watch, &fake, 8000, 9100);
        assert_eq!(read_times(&updates), vec![8000, 8500]);
        assert_eq!(updates[0].lines, vec!["output", "❯"]);

        // Output for another terminal leaves the cadence alone.
        watch.observe(listed("t2", Some(NOW_MS + 9000), true, false), ms(9100));
        assert_eq!(watch.next_due(), Some(ms(9500)));
    }

    #[test]
    fn answerable_prompt_shows_up_right_after_new_output_on_a_quiet_screen() {
        let prompt: TerminalRead = serde_json::from_str(
            &std::fs::read_to_string("tests/fixtures/prompts/claude-initial.json").unwrap(),
        )
        .unwrap();
        let fake = Fake::default();
        show(&fake, "t1", &["❯"]);
        let mut watch = watch();
        watch.identities.insert("t1".into(), AgentIdentity::Claude);
        watch.set(Some("t1".into()), ms(0));
        let quiet = run_watch(&mut watch, &fake, 0, 13_000);
        assert!(quiet.iter().all(|u| u.pending_prompt.is_none()));
        assert_eq!(watch.next_due(), Some(ms(17_500)));

        fake.with(|s| s.screen_rows.insert("t1".into(), prompt.tail.clone()));
        watch.observe(listed("t1", Some(NOW_MS + 12_900), true, false), ms(13_000));
        let update = watch.tick(&fake, ms(13_000), NOW_MS + 13_000).unwrap();
        assert!(update.pending_prompt.is_some());
        assert_eq!(watch.next_due(), Some(ms(13_500)));
    }

    #[test]
    fn screen_watch_pauses_while_the_window_is_inactive() {
        let fake = Fake::default();
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        run_watch(&mut watch, &fake, 0, 1000);
        watch.set_active(false, ms(1000));
        assert_eq!(watch.next_due(), None);
        // Neither new output, a refresh nor a new selection reads while paused.
        watch.observe(listed("t1", Some(NOW_MS + 5000), true, false), ms(5000));
        watch.refresh(ms(6000));
        watch.set(Some("t2".into()), ms(7000));
        assert!(run_watch(&mut watch, &fake, 1000, 60_000).is_empty());
        fake.with(|s| assert_eq!(s.calls.screens, vec!["t1", "t1"]));

        watch.set_active(true, ms(60_000));
        assert!(watch.next_due() <= Some(ms(60_000)));
        let updates = run_watch(&mut watch, &fake, 60_000, 61_100);
        assert_eq!(read_times(&updates), vec![60_000, 60_500, 61_000]);
        assert!(updates.iter().all(|u| u.handle == "t2"));
        // Staying active never pulls a read earlier.
        watch.set_active(true, ms(61_100));
        assert_eq!(watch.next_due(), Some(ms(61_500)));
    }

    #[test]
    fn refresh_and_selection_restore_the_fast_cadence() {
        let fake = Fake::default();
        show(&fake, "t1", &["❯"]);
        let mut watch = watch();
        watch.set(Some("t1".into()), ms(0));
        run_watch(&mut watch, &fake, 0, 13_000);
        assert_eq!(watch.next_due(), Some(ms(17_500)));

        watch.refresh(ms(13_000));
        show(&fake, "t1", &["sent", "❯"]);
        let updates = run_watch(&mut watch, &fake, 13_000, 15_000);
        assert_eq!(read_times(&updates), vec![13_000, 13_500, 14_500]);

        // A dormant terminal is read fast after a refresh too (input was just sent to it).
        watch.observe(listed("t1", Some(NOW_MS - HOUR_MS), true, true), ms(15_000));
        watch.refresh(ms(15_000));
        show(&fake, "t1", &["reply", "❯"]);
        let updates = run_watch(&mut watch, &fake, 15_000, 16_100);
        assert_eq!(read_times(&updates), vec![15_000, 15_500]);

        // Selecting another terminal reads it at once at the fast cadence.
        watch.set(Some("t2".into()), ms(20_000));
        let updates = run_watch(&mut watch, &fake, 20_000, 21_100);
        assert_eq!(read_times(&updates), vec![20_000, 20_500, 21_000]);
    }

    #[test]
    fn spawned_poller_watches_screen_and_stops() {
        let fake = Fake::default();
        let config = PollerConfig {
            screen: ms(50),
            ..PollerConfig::default()
        };
        let poller = Poller::spawn(fake.clone(), config, None);
        std::thread::sleep(ms(150));
        assert!(poller.latest_screen().is_none(), "nothing watched yet");

        poller.send(PollerCommand::WatchScreen(Some("t1".into())));
        let first = poller.screens.recv_timeout(secs(2)).unwrap();
        assert_eq!(first.handle, "t1");
        poller.screens.recv_timeout(secs(2)).unwrap();

        poller.send(PollerCommand::WatchScreen(Some("t2".into())));
        let deadline = Instant::now() + secs(2);
        loop {
            let update = poller.screens.recv_timeout(secs(2)).unwrap();
            if update.handle == "t2" {
                break;
            }
            assert!(Instant::now() < deadline);
        }

        poller.send(PollerCommand::WatchScreen(None));
        std::thread::sleep(ms(100));
        let _ = poller.latest_screen();
        let reads = fake.with(|s| s.calls.screens.len());
        std::thread::sleep(ms(300));
        assert!(poller.latest_screen().is_none());
        fake.with(|s| assert_eq!(s.calls.screens.len(), reads));

        let started = Instant::now();
        drop(poller);
        assert!(started.elapsed() < ms(500));
    }

    #[test]
    fn poll_state_hands_each_terminal_list_to_the_screen_watch() {
        let fake = Fake::default();
        fake.with(|s| {
            s.terminals = vec![Terminal {
                orphaned: true,
                last_output_at: Some(Timestamp::Millis(NOW_MS - 1000)),
                ..terminal("t1")
            }]
        });
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut state = PollState::new(PollerConfig::default()).with_activity(tx);
        state.tick(&fake, secs(0), NOW_MS).unwrap();
        let expected = listed("t1", Some(NOW_MS - 1000), true, true);
        assert_eq!(rx.try_recv(), Ok(PollerCommand::TerminalActivity(expected)));
        // Nothing without a fresh list: not due, or failed.
        state.tick(&fake, secs(1), NOW_MS + 1000);
        fake.with(|s| s.fail_terminals = true);
        state.tick(&fake, secs(2), NOW_MS + 2000).unwrap();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn spawned_poller_pauses_the_screen_and_wakes_it_on_new_output() {
        let fake = Fake::default();
        let long_ago = wall_clock_ms() - HOUR_MS;
        fake.with(|s| {
            s.terminals = vec![Terminal {
                orphaned: true,
                last_output_at: Some(Timestamp::Millis(long_ago)),
                ..terminal("t1")
            }];
            s.screen_rows.insert("t1".into(), vec!["❯".into()]);
        });
        let config = PollerConfig {
            terminals: ms(50),
            screen: ms(50),
            screen_idle: secs(60),
            ..PollerConfig::default()
        };
        let poller = Poller::spawn(fake.clone(), config, None);
        // Let the first terminal list reach the screen thread.
        std::thread::sleep(ms(300));
        poller.send(PollerCommand::WatchScreen(Some("t1".into())));
        poller.screens.recv_timeout(secs(2)).unwrap();
        // Dormant: the next read is a minute away.
        assert!(poller.screens.recv_timeout(ms(400)).is_err());

        // New output reaches the screen thread with the next terminal list.
        fake.with(|s| s.terminals[0].last_output_at = Some(Timestamp::Millis(wall_clock_ms())));
        poller.screens.recv_timeout(secs(2)).unwrap();

        poller.send(PollerCommand::WindowActive(false));
        std::thread::sleep(ms(100));
        let _ = poller.latest_screen();
        let reads = fake.with(|s| s.calls.screens.len());
        fake.with(|s| s.terminals[0].last_output_at = Some(Timestamp::Millis(wall_clock_ms())));
        poller.send(PollerCommand::RefreshScreen);
        std::thread::sleep(ms(400));
        assert!(poller.latest_screen().is_none(), "paused");
        fake.with(|s| assert_eq!(s.calls.screens.len(), reads));

        poller.send(PollerCommand::WindowActive(true));
        let resumed = poller.screens.recv_timeout(secs(2)).unwrap();
        assert_eq!(resumed.handle, "t1");
    }

    #[test]
    fn screen_updates_are_not_delayed_by_slow_clan_calls() {
        #[derive(Clone, Default)]
        struct SlowClan(Fake);
        impl ClanSource for SlowClan {
            fn terminals(&self) -> Result<Vec<Terminal>, OrcaError> {
                std::thread::sleep(ms(1000));
                self.0.terminals()
            }
            fn runs(&self) -> Result<Vec<Run>, OrcaError> {
                self.0.runs()
            }
            fn workers(&self) -> Result<Vec<Worker>, OrcaError> {
                self.0.workers()
            }
            fn tasks(&self, run_id: &str) -> Result<Vec<Task>, OrcaError> {
                self.0.tasks(run_id)
            }
            fn inbox(&self, limit: u64) -> Result<Vec<InboxMessage>, OrcaError> {
                self.0.inbox(limit)
            }
        }
        impl ScreenSource for SlowClan {
            fn read_screen(&self, handle: &str) -> Result<TerminalRead, OrcaError> {
                self.0.read_screen(handle)
            }
        }

        let config = PollerConfig {
            screen: ms(50),
            ..PollerConfig::default()
        };
        let poller = Poller::spawn(SlowClan::default(), config, None);
        poller.send(PollerCommand::WatchScreen(Some("t1".into())));
        let started = Instant::now();
        for _ in 0..4 {
            poller.screens.recv_timeout(ms(500)).unwrap();
        }
        assert!(
            started.elapsed() < ms(800),
            "screen reads waited on the clan cycle"
        );
    }

    #[test]
    fn active_runs_by_coordinator_worker_or_recency() {
        let runs = vec![
            run("coord-live", Some("t1"), Some(NOW_MS - 48 * HOUR_MS)),
            run("worker-live", Some("gone"), None),
            run("resource-live", None, None),
            run("recent", Some("gone"), Some(NOW_MS - 23 * HOUR_MS)),
            run("stale", Some("gone"), Some(NOW_MS - 25 * HOUR_MS)),
            run("stale-worker-dead", None, Some(NOW_MS - 25 * HOUR_MS)),
        ];
        let workers = vec![
            worker("worker-live", Some("t2"), None),
            worker("resource-live", None, Some("t3")),
            worker("stale-worker-dead", Some("gone"), Some("gone")),
        ];
        let terminals = vec![terminal("t1"), terminal("t2"), terminal("t3")];
        let active = active_run_ids(&runs, &workers, &terminals, NOW_MS, ACTIVE_RUN_WINDOW);
        let active: Vec<_> = active.iter().map(String::as_str).collect();
        assert_eq!(
            active,
            vec!["coord-live", "recent", "resource-live", "worker-live"]
        );
    }

    #[test]
    fn active_runs_accepts_text_timestamps() {
        let mut r = run("r", None, None);
        r.updated_at = Some(Timestamp::Text("2026-09-25 08:00:00".into()));
        let now = crate::orca::parse_timestamp_ms("2026-09-25T10:00:00Z").unwrap();
        assert!(active_run_ids(&[r.clone()], &[], &[], now, ACTIVE_RUN_WINDOW).contains("r"));
        let later = now + 30 * HOUR_MS;
        assert!(active_run_ids(&[r], &[], &[], later, ACTIVE_RUN_WINDOW).is_empty());
    }

    #[test]
    fn failed_call_keeps_previous_value_and_reports_until_success() {
        let fake = Fake::default();
        fake.with(|s| {
            s.terminals = vec![terminal("t1")];
            s.runs = vec![run("r1", Some("t1"), None)];
        });
        let mut state = PollState::new(PollerConfig::default());
        let first = state.tick(&fake, secs(0), NOW_MS).unwrap();
        assert_eq!(first.terminals.len(), 1);
        assert!(first.errors.is_empty());

        fake.with(|s| {
            s.fail_terminals = true;
            s.fail_runs = true;
            s.terminals.clear();
        });
        assert_eq!(first.fresh_at_ms, Some(NOW_MS));
        assert_eq!(first.failed_polls, 0);
        let snap = state.tick(&fake, secs(2), NOW_MS + 2000).unwrap();
        assert_eq!(snap.terminals.len(), 1, "previous terminals retained");
        assert_eq!(snap.errors.len(), 1);
        assert!(snap.errors[0].contains("Orca runtime not reachable"));
        assert_eq!(snap.polled_at_ms, NOW_MS + 2000);
        assert_eq!(
            snap.fresh_at_ms,
            Some(NOW_MS),
            "fresh as of the last success"
        );
        assert_eq!(snap.failed_polls, 1);
        let snap = state.tick(&fake, secs(4), NOW_MS + 4000).unwrap();
        assert_eq!(snap.failed_polls, 2);

        // Runs fail on their tick; the terminal error is still outstanding.
        let snap = state.tick(&fake, secs(10), NOW_MS).unwrap();
        assert_eq!(snap.runs.len(), 1, "previous runs retained");
        assert_eq!(snap.errors.len(), 2);
        assert!(
            snap.errors
                .iter()
                .any(|e| e.starts_with("run list: Orca runtime not reachable"))
        );

        // Terminals recover; the run error stays until runs are next polled.
        fake.with(|s| s.fail_terminals = false);
        let snap = state.tick(&fake, secs(12), NOW_MS + 12_000).unwrap();
        assert!(snap.terminals.is_empty());
        assert_eq!(snap.fresh_at_ms, Some(NOW_MS + 12_000));
        assert_eq!(snap.failed_polls, 0);
        assert_eq!(snap.errors.len(), 1);
        assert!(snap.errors[0].starts_with("run list"));

        fake.with(|s| s.fail_runs = false);
        let snap = state.tick(&fake, secs(20), NOW_MS).unwrap();
        assert!(snap.errors.is_empty());
    }

    #[test]
    fn tasks_follow_active_runs() {
        let fake = Fake::default();
        fake.with(|s| {
            s.terminals = vec![terminal("t1")];
            s.runs = vec![run("r1", Some("t1"), None), run("r2", Some("t2"), None)];
            s.fail_tasks_for = Some("r1".into());
        });
        let mut state = PollState::new(PollerConfig::default());
        let snap = state.tick(&fake, secs(0), NOW_MS).unwrap();
        assert!(snap.tasks.is_empty());
        assert_eq!(snap.errors.len(), 1);
        assert!(snap.errors[0].contains("r1"));

        // r1's coordinator goes away and r2's appears: r1's tasks and error are dropped.
        fake.with(|s| s.terminals = vec![terminal("t2")]);
        let snap = state.tick(&fake, secs(10), NOW_MS).unwrap();
        assert_eq!(snap.tasks.keys().collect::<Vec<_>>(), vec!["r2"]);
        assert!(snap.errors.is_empty());
        fake.with(|s| assert_eq!(s.calls.tasks, vec!["r1", "r2"]));
    }

    #[test]
    fn spawned_poller_sends_repaints_and_shuts_down() {
        let fake = Fake::default();
        fake.with(|s| s.terminals = vec![terminal("t1")]);
        let repaints = Arc::new(AtomicUsize::new(0));
        let counter = repaints.clone();
        let poller = Poller::spawn(
            fake.clone(),
            PollerConfig::default(),
            Some(Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
        );
        let snap = poller.rx().recv_timeout(secs(2)).unwrap();
        assert_eq!(snap.terminals.len(), 1);

        poller.send(PollerCommand::RefreshNow);
        poller.rx().recv_timeout(secs(2)).unwrap();
        fake.with(|s| assert_eq!(s.calls.runs, 2));
        // The loop repaints just after sending each snapshot, so the second
        // repaint can trail the `recv`: wait for it. A slow machine may also
        // reach the 2 s terminal tick, hence at least two.
        let deadline = Instant::now() + secs(5);
        while repaints.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            std::thread::sleep(ms(5));
        }
        assert!(repaints.load(Ordering::SeqCst) >= 2);

        // Dropping interrupts the wait for the next tick instead of
        // sleeping it out; the bound is generous for loaded machines.
        let started = Instant::now();
        drop(poller);
        assert!(started.elapsed() < secs(3));
    }

    #[test]
    fn shutdown_command_stops_thread() {
        let poller = Poller::spawn(Fake::default(), PollerConfig::default(), None);
        poller.rx().recv_timeout(secs(2)).unwrap();
        poller.send(PollerCommand::Shutdown);
        // The thread exits and drops its sender.
        assert!(matches!(
            poller.rx().recv_timeout(secs(2)),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn describe_error_is_readable() {
        let spawn = OrcaError::Spawn {
            binary: "orca".into(),
            source: std::io::Error::from(std::io::ErrorKind::NotFound),
        };
        assert!(describe_error("terminal list", &spawn).contains("orca CLI not found"));
        let api = api_error("no runtime");
        assert_eq!(
            describe_error("inbox", &api),
            "inbox: no runtime (runtime_unavailable)"
        );
    }

    #[test]
    #[ignore = "needs a running Orca"]
    fn live_poller_receives_terminals() {
        let poller = Poller::spawn(OrcaClient::new(), PollerConfig::default(), None);
        let snap = poller.rx().recv_timeout(secs(30)).unwrap();
        assert!(snap.errors.is_empty(), "errors: {:?}", snap.errors);
        assert!(!snap.terminals.is_empty());
        eprintln!(
            "terminals={} runs={} workers={} tasks={} inbox={}",
            snap.terminals.len(),
            snap.runs.len(),
            snap.workers.len(),
            snap.tasks.len(),
            snap.inbox.len()
        );
    }

    #[test]
    #[ignore = "needs a running Orca"]
    fn live_poller_watches_a_screen() {
        let client = OrcaClient::new();
        let handle = client
            .terminal_list()
            .expect("terminal list")
            .terminals
            .into_iter()
            .find(|t| t.connected)
            .expect("a connected terminal")
            .handle;
        let poller = Poller::spawn(client, PollerConfig::default(), None);
        poller.send(PollerCommand::WatchScreen(Some(handle.clone())));
        let started = Instant::now();
        let mut updates = Vec::new();
        while started.elapsed() < secs(2) {
            if let Ok(update) = poller.screens.recv_timeout(ms(100)) {
                updates.push(update);
            }
        }
        for u in &updates {
            assert_eq!(u.handle, handle);
            assert!(u.error.is_none(), "error: {:?}", u.error);
        }
        eprintln!(
            "{} screen updates for {handle}; last has {} lines",
            updates.len(),
            updates.last().map_or(0, |u| u.lines.len())
        );
        assert!(updates.len() >= 3, "got {} updates", updates.len());
    }

    fn agent(
        handle: &str,
        identity: Option<AgentIdentity>,
        last_output_ms: Option<i64>,
    ) -> Terminal {
        Terminal {
            agent_identity: identity,
            last_output_at: last_output_ms.map(Timestamp::Millis),
            ..terminal(handle)
        }
    }

    #[test]
    fn prompt_sampler_uses_session_identity_but_rejects_exited_agents() {
        let mut terminals = vec![agent("hooked", None, None), agent("rollout", None, None)];
        terminals[0].session_identity = Some(AgentIdentity::Claude);
        terminals[1].session_identity = Some(AgentIdentity::Codex);
        assert_eq!(
            prompt_sample_candidates(&terminals, NOW_MS, secs(20)).len(),
            2
        );
        terminals[0].agent_process = crate::orca::processes::AgentProcess::Absent;
        assert_eq!(
            prompt_sample_candidates(&terminals, NOW_MS, secs(20))[0].handle,
            "rollout"
        );
        let mut replaced = terminals[1].clone();
        replaced.pty_id = Some("new-pty".into());
        replaced.copy_session_identity(&terminals[1]);
        assert!(replaced.effective_identity().is_none());
    }

    #[test]
    fn prompt_sample_candidates_are_idle_live_agents() {
        let idle = Some(NOW_MS - 21_000);
        let terminals = vec![
            agent("z-codex", Some(AgentIdentity::Codex), idle),
            agent("a-claude", Some(AgentIdentity::Claude), idle),
            agent("never-output", Some(AgentIdentity::Claude), None),
            agent("busy", Some(AgentIdentity::Claude), Some(NOW_MS - 19_000)),
            agent("shell", None, idle),
            agent("other", Some(AgentIdentity::Other("aider".into())), idle),
            Terminal {
                connected: false,
                ..agent("disconnected", Some(AgentIdentity::Claude), idle)
            },
            Terminal {
                orphaned: true,
                ..agent("orphaned", Some(AgentIdentity::Claude), idle)
            },
        ];
        let picked: Vec<&str> = prompt_sample_candidates(&terminals, NOW_MS, secs(20))
            .iter()
            .map(|t| t.handle.as_str())
            .collect();
        assert_eq!(picked, ["a-claude", "never-output", "z-codex"]);
    }

    #[test]
    fn prompt_samples_rotate_within_budget() {
        let candidates = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let mut sampled: BTreeMap<String, Option<PromptKind>> = BTreeMap::new();
        let mut cursor: Option<String> = None;
        let mut rounds = Vec::new();
        for _ in 0..3 {
            let picked = pick_prompt_samples(&candidates, &sampled, cursor.as_deref(), 5);
            for h in &picked {
                sampled.insert(h.clone(), None);
            }
            cursor = picked.last().cloned();
            rounds.push(picked.join(""));
        }
        // New terminals first, then round-robin after the cursor.
        assert_eq!(rounds, ["abcde", "fghab", "cdefg"]);

        // A newcomer jumps the queue.
        let with_new = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        assert_eq!(
            pick_prompt_samples(&with_new, &sampled, Some("g"), 3),
            ["i", "h", "a"]
        );
        assert!(pick_prompt_samples(&[], &sampled, Some("g"), 3).is_empty());
        assert!(pick_prompt_samples(&candidates, &sampled, None, 0).is_empty());
    }

    #[test]
    fn sampler_records_verdicts_on_its_cadence() {
        let idle = Some(NOW_MS - 60_000);
        let fake = Fake::default();
        let prompt: Vec<String> = ["Do you want to proceed?", "❯ 1. Yes", "  2. No"]
            .map(String::from)
            .into();
        let terminals: Vec<Terminal> = (0..7)
            .map(|i| agent(&format!("t{i}"), Some(AgentIdentity::Claude), idle))
            .collect();
        fake.with(|s| {
            s.screen_rows.insert("t1".into(), prompt.clone());
        });
        let config = PollerConfig {
            prompt_sample_budget: 5,
            ..PollerConfig::default()
        };
        let mut sampler = PromptSampler::new(&config);
        let mut verdicts = BTreeMap::new();
        let mut composers = BTreeMap::new();

        sampler.tick(
            &mut verdicts,
            &mut composers,
            &terminals,
            &fake,
            secs(0),
            NOW_MS,
        );
        assert_eq!(fake.with(|s| s.calls.screens.len()), 5, "budget");
        assert_eq!(
            verdicts.get("t1"),
            Some(&Some(PromptKind::Permission {
                options: vec!["Yes".into(), "No".into()]
            }))
        );
        assert_eq!(verdicts.get("t0"), Some(&None));
        assert_eq!(verdicts.len(), 5);

        // Not due again until the interval passes.
        sampler.tick(
            &mut verdicts,
            &mut composers,
            &terminals,
            &fake,
            secs(9),
            NOW_MS + 9_000,
        );
        assert_eq!(fake.with(|s| s.calls.screens.len()), 5);
        sampler.tick(
            &mut verdicts,
            &mut composers,
            &terminals,
            &fake,
            secs(10),
            NOW_MS + 10_000,
        );
        let reads = fake.with(|s| s.calls.screens.clone());
        assert_eq!(reads[5..], ["t5", "t6", "t0", "t1", "t2"]);
        assert_eq!(verdicts.len(), 7);

        // Output from t1 drops its verdict at once, even between samples.
        let mut resumed = terminals.clone();
        resumed[1].last_output_at = Some(Timestamp::Millis(NOW_MS + 11_000));
        sampler.tick(
            &mut verdicts,
            &mut composers,
            &resumed,
            &fake,
            secs(12),
            NOW_MS + 12_000,
        );
        assert!(!verdicts.contains_key("t1"));
        assert_eq!(verdicts.len(), 6);
        assert!(!composers.contains_key("t1"), "pruned with the verdict");
        assert_eq!(composers.len(), 6);

        // A failed read keeps the previous verdict.
        fake.with(|s| s.fail_screen = true);
        sampler.tick(
            &mut verdicts,
            &mut composers,
            &terminals,
            &fake,
            secs(20),
            NOW_MS + 20_000,
        );
        assert_eq!(verdicts.len(), 6);
    }

    #[test]
    fn connection_errors_share_idle_screen_samples_and_clear_on_progress() {
        let fake = Fake::default();
        fake.with(|s| {
            s.terminals = vec![agent(
                "lost",
                Some(AgentIdentity::Codex),
                Some(NOW_MS - 60_000),
            )];
            s.screen_rows.insert(
                "lost".into(),
                vec![
                    "■ stream disconnected before completion: error sending request for url".into(),
                    "›".into(),
                ],
            );
        });
        let mut state = PollState::new(PollerConfig::default());
        let data = state
            .tick_with_screens(&fake, &fake, secs(0), NOW_MS)
            .unwrap();
        assert!(data.network_errors.contains_key("lost"));
        assert_eq!(
            data.screen_composer("lost"),
            Some(crate::detect::ComposerState::Empty)
        );
        assert_eq!(fake.with(|s| s.calls.screens.clone()), ["lost"]);
        fake.with(|s| {
            s.terminals[0].last_output_at = Some(Timestamp::Millis(NOW_MS + 2_000));
        });
        let data = state
            .tick_with_screens(&fake, &fake, secs(2), NOW_MS + 2_000)
            .unwrap();
        assert!(data.network_errors.is_empty());
    }

    #[test]
    fn poll_state_puts_samples_in_clan_data() {
        let fake = Fake::default();
        fake.with(|s| {
            s.terminals = vec![
                agent("waiting", Some(AgentIdentity::Codex), Some(NOW_MS - 60_000)),
                agent("busy", Some(AgentIdentity::Codex), Some(NOW_MS - 1_000)),
            ];
            s.screen_rows.insert(
                "waiting".into(),
                ["Allow command?", "$ rm -rf target"]
                    .map(String::from)
                    .into(),
            );
        });
        let mut state = PollState::new(PollerConfig::default());
        let data = state
            .tick_with_screens(&fake, &fake, secs(0), NOW_MS)
            .unwrap();
        assert_eq!(fake.with(|s| s.calls.screens.clone()), ["waiting"]);
        assert_eq!(data.screen_needs_input("waiting"), Some(true));
        assert_eq!(data.screen_needs_input("busy"), None);
        assert_eq!(
            data.screen_composer("waiting"),
            Some(crate::detect::ComposerState::Absent),
            "the same read says what the composer holds"
        );
        assert_eq!(data.screen_composer("busy"), None);

        // Plain ticks never read screens.
        let mut plain = PollState::new(PollerConfig::default());
        let data = plain.tick(&fake, secs(0), NOW_MS).unwrap();
        assert!(data.needs_input.is_empty());
        assert_eq!(fake.with(|s| s.calls.screens.len()), 1);

        // The sampler's own cadence wakes the loop and yields a snapshot.
        let config = PollerConfig {
            terminals: secs(60),
            runs_workers: secs(60),
            tasks: secs(60),
            inbox: secs(60),
            ..PollerConfig::default()
        };
        let mut slow = PollState::new(config);
        slow.tick_with_screens(&fake, &fake, secs(0), NOW_MS)
            .unwrap();
        assert_eq!(slow.next_due(), secs(10));
        assert!(
            slow.tick_with_screens(&fake, &fake, secs(10), NOW_MS + 10_000)
                .is_some()
        );
    }

    #[test]
    fn gates_keep_last_good_on_failure_then_prune_inactive_runs() {
        let fake = Fake::default();
        fake.with(|s| {
            s.runs = vec![run("r1", None, Some(NOW_MS))];
            s.gates = crate::orca::gates::parse_gate_list(include_bytes!(
                "../tests/fixtures/orca/gate_list.json"
            ))
            .unwrap();
        });
        let mut state = PollState::new(PollerConfig::default());
        let first = state.tick(&fake, secs(0), NOW_MS).unwrap();
        assert_eq!(first.gates["r1"].len(), 1);
        fake.with(|s| s.fail_gates = true);
        let failed = state.tick(&fake, secs(10), NOW_MS).unwrap();
        assert_eq!(first.gates, failed.gates);
        assert!(failed.errors.iter().any(|e| e.contains("gate list for r1")));
        fake.with(|s| {
            s.fail_gates = false;
            s.gates.clear();
        });
        let resolved = state.tick(&fake, secs(20), NOW_MS).unwrap();
        assert!(resolved.gates["r1"].is_empty());
        assert!(resolved.errors.is_empty());
        fake.with(|s| s.runs.clear());
        let inactive = state.tick(&fake, secs(30), NOW_MS).unwrap();
        assert!(inactive.gates.is_empty());
    }
}
