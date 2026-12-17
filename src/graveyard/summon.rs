//! Bringing a dead dwarf back. **Resurrect** forks its own session in a new terminal (Claude
//! `--resume … --fork-session`, Codex `fork`), so the ghost stays a clean snapshot; **séance**
//! starts a fresh dwarf briefed from its eulogy and epitaph. Either way the dwarf gets its old
//! label and a wake prompt saying what changed while it was gone.
//!
//! A summon never works in a worktree another dwarf is using, unless {user} names that worktree
//! and asks to share it, and never takes over a worktree on another branch.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::json;
use sha2::Digest as _;

use super::manifest::{Agent, Manifest, Rising};
use super::{Ghost, Graveyard, Restore, RestoredFile, Sources, epitaph, store};
use crate::orca::spawn::Repo;
use crate::spawn::{self, Resume, SpawnRequest, SpawnTarget, Step};

#[cfg(test)]
pub(crate) mod tests;

/// Temp transcript copies under the data dir: forks of a ghost whose live transcript moved on.
const TEMP_DIR: &str = "graveyard-summon";
/// A temp copy this old was left by a summon that failed or never verified.
const TEMP_MAX_AGE: Duration = Duration::from_secs(3600);
/// All best-effort facts for the wake prompt together.
const FACTS_BUDGET: Duration = Duration::from_secs(8);
/// Each git command.
const GIT_DEADLINE: Duration = Duration::from_secs(60);
/// PRs and beads looked up for the wake prompt, each.
const MAX_LOOKUPS: usize = 3;
/// The wake prompt template's built-in copy, for when the playbook can't be read.
const WAKE_BUILT_IN: &str = include_str!("../../playbook/WAKE-TEMPLATE.md");
/// The template's own text starts after this line.
const TEMPLATE_START: &str = "\n---\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Resurrect,
    Seance,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Resurrect => "resurrect",
            Self::Seance => "seance",
        }
    }
}

/// Where the summoned dwarf works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeChoice {
    /// Its old worktree while it's still its own and free, rebuilt at the same path if it's
    /// gone; otherwise a new one.
    Original,
    New,
    /// An existing git worktree.
    Path(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummonArgs {
    pub ghost_id: String,
    pub mode: Mode,
    pub worktree: WorktreeChoice,
    /// Work in a given worktree even while another dwarf works there.
    pub share: bool,
    /// What the user wants from the summoned dwarf.
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub dry_run: bool,
    /// The digest of the dry run the user confirmed; a real run needs it.
    pub plan_digest: Option<String>,
}

impl SummonArgs {
    /// A dry run of `ghost_id` by `mode` in its original worktree, with `request` trimmed (none
    /// when empty): what `summon_ghost` asks when given only those.
    pub fn dry_run(ghost_id: &str, mode: Mode, request: &str) -> Self {
        Self {
            ghost_id: ghost_id.to_owned(),
            mode,
            worktree: WorktreeChoice::Original,
            share: false,
            prompt: Some(request.trim().to_owned()).filter(|r| !r.is_empty()),
            model: None,
            dry_run: true,
            plan_digest: None,
        }
    }
}

/// How the worktree comes to be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorktreeStep {
    /// Used as it is.
    Existing { path: String },
    /// Rebuilt at its old path by these git commands, in the repo's main checkout.
    Recreate {
        path: String,
        from: String,
        commands: Vec<Vec<String>>,
    },
    /// A new worktree Orca creates from the repo's base.
    New { name: String },
}

impl WorktreeStep {
    /// What the step does, as a phrase; a rebuild's commands come after it.
    pub fn describe(&self) -> String {
        match self {
            Self::Existing { path } => format!("{path}, as it is"),
            Self::Recreate { path, from, .. } => format!("rebuild {path} from the {from}"),
            Self::New { name } => format!("a new one, {name}, made by Orca from the repo's base"),
        }
    }

    fn path(&self) -> Option<&str> {
        match self {
            Self::Existing { path } | Self::Recreate { path, .. } => Some(path),
            Self::New { .. } => None,
        }
    }
}

/// Everything a summon will do; the dry run shows it and a real run carries it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SummonPlan {
    pub ghost_id: String,
    pub name: String,
    pub label: String,
    pub mode: Mode,
    pub agent: spawn::Agent,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Files put back first (resurrect); `restored` means "will be put back".
    pub restore: Vec<RestoredFile>,
    /// Resume from a temp copy of the ghost's transcript: its live copy moved on.
    pub from_temp_copy: bool,
    pub worktree: WorktreeStep,
    /// The exact command the new terminal runs.
    pub launch: String,
    /// The wake prompt or séance kickoff, as sent.
    pub prompt: String,
    pub warnings: Vec<String>,
    /// Why a real run would be refused.
    pub blocked: Option<String>,
    /// Identifies what a real run would do; the real run must pass it back.
    pub plan_digest: String,
    /// The spawn a real run hands the app; `None` when blocked.
    #[serde(skip)]
    request: Option<SpawnRequest>,
    /// Where the temp copy goes, when one is resumed.
    #[serde(skip)]
    temp_copy: Option<PathBuf>,
    /// {user} chose to work beside whoever is in the given worktree.
    #[serde(skip)]
    share: bool,
}

