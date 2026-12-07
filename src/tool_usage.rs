//! Metadata-only MCP journal. A process-shared lock protects append, rotation and reads.
//! UTC day shards retain at most 31 days and 2 MiB each; truncation is visible to readers.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DAY_MS: i64 = 86_400_000;
const MAX_DAY_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub tool: String,
    pub dwarf: String,
    pub repo: String,
    pub at_ms: i64,
    pub ok: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Journal {
    pub events: Vec<Event>,
    pub started_ms: Option<i64>,
    pub truncated_days: Vec<i64>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Counts {
    pub calls: u64,
    pub errors: u64,
}

impl Counts {
    fn add(&mut self, event: &Event) {
        self.calls += 1;
        self.errors += u64::from(!event.ok);
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Tool {
    pub name: String,
    pub counts: Counts,
    pub dwarves: BTreeMap<String, Counts>,
    pub repos: BTreeMap<String, Counts>,
}

impl Journal {
    pub fn tools(&self, now: i64, days: i64) -> Vec<Tool> {
        let mut tools: BTreeMap<String, Tool> = catalog()
            .iter()
            .cloned()
            .map(|name| {
                (
                    name.clone(),
                    Tool {
                        name,
                        ..Tool::default()
                    },
                )
            })
            .collect();
        let since = now.saturating_sub(days * DAY_MS);
        for event in &self.events {
            if event.at_ms < since || event.at_ms > now {
                continue;
            }
            let tool = tools.entry(event.tool.clone()).or_insert_with(|| Tool {
                name: event.tool.clone(),
                ..Tool::default()
            });
            tool.counts.add(event);
            tool.dwarves
                .entry(event.dwarf.clone())
                .or_default()
                .add(event);
            tool.repos.entry(event.repo.clone()).or_default().add(event);
        }
        let mut tools: Vec<_> = tools.into_values().collect();
        tools.sort_by(|a, b| {
            b.counts
                .calls
                .cmp(&a.counts.calls)
                .then(a.name.cmp(&b.name))
        });
        tools
    }

    pub fn incomplete(&self, now: i64, days: i64) -> bool {
        let since = now.saturating_sub(days * DAY_MS);
        self.started_ms.is_none_or(|start| start > since)
            || self
                .truncated_days
                .iter()
                .any(|day| (day + 1) * DAY_MS > since)
    }
}

pub fn default_dir() -> PathBuf {
    crate::claude::hook::data_dir().join("tool-usage")
}

pub fn catalog() -> &'static BTreeSet<String> {
    static CATALOG: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        crate::mcp::server::tool_definitions()
            .into_iter()
            .chain(crate::envoy::facts::helper::definitions())
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect()
    })
}

/// Do not let an invalid tool name smuggle arbitrary request data into telemetry.
pub fn tool_name(name: Option<&str>) -> String {
    let name = match name {
        Some("fleet_status") => "clan_status",
        Some("ask_karl") => "ask_user",
        Some("tell_queen") => "tell_king",
        Some("queen_inbox") => "king_inbox",
        Some(name) => name,
        None => return "(missing tool name)".into(),
    };
    if catalog().contains(name) {
        name.into()
    } else {
        "(unknown tool)".into()
    }
}

pub fn dwarf(origin: &crate::review::mark::Origin) -> String {
    origin
        .terminal_handle
        .as_deref()
        .map(|id| format!("term:{id}"))
        .or_else(|| origin.pane_key.as_deref().map(|id| format!("pane:{id}")))
        .or_else(|| origin.task_id.as_deref().map(|id| format!("task:{id}")))
        .unwrap_or_else(|| "(unattributed)".into())
}

/// Resolve the common checkout once per MCP process, including linked worktrees.
pub fn repo() -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(&cwd)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|dir| {
            Path::new(dir.trim())
                .parent()
                .map(|p| p.display().to_string())
        })
        .unwrap_or_else(|| cwd.display().to_string())
}

fn lock(root: &Path) -> io::Result<File> {
    fs::create_dir_all(root)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(root.join("journal.lock"))?;
    file.lock()?;
    Ok(file)
}

