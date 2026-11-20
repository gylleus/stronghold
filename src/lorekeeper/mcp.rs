//! Lorekeeper tools execute in the MCP process, including with the app closed.

use crate::mcp::tools::ToolOutput;
use crate::review::mark::Origin;
use anyhow::Context;
use serde::Deserialize;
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
        json!({
            "name":"lorekeeper_index", "description":"Every Ledger entry as one columnar row (names in columns): path, type, core, volatile, idle_days, opens (by sessions other than its filers and the Lorekeeper), top3_hits (sessions that saw it among a search's first 3 results), verify_due, forget_due. work_list is this session's batch in full detail (work_list_columns). folder returns that folder's rows in full detail; due_only keeps rows due for this drain. Dates are YYYY-MM-DD; null means none.",
            "inputSchema":{"type":"object","additionalProperties":false,"properties":{
                "folder":{"type":"string","maxLength":200}, "due_only":{"type":"boolean"}
            }},
            "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true}
        }),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexArgs {
    folder: Option<String>,
    #[serde(default)]
    due_only: bool,
}

fn index(root: &std::path::Path, run_id: &str, args: &Value) -> anyhow::Result<String> {
    let args: IndexArgs = serde_json::from_value(args.clone())?;
    let ledger = crate::ledger::default_dir().context("Ledger directory is unavailable")?;
    let tz = jiff::tz::TimeZone::system();
    let today = jiff::Timestamp::now().to_zoned(tz.clone()).date();
    let rows = super::index::load(root, &ledger, today, &tz)?;
    let batch = super::drain::load(root)?
        .filter(|d| d.active() && d.run_id.as_deref() == Some(run_id))
        .map(|d| d.current)
        .unwrap_or_default();
    let payload =
        super::index::payload(&rows, today, &batch, args.folder.as_deref(), args.due_only);
    Ok(payload.to_string())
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
    if !matches!(
        name,
        "lorekeeper_report" | "lorekeeper_lookup" | "lorekeeper_index"
    ) {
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
            // A failure here is healed by the next drain step's sync from the reports.
            if let Some(ledger) = crate::ledger::default_dir()
                && let Err(e) = super::reviews::apply(&root, &ledger, &saved)
            {
                log::warn!("Cannot record Lorekeeper reviews: {e:#}");
            }
            Ok((
                format!(
                    "Report saved. {}. Call finish_session now with approval: trivial, then stop.",
                    saved.report.counts()
                ),
                Some(serde_json::to_value(saved)?),
            ))
        } else if name == "lorekeeper_index" {
            Ok((index(&root, &saved.run_id, args)?, None))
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
