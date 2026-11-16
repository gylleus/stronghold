//! Bringing a dead dwarf back. **Resurrect** forks its own session in a new terminal (Claude
//! `--resume … --fork-session`, Codex `fork`), so the ghost stays a clean snapshot; **séance**
//! starts a fresh dwarf briefed from its eulogy and epitaph. Either way the dwarf gets its old
//! label and a wake prompt saying what changed while it was gone.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use super::manifest::{Agent, Manifest, Rising};
use super::{Ghost, Graveyard, Restore, RestoredFile, Sources, epitaph, store};
use crate::orca::spawn::Repo;
use crate::spawn::{self, Resume, SpawnPlan, SpawnRequest, SpawnTarget, Step};

#[cfg(test)]
mod tests;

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
    /// Its old worktree, rebuilt at the same path if it's gone; a new one when that can't be.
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
    /// What the user wants from the summoned dwarf.
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub dry_run: bool,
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
    /// The spawn a real run hands the app; `None` when blocked.
    #[serde(skip)]
    spawn: Option<SpawnPlan>,
    /// Where the temp copy goes, when one is resumed.
    #[serde(skip)]
    temp_copy: Option<PathBuf>,
}

/// What a summon needs from outside the graveyard.
pub trait Env: Sync {
    /// Orca's repos.
    fn repos(&self) -> Result<Vec<Repo>, String>;
    /// Handles of live terminals working in `path`.
    fn terminals_in(&self, path: &str) -> Vec<String>;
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

