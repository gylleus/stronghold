//! Background thread that maps terminals to Claude sessions, scans their subagents and reads
//! the transcript the UI is showing (all of it, then what is appended). The UI thread never
//! touches `~/.claude`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TrySendError};

use super::forwards::{ForwardScanner, SendWatch};
use super::hook::{default_session_map_path, load_hook_mappings};
use super::sessions::default_projects_root;
use super::sessions::{HookMappings, SessionInfo, SessionLocator, SessionMatch};
use super::subagents::{SubagentInfo, SubagentWatcher};
use super::turns::{Turn, TurnTracker};
use super::usage::{SessionUsage, UsageTracker};
use crate::chat::history::{HistoryChunk, HistoryReader};
use crate::clan::Forward;
use crate::codex::{CodexSession, CodexTracker, default_sessions_root};
use crate::orca::Terminal;
use crate::poller::Repaint;
use crate::traffic::AgentMessage;
use crate::traffic::ledger::LedgerWatch;

/// Outputs buffered for the UI; when full, new ones are dropped until the UI catches up.
const OUTPUT_BUFFER: usize = 4;

/// One scan of Claude state for the current terminals.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClaudeData {
    /// Terminal incarnations used for this scan; stale scans cannot identify a replacement.
    pub identity_terminals: Vec<Terminal>,
    /// Session match per Claude terminal handle.
    pub session_by_handle: BTreeMap<String, SessionMatch>,
    /// Hook-confirmed Claude sessions eligible to supply answering records.
    pub prompt_sources: BTreeMap<String, PathBuf>,
    /// Question id → matching terminal and number of agent inputs checked.
    pub(crate) answers: BTreeMap<String, (String, usize)>,
    /// Subagents per session id.
    pub subagents: BTreeMap<String, Vec<SubagentInfo>>,
    /// Token usage per session id, subagents included.
    pub usage: BTreeMap<String, SessionUsage>,
    /// Rollout and token usage per Codex terminal handle.
    pub codex: BTreeMap<String, CodexSession>,
    /// Messages uses process evidence independently of display order.
    pub message_sessions: crate::messages::Sessions,
    /// Terminals forwarded to with `orca terminal send`, per watched handle (see
    /// [`ClaudeWorker::watch_forwards`]) with a mapped session.
    pub forwards: BTreeMap<String, Vec<Forward>>,
    /// How each session's last turn ended, per session id.
    pub turns: BTreeMap<String, Turn>,
    /// Wall-clock time of the scan, in ms since the Unix epoch.
    pub at_ms: i64,
    /// Recent tool activity and the terminal it belongs to.
    pub lorekeeper_activity: Option<(String, crate::traffic::ledger::lorekeeper::RecentActivity)>,
}

impl ClaudeData {
    /// Carry session evidence alongside Orca metadata, without rewriting its identity.
    pub fn apply_identities(&self, terminals: &mut [Terminal]) {
        for terminal in terminals {
            terminal.codex_rollout = None;
            if !self.identity_terminals.iter().any(|observed| {
                observed.handle == terminal.handle
                    && observed.pty_id == terminal.pty_id
                    && observed.incarnation_id == terminal.incarnation_id
            }) {
                terminal.session_identity = None;
                continue;
            }
            terminal.session_identity = if self
                .session_by_handle
                .get(&terminal.handle)
                .and_then(|m| m.session())
                .is_some()
            {
                Some(crate::orca::AgentIdentity::Claude)
            } else if let Some(session) = self.codex.get(&terminal.handle) {
                terminal.codex_rollout = session.activity;
                Some(crate::orca::AgentIdentity::Codex)
            } else {
                None
            };
        }
    }

    /// The conversation file already mapped to this terminal, for either agent provider.
    pub fn conversation_path(&self, handle: &str) -> Option<&std::path::Path> {
        if let Some(codex) = self.codex.get(handle) {
            return Some(&codex.rollout.rollout.path);
        }
        self.session_by_handle
            .get(handle)?
            .session()
            .map(|s| s.transcript_path.as_path())
    }

    /// Answering requires stronger evidence than displaying conversation history.
    pub fn prompt_conversation_path(&self, handle: &str) -> Option<&std::path::Path> {
        if let Some(codex) = self.codex.get(handle) {
            return (!codex.rollout.ambiguous).then_some(codex.rollout.rollout.path.as_path());
        }
        self.prompt_sources.get(handle).map(PathBuf::as_path)
    }

    pub fn subagent(&self, session_id: &str, agent_id: &str) -> Option<&SubagentInfo> {
        self.subagents
            .get(session_id)?
            .iter()
            .find(|a| a.agent_id == agent_id)
    }

