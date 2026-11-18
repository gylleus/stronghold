//! Reads a Claude transcript or a Codex rollout: in one pass, the facts a ghost keeps (when it
//! ran, where, the kickoff, its last words, and the PRs, beads and Ledger notes it touched), or
//! each message said. Text comes back unscrubbed.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

use super::manifest::Agent;
use crate::review::pr::PrRef;

/// Most links of each kind kept per session.
const MAX_LINKS: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// Claude's `entrypoint`: `cli` for an interactive session.
    pub entrypoint: Option<String>,
    pub first_ts: Option<String>,
    pub last_ts: Option<String>,
    pub cwd: Option<String>,
    pub version: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The first message a person (or the dispatching coordinator) wrote.
    pub kickoff: Option<String>,
    /// The last assistant text.
    pub last_words: Option<String>,
    pub prs: Vec<String>,
    pub beads: Vec<String>,
    pub ledger_notes: Vec<String>,
    pub forked_from: Option<String>,
}

/// Something a person or the dwarf said, without tool calls or their output.
#[derive(Debug)]
pub(crate) enum Said {
    /// A message a person (or the dispatching coordinator) wrote.
    Person(String),
    /// The dwarf's own text.
    Dwarf(String),
}

/// Calls `f` for each message in a transcript of `agent`, in order, trimmed and never empty.
pub(crate) fn each_said(
    reader: impl BufRead,
    agent: Agent,
    mut f: impl FnMut(Said),
) -> io::Result<()> {
    each_record(reader, |r| {
        if let Some(said) = said_record(r, agent) {
            f(said);
        }
    })
}

pub(crate) fn said_record(record: &Value, agent: Agent) -> Option<Said> {
    match agent {
        Agent::Claude => claude_said(record),
        Agent::Codex => codex_said(record),
        Agent::Unknown => None,
    }
}

/// What a person or the dwarf said in a Claude record; subagents' records don't count.
fn claude_said(r: &Value) -> Option<Said> {
    if flag(r, "isSidechain") {
        return None;
    }
    let content = &r["message"]["content"];
    let said = match str_at(r, "type") {
        Some("user") if !flag(r, "isMeta") && !flag(r, "isCompactSummary") => {
            Said::Person(user_text(content)?)
        }
        Some("assistant") => Said::Dwarf(joined_text(blocks(content), "text")),
        _ => return None,
    };
    said.nonempty()
}

/// What a person or the dwarf said in a Codex rollout record.
fn codex_said(r: &Value) -> Option<Said> {
    let p = &r["payload"];
    let said = match (str_at(r, "type"), str_at(p, "type")) {
        (Some("event_msg"), Some("user_message")) => Said::Person(str_at(p, "message")?.into()),
        (Some("event_msg"), Some("agent_message")) => Said::Dwarf(str_at(p, "message")?.into()),
        (Some("event_msg"), Some("item_completed")) => {
            let item = &p["item"];
            let text = joined_text(blocks(&item["content"]), "text");
            match str_at(item, "type") {
                Some("UserMessage") => Said::Person(text),
                Some("AgentMessage") => Said::Dwarf(text),
                _ => return None,
            }
        }
        _ => return None,
    };
    said.nonempty()
}

impl Said {
    /// Trimmed, or `None` when nothing is left.
    fn nonempty(self) -> Option<Self> {
        let keep = |text: String| {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        match self {
            Self::Person(text) => keep(text).map(Self::Person),
            Self::Dwarf(text) => keep(text).map(Self::Dwarf),
        }
    }
}

fn blocks(content: &Value) -> &[Value] {
    content.as_array().map(Vec::as_slice).unwrap_or_default()
}

impl Facts {
    /// Reads a Claude transcript.
    pub fn claude(path: &Path) -> io::Result<Self> {
        let mut facts = Self::default();
        each_record(BufReader::new(File::open(path)?), |r| {
            facts.claude_record(r)
        })?;
        Ok(facts)
    }

    /// Reads a Codex rollout.
    pub fn codex(path: &Path) -> io::Result<Self> {
        let mut facts = Self::default();
        each_record(BufReader::new(File::open(path)?), |r| facts.codex_record(r))?;
        Ok(facts)
    }