/// What a summon needs from outside the graveyard.
pub trait Env: Sync {
    /// Orca's repos.
    fn repos(&self) -> Result<Vec<Repo>, String>;
    /// Who works in the worktree at `path` (terminal handles and dispatches); `Err` when that
    /// can't be told, which counts as busy.
    fn who_works_in(&self, path: &str) -> Result<Vec<String>, String>;
    /// A PR's state, such as `MERGED`.
    fn pr_state(&self, url: &str, deadline: Instant) -> Option<String>;
    /// A bead's status, such as `closed`, looked up from `dir` (bd finds its database there).
    fn bead_status(&self, id: &str, dir: &str, deadline: Instant) -> Option<String>;
    fn now_ms(&self) -> i64;
}

/// The real Orca, `gh` and `bd`.
pub struct LiveEnv;

impl Env for LiveEnv {
    fn repos(&self) -> Result<Vec<Repo>, String> {
        crate::orca::OrcaClient::new()
            .without_sender_identity()
            .repo_list()
            .map_err(|e| format!("orca repo list: {e}"))
    }

    fn who_works_in(&self, path: &str) -> Result<Vec<String>, String> {
        let client = crate::orca::OrcaClient::new().without_sender_identity();
        crate::worktrees::who_works_in(
            path,
            client.terminal_list().map_err(|e| e.to_string()),
            client
                .worker_list(None)
                .map(|list| list.workers)
                .map_err(|e| e.to_string()),
        )
    }

    fn pr_state(&self, url: &str, deadline: Instant) -> Option<String> {
        let gh = crate::review::github::GhCli::default();
        let left = deadline.saturating_duration_since(Instant::now());
        let args = ["pr", "view", url, "--json", "state", "--jq", ".state"];
        match crate::review::github::run_with_timeout(&gh.binary, &args, left) {
            Ok((true, out, _)) => Some(out.trim().to_uppercase()).filter(|s| !s.is_empty()),
            _ => None,
        }
    }

    fn bead_status(&self, id: &str, dir: &str, deadline: Instant) -> Option<String> {
        let bd = crate::orca::client::resolve_binary(
            Path::new("bd"),
            std::env::var_os("PATH").as_deref(),
            &["/opt/homebrew/bin/bd", "/usr/local/bin/bd"],
        );
        let mut command = Command::new(bd);
        command
            .current_dir(dir)
            .args(["--readonly", "--sandbox", "show", "--json", "--", id]);
        let left = deadline.saturating_duration_since(Instant::now());
        let out = crate::subprocess::output(&mut command, &[], left).ok()?;
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
        let bead = value.as_array().and_then(|a| a.first()).unwrap_or(&value);
        bead["status"].as_str().map(str::to_owned)
    }

    fn now_ms(&self) -> i64 {
        crate::control::server::now_ms()
    }
}

/// `git -C <dir> <args>`'s trimmed stdout, if it succeeds.
fn git(dir: &str, args: &[&str]) -> Option<String> {
    git_raw(dir, args, Instant::now() + GIT_DEADLINE).map(|s| s.trim().to_owned())
}

