//! Which Ledger entries agents open or see near the top of a search, read incrementally from
//! Claude transcripts and Codex rollouts.

use crate::traffic::ledger::{CLAUDE_PREFIX, WRITES, calls_in_record};
use anyhow::Result;
use memchr::memmem;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const FILE: &str = "ledger-usage.json";
/// Background rescan period.
pub const INTERVAL: Duration = Duration::from_secs(600);
const OPENS: [&str; 5] = [
    "read_note",
    "view_note",
    "fetch",
    "read_content",
    "build_context",
];
const SEARCHES: [&str; 2] = ["search_notes", "search"];

/// Where transcripts live, and the Ledger folder that `Read` paths are matched against.
#[derive(Debug, Clone)]
pub struct Sources {
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub ledger: PathBuf,
}

impl Sources {
    pub fn new(ledger: &Path) -> Self {
        Self {
            claude: crate::claude::sessions::default_projects_root(),
            codex: crate::codex::default_sessions_root(),
            ledger: ledger.to_owned(),
        }
    }
}

/// One session's use of one identifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Use {
    pub opens: u32,
    pub last_open: i64,
    pub top3: u32,
    pub last_top3: i64,
    pub wrote: bool,
}

impl Use {
    fn merge(&mut self, other: &Use) {
        self.opens += other.opens;
        self.last_open = self.last_open.max(other.last_open);
        self.top3 += other.top3;
        self.last_top3 = self.last_top3.max(other.last_top3);
        self.wrote |= other.wrote;
    }
}

/// What one transcript contributed, kept per file so a truncated or replaced file is recounted
/// exactly and a deleted one keeps its history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transcript {
    /// End of the last complete line read.
    pub offset: u64,
    pub ino: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lorekeeper: bool,
    /// Claude search calls whose results have not been read yet: tool id → time.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pending: BTreeMap<String, i64>,
    /// Lowercased identifier (title, path, id) → its use.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub uses: BTreeMap<String, Use>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub files: BTreeMap<String, Transcript>,
    /// Lowercased external_id → title, learned from search results.
    pub ids: BTreeMap<String, String>,
    /// Ledger rel path → its file's birth time when first seen. basic-memory replaces a file
    /// on every edit, so the current birth time is the last edit, not the creation.
    pub created: BTreeMap<String, i64>,
}

/// One entry's use by sessions other than its filers and the Lorekeeper.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryUse {
    pub opens: u32,
    pub open_sessions: u32,
    pub last_open_ms: i64,
    /// Sessions that saw the entry among a search's first 3 results.
    pub top3_hits: u32,
    pub last_top3_ms: i64,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Claude,
    Codex,
}

impl Usage {
    pub fn load(root: &Path) -> Result<Self> {
        super::read_json(&root.join(FILE))
    }

    /// Reads what every transcript appended since the last scan and notes new Ledger entries;
    /// true if anything changed.
    pub fn scan(&mut self, sources: &Sources) -> bool {
        let ledger = format!("{}/", sources.ledger.display());
        let mut entries = Vec::new();
        crate::ledger::collect(&sources.ledger, &mut entries);
        let mut present = std::collections::HashSet::new();
        let mut changed = false;
        for (path, mtime_ms) in entries {
            let Ok(rel) = path.strip_prefix(&sources.ledger) else {
                continue;
            };
            let rel = rel.to_string_lossy().into_owned();
            if !self.created.contains_key(&rel) {
                let born = std::fs::metadata(&path).and_then(|m| m.created());
                let born = born.map_or(mtime_ms, crate::codex::rollouts::system_time_ms);
                self.created.insert(rel.clone(), born);
                changed = true;
            }
            present.insert(rel);
        }
        // A note later filed at a gone entry's path is new; an unreadable Ledger keeps them all.
        let before = self.created.len();
        if !present.is_empty() {
            self.created.retain(|path, _| present.contains(path));
        }
        changed |= self.created.len() != before;
        let needles = Needles {
            tool_use: memmem::Finder::new(b"\"tool_use\""),
            tool_result: memmem::Finder::new(RESULT_ID),
            prefix: memmem::Finder::new(CLAUDE_PREFIX.as_bytes()),
            ledger: memmem::Finder::new(ledger.as_bytes()).into_owned(),
            codex_call: memmem::Finder::new(b"\"McpToolCall\""),
            codex_server: memmem::Finder::new(b"\"ledger\""),
        };
        for (kind, dir) in [
            (Kind::Claude, &sources.claude),
            (Kind::Codex, &sources.codex),
        ] {
            let mut paths = Vec::new();
            jsonl_files(dir, &mut paths);
            for path in paths {
                let key = path.to_string_lossy().into_owned();
                let transcript = self.files.entry(key).or_default();
                let scan = Scan {
                    transcript,
                    ids: &mut self.ids,
                    ledger: &ledger,
                    needles: &needles,
                };
                match scan.file(&path, kind) {
                    Ok(c) => changed |= c,
                    Err(e) => log::debug!("cannot scan {} for Ledger use: {e}", path.display()),
                }
            }
        }
        changed
    }

