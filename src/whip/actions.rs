//! Nudge and notify actions, plus the action log.
//!
//! [`WhipAction`] is what the engine decides; a [`WhipExecutor`] carries it out. Nudge texts are
//! pure functions so they can be tested and previewed. Stall nudges start with `Stronghold:` so
//! agents can recognise it (see `docs/heartbeat-convention.md`).

use std::sync::{Arc, Mutex};

use crate::notify::{Notifier, whip_request};
use crate::orca::{OrcaClient, OutgoingMessage, TerminalInput, WHIP_SENDER};
use crate::whip::rules::{StallReason, StallTarget};

/// Prefix of every nudge.
pub const NUDGE_PREFIX: &str = "Stronghold:";

/// How a nudge reaches its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NudgeVia {
    /// `orca orchestration send --to <to>`: `dispatch:<id>` for a worker, the terminal handle
    /// for a coordinator.
    Bus { to: String, run_id: Option<String> },
    /// `orca terminal send --text … --enter`, for a terminal idle at its prompt that ignored the
    /// bus nudge.
    Terminal { handle: String },
}

impl NudgeVia {
    /// `bus to dispatch:ctx_1` or `terminal input`.
    pub fn label(&self) -> String {
        match self {
            Self::Bus { to, .. } => format!("bus to {to}"),
            Self::Terminal { .. } => "terminal input".into(),
        }
    }
}

/// One decision of the whip engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhipAction {
    /// A stopped connection-error turn, resumed after a healthy local provider probe.
    ResumeNetwork { handle: String, attempt: u32 },
    /// One batched alert after the recovery budget is exhausted.
    NetworkRecoveryFailed { handles: Vec<String> },
    /// Ask a stalled terminal for a heartbeat. `targets` holds every stall folded into this one
    /// nudge (several tasks on one worker terminal, or several Runs of one coordinator).
    Nudge {
        handle: String,
        targets: Vec<StallTarget>,
        /// 1 for the first nudge of this stall, 2 for the second, …
        attempt: u32,
        via: NudgeVia,
        text: String,
    },
    /// Nudges were ignored: notify the user and mark the node red. Sent once per stall.
    Escalate {
        target: StallTarget,
        reason: StallReason,
        evidence: String,
    },
    /// A terminal has waited on the user longer than the threshold. Sent once per wait.
    NotifyNeedsInput { handle: String, since_ms: i64 },
    /// Real bus events typed into the Runs' coordinator; see [`crate::whip::forward`]. Live
    /// even in dry run.
    Forward {
        handle: String,
        run_ids: Vec<String>,
        /// The forwarder's keys of the events in `text`, one per event.
        keys: Vec<String>,
        text: String,
    },
    /// A Run's events have waited on an unreachable coordinator: notify the user. Once per outage.
    CoordinatorUnreachable {
        run_id: String,
        waiting: usize,
        first: String,
        reason: String,
    },
    /// Forwarding a Run's events has failed [`crate::whip::forward::ALERT_AFTER_FAILURES`]
    /// times in a row: notify the user. Once per failure streak.
    ForwardFailing {
        run_id: String,
        handle: String,
        failures: u32,
        error: String,
    },
}

impl WhipAction {
    /// Short description for the action log, e.g. `nudge #2 via terminal`.
    pub fn summary(&self) -> String {
        match self {
            Self::Nudge { attempt, via, .. } => {
                format!("nudge #{attempt} via {}", via.label())
            }
            Self::ResumeNetwork { attempt, .. } => format!("network resume #{attempt}"),
            Self::NetworkRecoveryFailed { .. } => "notify network recovery stopped".into(),
            Self::Escalate { .. } => "escalate".into(),
            Self::NotifyNeedsInput { .. } => "notify needs-input".into(),
            Self::Forward { keys, .. } => format!("forward {} event(s)", keys.len()),
            Self::CoordinatorUnreachable { .. } => "notify coordinator input unavailable".into(),
            Self::ForwardFailing { .. } => "notify forward failing".into(),
        }
    }

    /// Who the action is about, e.g. `worker term_1 task t1`.
    pub fn target_label(&self) -> String {
        match self {
            Self::ResumeNetwork { handle, .. } => format!("terminal {handle}"),
            Self::NetworkRecoveryFailed { handles } => handles.join(", "),
            Self::Nudge { targets, .. } => targets
                .iter()
                .map(target_label)
                .collect::<Vec<_>>()
                .join(", "),
            Self::Escalate { target, .. } => target_label(target),
            Self::NotifyNeedsInput { handle, .. } => format!("terminal {handle}"),
            Self::Forward {
                handle, run_ids, ..
            } => format!("coordinator {handle} run {}", run_ids.join(", ")),
            Self::CoordinatorUnreachable { run_id, .. } | Self::ForwardFailing { run_id, .. } => {
                format!("run {run_id}")
            }
        }
    }

