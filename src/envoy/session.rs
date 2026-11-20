//! The one persistent Envoy terminal and its restricted spawn plan.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use super::{BridgeStatus, EnvoyStatus, SessionState, settings::EnvoySettings};
use crate::clan::ClanData;
use crate::spawn::{Agent, Catalog, SpawnPlan, SpawnRequest, SpawnTarget, Step, shell_quote};

pub const HOME: &str = "envoy-home";
/// Orca's names for this repo: Orca names a repo after its folder, which is still `myrstack`.
const REPO_NAMES: [&str; 2] = ["stronghold", "myrstack"];
/// The playbook rendered for `--append-system-prompt-file`, in the app's data dir.
pub const SYSTEM_PROMPT_FILE: &str = "envoy-system-prompt.md";
/// The Ledger, the clan's shared knowledge store: a basic-memory server on this Mac.
const LEDGER_URL: &str = "http://127.0.0.1:8643/mcp";
/// The Ledger tools the Envoy gets: it looks things up and never writes.
const LEDGER_TOOLS: [&str; 2] = ["search_notes", "read_note"];

// Absolute globs also cover repositories outside the Envoy working directory.
pub(crate) const DENIED_READ_PATHS: &[&str] = &[
    "//**/.env*",
    "//**/.envrc*",
    "//**/.dev.vars*",
    "//**/tokens.json",
    "//**/*.pem",
    "//**/id_rsa*",
    "//**/id_ed25519*",
    "//**/.netrc",
    "//**/.npmrc",
    "//**/*.key",
    "//**/*.p12",
    "//**/*.pfx",
    "//**/credentials*.json",
    "//**/*service-account*.json",
    "//**/*.tfvars",
    "//**/*.tfstate*",
    "//**/kubeconfig*",
    "//**/.git-credentials",
    "//**/.pgpass",
    "//**/.mcp.json",
    "//**/.claude.json",
    "//**/.claude/settings*.json",
    "~/.ssh/**",
    "~/.aws/**",
    "~/.config/gcloud/**",
    "~/.config/gh/**",
    "~/.kube/**",
];

/// Whether a path matches a [`DENIED_READ_PATHS`] rule, for reads that bypass Claude's rules.
pub(crate) fn secret_path(path: &str) -> bool {
    let path = path.to_lowercase();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    DENIED_READ_PATHS.iter().any(|rule| {
        if let Some(tail) = rule.strip_prefix("//**/") {
            let tail: Vec<&str> = tail.split('/').collect();
            parts.len() >= tail.len()
                && parts[parts.len() - tail.len()..]
                    .iter()
                    .zip(&tail)
                    .all(|(part, pattern)| glob(pattern, part))
        } else {
            let dir = rule
                .trim_start_matches("~/")
                .trim_end_matches("/**")
                .split('/')
                .collect::<Vec<_>>();
            parts.windows(dir.len()).any(|w| w == dir.as_slice())
        }
    })
}