    /// The last turn of the session mapped to terminal `handle`.
    pub fn turn(&self, handle: &str) -> Option<&Turn> {
        let session = self.session_by_handle.get(handle)?.session()?;
        self.turns.get(&session.session_id)
    }

    pub fn subagent_count(&self) -> usize {
        self.subagents.values().map(Vec::len).sum()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeWorkerConfig {
    pub projects_root: PathBuf,
    pub session_map_path: PathBuf,
    /// Codex rollouts, `~/.codex/sessions`.
    pub codex_sessions_root: PathBuf,
    /// Rescan interval when terminals are unchanged.
    pub refresh: Duration,
    /// How often the watched transcript is checked for changes.
    pub transcript_poll: Duration,
}

impl Default for ClaudeWorkerConfig {
    fn default() -> Self {
        Self {
            projects_root: default_projects_root(),
            session_map_path: default_session_map_path(),
            codex_sessions_root: default_sessions_root(),
            refresh: Duration::from_secs(3),
            transcript_poll: Duration::from_millis(300),
        }
    }
}

enum Command {
    Terminals(Vec<Terminal>),
    WatchTranscript(Option<PathBuf>),
    WatchForwards(BTreeSet<String>),
    WatchLorekeeper(Option<(String, crate::lorekeeper::Mode)>),
    Shutdown,
}

/// Handle to the Claude worker thread. Dropping it shuts the thread down and joins it.
pub struct ClaudeWorker {
    data: Receiver<ClaudeData>,
    history: Receiver<HistoryChunk>,
    sends: Receiver<AgentMessage>,
    commands: Sender<Command>,
    file_activity: crate::file_activity::Inbox,
    thread: Option<JoinHandle<()>>,
}

impl ClaudeWorker {
    pub fn spawn(repaint: Option<Repaint>) -> Self {
        Self::spawn_with(ClaudeWorkerConfig::default(), repaint)
    }

    pub fn spawn_with(config: ClaudeWorkerConfig, repaint: Option<Repaint>) -> Self {
        let (data_tx, data_rx) = crossbeam_channel::bounded(OUTPUT_BUFFER);
        // Unbounded: each chunk carries records the UI has not seen, none may be dropped.
        let (history_tx, history_rx) = crossbeam_channel::unbounded();
        // Unbounded too: each send is drawn once, unlike a scan a newer one replaces.
        let (sends_tx, sends_rx) = crossbeam_channel::unbounded();
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        let file_activity = crate::file_activity::Inbox::default();
        let activity_output = file_activity.clone();
        let thread = std::thread::Builder::new()
            .name("claude-worker".into())
            .spawn(move || {
                let outputs = Outputs {
                    data: data_tx,
                    history: history_tx,
                    sends: sends_tx,
                    repaint: repaint.map(std::sync::Arc::from),
                    file_activity: activity_output,
                };
                run_loop(config, &outputs, &cmd_rx);
            })
            .expect("spawn claude worker thread");
        Self {
            data: data_rx,
            history: history_rx,
            sends: sends_rx,
            commands: cmd_tx,
            file_activity,
            thread: Some(thread),
        }
    }

    /// Hands the worker the latest terminal list; nothing is scanned before the first one.
    pub fn send_terminals(&self, terminals: Vec<Terminal>) {
        let _ = self.commands.send(Command::Terminals(terminals));
    }

    /// Reads the transcript at `path` (or stops): all of it, then each append, published as
    /// [`HistoryChunk`]s.
    pub fn watch_transcript(&self, path: Option<PathBuf>) {
        let _ = self.commands.send(Command::WatchTranscript(path));
    }

    /// Reads the forward commands of these terminals' transcripts on each scan (see
    /// [`ClaudeData::forwards`]); a Run's declared coordinator may be an attendant.
    pub fn watch_forwards(&self, handles: BTreeSet<String>) {
        let _ = self.commands.send(Command::WatchForwards(handles));
    }

    pub fn watch_lorekeeper(&self, target: Option<(String, crate::lorekeeper::Mode)>) {
        let _ = self.commands.send(Command::WatchLorekeeper(target));
    }

    /// The newest pending scan, discarding older ones.
    pub fn latest(&self) -> Option<ClaudeData> {
        self.data.try_iter().last()
    }

    /// The `orca terminal send`s Claude terminals ran and the Ledger calls Claude and Codex
    /// terminals made since the last call, as traffic (see [`SendWatch`] and [`LedgerWatch`]).
    pub fn terminal_sends(&self) -> Vec<AgentMessage> {
        self.sends.try_iter().collect()
    }

    pub fn file_events(&self) -> Vec<crate::file_activity::Event> {
        self.file_activity.drain()
    }

    /// The pending transcript chunks, oldest first.
    pub fn history_chunks(&self) -> Vec<HistoryChunk> {
        self.history.try_iter().collect()
    }
}

impl Drop for ClaudeWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("claude worker thread panicked");
        }
    }
}

