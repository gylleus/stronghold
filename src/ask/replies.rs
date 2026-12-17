//! Evidence for a reply outside Stronghold. A provider "user" row alone is not
//! evidence: both CLIs echo injected terminal input as if it had been typed.
//! Only inspect conversations with a pending question, off the UI thread.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use crate::agent_reports::Report;
use crate::claude::ClaudeData;
use crate::claude::subagents::{Tail, tail_file};
use crate::graveyard::{
    Agent,
    transcript::{Said, said_record},
};
use crate::orca::{Terminal, parse_timestamp_ms};
use serde_json::Value;

/// Err on the side of another look. A follow-up question, a partial answer
/// to several questions, and a new assignment are not a decision.
pub(crate) fn decision(question: &str, text: &str) -> bool {
    let text = text.trim().to_lowercase();
    if question.matches('?').count() > 1
        || text.contains(['?', '？'])
        || text.is_empty()
        || text.starts_with(['/', '!', '<'])
    {
        return false;
    }
    let full = text.trim_end_matches(['.', '!']).trim();
    let first = full.split(['.', '!', '\n']).next().unwrap_or("").trim();
    if full
        .split(|c: char| !c.is_alphabetic())
        .any(|w| matches!(w, "but" | "wait" | "unless" | "instead" | "maybe"))
    {
        return false;
    }
    let words = || {
        question
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
    };
    let menu = words().any(|w| w == "B") && words().any(|w| w == "A");
    if matches!(
        full,
        "yes"
            | "no"
            | "yep"
            | "nope"
            | "yes, please"
            | "yes please"
            | "yes, go ahead"
            | "yes go ahead"
            | "no thanks"
            | "no, thanks"
    ) {
        return !menu
            && !words().any(|w| {
                matches!(
                    w.to_lowercase().as_str(),
                    "which" | "when" | "where" | "who" | "what" | "pick" | "choose"
                )
            });
    }
    if matches!(
        full,
        "approved"
            | "go ahead"
            | "do it"
            | "gogogo"
            | "go for it"
            | "ship it"
            | "skip it"
            | "don't"
            | "proceed"
    ) {
        return !menu;
    }
    let choice = [
        "i think i prefer ",
        "i prefer ",
        "i choose ",
        "let's go with ",
        "go with ",
        "choose ",
        "pick ",
        "use ",
        "option ",
    ]
    .iter()
    .find_map(|prefix| first.strip_prefix(prefix))
    .unwrap_or(first);
    let choice = choice.strip_prefix("option ").unwrap_or(choice);
    // Only a choice actually offered in the question. A standalone "A" in
    // "a build" is not a menu option.
    if choice.len() == 1 {
        if choice.as_bytes()[0].is_ascii_digit() {
            return question.lines().any(|line| {
                line.trim_start()
                    .strip_prefix(choice)
                    .is_some_and(|rest| rest.starts_with(['.', ')', ':']))
            });
        }
        return menu && words().any(|w| w == choice.to_uppercase());
    }
    // A named alternative like "Postgres" or "use SQLite".
    if choice.chars().count() < 3 {
        return false;
    }
    let options: Vec<_> = words().collect();
    options.windows(3).any(|w| {
        w[1].eq_ignore_ascii_case("or")
            && (w[0].eq_ignore_ascii_case(choice) || w[2].eq_ignore_ascii_case(choice))
    }) || (choice != first && options.iter().any(|w| w.eq_ignore_ascii_case(choice)))
}

/// Only strip a relay on the trusted control path, never on a transcript row.
pub(crate) fn relay(text: &str) -> &str {
    ["Karl says: ", "Karl chose ", "Karl: ", "Karl's answer: "]
        .iter()
        .find_map(|prefix| text.trim().strip_prefix(prefix))
        .unwrap_or(text)
}

pub(crate) fn fingerprint(text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(text.trim().to_lowercase()))
}

fn prompt(record: &Value, agent: Agent) -> Option<String> {
    let Said::Person(text) = said_record(record, agent)? else {
        return None;
    };
    for source in [
        record,
        &record["payload"],
        &record["payload"]["item"],
        &record["message"],
    ] {
        if ["/from/kind", "/origin/kind"].iter().any(|p| {
            source
                .pointer(p)
                .and_then(Value::as_str)
                .is_some_and(|k| k != "human")
        }) || crate::chat::agent_traffic::is_agent_traffic(source, &text)
        {
            return None;
        }
    }
    if record["promptSource"]
        .as_str()
        .is_some_and(|s| s != "typed")
        || record["turnOrigin"].as_str().is_some_and(|s| s != "human")
        || record["isSidechain"] == true
        || record["isMeta"] == true
    {
        return None;
    }
    Some(text)
}

#[derive(Default)]
struct Conversation {
    path: PathBuf,
    tail: Tail,
    saw_question: bool,
    answer: bool,
    excluded: usize,
}