    /// Carried out even when the whip is in dry run: event forwarding and its alerts only
    /// deliver facts, they nudge nobody.
    pub fn live_in_dry_run(&self) -> bool {
        matches!(
            self,
            Self::Forward { .. }
                | Self::CoordinatorUnreachable { .. }
                | Self::ForwardFailing { .. }
        )
    }
}

/// `worker <handle> task <id>` or `coordinator <handle> run <id>`.
pub fn target_label(target: &StallTarget) -> String {
    match target {
        StallTarget::Worker {
            handle, task_id, ..
        } => format!("worker {handle} task {task_id}"),
        StallTarget::Coordinator { handle, run_id } => {
            format!("coordinator {handle} run {run_id}")
        }
    }
}

/// Short name of a stall reason for the log.
pub fn reason_label(reason: &StallReason) -> String {
    match reason {
        StallReason::WorkerNoProgress => "worker no progress".into(),
        StallReason::MissingReport => "worker never reported".into(),
        StallReason::CoordinatorIdle { .. } => "coordinator idle".into(),
        StallReason::UnansweredAsk { message_id } => format!("unanswered ask {message_id}"),
        StallReason::QuietNoTasks => "quiet run without tasks".into(),
    }
}

// ---------------------------------------------------------------------------
// Nudge texts

/// A task named in a worker nudge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRef {
    pub id: String,
    /// Display name, when it differs from the id.
    pub title: Option<String>,
}

impl TaskRef {
    fn label(&self) -> String {
        match &self.title {
            Some(t) => format!("{} ({t})", self.id),
            None => self.id.clone(),
        }
    }
}

/// Worker nudge for one or more stalled tasks on the same terminal.
pub fn worker_nudge_text(tasks: &[TaskRef], idle_ms: i64) -> String {
    let (noun, list) = match tasks {
        [one] => ("task", one.label()),
        _ => (
            "tasks",
            tasks
                .iter()
                .map(TaskRef::label)
                .collect::<Vec<_>>()
                .join(", "),
        ),
    };
    let each = if tasks.len() > 1 { " for each" } else { "" };
    format!(
        "{NUDGE_PREFIX} no progress on {noun} {list} for {}. Send a heartbeat{each} with your \
         current phase and a one-line status, then continue — or worker_done / ask / escalation \
         if that's the truth.",
        fmt_duration(idle_ms)
    )
}

/// Worker nudge for tasks whose worker sits idle without ever reporting on the bus: its
/// `worker_done` / `merge_ready` most likely failed to send.
pub fn missing_report_nudge_text(tasks: &[TaskRef], idle_ms: i64) -> String {
    let list = tasks
        .iter()
        .map(TaskRef::label)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{NUDGE_PREFIX} you have been idle on {list} for {} and your report to the coordinator \
         never arrived on the bus. Resend worker_done/merge_ready (orca orchestration send ...); \
         if it still fails, save your report to a file and call report_to_karl {{kind: blocked}} with \
         one line and that file as url. Not finished? Send a heartbeat with your phase and continue.",
        fmt_duration(idle_ms)
    )
}

/// Worker nudge, typed into its terminal, for a task Orca marked failed while the worker kept
/// working. Its dispatch is revoked, so it cannot heartbeat; the coordinator has been told.
pub fn revoked_worker_nudge_text(tasks: &[TaskRef], idle_ms: i64) -> String {
    let list = tasks
        .iter()
        .map(TaskRef::label)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{NUDGE_PREFIX} no progress on {list} for {}. Orca marked this dispatch failed at launch, \
         so it rejects your heartbeats and reports; don't send them. Reply here with your current \
         phase and a one-line status, then continue.",
        fmt_duration(idle_ms)
    )
}

