//! Orca actions that change something (terminal input, tab switching, closing sessions), run
//! off the UI thread.
//!
//! [`ActionRunner`] owns one worker thread that executes [`Action`]s in submission order and
//! reports each as an [`ActionResult`]. The executor is a trait so tests (and the whip later)
//! can drive the runner without touching real terminals.

use std::process::Command;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};

use crate::orca::{OrcaClient, OrcaError, TerminalInput};

/// Bundle id of Orca.app, used to bring its window to the front.
pub const ORCA_BUNDLE_ID: &str = "com.stablyai.orca";

/// Timeout for action calls. `terminal send` with text and Enter waits until the agent reacts
/// to the prompt (Orca gives up after 30 s), so it needs far longer than a read.
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(45);

/// A keypress sent as raw bytes through `orca terminal send --text` (without `--enter`, Orca
/// writes the text to the PTY unchanged; with `--enter` it pastes it and escapes `ESC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Escape,
    Up,
    Down,
    Left,
    Right,
    Tab,
    ShiftTab,
    /// A bare ASCII letter, without Enter.
    Letter(char),
    /// Ctrl plus an ASCII letter.
    Ctrl(char),
    Space,
    /// A digit key `0`–`9` (numbered choices in Claude/Codex prompts).
    Digit(u8),
}

impl Key {
    /// The bytes a terminal sends for this key (normal cursor mode).
    pub fn bytes(self) -> String {
        match self {
            Key::Escape => "\x1b".into(),
            Key::Up => "\x1b[A".into(),
            Key::Down => "\x1b[B".into(),
            Key::Right => "\x1b[C".into(),
            Key::Left => "\x1b[D".into(),
            Key::Tab => "\t".into(),
            Key::ShiftTab => "\x1b[Z".into(),
            Key::Letter(c) if c.is_ascii_alphabetic() => c.to_string(),
            Key::Ctrl(c) if c.is_ascii_alphabetic() => {
                char::from(c.to_ascii_uppercase() as u8 - b'A' + 1).to_string()
            }
            Key::Letter(_) | Key::Ctrl(_) => String::new(),
            Key::Space => " ".into(),
            Key::Digit(d) => char::from(b'0' + d.min(9)).to_string(),
        }
    }
}

impl TerminalInput {
    /// `text` followed by Enter (a prompt submission).
    pub fn line(text: impl Into<String>) -> Self {
        Self {
            text: Some(text.into()),
            enter: true,
            interrupt: false,
        }
    }

    /// A bare Enter, e.g. to accept a prompt's default choice.
    pub fn enter_key() -> Self {
        Self {
            text: None,
            enter: true,
            interrupt: false,
        }
    }

    /// Ctrl-C (Orca's `--interrupt` writes `0x03`).
    pub fn interrupt_key() -> Self {
        Self {
            text: None,
            enter: false,
            interrupt: true,
        }
    }

    /// A single keypress, written raw.
    pub fn key(key: Key) -> Self {
        Self {
            text: Some(key.bytes()),
            enter: false,
            interrupt: false,
        }
    }
}

/// A terminal operation or local report dismissal.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Chat composer input: refuse before any keys if a fresh screen has a prompt.
    CheckedSend {
        handle: String,
        agent: Option<crate::orca::AgentIdentity>,
        inputs: Vec<TerminalInput>,
    },
    /// A saved reply with stronger session and composer checks.
    Deliver(Box<crate::messages::Envelope>),
    /// Revalidates the live dialog on the action worker before every input step.
    AnswerPrompt {
        target: crate::prompt::PromptTarget,
        fingerprint: crate::prompt::Fingerprint,
        transcript: Option<crate::prompt::TranscriptRef>,
        answer: crate::prompt::Answer,
    },
    /// Tell the requesting dwarf its todo is done, then acknowledge that exact report.
    CompleteTodo { handle: String, report_id: String },
    /// Dismiss an already-closed report-only agent locally.
    AcknowledgeReport { node_id: String, report_id: String },
    /// One shell submission; its mode key and pasted command cannot interleave with another action.
    Shell {
        handle: String,
        command: String,
        agent: crate::orca::AgentIdentity,
    },
    /// `orca terminal send`.
    Send {
        handle: String,
        input: TerminalInput,
    },
    /// `orca terminal switch`, then bring Orca's window to the front.
    Switch { handle: String },
    Review {
        handle: String,
        request: crate::orca::review::OpenRequest,
    },
    /// `orca orchestration worker-stop`: fence the dispatch (and close its supervised terminal).
    WorkerStop {
        dispatch_id: String,
        /// The worker's terminal, for status and logs.
        handle: Option<String>,
    },
    /// `orca terminal close`, or with `tab` the terminal's whole tab. A terminal that is
    /// already gone counts as closed.
    CloseTerminal { handle: String, tab: bool },
}

impl Action {
    pub fn prompt_refresh(&self) -> Vec<crate::poller::PollerCommand> {
        let handle = match self {
            Self::AnswerPrompt { target, .. } => &target.handle,
            Self::CheckedSend { handle, .. } => handle,
            Self::Deliver(e) => &e.target.handle,
            _ => return vec![],
        };
        vec![
            crate::poller::PollerCommand::RefreshPrompt(handle.clone()),
            crate::poller::PollerCommand::RefreshScreen,
        ]
    }

