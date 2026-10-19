//! Scheduled Orca agents and their retained run history.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Terminal;
use super::client::{OrcaClient, OrcaError, parse_result};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    pub id: String,
    pub name: String,
    pub agent_id: String,
    pub rrule: String,
    pub enabled: bool,
    pub timezone: Option<String>,
    pub next_run_at: Option<i64>,
    pub project_id: Option<String>,
    pub workspace_id: Option<String>,
    pub run_context: Option<RunContext>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunContext {
    pub path: Option<String>,
    pub repo_id: Option<String>,
    pub host_id: Option<String>,
}

impl Automation {
    pub fn target(&self) -> &str {
        self.workspace_id
            .as_deref()
            .and_then(|id| id.split_once("::").map(|(_, path)| path))
            .or(self.workspace_id.as_deref())
            .or_else(|| self.run_context.as_ref()?.path.as_deref())
            .or(self.project_id.as_deref())
            .unwrap_or("Unknown target")
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationItem {
    pub automation_id: String,
    pub selector: Value,
    pub usage_summary: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationList {
    pub automations: Vec<Automation>,
    #[serde(default)]
    pub items: Vec<AutomationItem>,
    #[serde(default)]
    pub orphan_count: u64,
}

impl AutomationList {
    pub fn orphan_issue(&self, id: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|i| i.automation_id == id)
            .filter(|i| i.selector["kind"] == "orphan")
            .map(|i| i.selector["issue"].as_str().unwrap_or("Unresolved owner"))
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRun {
    pub id: String,
    pub automation_id: String,
    pub status: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub dispatched_at: Option<i64>,
    pub workspace_id: Option<String>,
    pub terminal_pane_key: Option<String>,
    pub terminal_pty_id: Option<String>,
    pub usage: Option<RunUsage>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunUsage {
    pub status: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub estimated_cost_usd: Option<f64>,
}

impl AutomationRun {
    pub fn at_ms(&self) -> i64 {
        self.dispatched_at
            .or(self.started_at)
            .unwrap_or(self.created_at)
    }

    pub fn terminal<'a>(&self, terminals: &'a [Terminal]) -> Option<&'a Terminal> {
        let pane = self.terminal_pane_key.as_deref();
        let pty = self.terminal_pty_id.as_deref();
        if pane.is_none() && pty.is_none() {
            return None;
        }
        terminals.iter().find(|t| {
            t.connected && !t.orphaned
                && self.workspace_id.as_ref().is_none_or(|id| t.worktree_id.as_ref() == Some(id))
                && pty.is_none_or(|id| t.pty_id.as_deref() == Some(id))
                // A pane can survive a process restart; every recorded identity must match.
                && pane.is_none_or(|key| t.tab_id.as_ref().zip(t.leaf_id.as_ref())
                    .is_some_and(|(tab, leaf)| key == format!("{tab}:{leaf}")))
        })
    }

    pub fn workspace_terminal<'a>(&self, terminals: &'a [Terminal]) -> Option<&'a Terminal> {
        let id = self.workspace_id.as_ref()?;
        terminals
            .iter()
            .find(|t| t.connected && !t.orphaned && t.worktree_id.as_ref() == Some(id))
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AutomationSnapshot {
    #[serde(flatten)]
    pub list: AutomationList,
    pub runs: Vec<AutomationRun>,
}

impl AutomationSnapshot {
    pub fn recent_runs<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a AutomationRun> {
        self.runs
            .iter()
            .filter(move |run| run.automation_id == id)
            .take(5)
    }

    pub fn label_nodes(&self, snapshot: &mut crate::model::ClanSnapshot, terminals: &[Terminal]) {
        for node in &mut snapshot.nodes {
            if !matches!(
                node.kind,
                crate::model::NodeKind::Terminal | crate::model::NodeKind::Worker
            ) {
                continue;
            }
            let Some(handle) = node.terminal_handle.as_deref() else {
                continue;
            };
            if let Some(automation) = self
                .runs
                .iter()
                .find(|run| run.terminal(terminals).is_some_and(|t| t.handle == handle))
                .and_then(|run| {
                    self.list
                        .automations
                        .iter()
                        .find(|a| a.id == run.automation_id)
                })
            {
                node.label = crate::model::truncate_label(&automation.name);
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAutomation {
    pub name: String,
    pub trigger: String,
    pub prompt: String,
    pub provider: String,
    pub repo: Option<String>,
    pub workspace: Option<String>,
    pub precheck: Option<String>,
}

impl CreateAutomation {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("name", &self.name),
            ("trigger", &self.trigger),
            ("prompt", &self.prompt),
            ("provider", &self.provider),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{name} must not be empty"));
            }
        }
        if self.repo.is_some() == self.workspace.is_some() {
            return Err("Specify exactly one of repo or workspace".into());
        }
        if self
            .repo
            .as_ref()
            .or(self.workspace.as_ref())
            .is_some_and(|v| v.trim().is_empty())
        {
            return Err("repo or workspace must not be empty".into());
        }
        Ok(())
    }
}

pub fn automations_list_args() -> Vec<String> {
    vec!["automations".into(), "list".into()]
}
pub fn automations_runs_args(id: Option<&str>) -> Vec<String> {
    let mut args = vec!["automations".into(), "runs".into()];
    if let Some(id) = id {
        args.push(format!("--id={id}"));
    }
    args
}
pub fn run_automation_args(id: &str) -> Vec<String> {
    vec!["automations".into(), "run".into(), format!("--id={id}")]
}
pub fn create_automation_args(input: &CreateAutomation) -> Result<Vec<String>, String> {
    input.validate()?;
    let mut args = vec!["automations".into(), "create".into()];
    for (key, value) in [
        ("name", Some(&input.name)),
        ("trigger", Some(&input.trigger)),
        ("prompt", Some(&input.prompt)),
        ("provider", Some(&input.provider)),
        ("repo", input.repo.as_ref()),
        ("workspace", input.workspace.as_ref()),
        ("precheck", input.precheck.as_ref()),
    ] {
        if let Some(value) = value {
            args.push(format!("--{key}={value}"));
        }
    }
    Ok(args)
}

#[derive(Deserialize)]
struct RunsResult {
    runs: Vec<AutomationRun>,
}
#[derive(Deserialize)]
struct RunResult {
    run: AutomationRun,
}
#[derive(Deserialize)]
struct CreateResult {
    automation: Automation,
}

pub fn parse_automations_list(bytes: &[u8]) -> Result<AutomationList, OrcaError> {
    parse_result(bytes)
}
pub fn parse_automations_runs(bytes: &[u8]) -> Result<Vec<AutomationRun>, OrcaError> {
    parse_result::<RunsResult>(bytes).map(|r| sorted_runs(r.runs))
}
pub fn parse_run_automation(bytes: &[u8]) -> Result<AutomationRun, OrcaError> {
    parse_result::<RunResult>(bytes).map(|r| r.run)
}
pub fn parse_create_automation(bytes: &[u8]) -> Result<Automation, OrcaError> {
    parse_result::<CreateResult>(bytes).map(|r| r.automation)
}
fn sorted_runs(mut runs: Vec<AutomationRun>) -> Vec<AutomationRun> {
    runs.sort_by_key(|run| std::cmp::Reverse(run.created_at));
    runs
}

impl OrcaClient {
    pub fn automations_list(&self) -> Result<AutomationList, OrcaError> {
        self.call(&automations_list_args())
    }
    pub fn automations_runs(&self, id: Option<&str>) -> Result<Vec<AutomationRun>, OrcaError> {
        self.call::<RunsResult, _>(&automations_runs_args(id))
            .map(|r| sorted_runs(r.runs))
    }
    pub fn automation_snapshot(&self) -> Result<AutomationSnapshot, OrcaError> {
        Ok(AutomationSnapshot {
            list: self.automations_list()?,
            runs: self.automations_runs(None)?,
        })
    }
    pub fn run_automation(&self, id: &str) -> Result<AutomationRun, OrcaError> {
        self.call::<RunResult, _>(&run_automation_args(id))
            .map(|r| r.run)
    }
    pub fn create_automation(&self, input: &CreateAutomation) -> Result<Automation, String> {
        self.call::<CreateResult, _>(&create_automation_args(input)?)
            .map(|r| r.automation)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests;
