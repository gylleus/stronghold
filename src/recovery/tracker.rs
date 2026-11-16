//! Background roster writer. The UI only offers snapshots; slow disk and Orca reads stay here.
use super::{
    Row, Status,
    live::{Census, detect},
    store::Store,
};
use crate::{
    clan::ClanData,
    graveyard::{Agent, Cause, Evidence, Sources, certify, queue::Queue},
    model::{ClanSnapshot, NodeKind},
};
use anyhow::Result;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

pub struct Tracker {
    tx: crossbeam_channel::Sender<(ClanSnapshot, ClanData)>,
    last: Option<i64>,
}
impl Default for Tracker {
    fn default() -> Self {
        Self::new()
    }
}
impl Tracker {
    pub fn new() -> Self {
        let (tx, rx) = crossbeam_channel::bounded::<(ClanSnapshot, ClanData)>(1);
        std::thread::Builder::new()
            .name("recovery-roster".into())
            .spawn(move || {
                let sources = Sources::from_env();
                loop {
                    let result = match rx.recv_timeout(std::time::Duration::from_secs(15)) {
                        Ok((snapshot, data)) => observe(&snapshot, &data, &sources),
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => maintain(&sources),
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    };
                    if let Err(e) = result {
                        log::warn!("recovery: roster unchanged: {e:#}");
                    }
                }
            })
            .expect("recovery roster thread");
        Self { tx, last: None }
    }
    pub fn submit(&mut self, snapshot: &ClanSnapshot, data: &ClanData) {
        if data.runtime_id.is_none()
            || self.last == data.terminals_polled_at_ms
            || self.tx.is_full()
        {
            return;
        }
        if self.tx.try_send((snapshot.clone(), data.clone())).is_ok() {
            self.last = data.terminals_polled_at_ms;
        }
    }
}

