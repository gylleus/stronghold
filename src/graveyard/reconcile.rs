//! Buries dwarves that died without Stronghold closing them (a closed tab, a crash, an exited
//! agent), snapshots parked dwarves weekly and buries idle transcripts. Nothing older than
//! [`State::since_ms`] is buried.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::manifest::{Agent, Cause, DeathCertificate, IndexEntry};
use super::queue::Entry;
use super::{Graveyard, Sources};
use crate::claude::hook::{HookRecord, SESSION_MAP_FILE, hook_records};
use crate::claude::sessions::SessionLocator;

const STATE_FILE: &str = "graveyard-state.json";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// A transcript idle this long is buried, ahead of Claude's 30-day sweep.
const AGING_MS: i64 = 21 * DAY_MS;
/// How often a parked dwarf is snapshotted.
const SNAPSHOT_EVERY_MS: i64 = 7 * DAY_MS;
/// Reconciles a dwarf must be missing in before it counts as vanished.
const MISSING_ROUNDS: u32 = 2;
/// A pane with a record younger than this may simply not be listed yet.
const PANE_SETTLE_MS: i64 = 10 * 60 * 1000;

/// Causes that end a life, as opposed to a snapshot taken while it goes on.
const DEATHS: [Cause; 5] = [
    Cause::Closed,
    Cause::Finished,
    Cause::WorktreeRemoved,
    Cause::Vanished,
    Cause::Restart,
];

/// What the app saw this tick.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    /// Live dwarves, certified with a placeholder cause.
    pub live: Vec<DeathCertificate>,
    pub live_panes: BTreeSet<String>,
    /// Sessions mapped to live terminals: a dwarf whose session lives on hasn't vanished.
    pub live_sessions: BTreeSet<String>,
    /// The terminal list is current. Nothing vanishes and nothing is snapshotted otherwise.
    pub fresh: bool,
    /// Node ids of the parked dwarves among `live`.
    pub parked: BTreeSet<String>,
}

/// A dwarf the app has seen alive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Its latest certificate template; session ids accumulate over its life.
    pub cert: DeathCertificate,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    /// Reconciles in a row it was missing in.
    #[serde(default)]
    pub missing: u32,
}

/// The panes and sessions of the dwarves seen alive.
struct SeenKeys {
    panes: BTreeSet<String>,
    sessions: BTreeSet<String>,
}

impl Seen {
    fn keys<'a>(seen: impl Iterator<Item = &'a Seen>) -> SeenKeys {
        let mut keys = SeenKeys {
            panes: BTreeSet::new(),
            sessions: BTreeSet::new(),
        };
        for s in seen {
            keys.panes.extend(s.cert.pane_key.clone());
            keys.sessions.extend(s.cert.session_ids.iter().cloned());
        }
        keys
    }
}

/// The reconciler's memory, in `<data dir>/graveyard-state.json`; only the embalmer writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// When the graveyard first ran.
    pub since_ms: i64,
    #[serde(default)]
    pub seen: BTreeMap<String, Seen>,
    /// When each parked dwarf was last snapshotted.
    #[serde(default)]
    pub snapshots: BTreeMap<String, i64>,
    #[serde(default)]
    pub last_reconcile_ms: i64,
    #[serde(default)]
    pub last_prune_ms: i64,
}

impl State {
    /// The saved state, or a fresh one starting now.
    pub fn load(data_dir: &Path, now_ms: i64) -> Self {
        fs::read(data_dir.join(STATE_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Self {
                since_ms: now_ms,
                last_prune_ms: now_ms,
                ..Self::default()
            })
    }

    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        let mut tmp = tempfile::Builder::new().prefix(".").tempfile_in(data_dir)?;
        serde_json::to_writer_pretty(&mut tmp, self)?;
        tmp.flush()?;
        tmp.persist(data_dir.join(STATE_FILE))?;
        Ok(())
    }
}

/// A session-map pane: what ran in one Orca pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pane {
    pub key: String,
    pub session_ids: Vec<String>,
    pub cwd: Option<String>,
    pub worktree_id: Option<String>,
    /// Its newest record.
    pub last_at_ms: i64,
}

/// The session map's panes, leaving out the Envoy's and the maintenance passes'.
pub fn panes(records: impl Iterator<Item = HookRecord>) -> Vec<Pane> {
    let mut panes: BTreeMap<String, Pane> = BTreeMap::new();
    for r in records {
        if r.cwd.as_deref().is_some_and(super::certify::is_home)
            || r.worktree_id
                .as_deref()
                .is_some_and(super::certify::is_home)
        {
            continue;
        }
        let Some(key) = r.pane_key.filter(|k| !k.is_empty()) else {
            continue;
        };
        let pane = panes.entry(key.clone()).or_insert_with(|| Pane {
            key,
            ..Pane::default()
        });
        if !pane.session_ids.contains(&r.session_id) {
            pane.session_ids.push(r.session_id);
        }
        if r.at >= pane.last_at_ms {
            pane.last_at_ms = r.at;
            pane.cwd = r.cwd.or(pane.cwd.take());
            pane.worktree_id = r.worktree_id.or(pane.worktree_id.take());
        }
    }
    panes
        .into_values()
        .filter(|p| !p.cwd.as_deref().is_some_and(super::certify::is_home))
        .collect()
}