/// Coordinator nudge: `ready` tasks not started and/or finished tasks with no follow-up.
pub fn coordinator_idle_text(
    run_id: &str,
    ready: &[String],
    finished: &[String],
    idle_ms: i64,
) -> String {
    let mut work = Vec::new();
    if !ready.is_empty() {
        work.push(format!("ready task(s) not started: {}", ready.join(", ")));
    }
    if !finished.is_empty() {
        work.push(format!(
            "finished task(s) with no follow-up: {}",
            finished.join(", ")
        ));
    }
    format!(
        "{NUDGE_PREFIX} run {run_id} has had no coordinator activity for {} ({}). Dispatch or \
         task-update them, or send a `holding: <reason>` status if you're waiting on purpose.",
        fmt_duration(idle_ms),
        work.join("; ")
    )
}

/// Coordinator nudge: a worker's question has gone unanswered.
pub fn unanswered_ask_text(run_id: &str, message_id: &str, idle_ms: i64) -> String {
    format!(
        "{NUDGE_PREFIX} question {message_id} in run {run_id} has been unanswered for {} and the \
         worker is blocked on it. Reply to it, or send a `holding: <reason>` status.",
        fmt_duration(idle_ms)
    )
}

/// Coordinator nudge: a Run without tasks has gone quiet.
pub fn quiet_run_text(run_id: &str, idle_ms: i64) -> String {
    format!(
        "{NUDGE_PREFIX} run {run_id} has been quiet for {}. Carry on, or send a \
         `holding: <reason>` status if you're waiting on purpose.",
        fmt_duration(idle_ms)
    )
}

/// Manual nudge for a terminal outside any dispatch (a loose terminal, or a worker whose task
/// is no longer dispatched), typed into it.
pub fn terminal_nudge_text(idle_ms: i64) -> String {
    format!(
        "{NUDGE_PREFIX} {user} asks for a status check (your last output was {} ago). Reply with \
         your current phase and a one-line status, then continue — or say what's blocking you.",
        fmt_duration(idle_ms),
        user = crate::user::name()
    )
}

/// `45s`, `23m`, `2h05m`.
pub fn fmt_duration(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
    }
}

// ---------------------------------------------------------------------------
// Log

/// One entry of the whip's action log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhipLogEntry {
    pub at_ms: i64,
    /// E.g. `nudge #1 via bus to dispatch:ctx_1`.
    pub action: String,
    /// E.g. `worker term_1 task t1`.
    pub target: String,
    /// Why, with evidence, e.g. the nudge text or the stall evidence.
    pub reason: String,
    pub dry_run: bool,
    /// `sent`, `dry-run`, `failed: …`, `notifications off`.
    pub outcome: String,
    /// Asked for by the user ("Whip" button, `w`, control API), not decided by a tick.
    pub manual: bool,
}

// ---------------------------------------------------------------------------
// Executors

/// Carries out whip actions. Implementations must be cheap to call from a background thread.
pub trait WhipExecutor {
    /// Session evidence from the same snapshot used to decide an action; fresh process and
    /// screen checks still decide whether to send, and replaced terminals cannot inherit it.
    fn set_identity_evidence(&mut self, _terminals: &[crate::orca::Terminal]) {}

    fn send_bus(&self, msg: &OutgoingMessage) -> anyhow::Result<()>;
    fn send_terminal(&self, handle: &str, text: &str) -> anyhow::Result<()>;
    /// Revalidate before automated event input; a poll snapshot may precede an agent exit.
    fn forward_events(&self, handle: &str, text: &str) -> anyhow::Result<()> {
        self.send_terminal(handle, text)
    }
    /// Implementations recheck that the last turn still ends in a connection error.
    fn resume_network(&self, handle: &str) -> anyhow::Result<()> {
        self.send_terminal(handle, "continue")
    }
    fn notify(&self, title: &str, body: &str);
}

/// Sends through the `orca` CLI; notifications go to the [`Notifier`] when one is attached.
#[derive(Debug)]
pub struct OrcaExecutor {
    client: OrcaClient,
    notifier: Option<Arc<Notifier>>,
    identity_evidence: Vec<crate::orca::Terminal>,
}

/// A client that runs `orca` without the launching terminal's identity. Bus nudges carry an
/// explicit `--from` ([`WHIP_SENDER`]) anyway; this keeps any other call from borrowing it.
impl Default for OrcaExecutor {
    fn default() -> Self {
        Self::new(OrcaClient::new().without_sender_identity())
    }
}

impl OrcaExecutor {
    pub fn new(client: OrcaClient) -> Self {
        Self {
            client,
            notifier: None,
            identity_evidence: Vec::new(),
        }
    }