    /// Per entry, as `resolve` maps identifiers to entry indexes below `n`. Sessions that wrote an
    /// entry are its filers, and none of their use of it counts.
    pub fn tally(&self, n: usize, resolve: impl Fn(&str) -> Vec<usize>) -> Vec<EntryUse> {
        let mut per: HashMap<(usize, &str), Use> = HashMap::new();
        for (path, transcript) in &self.files {
            if transcript.lorekeeper {
                continue;
            }
            let session = session_of(Path::new(path));
            for (ident, used) in &transcript.uses {
                for i in resolve(ident).into_iter().filter(|i| *i < n) {
                    per.entry((i, session)).or_default().merge(used);
                }
            }
        }
        let mut out = vec![EntryUse::default(); n];
        for ((i, _), used) in per.into_iter().filter(|(_, u)| !u.wrote) {
            let e = &mut out[i];
            e.opens += used.opens;
            e.open_sessions += u32::from(used.opens > 0);
            e.last_open_ms = e.last_open_ms.max(used.last_open);
            e.top3_hits += u32::from(used.top3 > 0);
            e.last_top3_ms = e.last_top3_ms.max(used.last_top3);
        }
        out
    }
}

/// Rescans under `<root>/usage.lock`, saving only when something changed.
pub fn refresh(root: &Path, sources: &Sources) -> Result<Usage> {
    let lock = super::lock_file(root, "usage.lock")?;
    lock.lock()?;
    let mut usage = Usage::load(root).unwrap_or_else(|e| {
        log::warn!("Rebuilding Ledger usage from transcripts: {e:#}");
        Usage::default()
    });
    if usage.scan(sources) {
        super::write_json(&root.join(FILE), &usage)?;
    }
    Ok(usage)
}

/// Refreshes every [`INTERVAL`] on its own thread, starting now.
pub fn spawn(root: PathBuf, ledger: PathBuf) {
    let result = std::thread::Builder::new()
        .name("lorekeeper-usage".into())
        .spawn(move || {
            loop {
                let started = std::time::Instant::now();
                match refresh(&root, &Sources::new(&ledger)) {
                    Ok(u) => log::info!(
                        "Ledger usage: {} transcripts in {:.1}s",
                        u.files.len(),
                        started.elapsed().as_secs_f32()
                    ),
                    Err(e) => log::warn!("Ledger usage refresh failed: {e:#}"),
                }
                std::thread::sleep(INTERVAL);
            }
        });
    if let Err(e) = result {
        log::warn!("Ledger usage indexer not started: {e}");
    }
}

fn jsonl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(items) = std::fs::read_dir(dir) else {
        return;
    };
    for item in items.flatten() {
        let Ok(kind) = item.file_type() else {
            continue;
        };
        let path = item.path();
        if kind.is_dir() {
            jsonl_files(&path, out);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            out.push(path);
        }
    }
}