    /// The terminal the action is about (a worker-stop without one: its dispatch id).
    pub fn handle(&self) -> &str {
        match self {
            Action::AnswerPrompt { target, .. } => &target.handle,
            Action::Deliver(e) => &e.target.handle,
            Action::AcknowledgeReport { node_id, .. } => node_id,
            Action::CompleteTodo { handle, .. }
            | Action::Send { handle, .. }
            | Action::CheckedSend { handle, .. }
            | Action::Shell { handle, .. }
            | Action::Switch { handle }
            | Action::Review { handle, .. }
            | Action::CloseTerminal { handle, .. } => handle,
            Action::WorkerStop {
                handle,
                dispatch_id,
                ..
            } => handle.as_deref().unwrap_or(dispatch_id),
        }
    }

    /// Description used in close plans and control API results.
    pub fn command(&self) -> String {
        match self {
            Self::AnswerPrompt { target, .. } => {
                format!("Answer current prompt on {}", target.handle)
            }
            Self::CompleteTodo { handle, .. } => format!("Tell {handle} Karl completed the todo"),
            Self::AcknowledgeReport { node_id, .. } => {
                format!("Acknowledge report and dismiss closed agent {node_id}")
            }
            _ => format!("orca {}", self.cli_args().join(" ")),
        }
    }

    /// The first Orca command (without `--json`); review navigation resolves its target first.
    pub fn cli_args(&self) -> Vec<String> {
        use crate::orca::commands;
        match self {
            Action::CheckedSend { .. } | Action::Deliver(_) => {
                commands::terminal_read_screen_args(self.handle())
            }
            Action::AnswerPrompt { .. }
            | Action::AcknowledgeReport { .. }
            | Action::CompleteTodo { .. } => Vec::new(),
            Action::Shell {
                handle,
                agent,
                command,
            } => crate::agent_input::shell_inputs(agent, command)
                .ok()
                .and_then(|inputs| inputs.into_iter().next())
                .map_or_else(Vec::new, |input| {
                    commands::terminal_send_args(handle, &input)
                }),
            Action::Send { handle, input } => commands::terminal_send_args(handle, input),
            Action::Switch { handle } => commands::terminal_switch_args(handle),
            Action::Review { .. } => commands::terminal_list_args(),
            Action::WorkerStop { dispatch_id, .. } => commands::worker_stop_args(dispatch_id),
            Action::CloseTerminal { handle, tab } => commands::terminal_close_args(handle, *tab),
        }
    }
}

/// Error prefix for a close that ended its session but failed to clear its reports.
pub const CLOSED_BUT_REPORTS_FAILED: &str = "Session closed, but clearing its reports failed";

/// Id the runner assigns to a submitted action, in submission order.
pub type ActionId = u64;

/// Outcome of one action.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionResult {
    pub id: ActionId,
    pub action: Action,
    pub outcome: Result<(), String>,
    /// What happened, when the executor said more than "ok" (e.g. "already closed").
    pub note: Option<String>,
    /// None after a panic means delivery is unknown, never zero writes.
    pub prompt_outcome: Option<crate::prompt::AnswerOutcome>,
}

/// Executes actions; runs on the runner's thread.
pub trait ActionExecutor: Send + 'static {
    fn execute_detailed(
        &self,
        action: &Action,
    ) -> (
        Result<Option<String>, String>,
        Option<crate::prompt::AnswerOutcome>,
    ) {
        (self.execute_noted(action), None)
    }

    fn execute(&self, action: &Action) -> Result<(), String>;

    /// Like [`ActionExecutor::execute`], with a short note on success. The runner calls this.
    fn execute_noted(&self, action: &Action) -> Result<Option<String>, String> {
        self.execute(action).map(|()| None)
    }
}

/// Error codes `terminal close` returns for a terminal that no longer exists.
pub const GONE_TERMINAL_CODES: &[&str] = &[
    "terminal_handle_stale",
    "terminal_not_found",
    "terminal_gone",
];

/// Result note of a close whose terminal was already gone (e.g. worker-stop closed it).
pub const ALREADY_CLOSED: &str = "already closed";

/// Maps a `terminal close` call's result to the action outcome: a terminal that is already
/// gone is not an error.
pub fn close_outcome(
    result: Result<crate::orca::TerminalClose, OrcaError>,
) -> Result<Option<String>, String> {
    match result {
        Ok(close) => Ok(Some(close.summary())),
        Err(err) if err.code().is_some_and(|c| GONE_TERMINAL_CODES.contains(&c)) => {
            Ok(Some(ALREADY_CLOSED.into()))
        }
        Err(err) => Err(err.to_string()),
    }
}

/// Maps a `worker-stop` call's result to the action outcome; `stop_unknown` is an error.
pub fn worker_stop_outcome(
    result: Result<crate::orca::WorkerStopResult, OrcaError>,
) -> Result<Option<String>, String> {
    let stop = result.map_err(|e| e.to_string())?;
    if stop.outcome_unknown() {
        return Err(stop.summary());
    }
    Ok(Some(stop.summary()))
}

/// Executes actions with the real `orca` CLI.
#[derive(Debug, Clone)]
pub struct OrcaExecutor {
    client: OrcaClient,
    reports_path: std::path::PathBuf,
}

impl OrcaExecutor {
    pub fn new(client: OrcaClient) -> Self {
        Self {
            client,
            reports_path: crate::claude::hook::data_dir().join(crate::agent_reports::FILE),
        }
    }
}

impl Default for OrcaExecutor {
    fn default() -> Self {
        Self::new(OrcaClient::new().timeout(ACTION_TIMEOUT))
    }
}