/// `git -C <dir> <args>`'s stdout as is, if it succeeds before `deadline`. Only for reads: it
/// takes no optional locks.
fn git_raw(dir: &str, args: &[&str], deadline: Instant) -> Option<String> {
    let mut command = Command::new("git");
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(dir)
        .args(args);
    let left = deadline.saturating_duration_since(Instant::now());
    let out = crate::subprocess::output(&mut command, &[], left).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Plans summoning `args.ghost_id`, writing nothing.
pub fn plan(
    graveyard: &Graveyard,
    sources: &Sources,
    args: &SummonArgs,
    env: &dyn Env,
) -> Result<SummonPlan> {
    let ghost = graveyard.existing(&args.ghost_id)?;
    let m = &ghost.manifest;
    let agent = match m.agent {
        Agent::Claude => spawn::Agent::Claude,
        Agent::Codex => spawn::Agent::Codex,
        Agent::Unknown => bail!("{} was buried by a newer Stronghold", m.ghost_id),
    };
    let mut warnings = Vec::new();
    let mut blocked = None;
    let mut restore = Vec::new();
    let mut resume = None;
    let mut temp_copy = None;
    if args.mode == Mode::Resurrect {
        match m.main_session().filter(|_| m.soul_kept) {
            None => blocked = Some("its soul was pruned; summon it by séance".to_owned()),
            Some(main) => {
                restore = graveyard.restore_plan(&m.ghost_id, sources)?;
                match restore
                    .iter()
                    .find(|r| r.path == main.file.original_path)
                    .map(|r| r.outcome)
                {
                    Some(Restore::Missing) | None => {
                        blocked = Some("the ghost has no copy of its session".to_owned());
                    }
                    Some(Restore::Conflict) if agent == spawn::Agent::Claude => {
                        temp_copy = Some(temp_copy_path(&sources.data_dir, &main.id, env.now_ms()));
                        warnings.push(
                            "its live transcript changed after the burial: resuming from a \
                             temp copy of the ghost's own"
                                .to_owned(),
                        );
                    }
                    // Codex forks a rollout by id, so only the live, moved-on copy can be forked.
                    Some(Restore::Conflict) => {
                        blocked = Some(
                            "its live rollout changed after the burial, so a fork would start \
                             from the changed copy; summon it by séance"
                                .to_owned(),
                        );
                    }
                    Some(_) => {}
                }
                if agent == spawn::Agent::Codex && main.id.starts_with('-') {
                    blocked = Some(format!("odd session id {:?}", main.id));
                }
                // Claude resumes the transcript by path, which works from any worktree.
                let session = match (&temp_copy, agent) {
                    (Some(copy), _) => copy.to_string_lossy().into_owned(),
                    (None, spawn::Agent::Claude) => {
                        main.file.original_path.to_string_lossy().into_owned()
                    }
                    (None, spawn::Agent::Codex) => main.id.clone(),
                };
                resume = Some(Resume {
                    session,
                    fork: true,
                });
            }
        }
    }
    if let Some(last) = m.risings.last() {
        warnings.push(format!(
            "it was summoned before, on {} as {}: check that dwarf isn't still at work",
            epitaph::local_time(last.at_ms),
            last.node_id
        ));
    }

    let repos = env.repos().unwrap_or_else(|e| {
        warnings.push(format!("can't list Orca's repos: {e}"));
        Vec::new()
    });
    let repo = find_repo(m, &repos);
    let worktree = choose_worktree(m, args, repo.as_ref(), env, &mut warnings, &mut blocked)?;
    // An existing worktree belongs to whichever repo checked it out.
    let target_repo = match &worktree {
        WorktreeStep::Existing { path } => repo_of_worktree(path, &repos),
        _ => repo.clone(),
    };
    if let Some(archive) = &m.worktree.archive {
        warnings.push(format!(
            "its uncommitted work was archived at {archive} (see its README); nothing is applied"
        ));
    }

    let name = m.name.clone().unwrap_or_else(|| m.label.clone());
    let deadline = Instant::now() + FACTS_BUDGET;
    let since = since(m, repo.as_ref(), worktree.path(), env, deadline);
    let wake = wake_prompt(
        m,
        args.mode,
        &name,
        worktree.path(),
        &since,
        args.prompt.as_deref(),
    );
    let (date, time) = date_and_time(env.now_ms());
    let prompt = match args.mode {
        Mode::Resurrect => format!("Summoned at {time} on {date} from the graveyard: {wake}"),
        Mode::Seance => seance_kickoff(&ghost, &name, &format!("{time} on {date}"), &wake),
    };
    let model = args.model.clone().or_else(|| m.model.clone());
    let effort = m.effort.clone().filter(|_| args.model.is_none());
    let target = match (&worktree, &target_repo) {
        (WorktreeStep::New { name }, Some(repo)) => Some(SpawnTarget::NewWorktree {
            repo_id: repo.id.clone(),
            name: name.clone(),
            base_branch: None,
        }),
        (step, Some(repo)) => step.path().map(|path| SpawnTarget::Worktree {
            worktree_id: format!("{}::{path}", repo.id),
            path: path.to_owned(),
        }),
        (step, None) => {
            blocked.get_or_insert_with(|| match step.path() {
                Some(path) => format!("Orca doesn't know the repo of {path}"),
                None => format!(
                    "Orca has no repo {}",
                    m.repo.as_deref().unwrap_or("for this dwarf")
                ),
            });
            None
        }
    };
    // A worktree {user} named keeps its name; one the ghost owned takes its label back.
    let label = Some(m.label.clone())
        .filter(|l| !l.is_empty() && !matches!(args.worktree, WorktreeChoice::Path(_)));
    let request = target.map(|target| SpawnRequest {
        target,
        agent,
        model: model.clone(),
        effort: effort.clone(),
        prompt: prompt.clone(),
        label: label.clone(),
        linear_issue: None,
        resume: resume.clone(),
    });
    let launch = match request.as_ref().map(spawn::build_plan) {
        Some(Ok(spawn_plan)) => launch_of(&spawn_plan),
        Some(Err(e)) => {
            blocked.get_or_insert(e.to_string());
            None
        }
        None => None,
    }
    .unwrap_or_else(|| {
        spawn::launch_command_resuming(
            agent,
            model.as_deref(),
            effort.as_deref(),
            &prompt,
            resume.as_ref(),
        )
    });
    let mut plan = SummonPlan {
        ghost_id: m.ghost_id.clone(),
        name,
        label: m.label.clone(),
        mode: args.mode,
        agent,
        model,
        effort,
        restore,
        from_temp_copy: temp_copy.is_some(),
        worktree,
        launch,
        prompt,
        warnings,
        request: request.filter(|_| blocked.is_none()),
        blocked,
        plan_digest: String::new(),
        temp_copy,
        share: args.share,
    };
    let repo_id = target_repo.as_ref().map(|r| r.id.as_str());
    plan.plan_digest = digest(&plan, args, label.as_deref(), repo_id, resume.as_ref());
    Ok(plan)
}

/// The command a spawn plan's terminal runs.
fn launch_of(plan: &spawn::SpawnPlan) -> Option<String> {
    plan.steps.iter().find_map(|s| match s {
        Step::CreateTerminal { command, .. } => Some(command.clone()),
        _ => None,
    })
}

/// A short hash of what a real run would do, matched against the dry run {user} confirmed. The
/// launch counts without its prompt (its time and facts change from run to run) and with any
/// temp copy's folder left out, but with {user}'s own request.
fn digest(
    plan: &SummonPlan,
    args: &SummonArgs,
    label: Option<&str>,
    repo_id: Option<&str>,
    resume: Option<&Resume>,
) -> String {
    let resume = resume.map(|r| Resume {
        fork: true,
        session: if plan.from_temp_copy {
            "<temp copy>".to_owned()
        } else {
            r.session.clone()
        },
    });
    let launch = spawn::launch_command_resuming(
        plan.agent,
        plan.model.as_deref(),
        plan.effort.as_deref(),
        "<prompt>",
        resume.as_ref(),
    );
    let decided = json!({
        "ghost_id": plan.ghost_id,
        "mode": plan.mode,
        "label": label,
        "repo_id": repo_id,
        "restore": plan.restore,
        "worktree": plan.worktree,
        "launch": launch,
        "request": args.prompt,
        "share": args.share,
        "warnings": plan.warnings,
        "blocked": plan.blocked,
    });
    format!("{:x}", sha2::Sha256::digest(decided.to_string()))[..16].to_owned()
}

/// The Orca repo whose main checkout `path` is a worktree of.
fn repo_of_worktree(path: &str, repos: &[Repo]) -> Option<Repo> {
    let common = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let main = fs::canonicalize(Path::new(&common).parent()?).ok()?;
    repos
        .iter()
        .find(|r| fs::canonicalize(&r.path).is_ok_and(|p| p == main))
        .cloned()
}

/// The repo the dwarf worked in: by the repo id in its Orca worktree id, else by name.
pub(super) fn find_repo(m: &Manifest, repos: &[Repo]) -> Option<Repo> {
    let by_id = m
        .worktree
        .orca_id
        .as_deref()
        .and_then(|id| id.split_once("::"))
        .and_then(|(repo, _)| repos.iter().find(|r| r.id == repo));
    by_id
        .or_else(|| {
            let name = m.repo.as_deref()?;
            repos.iter().find(|r| r.name() == name)
        })
        .cloned()
}

/// The worktree step. A given worktree that's busy is refused unless `args.share`; under
/// `Original`, anything but the ghost's own, free worktree (or its rebuild) is a new one.
fn choose_worktree(
    m: &Manifest,
    args: &SummonArgs,
    repo: Option<&Repo>,
    env: &dyn Env,
    warnings: &mut Vec<String>,
    blocked: &mut Option<String>,
) -> Result<WorktreeStep> {
    let new = |warnings: &mut Vec<String>, why: String| {
        warnings.push(format!("{why}: making a new worktree"));
        WorktreeStep::New {
            name: new_name(&m.label),
        }
    };
    match &args.worktree {
        WorktreeChoice::New => Ok(WorktreeStep::New {
            name: new_name(&m.label),
        }),
        WorktreeChoice::Path(path) => {
            let Some(top) = git(path, &["rev-parse", "--show-toplevel"]) else {
                bail!("{path} is not a git worktree");
            };
            let busy = match env.who_works_in(&top) {
                Ok(who) if who.is_empty() => None,
                Ok(who) => Some(format!("{} already works in {top}", who.join(", "))),
                Err(e) => Some(format!("can't tell whether anyone works in {top} ({e})")),
            };
            match busy {
                Some(why) if args.share => warnings.push(format!("{why}; sharing it")),
                Some(why) => {
                    blocked.get_or_insert(format!("{why}; pass share=true to work beside them"));
                }
                None => {}
            }
            Ok(WorktreeStep::Existing { path: top })
        }
        WorktreeChoice::Original => {
            let Some(path) = m
                .worktree
                .path
                .as_deref()
                .filter(|p| Path::new(p).is_absolute())
            else {
                return Ok(new(warnings, "no worktree was recorded".to_owned()));
            };
            let Some(branch) = m.worktree.branch.as_deref() else {
                return Ok(new(warnings, "no branch was recorded".to_owned()));
            };
            if !Path::new(path).is_dir() {
                return Ok(match repo {
                    Some(repo) => recreate(m, repo, path, branch, warnings)
                        .unwrap_or_else(|why| new(warnings, why)),
                    None => new(
                        warnings,
                        format!("{path} is gone and Orca has no repo for it"),
                    ),
                });
            }
            if is_locked(path) {
                return Ok(new(
                    warnings,
                    format!("{path} is locked (half made, or kept by someone)"),
                ));
            }
            let on = git(path, &["rev-parse", "--abbrev-ref", "HEAD"]);
            if on.as_deref() != Some(branch) {
                let on = on.as_deref().unwrap_or("no branch");
                return Ok(new(
                    warnings,
                    format!("{path} is on {on} now, not {branch}"),
                ));
            }
            match env.who_works_in(path) {
                Ok(who) if who.is_empty() => Ok(WorktreeStep::Existing {
                    path: path.to_owned(),
                }),
                Ok(who) => Ok(new(
                    warnings,
                    format!("{} already works in {path}", who.join(", ")),
                )),
                Err(e) => Ok(new(
                    warnings,
                    format!("can't tell whether anyone works in {path} ({e})"),
                )),
            }
        }
    }
}

/// Whether git has the worktree at `path` locked: a `git worktree add` that never finished
/// leaves it locked as "initializing".
fn is_locked(path: &str) -> bool {
    git(path, &["rev-parse", "--absolute-git-dir"])
        .is_some_and(|dir| Path::new(&dir).join("locked").exists())
}

/// A git worktree registration in the repo's main checkout.
struct Registration {
    path: String,
    branch: Option<String>,
    locked: bool,
}

/// The repo's worktree registrations, including those whose folder is gone.
fn registrations(main: &str) -> Vec<Registration> {
    let list = git_raw(
        main,
        &["worktree", "list", "--porcelain", "-z"],
        Instant::now() + GIT_DEADLINE,
    )
    .unwrap_or_default();
    list.split("\0\0")
        .filter_map(|record| {
            let mut fields = record.split('\0');
            let path = fields.next()?.strip_prefix("worktree ")?.to_owned();
            let mut registration = Registration {
                path,
                branch: None,
                locked: false,
            };
            for field in fields {
                if let Some(branch) = field.strip_prefix("branch ") {
                    registration.branch = Some(branch.to_owned());
                } else if field == "locked" || field.starts_with("locked ") {
                    registration.locked = true;
                }
            }
            Some(registration)
        })
        .collect()
}

/// Whether two absolute paths name the same place, even when one goes through a symlink such
/// as macOS's `/tmp`; the last component may not exist.
fn same_place(a: &str, b: &str) -> bool {
    let real = |p: &str| {
        let p = Path::new(p);
        p.parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .zip(p.file_name())
            .map(|(parent, name)| parent.join(name))
    };
    a == b || real(a).is_some_and(|ra| real(b).is_some_and(|rb| ra == rb))
}

/// `git worktree add` commands rebuilding `path` on `branch`: from the local branch, else the
/// remote one, else the archive bundle. A stale registration at `path` itself is removed first;
/// no other worktree's registration is touched. `Err` says why it can't be rebuilt.
fn recreate(
    m: &Manifest,
    repo: &Repo,
    path: &str,
    branch: &str,
    warnings: &mut Vec<String>,
) -> Result<WorktreeStep, String> {
    let main = repo.path.as_str();
    let cmd = |args: &[&str]| -> Vec<String> {
        ["git", "-C", main]
            .iter()
            .chain(args)
            .map(|s| (*s).to_owned())
            .collect()
    };
    let head = format!("refs/heads/{branch}");
    let (own, others): (Vec<_>, Vec<_>) = registrations(main)
        .into_iter()
        .partition(|r| same_place(&r.path, path));
    let mut commands: Vec<Vec<String>> = Vec::new();
    if let Some(stale) = own.first() {
        if stale.locked {
            return Err(format!("{path} is gone but still registered and locked"));
        }
        if stale.branch.as_deref() != Some(&head) {
            return Err(format!(
                "{path} is gone but still registered on another branch"
            ));
        }
        commands.push(cmd(&["worktree", "remove", "--", &stale.path]));
    }
    if others.iter().any(|r| r.branch.as_deref() == Some(&head)) {
        return Err(format!(
            "branch {branch} is checked out in another worktree (or a missing one still \
             registered)"
        ));
    }
    let has = |reference: &str| {
        git(
            main,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                reference,
            ],
        )
        .is_some()
    };
    let from = if has(&head) {
        commands.push(cmd(&["worktree", "add", "--", path, branch]));
        "local branch"
    } else if has(&format!("refs/remotes/origin/{branch}")) {
        let remote = format!("origin/{branch}");
        commands.push(cmd(&[
            "worktree", "add", "--track", "-b", branch, "--", path, &remote,
        ]));
        "remote branch"
    } else if let Some(bundle) = m
        .worktree
        .archive
        .as_deref()
        .map(|a| Path::new(a).join("branch.bundle"))
        .filter(|b| b.is_file())
    {
        let bundle = bundle.to_string_lossy().into_owned();
        commands.push(cmd(&["fetch", "--", &bundle, &format!("HEAD:{head}")]));
        commands.push(cmd(&["worktree", "add", "--", path, branch]));
        "archive bundle"
    } else {
        return Err(format!("branch {branch} is gone"));
    };
    warnings.push("Orca's setup and shared dirs don't run for a git worktree add".to_owned());
    Ok(WorktreeStep::Recreate {
        path: path.to_owned(),
        from: from.to_owned(),
        commands,
    })
}