impl Conversation {
    fn scan(&mut self, report: &Report, agent: Agent, forwarded: impl Fn(i64) -> bool) {
        if std::fs::metadata(&self.path).is_ok_and(|m| m.len() < self.tail.offset) {
            self.tail = Tail::default();
            self.saw_question = false;
            self.answer = false;
        }
        tail_file(&self.path, &mut self.tail, |line| {
            // Tool results can be very large. Only decode the report call
            // until it matches, then look for provider user events.
            let relevant = if self.saw_question {
                line.contains("\"user\"")
                    || line.contains("\"UserMessage\"")
                    || line.contains("\"user_message\"")
            } else {
                line.contains("report_to_karl") || line.contains("ask_user")
            };
            if self.answer || !relevant {
                return;
            }
            let Ok(r) = serde_json::from_str::<Value>(line) else {
                return;
            };
            let Some(at) = r["timestamp"].as_str().and_then(parse_timestamp_ms) else {
                return;
            };
            // Requiring the actual question in this conversation also excludes
            // older sessions in a reused workspace, even if the mapping is unique.
            if !self.saw_question {
                if at.abs_diff(report.at_ms) <= 60_000 && asked(&r, report) {
                    self.saw_question = true;
                }
                return;
            }
            if at > report.at_ms
                && !forwarded(at)
                && prompt(&r, agent).is_some_and(|text| {
                    decision(&report.summary, &text)
                        && !report.agent_inputs.contains(&fingerprint(&text))
                })
            {
                self.answer = true;
            }
        });
    }
}

fn asked(record: &Value, report: &Report) -> bool {
    let (tool, field) = if report.from_ask {
        ("ask_user", "question")
    } else {
        ("report_to_karl", "summary")
    };
    let matches = |call: &Value| {
        if call["name"]
            .as_str()
            .is_none_or(|name| name.rsplit("__").next() != Some(tool))
        {
            return false;
        }
        let args = call["arguments"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        args.as_ref().unwrap_or(&call["input"])[field]
            .as_str()
            .is_some_and(|s| s.trim() == report.summary)
    };
    match record["type"].as_str() {
        Some("assistant") if record["isSidechain"] != true => record["message"]["content"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "tool_use" && matches(b))),
        Some("response_item") => {
            let item = &record["payload"];
            // Code-mode Codex can call Stronghold through a shell wrapper.
            (item["type"] == "function_call" && matches(item))
                || (item["type"] == "custom_tool_call"
                    && item["input"].as_str().is_some_and(|s| {
                        let code = s
                            .replace("\\`", "`")
                            .replace("\\\"", "\"")
                            .replace("\\'", "'");
                        code.contains(tool)
                            && report.summary.lines().all(|line| code.contains(line))
                    }))
        }
        _ => false,
    }
}

#[derive(Default)]
pub(crate) struct Tracker {
    scans: HashMap<String, Conversation>,
}

impl Tracker {
    pub(crate) fn refresh(
        &mut self,
        data: &ClaudeData,
        reports: &[Report],
    ) -> BTreeMap<String, (String, usize)> {
        let mut keep = HashSet::new();
        let mut answered = BTreeMap::new();
        let questions = reports
            .iter()
            .filter(|r| r.kind == "question" && !r.acknowledged && r.envoy.is_none());
        for r in questions.clone() {
            let Some(h) = handle(r) else { continue };
            if questions
                .clone()
                .any(|other| other.id != r.id && handle(other) == Some(h))
            {
                continue;
            }
            let Some(path) = data.prompt_conversation_path(h) else {
                continue;
            };
            let agent = if data.codex.contains_key(h) {
                Agent::Codex
            } else {
                Agent::Claude
            };
            keep.insert(r.id.as_str());
            let scan = self.scans.entry(r.id.clone()).or_default();
            if scan.path != path || scan.excluded != r.agent_inputs.len() {
                *scan = Conversation {
                    path: path.to_owned(),
                    excluded: r.agent_inputs.len(),
                    ..Default::default()
                };
            }
            scan.scan(r, agent, |at| {
                data.forwards.values().flatten().any(|f| {
                    f.target == h && f.at_ms.is_some_and(|sent| sent.abs_diff(at) < 60_000)
                })
            });
            if scan.answer {
                answered.insert(r.id.clone(), (h.to_owned(), scan.excluded));
            }
        }
        self.scans.retain(|id, _| keep.contains(id.as_str()));
        answered
    }
}

pub(crate) fn handle(report: &Report) -> Option<&str> {
    report
        .origin
        .terminal_handle
        .as_deref()
        .or_else(|| report.node_id.strip_prefix("term:"))
}

pub(crate) fn confirmed(data: &ClaudeData, terminal: &Terminal, report: &Report) -> bool {
    data.answers
        .get(&report.id)
        .is_some_and(|(handle, excluded)| {
            handle == &terminal.handle && *excluded == report.agent_inputs.len()
        })
        && terminal.connected
        && data.identity_terminals.iter().any(|t| {
            t.handle == terminal.handle
                && t.pty_id == terminal.pty_id
                && t.incarnation_id == terminal.incarnation_id
                && t.effective_identity() == terminal.effective_identity()
        })
}

#[cfg(test)]
mod tests;