impl ActionExecutor for OrcaExecutor {
    fn execute_detailed(
        &self,
        action: &Action,
    ) -> (
        Result<Option<String>, String>,
        Option<crate::prompt::AnswerOutcome>,
    ) {
        if let Action::AnswerPrompt {
            target,
            fingerprint,
            transcript,
            answer,
        } = action
        {
            let outcome = crate::prompt::answer(
                &crate::prompt::guard::OrcaPromptIo {
                    client: &self.client,
                },
                target,
                fingerprint,
                transcript.as_ref(),
                answer,
            );
            let result = if outcome.complete() {
                Ok(Some(outcome.message()))
            } else {
                Err(outcome.message())
            };
            (result, Some(outcome))
        } else {
            (self.execute_noted(action), None)
        }
    }

    fn execute(&self, action: &Action) -> Result<(), String> {
        self.execute_noted(action).map(|_| ())
    }

    fn execute_noted(&self, action: &Action) -> Result<Option<String>, String> {
        match action {
            Action::CheckedSend {
                handle,
                agent,
                inputs,
            } => {
                let screen = self
                    .client
                    .terminal_read_screen(handle)
                    .map_err(|_| "Could not check the screen. Nothing was sent.".to_owned())?;
                if screen.source != Some(crate::orca::ReadSource::Screen) {
                    return Err("Could not check the screen. Nothing was sent.".into());
                }
                if crate::prompt::resolve(&screen.tail, agent.as_ref(), &[]).is_some() {
                    return Err("A prompt appeared. Nothing was sent.".into());
                }
                self.send_checked(handle, inputs).map(|_| None)
            }
            Action::Deliver(e) => {
                e.deliver(&self.client, self.reports_path.parent().unwrap(), || {
                    self.send_checked(&e.target.handle, &[TerminalInput::line(e.line())])
                })
            }
            Action::AnswerPrompt { .. } => self.execute_detailed(action).0,
            Action::CompleteTodo { handle, report_id } => {
                // Release the store lock before sending: the dwarf may immediately file its next report.
                let report = crate::agent_reports::Store::open(&self.reports_path)
                    .map_err(|e| e.to_string())?
                    .reports
                    .into_iter()
                    .find(|r| &r.id == report_id && r.is_todo() && !r.acknowledged);
                let Some(report) = report else {
                    return Ok(Some("Todo already completed or replaced".into()));
                };
                self.execute(&Action::Send {
                    handle: handle.clone(),
                    input: TerminalInput::line(report.completion_message()),
                })?;
                crate::agent_reports::Store::open(&self.reports_path)
                    .and_then(|mut store| store.acknowledge(report_id))
                    .map_err(|e| format!("Message sent, but could not save completion: {e}"))?;
                Ok(Some("Karl's completion delivered".into()))
            }
            Action::AcknowledgeReport { node_id, report_id } => {
                crate::agent_reports::Store::open(&self.reports_path)
                    .and_then(|mut store| {
                        let origin = store
                            .reports
                            .iter()
                            .find(|r| &r.id == report_id)
                            .map(|r| r.origin.clone())
                            .unwrap_or_default();
                        store.acknowledge_agent(node_id, &origin)
                    })
                    .map_err(|error| error.to_string())?;
                Ok(Some("Report acknowledged; closed agent dismissed".into()))
            }
            Action::Shell {
                handle,
                agent,
                command,
            } => {
                for input in crate::agent_input::shell_inputs(agent, command)? {
                    self.execute(&Action::Send {
                        handle: handle.clone(),
                        input,
                    }).map_err(|error| format!("{error}. Check Screen before retrying: shell input may already have reached the CLI."))?;
                }
                Ok(None)
            }
            Action::Send { handle, input } => {
                let send = self
                    .client
                    .terminal_send(handle, input)
                    .map_err(|e| e.to_string())?;
                if send.accepted == Some(false) {
                    return Err(match send.refused_reason {
                        Some(reason) => format!("Orca refused the input: {reason}"),
                        None => {
                            "Orca did not accept the input (terminal locked or not writable)".into()
                        }
                    });
                }
                Ok(None)
            }
            Action::Switch { handle } => {
                self.client
                    .terminal_switch(handle)
                    .map_err(|e| e.to_string())?;
                // `terminal switch` only selects the tab inside Orca; it doesn't raise the window.
                activate_orca().map(|()| None)
            }
            Action::Review { handle, request } => {
                let note = self.client.open_review(handle, request)?;
                activate_orca()?;
                Ok(Some(note))
            }
            Action::WorkerStop {
                dispatch_id,
                handle,
            } => {
                let result = self.client.worker_stop(dispatch_id);
                let mut handles: Vec<_> = handle.iter().cloned().collect();
                if let Ok(stop) = &result
                    && let Some(handle) = stop.close.as_ref().and_then(|c| c.handle.as_ref())
                {
                    handles.push(handle.clone());
                }
                let note = worker_stop_outcome(result)?;
                self.acknowledge_closed(&handles, Some(dispatch_id), None)?;
                Ok(note)
            }
            Action::CloseTerminal { handle, tab } => {
                let mut handles = vec![handle.clone()];
                let mut tab_id = None;
                if *tab {
                    let list = self.client.terminal_list().map_err(|e| e.to_string())?;
                    if list.truncated {
                        return Err("Cannot close tab: terminal list was truncated".into());
                    }
                    tab_id = list
                        .terminals
                        .iter()
                        .find(|t| &t.handle == handle)
                        .and_then(|t| t.tab_id.clone());
                    if let Some(id) = &tab_id {
                        handles.extend(
                            list.terminals
                                .iter()
                                .filter(|t| t.tab_id.as_ref() == Some(id))
                                .map(|t| t.handle.clone()),
                        );
                    }
                }
                let result = self.client.terminal_close(handle, *tab);
                if *tab && let Ok(close) = &result {
                    tab_id = tab_id.or_else(|| close.tab_id.clone());
                }
                let note = close_outcome(result)?;
                self.acknowledge_closed(&handles, None, tab_id.as_deref())?;
                Ok(note)
            }
        }
    }
}

