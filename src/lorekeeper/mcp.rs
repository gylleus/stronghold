//! Lorekeeper tools execute in the MCP process, including with the app closed.

use crate::mcp::tools::ToolOutput;
use crate::review::mark::Origin;
use serde_json::{Value, json};

pub fn definitions() -> Vec<Value> {
    let count = json!({"type":"integer","minimum":0,"maximum":200});
    vec![
        json!({
            "name":"lorekeeper_report", "description":"File this run's Ledger report, then call finish_session with approval trivial. Unverifiable counts as kept; kept items may be omitted. Every other count must match its items. Dry-run counts describe proposed actions.",
            "inputSchema":{"type":"object","additionalProperties":false,"properties":{
                "checked":count,"kept":count,"updated":count,"superseded":count,"merged":count,"deleted":count,"flagged":count,
                "dry_run":{"type":"boolean"},
                "items":{"type":"array","maxItems":200,"items":{"type":"object","additionalProperties":false,"properties":{
                    "path":{"type":"string","maxLength":1024},
                    "action":{"type":"string","enum":["keep","update","supersede","merge","delete","flag","unverifiable"]},
                    "reason":{"type":"string","minLength":1,"maxLength":4000},
                    "target":{"type":"string","maxLength":1024}
                },"required":["path","action","reason"]}}
            },"required":["checked","kept","updated","superseded","merged","deleted","flagged","dry_run","items"]},
            "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true}
        }),
        json!({
            "name":"lorekeeper_lookup", "description":"Read evidence through fixed git or GitHub operations. repo is owner/name for PRs, or a bare Orca repository name (e.g. recommendations) or absolute worktree root under ~/repo or ~/orca/workspaces for git. git_fetch refreshes origin refs; other git operations read origin's default branch. git_grep searches literal text, not regex: search alternatives separately. No shell commands or extra flags. Output is capped at 256 KiB.",
            "inputSchema":{"type":"object","additionalProperties":false,"properties":{
                "op":{"type":"string","enum":["pr_view","pr_list","git_fetch","git_log","git_show","git_grep"]},
                "repo":{"type":"string","maxLength":4096}, "number":{"type":"integer","minimum":1},
                "search":{"type":"string","maxLength":2000,"description":"pr_list only: GitHub search query"}, "limit":{"type":"integer","minimum":1,"maximum":50,"description":"git_log only"},
                "path":{"type":"string","maxLength":1024}, "pattern":{"type":"string","maxLength":2000,"description":"git_grep only: one literal string, not a regular expression; | is literal, not alternation"}
            },"required":["op","repo"]},
            "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true}
        }),
    ]
}

/// Every fixed read but `gh_file`, whose owner and secret-path checks this server lacks.
fn lookup(args: &Value) -> anyhow::Result<String> {
    let lookup: super::lookup::Lookup = serde_json::from_value(args.clone())?;
    anyhow::ensure!(
        !matches!(lookup, super::lookup::Lookup::GhFile { .. }),
        "gh_file is a fact-finder read"
    );
    super::lookup::execute(lookup)
}

pub fn call(origin: &Origin, name: &str, args: &Value) -> Option<ToolOutput> {
    if !matches!(name, "lorekeeper_report" | "lorekeeper_lookup") {
        return None;
    }
    let result = (|| -> anyhow::Result<(String, Option<Value>)> {
        anyhow::ensure!(
            !cfg!(test),
            "Use explicit directories when testing Lorekeeper persistence"
        );
        let root = crate::claude::hook::data_dir().join("lorekeeper");
        let run = std::env::var(super::session::RUN_ENV).ok();
        let saved =
            super::session::authenticate(&root, run.as_deref(), origin.terminal_handle.as_deref())?;
        if name == "lorekeeper_report" {
            let report = serde_json::from_value(args.clone())?;
            let saved = super::report::persist(
                &root.join("reports"),
                &saved,
                origin.terminal_handle.as_deref().unwrap(),
                report,
            )?;
            Ok((
                format!(
                    "Report saved. {}. Call finish_session now with approval: trivial, then stop.",
                    saved.report.counts()
                ),
                Some(serde_json::to_value(saved)?),
            ))
        } else {
            Ok((lookup(args)?, None))
        }
    })();
    Some(match result {
        Ok((text, value)) => ToolOutput {
            text,
            structured: value,
            is_error: false,
        },
        Err(e) => ToolOutput {
            text: format!("{e:#}"),
            structured: None,
            is_error: true,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lorekeeper_cannot_read_github_files() {
        let error =
            lookup(&json!({"op": "gh_file", "repo": "acme/web", "path": "README.md"})).unwrap_err();
        assert!(error.to_string().contains("fact-finder read"), "{error}");
    }
}