    fn said(&mut self, said: Option<Said>) {
        match said {
            Some(Said::Person(text)) => set_once(&mut self.kickoff, Some(&text)),
            Some(Said::Dwarf(text)) => {
                self.links_in(&text);
                self.last_words = Some(text);
            }
            None => {}
        }
    }

    fn claude_record(&mut self, r: &Value) {
        self.timestamp(r);
        set_once(&mut self.cwd, str_at(r, "cwd"));
        set_once(&mut self.version, str_at(r, "version"));
        set_once(&mut self.entrypoint, str_at(r, "entrypoint"));
        self.said(claude_said(r));
        if flag(r, "isSidechain") || str_at(r, "type") != Some("assistant") {
            return;
        }
        if let Some(model) = str_at(&r["message"], "model") {
            self.model = Some(model.to_owned());
        }
        if let Some(effort) = str_at(r, "effort") {
            self.effort = Some(effort.to_owned());
        }
        for block in blocks(&r["message"]["content"])
            .iter()
            .filter(|b| b["type"] == "tool_use")
        {
            let name = str_at(block, "name").unwrap_or_default();
            self.tool_call(name, &block["input"]);
        }
    }

    fn codex_record(&mut self, r: &Value) {
        self.timestamp(r);
        self.said(codex_said(r));
        let p = &r["payload"];
        match (str_at(r, "type"), str_at(p, "type")) {
            (Some("session_meta"), _) => {
                set_once(&mut self.cwd, str_at(p, "cwd"));
                set_once(&mut self.version, str_at(p, "cli_version"));
                set_once(&mut self.forked_from, str_at(p, "forked_from_id"));
            }
            (Some("turn_context"), _) => {
                if let Some(model) = str_at(p, "model") {
                    self.model = Some(model.to_owned());
                }
                if let Some(effort) = str_at(p, "effort") {
                    self.effort = Some(effort.to_owned());
                }
            }
            (Some("event_msg"), Some("item_completed")) => self.codex_tool(&p["item"]),
            _ => {}
        }
    }

    fn codex_tool(&mut self, item: &Value) {
        match str_at(item, "type") {
            Some("McpToolCall") => {
                let tool = str_at(item, "tool").unwrap_or_default();
                self.tool_call(tool, &item["arguments"]);
            }
            Some("CommandExecution") => {
                // `["/bin/zsh", "-lc", <script>]`: the script is last.
                let command = match &item["command"] {
                    Value::Array(parts) => parts.last().and_then(Value::as_str),
                    other => other.as_str(),
                };
                self.command(command.unwrap_or_default());
            }
            _ => {}
        }
    }

    fn timestamp(&mut self, r: &Value) {
        if let Some(ts) = str_at(r, "timestamp") {
            set_once(&mut self.first_ts, Some(ts));
            self.last_ts = Some(ts.to_owned());
        }
    }

    /// A tool call by name (`mcp__ledger__write_note` for Claude, `write_note` for Codex).
    fn tool_call(&mut self, name: &str, input: &Value) {
        let tool = name.rsplit("__").next().unwrap_or(name);
        let note = match tool {
            "write_note" => str_at(input, "title"),
            "edit_note" => str_at(input, "identifier"),
            _ => None,
        };
        if let Some(note) = note {
            push_unique(&mut self.ledger_notes, note.trim());
        }
        if tool == "Bash"
            && let Some(command) = str_at(input, "command")
        {
            self.command(command);
        }
        // Only link fields: a tool's other input (a file being written) quotes anything.
        let urls = input.as_object().into_iter().flatten();
        for (_, url) in urls.filter(|(k, _)| *k == "url" || k.ends_with("_url")) {
            if let Some(url) = url.as_str() {
                self.links_in(url);
            }
        }
    }

    /// Bead ids after `bd update` or `bd close`.
    fn command(&mut self, command: &str) {
        let spaced: String = command
            .chars()
            .map(|c| if ";|&()\n".contains(c) { ' ' } else { c })
            .collect();
        let tokens: Vec<&str> = spaced
            .split_whitespace()
            .map(|t| t.trim_matches(['"', '\'']))
            .collect();
        for (i, token) in tokens.iter().enumerate() {
            let is_bd = *token == "bd" || token.ends_with("/bd");
            if !is_bd || !matches!(tokens.get(i + 1), Some(&"update" | &"close")) {
                continue;
            }
            for id in tokens[i + 2..].iter().take_while(|t| is_bead_id(t)) {
                push_unique(&mut self.beads, id);
            }
        }
    }