pub fn refresh(sources: &Sources) -> Result<Census> {
    let known = Store::new(&sources.data_dir).lock()?.state.roster.clone();
    let c = Census::read(sources, &known)?;
    let mut state = Store::new(&sources.data_dir).lock()?;
    let closed = Queue::in_dir(&sources.data_dir).latest()?;
    detect(&mut state.state, &c, &closed);
    state.save()?;
    Ok(c)
}
pub(super) fn expired(state: &super::store::State, c: &Census) -> Vec<String> {
    state
        .fallen
        .values()
        .filter(|f| {
            matches!(f.status, Status::Pending | Status::Attempted)
                && f.held_since.is_none()
                && c.now - f.at_ms >= super::WEEK_MS
        })
        .filter(|f| {
            !c.has_handle(f.row.handle())
                && !f.row.session().is_some_and(|id| c.session_live(id))
                && c.uncertainty(&f.row).is_none()
                && f.raised_as.as_ref().is_none_or(|h| !c.has_handle(h))
        })
        .map(|f| f.id.clone())
        .collect()
}
fn maintain(sources: &Sources) -> Result<()> {
    if let Some(_batch) =
        crate::graveyard::store::try_summon_lock(&sources.data_dir, "recovery-batch")?
    {
        Store::new(&sources.data_dir)
            .lock()?
            .maintain(crate::control::server::now_ms())?;
    }
    Ok(())
}
fn observe(snapshot: &ClanSnapshot, data: &ClanData, sources: &Sources) -> Result<()> {
    maintain(sources)?;
    if data.failed_polls != 0 || data.terminals_truncated || data.runtime_id.is_none() {
        return Ok(());
    }
    let c = refresh(sources)?;
    record_observation(snapshot, data, sources, &c)
}
pub(super) fn record_observation(
    snapshot: &ClanSnapshot,
    data: &ClanData,
    sources: &Sources,
    c: &Census,
) -> Result<()> {
    if data.runtime_id.as_deref() != Some(&c.runtime) {
        return Ok(());
    }
    let metadata: std::collections::BTreeMap<_, _> = c
        .identities
        .iter()
        .filter_map(|(handle, ev)| {
            let identity = ev.identity.as_ref()?;
            let path = Path::new(identity.path.as_deref()?);
            let agent = c
                .terminals
                .iter()
                .find(|t| &t.handle == handle)?
                .effective_identity()?;
            let agent = match agent {
                crate::orca::AgentIdentity::Claude => Agent::Claude,
                crate::orca::AgentIdentity::Codex => Agent::Codex,
                _ => return None,
            };
            Some((handle.clone(), metadata(path, agent).ok()?))
        })
        .collect();
    let mut locked = Store::new(&sources.data_dir).lock()?;
    let expired = expired(&locked.state, c);
    if !expired.is_empty()
        && let Some(_batch) =
            crate::graveyard::store::try_summon_lock(&sources.data_dir, "recovery-batch")?
    {
        locked.dismiss(&expired, c.now)?;
    }
    let deaths = Queue::in_dir(&sources.data_dir).latest()?;
    for node in snapshot.nodes.iter().filter(|n| {
        n.live
            && !matches!(
                n.kind,
                NodeKind::King | NodeKind::Subagent | NodeKind::Inspector | NodeKind::Lorekeeper
            )
    }) {
        let Some(t) = node
            .terminal_handle
            .as_ref()
            .and_then(|h| c.terminals.iter().find(|t| &t.handle == h))
        else {
            continue;
        };
        if c.bare.contains(&t.handle)
            || t.agent_process == crate::orca::processes::AgentProcess::Absent
        {
            continue;
        }
        let old = locked
            .state
            .roster
            .get(&t.handle)
            .filter(|r| r.pty == t.pty_id && r.incarnation == t.incarnation_id);
        let first = old.map_or(c.now, |r| r.first_seen_ms);
        if deaths.iter().any(|e| {
            e.counts()
                && matches!(
                    e.cert.cause,
                    Cause::Closed | Cause::Finished | Cause::WorktreeRemoved
                )
                && e.cert.handle.as_deref() == Some(&t.handle)
                && e.cert.died_at_ms >= first
        }) {
            continue;
        }
        let ev = c.identities.get(&t.handle).cloned().unwrap_or_default();
        let identity = ev.identity;
        let mut copy = node.clone();
        // certify excludes the Envoy; list it so its step can name the restricted launcher.
        if copy.kind == NodeKind::Envoy {
            copy.kind = NodeKind::Terminal;
            copy.worktree_path = None;
            copy.branch = None;
        }
        let agent = match t.effective_identity() {
            Some(crate::orca::AgentIdentity::Claude) => Some(Agent::Claude),
            Some(crate::orca::AgentIdentity::Codex) => Some(Agent::Codex),
            _ => old.map(|r| r.dwarf.agent),
        };
        let Some(mut dwarf) = certify(
            &copy,
            snapshot,
            Cause::Unknown,
            Evidence {
                pane_key: crate::claude::HookMappings::pane_key(t),
                orca_worktree_id: t.worktree_id.clone(),
                session_ids: identity
                    .as_ref()
                    .map(|i| vec![i.id.clone()])
                    .unwrap_or_default(),
                agent,
                died_at_ms: c.now,
                ..Default::default()
            },
        ) else {
            continue;
        };
        dwarf.kind = Some(node.kind);
        dwarf.worktree = node.worktree_path.clone();
        dwarf.branch = node.branch.clone();
        // Certificate timestamps are not observations; keep them stable until a real death.
        dwarf.died_at_ms = 0;
        let meta = metadata.get(&t.handle);
        let mut identity = identity;
        if let (Some(i), Some(meta)) = (&mut identity, &meta)
            && i.cwd.is_none()
        {
            i.cwd = meta.cwd.clone();
        }
        let saved_settings = c.settings.get(&t.handle);
        let prior_settings =
            old.filter(|r| r.identity.as_ref().map(|i| &i.id) == identity.as_ref().map(|i| &i.id));
        let mut row = Row {
            dwarf,
            runtime_id: c.runtime.clone(),
            first_seen_ms: first,
            last_seen_ms: c.now,
            identity,
            identity_problem: ev.problem,
            incarnation: t.incarnation_id.clone(),
            pty: t.pty_id.clone(),
            model: meta
                .as_ref()
                .and_then(|m| m.model.clone())
                .or_else(|| saved_settings.and_then(|s| s.0.clone()))
                .or_else(|| prior_settings.and_then(|r| r.model.clone())),
            effort: meta
                .as_ref()
                .and_then(|m| m.effort.clone())
                .or_else(|| saved_settings.and_then(|s| s.1.clone()))
                .or_else(|| prior_settings.and_then(|r| r.effort.clone())),
            parked: node.is_parked(),
            state: node.state,
            lost_in_runtime: None,
            restart_at_ms: None,
        };
        if let Some(old) = old
            && c.now - old.last_seen_ms < 30_000
            && super::live::transcript_modified(&row).is_none_or(|at| at <= old.last_seen_ms)
        {
            row.last_seen_ms = old.last_seen_ms;
        }
        locked.state.roster.insert(t.handle.clone(), row);
    }
    locked.save()
}

#[derive(Default)]
pub struct Metadata {
    pub id: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}
/// Scan the first line and recent metadata without retaining transcript prose.
pub fn metadata(path: &Path, agent: Agent) -> Result<Metadata> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut first = String::new();
    BufReader::new((&mut f).take(1024 * 1024)).read_line(&mut first)?;
    let start = len.saturating_sub(256 * 1024);
    f.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    let tail = String::from_utf8_lossy(&bytes);
    let mut m = Metadata::default();
    for line in std::iter::once(first.as_str()).chain(tail.lines().skip(usize::from(start > 0))) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if agent == Agent::Codex {
            let p = &v["payload"];
            if v["type"] == "session_meta" {
                m.id = p["id"].as_str().map(str::to_owned);
                m.cwd = p["cwd"].as_str().map(str::to_owned);
            }
            if v["type"] == "turn_context" {
                m.model = p["model"].as_str().map(str::to_owned).or(m.model);
                m.effort = p["effort"].as_str().map(str::to_owned).or(m.effort);
            }
        } else {
            m.id = v["sessionId"].as_str().map(str::to_owned).or(m.id);
            m.cwd = v["cwd"].as_str().map(str::to_owned).or(m.cwd);
            if v["type"] == "assistant" && v["isSidechain"] != true {
                m.model = v["message"]["model"]
                    .as_str()
                    .filter(|s| !s.starts_with('<'))
                    .map(str::to_owned)
                    .or(m.model);
                m.effort = v["effort"].as_str().map(str::to_owned).or(m.effort);
            }
        }
    }
    Ok(m)
}
