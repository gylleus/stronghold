//! What the graveyard stores: the death certificate a burial starts from, each ghost's
//! `manifest.json`, and its line in `index.jsonl`. A build reads what a newer one wrote: an
//! enum value it doesn't know becomes `Unknown` (or the closest fallback), never an error.

use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::finish::FinishOutcome;
use crate::model::NodeKind;

/// `manifest.json` format version.
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    Claude,
    Codex,
    #[serde(other)]
    Unknown,
}

impl Agent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Closed,
    Finished,
    WorktreeRemoved,
    Vanished,
    Restart,
    Aging,
    Manual,
    Snapshot,
    #[serde(other)]
    Unknown,
}

impl Cause {
    pub fn label(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Finished => "finished",
            Self::WorktreeRemoved => "worktree removed",
            Self::Vanished => "vanished",
            Self::Restart => "restart",
            Self::Aging => "aging",
            Self::Manual => "manual",
            Self::Snapshot => "snapshot",
            Self::Unknown => "unknown",
        }
    }
}

/// An optional field holding another module's enum: empty when a newer build wrote a value
/// this one doesn't know.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    Ok(Option::<serde_json::Value>::deserialize(d)?.and_then(|v| serde_json::from_value(v).ok()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishInfo {
    #[serde(default, deserialize_with = "lenient")]
    pub outcome: Option<FinishOutcome>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
}

/// Everything Stronghold knows about a dwarf at the moment it dies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeathCertificate {
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    pub label: String,
    /// The dwarf's character name, such as "Sir Embalmer".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub kind: Option<NodeKind>,
    pub agent: Agent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orca_worktree_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_key: Option<String>,
    /// Session ids Stronghold already knows; capture adds what it finds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session_ids: Vec<String>,
    pub cause: Cause,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<FinishInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    /// Where the worktree's unpushed work was archived before removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<String>,
    /// Set when a summoned dwarf dies again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_ghost: Option<String>,
    /// Why it was buried by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub died_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The dwarf's newest session: the one to resume.
    Main,
    /// Ended by `/clear`.
    Cleared,
    /// Ended by a compaction that started a new session.
    Compacted,
    /// A Codex parent named by `forked_from_id`, needed to resume a fork.
    Lineage,
    /// An older session in the same pane or worktree, for another reason.
    #[serde(other)]
    Earlier,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Cleared => "cleared",
            Self::Compacted => "compacted",
            Self::Earlier => "earlier",
            Self::Lineage => "lineage",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EulogyState {
    Written,
    Failed,
    #[default]
    #[serde(other)]
    Pending,
}