/// A Claude subagent transcript (`<session>/subagents/*.jsonl`) belongs to its parent session.
fn session_of(path: &Path) -> &str {
    let parent = path.parent();
    let session = if parent
        .and_then(Path::file_name)
        .is_some_and(|n| n == "subagents")
    {
        parent.and_then(Path::parent).and_then(Path::file_name)
    } else {
        path.file_stem()
    };
    session.and_then(|s| s.to_str()).unwrap_or_default()
}

fn in_home(cwd: Option<&str>) -> bool {
    cwd.and_then(|c| Path::new(c).file_name())
        .is_some_and(|n| n == super::session::HOME)
}

/// Prefilters, so only lines that can hold a Ledger call or a pending result are parsed.
struct Needles {
    tool_use: memmem::Finder<'static>,
    tool_result: memmem::Finder<'static>,
    prefix: memmem::Finder<'static>,
    ledger: memmem::Finder<'static>,
    codex_call: memmem::Finder<'static>,
    codex_server: memmem::Finder<'static>,
}

/// The key before each tool result's id in Claude's compact JSON.
const RESULT_ID: &[u8] = b"\"tool_use_id\":\"";

struct Scan<'a> {
    transcript: &'a mut Transcript,
    ids: &'a mut BTreeMap<String, String>,
    ledger: &'a str,
    needles: &'a Needles,
}