/// `*` matches any run of characters; nothing else is special.
fn glob(pattern: &str, name: &str) -> bool {
    let mut pieces = pattern.split('*');
    let first = pieces.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let pieces: Vec<&str> = pieces.collect();
    for (i, piece) in pieces.iter().enumerate() {
        if i == pieces.len() - 1 {
            return rest.ends_with(piece);
        }
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    rest.is_empty()
}

/// dontAsk denies calls; this list also hides the non-reader tools from the model.
pub(crate) const DENIED_LEDGER_TOOLS: &[&str] = &[
    "basic_memory_diagnostics",
    "delete_note",
    "read_content",
    "build_context",
    "recent_activity",
    "view_note",
    "write_note",
    "list_directory",
    "edit_note",
    "move_note",
    "list_workspaces",
    "list_memory_projects",
    "create_memory_project",
    "delete_project",
    "search",
    "fetch",
    "schema_validate",
    "schema_infer",
    "schema_diff",
];

/// The launch plan; `system_prompt` is the file the playbook was written to.
pub fn plan(
    catalog: &Catalog,
    settings: &EnvoySettings,
    system_prompt: &Path,
) -> Result<SpawnPlan, String> {
    if settings.agent != "claude" {
        return Err("Envoy requires Claude: Codex MCP tool restrictions are not supported".into());
    }
    let repo = REPO_NAMES
        .iter()
        .find_map(|name| catalog.find_repo(name))
        .ok_or("Orca has no stronghold repo")?;
    let home = catalog.worktrees.iter().find(|w| {
        w.repo() == Some(repo.id.as_str())
            && Path::new(&w.path).file_name().is_some_and(|n| n == HOME)
    });
    let target = match home {
        Some(w) if w.is_main_worktree || w.path == repo.path => {
            return Err("Envoy home must not be the main checkout".into());
        }
        Some(w) if w.is_archived => {
            return Err("Restore the archived envoy-home worktree before starting".into());
        }
        Some(w) => SpawnTarget::Worktree {
            worktree_id: w.id.clone(),
            path: w.path.clone(),
        },
        None => SpawnTarget::NewWorktree {
            repo_id: repo.id.clone(),
            name: HOME.into(),
            base_branch: Some("main".into()),
        },
    };
    let mut plan = crate::spawn::build_plan(&SpawnRequest {
        target,
        agent: Agent::Claude,
        model: settings.model.clone(),
        effort: None,
        prompt: crate::playbook::envoy_launch_prompt(settings.dry_run),
        label: Some("Envoy".into()),
        linear_issue: None,
        resume: None,
    })
    .map_err(|e| e.0)?;
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = command(
        plan.request.model.as_deref(),
        &plan.request.prompt,
        &executable,
        system_prompt,
    );
    let mut needs_terminal = false;
    for step in &mut plan.steps {
        match step {
            Step::CreateWorktree(create) => {
                needs_terminal = create.agent.take().is_some();
                create.prompt = None;
            }
            Step::CreateTerminal {
                command: launch, ..
            } => *launch = command.clone(),
            Step::Verify { allow_bypass, .. } => *allow_bypass = false,
            _ => {}
        }
    }
    if needs_terminal {
        let index = plan
            .steps
            .iter()
            .position(|s| matches!(s, Step::WaitIdle { .. }))
            .unwrap();
        plan.steps.insert(
            index,
            Step::CreateTerminal {
                worktree_id: None,
                command,
            },
        );
    }
    Ok(plan)
}

fn allowed_tools() -> Vec<String> {
    ["Read", "Grep", "Glob"]
        .into_iter()
        .map(str::to_owned)
        .chain(
            [
                "get_playbook",
                "list_playbook",
                "clan_status",
                "list_agents",
                "get_agent",
                "ask_user",
                "report_to_karl",
            ]
            .into_iter()
            .chain(super::control::METHODS.iter().copied())
            .map(|name| format!("mcp__stronghold__{name}")),
        )
        .chain(LEDGER_TOOLS.map(|name| format!("mcp__ledger__{name}")))
        .collect()
}

fn denied_tools() -> Vec<String> {
    let allowed = allowed_tools();
    ["Bash", "Monitor", "Write", "Edit", "NotebookEdit"]
        .into_iter()
        .map(str::to_owned)
        .chain(DENIED_READ_PATHS.iter().map(|path| format!("Read({path})")))
        .chain(
            crate::mcp::server::tool_definitions()
                .iter()
                .map(|tool| {
                    format!(
                        "mcp__stronghold__{}",
                        tool["name"].as_str().expect("tool name")
                    )
                })
                .filter(|name| !allowed.contains(name)),
        )
        .chain(
            DENIED_LEDGER_TOOLS
                .iter()
                .map(|name| format!("mcp__ledger__{name}")),
        )
        .collect()
}

fn command(model: Option<&str>, prompt: &str, executable: &Path, system_prompt: &Path) -> String {
    let mut args = vec!["claude".to_owned()];
    if let Some(model) = model {
        args.extend(["--model".into(), shell_quote(model)]);
    }
    // Keep status hooks, but ignore worktree settings and every MCP server but these two.
    let mcp = serde_json::json!({"mcpServers": {
        "stronghold": {"command": executable, "args": ["mcp"]},
        "ledger": {"type": "http", "url": LEDGER_URL},
    }});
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
    // The playbook rides in the system prompt: part of the cached prefix, kept by `/clear`.
    args.push("--append-system-prompt-file".into());
    args.push(shell_quote(&system_prompt.to_string_lossy()));
    args.push("--allowedTools".into());
    args.extend(allowed_tools());
    args.push("--disallowedTools".into());
    args.extend(denied_tools().iter().map(|tool| shell_quote(tool)));
    args.extend(["--".into(), shell_quote(prompt)]);
    args.join(" ")
}

/// Writes the playbook the session's system prompt is read from.
pub(crate) fn write_system_prompt(
    dir: &Path,
    playbook: &crate::playbook::Playbook,
) -> Result<PathBuf, String> {
    let text = crate::playbook::envoy_system_prompt(playbook).map_err(|e| format!("{e:#}"))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let path = dir.join(SYSTEM_PROMPT_FILE);
    let temp = path.with_extension("md.tmp");
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, &path))
        .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// Where the rendered playbook goes: the data dir, or a temp folder under `cargo test`, so unit
/// tests never write into the real one.
fn system_prompt_dir() -> PathBuf {
    if cfg!(test) {
        std::env::temp_dir().join("stronghold-test-envoy")
    } else {
        crate::claude::hook::data_dir()
    }
}