fn day_file(path: &Path) -> Option<i64> {
    let extension = path.extension()?.to_str()?;
    matches!(extension, "jsonl" | "truncated").then_some(())?;
    path.file_stem()?.to_str()?.parse().ok()
}

pub fn append(root: &Path, event: &Event) -> io::Result<()> {
    append_bounded(root, event, MAX_DAY_BYTES)
}

fn append_bounded(root: &Path, event: &Event, limit: usize) -> io::Result<()> {
    if [&event.tool, &event.dwarf, &event.repo]
        .iter()
        .any(|s| s.len() > 4096)
    {
        return Err(io::Error::other("tool usage metadata exceeds limit"));
    }
    let _lock = lock(root)?;
    let day = event.at_ms.div_euclid(DAY_MS);
    // Keep today's partial day plus the previous thirty for exact rolling windows.
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if day_file(&path).is_some_and(|d| d < day - 30) {
            fs::remove_file(path)?;
        }
    }
    let started = root.join("started");
    if !started.exists() {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(started)?;
        writeln!(file, "{}", event.at_ms)?;
    }
    let path = root.join(format!("{day}.jsonl"));
    let mut line = serde_json::to_vec(event)?;
    line.push(b'\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(&line)?;
    if file.metadata()?.len() > limit as u64 {
        let bytes = fs::read(&path)?;
        let start = bytes.len() - limit / 2;
        let start = bytes[start..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |i| start + i + 1);
        // Mark before trimming: an interrupted rotation must never claim complete counts.
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(root.join(format!("{day}.truncated")))?;
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        temp.write_all(&bytes[start..])?;
        temp.persist(&path).map_err(|e| e.error)?;
    }
    Ok(())
}

pub fn read(root: &Path, now: i64) -> io::Result<Journal> {
    if !root.exists() {
        return Ok(Journal::default());
    }
    let _lock = lock(root)?;
    let mut journal = Journal::default();
    match fs::read_to_string(root.join("started")) {
        Ok(text) => journal.started_ms = Some(text.trim().parse().map_err(io::Error::other)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        let Some(day) = day_file(&path) else { continue };
        if day < now.div_euclid(DAY_MS) - 30 || day > now.div_euclid(DAY_MS) {
            continue;
        }
        if path.extension().is_some_and(|ext| ext == "truncated") {
            journal.truncated_days.push(day);
            continue;
        }
        for line in fs::read_to_string(path)?.lines() {
            // A torn or corrupt record is an explicit read failure, never a false zero.
            journal.events.push(serde_json::from_str(line)?);
        }
    }
    Ok(journal)
}

pub fn definition() -> Value {
    json!({"name":"tool_usage","description":"Read metadata-only Stronghold MCP counts for 1, 7 or 30 days. Includes unused registered tools, recorded caller IDs, repositories, errors and coverage limits. Ledger/CLI/skill calls are not tracked. This query is counted after it returns.",
        "inputSchema":{"type":"object","properties":{"days":{"type":"integer","enum":[1,7,30],"default":7}},"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}})
}

pub fn query(root: &Path, args: &Value, now: i64) -> crate::mcp::tools::ToolOutput {
    let run = || -> Result<Value, String> {
        let days = match args.get("days") {
            None => 7,
            Some(value) => value
                .as_i64()
                .filter(|d| [1, 7, 30].contains(d))
                .ok_or("days must be 1, 7 or 30")?,
        };
        let journal = read(root, now).map_err(|e| e.to_string())?;
        Ok(
            json!({"days":days,"started_ms":journal.started_ms,"incomplete":journal.incomplete(now, days),
            "coverage":"Stronghold MCP only; zeros mean no recorded calls, not proof of non-use. Calls before installation, older MCP processes and interrupted dispatches are not covered.",
            "tools":journal.tools(now, days)}),
        )
    };
    match run() {
        Ok(value) => crate::mcp::tools::ToolOutput::ok(value.to_string(), value),
        Err(error) => crate::mcp::tools::ToolOutput::error(error),
    }
}

#[cfg(test)]
mod tests;