/// Maps `terminals` to sessions and scans their subagents and usage as of `now_ms`.
pub fn collect(
    locator: &SessionLocator,
    watcher: &mut SubagentWatcher,
    usage: &mut UsageTracker,
    turns: &mut TurnTracker,
    terminals: &[Terminal],
    hooks: &HookMappings,
    now_ms: i64,
) -> ClaudeData {
    let session_by_handle = locator.map_terminals_at(terminals, Some(hooks), now_ms);
    let prompt_sources = terminals
        .iter()
        .filter_map(|t| {
            let id = hooks.by_pane_key.get(&HookMappings::pane_key(t)?)?;
            let mapped = session_by_handle.get(&t.handle)?.session()?;
            (mapped.session_id == *id).then(|| (t.handle.clone(), mapped.transcript_path.clone()))
        })
        .collect();
    let mut seen = BTreeSet::new();
    let sessions: Vec<SessionInfo> = session_by_handle
        .values()
        .filter_map(SessionMatch::session)
        .filter(|s| seen.insert(s.session_id.clone()))
        .cloned()
        .collect();
    let subagents = watcher.refresh(&sessions, now_ms);
    let usage = usage.refresh(&sessions);
    let turns = turns.refresh(&sessions);
    ClaudeData {
        identity_terminals: terminals.to_vec(),
        session_by_handle,
        prompt_sources,
        answers: BTreeMap::new(),
        subagents,
        usage,
        turns,
        codex: BTreeMap::new(),
        message_sessions: Default::default(),
        forwards: BTreeMap::new(),
        at_ms: now_ms,
        lorekeeper_activity: None,
    }
}