    fn links_in(&mut self, text: &str) {
        if !text.contains("github.com/") {
            return;
        }
        let words = text.split(|c: char| c.is_whitespace() || "\"'<>()[]{}|,`\\".contains(c));
        for pr in words
            .filter(|w| w.contains("/pull/"))
            .filter_map(PrRef::parse)
        {
            push_unique(&mut self.prs, &pr.url());
        }
    }
}

/// Calls `f` for each JSON line; a torn or foreign line is skipped.
fn each_record(mut reader: impl BufRead, mut f: impl FnMut(&Value)) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if let Ok(record) = serde_json::from_slice::<Value>(&line) {
            f(&record);
        }
    }
}

/// Text a person typed: a string, or text blocks without tool results. Slash commands, local
/// command output and injected reminders don't count.
fn user_text(content: &Value) -> Option<String> {
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) if !blocks.iter().any(|b| b["type"] == "tool_result") => {
            joined_text(blocks, "text")
        }
        _ => return None,
    };
    let text = text.trim();
    const MACHINE: [&str; 6] = [
        "<command-",
        "<local-command",
        "<bash-",
        "<system-reminder>",
        "<task-notification>",
        "Caveat:",
    ];
    (!text.is_empty() && !MACHINE.iter().any(|p| text.starts_with(p))).then(|| text.to_owned())
}

/// The `text` of every block whose type is `kind` (any case: Codex says `Text`), one per
/// paragraph.
fn joined_text(blocks: &[Value], kind: &str) -> String {
    blocks
        .iter()
        .filter(|b| str_at(b, "type").is_some_and(|t| t.eq_ignore_ascii_case(kind)))
        .filter_map(|b| str_at(b, "text"))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `prefix-id` with optional `.n` children, such as `myr-yukl.1`.
fn is_bead_id(token: &str) -> bool {
    let Some((prefix, rest)) = token.split_once('-') else {
        return false;
    };
    let lower_alnum = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    prefix.starts_with(|c: char| c.is_ascii_lowercase())
        && prefix.chars().all(lower_alnum)
        && !rest.is_empty()
        && rest
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(lower_alnum))
}

fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn set_once(slot: &mut Option<String>, value: Option<&str>) {
    if slot.is_none() {
        *slot = value.map(str::to_owned);
    }
}

/// Adds `item` unless it is empty, already there, or the list is full.
fn push_unique(list: &mut Vec<String>, item: &str) {
    if !item.is_empty() && list.len() < MAX_LINKS && !list.iter().any(|i| i == item) {
        list.push(item.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bead_ids_after_update_and_close_only() {
        let mut facts = Facts::default();
        facts.command("cd x && /opt/homebrew/bin/bd update app-k3.2 --claim; bd show app-zz");
        facts.command("bd close app-a1 app-b2 --reason=\"done\" | tail -1");
        facts.command("echo bd update Not-An-Id");
        assert_eq!(facts.beads, ["app-k3.2", "app-a1", "app-b2"]);
    }

    #[test]
    fn tool_links_come_from_url_fields_only() {
        let mut facts = Facts::default();
        let pr = "https://github.com/acme/shop/pull/9";
        facts.tool_call(
            "mcp__stronghold__mark_pr_ready",
            &serde_json::json!({"pr_url": pr}),
        );
        facts.tool_call(
            "Write",
            &serde_json::json!({"content": "see https://github.com/acme/shop/pull/1"}),
        );
        assert_eq!(facts.prs, [pr]);
    }

    #[test]
    fn pr_links_are_normalised_and_deduplicated() {
        let mut facts = Facts::default();
        facts.links_in(
            "Opened (https://github.com/acme/shop/pull/7/files) and \
             https://github.com/acme/shop/pull/7, see github.com/acme/shop/issues/3",
        );
        assert_eq!(facts.prs, ["https://github.com/acme/shop/pull/7"]);
    }
}
