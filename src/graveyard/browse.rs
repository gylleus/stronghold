//! One line per ghost, and one ghost's display data, epitaph and eulogy; never transcript text
//! or soul file paths.

use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use super::manifest::{
    Agent, Cause, Death, EulogyState, IndexEntry, Links, Manifest, OrcaInfo, ReportLine, Role,
    SessionEntry, WorktreeInfo,
};
use super::{Graveyard, manifest_of};
use crate::finish::FinishOutcome;
use crate::model::NodeKind;

pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 200;
pub(super) const EULOGY_FILE: &str = "eulogy.md";

/// Every cause a filter can name.
const CAUSES: [Cause; 8] = [
    Cause::Closed,
    Cause::Finished,
    Cause::WorktreeRemoved,
    Cause::Vanished,
    Cause::Restart,
    Cause::Aging,
    Cause::Manual,
    Cause::Snapshot,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Recent,
    Archive,
    All,
}

/// Which ghosts a listing returns, newest death first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub scope: Scope,
    /// Case-insensitive text in the name, label, repo, branch, summary or eulogy.
    pub query: Option<String>,
    /// The repo name, case-insensitive.
    pub repo: Option<String>,
    /// Died at or after this time.
    pub since_ms: Option<i64>,
    pub cause: Option<Cause>,
    pub limit: usize,
}

impl Filter {
    fn admits(&self, entry: &IndexEntry) -> bool {
        self.repo.as_ref().is_none_or(|repo| {
            entry
                .repo
                .as_ref()
                .is_some_and(|r| r.eq_ignore_ascii_case(repo))
        }) && self.cause.is_none_or(|c| entry.cause == c)
            && self.since_ms.is_none_or(|since| entry.died_at_ms >= since)
    }
}

/// Each cause a filter can name, as `closed`, `worktree_removed`, …
pub fn cause_names() -> impl Iterator<Item = (Cause, String)> {
    CAUSES.into_iter().map(|c| (c, c.label().replace(' ', "_")))
}

/// `closed`, `worktree_removed` (or `worktree removed`), …
pub fn parse_cause(text: &str) -> Option<Cause> {
    let text = text.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    cause_names()
        .find(|(_, name)| *name == text)
        .map(|(c, _)| c)
}

/// `YYYY-MM-DD` (local midnight), an RFC 3339 time, or `<n>h`, `<n>d` or `<n>w` before `now_ms`.
pub fn parse_since(text: &str, now_ms: i64) -> Result<i64, String> {
    const HOUR_MS: i64 = 60 * 60 * 1000;
    let text = text.trim();
    let relative = text.char_indices().last().and_then(|(at, unit)| {
        let hours = match unit {
            'h' => 1,
            'd' => 24,
            'w' => 7 * 24,
            _ => return None,
        };
        let n: u32 = text[..at].parse().ok()?;
        now_ms.checked_sub(i64::from(n) * hours * HOUR_MS)
    });
    // A time first: a date parses from the front of `2026-11-10T12:00:00+01:00` too.
    relative
        .or_else(|| {
            text.parse::<jiff::Timestamp>()
                .ok()
                .map(|t| t.as_millisecond())
        })
        .or_else(|| {
            let date: jiff::civil::Date = text.parse().ok()?;
            let zoned = date.to_zoned(jiff::tz::TimeZone::system()).ok()?;
            Some(zoned.timestamp().as_millisecond())
        })
        .ok_or_else(|| {
            format!("since {text:?} must be YYYY-MM-DD, an RFC 3339 time, or <n>h, <n>d or <n>w")
        })
}

/// One ghost in a listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GhostLine {
    pub ghost_id: String,
    pub name: Option<String>,
    pub label: String,
    pub repo: Option<String>,
    pub agent: Agent,
    pub died_at_ms: i64,
    pub cause: Cause,
    pub outcome: Option<FinishOutcome>,
    pub branch: Option<String>,
    pub prs: Vec<String>,
    /// The eulogy's first line whenever one exists, else the summary.
    pub headline: String,
    pub eulogy: EulogyState,
    pub archived_at_ms: Option<i64>,
    pub soul_kept: bool,
    pub pinned: bool,
}

impl GhostLine {
    fn of(entry: IndexEntry, manifest: Option<&Manifest>, eulogy: Option<&str>) -> Self {
        let headline = eulogy
            .and_then(|e| e.lines().map(str::trim).find(|l| !l.is_empty()))
            .map_or(entry.summary, str::to_owned);
        Self {
            ghost_id: entry.ghost_id,
            name: entry.name,
            label: entry.label,
            repo: entry.repo,
            agent: entry.agent,
            died_at_ms: entry.died_at_ms,
            cause: entry.cause,
            outcome: manifest.and_then(|m| m.death.finish.as_ref()?.outcome),
            branch: entry.branch,
            prs: manifest.map(|m| m.links.prs.clone()).unwrap_or_default(),
            headline,
            eulogy: entry.eulogy,
            archived_at_ms: entry.archived_at_ms,
            soul_kept: entry.soul_kept,
            pinned: entry.pinned,
        }
    }
}