    fn terminals_in(&self, path: &str) -> Vec<String> {
        let terminals = crate::orca::OrcaClient::new()
            .without_sender_identity()
            .terminal_list()
            .map(|list| list.terminals)
            .unwrap_or_default();
        let worktree = crate::orca::spawn::Worktree {
            path: path.to_owned(),
            ..Default::default()
        };
        crate::worktrees::terminals_in(&worktree, &terminals)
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
        command.current_dir(dir).args(["show", id, "--json"]);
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

/// `git -C <dir> <args>`'s stdout as is, if it succeeds before `deadline`.
fn git_raw(dir: &str, args: &[&str], deadline: Instant) -> Option<String> {
    let mut command = Command::new("git");
    command
        .env("GIT_NO_LAZY_FETCH", "1")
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
                    Some(Restore::Conflict) => warnings.push(
                        "its live rollout changed after the burial: forking the live copy"
                            .to_owned(),
                    ),
                    Some(_) => {}
                }
                // Claude resumes the transcript by path, which works from any worktree.
                let session = match (&temp_copy, agent) {
                    (Some(copy), _) => copy.to_string_lossy().into_owned(),
                    (None, spawn::Agent::Claude) => {
                        main.file.original_path.to_string_lossy().into_owned()
                    }
                    (None, spawn::Agent::Codex) => main.id.clone(),
                };
                resume = Some(Resume { session });
            }
        }
    }

    let repos = env.repos().unwrap_or_else(|e| {
        warnings.push(format!("can't list Orca's repos: {e}"));
        Vec::new()
    });
    let repo = find_repo(m, &repos);
    let (worktree, busy) = choose_worktree(m, &args.worktree, repo.as_ref(), env, &mut warnings)?;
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
        env.now_ms(),
        worktree.path(),
        &since,
        args.prompt.as_deref(),
    );
    let prompt = match args.mode {
        Mode::Resurrect => wake,
        Mode::Seance => seance_kickoff(&ghost, &name, env.now_ms(), &wake),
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
    // A given or busy worktree keeps its name.
    let keep_name = busy || matches!(args.worktree, WorktreeChoice::Path(_));
    let spawn = target.and_then(|target| {
        let request = SpawnRequest {
            target,
            agent,
            model: model.clone(),
            effort: effort.clone(),
            prompt: prompt.clone(),
            label: Some(m.label.clone()).filter(|l| !l.is_empty() && !keep_name),
            linear_issue: None,
            resume: resume.clone(),
        };
        spawn::build_plan(&request)
            .map_err(|e| blocked.get_or_insert(e.to_string()))
            .ok()
    });
    let launch = spawn
        .as_ref()
        .and_then(|p| {
            p.steps.iter().find_map(|s| match s {
                Step::CreateTerminal { command, .. } => Some(command.clone()),
                _ => None,
            })
        })
        .unwrap_or_else(|| {
            spawn::launch_command_resuming(
                agent,
                model.as_deref(),
                effort.as_deref(),
                &prompt,
                resume.as_ref(),
            )
        });
    Ok(SummonPlan {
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
        spawn: spawn.filter(|_| blocked.is_none()),
        blocked,
        temp_copy,
    })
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
fn find_repo(m: &Manifest, repos: &[Repo]) -> Option<Repo> {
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

/// The worktree step, and whether a live terminal already works there.
fn choose_worktree(
    m: &Manifest,
    choice: &WorktreeChoice,
    repo: Option<&Repo>,
    env: &dyn Env,
    warnings: &mut Vec<String>,
) -> Result<(WorktreeStep, bool)> {
    let new = || {
        let name = new_name(&m.label);
        (WorktreeStep::New { name }, false)
    };
    let existing = |path: &str, warnings: &mut Vec<String>| {
        let live = env.terminals_in(path);
        if !live.is_empty() {
            warnings.push(format!("{} already works in {path}", live.join(", ")));
        }
        let path = path.to_owned();
        (WorktreeStep::Existing { path }, !live.is_empty())
    };
    match choice {
        WorktreeChoice::New => Ok(new()),
        WorktreeChoice::Path(path) => {
            let Some(top) = git(path, &["rev-parse", "--show-toplevel"]) else {
                bail!("{path} is not a git worktree");
            };
            Ok(existing(&top, warnings))
        }
        WorktreeChoice::Original => {
            let Some(path) = m.worktree.path.as_deref() else {
                warnings.push("no worktree was recorded: making a new one".to_owned());
                return Ok(new());
            };
            let branch = m.worktree.branch.as_deref();
            if Path::new(path).is_dir() {
                let on = git(path, &["rev-parse", "--abbrev-ref", "HEAD"]);
                if branch.is_some() && on.as_deref() == branch {
                    return Ok(existing(path, warnings));
                }
                let status = git_raw(
                    path,
                    &["status", "--porcelain"],
                    Instant::now() + GIT_DEADLINE,
                );
                if status.is_some_and(|s| crate::worktrees::dirty_lines(&s).is_empty()) {
                    warnings.push(format!(
                        "{path} is on {} now, not {}",
                        on.as_deref().unwrap_or("no branch"),
                        branch.unwrap_or("its recorded branch")
                    ));
                    return Ok(existing(path, warnings));
                }
                warnings.push(format!(
                    "{path} has uncommitted changes on another branch: making a new worktree"
                ));
                return Ok(new());
            }
            let (Some(repo), Some(branch)) = (repo, branch) else {
                warnings.push(format!(
                    "{path} is gone and can't be rebuilt: making a new one"
                ));
                return Ok(new());
            };
            Ok(recreate(m, repo, path, branch, warnings)
                .map(|step| (step, false))
                .unwrap_or_else(new))
        }
    }
}

/// `git worktree add` commands rebuilding `path` on `branch`: from the local branch, else the
/// remote one, else the archive bundle. `None` when none can.
fn recreate(
    m: &Manifest,
    repo: &Repo,
    path: &str,
    branch: &str,
    warnings: &mut Vec<String>,
) -> Option<WorktreeStep> {
    let main = repo.path.as_str();
    let registered = crate::worktrees::registered_worktrees(repo).unwrap_or_default();
    let mut commands: Vec<Vec<String>> = Vec::new();
    let cmd = |args: &[&str]| -> Vec<String> {
        ["git", "-C", main]
            .iter()
            .chain(args)
            .map(|s| (*s).to_owned())
            .collect()
    };
    // A registration whose folder is gone is pruned first, so its branch is free.
    if registered.iter().any(|w| !Path::new(&w.path).exists()) {
        commands.push(cmd(&["worktree", "prune"]));
    }
    let head = format!("refs/heads/{branch}");
    let checked_out = registered
        .iter()
        .any(|w| Path::new(&w.path).exists() && w.branch.as_deref() == Some(head.as_str()));
    let has =
        |reference: &str| git(main, &["rev-parse", "--verify", "--quiet", reference]).is_some();
    let from = if has(&head) {
        if checked_out {
            warnings.push(format!(
                "branch {branch} is checked out in another worktree: making a new one"
            ));
            return None;
        }
        commands.push(cmd(&["worktree", "add", path, branch]));
        "local branch"
    } else if has(&format!("refs/remotes/origin/{branch}")) {
        let remote = format!("origin/{branch}");
        commands.push(cmd(&[
            "worktree", "add", "--track", "-b", branch, path, &remote,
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
        commands.push(cmd(&["fetch", &bundle, "HEAD"]));
        commands.push(cmd(&["worktree", "add", "-b", branch, path, "FETCH_HEAD"]));
        "archive bundle"
    } else {
        warnings.push(format!("branch {branch} is gone: making a new worktree"));
        return None;
    };
    warnings.push("Orca's setup and shared dirs don't run for a git worktree add".to_owned());
    Some(WorktreeStep::Recreate {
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
        let exists = |b: &str| git(&["rev-parse", "--verify", "--quiet", b]).is_some();
        if let Some(base) =
            crate::worktrees::base_branches(repo.worktree_base_ref.as_deref(), exists).first()
            && let Some(n) = git(&["rev-list", "--count", &format!("{head}..{base}")])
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

/// The playbook's wake template, filled, after a header the launch check recognises: it starts
/// with the time to the second, inside the 24 characters that check compares.
fn wake_prompt(
    m: &Manifest,
    mode: Mode,
    name: &str,
    now_ms: i64,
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
    let (date, time) = date_and_time(now_ms);
    crate::user::fill(&format!(
        "Summoned at {time} on {date} from the graveyard: {}",
        filled.text
    ))
}

/// A séance: a fresh dwarf briefed from the ghost's eulogy and epitaph, fenced as data, then the
/// wake prompt.
fn seance_kickoff(ghost: &Ghost, name: &str, now_ms: i64, wake: &str) -> String {
    let eulogy = super::browse::read_eulogy(&ghost.dir);
    let quoted = [eulogy.as_deref(), Some(ghost.epitaph.trim())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n\n");
    let (date, time) = date_and_time(now_ms);
    format!(
        "Séance at {time} on {date}: you are a new dwarf briefed from the ghost of {name}. Its \
         eulogy and epitaph below come from an old transcript ({}).\n\n{}\n\n{wake}\n\nFor \
         detail, ask with `consult_ghost {}`.",
        super::api::UNTRUSTED_SHORT,
        super::api::fence(&quoted),
        ghost.manifest.ghost_id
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
    pub plan: SpawnPlan,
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
/// plan.
pub fn prepare(
    graveyard: &Graveyard,
    sources: &Sources,
    plan: &SummonPlan,
) -> Result<SummonLaunch> {
    let Some(mut spawn_plan) = plan.spawn.clone().filter(|_| plan.blocked.is_none()) else {
        bail!(
            "can't summon {}: {}",
            plan.ghost_id,
            plan.blocked.as_deref().unwrap_or("nothing to launch")
        );
    };
    sweep(&sources.data_dir.join(TEMP_DIR));
    let ghost = graveyard.existing(&plan.ghost_id)?;
    if plan.restore.iter().any(|r| r.outcome == Restore::Restored) {
        graveyard.restore_soul(&plan.ghost_id, sources)?;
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
            run_git(args)?;
        }
        if Path::new(path).join(".envrc").is_file() {
            spawn_plan.steps.insert(0, Step::DirenvAllow);
        }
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
            risings.mark(crate::risen::RisenAgent {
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
