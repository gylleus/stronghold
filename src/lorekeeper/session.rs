//! Restricted launches and recovery of the current Lorekeeper.

use super::{Mode, Settings};
use crate::spawn::exec::{OrcaBackend, SpawnBackend, run_plan_observed};
use crate::spawn::{Agent, Catalog, SpawnPlan, SpawnRequest, shell_quote};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

pub const HOME: &str = "lorekeeper-home";
pub const RUN_ENV: &str = "STRONGHOLD_LOREKEEPER_RUN";
/// Room for every `lorekeeper_index` row in one call, above the clients' default output caps.
const OUTPUT_TOKENS: u32 = 50_000;
const READ_TOOLS: &[&str] = &[
    "search_notes",
    "read_note",
    "list_directory",
    "build_context",
];
const WRITE_TOOLS: &[&str] = &["edit_note", "write_note", "delete_note"];

#[derive(Debug, Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub agents: PathBuf,
    pub ledger: PathBuf,
    pub endpoint: String,
    pub home: PathBuf,
}

impl Paths {
    pub fn from_env() -> Result<Self> {
        let home = super::home()?;
        let agents = crate::paths::agents_dir().context("Agents directory is unavailable")?;
        let ledger = crate::ledger::default_dir().context("Ledger directory is unavailable")?;
        let endpoint = std::env::var("STRONGHOLD_LEDGER_MCP_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8643/mcp".into());
        if agents != home.join("Documents/agents") || ledger != agents.join("ledger") {
            ensure!(
                agents != home.join("Documents/agents")
                    && std::env::var_os("STRONGHOLD_AGENTS_DIR").is_some(),
                "An overridden Ledger requires a separate STRONGHOLD_AGENTS_DIR for snapshots"
            );
            ensure!(
                std::env::var_os("STRONGHOLD_LEDGER_MCP_URL").is_some(),
                "An overridden Ledger requires STRONGHOLD_LEDGER_MCP_URL for its matching server"
            );
        }
        let url = url::Url::parse(&endpoint)?;
        ensure!(
            matches!(url.scheme(), "http" | "https"),
            "Ledger MCP endpoint must use HTTP"
        );
        Ok(Self {
            data: crate::claude::hook::data_dir(),
            agents,
            ledger,
            endpoint,
            home,
        })
    }

