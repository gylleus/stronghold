//! Lorekeeper tools execute in the MCP process, including with the app closed.

use crate::mcp::tools::ToolOutput;
use crate::review::mark::Origin;
use anyhow::Context;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn definitions() -> Vec<Value> {
    let count = json!({"type":"integer","minimum":0,"maximum":400});
    let path = json!({"type":"string","maxLength":1024});
    let categories = |folded: bool| {
        let names: Vec<_> = super::archive::Category::ALL
            .into_iter()
            .filter(|c| folded || *c != super::archive::Category::Folded)
            .map(super::archive::Category::name)
            .collect();
        json!({"type":"string","enum":names})
    };
    vec![
        json!({
            "name":"lorekeeper_report", "description":"File this run's Ledger report, then call finish_session with approval trivial. File one item for every checked entry, keeps included; unverifiable counts as kept. checked = kept + updated + superseded + merged + deleted + flagged + folded + archived; core_create items are outputs, not checked entries. Every count must match its items. fold needs target (the core entry); archive needs category. In a dry run, core_create items and updates of core entries carry draft: the full proposed markdown. Dry-run counts describe proposed actions.",
            "inputSchema":{"type":"object","additionalProperties":false,"properties":{
                "checked":count,"kept":count,"updated":count,"superseded":count,"merged":count,"deleted":count,"flagged":count,
                "folded":count,"archived":count,"cores_created":count,
                "dry_run":{"type":"boolean"},
                "items":{"type":"array","maxItems":400,"items":{"type":"object","additionalProperties":false,"properties":{
                    "path":path,
                    "action":{"type":"string","enum":["keep","update","supersede","merge","delete","flag","unverifiable","fold","archive","core_create"]},
                    "reason":{"type":"string","minLength":1,"maxLength":4000},
                    "target":path,
                    "category":categories(false),
                    "draft":{"type":"string","minLength":1,"maxLength":12000}
                },"required":["path","action","reason"]}}
            },"required":["checked","kept","updated","superseded","merged","deleted","flagged","folded","archived","cores_created","dry_run","items"]},
            "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true}
        }),
        json!({
            "name":"lorekeeper_archive", "description":"LIVE runs only. Move Ledger entries out of the Ledger into the archive, where they stay restorable for 90 days. Archive a folded entry (category folded, folded_into the core entry) only after its facts are in that core entry. Returns one result per item; a failed item does not stop the others.",
            "inputSchema":{"type":"object","additionalProperties":false,"properties":{
                "items":{"type":"array","minItems":1,"maxItems":super::archive::MAX_ITEMS,"items":{"type":"object","additionalProperties":false,"properties":{
                    "path":path,
                    "category":categories(true),
                    "reason":{"type":"string","minLength":1,"maxLength":4000},
                    "folded_into":path
                },"required":["path","category","reason"]}}
            },"required":["items"]},
            "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false}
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
            "name":"lorekeeper_index", "description":"Every Ledger entry as one row; column names are in columns. opens excludes the entry's filers and the Lorekeeper; top3_hits counts sessions that saw it among a search's first 3 results. work_list is your batch in full detail. folder returns that folder's rows in full detail; due_only keeps due rows. Dates are YYYY-MM-DD; null means none.",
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
    let usage = super::usage::Usage::load(root)?;
    let (today, rows) = super::index::load(root, &ledger, &usage)?;
    let batch = super::drain::load(root)?
        .filter(|d| d.run_id.as_deref() == Some(run_id))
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

fn archive(saved: &super::session::Saved, args: &Value) -> anyhow::Result<(String, Option<Value>)> {
    anyhow::ensure!(
        saved.mode == super::Mode::Live,
        "lorekeeper_archive is only available to LIVE runs"
    );
    let request: super::archive::Request = serde_json::from_value(args.clone())?;
    let paths = super::session::Paths::from_env()?;
    let results = super::archive::archive(
        &paths.ledger,
        &super::archive::root(&paths.agents),
        &saved.run_id,
        request.items,
        crate::control::server::now_ms(),
    )?;
    let failed: Vec<_> = results
        .iter()
        .filter_map(|r| Some(format!("\n{}: {}", r.path, r.error.as_ref()?)))
        .collect();
    Ok((
        format!(
            "Archived {} of {}.{}",
            results.len() - failed.len(),
            results.len(),
            if failed.is_empty() {
                String::new()
            } else {
                format!(" Failed:{}", failed.concat())
            }
        ),
        Some(json!({"results": results})),
    ))
}

pub fn call(origin: &Origin, name: &str, args: &Value) -> Option<ToolOutput> {
    if !matches!(
        name,
        "lorekeeper_report" | "lorekeeper_lookup" | "lorekeeper_index" | "lorekeeper_archive"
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
        match name {
            "lorekeeper_report" => {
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
                let counts = saved.report.counts();
                Ok((
                    format!(
                        "Report saved. {counts}. Call finish_session now with approval: trivial, then stop."
                    ),
                    Some(json!({"run_id": saved.run_id, "counts": counts})),
                ))
            }
            "lorekeeper_index" => Ok((index(&root, &saved.run_id, args)?, None)),
            "lorekeeper_archive" => archive(&saved, args),
            _ => Ok((lookup(args)?, None)),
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
    fn archiving_is_refused_to_a_dry_run_before_touching_any_folder() {
        let saved = super::super::session::Saved {
            run_id: "1".into(),
            handle: Some("terminal".into()),
            mode: super::super::Mode::DryRun,
            snapshot: "/archive/snapshot".into(),
            started_ms: 1,
        };
        let args =
            json!({"items": [{"path": "repo/a.md", "category": "unused", "reason": "Idle"}]});
        let error = archive(&saved, &args).unwrap_err();
        assert!(error.to_string().contains("LIVE runs"), "{error}");
    }

    #[test]
    fn the_lorekeeper_cannot_read_github_files() {
        let error =
            lookup(&json!({"op": "gh_file", "repo": "acme/web", "path": "README.md"})).unwrap_err();
        assert!(error.to_string().contains("fact-finder read"), "{error}");
    }
}
