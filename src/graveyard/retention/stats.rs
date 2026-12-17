//! Count the graveyard's own gzipped copies in memory, never the originals.
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{Result, ensure};
use flate2::read::GzDecoder;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::claude::{Usage, usage::parse_usage};
use crate::codex::usage::FileState;
use crate::graveyard::{Agent, ArchiveStats, Manifest, Role, SoulFile, store};
use crate::spend::pricing::Estimate;

pub(super) fn count(dir: &Path, m: &Manifest) -> Result<ArchiveStats> {
    if !m.soul_kept {
        return Ok(ArchiveStats::default());
    }
    let mut usage = Usage::default();
    let mut messages = HashSet::new();
    let mut calls = 0;
    let mut seen = false;
    for session in m.sessions.iter().filter(|s| s.role != Role::Lineage) {
        ensure!(session.agent == m.agent && m.agent != Agent::Unknown);
        let subagents = session.companions.iter().filter(|f| {
            f.ghost_path.contains("/subagents/") && f.ghost_path.ends_with(".jsonl.gz")
        });
        for file in std::iter::once(&session.file).chain(subagents) {
            let mut rollout = FileState::default();
            let mut response_calls = 0;
            let mut completed = 0;
            read(dir, file, |line| {
                seen = true;
                if m.agent == Agent::Claude {
                    if let Some((id, model, tokens)) = parse_usage(line)
                        && messages.insert(id)
                    {
                        usage.tokens.add(&tokens);
                        usage.by_model.entry(model).or_default().add(&tokens);
                    }
                    if line.contains("\"tool_use\"") {
                        let record: Value = serde_json::from_str(line)?;
                        if record["type"] == "assistant"
                            && let Some(blocks) = record["message"]["content"].as_array()
                        {
                            calls +=
                                blocks.iter().filter(|b| b["type"] == "tool_use").count() as u64;
                        }
                    }
                } else {
                    rollout.record(line);
                    if line.contains("\"item_completed\"") {
                        let record: Value = serde_json::from_str(line)?;
                        if record["type"] == "event_msg"
                            && record["payload"]["type"] == "item_completed"
                            && matches!(
                                record["payload"]["item"]["type"].as_str(),
                                Some(
                                    "CommandExecution"
                                        | "McpToolCall"
                                        | "FileChange"
                                        | "WebSearch"
                                        | "DynamicToolCall"
                                )
                            )
                        {
                            completed += 1;
                        }
                    }
                    if line.contains("\"response_item\"") && line.contains("_call\"") {
                        let record: Value = serde_json::from_str(line)?;
                        if record["type"] == "response_item"
                            && matches!(
                                record["payload"]["type"].as_str(),
                                Some(
                                    "function_call"
                                        | "custom_tool_call"
                                        | "web_search_call"
                                        | "local_shell_call"
                                        | "image_generation_call"
                                        | "tool_search_call"
                                )
                            )
                        {
                            response_calls += 1;
                        }
                    }
                }
                Ok(())
            })?;
            // A rollout can describe the same call in both event streams.
            calls += if response_calls > 0 {
                response_calls
            } else {
                completed
            };
            if let Some(totals) = rollout.finish() {
                usage.tokens.add(&totals.tokens);
                for (model, counts) in totals.by_model {
                    usage.by_model.entry(model).or_default().add(&counts);
                }
            }
        }
    }
    ensure!(m.sessions.iter().any(|s| s.role != Role::Lineage));
    let tokens = (!usage.by_model.is_empty()).then_some(usage.tokens);
    let agent = if m.agent == Agent::Claude {
        "Claude"
    } else {
        "Codex"
    };
    let usd: Option<f64> = usage
        .by_model
        .iter()
        .map(|(model, counts)| {
            let cost = Estimate::model(&format!("{agent} / {model}"), counts, 0);
            cost.unpriced_models.is_empty().then_some(cost.usd)
        })
        .sum();
    Ok(ArchiveStats {
        tokens,
        estimated_usd_micros: tokens.and(usd).map(|n| (n * 1e6).round() as u64),
        tool_calls: seen.then_some(calls),
    })
}

fn read(dir: &Path, file: &SoulFile, mut record: impl FnMut(&str) -> Result<()>) -> Result<()> {
    let path = store::inside(dir, &file.ghost_path)?;
    ensure!(path.starts_with(dir.join("soul")) && path.canonicalize()? == path);
    let mut reader = BufReader::new(GzDecoder::new(File::open(path)?));
    let mut hash = Sha256::new();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        hash.update(line.as_bytes());
        if !line.trim().is_empty() {
            record(&line)?;
        }
    }
    ensure!(format!("{:x}", hash.finalize()) == file.sha256);
    Ok(())
}
