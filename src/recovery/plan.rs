//! Reviewable plans include the exact command and wake text in their digest.
use super::{Fallen, Row, Status, live::Census};
use crate::{
    graveyard::Agent,
    model::{NodeKind, NodeState},
    spawn::{self, Resume, SpawnRequest, SpawnTarget},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Instant,
};

pub const BUILTIN: &str = include_str!("../../playbook/RESTART-WAKE-TEMPLATE.md");
fn yes() -> bool {
    true
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Args {
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub all: bool,
    #[serde(default = "yes")]
    pub dry_run: bool,
    #[serde(default)]
    pub retry: bool,
    pub plan_digest: Option<String>,
}
impl Args {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.all == self.ids.is_empty(),
            "choose ids or all=true, exclusively"
        );
        ensure!(!self.retry || !self.all, "retry requires explicit ids");
        ensure!(
            self.ids.iter().all(|s| !s.is_empty())
                && self.ids.iter().collect::<BTreeSet<_>>().len() == self.ids.len(),
            "ids must be nonempty and unique"
        );
        ensure!(
            self.dry_run || self.plan_digest.as_ref().is_some_and(|s| !s.is_empty()),
            "a real raise requires the dry run plan_digest"
        );
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    Free,
    Retry,
    Busy { who: Vec<String> },
    WorktreeMissing,
    SessionMissing,
    Blocked { reason: String },
}
impl Step {
    pub fn ready(&self) -> bool {
        matches!(self, Self::Free | Self::Retry)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub fallen: Fallen,
    pub held: bool,
    pub warnings: Vec<String>,
    pub step: Step,
    pub launch: Option<String>,
    pub prompt: String,
    pub ghost_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub rows: Vec<Item>,
    pub plan_digest: String,
    pub duplicates: std::collections::BTreeMap<String, Vec<String>>,
    pub warnings: Vec<String>,
}

pub fn wake(f: &Fallen, template: &str) -> String {
    if !matches!(
        f.row.state,
        NodeState::Working | NodeState::Stalled | NodeState::NeedsInput
    ) {
        return String::new();
    }
    let role = match f.row.dwarf.kind {
        Some(NodeKind::Worker) => concat!(
            "Treat your pre-restart dispatch as ended. Commit your WIP, send nothing on the ",
            "orchestration bus, and wait for your coordinator to re-dispatch you to this terminal."
        )
        .into(),
        Some(NodeKind::Coordinator) => format!(
            concat!(
                "Rebind with orca orchestration run-use --id {}. Call fallen_dwarves with include_settled=true to find your ",
                "raised workers, then put each back on the bus with spawn_session mode worker and ",
                "terminal set to its new handle."
            ),
            f.row.dwarf.run_id.as_deref().unwrap_or("<your run>")
        ),
        _ => String::new(),
    };
    let role = if f.row.parked {
        format!("{role} You were parked and will be parked again after launch; wait for Karl.")
    } else {
        role
    };
    template
        .split_once("\n---\n")
        .map_or(template, |(_, s)| s)
        .trim()
        .replace(
            "{time}",
            &jiff::Timestamp::from_millisecond(f.at_ms)
                .map(|t| {
                    t.to_zoned(jiff::tz::TimeZone::system())
                        .strftime("%Y-%m-%d %H:%M:%S %Z")
                        .to_string()
                })
                .unwrap_or_else(|_| f.at_ms.to_string()),
        )
        .replace("{cause}", f.cause.label())
        .replace("{worktree}", f.row.path())
        .replace("{role}", &role)
}
pub fn template() -> String {
    crate::playbook::Playbook::locate()
        .and_then(|p| p.read("RESTART-WAKE-TEMPLATE.md"))
        .unwrap_or_else(|_| BUILTIN.into())
}
pub fn request(item: &Item) -> Result<SpawnRequest> {
    let r = &item.fallen.row;
    Ok(SpawnRequest {
        target: SpawnTarget::Worktree {
            worktree_id: r
                .dwarf
                .orca_worktree_id
                .clone()
                .context("no Orca worktree id")?,
            path: r.path().into(),
        },
        agent: match r.dwarf.agent {
            Agent::Claude => spawn::Agent::Claude,
            Agent::Codex => spawn::Agent::Codex,
            Agent::Unknown => anyhow::bail!("unknown agent"),
        },
        model: r.model.clone(),
        effort: r.effort.clone(),
        prompt: item.prompt.clone(),
        label: Some(r.dwarf.label.clone()),
        linear_issue: None,
        resume: Some(Resume {
            session: r.session().context("no full session id")?.into(),
            fork: false,
        }),
    })
}
pub fn build(
    rows: Vec<Fallen>,
    c: &Census,
    worktrees: &[crate::orca::spawn::Worktree],
    retry: bool,
    template: &str,
) -> Plan {
    let mut items = Vec::new();
    for fallen in rows {
        let step = step(&fallen, c, worktrees, retry);
        let mut item = Item {
            prompt: wake(&fallen, template),
            held: fallen.status == Status::Pending && fallen.held_since.is_some(),
            warnings: if fallen
                .row
                .session()
                .is_some_and(|id| c.sleeping_wakes.get(id) == Some(&true))
            {
                vec!["Don't open its old tab in Orca after raising; Orca would resume the same session a second time".into()]
            } else {
                Vec::new()
            },
            fallen,
            step,
            launch: None,
            ghost_id: None,
        };
        match request(&item).and_then(|r| spawn::build_plan(&r).map_err(|e| anyhow::anyhow!(e.0))) {
            Ok(p) => {
                item.launch = p.steps.iter().find_map(|s| match s {
                    spawn::Step::CreateTerminal { command, .. } => Some(command.clone()),
                    _ => None,
                })
            }
            Err(e) if item.step.ready() => item.step = blocked(e.to_string()),
            Err(_) => {}
        }
        items.push(item);
    }
    items.sort_by_key(|i| (rank(i.fallen.row.dwarf.kind), i.fallen.id.clone()));
    let mut plan = Plan {
        rows: items,
        plan_digest: String::new(),
        duplicates: c.duplicates(),
        warnings: Vec::new(),
    };
    plan.update_digest();
    plan
}
fn blocked(reason: impl Into<String>) -> Step {
    Step::Blocked {
        reason: reason.into(),
    }
}
fn step(f: &Fallen, c: &Census, worktrees: &[crate::orca::spawn::Worktree], retry: bool) -> Step {
    let row = &f.row;
    match f.status {
        Status::Raised => return blocked("already raised"),
        Status::Dismissed => return blocked("dismissed"),
        Status::Released => return blocked("released to normal graveyard reconciliation"),
        Status::Attempted if !retry => {
            return blocked(
                "previous raise attempted; inspect its outcome and dry-run explicit ids with retry=true",
            );
        }
        _ => {}
    }
    if f.held_since.is_some() {
        return blocked(
            f.held_reason
                .as_deref()
                .unwrap_or("held by uncertain session ownership"),
        );
    }
    if row.dwarf.kind == Some(NodeKind::Envoy) {
        return blocked(
            "dedicated restricted launch required; start the Envoy from Stronghold (myr-yukl.12)",
        );
    }
    if let Some(problem) = &row.identity_problem {
        return blocked(problem);
    }
    if !Path::new(row.path()).is_dir() {
        return Step::WorktreeMissing;
    }
    if row
        .identity
        .as_ref()
        .is_none_or(|i| i.path.as_ref().is_none_or(|p| !Path::new(p).is_file()))
    {
        return Step::SessionMissing;
    }
    if let Err(error) = valid_session(row) {
        return blocked(error.to_string());
    }
    if row.dwarf.agent == Agent::Codex
        && row
            .identity
            .as_ref()
            .and_then(|i| i.cwd.as_deref())
            .is_none_or(|cwd| !same_path(cwd, row.path()))
    {
        return blocked(
            "Codex session cwd differs from its worktree root or is unknown; exact-directory recovery is required",
        );
    }
    if let Some(worktree) = worktrees
        .iter()
        .find(|w| Some(w.id.as_str()) == row.dwarf.orca_worktree_id.as_deref())
        && !same_branch(row.dwarf.branch.as_deref(), worktree.branch.as_deref())
    {
        return blocked(format!(
            "the worktree is now on {}",
            worktree
                .branch
                .as_deref()
                .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b))
                .unwrap_or("an unknown branch")
        ));
    }
    if !worktree_registered(row, worktrees) {
        return blocked("Orca no longer registers this exact worktree");
    }
    match c.available(row, f.raised_as.as_deref()) {
        Ok(who) if who.is_empty() => {
            if f.status == Status::Attempted {
                Step::Retry
            } else {
                Step::Free
            }
        }
        Ok(who) => Step::Busy { who },
        Err(error) => Step::Busy {
            who: vec![error.to_string()],
        },
    }
}
impl Plan {
    pub fn update_digest(&mut self) {
        self.plan_digest.clear();
        self.plan_digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&self.rows).expect("plan JSON"))
        );
    }
}
fn rank(k: Option<NodeKind>) -> u8 {
    match k {
        Some(NodeKind::Worker) => 0,
        Some(NodeKind::Coordinator) => 1,
        _ => 2,
    }
}
pub fn same_path(a: &str, b: &str) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
pub fn worktree_registered(row: &Row, worktrees: &[crate::orca::spawn::Worktree]) -> bool {
    worktrees.iter().any(|w| {
        Some(w.id.as_str()) == row.dwarf.orca_worktree_id.as_deref()
            && same_path(&w.path, row.path())
            && !w.is_archived
            && same_branch(row.dwarf.branch.as_deref(), w.branch.as_deref())
    })
}
fn same_branch(saved: Option<&str>, current: Option<&str>) -> bool {
    let short = |b: &str| b.strip_prefix("refs/heads/").unwrap_or(b).to_owned();
    saved.is_none_or(|a| current.is_some_and(|b| short(a) == short(b)))
}
pub fn valid_session(row: &Row) -> Result<()> {
    let identity = row.identity.as_ref().context("session identity unknown")?;
    ensure!(
        !identity.id.is_empty() && !identity.id.contains(['/', '\\']),
        "invalid session id"
    );
    if row.dwarf.agent == Agent::Codex {
        ensure!(identity.id.len() == 36, "Codex requires a full session id");
    }
    let m = super::tracker::metadata(
        Path::new(
            identity
                .path
                .as_deref()
                .context("transcript path missing")?,
        ),
        row.dwarf.agent,
    )?;
    ensure!(
        m.id.as_deref() == Some(&identity.id),
        "transcript identity does not match the roster"
    );
    if row.dwarf.agent == Agent::Codex {
        ensure!(m.cwd == identity.cwd, "Codex transcript cwd changed");
    }
    Ok(())
}

