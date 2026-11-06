//! The only stronghold tools a fact-finder's MCP process serves: fixed read operations.

use crate::envoy::channel::EventKind;
use crate::envoy::session::secret_path;
use crate::envoy::slack::{SlackIo, is_member_id, validate_conversation, validate_ts};
use crate::lorekeeper::lookup::Lookup;
use crate::mcp::tools::ToolOutput;
use serde_json::{Value, json};
use std::path::Path;

const MAX_MESSAGES: usize = 200;
const HISTORY_DAYS: i64 = 7;

pub fn definitions() -> Vec<Value> {
    let string = json!({"type": "string", "maxLength": 2000});
    vec![
        json!({
            "name": "fact_lookup",
            "description": "Read code or pull-request evidence through fixed git or GitHub operations. repo is owner/name for pr_view, pr_list and gh_file (the configured owner only), or a bare Orca repository name or absolute worktree root under ~/repo or ~/orca/workspaces for git_log, git_show and git_grep, which read the clone's default branch as of its last fetch. gh_file reads one file at GitHub's default branch now; its first output line names what it read. git_grep searches literal text. git_log dates are author dates in UTC. Output is capped at 256 KiB.",
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {
                "op": {"type": "string", "enum": ["pr_view", "pr_list", "git_log", "git_show", "git_grep", "gh_file"]},
                "repo": string,
                "number": {"type": "integer", "minimum": 1, "description": "pr_view only"},
                "search": {"type": "string", "maxLength": 2000, "description": "pr_list only, required: GitHub search syntax, e.g. merged:>=<ISO time>"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 50, "description": "git_log only"},
                "path": {"type": "string", "maxLength": 2000, "description": "required for git_show and gh_file; optional for git_log and git_grep"},
                "pattern": {"type": "string", "maxLength": 2000, "description": "git_grep only, required: one literal string"},
            }, "required": ["op", "repo"]},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true},
        }),
        json!({
            "name": "fact_slack",
            "description": "Read Slack: conversations.history (channel, oldest?, latest?) returns at most 200 messages from the last 7 days, conversations.replies (channel, ts) at most 200 of one thread; conversations.info (channel), bots.info (bot) and users.info (user) return a few public fields. Only the asking conversation and public owned channels can be read.",
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {
                "method": {"type": "string", "enum": ["conversations.replies", "conversations.history", "conversations.info", "bots.info", "users.info"]},
                "channel": string, "ts": string, "oldest": string, "latest": string,
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_MESSAGES}, "bot": string, "user": string,
            }, "required": ["method"]},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true},
        }),
    ]
}

pub fn call(
    data_dir: &Path,
    run: &str,
    name: &str,
    args: &Value,
    slack: &mut dyn SlackIo,
    now_ms: i64,
) -> ToolOutput {
    let job = || super::store::running(data_dir, run);
    let result = match name {
        "fact_lookup" => {
            job().and_then(|j| lookup(&j.github_owner, args).map(|t| (t, Value::Null)))
        }
        "fact_slack" => job()
            .and_then(|j| read_slack(&j, args, slack, now_ms))
            .map(|v| (serde_json::to_string_pretty(&v).unwrap_or_default(), v)),
        _ => Err("This session is restricted to fact-finder reads".into()),
    };
    match result {
        Ok((text, structured)) => ToolOutput::ok(text, structured),
        Err(text) => ToolOutput::error(text),
    }
}

fn lookup(owner: &str, args: &Value) -> Result<String, String> {
    let request: Lookup = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
    let owner_repo = |repo: &str| {
        let ok = !owner.is_empty()
            && repo
                .split_once('/')
                .is_some_and(|(o, _)| o.eq_ignore_ascii_case(owner));
        if ok {
            Ok(())
        } else if owner.is_empty() {
            Err("GitHub reads need the GitHub owner setting".to_owned())
        } else {
            Err(format!("GitHub reads take repo as {owner}/<name>"))
        }
    };
    match &request {
        Lookup::GitFetch { .. } => return Err("git_fetch changes refs; it is not a read".into()),
        Lookup::PrView { repo, .. } => owner_repo(repo)?,
        Lookup::PrList { repo, search } => {
            owner_repo(repo)?;
            let lower = search.to_ascii_lowercase();
            if ["repo:", "org:", "user:", "owner:"]
                .iter()
                .any(|q| lower.contains(q))
            {
                return Err("search must not name another repository or owner".into());
            }
        }
        Lookup::GitShow { path, .. } if secret_path(path) => {
            return Err("that path may hold secrets".into());
        }
        Lookup::GhFile { repo, path } => {
            owner_repo(repo)?;
            if secret_path(path) {
                return Err("that path may hold secrets".into());
            }
        }
        _ => {}
    }
    let grep = matches!(request, Lookup::GitGrep { .. });
    let output = crate::lorekeeper::lookup::execute(request).map_err(|e| format!("{e:#}"))?;
    Ok(if grep {
        without_secret_files(&output)
    } else {
        output
    })
}