/// Refuse a second session even when its identity file was lost.
pub(crate) fn prepare(
    backend: &mut dyn crate::spawn::exec::SpawnBackend,
    settings: &EnvoySettings,
) -> Result<SpawnPlan, String> {
    let playbook = crate::playbook::Playbook::locate().map_err(|e| format!("{e:#}"))?;
    let system_prompt = write_system_prompt(&system_prompt_dir(), &playbook)?;
    let plan = plan(&backend.catalog()?, settings, &system_prompt)?;
    let value = backend
        .orca(
            &crate::orca::commands::terminal_list_args(),
            std::time::Duration::from_secs(30),
        )
        .map_err(|e| format!("Cannot check for an existing Envoy: {e}"))?;
    let list: crate::orca::TerminalList =
        serde_json::from_value(value).map_err(|e| e.to_string())?;
    if list.truncated {
        return Err("Cannot start Envoy: terminal list is incomplete".into());
    }
    if let Some(terminal) = list.terminals.iter().find(|t| {
        let in_home = match &plan.request.target {
            SpawnTarget::Worktree { worktree_id, path } => {
                t.worktree_id.as_ref() == Some(worktree_id)
                    || t.worktree_path.as_ref() == Some(path)
            }
            _ => t
                .worktree_path
                .as_ref()
                .is_some_and(|path| Path::new(path).file_name().is_some_and(|name| name == HOME)),
        };
        let preview = t.preview.as_deref().unwrap_or_default().to_lowercase();
        in_home
            && (t.agent_identity.is_some()
                || preview.contains("claude")
                || preview.contains("codex")
                || preview.contains('❯')
                || preview.contains('›'))
    }) {
        return Err(format!(
            "An agent is already in envoy-home ({}); close it before starting Envoy",
            terminal.handle
        ));
    }
    Ok(plan)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedSession {
    handle: String,
    settings: EnvoySettings,
    #[serde(default)]
    restricted: bool,
    /// The Envoy tools the session was launched with; it can't gain any without a restart.
    #[serde(default)]
    tools: Vec<String>,
}

#[derive(Debug)]
enum Event {
    Created { handle: String },
    Done(Result<(), String>),
}

pub struct Session {
    path: PathBuf,
    handle: Option<String>,
    persisted: bool,
    restricted: bool,
    tools: Vec<String>,
    recovering: bool,
    load_failed: bool,
    receiver: Option<Receiver<Event>>,
    created_at_ms: i64,
    settings: EnvoySettings,
    pub error: Option<String>,
}

impl Session {
    pub fn load(path: PathBuf, settings: &EnvoySettings) -> Self {
        let dry_run = settings.dry_run;
        let auto_reply_facts = settings.auto_reply_facts;
        let ruling = settings.ruling;
        let fact_finders = settings.fact_finders;
        let slack_write = settings.sources.slack.write;
        let mut settings = settings.clone();
        let mut restricted = false;
        let mut tools = Vec::new();
        let (handle, error) = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<SavedSession>(&bytes) {
                Ok(saved) if !saved.handle.is_empty() => {
                    restricted = saved.restricted && saved.settings.agent == "claude";
                    tools = saved.tools;
                    settings = saved.settings;
                    (Some(saved.handle), None)
                }
                Ok(_) => (
                    None,
                    Some(format!("Empty Envoy identity in {}", path.display())),
                ),
                Err(e) => (
                    None,
                    Some(format!("Cannot recover {}: {e}", path.display())),
                ),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
            Err(e) => (None, Some(format!("Cannot read {}: {e}", path.display()))),
        };
        settings.auto_reply_facts &= auto_reply_facts;
        settings.ruling &= ruling;
        settings.fact_finders &= fact_finders;
        settings.sources.slack.write &= slack_write;
        let mut session = Self {
            load_failed: error.is_some(),
            path,
            recovering: handle.is_some(),
            persisted: handle.is_some(),
            restricted,
            tools,
            handle,
            receiver: None,
            created_at_ms: 0,
            settings,
            error,
        };
        if session.handle.is_some() && !session.restricted {
            session.error = Some("Restart Envoy: the previous launch was incomplete or lacks required tool restrictions".into());
        }
        if dry_run && let Err(error) = session.enable_dry_run() {
            session.error = Some(error);
        }
        session
    }

    pub fn handle(&self) -> Option<&str> {
        self.handle.as_deref()
    }

    /// Only a persisted, recovered or fully launched identity may enable ingestion.
    pub fn running_handle(&self) -> Option<&str> {
        self.handle()
            .filter(|_| self.persisted && self.restricted && self.state() == SessionState::Running)
    }

    pub fn settings(&self) -> &EnvoySettings {
        &self.settings
    }

    /// Whether the running session was launched with Envoy tool `name`.
    pub fn has_tool(&self, name: &str) -> bool {
        self.running_handle().is_some() && self.tools.iter().any(|t| t == name)
    }

    /// Settings outside the launch apply live; leaving dry-run requires a new launch.
    pub fn apply_policies(&mut self, settings: &EnvoySettings) -> Result<(), String> {
        settings.validate_policies()?;
        let old = self.settings.clone();
        self.settings.policies = settings.policies.clone();
        self.settings.auto_agent_facts = settings.auto_agent_facts;
        self.settings.auto_reply_facts = settings.auto_reply_facts;
        self.settings.ruling = settings.ruling;
        self.settings.dry_run |= settings.dry_run;
        // Fact-finders run outside the Envoy session.
        self.settings.fact_finders = settings.fact_finders;
        self.settings.fact_model = settings.fact_model.clone();
        self.settings.fact_effort = settings.fact_effort.clone();
        self.settings.fact_timeout_secs = settings.fact_timeout_secs;
        self.settings.fact_max_turns = settings.fact_max_turns;
        self.settings.fact_budget_cents = settings.fact_budget_cents;
        self.settings.owned_channels = settings.owned_channels.clone();
        // The recheck is scheduled outside the Envoy session.
        self.settings.ask_recheck = settings.ask_recheck;
        self.settings.ask_recheck_hour = settings.ask_recheck_hour;
        self.settings.sources = settings.sources.clone();
        if let Err(e) = self.save() {
            self.settings = old;
            self.settings.dry_run |= settings.dry_run;
            self.settings.sources.slack.write &= settings.sources.slack.write;
            return Err(e);
        }
        Ok(())
    }

    pub fn enable_dry_run(&mut self) -> Result<(), String> {
        self.settings.dry_run = true;
        self.save()
    }

    fn save(&mut self) -> Result<(), String> {
        let Some(handle) = &self.handle else {
            return Ok(());
        };
        let result = persist(
            &self.path,
            Some(&SavedSession {
                handle: handle.clone(),
                settings: self.settings.clone(),
                restricted: self.restricted,
                tools: self.tools.clone(),
            }),
        );
        self.persisted = result.is_ok();
        result.map_err(|e| format!("Cannot save {}: {e}", self.path.display()))
    }

    pub fn state(&self) -> SessionState {
        if self.receiver.is_some() || self.recovering {
            SessionState::Starting
        } else if self.handle.is_some() {
            SessionState::Running
        } else {
            SessionState::Stopped
        }
    }

    pub fn status(&self) -> EnvoyStatus {
        EnvoyStatus {
            session: self.state(),
            bridge: BridgeStatus::Missing,
            pending_drafts: 0,
            dry_run: self.settings.dry_run,
            stuck_events: 0,
            poll_stale: false,
            fact_finders: 0,
            gmail: crate::envoy::gmail::GmailHealth::Off,
        }
    }

    pub fn start(
        &mut self,
        settings: &EnvoySettings,
        wake: crate::actions::Wake,
    ) -> Result<(), String> {
        if self.state() != SessionState::Stopped {
            return Err("The Envoy is already starting or running".into());
        }
        if self.load_failed {
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| format!("Resolve {} before starting", self.path.display())));
        }
        let settings = settings.clone();
        let (tx, rx) = mpsc::channel();
        self.settings = settings.clone();
        std::thread::Builder::new()
            .name("envoy-start".into())
            .spawn(move || {
                use crate::spawn::exec::{OrcaBackend, run_plan_observed};
                let mut backend = OrcaBackend::default();
                let result = prepare(&mut backend, &settings).and_then(|plan| {
                    let mut recorded = None;
                    run_plan_observed(&plan, &mut backend, &mut |_| {}, &mut |context| {
                        if let Some(handle) = &context.handle
                            && recorded.as_ref() != Some(handle)
                        {
                            let _ = tx.send(Event::Created {
                                handle: handle.clone(),
                            });
                            wake();
                            recorded = Some(handle.clone());
                        }
                        Ok(())
                    })
                    .map(|_| ())
                    .map_err(|e| e.to_string())
                });
                let _ = tx.send(Event::Done(result));
                wake();
            })
            .map_err(|e| e.to_string())?;
        self.receiver = Some(rx);
        self.error = None;
        Ok(())
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            let event = self.receiver.as_ref().map(|rx| rx.try_recv());
            match event {
                Some(Ok(Event::Created { handle })) => {
                    self.created_at_ms = now_ms();
                    self.handle = Some(handle);
                    self.restricted = false;
                    self.tools.clear();
                    // Persist current safety settings before enabling ingestion.
                    if let Err(error) = self.save() {
                        self.error = Some(error);
                    }
                    changed = true;
                }
                Some(Ok(Event::Done(result))) => {
                    self.receiver = None;
                    self.restricted = result.is_ok();
                    if result.is_ok() {
                        self.tools = super::control::METHODS.iter().map(|&m| m.into()).collect();
                    }
                    if let Err(error) = self.save().and(result) {
                        self.error = Some(error);
                    }
                    return true;
                }
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.receiver = None;
                    self.error = Some("Envoy launch thread disconnected".into());
                    return true;
                }
                _ => return changed,
            }
        }
    }

    pub fn reconcile(&mut self, data: &ClanData) -> bool {
        if self.receiver.is_some()
            || data
                .terminals_polled_at_ms
                .is_none_or(|at| at <= self.created_at_ms)
            || data.errors.iter().any(|e| e.starts_with("terminal list"))
        {
            return false;
        }
        let Some(handle) = &self.handle else {
            return false;
        };
        if data.terminals.iter().any(|t| &t.handle == handle) {
            return std::mem::take(&mut self.recovering);
        }
        match persist(&self.path, None) {
            Ok(()) => {
                self.handle = None;
                self.persisted = false;
                self.recovering = false;
            }
            Err(e) => {
                self.error = Some(format!("Cannot clear Envoy identity: {e}"));
            }
        }
        true
    }
}