    pub fn root(&self) -> PathBuf {
        self.data.join("lorekeeper")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub run_id: String,
    pub handle: Option<String>,
    pub mode: Mode,
    pub snapshot: PathBuf,
    pub started_ms: i64,
}

pub fn load(root: &Path) -> Result<Option<Saved>> {
    match std::fs::read(root.join("session.json")) {
        Ok(bytes) => {
            let saved: Saved = serde_json::from_slice(&bytes)?;
            ensure!(
                !saved.run_id.is_empty() && saved.run_id.bytes().all(|b| b.is_ascii_digit()),
                "Invalid Lorekeeper identity"
            );
            Ok(Some(saved))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Serializes drain steps and launches across processes.
pub(super) fn lock(root: &Path) -> Result<File> {
    super::lock_file(root, "launch.lock")
}

pub fn authenticate(root: &Path, run: Option<&str>, terminal: Option<&str>) -> Result<Saved> {
    let saved = load(root)?.context("No Lorekeeper run is active")?;
    ensure!(
        run == Some(saved.run_id.as_str()),
        "This tool is only available to the Lorekeeper run"
    );
    let terminal = terminal
        .filter(|t| !t.is_empty())
        .context("Missing caller terminal")?;
    ensure!(
        saved.handle.as_deref().is_none_or(|h| h == terminal),
        "Caller is not the Lorekeeper terminal"
    );
    Ok(saved)
}

fn allowed_tools(mode: Mode) -> Vec<String> {
    let mut allowed = [
        "Read",
        "Grep",
        "Glob",
        "mcp__stronghold__lorekeeper_report",
        "mcp__stronghold__lorekeeper_lookup",
        "mcp__stronghold__lorekeeper_index",
        "mcp__stronghold__finish_session",
    ]
    .map(str::to_owned)
    .to_vec();
    allowed.extend(READ_TOOLS.iter().map(|n| format!("mcp__ledger__{n}")));
    if mode == Mode::Live {
        allowed.extend(WRITE_TOOLS.iter().map(|n| format!("mcp__ledger__{n}")));
        allowed.push("mcp__stronghold__lorekeeper_archive".into());
    }
    allowed
}

pub fn command(
    paths: &Paths,
    saved: &Saved,
    model: &str,
    prompt: &str,
    executable: &Path,
    ledger_tools: &[String],
) -> String {
    let allowed = allowed_tools(saved.mode);
    let mut denied = ["Bash", "Monitor", "Write", "Edit", "NotebookEdit"]
        .map(str::to_owned)
        .to_vec();
    denied.extend(
        crate::mcp::server::tool_definitions()
            .iter()
            .map(|t| format!("mcp__stronghold__{}", t["name"].as_str().unwrap()))
            .filter(|n| !allowed.contains(n)),
    );
    denied.extend(
        ledger_tools
            .iter()
            .map(|n| format!("mcp__ledger__{n}"))
            .filter(|n| !allowed.contains(n)),
    );
    let env = serde_json::json!({
        "STRONGHOLD_DATA_DIR": paths.data,
        "STRONGHOLD_AGENTS_DIR": paths.agents,
        "STRONGHOLD_LEDGER_DIR": paths.ledger,
        "STRONGHOLD_LEDGER_MCP_URL": paths.endpoint,
        (RUN_ENV): saved.run_id,
    });
    let mcp = serde_json::json!({"mcpServers": {
        "stronghold": {"command": executable, "args": ["mcp"], "env": env},
        "ledger": {"type":"http", "url": paths.endpoint},
    }});
    let mut args = vec![
        "env".to_owned(),
        format!("MAX_MCP_OUTPUT_TOKENS={OUTPUT_TOKENS}"),
    ];
    for (key, value) in env.as_object().unwrap() {
        args.push(shell_quote(&format!("{key}={}", value.as_str().unwrap())));
    }
    args.extend(["claude".into(), "--model".into(), shell_quote(model)]);
    // Removing Bash also removes inherited user allowances for shell writes.
    args.extend(
        [
            "--setting-sources",
            "user",
            "--permission-mode",
            "dontAsk",
            "--tools",
            "Read,Grep,Glob",
            "--strict-mcp-config",
            "--mcp-config",
        ]
        .map(str::to_owned),
    );
    args.push(shell_quote(&mcp.to_string()));
    args.extend([
        "--append-system-prompt-file".into(),
        shell_quote(
            &paths
                .data
                .join("lorekeeper-system-prompt.md")
                .to_string_lossy(),
        ),
    ]);
    for path in [paths.home.join("repo"), paths.home.join("orca/workspaces")] {
        args.extend(["--add-dir".into(), shell_quote(&path.to_string_lossy())]);
    }
    args.push("--allowedTools".into());
    args.extend(allowed);
    args.push("--disallowedTools".into());
    args.extend(denied);
    args.extend(["--".into(), shell_quote(prompt)]);
    args.join(" ")
}

fn plan(
    catalog: &Catalog,
    paths: &Paths,
    saved: &Saved,
    settings: &Settings,
    prompt: String,
    ledger_tools: &[String],
) -> Result<SpawnPlan> {
    let agent =
        Agent::parse(&settings.agent).context("Choose claude or codex for the Lorekeeper")?;
    let target = crate::spawn::restricted::home(catalog, HOME)?;
    let mut plan = crate::spawn::build_plan(&SpawnRequest {
        target,
        agent,
        model: Some(settings.model.clone()),
        effort: if agent == Agent::Codex {
            settings.effort.clone()
        } else {
            None
        },
        prompt,
        label: Some("Lorekeeper".into()),
        linear_issue: None,
        resume: None,
    })
    .map_err(|e| anyhow::anyhow!(e.0))?;
    let executable = std::env::current_exe()?;
    let command = match agent {
        Agent::Claude => command(
            paths,
            saved,
            &settings.model,
            &plan.request.prompt,
            &executable,
            ledger_tools,
        ),
        Agent::Codex => codex_launch(
            paths,
            saved,
            &settings.model,
            settings.effort.as_deref(),
            &plan.request.prompt,
            &executable,
        )
        .command(&executable)?,
    };
    crate::spawn::restricted::install(&mut plan, &command)?;
    Ok(plan)
}

pub fn codex_launch(
    paths: &Paths,
    saved: &Saved,
    model: &str,
    effort: Option<&str>,
    prompt: &str,
    executable: &Path,
) -> crate::spawn::restricted_codex::Launch {
    use crate::spawn::restricted_codex::{Launch, ledger, stronghold};
    let allowed = allowed_tools(saved.mode);
    let server_tools = |prefix: &str| -> Vec<&str> {
        allowed
            .iter()
            .filter_map(|t| t.strip_prefix(prefix))
            .collect()
    };
    Launch {
        data: paths.data.clone(),
        model: model.into(),
        effort: effort.map(str::to_owned),
        prompt: prompt.into(),
        system_prompt: paths.data.join("lorekeeper-system-prompt.md"),
        read_dir: None,
        tool_output_tokens: Some(OUTPUT_TOKENS),
        servers: serde_json::json!({
            "stronghold": stronghold(executable, serde_json::json!({
                "STRONGHOLD_DATA_DIR": paths.data,
                "STRONGHOLD_AGENTS_DIR": paths.agents,
                "STRONGHOLD_LEDGER_DIR": paths.ledger,
                "STRONGHOLD_LEDGER_MCP_URL": paths.endpoint,
                (RUN_ENV): saved.run_id,
            }), &server_tools("mcp__stronghold__")),
            "ledger": ledger(&paths.endpoint, &server_tools("mcp__ledger__")),
        }),
    }
}

fn terminals(backend: &mut OrcaBackend) -> Result<Vec<crate::orca::Terminal>> {
    let list: crate::orca::TerminalList = serde_json::from_value(backend.orca(
        &crate::orca::commands::terminal_list_args(),
        Duration::from_secs(30),
    )?)?;
    ensure!(!list.truncated, "Orca's terminal list is incomplete");
    Ok(list.terminals)
}

/// Whether `saved`'s session still shows among `terminals`, including before it registers.
fn live(saved: &Saved, terminals: &[crate::orca::Terminal]) -> bool {
    terminals
        .iter()
        .any(|t| in_home(t) || Some(&t.handle) == saved.handle.as_ref())
}

/// Removes an ended session's record, noting a missing report. False when a launch holds the
/// lock or a newer run replaced the record.
fn retire(root: &Path, saved: &Saved) -> Result<bool> {
    let guard = lock(root)?;
    if guard.try_lock().is_err() || load(root)?.as_ref().map(|s| &s.run_id) != Some(&saved.run_id) {
        return Ok(false);
    }
    let report = root.join("reports").join(format!("{}.json", saved.run_id));
    if !report.exists() {
        crate::schedule::Run {
            at_ms: crate::control::server::now_ms(),
            summary: "Lorekeeper ended without a report".into(),
        }
        .append(&root.join("runs.jsonl"))?;
    }
    std::fs::remove_file(root.join("session.json"))?;
    Ok(true)
}

/// The app's liveness check for a process without the app: true while the recorded session
/// still runs; once Orca no longer lists it, its record is retired.
pub(super) fn settle(paths: &Paths) -> Result<bool> {
    let root = paths.root();
    let Some(saved) = load(&root)? else {
        return Ok(false);
    };
    if live(&saved, &terminals(&mut OrcaBackend::default())?) {
        return Ok(true);
    }
    Ok(!retire(&root, &saved)?)
}

fn in_home(t: &crate::orca::Terminal) -> bool {
    let preview = t.preview.as_deref().unwrap_or_default().to_lowercase();
    t.worktree_path
        .as_ref()
        .is_some_and(|p| Path::new(p).file_name().is_some_and(|n| n == HOME))
        && (t.agent_identity.is_some()
            || preview.contains("claude")
            || preview.contains("codex")
            || preview.contains('❯')
            || preview.contains('›'))
}

pub(super) fn validate(settings: &Settings) -> Result<()> {
    let agent =
        Agent::parse(&settings.agent).context("Choose claude or codex for the Lorekeeper")?;
    ensure!(
        agent != Agent::Claude || !settings.model.trim().is_empty(),
        "Choose a Lorekeeper model"
    );
    Ok(())
}

pub(super) fn new_run_id() -> Result<String> {
    Ok(format!(
        "{:020}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ))
}

/// Launches the drain's latest session. The caller holds [`lock`] and saved the drain.
pub(super) fn launch(paths: &Paths, drain: &super::drain::Drain) -> Result<Saved> {
    let settings = &drain.settings;
    let root = paths.root();
    let old = load(&root)?;
    let mut backend = OrcaBackend::default();
    let terminals = terminals(&mut backend)?;
    ensure!(
        !terminals
            .iter()
            .any(|t| in_home(t) || old.as_ref().and_then(|s| s.handle.as_ref()) == Some(&t.handle)),
        "A Lorekeeper terminal is already live; close it before starting another"
    );
    let now = crate::control::server::now_ms();
    crate::schedule::Run {
        at_ms: now,
        summary: "Lorekeeper launch attempted".into(),
    }
    .append(&root.join("runs.jsonl"))?;
    let playbook = crate::playbook::Playbook::locate()?;
    let prompt = crate::playbook::lorekeeper_system_prompt(&playbook)?;
    let tools = crate::ledger::search::tool_names(&paths.endpoint)?;
    for name in allowed_tools(settings.mode)
        .iter()
        .filter_map(|t| t.strip_prefix("mcp__ledger__"))
    {
        ensure!(
            tools.iter().any(|n| n == name),
            "Ledger is missing required tool {name}"
        );
    }
    std::fs::write(paths.data.join("lorekeeper-system-prompt.md"), prompt)?;
    let mut saved = Saved {
        run_id: drain
            .run_id
            .clone()
            .context("Drain session has no run id")?,
        handle: None,
        mode: settings.mode,
        snapshot: drain.snapshot.clone().unwrap_or_default(),
        started_ms: now,
    };
    let dry_run = settings.mode == Mode::DryRun;
    let plan = plan(
        &backend.catalog().map_err(anyhow::Error::msg)?,
        paths,
        &saved,
        settings,
        crate::playbook::lorekeeper_launch_prompt(
            dry_run,
            &drain.current,
            drain.sessions,
            &drain.cores,
        ),
        &tools,
    )?;
    super::write_json(&root.join("session.json"), &saved)?;
    let result = run_plan_observed(&plan, &mut backend, &mut |_| {}, &mut |context| {
        if let Some(handle) = &context.handle
            && saved.handle.as_ref() != Some(handle)
        {
            saved.handle = Some(handle.clone());
            super::write_json(&root.join("session.json"), &saved).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    if result.is_err() && saved.handle.is_none() {
        std::fs::remove_file(root.join("session.json"))?;
    }
    result.map_err(|e| anyhow::anyhow!(e.to_string()))?;
    Ok(saved)
}

pub struct Session {
    pub saved: Option<Saved>,
    pub error: Option<String>,
    root: PathBuf,
    receiver: Option<mpsc::Receiver<Result<Option<Saved>, String>>>,
}

impl Session {
    pub fn new(data: &Path) -> Self {
        let root = data.join("lorekeeper");
        let result = load(&root);
        Self {
            saved: result.as_ref().ok().cloned().flatten(),
            error: result.err().map(|e| e.to_string()),
            root,
            receiver: None,
        }
    }
    pub fn busy(&self) -> bool {
        self.receiver.is_some() || self.saved.is_some()
    }
    pub fn handle(&self) -> Option<&str> {
        self.saved.as_ref()?.handle.as_deref()
    }
    /// Launch registration can lag the first terminal poll; launch excludes another agent at home.
    pub fn observed_handle<'a>(
        &'a self,
        terminals: &'a [crate::orca::Terminal],
    ) -> Option<&'a str> {
        let saved = self.saved.as_ref()?;
        saved.handle.as_deref().or_else(|| {
            terminals
                .iter()
                .find(|t| in_home(t))
                .map(|t| t.handle.as_str())
        })
    }

    /// Runs a drain step (start or resume) off the UI thread; it launches at most one session.
    pub fn start(
        &mut self,
        wake: crate::actions::Wake,
        step: impl FnOnce(&Paths) -> Result<Option<Saved>> + Send + 'static,
    ) -> Result<()> {
        ensure!(!self.busy(), "Lorekeeper is already tending the Ledger");
        let (tx, rx) = mpsc::channel();
        let log = self.root.join("runs.jsonl");
        std::thread::Builder::new()
            .name("lorekeeper-start".into())
            .spawn(move || {
                let result = Paths::from_env()
                    .and_then(|p| step(&p))
                    .map_err(|e| format!("{e:#}"));
                if let Err(error) = &result {
                    let run = crate::schedule::Run {
                        at_ms: crate::control::server::now_ms(),
                        summary: format!("Lorekeeper failed: {error}"),
                    };
                    if let Err(e) = run.append(&log) {
                        log::warn!("Cannot save Lorekeeper failure: {e}");
                    }
                }
                let _ = tx.send(result);
                wake();
            })?;
        self.receiver = Some(rx);
        self.error = None;
        Ok(())
    }
    pub fn poll(&mut self) {
        if let Some(result) = self.receiver.as_ref().map(|r| r.try_recv()) {
            match result {
                Ok(result) => {
                    self.receiver = None;
                    match result {
                        Ok(saved) => self.saved = saved,
                        Err(e) => self.error = Some(e),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.receiver = None;
                    self.error = Some("Lorekeeper launcher disconnected".into());
                }
                _ => {}
            }
        }
    }
    pub fn reload(&mut self) {
        match load(&self.root) {
            Ok(saved) => self.saved = saved,
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    pub fn reconcile(&mut self, data: &crate::clan::ClanData) {
        let Some(saved) = self.saved.clone() else {
            return;
        };
        if self.receiver.is_some()
            || data
                .terminals_polled_at_ms
                .is_none_or(|at| at <= saved.started_ms)
            || data.errors.iter().any(|e| e.starts_with("terminal list"))
            || live(&saved, &data.terminals)
        {
            return;
        }
        match retire(&self.root, &saved) {
            Ok(true) => self.saved = None,
            Ok(false) => {}
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_launch_refuses_another_run_before_registration() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = Session::new(dir.path());
        let (_tx, rx) = mpsc::channel();
        session.receiver = Some(rx);
        assert!(session.saved.is_none());
        assert!(session.busy());
        let error = session
            .start(Box::new(|| {}), |_| panic!("refused"))
            .unwrap_err();
        assert!(error.to_string().contains("already tending"));
        assert!(session.busy());
    }

    #[test]
    fn codex_tools_follow_mode_and_keep_caller_identity() {
        let paths = Paths {
            data: "/scratch data".into(),
            agents: "/scratch/agents".into(),
            ledger: "/scratch/ledger".into(),
            endpoint: "http://127.0.0.1:8643/mcp".into(),
            home: "/home".into(),
        };
        for mode in [Mode::DryRun, Mode::Live] {
            let launch = codex_launch(
                &paths,
                &Saved { mode, ..saved() },
                "",
                None,
                "Maintain two notes",
                Path::new("/bin/stronghold"),
            );
            assert_eq!(launch.servers.as_object().unwrap().len(), 2);
            let mut tools = vec![
                "lorekeeper_report",
                "lorekeeper_lookup",
                "lorekeeper_index",
                "finish_session",
            ];
            if mode == Mode::Live {
                tools.push("lorekeeper_archive");
            }
            assert_eq!(
                launch.servers["stronghold"]["enabled_tools"],
                serde_json::json!(tools)
            );
            assert_eq!(launch.tool_output_tokens, Some(OUTPUT_TOKENS));
            let tools = launch.servers["ledger"]["enabled_tools"]
                .as_array()
                .unwrap();
            for tool in READ_TOOLS {
                assert!(tools.contains(&serde_json::json!(tool)));
            }
            for tool in WRITE_TOOLS {
                assert_eq!(tools.contains(&serde_json::json!(tool)), mode == Mode::Live);
            }
            assert_eq!(launch.servers["stronghold"]["env"][RUN_ENV], saved().run_id);
            assert_eq!(
                launch.servers["stronghold"]["env_vars"],
                serde_json::json!([
                    "ORCA_TERMINAL_HANDLE",
                    "ORCA_PANE_KEY",
                    "ORCA_TAB_ID",
                    "ORCA_TASK_ID",
                    "ORCA_DISPATCH_ID"
                ])
            );
            let args = launch
                .args(Path::new("/worktree"), "System prompt", "maintenance-test")
                .unwrap();
            assert!(args.windows(2).any(|a| a == ["--sandbox", "read-only"]));
            assert!(!args.iter().any(|a| a.contains("bypass") || a == "-m"));
            assert!(args.windows(2).any(|a| a == ["-a", "never"]));
            assert!(
                args.windows(2)
                    .any(|a| a == ["-c", &format!("tool_output_token_limit={OUTPUT_TOKENS}")])
            );
        }
    }

    fn saved() -> Saved {
        Saved {
            run_id: "00000000000000000001".into(),
            handle: None,
            mode: Mode::DryRun,
            snapshot: "/archive/snapshot".into(),
            started_ms: 1,
        }
    }

    #[test]
    fn tool_policy_cannot_inherit_shell_or_ledger_writes_in_dry_run() {
        let paths = Paths {
            data: "/scratch data".into(),
            agents: "/scratch/agents".into(),
            ledger: "/scratch/ledger".into(),
            endpoint: "http://localhost:1234/mcp".into(),
            home: "/home/user".into(),
        };
        let ledger_tools = READ_TOOLS
            .iter()
            .chain(WRITE_TOOLS)
            .chain(["delete_project", "create_memory_project"].iter())
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        for mode in [Mode::DryRun, Mode::Live] {
            let s = Saved { mode, ..saved() };
            let cmd = command(
                &paths,
                &s,
                "sonnet",
                "test prompt",
                Path::new("/app/stronghold"),
                &ledger_tools,
            );
            let allowed = cmd
                .split(" --allowedTools ")
                .nth(1)
                .unwrap()
                .split(" --disallowedTools ")
                .next()
                .unwrap();
            let denied = cmd
                .split(" --disallowedTools ")
                .nth(1)
                .unwrap()
                .split(" -- ")
                .next()
                .unwrap();
            assert!(!allowed.contains("Bash"));
            for tool in ["Bash", "Write", "Edit", "NotebookEdit"] {
                assert!(denied.split_whitespace().any(|s| s == tool));
            }
            for tool in &ledger_tools {
                let name = format!("mcp__ledger__{tool}");
                let read = READ_TOOLS.contains(&tool.as_str());
                let write = WRITE_TOOLS.contains(&tool.as_str()) && mode == Mode::Live;
                assert_eq!(allowed.split_whitespace().any(|s| s == name), read || write);
                assert_eq!(
                    denied.split_whitespace().any(|s| s == name),
                    !(read || write)
                );
            }
            let archive = "mcp__stronghold__lorekeeper_archive";
            assert_eq!(
                allowed.split_whitespace().any(|s| s == archive),
                mode == Mode::Live
            );
            assert_eq!(
                denied.split_whitespace().any(|s| s == archive),
                mode == Mode::DryRun
            );
            assert!(cmd.contains(RUN_ENV));
            assert!(cmd.starts_with(&format!("env MAX_MCP_OUTPUT_TOKENS={OUTPUT_TOKENS} ")));
            assert!(allowed.contains("mcp__stronghold__lorekeeper_index"));
            assert!(!cmd.contains("\"RUN_ENV\""));
            assert!(cmd.contains("--add-dir /home/user/repo"));
            assert!(cmd.contains("STRONGHOLD_DATA_DIR"));
        }
    }

    #[test]
    fn caller_and_run_identity_are_checked_before_tools_and_across_registration() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = saved();
        super::super::write_json(&dir.path().join("session.json"), &s).unwrap();
        assert!(authenticate(dir.path(), None, Some("terminal")).is_err());
        assert!(authenticate(dir.path(), Some(&s.run_id), None).is_err());
        authenticate(dir.path(), Some(&s.run_id), Some("terminal")).unwrap();
        s.handle = Some("terminal".into());
        super::super::write_json(&dir.path().join("session.json"), &s).unwrap();
        assert!(authenticate(dir.path(), Some(&s.run_id), Some("other")).is_err());
        authenticate(dir.path(), Some(&s.run_id), Some("terminal")).unwrap();
    }

    #[test]
    fn lorekeeper_is_observed_before_launch_registration_and_reload_catches_up() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = Session::new(dir.path());
        let mut terminals = vec![crate::orca::Terminal {
            handle: "new-agent".into(),
            worktree_path: Some(format!("/repo/{HOME}")),
            agent_identity: Some(crate::orca::AgentIdentity::Claude),
            ..Default::default()
        }];
        assert_eq!(session.observed_handle(&terminals), None, "no launch");
        let path = dir.path().join("lorekeeper/session.json");
        super::super::write_json(&path, &saved()).unwrap();
        session.reload();
        assert_eq!(session.handle(), None);
        assert_eq!(session.observed_handle(&terminals), Some("new-agent"));
        terminals[0].worktree_path = Some("/repo/other".into());
        assert_eq!(
            session.observed_handle(&terminals),
            None,
            "unrelated terminal"
        );
        let registered = Saved {
            handle: Some("registered".into()),
            ..saved()
        };
        super::super::write_json(&path, &registered).unwrap();
        session.reload();
        assert_eq!(session.observed_handle(&terminals), Some("registered"));
    }

    #[test]
    fn retire_clears_only_its_own_record_and_waits_for_a_launch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let s = Saved {
            handle: Some("terminal".into()),
            ..saved()
        };
        let home = crate::orca::Terminal {
            handle: "other".into(),
            worktree_path: Some(format!("/repo/{HOME}")),
            agent_identity: Some(crate::orca::AgentIdentity::Claude),
            ..Default::default()
        };
        assert!(live(&s, &[home]));
        let registered = crate::orca::Terminal {
            handle: "terminal".into(),
            ..Default::default()
        };
        assert!(live(&s, &[registered]));
        assert!(!live(&s, &[]));
        super::super::write_json(&root.join("session.json"), &s).unwrap();
        let guard = lock(root).unwrap();
        guard.lock().unwrap();
        assert!(!retire(root, &s).unwrap(), "launch in progress");
        guard.unlock().unwrap();
        let newer = Saved {
            run_id: "00000000000000000002".into(),
            ..s.clone()
        };
        assert!(!retire(root, &newer).unwrap(), "another run");
        assert!(retire(root, &s).unwrap());
        assert!(load(root).unwrap().is_none());
    }

    #[test]
    fn live_identity_clears_only_after_fresh_successful_poll() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("lorekeeper");
        let s = Saved {
            handle: Some("terminal".into()),
            ..saved()
        };
        super::super::write_json(&root.join("session.json"), &s).unwrap();
        let mut session = Session::new(dir.path());
        let mut data = crate::clan::ClanData {
            terminals_polled_at_ms: Some(1),
            ..Default::default()
        };
        session.reconcile(&data);
        assert!(session.busy());
        data.terminals_polled_at_ms = Some(2);
        data.errors.push("terminal list: unavailable".into());
        session.reconcile(&data);
        assert!(session.busy());
        data.errors.clear();
        let guard = lock(&root).unwrap();
        guard.lock().unwrap();
        session.reconcile(&data);
        assert!(session.busy());
        guard.unlock().unwrap();
        drop(guard);
        session.reconcile(&data);
        assert!(!session.busy(), "{:?}", session.error);
        assert_eq!(
            crate::schedule::Run::load_last(&root.join("runs.jsonl"))
                .unwrap()
                .summary,
            "Lorekeeper ended without a report"
        );
    }
}