struct Outputs {
    file_activity: crate::file_activity::Inbox,
    data: Sender<ClaudeData>,
    history: Sender<HistoryChunk>,
    sends: Sender<AgentMessage>,
    repaint: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

impl Outputs {
    /// Sends `value`; `false` once the UI side is gone.
    fn send<T>(&self, tx: &Sender<T>, value: T, what: &str) -> bool {
        match tx.try_send(value) {
            Ok(()) => {
                if let Some(repaint) = &self.repaint {
                    repaint();
                }
                true
            }
            Err(TrySendError::Full(_)) => {
                log::debug!("UI behind; dropped a {what}");
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

/// The transcript being read and the file state it was last read at.
struct Watched {
    reader: HistoryReader,
    seen: Option<(u64, SystemTime)>,
}

fn run_loop(config: ClaudeWorkerConfig, outputs: &Outputs, commands: &Receiver<Command>) {
    let locator = SessionLocator::new(&config.projects_root);
    let mut watcher = SubagentWatcher::new();
    let mut usage = UsageTracker::new();
    let mut turns = TurnTracker::new();
    let mut replies = crate::ask::replies::Tracker::default();
    let mut codex = CodexTracker::new(&config.codex_sessions_root);
    let mut forwards = ForwardScanner::new();
    let mut send_watch = SendWatch::new();
    let mut ledger_watch = LedgerWatch::new();
    let mut forward_handles: BTreeSet<String> = BTreeSet::new();
    let mut terminals: Option<Vec<Terminal>> = None;
    let mut handles: BTreeSet<String> = BTreeSet::new();
    let mut next_refresh = Instant::now();
    let mut watched: Option<Watched> = None;
    let file_watch =
        crate::file_activity::Worker::spawn(outputs.file_activity.clone(), outputs.repaint.clone());
    let mut file_bindings = Vec::new();

    loop {
        if let Some(terms) = &terminals
            && Instant::now() >= next_refresh
        {
            let scan_started = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let hooks = load_hook_mappings(&config.session_map_path);
                let now_ms = wall_clock_ms();
                let mut data = collect(
                    &locator,
                    &mut watcher,
                    &mut usage,
                    &mut turns,
                    terms,
                    &hooks,
                    now_ms,
                );
                let (display, recent) = codex.refresh_with_rollouts(terms, now_ms);
                data.codex = display;
                data.message_sessions =
                    crate::messages::Sessions::scan(terms, &config.session_map_path, recent);
                data.forwards = forwards.refresh(&forward_transcripts(&data, &forward_handles));
                if let Some(path) = crate::agent_reports::default_path()
                    && let Ok(reports) =
                        crate::envoy::inbox::load::<Vec<crate::agent_reports::Report>>(&path)
                {
                    data.answers = replies.refresh(&data, &reports);
                }
                let mut sends = send_watch.refresh(&sender_transcripts(&data), now_ms);
                sends.extend(ledger_watch.refresh(&ledger_transcripts(&data), now_ms));
                data.lorekeeper_activity = ledger_watch.lorekeeper_activity(now_ms);
                (data, sends)
            }));
            match result {
                Ok((data, sends)) => {
                    file_bindings = crate::file_activity::bindings(&data);
                    file_watch.bind(file_bindings.clone());
                    for send in sends {
                        if outputs.sends.send(send).is_err() {
                            return;
                        }
                    }
                    log::debug!(
                        "claude scan: {} sessions, {} subagents ({} running), {} codex rollouts",
                        data.subagents.len(),
                        data.subagent_count(),
                        data.subagents
                            .values()
                            .flatten()
                            .filter(|a| !a.state.is_finished())
                            .count(),
                        data.codex.len()
                    );
                    if !outputs.send(&outputs.data, data, "claude scan") {
                        return;
                    }
                }
                Err(_) => log::error!("claude scan panicked; continuing"),
            }
            log::debug!(target: "stronghold::activity", "session-scan elapsed_ms={}", scan_started.elapsed().as_millis());
            next_refresh = Instant::now() + config.refresh;
        }

        if let Some(w) = &mut watched
            && !poll_transcript(w, outputs)
        {
            return;
        }

        let wait = if terminals.is_some() {
            next_refresh
                .saturating_duration_since(Instant::now())
                .min(config.transcript_poll)
        } else {
            config.transcript_poll
        };
        let first = match commands.recv_timeout(wait) {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        for cmd in std::iter::once(first).chain(commands.try_iter()) {
            match cmd {
                Command::Terminals(terms) => {
                    let new_handles: BTreeSet<String> =
                        terms.iter().map(|t| t.handle.clone()).collect();
                    if terminals.is_none() || new_handles != handles {
                        next_refresh = Instant::now();
                    }
                    file_bindings.retain(|b| b.current(&terms));
                    file_watch.bind(file_bindings.clone());
                    handles = new_handles;
                    terminals = Some(terms);
                }
                Command::WatchTranscript(path) => {
                    if watched.as_ref().map(|w| w.reader.path()) != path.as_deref() {
                        watched = path.map(|path| Watched {
                            reader: HistoryReader::new(path),
                            seen: None,
                        });
                    }
                }
                Command::WatchForwards(new) => {
                    if new != forward_handles {
                        forward_handles = new;
                        next_refresh = Instant::now();
                    }
                }
                Command::WatchLorekeeper(target) => ledger_watch.watch_lorekeeper(target),
                Command::Shutdown => return,
            }
        }
    }
}

/// Transcript paths of the `handles` that are mapped to a session.
fn forward_transcripts(data: &ClaudeData, handles: &BTreeSet<String>) -> BTreeMap<String, PathBuf> {
    handles
        .iter()
        .filter_map(|h| {
            let session = data.session_by_handle.get(h)?.session()?;
            Some((h.clone(), session.transcript_path.clone()))
        })
        .collect()
}

/// Transcript paths of every Claude terminal mapped to a session, for [`SendWatch`]. A
/// transcript several terminals are mapped to goes to the one mapped exactly, and to none when
/// all are guesses: an envelope from the wrong terminal is worse than none.
fn sender_transcripts(data: &ClaudeData) -> BTreeMap<String, PathBuf> {
    let mut by_path: BTreeMap<&PathBuf, Vec<(&String, bool)>> = BTreeMap::new();
    for (handle, m) in &data.session_by_handle {
        if let Some(session) = m.session() {
            let exact = matches!(m, SessionMatch::Unique(_));
            by_path
                .entry(&session.transcript_path)
                .or_default()
                .push((handle, exact));
        }
    }
    by_path
        .into_iter()
        .filter_map(|(path, handles)| {
            let handle = match handles.as_slice() {
                [(h, _)] => *h,
                _ => {
                    let mut exact = handles.iter().filter(|(_, e)| *e);
                    match (exact.next(), exact.next()) {
                        (Some((h, _)), None) => *h,
                        _ => return None,
                    }
                }
            };
            Some((handle.clone(), path.clone()))
        })
        .collect()
}

/// What [`LedgerWatch`] reads: the Claude transcripts of [`sender_transcripts`], and each Codex
/// terminal's rollout unless it is only a guess among terminals sharing a worktree.
fn ledger_transcripts(data: &ClaudeData) -> BTreeMap<String, PathBuf> {
    let mut out = sender_transcripts(data);
    out.extend(
        data.codex
            .iter()
            .filter(|(_, s)| !s.rollout.ambiguous)
            .map(|(handle, s)| (handle.clone(), s.rollout.rollout.path.clone())),
    );
    out
}

/// Reads what was appended to the watched transcript when its size or mtime changed; `false`
/// once the UI side is gone.
fn poll_transcript(watched: &mut Watched, outputs: &Outputs) -> bool {
    let state = std::fs::metadata(watched.reader.path())
        .ok()
        .map(|m| (m.len(), m.modified().unwrap_or(UNIX_EPOCH)));
    if state.is_none() || state == watched.seen {
        return true;
    }
    watched.seen = state;
    match watched.reader.read_new() {
        Ok(Some(chunk)) => {
            if outputs.history.send(chunk).is_err() {
                return false;
            }
            if let Some(repaint) = &outputs.repaint {
                repaint();
            }
            true
        }
        Ok(None) => true,
        Err(e) => {
            log::debug!("cannot read {}: {e}", watched.reader.path().display());
            true
        }
    }
}

fn wall_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::Path;

    use serde_json::json;
    use tempfile::TempDir;

    use super::*;
    use crate::claude::encode_project_dir;
    use crate::claude::subagents::{SubagentParent, SubagentState};
    use crate::orca::AgentIdentity;

    const SESSION: &str = "11111111-2222-3333-4444-555555555555";
    const CWD: &str = "/Users/me/repo";

    /// A projects tree with one session for [`CWD`] and a subagent `a1` with child `a2`.
    struct Tree {
        tmp: TempDir,
    }

    impl Tree {
        fn new() -> Self {
            let tmp = TempDir::new().unwrap();
            let project = tmp.path().join(encode_project_dir(Path::new(CWD)));
            let subagents = project.join(SESSION).join("subagents");
            fs::create_dir_all(&subagents).unwrap();
            fs::write(
                project.join(format!("{SESSION}.jsonl")),
                format!("{}\n", json!({"type": "user", "cwd": CWD})),
            )
            .unwrap();
            let tree = Self { tmp };
            tree.agent("a1", None, "Review the diff");
            tree.agent("a2", Some("a1"), "Check tests");
            tree
        }

        fn root(&self) -> PathBuf {
            self.tmp.path().to_path_buf()
        }

        fn transcript(&self, id: &str) -> PathBuf {
            self.root()
                .join(encode_project_dir(Path::new(CWD)))
                .join(SESSION)
                .join("subagents")
                .join(format!("agent-{id}.jsonl"))
        }

        fn agent(&self, id: &str, parent: Option<&str>, description: &str) {
            let mut meta = json!({
                "agentType": "general-purpose", "description": description,
                "toolUseId": format!("toolu_{id}"), "spawnDepth": 1, "model": "opus",
            });
            if let Some(p) = parent {
                meta["parentAgentId"] = json!(p);
                meta["spawnDepth"] = json!(2);
            }
            let jsonl = self.transcript(id);
            fs::write(jsonl.with_extension("meta.json"), meta.to_string()).unwrap();
            let first = json!({"type": "user", "agentId": id,
                "message": {"role": "user", "content": "do the thing"}});
            fs::write(&jsonl, format!("{first}\n")).unwrap();
        }
    }

    #[test]
    fn file_activity_flows_without_opening_a_conversation_and_keeps_child_identity() {
        let tree = Tree::new();
        let worker = ClaudeWorker::spawn_with(config(&tree), None);
        worker.send_terminals(vec![claude_terminal("t1")]);
        wait_for(|| worker.latest());
        // Allow the first activity scan to establish its EOF baseline.
        std::thread::sleep(Duration::from_millis(300));
        let path = tree.transcript("a1");
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "{}", json!({"message":{"content":[{"type":"tool_use","id":"edit1","name":"Edit","input":{}}]}})).unwrap();
        writeln!(f, "{}", json!({"message":{"content":[{"type":"tool_result","tool_use_id":"edit1","is_error":false}]}})).unwrap();
        let events = wait_for(|| {
            let events = worker.file_events();
            (!events.is_empty()).then_some(events)
        });
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, crate::file_activity::Kind::Write);
        assert_eq!(
            events[0].binding.actor,
            crate::model::NodeId::subagent(SESSION, "a1").0
        );
        assert_eq!(events[0].binding.owner, "t1");
    }