fn persist(path: &Path, handle: Option<&SavedSession>) -> std::io::Result<()> {
    match handle {
        Some(handle) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let temp = path.with_extension("tmp");
            std::fs::write(&temp, serde_json::to_vec(handle)?)?;
            std::fs::rename(temp, path)
        }
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        },
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl super::EnvoyIdentity for Session {
    fn envoy_handle(&self) -> Option<&str> {
        self.handle()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::{
        Terminal,
        spawn::{Repo, Worktree},
    };

    fn prompt_file() -> PathBuf {
        PathBuf::from("/data/envoy-system-prompt.md")
    }

    #[test]
    fn system_prompt_file_holds_the_envoy_playbook() {
        let dir = tempfile::tempdir().unwrap();
        let playbook = dir.path().join("playbook");
        std::fs::create_dir_all(&playbook).unwrap();
        std::fs::write(
            playbook.join(crate::playbook::ENVOY),
            "# Envoy playbook\n\n## Who you are\n\nThe diplomat.\n",
        )
        .unwrap();
        let data = dir.path().join("data");
        let path = write_system_prompt(&data, &crate::playbook::Playbook::at(&playbook)).unwrap();
        assert_eq!(path, data.join(SYSTEM_PROMPT_FILE));
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.starts_with("# Envoy standing rules\n\n"));
        assert!(text.contains("The diplomat."));
        assert!(
            write_system_prompt(
                &data,
                &crate::playbook::Playbook::at(dir.path().join("none"))
            )
            .is_err()
        );
    }

    fn catalog() -> Catalog {
        Catalog {
            repos: vec![Repo {
                id: "repo".into(),
                path: "/repo/stronghold".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn reuses_home_by_path_even_after_label_changes() {
        let mut catalog = catalog();
        catalog.worktrees.push(Worktree {
            id: "home".into(),
            repo_id: Some("repo".into()),
            path: "/worktrees/envoy-home".into(),
            display_name: Some("Rewritten title".into()),
            ..Default::default()
        });
        let plan = plan(&catalog, &EnvoySettings::default(), &prompt_file()).unwrap();
        assert!(
            matches!(&plan.request.target, SpawnTarget::Worktree { worktree_id, .. } if worktree_id == "home")
        );
        assert!(
            !plan
                .steps
                .iter()
                .any(|s| matches!(s, Step::CreateWorktree(_)))
        );
        catalog.worktrees[0].is_main_worktree = true;
        assert!(super::plan(&catalog, &EnvoySettings::default(), &prompt_file()).is_err());
    }

    #[test]
    fn new_home_always_launches_a_restricted_terminal_even_without_model() {
        for model in [None, Some("test-model".into())] {
            let settings = EnvoySettings {
                model,
                ..Default::default()
            };
            let plan = plan(&catalog(), &settings, &prompt_file()).unwrap();
            assert!(
                matches!(&plan.request.target, SpawnTarget::NewWorktree { name, base_branch, .. } if name == HOME && base_branch.as_deref() == Some("main"))
            );
            assert!(plan.steps.iter().any(
                |s| matches!(s, Step::CreateWorktree(c) if c.agent.is_none() && c.prompt.is_none())
            ));
            let launches: Vec<_> = plan
                .steps
                .iter()
                .filter_map(|s| match s {
                    Step::CreateTerminal { command, .. } => Some(command),
                    _ => None,
                })
                .collect();
            assert_eq!(launches.len(), 1);
            assert!(launches[0].ends_with(&format!(" -- {}", shell_quote(&plan.request.prompt))));
            assert!(plan.steps.iter().any(|s| matches!(
                s,
                Step::Verify {
                    allow_bypass: false,
                    ..
                }
            )));
        }
        let error = plan(
            &catalog(),
            &EnvoySettings {
                agent: "codex".into(),
                ..Default::default()
            },
            &prompt_file(),
        )
        .unwrap_err();
        assert!(error.contains("Codex MCP tool restrictions"));
    }

    #[test]
    fn launch_pins_tools_permissions_and_the_matching_mcp_binary() {
        let executable = Path::new("/Applications/Stronghold App/Contents/MacOS/stronghold");
        let system_prompt = Path::new("/data dir/envoy-system-prompt.md");
        let command = command(Some("sonnet"), "load envoy", executable, system_prompt);
        assert!(command.starts_with("claude --model sonnet --setting-sources user --permission-mode dontAsk --tools Read,Grep,Glob --strict-mcp-config --mcp-config "));
        let mcp = serde_json::json!({"mcpServers":{
            "stronghold":{"command":executable,"args":["mcp"]},
            "ledger":{"type":"http","url":"http://127.0.0.1:8643/mcp"},
        }});
        assert!(command.contains(&shell_quote(&mcp.to_string())));
        assert!(command.contains(&format!(
            " --append-system-prompt-file {} --allowedTools ",
            shell_quote("/data dir/envoy-system-prompt.md")
        )));
        assert!(!command.contains("--dangerously"));
        let allowed = command
            .split("--allowedTools ")
            .nth(1)
            .unwrap()
            .split(" --disallowedTools")
            .next()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>();
        let mut expected = vec!["Read".to_owned(), "Grep".into(), "Glob".into()];
        expected.extend(
            [
                "get_playbook",
                "list_playbook",
                "clan_status",
                "list_agents",
                "get_agent",
                "ask_user",
                "report_to_karl",
            ]
            .map(|n| format!("mcp__stronghold__{n}")),
        );
        expected.extend(
            super::super::control::METHODS
                .iter()
                .map(|n| format!("mcp__stronghold__{n}")),
        );
        expected.extend(["search_notes", "read_note"].map(|n| format!("mcp__ledger__{n}")));
        assert_eq!(allowed, expected);
        let denied = command
            .split("--disallowedTools ")
            .nth(1)
            .unwrap()
            .split(" -- ")
            .next()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>();
        for name in ["Bash", "Monitor", "Write", "Edit", "NotebookEdit"] {
            assert!(denied.contains(&name));
        }
        assert!(denied.contains(&"'Read(//**/.env*)'"));
        assert!(denied.contains(&"'Read(~/.ssh/**)'"));
        for rule in [
            "Read(//**/.env*)",
            "Read(//**/.envrc*)",
            "Read(//**/.dev.vars*)",
            "Read(//**/tokens.json)",
            "Read(//**/*.pem)",
            "Read(//**/id_rsa*)",
            "Read(//**/id_ed25519*)",
            "Read(//**/.netrc)",
            "Read(//**/.npmrc)",
            "Read(~/.ssh/**)",
            "Read(~/.aws/**)",
            "Read(~/.config/gcloud/**)",
            "Read(~/.config/gh/**)",
            "Read(~/.kube/**)",
        ] {
            assert!(denied.contains(&shell_quote(rule).as_str()), "{rule}");
            assert!(!allowed.contains(&rule));
        }
        assert!(allowed.contains(&"mcp__stronghold__envoy_propose_ledger"));
        assert!(allowed.contains(&"mcp__stronghold__envoy_revise_ledger"));
        for tool in ["envoy_asks", "envoy_thread", "envoy_close_ask"] {
            assert!(allowed.contains(&format!("mcp__stronghold__{tool}").as_str()));
        }
        for tool in DENIED_LEDGER_TOOLS {
            let name = format!("mcp__ledger__{tool}");
            assert!(denied.contains(&name.as_str()), "{name}");
            assert!(!allowed.contains(&name.as_str()));
        }
        for name in [
            "mcp__ledger__write_note",
            "mcp__ledger__edit_note",
            "mcp__ledger__delete_note",
            "mcp__ledger__move_note",
        ] {
            assert!(denied.contains(&name));
        }
        for tool in crate::mcp::server::tool_definitions() {
            let name = format!("mcp__stronghold__{}", tool["name"].as_str().unwrap());
            assert_ne!(
                allowed.contains(&name.as_str()),
                denied.contains(&name.as_str()),
                "{name}"
            );
        }
        for name in [
            "spawn_session",
            "send_to_agent",
            "press_key",
            "broadcast_to_coordinators",
            "close_agents",
            "set_whip",
            "whip_agents",
            "notify",
            "finish_session",
            "mark_pr_ready",
            "set_filter",
            "focus_agent",
            "open_whip_settings",
            "clean_worktrees",
        ] {
            assert!(
                denied.contains(&format!("mcp__stronghold__{name}").as_str()),
                "{name}"
            );
        }
    }

    fn saved(path: &Path) {
        persist(
            path,
            Some(&SavedSession {
                handle: "envoy-terminal".into(),
                settings: EnvoySettings::default(),
                restricted: true,
                tools: Vec::new(),
            }),
        )
        .unwrap();
    }

    #[test]
    fn a_session_has_only_the_tools_it_was_launched_with() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let data = ClanData {
            terminals_polled_at_ms: Some(1),
            terminals: vec![Terminal {
                handle: "envoy-terminal".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        saved(&path);
        let mut older = Session::load(path.clone(), &EnvoySettings::default());
        older.reconcile(&data);
        assert_eq!(older.running_handle(), Some("envoy-terminal"));
        assert!(!older.has_tool("envoy_asks"), "launched by an older build");
        let mut session = Session::load(dir.path().join("new.json"), &EnvoySettings::default());
        let (tx, rx) = mpsc::channel();
        session.receiver = Some(rx);
        tx.send(Event::Created {
            handle: "envoy-terminal".into(),
        })
        .unwrap();
        tx.send(Event::Done(Ok(()))).unwrap();
        session.poll();
        assert!(session.has_tool("envoy_asks"));
        let mut recovered = Session::load(dir.path().join("new.json"), &EnvoySettings::default());
        assert!(!recovered.has_tool("envoy_asks"), "not running yet");
        recovered.reconcile(&data);
        assert!(recovered.has_tool("envoy_asks") && recovered.has_tool("envoy_close_ask"));
    }

    #[test]
    fn recovers_live_handle_and_clears_only_after_successful_fresh_poll() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        saved(&path);
        let mut session = Session::load(
            path.clone(),
            &EnvoySettings {
                dry_run: false,
                ..Default::default()
            },
        );
        assert_eq!(session.state(), SessionState::Starting);
        assert_eq!(session.running_handle(), None);
        assert!(
            session.status().dry_run,
            "running settings survive config changes"
        );
        assert!(
            session
                .start(&EnvoySettings::default(), Box::new(|| {}))
                .is_err()
        );
        let mut data = ClanData {
            terminals_polled_at_ms: Some(1),
            terminals: vec![Terminal {
                handle: "envoy-terminal".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(session.reconcile(&data));
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(session.running_handle(), Some("envoy-terminal"));
        assert!(session.settings().dry_run);
        assert!(
            session
                .start(&EnvoySettings::default(), Box::new(|| {}))
                .is_err()
        );
        data.terminals.clear();
        data.errors.push("terminal list: unavailable".into());
        assert!(!session.reconcile(&data));
        assert!(path.exists());
        data.errors.clear();
        session.created_at_ms = 2;
        assert!(!session.reconcile(&data));
        data.terminals_polled_at_ms = Some(3);
        assert!(session.reconcile(&data));
        assert_eq!(session.state(), SessionState::Stopped);
        assert_eq!(session.running_handle(), None);
        assert!(!path.exists());
        assert_eq!(
            Session::load(path, &EnvoySettings::default()).handle(),
            None
        );
    }

    #[test]
    fn start_guard_covers_pending_spawn_and_corrupt_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut session = Session::load(path.clone(), &EnvoySettings::default());
        let (_tx, rx) = mpsc::channel();
        session.receiver = Some(rx);
        assert!(
            session
                .start(&EnvoySettings::default(), Box::new(|| {}))
                .is_err()
        );
        std::fs::write(&path, b"bad json").unwrap();
        let mut session = Session::load(path, &EnvoySettings::default());
        assert!(
            session
                .start(&EnvoySettings::default(), Box::new(|| {}))
                .is_err()
        );
    }

    #[test]
    fn partial_spawn_retains_handle_after_verification_failure() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = Session::load(dir.path().join("session.json"), &EnvoySettings::default());
        let (tx, rx) = mpsc::channel();
        session.receiver = Some(rx);
        tx.send(Event::Created {
            handle: "partial".into(),
        })
        .unwrap();
        tx.send(Event::Done(Err("verification failed".into())))
            .unwrap();
        assert!(session.poll());
        assert_eq!(session.handle(), Some("partial"));
        assert!(session.created_at_ms > 0);
        let stale = ClanData {
            terminals_polled_at_ms: Some(session.created_at_ms - 1),
            ..Default::default()
        };
        assert!(!session.reconcile(&stale));
        assert_eq!(session.handle(), Some("partial"));
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(session.running_handle(), None);
        assert!(session.error.is_some());
        assert!(
            session
                .start(&EnvoySettings::default(), Box::new(|| {}))
                .is_err()
        );
    }

    #[test]
    fn failed_persistence_keeps_stop_available_without_enabling_ingestion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut session = Session::load(path.clone(), &EnvoySettings::default());
        std::fs::create_dir(&path).unwrap();
        let (tx, rx) = mpsc::channel();
        session.receiver = Some(rx);
        tx.send(Event::Created {
            handle: "unsaved".into(),
        })
        .unwrap();
        tx.send(Event::Done(Err("disk full".into()))).unwrap();
        session.poll();
        assert_eq!(session.handle(), Some("unsaved"));
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(session.running_handle(), None);
        assert!(
            session
                .start(&EnvoySettings::default(), Box::new(|| {}))
                .is_err()
        );
    }

    #[test]
    fn launch_uses_playbook_prompt_with_the_session_dry_run_mode() {
        for dry_run in [true, false] {
            let settings = EnvoySettings {
                dry_run,
                ..Default::default()
            };
            let plan = plan(&catalog(), &settings, &prompt_file()).unwrap();
            assert_eq!(
                plan.request.prompt,
                crate::playbook::envoy_launch_prompt(dry_run)
            );
            assert!(plan.request.prompt.contains("system prompt"));
            let expected = if dry_run {
                "Dry-run is ON"
            } else {
                "Dry-run is OFF"
            };
            assert!(plan.request.prompt.contains(expected));
        }
    }

    #[test]
    fn dry_run_on_survives_pending_launch_running_save_and_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let live = EnvoySettings {
            dry_run: false,
            ..Default::default()
        };
        let mut session = Session::load(path.clone(), &live);
        let (tx, rx) = mpsc::channel();
        session.receiver = Some(rx);
        session.enable_dry_run().unwrap();
        tx.send(Event::Created {
            handle: "safe".into(),
        })
        .unwrap();
        session.poll();
        assert_eq!(session.running_handle(), None);
        tx.send(Event::Done(Ok(()))).unwrap();
        session.poll();
        assert_eq!(session.running_handle(), Some("safe"));
        assert!(session.settings().dry_run);
        assert!(
            Session::load(path.clone(), &live).settings().dry_run,
            "saving OFF must not downgrade the running session"
        );

        session.settings.dry_run = false;
        session.save().unwrap();
        session.enable_dry_run().unwrap();
        assert!(session.settings().dry_run);
        assert!(Session::load(path.clone(), &live).settings().dry_run);

        session.settings.dry_run = false;
        session.save().unwrap();
        let recovered = Session::load(path.clone(), &EnvoySettings::default());
        assert!(
            recovered.settings().dry_run,
            "preference ON overrides a stale live snapshot"
        );
        assert!(
            Session::load(path, &live).settings().dry_run,
            "recovery persists the safety setting"
        );
    }

    #[test]
    fn fact_policy_toggle_applies_and_persists_in_running_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let settings = EnvoySettings::default();
        saved(&path);
        let mut session = Session::load(path.clone(), &settings);
        let mut disabled = settings.clone();
        disabled.auto_agent_facts = false;
        session.apply_policies(&disabled).unwrap();
        assert!(!session.settings().auto_agent_facts);
        assert!(!Session::load(path, &disabled).settings().auto_agent_facts);
        session.apply_policies(&settings).unwrap();
        assert!(session.settings().auto_agent_facts);
    }

    #[test]
    fn slack_write_off_applies_live_and_neither_recovery_nor_a_failed_save_restores_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        saved(&path);
        let on = EnvoySettings::default();
        let off = EnvoySettings {
            sources: crate::envoy::settings::Sources {
                slack: crate::envoy::settings::SlackSource { write: false },
                ..Default::default()
            },
            ..on.clone()
        };
        let write = |session: &Session| session.settings().sources.slack.write;
        assert!(
            !write(&Session::load(path.clone(), &off)),
            "settings.json wins"
        );
        assert!(
            !write(&Session::load(path.clone(), &on)),
            "recovery can't turn write back on"
        );
        saved(&path);
        let mut session = Session::load(path.clone(), &on);
        assert!(write(&session));
        session.apply_policies(&off).unwrap();
        assert!(!write(&session));
        assert!(
            !write(&Session::load(path.clone(), &on)),
            "a persisted write-off beats a stale settings.json"
        );
        session.apply_policies(&on).unwrap();
        assert!(write(&session));
        std::fs::create_dir(path.with_extension("tmp")).unwrap();
        assert!(session.apply_policies(&off).is_err());
        assert!(!write(&session), "a failed save still turns write off");
    }

    #[test]
    fn legacy_and_codex_sessions_keep_stop_but_cannot_enable_ingestion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        for value in [
            serde_json::json!({"handle":"old", "settings":{}}),
            serde_json::json!({"handle":"old", "settings":{"agent":"codex"}, "restricted":true}),
        ] {
            std::fs::write(&path, value.to_string()).unwrap();
            let mut session = Session::load(path.clone(), &EnvoySettings::default());
            session.reconcile(&ClanData {
                terminals_polled_at_ms: Some(1),
                terminals: vec![Terminal {
                    handle: "old".into(),
                    ..Default::default()
                }],
                ..Default::default()
            });
            assert_eq!(session.handle(), Some("old"));
            assert_eq!(session.running_handle(), None);
            assert!(session.error.as_deref().unwrap().contains("Restart Envoy"));
            session.enable_dry_run().unwrap();
            assert_eq!(session.running_handle(), None);
        }
    }
    #[test]
    fn fact_finder_settings_apply_live_and_recovery_cannot_turn_them_back_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        saved(&path);
        let mut settings = EnvoySettings::default();
        let mut session = Session::load(path.clone(), &settings);
        settings.fact_finders = false;
        settings.owned_channels = vec!["C0WNED1".into()];
        settings.fact_model = "haiku".into();
        settings.fact_effort = "high".into();
        settings.fact_timeout_secs = 60;
        settings.fact_max_turns = 9;
        settings.fact_budget_cents = 0;
        session.apply_policies(&settings).unwrap();
        let live = session.settings();
        assert_eq!(
            (
                live.fact_finders,
                live.owned_channels.as_slice(),
                live.fact_model.as_str(),
                live.fact_effort.as_str(),
                live.fact_timeout_secs,
                live.fact_max_turns,
                live.fact_budget_cents,
            ),
            (
                false,
                ["C0WNED1".to_owned()].as_slice(),
                "haiku",
                "high",
                60,
                9,
                0
            )
        );
        let mut on = EnvoySettings::default();
        session.apply_policies(&on).unwrap();
        assert!(session.settings().fact_finders);
        on.fact_finders = false;
        assert!(!Session::load(path, &on).settings().fact_finders);
    }

    #[test]
    fn secret_paths_match_like_the_read_denies() {
        for path in [
            "/Users/k/repo/app/.env.local",
            "app/config/tokens.json",
            "certs/server.key",
            "infra/prod.tfstate.backup",
            "ops/acme-service-account-prod.json",
            "/Users/k/.ssh/id_ed25519",
            "/Users/k/repo/tool/.claude/settings.local.json",
            "deploy/kubeconfig-prod",
        ] {
            assert!(secret_path(path), "{path}");
        }
        for path in [
            "src/env.rs",
            "docs/tokens.md",
            "keys/README.md",
            "app/settings.json",
        ] {
            assert!(!secret_path(path), "{path}");
        }
    }

    #[test]
    fn automatic_reply_setting_applies_live_and_recovery_cannot_override_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        saved(&path);
        let mut settings = EnvoySettings::default();
        let mut session = Session::load(path.clone(), &settings);
        settings.auto_reply_facts = true;
        session.apply_policies(&settings).unwrap();
        assert!(session.settings().auto_reply_facts);
        assert!(
            Session::load(path.clone(), &settings)
                .settings()
                .auto_reply_facts
        );
        settings.auto_reply_facts = false;
        assert!(
            !Session::load(path.clone(), &settings)
                .settings()
                .auto_reply_facts
        );
        session.apply_policies(&settings).unwrap();
        assert!(!session.settings().auto_reply_facts);
    }

    #[test]
    fn the_ruling_applies_live_and_recovery_cannot_override_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        saved(&path);
        let mut settings = EnvoySettings::default();
        let mut session = Session::load(path.clone(), &settings);
        assert!(session.settings().ruling);
        settings.ruling = false;
        assert!(!Session::load(path.clone(), &settings).settings().ruling);
        session.apply_policies(&settings).unwrap();
        assert!(!session.settings().ruling);
        settings.ruling = true;
        session.apply_policies(&settings).unwrap();
        assert!(session.settings().ruling);
    }
}
