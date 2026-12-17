//! Shared, append-only clan history. Writers lock a separate inode before deduplicating
//! and appending, then fsync before allowing the source record to be discarded.
//! Reads never prune history. Stable IDs make replay and legacy migration idempotent.
use crate::{
    agent_reports::Report,
    finish::FinishedSession,
    review::{mark::Origin, queue::Entry},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub mod away;

pub const FILE: &str = "history.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Finish,
    Report,
    Acknowledged,
    WrappedUp,
    Merge,
    FailedRun,
    Summoned,
    Raised,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Finish => "Finished",
            Self::Report => "Report",
            Self::Acknowledged => "Acknowledged",
            Self::WrappedUp => "Wrapped up",
            Self::Merge => "Merged",
            Self::FailedRun => "Run failure",
            Self::Summoned => "Summoned",
            Self::Raised => "Raised",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub kind: Kind,
    pub at_ms: i64,
    /// True when this is an observation time rather than a source completion time.
    #[serde(default)]
    pub observed: bool,
    pub dwarf: String,
    pub label: String,
    pub repo: Option<String>,
    pub summary: String,
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<FinishedSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}
impl Event {
    /// A ghost brought back as node `node_id`.
    pub fn summoned(
        node_id: &str,
        label: &str,
        repo: Option<String>,
        summary: String,
        at_ms: i64,
    ) -> Self {
        Self {
            id: format!("summoned:{node_id}:{at_ms}"),
            kind: Kind::Summoned,
            at_ms,
            observed: false,
            dwarf: node_id.to_owned(),
            label: label.to_owned(),
            repo,
            summary,
            url: None,
            report: None,
            finish: None,
            run_id: None,
        }
    }

    pub fn finish(f: FinishedSession) -> Self {
        Self {
            id: format!("finish:{}:{}", f.node_id, f.at_ms),
            kind: Kind::Finish,
            at_ms: f.at_ms,
            observed: false,
            dwarf: f.node_id.clone(),
            label: f.label.clone(),
            repo: repo_from_url(f.pr_url.as_deref())
                .or_else(|| f.worktree_path.as_deref().and_then(crate::model::repo_of)),
            summary: format!("{}: {}", f.outcome.verb(), f.summary),
            url: f.pr_url.clone(),
            report: None,
            finish: Some(f),
            run_id: None,
        }
    }
    pub fn report(r: &Report, kind: Kind, at_ms: i64) -> Self {
        Self {
            id: format!("report:{}:{kind:?}", r.id),
            kind,
            at_ms,
            observed: kind != Kind::Report,
            dwarf: r.node_id.clone(),
            label: r.label.clone(),
            repo: repo_from_url(r.url.as_deref()),
            summary: r.summary.clone(),
            url: r.url.clone(),
            report: Some(r.clone()),
            finish: None,
            run_id: None,
        }
    }
    pub fn merge(e: &Entry, now: i64) -> Option<Self> {
        let status = e.status.as_ref()?;
        if status.state != crate::review::github::PrState::Merged {
            return None;
        }
        let merged = status
            .merged_at
            .as_deref()
            .and_then(crate::orca::parse_timestamp_ms);
        let dwarf = dwarf(&e.origin);
        Some(Self {
            id: format!("merge:{}", e.url()),
            kind: Kind::Merge,
            at_ms: merged.unwrap_or(now),
            observed: merged.is_none(),
            label: dwarf.clone(),
            dwarf,
            repo: Some(e.pr.repo.clone()),
            summary: e.title().into(),
            url: Some(e.url()),
            report: None,
            finish: None,
            run_id: None,
        })
    }
    pub fn visible(&self) -> bool {
        !self
            .finish
            .as_ref()
            .is_some_and(FinishedSession::is_maintenance_pass)
    }
}
fn repo_from_url(url: Option<&str>) -> Option<String> {
    url.and_then(crate::review::pr::PrRef::parse)
        .map(|pr| pr.repo)
}
fn dwarf(origin: &Origin) -> String {
    origin
        .terminal_handle
        .as_ref()
        .map(|h| format!("term:{h}"))
        .or_else(|| origin.pane_key.as_ref().map(|p| format!("report:pane:{p}")))
        .or_else(|| origin.tab_id.as_ref().map(|t| format!("report:tab:{t}")))
        .unwrap_or_else(|| "Unknown dwarf".into())
}

#[derive(Debug, Default)]
pub struct Snapshot {
    pub events: Vec<Event>,
    /// Some lines could not be decoded; intact records remain available.
    pub incomplete: bool,
}
impl Snapshot {
    /// Stable read API for Chronicle, standup and per-dwarf celebrations.
    pub fn by_dwarf<'a>(&'a self, dwarf: &'a str) -> impl Iterator<Item = &'a Event> {
        self.events
            .iter()
            .filter(move |e| e.dwarf == dwarf && e.visible())
    }
    pub fn merges_and_finishes<'a>(&'a self, dwarf: &'a str) -> impl Iterator<Item = &'a Event> {
        self.by_dwarf(dwarf)
            .filter(|e| matches!(e.kind, Kind::Merge | Kind::Finish))
    }
}
fn decode(bytes: &[u8]) -> Snapshot {
    let mut result = Snapshot::default();
    let mut seen = BTreeSet::new();
    for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        match serde_json::from_slice::<Event>(line) {
            Ok(e) if seen.insert(e.id.clone()) => result.events.push(e),
            Ok(_) => {}
            Err(_) => result.incomplete = true,
        }
    }
    result.events.sort_by_key(|e| e.at_ms);
    // A finish or acknowledged report often supplies the name missing from its earlier
    // offline report/PR mark. Reuse that dwarf's recorded context without rewriting history.
    let mut names = BTreeMap::new();
    let mut repos = BTreeMap::new();
    for event in &result.events {
        if event.label != event.dwarf
            && Some(event.label.as_str()) != event.dwarf.strip_prefix("term:")
        {
            names.insert(event.dwarf.clone(), event.label.clone());
        }
        if let Some(repo) = &event.repo {
            repos.insert(event.dwarf.clone(), repo.clone());
        }
    }
    for event in &mut result.events {
        if let Some(name) = names.get(&event.dwarf) {
            event.label.clone_from(name);
        }
        if event.repo.is_none() {
            event.repo = repos.get(&event.dwarf).cloned();
        }
    }
    result
}