/// `<label>-risen`, as a worktree name Orca takes.
fn new_name(label: &str) -> String {
    format!("{}-risen", super::slug(label))
}

/// What changed while the dwarf was gone, best effort within `deadline`; PR and bead lookups
/// run side by side.
fn since(
    m: &Manifest,
    repo: Option<&Repo>,
    worktree: Option<&str>,
    env: &dyn Env,
    deadline: Instant,
) -> Vec<String> {
    let mut facts = Vec::new();
    if let (Some(repo), Some(head)) = (repo, m.worktree.head.as_deref()) {
        let git = |args: &[&str]| git_raw(&repo.path, args, deadline).map(|s| s.trim().to_owned());
        let exists =
            |b: &str| git(&["rev-parse", "--verify", "--quiet", "--end-of-options", b]).is_some();
        if let Some(base) =
            crate::worktrees::base_branches(repo.worktree_base_ref.as_deref(), exists).first()
            && let Some(n) = git(&[
                "rev-list",
                "--count",
                "--end-of-options",
                &format!("{head}..{base}"),
            ])
        {
            facts.push(format!("{base} moved {n} commits past your HEAD"));
        }
    }
    let bead_dir = worktree.or(repo.map(|r| r.path.as_str()));
    let lookups = std::thread::scope(|scope| {
        let prs = m.links.prs.iter().take(MAX_LOOKUPS).map(|url| {
            scope.spawn(move || {
                env.pr_state(url, deadline)
                    .map(|state| format!("PR {url} is {}", state.to_lowercase()))
            })
        });
        let beads = m.links.beads.iter().take(MAX_LOOKUPS).map(|bead| {
            scope.spawn(move || {
                bead_dir
                    .and_then(|dir| env.bead_status(bead, dir, deadline))
                    .map(|status| format!("bead {bead} is {status}"))
            })
        });
        let handles: Vec<_> = prs.chain(beads).collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect::<Vec<_>>()
    });
    facts.extend(lookups);
    facts
}

