//! The helper's command line: read tools only, no settings or hooks, servers from a 0600 file.

use super::{Job, MCP_FILE, RUN_ENV};
use crate::envoy::session::{DENIED_LEDGER_TOOLS, DENIED_READ_PATHS};
use crate::envoy::settings::EnvoySettings;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// How a tool's results count as evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    File,
    /// `fact_lookup`, classed by `op`.
    Lookup,
    /// Default-branch reads of a local clone: `git_*`.
    Git,
    /// `gh_file`: a file at GitHub's current default branch.
    GitHubFile,
    Pr,
    Ticket,
    LogSearch,
    Metric,
    Slack,
    Ledger,
    Unverified,
}

/// Every tool the helper may call.
pub const TOOLS: &[(&str, Class)] = &[
    ("Read", Class::File),
    ("Grep", Class::File),
    ("Glob", Class::Unverified),
    ("mcp__stronghold__fact_lookup", Class::Lookup),
    ("mcp__stronghold__fact_slack", Class::Slack),
    ("mcp__ledger__search_notes", Class::Ledger),
    ("mcp__ledger__read_note", Class::Ledger),
    ("mcp__depict-logs__SearchIndexTool", Class::LogSearch),
    ("mcp__depict-logs__MsearchTool", Class::LogSearch),
    ("mcp__depict-logs__CountTool", Class::Unverified),
    ("mcp__depict-logs__ListIndexTool", Class::Unverified),
    ("mcp__depict-logs__IndexMappingTool", Class::Unverified),
    ("mcp__mcp-tinybird__list_datasources", Class::Metric),
    ("mcp__mcp-tinybird__list_endpoints", Class::Metric),
    ("mcp__mcp-tinybird__call_endpoint", Class::Metric),
    ("mcp__linear__get_issue", Class::Ticket),
    ("mcp__linear__get_issue_status", Class::Ticket),
    ("mcp__linear__get_project", Class::Ticket),
    ("mcp__linear__get_team", Class::Ticket),
    ("mcp__linear__get_milestone", Class::Ticket),
    ("mcp__linear__get_document", Class::Ticket),
    ("mcp__linear__get_initiative", Class::Ticket),
    ("mcp__linear__get_status_updates", Class::Ticket),
    ("mcp__linear__list_issues", Class::Ticket),
    ("mcp__linear__list_comments", Class::Ticket),
    ("mcp__linear__list_projects", Class::Ticket),
    ("mcp__linear__list_teams", Class::Ticket),
    ("mcp__linear__list_issue_statuses", Class::Ticket),
    ("mcp__linear__list_issue_labels", Class::Ticket),
    ("mcp__linear__list_cycles", Class::Ticket),
    ("mcp__linear__list_milestones", Class::Ticket),
    ("mcp__linear__list_documents", Class::Ticket),
];

pub fn class_of(name: &str) -> Option<Class> {
    TOOLS.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

/// Servers copied by name from the user's Claude config.
pub const SERVERS: [&str; 4] = ["ledger", "depict-logs", "mcp-tinybird", "linear"];

const DENIED_TOOLS: &[&str] = &[
    "Bash",
    "Monitor",
    "Write",
    "Edit",
    "NotebookEdit",
    "WebFetch",
    "WebSearch",
    "Task",
    "Agent",
    "mcp__depict-logs__GenericOpenSearchApiTool",
    "mcp__depict-logs__ExplainTool",
    "mcp__depict-logs__ClusterHealthTool",
    "mcp__depict-logs__GetShardsTool",
    "mcp__mcp-tinybird__execute_query",
    "mcp__mcp-tinybird__explore_data",
    "mcp__mcp-tinybird__text_to_sql",
    "mcp__mcp-tinybird__list_service_datasources",
    "mcp__linear__save_*",
    "mcp__linear__create_*",
    "mcp__linear__delete_*",
    "mcp__linear__update_*",
    "mcp__linear__merge_*",
    "mcp__linear__resolve_*",
    "mcp__linear__submit_*",
    "mcp__linear__share_*",
    "mcp__linear__unshare_*",
    "mcp__linear__retire_*",
    "mcp__linear__restore_*",
    "mcp__linear__mark_*",
    "mcp__linear__prepare_*",
    "mcp__linear__extract_*",
];

pub struct Launch<'a> {
    /// The `stronghold` binary that serves `fact_lookup` and `fact_slack`.
    pub stronghold: &'a Path,
    pub data_dir: &'a Path,
    pub home: &'a Path,
    pub job: &'a Job,
    pub settings: &'a EnvoySettings,
}