impl OrcaExecutor {
    fn send_checked(&self, handle: &str, inputs: &[TerminalInput]) -> Result<(), String> {
        for input in inputs {
            self.execute(&Action::Send { handle: handle.to_owned(), input: input.clone() })
                        .map_err(|error| format!("{error}. Check Screen before retrying: input may already have reached the terminal."))?;
        }
        Ok(())
    }
    fn acknowledge_closed(
        &self,
        handles: &[String],
        dispatch: Option<&str>,
        tab: Option<&str>,
    ) -> Result<(), String> {
        crate::agent_reports::Store::open(&self.reports_path)
            .and_then(|mut store| store.acknowledge_closed(handles, dispatch, tab))
            .map_err(|e| format!("{CLOSED_BUT_REPORTS_FAILED}: {e}"))
    }
}

/// Brings Orca.app to the front (`open -b`, which never starts a second instance).
pub(crate) fn activate_orca() -> Result<(), String> {
    let status = Command::new("open")
        .args(["-b", ORCA_BUNDLE_ID])
        .status()
        .map_err(|e| format!("tab selected, but activating Orca failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "tab selected, but activating Orca failed: open exited with {status}"
        ))
    }
}

/// Callback that wakes the UI when a result is ready.
pub type Wake = Box<dyn Fn() + Send + Sync>;

type Job = (ActionId, Action);

/// Keep Karl's actions FIFO. Only start a background check when that queue is empty.
fn next_job(jobs: &Receiver<Job>, checks: &Receiver<Job>) -> Option<Job> {
    crossbeam_channel::select_biased! {
        recv(jobs) -> action => action.ok().or_else(|| checks.recv().ok()),
        recv(checks) -> check => check.ok().or_else(|| jobs.recv().ok()),
    }
}

pub struct ActionRunner {
    jobs: Option<(Sender<Job>, Sender<Job>)>,
    results: Receiver<ActionResult>,
    next_id: ActionId,
    thread: Option<JoinHandle<()>>,
}

impl ActionRunner {
    pub fn spawn(executor: impl ActionExecutor, wake: Option<Wake>) -> Self {
        let (job_tx, job_rx) = crossbeam_channel::unbounded();
        let (check_tx, check_rx) = crossbeam_channel::unbounded();
        let (result_tx, result_rx) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("orca-actions".into())
            .spawn(move || {
                while let Some((id, action)) = next_job(&job_rx, &check_rx) {
                    let (noted, prompt_outcome) =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            executor.execute_detailed(&action)
                        }))
                        .unwrap_or_else(|_| {
                            (Err("action panicked; input delivery unknown".into()), None)
                        });
                    if let Err(err) = &noted {
                        log::warn!("action on {} failed: {err}", action.handle());
                    }
                    let (outcome, note) = match noted {
                        Ok(note) => (Ok(()), note),
                        Err(err) => (Err(err), None),
                    };
                    if result_tx
                        .send(ActionResult {
                            id,
                            action,
                            outcome,
                            note,
                            prompt_outcome,
                        })
                        .is_err()
                    {
                        return;
                    }
                    if let Some(wake) = &wake {
                        wake();
                    }
                }
            })
            .expect("spawn action thread");
        Self {
            jobs: Some((job_tx, check_tx)),
            results: result_rx,
            next_id: 1,
            thread: Some(thread),
        }
    }

    /// Queues `action`; its result arrives through [`ActionRunner::poll`] with the returned id.
    pub fn submit(&mut self, action: Action) -> ActionId {
        let id = self.next_id;
        self.next_id += 1;
        if let Some((jobs, checks)) = &self.jobs {
            let jobs = if matches!(action, Action::Deliver(_)) {
                checks
            } else {
                jobs
            };
            // The thread only exits once `jobs` is dropped, so a send can't fail.
            let _ = jobs.send((id, action));
        }
        id
    }

    /// Results that arrived since the last call, in completion order.
    pub fn poll(&self) -> Vec<ActionResult> {
        self.results.try_iter().collect()
    }

    /// Blocks until the next result (tests and shutdown).
    pub fn recv_timeout(&self, timeout: Duration) -> Option<ActionResult> {
        self.results.recv_timeout(timeout).ok()
    }
}

impl ActionRunner {
    /// Closes the queue and waits for the queued actions to finish.
    pub fn join(mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("action thread panicked");
        }
    }
}