impl Scan<'_> {
    fn file(mut self, path: &Path, kind: Kind) -> std::io::Result<bool> {
        let meta = std::fs::metadata(path)?;
        let mut changed = false;
        if self.transcript.ino != meta.ino() || meta.len() < self.transcript.offset {
            changed = true;
            *self.transcript = Transcript {
                ino: meta.ino(),
                ..Transcript::default()
            };
        }
        let start = self.transcript.offset;
        if meta.len() == start {
            return Ok(changed);
        }
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(self.transcript.offset))?;
        let mut reader = BufReader::with_capacity(1 << 20, file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = reader.read_until(b'\n', &mut line)?;
            if n == 0 || line.last() != Some(&b'\n') {
                break;
            }
            let first = self.transcript.offset == 0;
            self.transcript.offset += n as u64;
            match kind {
                Kind::Claude => self.claude(&line),
                Kind::Codex => self.codex(&line, first),
            }
        }
        Ok(changed || self.transcript.offset != start)
    }

    fn claude(&mut self, line: &[u8]) {
        let n = self.needles;
        let call = n.tool_use.find(line).is_some()
            && (n.prefix.find(line).is_some() || n.ledger.find(line).is_some());
        let pending = &self.transcript.pending;
        let result = !pending.is_empty()
            && n.tool_result.find_iter(line).any(|at| {
                let id = &line[at + RESULT_ID.len()..];
                let id = &id[..memchr::memchr(b'"', id).unwrap_or(id.len())];
                std::str::from_utf8(id).is_ok_and(|id| pending.contains_key(id))
            });
        if !(call || result) {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if in_home(record["cwd"].as_str()) {
            self.transcript.lorekeeper = true;
        }
        if self.transcript.lorekeeper {
            return;
        }
        let at = timestamp(&record);
        for call in calls_in_record(&record) {
            self.call(&call.id, &call.tool, &call.input, None, at);
        }
        let blocks = record["message"]["content"]
            .as_array()
            .into_iter()
            .flatten();
        for block in blocks {
            match (record["type"].as_str(), block["type"].as_str()) {
                (Some("assistant"), Some("tool_use")) => {
                    let path = block["input"]["file_path"].as_str().unwrap_or_default();
                    if path.starts_with(self.ledger) {
                        match block["name"].as_str() {
                            Some("Read") => self.open(path, at),
                            Some("Write" | "Edit" | "MultiEdit") => self.wrote(path),
                            _ => {}
                        }
                    }
                }
                (Some("user"), Some("tool_result")) => {
                    let id = block["tool_use_id"].as_str().unwrap_or_default();
                    if let Some(at) = self.transcript.pending.remove(id) {
                        self.hits(&block["content"], at);
                    }
                }
                _ => {}
            }
        }
    }

    fn codex(&mut self, line: &[u8], first: bool) {
        if first {
            if let Ok(record) = serde_json::from_slice::<Value>(line)
                && record["type"] == "session_meta"
            {
                self.transcript.lorekeeper = in_home(record["payload"]["cwd"].as_str());
            }
            return;
        }
        if self.transcript.lorekeeper
            || self.needles.codex_call.find(line).is_none()
            || self.needles.codex_server.find(line).is_none()
        {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        for call in calls_in_record(&record) {
            let at = call.at_ms.unwrap_or(0);
            self.call(&call.id, &call.tool, &call.input, call.result.as_ref(), at);
        }
    }

    fn call(&mut self, id: &str, tool: &str, input: &Value, result: Option<&Value>, at: i64) {
        let text = |key: &str| input[key].as_str().filter(|s| !s.is_empty());
        if OPENS.contains(&tool) {
            if let Some(ident) = ["identifier", "url", "path", "id"]
                .into_iter()
                .find_map(text)
            {
                self.open(ident, at);
            }
        } else if SEARCHES.contains(&tool) {
            match result {
                Some(result) => self.hits(&result["content"], at),
                None => {
                    self.transcript.pending.insert(id.into(), at);
                }
            }
        } else if WRITES.contains(&tool) {
            if let Some(title) = text("title") {
                match text("directory") {
                    Some(dir) => self.wrote(&format!("{dir}/{title}")),
                    None => self.wrote(title),
                }
            }
            for key in ["identifier", "destination_path"] {
                if let Some(ident) = text(key) {
                    self.wrote(ident);
                }
            }
        }
    }

    fn key(&self, ident: &str) -> String {
        let ident = ident.trim();
        let ident = ident.strip_prefix("memory://").unwrap_or(ident);
        ident
            .strip_prefix(self.ledger)
            .unwrap_or(ident)
            .to_lowercase()
    }

    fn open(&mut self, ident: &str, at: i64) {
        let used = self.transcript.uses.entry(self.key(ident)).or_default();
        used.opens += 1;
        used.last_open = used.last_open.max(at);
    }

    fn wrote(&mut self, ident: &str) {
        self.transcript
            .uses
            .entry(self.key(ident))
            .or_default()
            .wrote = true;
    }

    fn hits(&mut self, content: &Value, at: i64) {
        let mut titles = Vec::new();
        for text in texts(content) {
            titles.extend(results(text, self.ids));
        }
        for title in titles.iter().take(3) {
            let used = self.transcript.uses.entry(self.key(title)).or_default();
            used.top3 += 1;
            used.last_top3 = used.last_top3.max(at);
        }
    }
}

fn timestamp(record: &Value) -> i64 {
    record["timestamp"]
        .as_str()
        .and_then(crate::orca::parse_timestamp_ms)
        .unwrap_or(0)
}

/// The text of a tool result: Claude stores a string or text blocks, Codex `content` blocks.
fn texts(content: &Value) -> Vec<&str> {
    match content {
        Value::String(s) => vec![s],
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect(),
        _ => Vec::new(),
    }
}

/// Result titles in rank order, from markdown (`### <title>` then `- permalink:`/`- external_id:`)
/// or JSON (`results`), either possibly wrapped in Claude's `{"result": …}`, learning each
/// external_id's title.
fn results(text: &str, ids: &mut BTreeMap<String, String>) -> Vec<String> {
    if text.trim_start().starts_with('{')
        && let Ok(value) = serde_json::from_str::<Value>(text)
    {
        if let Some(inner) = value["result"].as_str() {
            return results(inner, ids);
        }
        let list = value["results"]
            .as_array()
            .or_else(|| value["result"]["results"].as_array());
        return list
            .into_iter()
            .flatten()
            .filter(|r| r["type"].as_str().is_none_or(|t| t == "entity"))
            .filter_map(|r| {
                let title = r["title"].as_str()?;
                if let Some(id) = r["external_id"].as_str() {
                    ids.insert(id.to_lowercase(), title.to_owned());
                }
                Some(title.to_owned())
            })
            .collect();
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let field = |prefix: &str| lines.get(i + 1).is_some_and(|l| l.starts_with(prefix));
        if let Some(title) = line.strip_prefix("### ")
            && (field("- permalink:") || field("- external_id:"))
        {
            out.push(title.trim().to_owned());
        } else if let Some(id) = line.strip_prefix("- external_id: ")
            && let Some(title) = out.last()
        {
            ids.insert(id.trim().to_lowercase(), title.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    const AT: &str = "2026-11-02T10:00:00.000Z";
    const WORK: &str = "/repo/lorekeeper-usage-drain";
    const UUID: &str = "0b5e8a3c-1111-4222-8333-944455556666";

    struct Fixture {
        dir: tempfile::TempDir,
        sources: Sources,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let sources = Sources {
                claude: dir.path().join("claude"),
                codex: dir.path().join("codex"),
                ledger: dir.path().join("ledger"),
            };
            Self { dir, sources }
        }

        fn append(&self, rel: &str, lines: &[Value]) -> PathBuf {
            let path = self.dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap();
            for line in lines {
                writeln!(file, "{line}").unwrap();
            }
            path
        }

        fn ledger_file(&self, rel: &str) -> String {
            format!("{}/{rel}", self.sources.ledger.display())
        }
    }

    fn assistant(cwd: &str, blocks: Value) -> Value {
        json!({"type": "assistant", "cwd": cwd, "timestamp": AT,
            "message": {"role": "assistant", "content": blocks}})
    }

    fn tool_use(id: &str, name: &str, input: Value) -> Value {
        json!({"type": "tool_use", "id": id, "name": name, "input": input})
    }

    fn result(cwd: &str, id: &str, content: Value) -> Value {
        json!({"type": "user", "cwd": cwd, "timestamp": AT, "message": {"role": "user",
            "content": [{"type": "tool_result", "tool_use_id": id, "content": content}]}})
    }

    fn markdown(titles: &[&str]) -> String {
        let mut text = "# Search Results: q\n*project: ledger*\n".to_owned();
        for (i, title) in titles.iter().enumerate() {
            let id = if i == 0 {
                UUID.to_owned()
            } else {
                format!("id-{i}")
            };
            text.push_str(&format!(
                "\n### {title}\n- permalink: None\n- external_id: {id}\n- match: ### not a result\n"
            ));
        }
        text
    }

    fn codex_meta(cwd: &str) -> Value {
        json!({"type": "session_meta", "timestamp": AT, "payload": {"cwd": cwd}})
    }

    fn codex_call(id: &str, tool: &str, arguments: Value, text: &str) -> Value {
        json!({"type": "event_msg", "timestamp": AT, "payload": {"type": "item_completed",
            "item": {"type": "McpToolCall", "id": id, "server": "ledger", "tool": tool,
                "arguments": arguments, "result": {"content": [{"type": "text", "text": text}]}}}})
    }

    fn uses(usage: &Usage, path: &Path) -> BTreeMap<String, Use> {
        usage.files[&path.to_string_lossy().into_owned()]
            .uses
            .clone()
    }

    #[test]
    fn claude_opens_and_hits_survive_split_results_and_skip_request_blobs() {
        let f = Fixture::new();
        let search = tool_use(
            "toolu_s",
            "mcp__ledger__search_notes",
            json!({"query": "q"}),
        );
        let path = f.append(
            "claude/project/session-a.jsonl",
            &[
                assistant(WORK, json!([search.clone()])),
                // Claude also logs request blobs that repeat earlier blocks.
                json!({"type": "api-request-blob", "message": {"role": "assistant", "content": [search]}}),
            ],
        );
        let mut usage = Usage::default();
        assert!(usage.scan(&f.sources));
        assert_eq!(usage.files.values().next().unwrap().pending.len(), 1);
        let wrapped = json!({"result": markdown(&["Alpha", "Beta", "Gamma", "Delta"])}).to_string();
        let read = tool_use(
            "toolu_r",
            "mcp__ledger__read_note",
            json!({"identifier": UUID}),
        );
        let file = tool_use(
            "toolu_f",
            "Read",
            json!({"file_path": f.ledger_file("repo/Beta.md")}),
        );
        f.append(
            "claude/project/session-a.jsonl",
            &[
                result(WORK, "toolu_s", json!(wrapped)),
                assistant(WORK, json!([read, file])),
                tool_use_line_for_other_server(),
            ],
        );
        assert!(usage.scan(&f.sources));
        assert!(!usage.scan(&f.sources), "nothing new");
        let got = uses(&usage, &path);
        assert_eq!(usage.ids[UUID], "Alpha");
        let at = crate::orca::parse_timestamp_ms(AT).unwrap();
        assert_eq!(
            got["alpha"],
            Use {
                top3: 1,
                last_top3: at,
                ..Use::default()
            }
        );
        assert_eq!(got["gamma"].top3, 1);
        assert!(!got.contains_key("delta"), "rank 4");
        assert!(!got.contains_key("### not a result"));
        assert_eq!(
            got[UUID],
            Use {
                opens: 1,
                last_open: at,
                ..Use::default()
            }
        );
        assert_eq!(got["repo/beta.md"].opens, 1);
        assert!(
            usage.files[&path.to_string_lossy().into_owned()]
                .pending
                .is_empty()
        );
    }

    fn tool_use_line_for_other_server() -> Value {
        assistant(
            WORK,
            json!([tool_use(
                "toolu_x",
                "mcp__stronghold__clan_status",
                json!({})
            )]),
        )
    }

    #[test]
    fn codex_calls_count_and_the_lorekeeper_home_is_excluded_by_its_worktree_name() {
        let f = Fixture::new();
        let search = codex_call(
            "exec-1",
            "search_notes",
            json!({"query": "q", "output_format": "json"}),
            &json!({"results": [
                {"title": "Alpha", "type": "entity", "external_id": UUID},
                {"title": "Note", "type": "observation"},
                {"title": "Beta", "type": "entity"},
            ]})
            .to_string(),
        );
        let read = codex_call(
            "exec-2",
            "read_note",
            json!({"identifier": "memory://repo/beta"}),
            "",
        );
        let worker = f.append(
            "codex/2026/11/02/rollout-worker.jsonl",
            &[codex_meta(WORK), search.clone(), read.clone()],
        );
        let home = f.append(
            "codex/2026/11/02/rollout-home.jsonl",
            &[codex_meta("/repo/lorekeeper-home"), search, read.clone()],
        );
        let claude_home = f.append(
            "claude/home/session-h.jsonl",
            &[assistant(
                "/repo/lorekeeper-home",
                json!([tool_use(
                    "toolu_h",
                    "mcp__ledger__read_note",
                    json!({"identifier": "Alpha"})
                )]),
            )],
        );
        let mut usage = Usage::default();
        usage.scan(&f.sources);
        let got = uses(&usage, &worker);
        assert_eq!((got["alpha"].top3, got["beta"].top3), (1, 1));
        assert!(!got.contains_key("note"));
        assert_eq!(got["repo/beta"].opens, 1);
        for path in [&home, &claude_home] {
            let t = &usage.files[&path.to_string_lossy().into_owned()];
            assert!(t.lorekeeper && t.uses.is_empty(), "{}", path.display());
        }
        f.append("codex/2026/11/02/rollout-home.jsonl", &[read]);
        usage.scan(&f.sources);
        assert!(uses(&usage, &home).is_empty(), "flag persists across scans");
    }

    #[test]
    fn truncated_or_replaced_transcripts_are_recounted_exactly() {
        let f = Fixture::new();
        let read = |id: &str| {
            assistant(
                WORK,
                json!([tool_use(
                    id,
                    "mcp__ledger__read_note",
                    json!({"identifier": "Alpha"})
                )]),
            )
        };
        let path = f.append("claude/p/s.jsonl", &[read("t1"), read("t2")]);
        let mut usage = Usage::default();
        usage.scan(&f.sources);
        assert_eq!(uses(&usage, &path)["alpha"].opens, 2);
        std::fs::write(&path, format!("{}\n", read("t1"))).unwrap();
        assert!(usage.scan(&f.sources));
        assert_eq!(uses(&usage, &path)["alpha"].opens, 1, "truncated");
        let replacement = f.dir.path().join("replacement.jsonl");
        std::fs::write(
            &replacement,
            format!("{}\n{}\n{}\n", read("a"), read("b"), read("c")),
        )
        .unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        usage.scan(&f.sources);
        assert_eq!(uses(&usage, &path)["alpha"].opens, 3, "replaced");
        std::fs::remove_file(&path).unwrap();
        usage.scan(&f.sources);
        assert_eq!(
            uses(&usage, &path)["alpha"].opens,
            3,
            "history outlives the file"
        );
        let partial = f.append("claude/p/t.jsonl", &[]);
        std::fs::write(&partial, read("t9").to_string()).unwrap();
        usage.scan(&f.sources);
        assert_eq!(
            usage.files[&partial.to_string_lossy().into_owned()].offset,
            0
        );
    }

    #[test]
    fn an_entry_keeps_its_first_seen_birth_time_when_rewritten() {
        let f = Fixture::new();
        let entry = f.sources.ledger.join("repo/a.md");
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::write(&entry, "first").unwrap();
        let mut usage = Usage::default();
        assert!(usage.scan(&f.sources));
        let born = usage.created["repo/a.md"];
        assert!(born > 0);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let replacement = f.dir.path().join("replacement.md");
        std::fs::write(&replacement, "edited").unwrap();
        std::fs::rename(&replacement, &entry).unwrap();
        assert!(!usage.scan(&f.sources), "nothing new");
        assert_eq!(usage.created["repo/a.md"], born);
        std::fs::write(f.sources.ledger.join("repo/b.md"), "other").unwrap();
        std::fs::remove_file(&entry).unwrap();
        assert!(usage.scan(&f.sources));
        assert_eq!(usage.created.keys().collect::<Vec<_>>(), ["repo/b.md"]);
    }

    #[test]
    fn tally_skips_filer_sessions_with_their_subagents_and_merges_sessions() {
        let mut usage = Usage::default();
        let open = |n: u32, at: i64| Use {
            opens: n,
            last_open: at,
            ..Use::default()
        };
        let mut add = |path: &str, ident: &str, used: Use| {
            usage
                .files
                .entry(path.into())
                .or_default()
                .uses
                .insert(ident.into(), used);
        };
        add(
            "/c/p/filer.jsonl",
            "alpha",
            Use {
                wrote: true,
                ..Use::default()
            },
        );
        add(
            "/c/p/filer/subagents/agent-1.jsonl",
            "repo/alpha.md",
            open(4, 9),
        );
        add("/c/p/reader.jsonl", "alpha", open(1, 5));
        add(
            "/c/p/reader/subagents/agent-2.jsonl",
            "repo/alpha",
            open(2, 7),
        );
        add(
            "/c/p/reader.jsonl",
            "beta",
            Use {
                top3: 3,
                last_top3: 8,
                ..Use::default()
            },
        );
        add(
            "/x/rollout-1.jsonl",
            "beta",
            Use {
                top3: 1,
                last_top3: 2,
                ..Use::default()
            },
        );
        add("/x/rollout-1.jsonl", "gone", open(1, 1));
        let keys = ["alpha", "repo/alpha.md", "repo/alpha", "beta"];
        let got = usage.tally(2, |ident| {
            keys.iter()
                .position(|k| *k == ident)
                .map(|i| usize::from(i == 3))
                .into_iter()
                .collect()
        });
        assert_eq!(
            got[0],
            EntryUse {
                opens: 3,
                open_sessions: 1,
                last_open_ms: 7,
                ..EntryUse::default()
            }
        );
        assert_eq!(
            got[1],
            EntryUse {
                top3_hits: 2,
                last_top3_ms: 8,
                ..EntryUse::default()
            }
        );
    }
}