    fn claude_terminal(handle: &str) -> Terminal {
        Terminal {
            handle: handle.into(),
            worktree_path: Some(CWD.into()),
            agent_identity: Some(AgentIdentity::Claude),
            connected: true,
            ..Default::default()
        }
    }

    fn config(tree: &Tree) -> ClaudeWorkerConfig {
        ClaudeWorkerConfig {
            projects_root: tree.root(),
            session_map_path: tree.root().join("no-session-map.jsonl"),
            codex_sessions_root: tree.root().join("no-codex-sessions"),
            refresh: Duration::from_millis(50),
            transcript_poll: Duration::from_millis(20),
        }
    }

    fn wait_for<T>(mut poll: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(v) = poll() {
                return v;
            }
            assert!(Instant::now() < deadline, "timed out");
            std::thread::park_timeout(Duration::from_millis(10));
        }
    }

    #[test]
    fn hooked_terminal_without_orca_metadata_gets_chat_and_agent_identity() {
        let tree = Tree::new();
        let terminal = Terminal {
            handle: "term_worker".into(),
            tab_id: Some("tab".into()),
            leaf_id: Some("leaf".into()),
            worktree_path: Some(CWD.into()),
            connected: true,
            writable: true,
            ..Default::default()
        };
        let mut hooks = HookMappings::default();
        hooks.by_pane_key.insert("tab:leaf".into(), SESSION.into());
        let data = collect(
            &SessionLocator::new(tree.root()),
            &mut SubagentWatcher::new(),
            &mut UsageTracker::new(),
            &mut TurnTracker::new(),
            std::slice::from_ref(&terminal),
            &hooks,
            wall_clock_ms(),
        );
        let expected = tree
            .root()
            .join(encode_project_dir(Path::new(CWD)))
            .join(format!("{SESSION}.jsonl"));
        assert_eq!(
            data.conversation_path("term_worker"),
            Some(expected.as_path())
        );
        assert_eq!(
            data.prompt_conversation_path("term_worker"),
            Some(expected.as_path())
        );
        assert_eq!(data.subagent_count(), 2);

        let clan = crate::clan::ClanData {
            terminals: vec![terminal],
            ..Default::default()
        };
        let snapshot =
            crate::model::ClanSnapshot::build_with_claude(&clan, Some(&data), wall_clock_ms());
        let node = snapshot
            .nodes
            .iter()
            .find(|n| n.terminal_handle.as_deref() == Some("term_worker"))
            .unwrap();
        assert_eq!(node.agent, Some(AgentIdentity::Claude));
    }

    #[test]
    fn heuristic_history_match_cannot_supply_a_prompt_source() {
        let session = SessionInfo {
            session_id: "other".into(),
            transcript_path: "/other.jsonl".into(),
            dir: None,
            modified_ms: 0,
            cwd_from_transcript: None,
        };
        let data = ClaudeData {
            session_by_handle: [(
                "t1".into(),
                SessionMatch::Ambiguous {
                    candidates: vec![session.clone()],
                    chosen: Some(session),
                },
            )]
            .into(),
            ..Default::default()
        };
        assert!(data.conversation_path("t1").is_some());
        assert!(data.prompt_conversation_path("t1").is_none());
    }

    #[test]
    fn collect_maps_terminals_and_scans_subagents() {
        let tree = Tree::new();
        let locator = SessionLocator::new(tree.root());
        let mut watcher = SubagentWatcher::new();
        let terminals = vec![claude_terminal("term_a"), Terminal::default()];
        let data = collect(
            &locator,
            &mut watcher,
            &mut UsageTracker::new(),
            &mut TurnTracker::new(),
            &terminals,
            &HookMappings::default(),
            wall_clock_ms(),
        );
        assert_eq!(data.session_by_handle.len(), 1);
        assert!(data.prompt_conversation_path("term_a").is_none());
        let session = data.session_by_handle["term_a"].session().unwrap();
        assert_eq!(session.session_id, SESSION);
        assert_eq!(data.subagent_count(), 2);
        let child = data.subagent(SESSION, "a2").unwrap();
        assert_eq!(child.parent, SubagentParent::Agent("a1".into()));
        assert_eq!(child.state, SubagentState::Running);
        assert!(data.subagent(SESSION, "zz").is_none());
    }

    #[test]
    fn worker_publishes_scans_after_terminals_arrive() {
        let tree = Tree::new();
        let worker = ClaudeWorker::spawn_with(config(&tree), None);
        std::thread::sleep(Duration::from_millis(100));
        assert!(worker.latest().is_none(), "no scan before terminals");

        worker.send_terminals(vec![claude_terminal("term_a")]);
        let data = wait_for(|| worker.latest());
        assert_eq!(data.subagent_count(), 2);

        tree.agent("a3", None, "Third");
        let data = wait_for(|| worker.latest().filter(|d| d.subagent_count() == 3));
        assert!(data.subagent(SESSION, "a3").is_some());
    }

    /// Texts of the prompts and replies in `chunks`.
    fn texts(chunks: &[HistoryChunk]) -> Vec<String> {
        let mut t = crate::chat::Transcript::default();
        for record in chunks.iter().flat_map(|c| &c.records) {
            t.apply_history(record);
        }
        t.items
            .iter()
            .filter_map(|item| match item {
                crate::chat::ChatItem::User(s) => Some(format!("> {s}")),
                crate::chat::ChatItem::Assistant { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn codex_mapping_selects_a_conversation_and_worker_reads_it() {
        let tree = Tree::new();
        let mut config = config(&tree);
        config.codex_sessions_root = tree.root().join("codex");
        let now = wall_clock_ms();
        let path = crate::codex::rollouts::tests::write_rollout(
            &config.codex_sessions_root,
            "2026/10/15",
            "codex-chat",
            CWD,
            json!("cli"),
            now,
        );
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{}", json!({"type":"response_item", "payload":{"type":"message", "role":"assistant", "content":[{"type":"output_text", "text":"Codex reply"}]}})).unwrap();
        drop(file);
        let worker = ClaudeWorker::spawn_with(config, None);
        worker.send_terminals(vec![crate::codex::rollouts::tests::codex_terminal(
            "codex", CWD, now,
        )]);
        let data = wait_for(|| worker.latest().filter(|d| d.codex.contains_key("codex")));
        assert_eq!(data.conversation_path("codex"), Some(path.as_path()));
        assert!(data.conversation_path("unmapped").is_none());
        worker.watch_transcript(data.conversation_path("codex").map(PathBuf::from));
        let chunks = wait_for(|| Some(worker.history_chunks()).filter(|c| !c.is_empty()));
        assert_eq!(texts(&chunks), vec!["Codex reply"]);
        let claude = ClaudeData {
            session_by_handle: [("claude".into(), SessionMatch::Unique(info("/claude.jsonl")))]
                .into(),
            ..Default::default()
        };
        assert_eq!(
            claude.conversation_path("claude"),
            Some(std::path::Path::new("/claude.jsonl"))
        );
    }

    #[test]
    fn effective_identity_prefers_orca_then_hook_then_rollout_and_process_can_veto() {
        use crate::orca::{AgentIdentity, processes::AgentProcess};
        let mut data = ClaudeData::default();
        data.codex.insert(
            "agent".into(),
            crate::codex::CodexSession {
                activity: None,
                rollout: crate::codex::RolloutMatch {
                    rollout: crate::codex::Rollout {
                        session_id: "codex".into(),
                        cwd: "/repo".into(),
                        path: "/rollout.jsonl".into(),
                        modified_ms: 0,
                    },
                    ambiguous: false,
                },
                usage: None,
            },
        );
        let mut terminal = Terminal {
            handle: "agent".into(),
            ..Default::default()
        };
        data.identity_terminals = vec![terminal.clone()];
        data.apply_identities(std::slice::from_mut(&mut terminal));
        assert_eq!(terminal.effective_identity(), Some(&AgentIdentity::Codex));
        data.session_by_handle
            .insert("agent".into(), SessionMatch::Unique(info("/claude.jsonl")));
        data.apply_identities(std::slice::from_mut(&mut terminal));
        assert_eq!(terminal.effective_identity(), Some(&AgentIdentity::Claude));
        let mut replacement = terminal.clone();
        replacement.pty_id = Some("replacement".into());
        data.apply_identities(std::slice::from_mut(&mut replacement));
        assert_eq!(replacement.effective_identity(), None);
        terminal.agent_identity = Some(AgentIdentity::Codex);
        assert_eq!(terminal.effective_identity(), Some(&AgentIdentity::Codex));
        terminal.agent_process = AgentProcess::Absent;
        assert_eq!(terminal.effective_identity(), None);
        terminal.agent_process = AgentProcess::Running {
            agent: AgentIdentity::Claude,
            foreground: true,
        };
        assert_eq!(terminal.effective_identity(), Some(&AgentIdentity::Claude));
        data.session_by_handle.clear();
        data.codex.clear();
        data.apply_identities(std::slice::from_mut(&mut terminal));
        assert_eq!(terminal.session_identity, None);
    }

    #[test]
    fn worker_reads_the_whole_watched_transcript_then_appends() {
        let tree = Tree::new();
        let worker = ClaudeWorker::spawn_with(config(&tree), None);
        let path = tree.transcript("a1");
        worker.watch_transcript(Some(path.clone()));
        let first = wait_for(|| Some(worker.history_chunks()).filter(|c| !c.is_empty()));
        assert_eq!(first[0].path, path);
        assert_eq!(texts(&first), vec!["> do the thing"]);

        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        let record = json!({"type": "assistant", "message": {"id": "m1", "content": [
            {"type": "text", "text": "on it"}]}});
        writeln!(f, "{record}").unwrap();
        drop(f);
        let next = wait_for(|| Some(worker.history_chunks()).filter(|c| !c.is_empty()));
        assert!(!next[0].reset);
        assert_eq!(texts(&next), vec!["on it"], "only the new record");

        worker.watch_transcript(None);
        std::thread::sleep(Duration::from_millis(100));
        let _ = worker.history_chunks();
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "{record}").unwrap();
        drop(f);
        std::thread::sleep(Duration::from_millis(150));
        assert!(worker.history_chunks().is_empty(), "unwatched");
    }

    fn info(path: &str) -> SessionInfo {
        SessionInfo {
            session_id: path.into(),
            transcript_path: path.into(),
            dir: None,
            modified_ms: 0,
            cwd_from_transcript: None,
        }
    }

    #[test]
    fn sends_are_read_from_transcripts_owned_by_one_terminal() {
        let ambiguous = |path: &str| SessionMatch::Ambiguous {
            candidates: vec![info(path)],
            chosen: Some(info(path)),
        };
        let data = ClaudeData {
            session_by_handle: [
                ("term_unique".to_string(), SessionMatch::Unique(info("/a"))),
                ("term_guess".into(), ambiguous("/b")),
                ("term_exact".into(), SessionMatch::Unique(info("/c"))),
                ("term_guess_c".into(), ambiguous("/c")),
                ("term_guess_d1".into(), ambiguous("/d")),
                ("term_guess_d2".into(), ambiguous("/d")),
                ("term_none".into(), SessionMatch::None),
            ]
            .into(),
            ..Default::default()
        };
        let found = sender_transcripts(&data);
        let expected: BTreeMap<String, PathBuf> = [
            ("term_unique".to_string(), PathBuf::from("/a")),
            ("term_guess".into(), "/b".into()),
            ("term_exact".into(), "/c".into()),
        ]
        .into();
        assert_eq!(found, expected);
    }

    #[test]
    fn worker_reports_terminal_sends_made_after_it_started() {
        let tree = Tree::new();
        let transcript = tree
            .root()
            .join(encode_project_dir(Path::new(CWD)))
            .join(format!("{SESSION}.jsonl"));
        let send = |target: &str| {
            let at = jiff::Timestamp::now().to_string();
            json!({"type": "assistant", "timestamp": at, "message": {"content": [
                {"type": "tool_use", "name": "Bash", "input": {"command":
                    format!("orca terminal send --terminal {target} --text hi --enter")}}]}})
        };
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        writeln!(f, "{}", send("term_old")).unwrap();
        f.flush().unwrap();

        let worker = ClaudeWorker::spawn_with(config(&tree), None);
        worker.send_terminals(vec![claude_terminal("term_a")]);
        wait_for(|| worker.latest());
        assert!(worker.terminal_sends().is_empty(), "history is not traffic");

        writeln!(f, "{}", send("term_b")).unwrap();
        f.flush().unwrap();
        let sent = wait_for(|| Some(worker.terminal_sends()).filter(|s| !s.is_empty()));
        assert_eq!(
            sent,
            [AgentMessage::new(
                "term_a",
                "term_b",
                crate::traffic::MessageKind::Message
            )]
        );
    }

    #[test]
    fn worker_reports_ledger_calls_made_after_it_started() {
        let tree = Tree::new();
        let transcript = tree
            .root()
            .join(encode_project_dir(Path::new(CWD)))
            .join(format!("{SESSION}.jsonl"));
        let call = |id: &str, tool: &str| {
            let at = jiff::Timestamp::now().to_string();
            json!({"type": "assistant", "timestamp": at, "message": {"content": [
                {"type": "tool_use", "id": id, "name": format!("mcp__ledger__{tool}"),
                    "input": {}}]}})
        };
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        writeln!(f, "{}", call("toolu_old", "search_notes")).unwrap();
        f.flush().unwrap();

        let worker = ClaudeWorker::spawn_with(config(&tree), None);
        worker.send_terminals(vec![claude_terminal("term_a")]);
        wait_for(|| worker.latest());
        assert!(worker.terminal_sends().is_empty(), "history is not traffic");

        writeln!(f, "{}", call("toolu_1", "search_notes")).unwrap();
        writeln!(f, "{}", call("toolu_2", "write_note")).unwrap();
        f.flush().unwrap();
        let sent = wait_for(|| Some(worker.terminal_sends()).filter(|s| s.len() >= 2));
        assert_eq!(
            sent,
            [
                crate::traffic::ledger::message("term_a", "search_notes"),
                crate::traffic::ledger::message("term_a", "write_note"),
            ]
        );
    }
}