impl Drop for ActionRunner {
    fn drop(&mut self) {
        // Closing the job channel ends the thread after the queued actions finish. It isn't
        // joined: an in-flight send can take up to ACTION_TIMEOUT and must not block quitting.
        self.jobs = None;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::orca::commands::terminal_send_args;

    #[cfg(unix)]
    #[test]
    fn checked_sends_read_first_and_refuse_prompts_or_unavailable_screens_without_keys() {
        use serde_json::json;
        use std::os::unix::fs::PermissionsExt;
        let prompt: Vec<_> =
            include_str!("../tests/fixtures/screens/claude_choice_ask_user_question.txt")
                .lines()
                .collect();
        for (read, allowed, message) in [
            (json!({"ok":true,"result":{"terminal":{"source":"screen","tail":["❯"],"status":"running"}}}).to_string(), true, ""),
            (json!({"ok":true,"result":{"terminal":{"source":"screen","tail":prompt,"status":"running"}}}).to_string(), false, "A prompt appeared. Nothing was sent."),
            (json!({"ok":true,"result":{"terminal":{"source":"stream","tail":["❯"]}}}).to_string(), false, "Could not check the screen. Nothing was sent."),
            ("unreadable".into(), false, "Could not check the screen. Nothing was sent."),
        ] {
            for inputs in [vec![TerminalInput::line("hello")], vec![TerminalInput::line("/model")], vec![TerminalInput::key(Key::Escape)], crate::agent_input::shell_inputs(&crate::orca::AgentIdentity::Claude, "pwd").unwrap()] {
                let dir = tempfile::tempdir().unwrap();
                let binary = dir.path().join("orca");
                std::fs::write(dir.path().join("orca.read"), &read).unwrap();
                std::fs::write(&binary, r#"#!/bin/sh
printf '%s\n' "$*" >> "$0.log"
case "$*" in
  *"terminal read"*) cat "$0.read" ;;
  *) printf '%s\n' '{"ok":true,"result":{"send":{"accepted":true}}}' ;;
esac
"#).unwrap();
                std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
                let executor = OrcaExecutor::new(OrcaClient::with_binary(binary));
                let action = Action::CheckedSend { handle: "t1".into(), agent: Some(crate::orca::AgentIdentity::Claude), inputs: inputs.clone() };
                let outcome = executor.execute(&action);
                if allowed { assert!(outcome.is_ok(), "{outcome:?}"); } else { assert_eq!(outcome, Err(message.into())); }
                let log = std::fs::read_to_string(dir.path().join("orca.log")).unwrap();
                let calls: Vec<_> = log.lines().collect();
                assert_eq!(calls.len(), if allowed { 1 + inputs.len() } else { 1 });
                assert!(calls[0].contains("terminal read") && calls[0].contains("--screen"));
                assert!(!action.prompt_refresh().is_empty());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn shell_executor_orders_mode_key_before_command_and_stops_on_refusal() {
        use std::os::unix::fs::PermissionsExt;
        for accepted in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let binary = dir.path().join("orca");
            std::fs::write(
                &binary,
                format!(
                    r#"#!/bin/sh
printf '%s\n' "$*" >> "$0.log"
printf '%s\n' '{{"ok":true,"result":{{"send":{{"accepted":{accepted}}}}}}}'
"#
                ),
            )
            .unwrap();
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
            let executor = OrcaExecutor::new(OrcaClient::with_binary(&binary));
            let result = executor.execute(&Action::Shell {
                handle: "test-terminal".into(),
                command: "printf hi".into(),
                agent: crate::orca::AgentIdentity::Claude,
            });
            assert_eq!(result.is_ok(), accepted);
            let log = std::fs::read_to_string(dir.path().join("orca.log")).unwrap();
            let calls: Vec<_> = log.lines().collect();
            assert_eq!(calls.len(), if accepted { 2 } else { 1 });
            assert!(calls[0].contains("--text=!"));
            assert!(!calls[0].contains("--enter"));
            if accepted {
                assert!(calls[1].contains("--text=printf hi --enter"));
            }
        }
    }

    #[derive(Clone, Default)]
    struct Fake {
        log: Arc<Mutex<Vec<Action>>>,
    }

    impl ActionExecutor for Fake {
        fn execute(&self, action: &Action) -> Result<(), String> {
            // Make earlier jobs slower so out-of-order execution would show.
            if let Action::Send {
                input: TerminalInput {
                    text: Some(text), ..
                },
                ..
            } = action
            {
                if text == "slow" {
                    std::thread::sleep(Duration::from_millis(30));
                }
                if text == "boom" {
                    panic!("boom");
                }
                if text == "fail" {
                    self.log.lock().unwrap().push(action.clone());
                    return Err("nope".into());
                }
            }
            self.log.lock().unwrap().push(action.clone());
            Ok(())
        }
    }

    fn send(handle: &str, text: &str) -> Action {
        Action::Send {
            handle: handle.into(),
            input: TerminalInput::line(text),
        }
    }

    #[test]
    fn queued_input_precedes_background_checks() {
        let (jobs, normal) = crossbeam_channel::unbounded();
        let (checks, background) = crossbeam_channel::unbounded();
        checks.send((1, send("a", "check"))).unwrap();
        jobs.send((2, send("a", "Karl"))).unwrap();
        assert_eq!(next_job(&normal, &background).unwrap().0, 2);
        assert_eq!(next_job(&normal, &background).unwrap().0, 1);
    }

    #[test]
    fn key_bytes() {
        assert_eq!(Key::Escape.bytes(), "\u{1b}");
        assert_eq!(Key::Up.bytes(), "\u{1b}[A");
        assert_eq!(Key::Down.bytes(), "\u{1b}[B");
        assert_eq!(Key::Right.bytes(), "\u{1b}[C");
        assert_eq!(Key::Left.bytes(), "\u{1b}[D");
        assert_eq!(Key::Tab.bytes(), "\t");
        assert_eq!(Key::Space.bytes(), " ");
        assert_eq!(Key::Digit(3).bytes(), "3");
        assert_eq!(Key::Digit(42).bytes(), "9");
    }

    #[test]
    fn input_helpers_map_to_cli_flags() {
        let args = |input: &TerminalInput| terminal_send_args("t", input)[3..].to_vec();
        assert_eq!(
            args(&TerminalInput::line("hi\nthere")),
            vec!["--text=hi\nthere", "--enter"]
        );
        assert!(args(&TerminalInput::enter_key()) == vec!["--enter"]);
        assert!(args(&TerminalInput::interrupt_key()) == vec!["--interrupt"]);
        // Keys go raw, without Enter (Orca would paste-escape ESC otherwise).
        assert_eq!(
            args(&TerminalInput::key(Key::Escape)),
            vec!["--text=\u{1b}"]
        );
        assert_eq!(args(&TerminalInput::key(Key::Digit(1))), vec!["--text=1"]);
        assert_eq!(args(&TerminalInput::key(Key::Space)), vec!["--text= "]);
    }

    #[test]
    fn letters_shift_tab_and_control_chords_are_raw_single_keys() {
        for c in 'a'..='z' {
            for key in [
                Key::Letter(c),
                Key::Letter(c.to_ascii_uppercase()),
                Key::Ctrl(c),
            ] {
                let input = TerminalInput::key(key);
                assert!(!input.enter && !input.interrupt);
                let args = terminal_send_args("t", &input);
                assert_eq!(args.len(), 4);
                assert_eq!(args[3], format!("--text={}", key.bytes()));
            }
            assert_eq!(Key::Letter(c).bytes(), c.to_string());
            assert_eq!(Key::Ctrl(c).bytes().as_bytes(), &[c as u8 - b'a' + 1]);
            assert_eq!(
                Key::Ctrl(c).bytes(),
                Key::Ctrl(c.to_ascii_uppercase()).bytes()
            );
        }
        assert_eq!(Key::ShiftTab.bytes(), "\x1b[Z");
        assert_eq!(
            terminal_send_args("t", &TerminalInput::key(Key::ShiftTab))[3..],
            ["--text=\x1b[Z"]
        );
    }

    #[test]
    fn runner_executes_in_order_and_reports_results() {
        let fake = Fake::default();
        let mut runner = ActionRunner::spawn(fake.clone(), None);
        let a = runner.submit(send("t1", "slow"));
        let b = runner.submit(send("t2", "fail"));
        let c = runner.submit(Action::Switch {
            handle: "t3".into(),
        });
        assert!(a < b && b < c);

        let results: Vec<_> = (0..3)
            .map(|_| runner.recv_timeout(Duration::from_secs(5)).expect("result"))
            .collect();
        assert_eq!(
            results.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![a, b, c]
        );
        assert_eq!(results[0].outcome, Ok(()));
        assert_eq!(results[1].outcome, Err("nope".into()));
        assert_eq!(
            results[2].action,
            Action::Switch {
                handle: "t3".into()
            }
        );
        assert_eq!(
            *fake.log.lock().unwrap(),
            vec![
                send("t1", "slow"),
                send("t2", "fail"),
                Action::Switch {
                    handle: "t3".into()
                }
            ]
        );
        assert!(runner.poll().is_empty());
    }

    #[test]
    fn runner_survives_a_panicking_executor_and_wakes_ui() {
        let wakes = Arc::new(Mutex::new(0));
        let counter = wakes.clone();
        let mut runner = ActionRunner::spawn(
            Fake::default(),
            Some(Box::new(move || *counter.lock().unwrap() += 1)),
        );
        runner.submit(send("t1", "boom"));
        runner.submit(send("t1", "after"));
        let first = runner.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            first.outcome,
            Err("action panicked; input delivery unknown".into())
        );
        let second = runner.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(second.outcome, Ok(()));
        // The runner wakes the UI after sending each result, so the second wake
        // can land just after `recv_timeout` returns: wait for it.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while *wakes.lock().unwrap() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*wakes.lock().unwrap(), 2);
    }

    #[test]
    fn close_actions_build_cli_args() {
        let stop = Action::WorkerStop {
            dispatch_id: "d1".into(),
            handle: Some("t1".into()),
        };
        assert_eq!(
            stop.cli_args(),
            vec!["orchestration", "worker-stop", "--full", "--dispatch=d1"]
        );
        assert_eq!(stop.handle(), "t1");
        let bare = Action::WorkerStop {
            dispatch_id: "d1".into(),
            handle: None,
        };
        assert_eq!(bare.handle(), "d1");
        let close = |tab| Action::CloseTerminal {
            handle: "t1".into(),
            tab,
        };
        assert_eq!(
            close(false).cli_args(),
            vec!["terminal", "close", "--terminal=t1"]
        );
        assert_eq!(
            close(true).cli_args(),
            vec!["terminal", "close", "--terminal=t1", "--tab"]
        );
        assert_eq!(
            Action::Switch {
                handle: "t1".into()
            }
            .cli_args(),
            vec!["terminal", "switch", "--terminal=t1"]
        );
    }

    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../tests/fixtures/orca/", $name))
        };
    }

    #[test]
    fn close_outcome_treats_a_gone_terminal_as_closed() {
        use crate::orca::commands::parse_terminal_close;
        assert_eq!(
            close_outcome(parse_terminal_close(fixture!("terminal_close.json"))),
            Ok(Some("closed term_1, PTY killed".into()))
        );
        assert_eq!(
            close_outcome(parse_terminal_close(fixture!(
                "error_terminal_handle_stale.json"
            ))),
            Ok(Some(ALREADY_CLOSED.into()))
        );
        let other = close_outcome(parse_terminal_close(fixture!(
            "error_invalid_argument.json"
        )));
        assert!(other.is_err(), "{other:?}");
    }

    #[test]
    fn worker_stop_outcome_fails_on_stop_unknown() {
        use crate::orca::commands::parse_worker_stop;
        assert_eq!(
            worker_stop_outcome(parse_worker_stop(fixture!("worker_stop.json"))),
            Ok(Some("dispatch stopped, closed its terminal".into()))
        );
        let unknown = worker_stop_outcome(parse_worker_stop(fixture!("worker_stop_unknown.json")));
        assert!(unknown.unwrap_err().starts_with("dispatch stop_unknown"));
    }

    #[test]
    fn runner_reports_executor_notes() {
        struct Noting;
        impl ActionExecutor for Noting {
            fn execute(&self, _: &Action) -> Result<(), String> {
                Ok(())
            }
            fn execute_noted(&self, _: &Action) -> Result<Option<String>, String> {
                Ok(Some(ALREADY_CLOSED.into()))
            }
        }
        let mut runner = ActionRunner::spawn(Noting, None);
        runner.submit(Action::CloseTerminal {
            handle: "t".into(),
            tab: false,
        });
        let result = runner.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(result.outcome, Ok(()));
        assert_eq!(result.note.as_deref(), Some(ALREADY_CLOSED));
    }

    #[test]
    fn join_finishes_queued_actions() {
        let fake = Fake::default();
        let mut runner = ActionRunner::spawn(fake.clone(), None);
        runner.submit(send("t1", "slow"));
        runner.submit(send("t1", "two"));
        runner.join();
        assert_eq!(fake.log.lock().unwrap().len(), 2);
    }

    #[test]
    fn todo_done_delivers_once_and_only_acknowledges_after_acceptance() {
        use crate::agent_reports::{Report, Store};
        use std::os::unix::fs::PermissionsExt;
        for (accepted, replace_during_send) in [(false, false), (true, false), (true, true)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(crate::agent_reports::FILE);
            let report = Report::new(
                &serde_json::json!({"kind":"todo","summary":"Login", "action":"gcloud auth login"}),
                crate::review::mark::Origin {
                    terminal_handle: Some("agent".into()),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
            Store::open(&path).unwrap().accept(report.clone()).unwrap();
            let binary = dir.path().join("orca");
            let log = dir.path().join("calls");
            let replacement = Report::new(
                &serde_json::json!({"kind":"question", "summary":"Next?"}),
                report.origin.clone(),
                2,
            )
            .unwrap();
            let replacement_path = dir.path().join("replacement.json");
            std::fs::write(
                &replacement_path,
                serde_json::to_vec(&vec![replacement.clone()]).unwrap(),
            )
            .unwrap();
            let replace = if replace_during_send {
                format!(
                    "cp -f '{}' '{}'\n",
                    replacement_path.display(),
                    path.display()
                )
            } else {
                String::new()
            };
            std::fs::write(&binary, format!("#!/bin/sh\n{replace}printf '%s\\n' \"$@\" >> '{}'\nprintf '%s\\n' '{{\"ok\":true,\"result\":{{\"send\":{{\"accepted\":{accepted}}}}}}}'\n", log.display())).unwrap();
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
            let executor = OrcaExecutor {
                client: OrcaClient::with_binary(binary),
                reports_path: path.clone(),
            };
            let action = Action::CompleteTodo {
                handle: "agent".into(),
                report_id: report.id.clone(),
            };
            assert_eq!(executor.execute(&action).is_ok(), accepted);
            assert_eq!(
                Store::open(&path).unwrap().reports[0].acknowledged,
                accepted && !replace_during_send
            );
            let sent = std::fs::read_to_string(&log).unwrap();
            assert!(sent.contains("Karl did it: Login — gcloud auth login"));
            if accepted {
                executor.execute(&action).unwrap();
                assert_eq!(std::fs::read_to_string(&log).unwrap(), sent);
                Store::open(&path).unwrap().accept(replacement).unwrap();
                executor.execute(&action).unwrap();
                assert!(!Store::open(&path).unwrap().reports[0].acknowledged);
                assert_eq!(std::fs::read_to_string(&log).unwrap(), sent);
            }
        }
    }

    #[test]
    fn tab_and_worker_closes_clear_only_their_own_reports() {
        use crate::agent_reports::{Report, Store};
        use std::os::unix::fs::PermissionsExt;
        for (action, reply, cleared) in [
            (
                Action::CloseTerminal {
                    handle: "agent".into(),
                    tab: true,
                },
                r#"{"ok":true,"result":{"close":{"handle":"agent","tabId":"tab","closeMode":"tab"}}}"#,
                vec!["term:agent", "term:sibling", "report:pane:tab:leaf"],
            ),
            (
                Action::WorkerStop {
                    dispatch_id: "dispatch".into(),
                    handle: None,
                },
                r#"{"ok":true,"result":{"dispatchId":"dispatch","state":"stopped","processAction":"none"}}"#,
                vec!["term:agent"],
            ),
            (
                Action::WorkerStop {
                    dispatch_id: "dispatch".into(),
                    handle: Some("agent".into()),
                },
                r#"{"ok":true,"result":{"dispatchId":"dispatch","state":"stop_unknown"}}"#,
                vec![],
            ),
            (
                Action::CloseTerminal {
                    handle: "agent".into(),
                    tab: false,
                },
                r#"{"ok":false,"error":{"code":"terminal_not_found","message":"gone"}}"#,
                vec!["term:agent"],
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(crate::agent_reports::FILE);
            for handle in ["agent", "sibling", "other", "pane"] {
                let mut origin = crate::review::mark::Origin::default();
                if handle == "pane" {
                    origin.pane_key = Some("tab:leaf".into());
                } else {
                    origin.terminal_handle = Some(handle.into());
                }
                if handle == "agent" {
                    origin.dispatch_id = Some("dispatch".into());
                }
                let report = Report::new(
                    &serde_json::json!({"kind":"blocked","summary":"Pending"}),
                    origin,
                    1,
                )
                .unwrap();
                Store::open(&path).unwrap().accept(report).unwrap();
            }
            let binary = dir.path().join("orca");
            let list = r#"{"ok":true,"result":{"terminals":[{"handle":"agent","tabId":"tab"},{"handle":"sibling","tabId":"tab"},{"handle":"other","tabId":"elsewhere"}]}}"#;
            std::fs::write(&binary, format!("#!/bin/sh\nif [ \"$1 $2\" = \"terminal list\" ]; then\nprintf '%s\\n' '{list}'\nelse\nprintf '%s\\n' '{reply}'\nfi\n")).unwrap();
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
            let executor = OrcaExecutor {
                client: OrcaClient::with_binary(binary),
                reports_path: path.clone(),
            };
            let result = executor.execute(&action);
            assert_eq!(
                result.is_ok(),
                !cleared.is_empty(),
                "{action:?}: {result:?}"
            );
            for report in Store::open(&path).unwrap().reports {
                assert_eq!(
                    report.acknowledged,
                    cleared.contains(&report.node_id.as_str()),
                    "{action:?}: {}",
                    report.node_id
                );
            }
        }
    }

    #[test]
    fn successful_close_acknowledges_all_pending_reports_and_failed_close_keeps_them() {
        use crate::agent_reports::{Report, Store};
        use std::os::unix::fs::PermissionsExt;
        for succeeds in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(crate::agent_reports::FILE);
            {
                let mut store = Store::open(&path).unwrap();
                for (handle, kind) in [
                    ("agent", "done"),
                    ("agent", "question"),
                    ("agent", "blocked"),
                    ("other", "done"),
                ] {
                    store.reports.push(
                        Report::new(
                            &serde_json::json!({"kind":kind,"summary":"Pending"}),
                            crate::review::mark::Origin {
                                terminal_handle: Some(handle.into()),
                                ..Default::default()
                            },
                            1,
                        )
                        .unwrap(),
                    );
                }
                store.save().unwrap();
            }
            let binary = dir.path().join("orca");
            let reply = if succeeds {
                r#"{"ok":true,"result":{"close":{"handle":"agent","ptyKilled":true}}}"#
            } else {
                r#"{"ok":false,"error":{"code":"close_failed","message":"refused"}}"#
            };
            std::fs::write(&binary, format!("#!/bin/sh\nprintf '%s\\n' '{}'\n", reply)).unwrap();
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
            let executor = OrcaExecutor {
                client: OrcaClient::with_binary(binary),
                reports_path: path.clone(),
            };
            let outcome = executor.execute(&Action::CloseTerminal {
                handle: "agent".into(),
                tab: false,
            });
            assert_eq!(outcome.is_ok(), succeeds, "{outcome:?}");
            let store = Store::open(&path).unwrap();
            for report in &store.reports {
                assert_eq!(
                    report.acknowledged,
                    succeeds && report.node_id == "term:agent",
                    "{} {}",
                    report.node_id,
                    report.kind
                );
            }
        }
    }

    #[test]
    fn closed_report_actions_persist_dismissal_without_contacting_orca() {
        use crate::{
            agent_reports::{Report, Store},
            attention::AttentionQueue,
            model::{ClanSnapshot, NodeId},
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::agent_reports::FILE);
        for handle in ["ghost-a", "ghost-b", "live"] {
            let mut report = Report::new(
                &serde_json::json!({"kind":"done", "summary":"Finished"}),
                crate::review::mark::Origin {
                    terminal_handle: Some(handle.into()),
                    ..Default::default()
                },
                1,
            )
            .unwrap();
            report.label = format!("Last known {handle}");
            Store::open(&path).unwrap().accept(report).unwrap();
        }
        let data = crate::clan::ClanData {
            terminals: vec![crate::orca::Terminal {
                handle: "live".into(),
                connected: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut queue = AttentionQueue::load(dir.path().join(crate::attention::FILE));
        let mut previous_data = data.clone();
        for handle in ["ghost-a", "ghost-b"] {
            previous_data.terminals.push(crate::orca::Terminal {
                handle: handle.into(),
                connected: true,
                ..Default::default()
            });
        }
        let mut snapshot = ClanSnapshot::build(&previous_data, 10);
        for node in &mut snapshot.nodes {
            if node.id.as_str() != "term:live" {
                node.live = false;
                node.label = format!(
                    "Last known {}",
                    node.terminal_handle.as_deref().unwrap_or_default()
                );
            }
        }
        snapshot.apply_reports(queue.ordered_entries());
        let ids = [NodeId::terminal("ghost-a"), NodeId::terminal("ghost-b")];
        let plan = crate::close::plan_bulk_close(
            ids.iter().map(|id| snapshot.node(id).unwrap()),
            &snapshot,
            &data.terminals,
            Default::default(),
        );
        assert!(plan.can_run());
        assert_eq!(plan.targets[0].label, "Last known ghost-a");
        assert!(
            Store::open(&path)
                .unwrap()
                .reports
                .iter()
                .all(|r| !r.acknowledged),
            "planning must not acknowledge anything"
        );
        let executor = OrcaExecutor {
            client: OrcaClient::with_binary(dir.path().join("orca-must-not-be-called")),
            reports_path: path.clone(),
        };
        for action in plan.actions() {
            assert!(action.command().contains("Acknowledge report"));
            executor.execute(&action).unwrap();
            executor.execute(&action).unwrap();
        }
        let mut after = ClanSnapshot::build(&data, 20);
        queue.refresh_reports(&data, &after, None).unwrap();
        after.apply_reports(queue.ordered_entries());
        assert!(ids.iter().all(|id| after.node(id).is_none()));
        assert!(after.node(&NodeId::terminal("live")).unwrap().live);
        assert_eq!(queue.ordered_entries().len(), 1);
        assert_eq!(queue.ordered_entries()[0].node_id, "term:live");
        assert_eq!(
            AttentionQueue::load(dir.path().join(crate::attention::FILE))
                .ordered_entries()
                .len(),
            1
        );
    }
}