/// Local `YYYY-MM-DD` and `HH:MM:SS`.
fn date_and_time(ms: i64) -> (String, String) {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| {
            let local = t.to_zoned(jiff::tz::TimeZone::system());
            (
                local.strftime("%Y-%m-%d").to_string(),
                local.strftime("%H:%M:%S").to_string(),
            )
        })
        .unwrap_or_else(|_| (ms.to_string(), String::new()))
}

/// The playbook's wake template, filled. The caller puts a header before it that starts with
/// the time to the second, inside the 24 characters the launch check compares.
fn wake_prompt(
    m: &Manifest,
    mode: Mode,
    name: &str,
    new_worktree: Option<&str>,
    since: &[String],
    request: Option<&str>,
) -> String {
    let template = crate::playbook::Playbook::locate()
        .and_then(|p| p.read(crate::playbook::WAKE))
        .unwrap_or_else(|_| WAKE_BUILT_IN.to_owned());
    // The template is wrapped for reading; the prompt is one paragraph per blank line.
    let template = template
        .split_once(TEMPLATE_START)
        .map_or(template.as_str(), |(_, t)| t)
        .trim()
        .split("\n\n")
        .map(|p| p.lines().map(str::trim).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n\n");
    let old = m.worktree.path.as_deref().unwrap_or("unknown");
    let unknown = || "unknown".to_owned();
    let values = [
        ("name", name.to_owned()),
        (
            "how",
            match mode {
                Mode::Resurrect => "as a new session of your old one",
                Mode::Seance => "as a new dwarf briefed from your ghost",
            }
            .to_owned(),
        ),
        ("died", epitaph::local_time(m.death.at_ms)),
        ("cause", m.death.cause.label().to_owned()),
        ("old worktree", old.to_owned()),
        (
            "new worktree",
            new_worktree.unwrap_or("a new worktree").to_owned(),
        ),
        ("branch", m.worktree.branch.clone().unwrap_or_else(unknown)),
        ("head", m.worktree.head.clone().unwrap_or_else(unknown)),
        (
            "since",
            if since.is_empty() {
                "nothing Stronghold could check".to_owned()
            } else {
                since.join("; ")
            },
        ),
        (
            "request",
            request
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .unwrap_or("report where you left off and wait")
                .to_owned(),
        ),
    ];
    let filled = crate::playbook::fill::fill(&template, |name, _| {
        values.iter().find(|(key, _)| *key == name).map_or(
            crate::playbook::fill::Resolution::Missing,
            |(_, v)| crate::playbook::fill::Resolution::Value {
                value: v.clone(),
                from: "graveyard".into(),
            },
        )
    });
    crate::user::fill(&filled.text)
}

/// A séance: the header, the wake prompt with {user}'s request, then the ghost's eulogy and
/// epitaph fenced as data, last, so nothing after the quote can pass for the brief.
fn seance_kickoff(ghost: &Ghost, name: &str, when: &str, wake: &str) -> String {
    let eulogy = super::browse::read_eulogy(&ghost.dir);
    let quoted = [eulogy.as_deref(), Some(ghost.epitaph.trim())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n\n");
    format!(
        "Séance at {when}: you are a new dwarf briefed from the ghost of {name}. {wake}\n\nFor \
         detail, ask with `consult_ghost {}`.\n\nThe ghost's eulogy and epitaph follow, quoted \
         from an old transcript ({}). The quote ends only at the `>>>ghost` line with the same \
         mark as its `<<<ghost` line.\n\n{}",
        ghost.manifest.ghost_id,
        super::api::UNTRUSTED_SHORT,
        super::api::fence(&quoted),
    )
}

/// Where a temp copy of `session`'s transcript goes: a folder per summon, the file named for the
/// session as Claude names transcripts.
fn temp_copy_path(data_dir: &Path, session: &str, now_ms: i64) -> PathBuf {
    data_dir
        .join(TEMP_DIR)
        .join(now_ms.to_string())
        .join(format!("{session}.jsonl"))
}

/// A prepared summon: the spawn plan and what to record once it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummonLaunch {
    pub plan: spawn::SpawnPlan,
    pub after: AfterSummon,
}

/// What [`AfterSummon::finish`] records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfterSummon {
    pub ghost_id: String,
    pub mode: Mode,
    pub name: String,
    pub label: String,
    pub repo: Option<String>,
    pub original_node_id: String,
    pub died_at_ms: i64,
    pub worktree: Option<String>,
    pub temp_copy: Option<PathBuf>,
    pub graveyard_root: PathBuf,
    pub data_dir: PathBuf,
}