/// The session map in `data_dir`, as panes.
pub fn read_panes(data_dir: &Path) -> Vec<Pane> {
    let text = fs::read_to_string(data_dir.join(SESSION_MAP_FILE)).unwrap_or_default();
    panes(hook_records(&text))
}

/// A certificate for a pane nobody saw as a node.
pub fn pane_certificate(pane: &Pane, cause: Cause, died_at_ms: i64) -> DeathCertificate {
    let label = pane
        .cwd
        .as_deref()
        .and_then(|c| Path::new(c).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| pane.key.clone());
    DeathCertificate {
        node_id: format!("pane:{}", pane.key),
        handle: None,
        label,
        name: None,
        kind: None,
        agent: Agent::Claude,
        repo: pane.cwd.as_deref().and_then(crate::model::repo_of),
        worktree: pane.cwd.clone(),
        orca_worktree_id: pane.worktree_id.clone(),
        branch: None,
        head: None,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        pane_key: Some(pane.key.clone()),
        session_ids: pane.session_ids.clone(),
        cause,
        finish: None,
        last_status: None,
        archive: None,
        previous_ghost: None,
        note: None,
        died_at_ms,
    }
}

/// Updates `state.seen` from `inputs` and, when `due`, returns the certificates for vanished,
/// aging and parked dwarves. `entries` is the queue as read after `inputs` was taken.
pub fn reconcile(
    state: &mut State,
    inputs: &Inputs,
    entries: &[Entry],
    graveyard: &Graveyard,
    sources: &Sources,
    due: bool,
    now_ms: i64,
) -> Vec<Entry> {
    let holds = crate::recovery::store::Holds::load(&sources.data_dir);
    state.seen.retain(|_, seen| !holds.retired(&seen.cert));
    see(state, inputs, now_ms);
    if !due {
        return Vec::new();
    }
    let ghosts = graveyard.all_entries().unwrap_or_else(|e| {
        log::warn!("graveyard: reading the index: {e:#}");
        Vec::new()
    });
    // Panes and sessions of every dwarf seen so far, including those about to be certified
    // vanished: a pane Orca re-keyed still belongs to its dwarf.
    let seen = Seen::keys(state.seen.values());
    let mut out = Vec::new();
    if inputs.fresh {
        out.extend(vanished(state, inputs, entries, now_ms, &holds));
    }
    let panes = unseen_panes(state, &seen, inputs, entries, &ghosts, sources);
    if inputs.fresh {
        out.extend(
            panes
                .iter()
                .filter(|p| p.last_at_ms + PANE_SETTLE_MS <= now_ms)
                .map(|p| Entry::new(pane_certificate(p, Cause::Vanished, p.last_at_ms), now_ms)),
        );
    }
    out.extend(aging(state, &panes, &ghosts, sources, now_ms));
    if inputs.fresh {
        out.extend(parked(state, inputs, now_ms));
    }
    out.retain(|e| {
        e.cert.cause == Cause::Snapshot || (!holds.holds(&e.cert) && !holds.retired(&e.cert))
    });
    out
}

/// Records every live dwarf, accumulating its session ids.
fn see(state: &mut State, inputs: &Inputs, now_ms: i64) {
    for cert in &inputs.live {
        let seen = state
            .seen
            .entry(cert.node_id.clone())
            .or_insert_with(|| Seen {
                cert: cert.clone(),
                first_seen_ms: now_ms,
                last_seen_ms: now_ms,
                missing: 0,
            });
        let mut sessions = seen.cert.session_ids.clone();
        for id in &cert.session_ids {
            if !sessions.contains(id) {
                sessions.push(id.clone());
            }
        }
        seen.cert = DeathCertificate {
            session_ids: sessions,
            ..cert.clone()
        };
        seen.last_seen_ms = now_ms;
        seen.missing = 0;
    }
}