/// A manifest's display data: no soul paths, checksums, Stronghold extras or capture warnings.
/// A new top-level manifest field stays out until it is added here; the worktree, Orca, links
/// and death records are passed whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GhostView {
    pub ghost_id: String,
    pub name: Option<String>,
    pub label: String,
    pub agent: Agent,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub kind: Option<NodeKind>,
    pub repo: Option<String>,
    pub worktree: WorktreeInfo,
    pub orca: OrcaInfo,
    pub links: Links,
    pub death: Death,
    pub kickoff: Option<String>,
    pub last_words: Option<String>,
    pub reports: Vec<ReportLine>,
    pub sessions: Vec<SessionView>,
    pub previous_ghost: Option<String>,
    pub pinned: bool,
    pub archived_at_ms: Option<i64>,
    pub soul_kept: bool,
    pub stats: Option<super::ArchiveStats>,
    pub soul_bytes: u64,
    pub eulogy: EulogyState,
    pub summary: String,
    pub buried_at_ms: i64,
    pub reburied_at_ms: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionView {
    pub agent: Agent,
    pub id: String,
    pub role: Role,
    /// Size of the original transcript.
    pub bytes: u64,
    pub first_ts: Option<String>,
    pub last_ts: Option<String>,
    pub cwd: Option<String>,
    pub cli_version: Option<String>,
    pub forked_from: Option<String>,
    /// Subagent transcripts and tool results kept with it.
    pub companions: usize,
}

impl From<&SessionEntry> for SessionView {
    fn from(s: &SessionEntry) -> Self {
        Self {
            agent: s.agent,
            id: s.id.clone(),
            role: s.role,
            bytes: s.file.bytes,
            first_ts: s.first_ts.clone(),
            last_ts: s.last_ts.clone(),
            cwd: s.cwd.clone(),
            cli_version: s.cli_version.clone(),
            forked_from: s.forked_from.clone(),
            companions: s.companions.len(),
        }
    }
}

impl From<&Manifest> for GhostView {
    fn from(m: &Manifest) -> Self {
        Self {
            ghost_id: m.ghost_id.clone(),
            name: m.name.clone(),
            label: m.label.clone(),
            agent: m.agent,
            model: m.model.clone(),
            effort: m.effort.clone(),
            kind: m.kind,
            repo: m.repo.clone(),
            worktree: m.worktree.clone(),
            orca: m.orca.clone(),
            links: m.links.clone(),
            death: m.death.clone(),
            kickoff: m.kickoff.clone(),
            last_words: m.last_words.clone(),
            reports: m.reports.clone(),
            sessions: m.sessions.iter().map(SessionView::from).collect(),
            previous_ghost: m.previous_ghost.clone(),
            pinned: m.pinned,
            archived_at_ms: m.archived_at_ms,
            stats: m.stats,
            soul_kept: m.soul_kept,
            soul_bytes: m.soul_bytes,
            eulogy: m.eulogy,
            summary: m.summary.clone(),
            buried_at_ms: m.buried_at_ms,
            reburied_at_ms: m.reburied_at_ms.clone(),
        }
    }
}

/// A ghost's display data, epitaph and eulogy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GhostDetail {
    pub ghost: GhostView,
    pub epitaph: String,
    pub eulogy: Option<String>,
}

impl Graveyard {
    /// The living ghosts `filter` admits, newest death first. A ghost whose folder is gone or
    /// unreadable is still listed from its index line.
    pub fn lines(&self, filter: &Filter) -> Result<Vec<GhostLine>> {
        self.search(filter).map(|(lines, _)| lines)
    }

    pub(super) fn search(&self, filter: &Filter) -> Result<(Vec<GhostLine>, usize)> {
        let query = filter.query.as_deref().unwrap_or("").to_lowercase();
        let mut more = 0;
        let mut lines = Vec::new();
        for entry in self.list()? {
            let archived = entry.archived_at_ms.is_some();
            let count_only = archived && filter.scope == Scope::Recent;
            if !filter.admits(&entry)
                || (!archived && filter.scope == Scope::Archive)
                || (!count_only && lines.len() >= filter.limit)
            {
                continue;
            }
            if count_only && query.is_empty() {
                more += 1;
                continue;
            }
            let unreadable = |e: anyhow::Error| {
                log::debug!(
                    "graveyard: listing {} from its index: {e:#}",
                    entry.ghost_id
                );
            };
            let dir = self.ghost_dir(&entry).map_err(unreadable).ok().flatten();
            // Shown whenever it exists: a reburial's rewrite doesn't hide the one before.
            let eulogy = dir.as_deref().and_then(read_eulogy);
            let manifest = dir.and_then(|d| manifest_of(&d, &entry).map_err(unreadable).ok());
            if !query.is_empty() {
                let ending = super::watch::Ending::of(
                    entry.cause,
                    manifest
                        .as_ref()
                        .and_then(|m| m.death.finish.as_ref()?.outcome),
                );
                let text = [
                    entry.name.as_deref(),
                    Some(&entry.label),
                    entry.repo.as_deref(),
                    entry.branch.as_deref(),
                    Some(&entry.summary),
                    eulogy.as_deref(),
                    Some(ending.label()),
                    Some(entry.cause.label()),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
                if !query.split_whitespace().all(|word| text.contains(word)) {
                    continue;
                }
            }
            if count_only {
                more += 1;
                continue;
            }
            lines.push(GhostLine::of(entry, manifest.as_ref(), eulogy.as_deref()));
        }
        Ok((lines, more))
    }

    /// A living ghost's display data, epitaph and eulogy.
    pub fn detail(&self, ghost_id: &str) -> Result<GhostDetail> {
        let ghost = self.existing(ghost_id)?;
        Ok(GhostDetail {
            ghost: GhostView::from(&ghost.manifest),
            eulogy: read_eulogy(&ghost.dir),
            epitaph: ghost.epitaph,
        })
    }
}

/// `eulogy.md` in a ghost dir, when it is a plain file with text.
pub(super) fn read_eulogy(dir: &Path) -> Option<String> {
    let path = dir.join(EULOGY_FILE);
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