#[derive(Debug, Clone)]
pub struct History {
    pub path: PathBuf,
}
impl History {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE),
        }
    }
    pub fn read(&self) -> io::Result<Snapshot> {
        // A shared lock prevents readers observing a cooperating writer's partial record.
        if !self.path.exists() {
            return Ok(Snapshot::default());
        }
        let lock = self.lock_file()?;
        lock.lock_shared()?;
        fs::read(&self.path).map(|b| decode(&b))
    }
    pub(crate) fn lock_file(&self) -> io::Result<File> {
        fs::create_dir_all(
            self.path
                .parent()
                .ok_or_else(|| io::Error::other("history has no parent"))?,
        )?;
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(self.path.with_extension("lock"))
    }
    pub fn append(&self, events: &[Event]) -> io::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        self.append_locked(true, |bytes, pending| {
            let mut ids: BTreeSet<_> = decode(bytes).events.into_iter().map(|e| e.id).collect();
            for event in events {
                if ids.insert(event.id.clone()) {
                    serde_json::to_writer(&mut *pending, event)?;
                    pending.push(b'\n');
                }
            }
            Ok(())
        })?;
        // Never hold the history lock while updating the derived log. Chronicle
        // also replays on changes, including writes by older MCP processes.
        if events
            .iter()
            .any(|e| e.report.is_some() || e.finish.is_some())
            && let Err(e) = crate::messages::Store::new(self.path.parent().unwrap()).import(events)
        {
            log::warn!("mirroring history into messages: {e}");
        }
        Ok(())
    }

    /// Common append protocol for history and messages. The callback sees all
    /// previous bytes under the writer lock and can only append new records.
    pub(crate) fn append_locked<T>(
        &self,
        sync_retry: bool,
        write: impl FnOnce(&[u8], &mut Vec<u8>) -> io::Result<T>,
    ) -> io::Result<T> {
        let lock = self.lock_file()?;
        lock.lock()?;
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let mut pending = Vec::new();
        let result = write(&bytes, &mut pending)?;
        if pending.is_empty() && !sync_retry {
            return Ok(result);
        }
        if !pending.is_empty() {
            // Preserve a torn final write, separating it from the next complete record.
            if bytes.last().is_some_and(|b| *b != b'\n') {
                file.write_all(b"\n")?;
            }
            file.write_all(&pending)?;
        }
        // Also sync deduplicated retries: a previous write may have failed at fsync.
        file.sync_all()?;
        File::open(self.path.parent().unwrap())?.sync_all()?;
        Ok(result)
    }
    /// Leaves the legacy file intact. Re-running also imports finishes from an older app.
    pub fn migrate_finishes(&self, path: &Path) -> io::Result<()> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let events: Vec<_> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .map(Event::finish)
            .collect();
        if events.len() != text.lines().filter(|line| !line.trim().is_empty()).count() {
            log::warn!(
                "legacy finish history {} has unreadable records; original file retained",
                path.display()
            );
        }
        self.append(&events)
    }
    pub fn failure_events(data: &crate::clan::ClanData) -> Vec<Event> {
        let mut events = Vec::new();
        for (run_id, tasks) in &data.tasks {
            for task in tasks
                .iter()
                .filter(|t| t.status == crate::orca::TaskStatus::Failed)
            {
                let at = task
                    .completed_at
                    .as_ref()
                    .and_then(crate::orca::Timestamp::epoch_ms);
                let run = data.runs.iter().find(|r| &r.id == run_id);
                let handle = run
                    .and_then(|r| r.coordinator_handle.as_deref())
                    .or(task.assignee_handle.as_deref());
                let node = handle
                    .map(|h| format!("term:{h}"))
                    .unwrap_or_else(|| run_id.clone());
                let repo = handle
                    .and_then(|h| data.terminal(h))
                    .and_then(|t| t.worktree_path.as_deref())
                    .and_then(crate::model::repo_of);
                events.push(Event {
                    id: format!("failure:{run_id}:{}:{}", task.id, at.unwrap_or(0)),
                    kind: Kind::FailedRun,
                    at_ms: at.unwrap_or(data.polled_at_ms),
                    observed: at.is_none(),
                    dwarf: node.clone(),
                    label: node,
                    repo,
                    summary: format!(
                        "{} — failed task: {}",
                        run.and_then(|r| r.objective.as_deref()).unwrap_or(run_id),
                        task.label()
                    ),
                    url: None,
                    report: None,
                    finish: None,
                    run_id: Some(run_id.clone()),
                });
            }
        }
        events
    }
}

#[cfg(test)]
mod tests;