/// Seen dwarves gone for [`MISSING_ROUNDS`] reconciles with no death recorded since they were
/// first seen. Each one leaves `seen` once it is accounted for.
fn vanished(
    state: &mut State,
    inputs: &Inputs,
    entries: &[Entry],
    now_ms: i64,
    holds: &crate::recovery::store::Holds,
) -> Vec<Entry> {
    let live: BTreeSet<&str> = inputs.live.iter().map(|c| c.node_id.as_str()).collect();
    let mut out = Vec::new();
    state.seen.retain(|node, seen| {
        let c = &seen.cert;
        if holds.holds(c) {
            seen.missing = 0;
            return true;
        }
        // Its terminal still listed is not enough: an exited agent leaves a shell behind.
        let alive = live.contains(node.as_str())
            || c.session_ids
                .iter()
                .any(|s| inputs.live_sessions.contains(s));
        if alive {
            seen.missing = 0;
            return true;
        }
        let died = entries.iter().any(|e| {
            e.cert.node_id == *node
                && e.counts()
                && DEATHS.contains(&e.cert.cause)
                && e.cert.died_at_ms >= seen.first_seen_ms
        });
        if died {
            return false;
        }
        seen.missing += 1;
        if seen.missing < MISSING_ROUNDS {
            return true;
        }
        let cert = DeathCertificate {
            cause: Cause::Vanished,
            died_at_ms: seen.last_seen_ms,
            ..c.clone()
        };
        out.push(Entry::new(cert, now_ms));
        false
    });
    out
}

/// Session-map panes active since the graveyard began, not live, not seen as a node, not
/// queued, and with no session in a ghost.
fn unseen_panes(
    state: &State,
    seen: &SeenKeys,
    inputs: &Inputs,
    entries: &[Entry],
    ghosts: &[IndexEntry],
    sources: &Sources,
) -> Vec<Pane> {
    let locator = SessionLocator::new(&sources.claude_projects);
    let queued: BTreeSet<&str> = entries
        .iter()
        .filter(|e| e.counts())
        .filter_map(|e| e.cert.pane_key.as_deref())
        .collect();
    let buried: BTreeSet<&str> = ghosts
        .iter()
        .flat_map(|g| g.sessions.iter().map(String::as_str))
        .collect();
    read_panes(&sources.data_dir)
        .into_iter()
        .filter(|p| p.last_at_ms >= state.since_ms)
        .filter(|p| !inputs.live_panes.contains(&p.key))
        .filter(|p| !seen.panes.contains(&p.key) && !queued.contains(p.key.as_str()))
        .filter(|p| {
            !p.session_ids.iter().any(|s| {
                buried.contains(s.as_str())
                    || seen.sessions.contains(s)
                    || inputs.live_sessions.contains(s)
            })
        })
        // A pane whose transcripts are all gone has nothing left to bury.
        .filter(|p| {
            let cwd = p.cwd.as_deref().map(Path::new);
            p.session_ids
                .iter()
                .any(|s| locator.find_session(s, cwd).is_some())
        })
        .collect()
}

/// Claude sessions of seen dwarves and of `panes` idle for [`AGING_MS`] and not held by a
/// ghost at that write.
fn aging(
    state: &State,
    panes: &[Pane],
    ghosts: &[IndexEntry],
    sources: &Sources,
    now_ms: i64,
) -> Vec<Entry> {
    let locator = SessionLocator::new(&sources.claude_projects);
    let templates = state
        .seen
        .values()
        .map(|s| s.cert.clone())
        .filter(|c| c.agent == Agent::Claude)
        .chain(panes.iter().map(|p| pane_certificate(p, Cause::Aging, 0)));
    let mut out = Vec::new();
    for template in templates {
        let worktree = template.worktree.as_deref().map(Path::new);
        // One burial per dwarf, at its newest idle session no ghost holds yet.
        let idle = template
            .session_ids
            .iter()
            .filter_map(|id| Some((id, locator.find_session(id, worktree)?.modified_ms)))
            .filter(|(id, mtime)| {
                now_ms - mtime >= AGING_MS
                    && !ghosts.iter().any(|g| {
                        g.sessions.contains(id)
                            && (g.archived_at_ms.is_some() || g.died_at_ms >= *mtime)
                    })
            })
            .max_by_key(|(_, mtime)| *mtime);
        if let Some((id, mtime)) = idle {
            let cert = DeathCertificate {
                cause: Cause::Aging,
                died_at_ms: mtime,
                ..template.clone()
            };
            out.push(Entry::with_id(format!("aging:{id}:{mtime}"), cert, now_ms));
        }
    }
    out
}

/// Parked dwarves due their weekly snapshot.
fn parked(state: &mut State, inputs: &Inputs, now_ms: i64) -> Vec<Entry> {
    state
        .snapshots
        .retain(|node, _| inputs.parked.contains(node));
    let mut out = Vec::new();
    for cert in inputs
        .live
        .iter()
        .filter(|c| inputs.parked.contains(&c.node_id))
    {
        let last = state
            .snapshots
            .get(&cert.node_id)
            .copied()
            .unwrap_or(i64::MIN);
        if now_ms.saturating_sub(last) < SNAPSHOT_EVERY_MS {
            continue;
        }
        state.snapshots.insert(cert.node_id.clone(), now_ms);
        let cert = DeathCertificate {
            cause: Cause::Snapshot,
            died_at_ms: now_ms,
            ..cert.clone()
        };
        out.push(Entry::new(cert, now_ms));
    }
    out
}
