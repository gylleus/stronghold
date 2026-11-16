//! Read-only runtime census and session identity evidence.
use super::{Fallen, Identity, IdentitySource, Restart, Row, Status, store::State};
use crate::{
    claude::{
        hook,
        sessions::{HookMappings, SessionLocator, SessionMatch},
    },
    codex::RolloutLocator,
    graveyard::Sources,
    orca::{OrcaClient, Terminal, TerminalList, Worker, processes::AgentProcess},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

#[derive(Debug, Clone, Default)]
pub struct Evidence {
    pub identity: Option<Identity>,
    pub problem: Option<String>,
}
#[derive(Debug, Clone, Default)]
pub struct Census {
    pub runtime: String,
    pub runtime_started_ms: Option<i64>,
    pub fresh: bool,
    pub terminals: Vec<Terminal>,
    pub workers: Vec<Worker>,
    pub identities: BTreeMap<String, Evidence>,
    pub bare: BTreeSet<String>,
    pub settings: BTreeMap<String, (Option<String>, Option<String>)>,
    pub processes: BTreeMap<String, super::processes::Tree>,
    pub boot_ms: Option<i64>,
    pub now: i64,
}

pub fn runtime(client: &OrcaClient) -> Result<String> {
    let s = client.call_value(&["status"])?;
    ensure!(
        s["runtime"]["reachable"] == true && s["runtime"]["state"] == "ready",
        "Orca runtime is not reachable and ready"
    );
    Ok(s["runtime"]["runtimeId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Orca has no runtime id")?
        .into())
}

impl Census {
    pub fn read(sources: &Sources, known: &BTreeMap<String, Row>) -> Result<Self> {
        let client = OrcaClient::new().without_sender_identity();
        let before = runtime(&client)?;
        let list = client.terminal_list()?;
        ensure!(!list.truncated, "Orca terminal list is truncated");
        let mut terminals = list.terminals;
        let processes = client.agent_processes(&terminals)?;
        for t in &mut terminals {
            t.agent_process = processes.get(&t.handle).cloned().unwrap_or_default();
        }
        let bare = crate::plain_terminal::recovery_bare(&client, &terminals).unwrap_or_default();
        let now = crate::control::server::now_ms();
        let saved = super::store::Store::new(&sources.data_dir)
            .lock()?
            .state
            .fallen;
        let mut known = known.clone();
        seed_raised(&mut known, &saved, &terminals, &before, now);
        let (identities, settings) = identify(&terminals, &bare, &known, sources, now);
        let workers = client.worker_list(None)?.workers;
        let process_trees = super::processes::sample(&client, &terminals).unwrap_or_default();
        let runtime_started_ms = runtime_started(&before);
        ensure!(
            runtime(&client)? == before,
            "Orca changed during the terminal census"
        );
        Ok(Self {
            runtime: before,
            runtime_started_ms,
            fresh: true,
            terminals,
            workers,
            identities,
            settings,
            processes: process_trees,
            bare,
            boot_ms: boot_time(),
            now,
        })
    }
    pub fn has_handle(&self, h: &str) -> bool {
        self.terminals.iter().any(|t| t.handle == h)
    }
    pub fn session_live(&self, id: &str) -> bool {
        self.identities
            .values()
            .any(|e| e.identity.as_ref().is_some_and(|i| i.id == id))
    }
    fn session_running(&self, id: &str) -> bool {
        self.terminals.iter().any(|t| {
            matches!(t.agent_process, AgentProcess::Running { .. })
                && self
                    .identities
                    .get(&t.handle)
                    .is_some_and(|e| e.identity.as_ref().is_some_and(|i| i.id == id))
        })
    }
    pub fn uncertainty(&self, row: &Row) -> Option<String> {
        let Some(boundary) = self.restart_boundary(row) else {
            return Some("restart time is unavailable; cannot exclude a resumed session".into());
        };
        if transcript_modified(row).is_some_and(|at| at > boundary) {
            return Some("session transcript was modified after the restart".into());
        }
        if let Some(id) = row.session()
            && self.session_live(id)
            && !self.session_running(id)
        {
            return Some(
                "saved session identity is present but its live process is unproven".into(),
            );
        }
        self.terminals
            .iter()
            .find(|t| {
                if self.bare.contains(&t.handle) {
                    return false;
                }
                let e = self.identities.get(&t.handle);
                let unknown = e.is_none_or(|e| e.identity.is_none() || e.problem.is_some());
                if !unknown {
                    return false;
                }
                let tree = self.processes.get(&t.handle);
                let in_worktree = t
                    .worktree_path
                    .as_deref()
                    .is_some_and(|p| under(p, row.path()))
                    || tree.is_some_and(|p| p.cwds.iter().any(|cwd| under(cwd, row.path())));
                let names_session = row.session().is_some_and(|id| {
                    tree.is_some_and(|p| {
                        p.commands
                            .iter()
                            .any(|command| command.split_whitespace().any(|arg| arg == id))
                    })
                });
                let same_agent = matches!(
                    (t.effective_identity(), row.dwarf.agent),
                    (
                        Some(crate::orca::AgentIdentity::Claude),
                        crate::graveyard::Agent::Claude
                    ) | (
                        Some(crate::orca::AgentIdentity::Codex),
                        crate::graveyard::Agent::Codex
                    )
                );
                in_worktree || names_session || (tree.is_none_or(|p| !p.sampled) && same_agent)
            })
            .map(|t| format!("session identity is uncertain on {}", t.handle))
    }
    pub fn restart_boundary(&self, row: &Row) -> Option<i64> {
        self.boot_ms
            .filter(|at| *at > row.last_seen_ms)
            .or(self.runtime_started_ms)
    }
    pub fn available(&self, row: &Row, prior: Option<&str>) -> Result<Vec<String>> {
        ensure!(
            self.fresh && !self.runtime.is_empty(),
            "no fresh runtime census"
        );
        ensure!(
            !self.has_handle(row.handle()),
            "original terminal is still present"
        );
        if let Some(h) = prior {
            ensure!(
                !self.has_handle(h),
                "previous launch terminal {h} is still present"
            );
        }
        if let Some(id) = row.session() {
            ensure!(!self.session_live(id), "session {id} is already live");
        }
        if let Some(problem) = self.uncertainty(row) {
            bail!(problem);
        }
        let terminals = self
            .terminals
            .iter()
            .filter(|t| {
                !(self.bare.contains(&t.handle)
                    && row.dwarf.pane_key.is_some()
                    && HookMappings::pane_key(t) == row.dwarf.pane_key)
            })
            .cloned()
            .collect();
        let workers = self
            .workers
            .iter()
            .filter(|w| {
                !(self.runtime != row.runtime_id
                    && row.dwarf.dispatch_id.as_deref() == Some(w.dispatch_id.as_str())
                    && w.agent_terminal_handle.as_deref() == Some(row.handle())
                    && !self.has_handle(row.handle()))
            })
            .cloned()
            .collect();
        crate::worktrees::who_works_in(
            row.path(),
            Ok(TerminalList {
                terminals,
                ..Default::default()
            }),
            Ok(workers),
        )
        .map_err(anyhow::Error::msg)
    }
    pub fn duplicates(&self) -> BTreeMap<String, Vec<String>> {
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (h, e) in &self.identities {
            if let Some(i) = &e.identity {
                by.entry(i.id.clone()).or_default().push(h.clone());
            }
        }
        by.retain(|_, v| v.len() > 1);
        by
    }
}

pub(super) fn seed_raised(
    known: &mut BTreeMap<String, Row>,
    fallen: &BTreeMap<String, Fallen>,
    terminals: &[Terminal],
    runtime: &str,
    now: i64,
) {
    for f in fallen.values().filter(|f| f.status == Status::Raised) {
        let Some(t) = f
            .raised_as
            .as_ref()
            .and_then(|h| terminals.iter().find(|t| &t.handle == h))
        else {
            continue;
        };
        known.entry(t.handle.clone()).or_insert_with(|| {
            let mut row = f.row.clone();
            row.dwarf.handle = Some(t.handle.clone());
            row.dwarf.node_id = crate::model::NodeId::terminal(&t.handle).to_string();
            row.runtime_id = runtime.into();
            row.pty = t.pty_id.clone();
            row.incarnation = t.incarnation_id.clone();
            row.first_seen_ms = now;
            row
        });
    }
}

fn under(path: impl AsRef<Path>, worktree: &str) -> bool {
    let path = path.as_ref();
    path.starts_with(worktree)
        || fs::canonicalize(path)
            .ok()
            .zip(fs::canonicalize(worktree).ok())
            .is_some_and(|(p, w)| p.starts_with(w))
}

pub fn transcript_modified(row: &Row) -> Option<i64> {
    let path = row.identity.as_ref()?.path.as_ref()?;
    let at = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    i64::try_from(at.as_millis()).ok()
}

pub fn detect(state: &mut State, c: &Census, closed: &[crate::graveyard::queue::Entry]) {
    if !c.fresh || c.runtime.is_empty() {
        return;
    }
    state.roster.retain(|_, row| {
        if closed.iter().any(|e| {
            e.counts()
                && matches!(
                    e.cert.cause,
                    crate::graveyard::Cause::Closed
                        | crate::graveyard::Cause::Finished
                        | crate::graveyard::Cause::WorktreeRemoved
                )
                && (e.cert.node_id == row.dwarf.node_id
                    || (e.cert.handle.is_some() && e.cert.handle == row.dwarf.handle))
                && e.cert.died_at_ms >= row.first_seen_ms
        }) {
            return false;
        }
        if let Some(t) = c.terminals.iter().find(|t| t.handle == row.handle()) {
            return t.agent_process != AgentProcess::Absent;
        }
        if state.fallen.contains_key(&row.id()) {
            return false;
        }
        if row.runtime_id == c.runtime {
            return false;
        }
        if row.session().is_some_and(|id| c.session_live(id)) {
            return !row.session().is_some_and(|id| c.session_running(id));
        }
        if c.uncertainty(row).is_some() {
            return true;
        }
        let reboot = c.boot_ms.filter(|at| *at > row.last_seen_ms);
        let f = Fallen {
            id: row.id(),
            restart_id: c.runtime.clone(),
            at_ms: reboot.unwrap_or(c.now),
            cause: if reboot.is_some() {
                Restart::Reboot
            } else {
                Restart::OrcaRestart
            },
            row: row.clone(),
            status: Status::Pending,
            attempts: 0,
            raised_as: None,
            error: None,
        };
        state.fallen.insert(f.id.clone(), f);
        false
    });
}

/// Hooks replace; guesses only fill an unknown identity.
pub fn merge_identity(old: Option<&Identity>, incoming: Evidence) -> Evidence {
    match (old, incoming.identity) {
        (_, Some(i)) if i.source == IdentitySource::Hook => Evidence {
            identity: Some(i),
            problem: incoming.problem,
        },
        (Some(old), Some(i)) if old.id != i.id => Evidence {
            identity: Some(old.clone()),
            problem: Some(
                "session sources disagree; waiting for an exact pane hook or matching evidence"
                    .into(),
            ),
        },
        (Some(old), None) => Evidence {
            identity: Some(old.clone()),
            problem: None,
        },
        (_, i) => Evidence {
            identity: i,
            problem: incoming.problem,
        },
    }
}

pub(super) fn choose_identity(
    old: Option<&Row>,
    exact: Option<Identity>,
    guess: Option<(Identity, i64)>,
    saved: Option<&Identity>,
    first: i64,
) -> Evidence {
    let mut ev = Evidence::default();
    if let Some(exact) = exact {
        ev.identity = Some(exact);
    } else if let Some((guess, _)) =
        guess.filter(|(i, mtime)| *mtime >= first || saved.is_some_and(|s| s.id == i.id))
    {
        ev.identity = Some(guess);
    } else {
        ev.identity = saved.cloned();
    }
    if ev.identity.is_none() {
        ev.problem = Some(
            concat!(
                "no authoritative session identity; waiting for a pane hook, ",
                "new transcript write or sleeping record"
            )
            .into(),
        );
    }
    if let (Some(i), Some(saved)) = (&ev.identity, saved)
        && i.id != saved.id
        && i.source != IdentitySource::Hook
    {
        ev.problem = Some("live and saved session identities disagree".into());
    }
    let incoming = ev.identity.is_some();
    let mut merged = merge_identity(old.and_then(|r| r.identity.as_ref()), ev);
    if !incoming && let Some(problem) = old.and_then(|r| r.identity_problem.clone()) {
        merged.problem = Some(problem);
    }
    merged
}

type Settings = BTreeMap<String, (Option<String>, Option<String>)>;
fn identify(
    terminals: &[Terminal],
    bare: &BTreeSet<String>,
    known: &BTreeMap<String, Row>,
    sources: &Sources,
    now: i64,
) -> (BTreeMap<String, Evidence>, Settings) {
    let hooks = hook::load_hook_mappings(&sources.data_dir.join(hook::SESSION_MAP_FILE));
    let locator = SessionLocator::new(&sources.claude_projects);
    let claude = locator.map_terminals_at(terminals, Some(&hooks), now);
    let codex = RolloutLocator::new(&sources.codex_sessions).map_terminals(terminals, now);
    let sleeping = sleeping().unwrap_or_default();
    let mut out = BTreeMap::new();
    let mut settings = BTreeMap::new();
    for t in terminals {
        if bare.contains(&t.handle) || t.agent_process == AgentProcess::Absent {
            out.insert(t.handle.clone(), Evidence::default());
            continue;
        }
        let old = known
            .get(&t.handle)
            .filter(|r| r.incarnation == t.incarnation_id && r.pty == t.pty_id);
        let first = old.map_or(now, |r| r.first_seen_ms);
        let pane = HookMappings::pane_key(t);
        let saved = pane.as_ref().and_then(|p| sleeping.get(p)).filter(|s| {
            s.worktree == t.worktree_id && t.effective_identity().is_none_or(|a| a == &s.agent)
        });
        let exact = pane
            .as_ref()
            .and_then(|p| hooks.by_pane_key.get(p))
            .filter(|_| t.effective_identity() != Some(&crate::orca::AgentIdentity::Codex))
            .map(|id| {
                let found = locator.find_session(id, t.worktree_path.as_deref().map(Path::new));
                Identity {
                    id: id.clone(),
                    path: found
                        .as_ref()
                        .map(|s| s.transcript_path.to_string_lossy().into_owned()),
                    cwd: found.and_then(|s| s.cwd_from_transcript),
                    source: IdentitySource::Hook,
                }
            });
        let guess = match claude.get(&t.handle) {
            Some(SessionMatch::Unique(s)) => Some((
                Identity {
                    id: s.session_id.clone(),
                    path: Some(s.transcript_path.to_string_lossy().into_owned()),
                    cwd: s.cwd_from_transcript.clone(),
                    source: IdentitySource::Locator,
                },
                s.modified_ms,
            )),
            _ => codex.get(&t.handle).filter(|m| !m.ambiguous).map(|m| {
                (
                    Identity {
                        id: m.rollout.session_id.clone(),
                        path: Some(m.rollout.path.to_string_lossy().into_owned()),
                        cwd: Some(m.rollout.cwd.clone()),
                        source: IdentitySource::Locator,
                    },
                    m.rollout.modified_ms,
                )
            }),
        };
        let ev = choose_identity(old, exact, guess, saved.map(|s| &s.identity), first);
        if let Some(saved) = saved
            && ev
                .identity
                .as_ref()
                .is_some_and(|i| i.id == saved.identity.id)
        {
            settings.insert(
                t.handle.clone(),
                (saved.model.clone(), saved.effort.clone()),
            );
        }
        out.insert(t.handle.clone(), ev);
    }
    (out, settings)
}
struct Saved {
    identity: Identity,
    agent: crate::orca::AgentIdentity,
    worktree: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

fn sleeping() -> Result<BTreeMap<String, Saved>> {
    let root = directories::BaseDirs::new()
        .context("no home")?
        .home_dir()
        .join("Library/Application Support/Orca");
    let index: Value = serde_json::from_slice(&fs::read(root.join("orca-profile-index.json"))?)?;
    let profile = index["activeProfileId"]
        .as_str()
        .context("no active Orca profile")?;
    ensure!(
        !profile.is_empty() && !profile.contains(['/', '\\']) && !matches!(profile, "." | ".."),
        "invalid profile"
    );
    let mut command = Command::new("/usr/bin/sqlite3");
    command
        .args(["-readonly", "-cmd", ".timeout 1000"])
        .arg(root.join("profiles").join(profile).join("profile-state.db"))
        .arg("SELECT payload FROM profile_state_documents WHERE domain='workspaceSession';");
    let out = crate::subprocess::output(&mut command, &[], std::time::Duration::from_secs(3))?;
    ensure!(out.status.success(), "sleeping store unavailable");
    let v: Value = serde_json::from_slice(&out.stdout)?;
    Ok(v["sleepingAgentSessionsByPaneKey"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, r)| {
            let p = &r["providerSession"];
            let id = p["id"].as_str()?.to_owned();
            let agent = serde_json::from_value(r["agent"].clone()).ok()?;
            (!id.is_empty()).then(|| {
                (
                    key.clone(),
                    Saved {
                        identity: Identity {
                            id,
                            path: p["transcriptPath"].as_str().map(str::to_owned),
                            cwd: p["cwd"].as_str().map(str::to_owned),
                            source: IdentitySource::Sleeping,
                        },
                        agent,
                        worktree: r["worktreeId"].as_str().map(str::to_owned),
                        model: p["model"].as_str().map(str::to_owned),
                        effort: p["effort"].as_str().map(str::to_owned),
                    },
                )
            })
        })
        .collect())
}
fn boot_time() -> Option<i64> {
    let out = Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.boottime"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    text.split("sec =")
        .nth(1)?
        .split(',')
        .next()?
        .trim()
        .parse::<i64>()
        .ok()?
        .checked_mul(1000)
}

fn runtime_started(runtime: &str) -> Option<i64> {
    let path = directories::BaseDirs::new()?
        .home_dir()
        .join("Library/Application Support/Orca/orca-runtime.json");
    let bytes = fs::read(&path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    if value["runtimeId"].as_str() != Some(runtime) {
        return None;
    }
    value["startedAt"].as_i64().or_else(|| {
        let m = fs::metadata(path).ok()?;
        let at = m.created().or_else(|_| m.modified()).ok()?;
        i64::try_from(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis()).ok()
    })
}