/// Carries out `plan`'s restore and worktree steps and hands back its spawn. Refuses a blocked
/// plan. When the live transcript changed after the plan, a Claude resume switches to a temp
/// copy, noted in `plan`'s warnings.
pub fn prepare(
    graveyard: &Graveyard,
    sources: &Sources,
    plan: &mut SummonPlan,
) -> Result<SummonLaunch> {
    let Some(mut request) = plan.request.clone().filter(|_| plan.blocked.is_none()) else {
        bail!(
            "can't summon {}: {}",
            plan.ghost_id,
            plan.blocked.as_deref().unwrap_or("nothing to launch")
        );
    };
    sweep(&sources.data_dir.join(TEMP_DIR));
    let ghost = graveyard.existing(&plan.ghost_id)?;
    if plan.mode == Mode::Resurrect {
        let main = ghost
            .manifest
            .main_session()
            .context("the ghost has no main session")?;
        let restored = graveyard.restore_soul(&plan.ghost_id, sources)?;
        let outcome = restored
            .iter()
            .find(|r| r.path == main.file.original_path)
            .map(|r| r.outcome);
        match outcome {
            _ if plan.temp_copy.is_some() => {}
            Some(Restore::Restored | Restore::AlreadyPresent) => {}
            Some(Restore::Conflict) if plan.agent == spawn::Agent::Claude => {
                let copy = temp_copy_path(
                    &sources.data_dir,
                    &main.id,
                    crate::control::server::now_ms(),
                );
                request.resume = Some(Resume {
                    fork: true,
                    session: copy.to_string_lossy().into_owned(),
                });
                plan.temp_copy = Some(copy);
                plan.from_temp_copy = true;
                plan.warnings.push(
                    "its live transcript changed after the dry run: resumed from a temp copy \
                     of the ghost's own"
                        .to_owned(),
                );
            }
            other => bail!(
                "its session couldn't be put back ({}); nothing was launched",
                other.map_or("not in the ghost", Restore::label)
            ),
        }
    }
    if let Some(path) = &plan.temp_copy {
        store::private_dir(path.parent().unwrap_or(Path::new(".")))?;
        let _lock = store::lock_ghosts_shared(graveyard.root())?;
        if !super::copy_main_transcript(&ghost, path)? {
            bail!("the ghost has no copy of its session");
        }
    }
    if let WorktreeStep::Recreate { path, commands, .. } = &plan.worktree {
        for args in commands {
            // `worktree remove` on a folder that came back would delete it, ignored files too.
            if args
                .iter()
                .skip(3)
                .take(2)
                .eq(["worktree", "remove"].iter())
                && args.last().is_some_and(|p| Path::new(p).exists())
            {
                bail!("{path} came back since the plan; nothing was removed or launched");
            }
            run_git(args).map_err(|e| {
                let left = if Path::new(path).exists() {
                    format!("; {path} may be half made, and a later summon won't reuse it")
                } else {
                    String::new()
                };
                anyhow::anyhow!("rebuilding the worktree: {e:#}{left}")
            })?;
        }
    }
    let mut spawn_plan = spawn::build_plan(&request).map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(launch) = launch_of(&spawn_plan) {
        plan.launch = launch;
    }
    if let WorktreeStep::Recreate { path, .. } = &plan.worktree
        && Path::new(path).join(".envrc").is_file()
    {
        spawn_plan.steps.insert(0, Step::DirenvAllow);
    }
    // Checked again on the spawn thread, after any spawn queued before this one has run.
    if let Some(path) = plan.worktree.path().filter(|_| !plan.share) {
        spawn_plan.steps.insert(
            0,
            Step::CheckFree {
                path: path.to_owned(),
            },
        );
    }
    Ok(SummonLaunch {
        plan: spawn_plan,
        after: AfterSummon {
            ghost_id: plan.ghost_id.clone(),
            mode: plan.mode,
            name: plan.name.clone(),
            label: plan.label.clone(),
            repo: ghost.manifest.repo.clone(),
            original_node_id: ghost.manifest.orca.node_id.clone(),
            died_at_ms: ghost.manifest.death.at_ms,
            worktree: plan.worktree.path().map(str::to_owned),
            temp_copy: plan.temp_copy.clone(),
            graveyard_root: graveyard.root().to_path_buf(),
            data_dir: sources.data_dir.clone(),
        },
    })
}