impl Launch<'_> {
    pub fn job_dir(&self) -> PathBuf {
        super::job_dir(self.data_dir, &self.job.id)
    }

    pub fn roots(&self) -> [PathBuf; 2] {
        crate::lorekeeper::lookup::roots(self.home)
    }

    /// The job dir holds the MCP file and transcript; no read root may contain it.
    pub fn check(&self) -> Result<(), String> {
        let dir = self.job_dir();
        if self.roots().iter().any(|r| dir.starts_with(r)) {
            return Err("the data dir is inside a fact-finder read root".into());
        }
        Ok(())
    }

    pub fn args(&self) -> Vec<String> {
        let settings = self.settings;
        let mut args: Vec<String> = [
            "-p",
            "--model",
            &self.job.model,
            "--effort",
            &settings.fact_effort,
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--max-turns",
            &settings.fact_max_turns.to_string(),
        ]
        .map(str::to_owned)
        .into();
        if settings.fact_budget_cents > 0 {
            args.extend([
                "--max-budget-usd".into(),
                format!("{:.2}", f64::from(settings.fact_budget_cents) / 100.0),
            ]);
        }
        // User settings would add their allow rules to these.
        args.extend(
            [
                "--setting-sources",
                "",
                "--settings",
                r#"{"disableAllHooks":true}"#,
                "--permission-mode",
                "dontAsk",
                "--restricted",
                "--tools",
                "Read,Grep,Glob",
                "--add-dir",
            ]
            .map(str::to_owned),
        );
        args.extend(
            self.roots()
                .iter()
                .map(|r| r.to_string_lossy().into_owned()),
        );
        args.extend([
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            self.job_dir().join(MCP_FILE).to_string_lossy().into_owned(),
            "--json-schema".into(),
            super::prompt::schema().to_string(),
            "--append-system-prompt".into(),
            super::prompt::rules(),
            "--allowedTools".into(),
        ]);
        args.extend(TOOLS.iter().map(|(name, _)| (*name).to_owned()));
        args.push("--disallowedTools".into());
        args.extend(self.denied());
        args
    }

    fn denied(&self) -> Vec<String> {
        let own = format!("Read(/{}/**)", self.job_dir().display());
        DENIED_TOOLS
            .iter()
            .map(|t| (*t).to_owned())
            .chain(std::iter::once(own))
            .chain(DENIED_READ_PATHS.iter().map(|p| format!("Read({p})")))
            .chain(
                DENIED_LEDGER_TOOLS
                    .iter()
                    .map(|t| format!("mcp__ledger__{t}")),
            )
            .chain(
                crate::mcp::server::tool_definitions()
                    .iter()
                    .filter_map(|t| t["name"].as_str())
                    .map(|n| format!("mcp__stronghold__{n}")),
            )
            .collect()
    }

    /// The servers `user_config` (`~/.claude.json`) defines under these names, plus stronghold.
    pub fn mcp_config(&self, user_config: &Value) -> Value {
        let mut servers = serde_json::Map::new();
        for name in SERVERS {
            if let Some(server) = user_config["mcpServers"].get(name) {
                servers.insert(name.into(), server.clone());
            }
        }
        servers.insert(
            "stronghold".into(),
            json!({
                "command": self.stronghold,
                "args": ["mcp"],
                "env": {"STRONGHOLD_DATA_DIR": self.data_dir, (RUN_ENV): self.job.id},
            }),
        );
        json!({"mcpServers": servers})
    }
}

/// Orca and agent identity, Claude nesting markers and app overrides stay out of the helper.
pub fn scrubbed(key: &str) -> bool {
    crate::chat::config::is_scrubbed_env(key)
        || key.starts_with("STRONGHOLD_")
        || key.starts_with("MYRSTACK_")
}