    fn send_verified_terminal(&self, handle: &str, text: &str) -> anyhow::Result<()> {
        let input = TerminalInput {
            text: Some(text.to_string()),
            enter: true,
            interrupt: false,
        };
        let sent = self.client.terminal_send(handle, &input)?;
        anyhow::ensure!(
            sent.accepted != Some(false),
            "terminal {handle} refused input: {}",
            sent.refused_reason.as_deref().unwrap_or("not writable")
        );
        Ok(())
    }

    fn send_checked(&self, handle: &str, text: &str, network: bool) -> anyhow::Result<()> {
        let terminals = self.client.terminal_list()?;
        let mut terminal = terminals
            .terminals
            .iter()
            .find(|t| t.handle == handle)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("terminal {handle} is gone"))?;
        if let Some(observed) = self.identity_evidence.iter().find(|t| t.handle == handle) {
            terminal.copy_session_identity(observed);
        }
        let evidence = self
            .client
            .agent_processes(std::slice::from_ref(&terminal))?;
        terminal.agent_process = evidence.get(handle).cloned().unwrap_or_default();
        let screen = self.client.terminal_read_screen(handle)?;
        anyhow::ensure!(
            super::session::accepts_nudge(&terminal, &screen),
            "terminal {handle} has no live, empty agent composer; input refused"
        );
        if network {
            anyhow::ensure!(
                self.identity_evidence.iter().any(|observed| {
                    super::session::accepts_network_resume(observed, &terminal, &screen)
                }),
                "terminal changed or no longer has a stopped connection-error turn; recovery input refused"
            );
        }
        self.send_verified_terminal(handle, text)
    }

    /// Posts notifications through `notifier` instead of only logging them.
    pub fn with_notifier(mut self, notifier: Arc<Notifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }
}

fn validate_forward_input(
    terminal: &mut crate::orca::Terminal,
    screen: &crate::orca::TerminalRead,
) -> anyhow::Result<()> {
    terminal.preview = Some(screen.tail.join("\n"));
    anyhow::ensure!(
        screen.status == Some(crate::orca::TerminalStatus::Running)
            && screen.source == Some(crate::orca::ReadSource::Screen)
            && crate::detect::claude_session_live(terminal),
        "live Claude input could not be verified; events remain queued"
    );
    anyhow::ensure!(
        crate::detect::detect_prompt(&screen.tail, Some(&crate::orca::AgentIdentity::Claude))
            .is_none()
            && crate::detect::composer_state(
                &screen.tail,
                Some(&crate::orca::AgentIdentity::Claude)
            ) == crate::detect::ComposerState::Empty,
        "Claude is alive but its composer is busy or holds input; events remain queued"
    );
    Ok(())
}

impl WhipExecutor for OrcaExecutor {
    fn set_identity_evidence(&mut self, terminals: &[crate::orca::Terminal]) {
        self.identity_evidence = terminals.to_vec();
    }

    fn forward_events(&self, handle: &str, text: &str) -> anyhow::Result<()> {
        let terminals = self.client.terminal_list()?.terminals;
        let mut terminal = terminals
            .iter()
            .find(|t| t.handle == handle)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("coordinator terminal disappeared"))?;
        if let Some(observed) = self.identity_evidence.iter().find(|t| t.handle == handle) {
            terminal.copy_session_identity(observed);
        }
        let evidence = self
            .client
            .agent_processes(std::slice::from_ref(&terminal))?;
        terminal.agent_process = evidence.get(handle).cloned().unwrap_or_default();
        let screen = self.client.terminal_read_screen(handle)?;
        validate_forward_input(&mut terminal, &screen)?;
        self.send_verified_terminal(handle, text)
    }

    fn send_bus(&self, msg: &OutgoingMessage) -> anyhow::Result<()> {
        self.client.orchestration_send(msg)?;
        Ok(())
    }

    fn send_terminal(&self, handle: &str, text: &str) -> anyhow::Result<()> {
        self.send_checked(handle, text, false)
    }

    fn resume_network(&self, handle: &str) -> anyhow::Result<()> {
        self.send_checked(handle, "continue", true)
    }

    fn notify(&self, title: &str, body: &str) {
        log::warn!("whip notification: {title}: {body}");
        if let Some(notifier) = &self.notifier {
            notifier.notify(whip_request(title, body));
        }
    }
}

/// Sends nothing; records what it was asked to do. For dry runs and tests.
#[derive(Debug, Default)]
pub struct DryRunExecutor {
    calls: Mutex<Vec<String>>,
}

