//! Read-only Quick Commands from the active profile under ~/Library/Application Support/orca.
//! At most 40 valid entries are exposed. Launching a shell command executes it in a new tab,
//! including when Orca's saved `appendEnter` is false.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::spawn::{Agent, SpawnArgs, catalog::Catalog};

pub const EMPTY_HINT: &str =
    "No Quick Commands for this repo. Add them in Orca's terminal Quick Commands menu.";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Scope {
    Global,
    Repo {
        #[serde(rename = "repoId")]
        repo_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Action {
    TerminalCommand {
        command: String,
        #[serde(rename = "appendEnter", default = "submit_default")]
        append_enter: bool,
    },
    AgentPrompt {
        agent: String,
        prompt: String,
    },
}

fn submit_default() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct QuickCommand {
    pub id: String,
    pub label: String,
    pub scope: Scope,
    #[serde(flatten)]
    pub action: Action,
}

impl QuickCommand {
    pub fn applies_to(&self, repo: Option<&str>) -> bool {
        match &self.scope {
            Scope::Global => true,
            Scope::Repo { repo_id } => repo == Some(repo_id.as_str()),
        }
    }

    pub fn disabled_reason(&self) -> Option<String> {
        match &self.action {
            Action::AgentPrompt { agent, .. } if Agent::parse(agent).is_none() => Some(format!(
                "Agent {agent:?} is unsupported; use Claude or Codex"
            )),
            _ => None,
        }
    }
}

/// Malformed entries are skipped independently; malformed JSON is a read error.
pub fn parse(data: &[u8]) -> Result<Vec<QuickCommand>, String> {
    let value: Value =
        serde_json::from_slice(data).map_err(|e| format!("Orca Quick Commands: {e}"))?;
    Ok(value
        .pointer("/settings/terminalQuickCommands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| serde_json::from_value::<QuickCommand>(value.clone()).ok())
        .filter(|c| {
            !c.id.trim().is_empty()
                && !c.label.trim().is_empty()
                && match &c.scope {
                    Scope::Global => true,
                    Scope::Repo { repo_id } => !repo_id.trim().is_empty(),
                }
                && match &c.action {
                    Action::TerminalCommand { command, .. } => !command.trim().is_empty(),
                    Action::AgentPrompt { agent, prompt } => {
                        !agent.trim().is_empty() && !prompt.trim().is_empty()
                    }
                }
        })
        .take(40)
        .collect())
}

#[derive(Default)]
pub struct Store {
    cached: Option<(PathBuf, SystemTime, u64, Vec<QuickCommand>)>,
}

impl Store {
    pub fn read(&mut self, root: &Path) -> Result<Vec<QuickCommand>, String> {
        let read = |p: &Path| fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
        let index: Value = serde_json::from_slice(&read(&root.join("orca-profile-index.json"))?)
            .map_err(|e| format!("Orca profile index: {e}"))?;
        let profile = index
            .get("activeProfileId")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty() && !p.contains(['/', '\\']) && *p != "." && *p != "..")
            .ok_or("Orca profile index has no valid activeProfileId")?;
        let path = root.join("profiles").join(profile).join("orca-data.json");
        let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let modified = meta.modified().map_err(|e| e.to_string())?;
        if let Some((cached_path, at, len, commands)) = &self.cached
            && *cached_path == path
            && *at == modified
            && *len == meta.len()
        {
            return Ok(commands.clone());
        }
        let commands = parse(&read(&path)?)?;
        self.cached = Some((path, modified, meta.len(), commands.clone()));
        Ok(commands)
    }
}

pub fn load() -> Result<Vec<QuickCommand>, String> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    let dirs = directories::BaseDirs::new().ok_or("Cannot locate Orca's profile directory")?;
    let root = dirs.home_dir().join("Library/Application Support/orca");
    STORE
        .get_or_init(|| Mutex::new(Store::default()))
        .lock()
        .map_err(|_| "Quick Commands cache is unavailable")?
        .read(&root)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Terminal { args: Vec<String> },
    Agent(Box<SpawnArgs>),
}

/// Resolves against the current catalog before any terminal is created.
pub fn prepare(
    commands: &[QuickCommand],
    id: Option<&str>,
    label: Option<&str>,
    worktree: &str,
    catalog: &Catalog,
) -> Result<Launch, String> {
    let wt = catalog.find_worktree(worktree)?;
    let matches: Vec<_> = commands
        .iter()
        .filter(|c| {
            c.applies_to(wt.repo())
                && if let Some(id) = id {
                    c.id == id
                } else {
                    label == Some(c.label.as_str())
                }
        })
        .collect();
    let command = match matches.as_slice() {
        [one] => *one,
        [] => return Err("No matching Quick Command for this worktree's repo".into()),
        many => {
            return Err(format!(
                "Ambiguous Quick Command; use a unique id: {}",
                many.iter()
                    .map(|c| c.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    };
    if let Some(reason) = command.disabled_reason() {
        return Err(reason);
    }
    Ok(match &command.action {
        Action::TerminalCommand { command: text, .. } => Launch::Terminal {
            args: super::spawn::terminal_create_args(&wt.id, text, Some(&command.label)),
        },
        Action::AgentPrompt { agent, prompt } => Launch::Agent(Box::new(SpawnArgs {
            worktree: Some(format!("id:{}", wt.id)),
            agent: Some(Agent::parse(agent).ok_or("Unsupported agent")?),
            prompt: prompt.clone(),
            label: Some(command.label.clone()),
            ..SpawnArgs::default()
        })),
    })
}

#[cfg(test)]
mod tests;