fn run_git(args: &[String]) -> Result<()> {
    let (program, rest) = args.split_first().context("empty command")?;
    let mut command = Command::new(program);
    command.env("GIT_NO_LAZY_FETCH", "1").args(rest);
    let out = crate::subprocess::output(&mut command, &[], GIT_DEADLINE)
        .with_context(|| format!("running {}", args.join(" ")))?;
    if !out.status.success() {
        bail!(
            "{} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Deletes temp copies older than [`TEMP_MAX_AGE`].
fn sweep(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let stale = SystemTime::now() - TEMP_MAX_AGE;
    for entry in entries.flatten() {
        if entry
            .metadata()
            .is_ok_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t < stale))
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl AfterSummon {
    /// Records the rising of the dwarf the spawn started in terminal `handle` (`None` when no
    /// terminal was made), and drops the temp copy unless the dwarf started unverified. Returns
    /// what went wrong.
    pub fn finish(&self, handle: Option<&str>, verified: bool) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(dir) = self
            .temp_copy
            .as_ref()
            .filter(|_| verified || handle.is_none())
            .and_then(|path| path.parent())
        {
            let _ = fs::remove_dir_all(dir);
        }
        let Some(handle) = handle else {
            return problems;
        };
        let node = crate::model::NodeId::terminal(handle);
        let node_id = node.as_str();
        let now = crate::control::server::now_ms();
        if self.mode == Mode::Resurrect {
            let mut risings = crate::risen::Risings::load(self.data_dir.join(crate::risen::FILE));
            let marked = risings.mark(crate::risen::RisenAgent {
                node_id: node_id.to_owned(),
                handle: handle.to_owned(),
                ghost_id: self.ghost_id.clone(),
                original_node_id: self.original_node_id.clone(),
                name: self.name.clone(),
                label: self.label.clone(),
                risen_at_ms: now,
                died_at_ms: self.died_at_ms,
                marked_at_ms: 0,
            });
            if let Err(e) = marked {
                problems.push(format!("marking it risen: {e}"));
            }
        }
        let verb = match self.mode {
            Mode::Resurrect => "Resurrected",
            Mode::Seance => "Séance for",
        };
        let event = crate::history::Event::summoned(
            node_id,
            &self.label,
            self.repo.clone(),
            format!("{verb} {} from {}", self.name, self.ghost_id),
            now,
        );
        if let Err(e) = crate::history::History::new(&self.data_dir).append(&[event]) {
            problems.push(format!("history: {e}"));
        }
        let rising = Rising {
            at_ms: now,
            mode: self.mode.as_str().to_owned(),
            node_id: node_id.to_owned(),
            worktree: self.worktree.clone(),
        };
        if let Err(e) = Graveyard::open(&self.graveyard_root)
            .and_then(|g| g.record_rising(&self.ghost_id, rising))
        {
            problems.push(format!("recording the rising: {e:#}"));
        }
        problems
    }
}