/// `git grep` lines are `<ref>:<path>:<line>:<text>`; matches in secret-shaped files go.
fn without_secret_files(output: &str) -> String {
    output
        .lines()
        .filter(|line| line.split(':').nth(1).is_none_or(|path| !secret_path(path)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn read_slack(
    job: &super::Job,
    args: &Value,
    slack: &mut dyn SlackIo,
    now_ms: i64,
) -> Result<Value, String> {
    let get = |key: &str| args[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    let channel = || -> Result<String, String> {
        let channel = get("channel").ok_or("channel is required")?;
        validate_conversation(channel)?;
        Ok(channel.to_owned())
    };
    let method = get("method").ok_or("method is required")?;
    match method {
        "conversations.replies" | "conversations.history" => {
            let channel = channel()?;
            readable(job, &channel, slack)?;
            let limit = args["limit"]
                .as_u64()
                .map_or(MAX_MESSAGES, |n| n as usize)
                .min(MAX_MESSAGES);
            let oldest_s = now_ms / 1000 - HISTORY_DAYS * 86_400;
            let mut params: Vec<(&str, String)> = vec![("channel", channel.clone())];
            let kind = if method == "conversations.replies" {
                let ts = get("ts").ok_or("ts is required")?;
                validate_ts(ts)?;
                params.push(("ts", ts.into()));
                EventKind::ThreadReply
            } else {
                let oldest = match get("oldest") {
                    Some(ts) => {
                        validate_ts(ts)?;
                        (crate::envoy::inbox::timestamp_us(ts).unwrap_or(0) / 1_000_000)
                            .max(oldest_s)
                    }
                    None => oldest_s,
                };
                params.push(("oldest", format!("{oldest}.000000")));
                if let Some(ts) = get("latest") {
                    validate_ts(ts)?;
                    params.push(("latest", ts.into()));
                }
                EventKind::AgentComms
            };
            let mut messages = Vec::new();
            let mut cursor = String::new();
            while messages.len() < limit {
                let mut page = params.clone();
                page.push(("limit", (limit - messages.len()).min(100).to_string()));
                if !cursor.is_empty() {
                    page.push(("cursor", cursor.clone()));
                }
                let value = slack.api(method, &page)?;
                for m in value["messages"].as_array().into_iter().flatten() {
                    if messages.len() >= limit {
                        break;
                    }
                    let e = crate::envoy::slack::event(m, &channel, kind)?;
                    let old = kind == EventKind::AgentComms
                        && crate::envoy::inbox::timestamp_us(&e.ts)
                            .is_some_and(|us| us / 1_000_000 < oldest_s);
                    if !old {
                        messages.push(json!({"ts": e.ts, "thread_ts": e.thread_ts, "user": e.user, "user_name": e.user_name, "text": e.text}));
                    }
                }
                cursor = value["response_metadata"]["next_cursor"]
                    .as_str()
                    .unwrap_or_default()
                    .into();
                if cursor.is_empty() {
                    break;
                }
            }
            Ok(json!({"channel": channel, "messages": messages}))
        }
        "conversations.info" => {
            let channel = channel()?;
            let info = match readable(job, &channel, slack)? {
                Some(info) => info,
                None => slack.api("conversations.info", &[("channel", channel)])?,
            };
            let c = &info["channel"];
            Ok(
                json!({"id": c["id"], "name": c["name"], "is_private": c["is_private"], "topic": c["topic"]["value"], "purpose": c["purpose"]["value"]}),
            )
        }
        "bots.info" => {
            let bot = get("bot")
                .filter(|b| b.starts_with('B') && b.bytes().all(|c| c.is_ascii_alphanumeric()))
                .ok_or("bot must be a Slack bot id")?;
            let b = &slack.api("bots.info", &[("bot", bot.into())])?["bot"];
            Ok(json!({"id": b["id"], "name": b["name"], "app_id": b["app_id"]}))
        }
        "users.info" => {
            let user = get("user")
                .filter(|u| is_member_id(u))
                .ok_or("user must be a Slack member id")?;
            let u = &slack.api("users.info", &[("user", user.into())])?["user"];
            Ok(
                json!({"id": u["id"], "name": u["name"], "real_name": u["real_name"], "is_bot": u["is_bot"], "deleted": u["deleted"], "tz": u["tz"]}),
            )
        }
        _ => Err("unsupported Slack method".into()),
    }
}

/// The asking conversation, or an owned channel Slack reports public.
/// `None` for the asking conversation; for a public owned channel, the `conversations.info` the
/// check fetched.
fn readable(
    job: &super::Job,
    channel: &str,
    slack: &mut dyn SlackIo,
) -> Result<Option<Value>, String> {
    if channel == job.conversation {
        return Ok(None);
    }
    if !job.allowed_conversations.iter().any(|c| c == channel) {
        return Err("only the asking conversation and owned channels can be read".into());
    }
    let info = slack.api("conversations.info", &[("channel", channel.into())])?;
    let c = &info["channel"];
    if c["is_private"] != false || c["is_im"] == true || c["is_mpim"] == true {
        return Err("owned channel is not public".into());
    }
    Ok(Some(info))
}

#[cfg(test)]
#[path = "helper_tests.rs"]
mod tests;