/// One copied file: gzipped at `ghost_path` (relative to the ghost dir), with the size and
/// sha256 of the original bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoulFile {
    pub original_path: PathBuf,
    pub ghost_path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEntry {
    pub agent: Agent,
    pub id: String,
    pub role: Role,
    #[serde(flatten)]
    pub file: SoulFile,
    /// The transcript's mtime when it was copied.
    pub modified_ms: i64,
    #[serde(default)]
    pub first_ts: Option<String>,
    #[serde(default)]
    pub last_ts: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub cli_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// Files from a Claude session's sibling dir (`subagents/`, `tool-results/`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<SoulFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: Option<String>,
    pub orca_id: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub archive: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrcaInfo {
    pub node_id: String,
    pub handle: Option<String>,
    pub pane_key: Option<String>,
    pub run_id: Option<String>,
    pub task_id: Option<String>,
    pub dispatch_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Links {
    pub prs: Vec<String>,
    pub beads: Vec<String>,
    pub ledger_notes: Vec<String>,
}

/// A report to Karl.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportLine {
    pub at_ms: i64,
    pub kind: String,
    pub summary: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Death {
    pub at_ms: i64,
    pub cause: Cause,
    #[serde(default)]
    pub finish: Option<FinishInfo>,
    #[serde(default)]
    pub last_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A summoning of the ghost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rising {
    pub at_ms: i64,
    /// `resurrect` or `seance`.
    pub mode: String,
    /// The new dwarf's node.
    pub node_id: String,
    pub worktree: Option<String>,
}

/// Saved before removing the soul. An absent measurement is different from zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveStats {
    pub tokens: Option<crate::claude::TokenCounts>,
    pub estimated_usd_micros: Option<u64>,
    pub tool_calls: Option<u64>,
}

impl ArchiveStats {
    pub fn cost_label(&self) -> String {
        self.estimated_usd_micros.map_or_else(
            || "—".into(),
            |n| {
                crate::spend::pricing::Estimate {
                    usd: n as f64 / 1e6,
                    ..Default::default()
                }
                .label()
            },
        )
    }
}

/// `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub ghost_id: String,
    pub name: Option<String>,
    pub label: String,
    pub agent: Agent,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub kind: Option<NodeKind>,
    pub repo: Option<String>,
    pub worktree: WorktreeInfo,
    pub orca: OrcaInfo,
    pub links: Links,
    pub death: Death,
    /// The first real user message, scrubbed and shortened.
    #[serde(default)]
    pub kickoff: Option<String>,
    /// The last assistant message, scrubbed and shortened.
    #[serde(default)]
    pub last_words: Option<String>,
    /// The last few reports to Karl, scrubbed.
    #[serde(default)]
    pub reports: Vec<ReportLine>,
    pub sessions: Vec<SessionEntry>,
    /// Stronghold files under `stronghold/`, relative to the ghost dir.
    #[serde(default)]
    pub extras: Vec<String>,
    /// What capture could not find or copy.
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub previous_ghost: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<ArchiveStats>,
    pub soul_kept: bool,
    /// Compressed size of `soul/`.
    pub soul_bytes: u64,
    #[serde(default)]
    pub eulogy: EulogyState,
    /// Tries at the eulogy since the last burial.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub eulogy_attempts: u32,
    /// The burial (how many times it was buried again) `eulogy.md` was written for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eulogy_burial: Option<usize>,
    /// What `eulogy.md` was written from, so unchanged context is never paid for twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eulogy_key: Option<String>,
    /// The finish summary, else the kickoff's first line.
    pub summary: String,
    pub buried_at_ms: i64,
    #[serde(default)]
    pub reburied_at_ms: Vec<i64>,
    /// Each time it was summoned, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risings: Vec<Rising>,
    pub captured_by: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Manifest {
    /// The session to resume.
    pub fn main_session(&self) -> Option<&SessionEntry> {
        self.sessions.iter().find(|s| s.role == Role::Main)
    }
}

/// One line of `index.jsonl`; the last line per ghost wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub ghost_id: String,
    pub name: Option<String>,
    pub label: String,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub died_at_ms: i64,
    pub cause: Cause,
    pub agent: Agent,
    /// The ghost dir, relative to the graveyard root.
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<ArchiveStats>,
    pub soul_kept: bool,
    pub soul_bytes: u64,
    pub pinned: bool,
    pub eulogy: EulogyState,
    pub summary: String,
    pub node_id: String,
    /// The dwarf's own session ids (never lineage), so a later burial finds this ghost.
    #[serde(default)]
    pub sessions: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forgotten: bool,
}

impl IndexEntry {
    pub fn of(manifest: &Manifest, dir: &str) -> Self {
        Self {
            ghost_id: manifest.ghost_id.clone(),
            name: manifest.name.clone(),
            label: manifest.label.clone(),
            repo: manifest.repo.clone(),
            branch: manifest.worktree.branch.clone(),
            died_at_ms: manifest.death.at_ms,
            cause: manifest.death.cause,
            agent: manifest.agent,
            dir: dir.to_owned(),
            archived_at_ms: manifest.archived_at_ms,
            stats: manifest.stats,
            soul_kept: manifest.soul_kept,
            soul_bytes: manifest.soul_bytes,
            pinned: manifest.pinned,
            eulogy: manifest.eulogy,
            summary: manifest.summary.clone(),
            node_id: manifest.orca.node_id.clone(),
            sessions: manifest
                .sessions
                .iter()
                .filter(|s| s.role != Role::Lineage)
                .map(|s| s.id.clone())
                .collect(),
            forgotten: false,
        }
    }
}