pub fn scrubbed_env() -> Vec<OsString> {
    std::env::vars_os()
        .map(|(k, _)| k)
        .filter(|k| scrubbed(&k.to_string_lossy()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        crate::envoy::facts::test_job("ff-1-1")
    }

    fn launch<'a>(job: &'a Job, settings: &'a EnvoySettings) -> Launch<'a> {
        Launch {
            stronghold: Path::new("/Applications/Stronghold.app/Contents/MacOS/stronghold"),
            data_dir: Path::new("/Users/k/Library/Application Support/Stronghold"),
            home: Path::new("/Users/k"),
            job,
            settings,
        }
    }

    fn after<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
        let at = args.iter().position(|a| a == flag).unwrap();
        args[at + 1..]
            .iter()
            .take_while(|a| !a.starts_with("--"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn the_command_pins_permissions_tools_and_the_job_mcp_file() {
        let (job, settings) = (job(), EnvoySettings::default());
        let args = launch(&job, &settings).args();
        let joined = args.join(" ");
        for flag in [
            "-p --model sonnet --effort low --output-format stream-json --verbose --no-session-persistence --max-turns 50 --max-budget-usd 2.00",
            "--settings {\"disableAllHooks\":true} --permission-mode dontAsk --restricted --tools Read,Grep,Glob",
            "--add-dir /Users/k/repo /Users/k/orca/workspaces --strict-mcp-config",
        ] {
            assert!(joined.contains(flag), "{flag}");
        }
        assert_eq!(after(&args, "--setting-sources"), [""]);
        assert_eq!(
            after(&args, "--mcp-config"),
            ["/Users/k/Library/Application Support/Stronghold/envoy-facts/ff-1-1/mcp.json"]
        );
        assert!(!joined.contains("Documents/agents"), "no Ledger read root");
        let allowed = after(&args, "--allowedTools");
        assert_eq!(allowed.len(), TOOLS.len());
        let denied = after(&args, "--disallowedTools");
        for name in ["Bash", "Write", "Edit", "WebFetch", "Task", "Agent"] {
            assert!(denied.contains(&name), "{name}");
        }
        assert!(denied.contains(
            &"Read(//Users/k/Library/Application Support/Stronghold/envoy-facts/ff-1-1/**)"
        ));
        assert!(denied.contains(&"Read(//**/.env*)") && denied.contains(&"Read(~/.ssh/**)"));
        assert!(denied.contains(&"mcp__ledger__write_note"));
        assert!(denied.contains(&"mcp__stronghold__envoy_draft"));
        assert!(denied.contains(&"mcp__mcp-tinybird__execute_query"));
        for name in &allowed {
            assert!(
                !denied.iter().any(|rule| rule_matches(rule, name)),
                "{name} is both allowed and denied"
            );
        }
        let no_budget = EnvoySettings {
            fact_budget_cents: 0,
            ..EnvoySettings::default()
        };
        assert!(
            !launch(&job, &no_budget)
                .args()
                .contains(&"--max-budget-usd".into())
        );
    }

    fn rule_matches(rule: &str, name: &str) -> bool {
        match rule.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => rule == name,
        }
    }

    #[test]
    fn server_secrets_stay_in_the_file_and_out_of_argv() {
        let (job, settings) = (job(), EnvoySettings::default());
        let launch = launch(&job, &settings);
        let user = json!({"mcpServers": {
            "linear": {"type": "http", "url": "https://linear.example/mcp?token=SENTINEL_URL"},
            "depict-logs": {"type": "stdio", "command": "uvx", "env": {"PASSWORD": "SENTINEL_ENV"}},
            "chrome-devtools": {"type": "stdio", "command": "node"},
            "mcp-tinybird": {"type": "http", "url": "https://tb.example/?token=SENTINEL_TB"},
        }});
        let config = launch.mcp_config(&user);
        let names: Vec<_> = config["mcpServers"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(
            names,
            ["depict-logs", "mcp-tinybird", "linear", "stronghold"]
        );
        assert_eq!(config["mcpServers"]["stronghold"]["env"][RUN_ENV], "ff-1-1");
        assert!(config.to_string().contains("SENTINEL_ENV"));
        let argv = launch.args().join(" ");
        for sentinel in [
            "SENTINEL_URL",
            "SENTINEL_ENV",
            "SENTINEL_TB",
            "linear.example",
        ] {
            assert!(!argv.contains(sentinel), "{sentinel}");
        }
    }

    #[test]
    fn identity_and_override_variables_are_scrubbed() {
        for key in [
            "ORCA_TERMINAL_HANDLE",
            "CLAUDECODE",
            "STRONGHOLD_DATA_DIR",
            "STRONGHOLD_LOREKEEPER_RUN",
            "MYRSTACK_DATA_DIR",
        ] {
            assert!(scrubbed(key), "{key}");
        }
        assert!(!scrubbed("HOME") && !scrubbed("PATH"));
    }

    #[test]
    fn a_data_dir_inside_a_read_root_is_refused() {
        let (job, settings) = (job(), EnvoySettings::default());
        let mut inside = launch(&job, &settings);
        inside.data_dir = Path::new("/Users/k/repo/scratch");
        assert!(inside.check().is_err());
        assert!(launch(&job, &settings).check().is_ok());
    }
}