/// Travels with the queued spawn, so timeout cannot authorize a delayed launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    pub dir: PathBuf,
    pub item: Item,
    pub deadline: Instant,
    pub attempt: u32,
}
impl Guard {
    pub fn not_started(&self) -> Result<()> {
        let mut state = super::store::Store::new(&self.dir).lock()?;
        let f = state
            .state
            .fallen
            .get_mut(&self.item.fallen.id)
            .context("fallen row disappeared")?;
        ensure!(
            f.status == Status::Attempted
                && f.attempts == self.attempt
                && f.raised_as == self.item.fallen.raised_as,
            "raise attempt changed"
        );
        f.status = self.item.fallen.status;
        state.save()
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            Instant::now() < self.deadline,
            "raise deadline passed before launch"
        );
        let sources = crate::graveyard::Sources {
            data_dir: self.dir.clone(),
            ..crate::graveyard::Sources::from_env()
        };
        let state = super::store::Store::new(&self.dir).lock()?;
        let f = state
            .state
            .fallen
            .get(&self.item.fallen.id)
            .context("fallen row disappeared")?;
        ensure!(
            f.status == Status::Attempted && f.attempts == self.attempt,
            "raise attempt changed"
        );
        let known = state.state.roster.clone();
        drop(state);
        valid_session(&self.item.fallen.row)?;
        let c = Census::read(&sources, &known)?;
        let catalog = crate::orca::OrcaClient::new()
            .without_sender_identity()
            .worktree_list()?;
        ensure!(
            !catalog.truncated && worktree_registered(&self.item.fallen.row, &catalog.worktrees),
            "Orca worktree registration changed"
        );
        let who = c.available(&self.item.fallen.row, self.item.fallen.raised_as.as_deref())?;
        ensure!(who.is_empty(), "worktree became busy: {}", who.join(", "));
        ensure!(
            Instant::now() < self.deadline,
            "raise deadline passed during checks"
        );
        Ok(())
    }
    pub fn record(&self, handle: &str, complete: bool) -> Result<()> {
        let mut s = super::store::Store::new(&self.dir).lock()?;
        let f = s
            .state
            .fallen
            .get_mut(&self.item.fallen.id)
            .context("fallen row disappeared")?;
        ensure!(
            f.attempts == self.attempt && f.status == Status::Attempted,
            "raise attempt changed"
        );
        f.raised_as = Some(handle.into());
        if complete {
            let now = crate::control::server::now_ms();
            let mut event = crate::history::Event::summoned(
                &crate::model::NodeId::terminal(handle).to_string(),
                &f.row.dwarf.label,
                f.row.dwarf.repo.clone(),
                format!("Same session raised after {}", f.cause.label()),
                now,
            );
            event.kind = crate::history::Kind::Raised;
            event.run_id = f.row.dwarf.run_id.clone();
            event.id = format!("raised:{}:{}", f.id, f.attempts);
            crate::history::History::new(&self.dir).append(&[event])?;
            f.status = Status::Raised;
            f.settled_at_ms = Some(now);
        }
        s.save()
    }
}