impl DryRunExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every call so far, as `bus <to>: <subject>`, `terminal <handle>: <text>` or
    /// `notify <title>: <body>`.
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }

    fn record(&self, call: String) {
        log::info!("whip dry-run: {call}");
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(call);
        }
    }
}

impl WhipExecutor for DryRunExecutor {
    fn send_bus(&self, msg: &OutgoingMessage) -> anyhow::Result<()> {
        let to = msg.to.as_deref().unwrap_or("-");
        self.record(format!("bus {to}: {}", msg.subject));
        Ok(())
    }

    fn send_terminal(&self, handle: &str, text: &str) -> anyhow::Result<()> {
        self.record(format!("terminal {handle}: {text}"));
        Ok(())
    }

    fn notify(&self, title: &str, body: &str) {
        self.record(format!("notify {title}: {body}"));
    }
}

/// The bus message for a nudge sent via [`NudgeVia::Bus`], from [`WHIP_SENDER`]. The whole text
/// goes in the subject, which is what agents see first; a single worker task also goes in
/// `--task-id`.
pub fn nudge_message(
    to: &str,
    run_id: Option<&str>,
    targets: &[StallTarget],
    text: &str,
) -> OutgoingMessage {
    let task_id = match targets {
        [StallTarget::Worker { task_id, .. }] => Some(task_id.clone()),
        _ => None,
    };
    OutgoingMessage {
        subject: text.to_string(),
        to: Some(to.to_string()),
        run: run_id.map(str::to_string),
        from: Some(WHIP_SENDER.to_string()),
        task_id,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn t(id: &str, title: Option<&str>) -> TaskRef {
        TaskRef {
            id: id.into(),
            title: title.map(str::to_string),
        }
    }

    #[test]
    fn executor_reads_a_fresh_session_before_any_terminal_send() {
        use serde_json::json;
        use std::os::unix::fs::PermissionsExt;
        for (agent, tail, read_ok, expected) in [
            ("claude", vec!["❯", "? for shortcuts"], true, true),
            ("codex", vec!["›", "80% context left"], true, true),
            (
                "claude",
                vec!["❯", "? for shortcuts", "~/repo %"],
                true,
                false,
            ),
            (
                "codex",
                vec!["›", "80% context left", "~/repo %"],
                true,
                false,
            ),
            ("codex", vec!["›", "80% context left"], false, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let exe = dir.path().join("orca");
            let list = json!({"ok":true,"result":{"terminals":[{
                "handle":"fake", "agentIdentity":agent, "title":"✳ agent",
                "connected":true,"writable":true,"preview":"stale preview"
            }]}});
            let read = if read_ok {
                json!({"ok":true,"result":{"terminal":{
                    "handle":"fake","status":"running","source":"screen","tail":tail
                }}})
            } else {
                json!({"ok":false,"error":{"code":"terminal_handle_stale","message":"gone"}})
            };
            // Only this temporary executable is invoked. Its send command merely logs a word.
            std::fs::write(
                &exe,
                format!(
                    r#"#!/bin/sh
printf '%s\n' "$2" >> "$(dirname "$0")/calls"
case "$1 $2" in
  'terminal list') printf '%s\n' '{list}' ;;
  'diagnostics memory') printf '%s\n' '{{"ok":true,"result":{{"worktrees":[]}}}}' ;;
  'terminal read') printf '%s\n' '{read}' ;;
  'terminal send') printf '%s\n' '{{"ok":true,"result":{{"send":{{"accepted":true}}}}}}' ;;
  *) exit 1 ;;
esac
"#
                ),
            )
            .unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            let executor = OrcaExecutor::new(OrcaClient::with_binary(&exe));
            let result = executor.send_terminal("fake", "Stronghold: continue");
            assert_eq!(result.is_ok(), expected, "{agent}: {result:?}");
            let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
            assert_eq!(
                calls,
                if expected {
                    "list\nmemory\nread\nsend\n"
                } else {
                    "list\nmemory\nread\n"
                }
            );
        }
    }

    #[test]
    fn forward_guard_rechecks_live_process_screen_and_composer() {
        use crate::orca::{AgentIdentity, Terminal, TerminalRead, processes::AgentProcess};
        let mut terminal = Terminal {
            connected: true,
            writable: true,
            orphaned: true,
            agent_process: AgentProcess::Running {
                agent: AgentIdentity::Claude,
                foreground: true,
            },
            ..Default::default()
        };
        let mut screen: TerminalRead = serde_json::from_value(serde_json::json!({
            "status": "running", "source": "screen", "tail": ["✔ Update installed · /restart to apply", "❯", "⏵⏵ auto mode on"]
        })).unwrap();
        assert!(validate_forward_input(&mut terminal, &screen).is_ok());
        for tail in [
            vec!["~/repo %"],
            vec!["❯ unfinished user draft"],
            vec!["❯", "Do you want to proceed?", "❯ 1. Yes", "  2. No"],
            vec!["✢ Brewing…", "❯"],
        ] {
            screen.tail = tail.into_iter().map(str::to_owned).collect();
            assert!(validate_forward_input(&mut terminal, &screen).is_err());
        }
        screen.tail = vec!["❯".into(), "⏵⏵ auto mode on".into()];
        terminal.agent_process = AgentProcess::Absent;
        assert!(
            validate_forward_input(&mut terminal, &screen).is_err(),
            "stale screen cannot revive exited Claude"
        );
        terminal.agent_process = AgentProcess::Running {
            agent: AgentIdentity::Claude,
            foreground: true,
        };
        screen.source = Some(crate::orca::ReadSource::ScreenUnavailable);
        assert!(validate_forward_input(&mut terminal, &screen).is_err());
    }

    #[test]
    fn worker_text_single_task() {
        assert_eq!(
            worker_nudge_text(&[t("t1", Some("Fix login"))], 17 * MIN),
            "Stronghold: no progress on task t1 (Fix login) for 17m. Send a heartbeat with your \
             current phase and a one-line status, then continue — or worker_done / ask / \
             escalation if that's the truth."
        );
    }

    #[test]
    fn worker_text_folds_tasks() {
        let text = worker_nudge_text(&[t("t1", None), t("t2", Some("Docs"))], 65 * MIN);
        assert!(text.starts_with("Stronghold: no progress on tasks t1, t2 (Docs) for 1h05m."));
        assert!(text.contains("heartbeat for each"));
    }

    #[test]
    fn coordinator_texts() {
        let idle = coordinator_idle_text("run_1", &["t2".into()], &["t1".into()], 20 * MIN);
        assert_eq!(
            idle,
            "Stronghold: run run_1 has had no coordinator activity for 20m (ready task(s) not \
             started: t2; finished task(s) with no follow-up: t1). Dispatch or task-update them, \
             or send a `holding: <reason>` status if you're waiting on purpose."
        );
        let ask = unanswered_ask_text("run_1", "msg_9", 30 * MIN);
        assert!(ask.starts_with("Stronghold: question msg_9 in run run_1"));
        assert!(ask.contains("worker is blocked on it"));
        let quiet = quiet_run_text("run_1", 16 * MIN);
        assert!(quiet.starts_with("Stronghold: run run_1 has been quiet for 16m."));
    }

    #[test]
    fn durations() {
        assert_eq!(fmt_duration(-5), "0s");
        assert_eq!(fmt_duration(45_000), "45s");
        assert_eq!(fmt_duration(23 * MIN), "23m");
        assert_eq!(fmt_duration(125 * MIN), "2h05m");
    }

    #[test]
    fn nudge_message_fields() {
        let worker = StallTarget::Worker {
            handle: "term_w".into(),
            task_id: "t1".into(),
            run_id: "run_1".into(),
        };
        let msg = nudge_message(
            "dispatch:ctx_1",
            None,
            std::slice::from_ref(&worker),
            "Stronghold: hi",
        );
        assert_eq!(msg.to.as_deref(), Some("dispatch:ctx_1"));
        assert_eq!(msg.task_id.as_deref(), Some("t1"));
        assert_eq!(msg.subject, "Stronghold: hi");
        assert_eq!(msg.from.as_deref(), Some("stronghold-whip"));
        assert!(
            crate::orca::commands::orchestration_send_args(&msg)
                .contains(&"--from=stronghold-whip".to_string())
        );
        let two = nudge_message("term_w", Some("run_1"), &[worker.clone(), worker], "x");
        assert_eq!(two.task_id, None);
        assert_eq!(two.run.as_deref(), Some("run_1"));
    }

    #[test]
    fn dry_run_executor_records() {
        let exec = DryRunExecutor::new();
        exec.send_terminal("term_1", "hello").unwrap();
        exec.notify("title", "body");
        assert_eq!(
            exec.calls(),
            vec!["terminal term_1: hello", "notify title: body"]
        );
    }
}
