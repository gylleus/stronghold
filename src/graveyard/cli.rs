//! `stronghold graveyard bury|list|eulogy`: bury a worktree's dwarves by hand, list the dead and
//! (re)write one's eulogy.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::eulogy::{self, Voice};
use super::{
    Agent, AlreadyBuried, Burial, Cause, DeathCertificate, Graveyard, Sources, capture,
    default_root,
};
use crate::claude::hook::{SESSION_MAP_FILE, hook_records};

const USAGE: &str = "usage: stronghold graveyard bury --worktree <path> [--label <label>] [--dry-run]\n       \
                     stronghold graveyard archive (--dry-run | --plan-digest <digest>)\n       stronghold graveyard list [--json]\n       \
                     stronghold graveyard eulogy <ghost_id> [--dry-run]\n       \
                     stronghold graveyard restore <ghost_id>\n\
                     The graveyard is $STRONGHOLD_GRAVEYARD_DIR, else <agents dir>/graveyard.";

pub fn run_cli(args: &[String]) -> Option<Result<()>> {
    let (cmd, rest) = args.split_first()?;
    (cmd == "graveyard").then(|| match rest.split_first() {
        Some((verb, rest)) if verb == "bury" => bury(rest),
        Some((verb, rest)) if verb == "archive" => archive(rest),
        Some((verb, rest)) if verb == "list" => list(rest),
        Some((verb, rest)) if verb == "eulogy" => eulogy(rest),
        Some((verb, [ghost_id])) if verb == "restore" => restore(ghost_id),
        _ => bail!("{USAGE}"),
    })
}

fn open() -> Result<Graveyard> {
    Graveyard::open(default_root().context("no home directory for the graveyard")?)
}

fn archive(args: &[String]) -> Result<()> {
    let yard = open()?;
    let now = crate::control::server::now_ms();
    let data = crate::claude::hook::data_dir();
    match args {
        [flag] if flag == "--dry-run" => yard.archive_plan(now, &data)?.print(),
        [flag, digest] if flag == "--plan-digest" && digest.len() == 64 => {
            let count = yard.archive(now, &data, digest)?;
            println!("Archived {count} dwarves.");
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

fn bury(args: &[String]) -> Result<()> {
    let mut worktree = None;
    let mut label = None;
    let mut dry_run = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--worktree" => worktree = it.next().cloned(),
            "--label" => label = it.next().cloned(),
            "--dry-run" => dry_run = true,
            _ => bail!("unknown argument {arg}\n{USAGE}"),
        }
    }
    let worktree = PathBuf::from(worktree.context(USAGE)?);
    if !worktree.is_absolute() {
        bail!("--worktree must be an absolute path");
    }
    // A removed worktree can still be buried by the path it had.
    let worktree = worktree.canonicalize().unwrap_or(worktree);
    let path = worktree.to_string_lossy().into_owned();
    let sources = Sources::from_env();
    let graveyard = open()?;
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&worktree)
            .args(args)
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
        (out.status.success() && !text.is_empty()).then_some(text)
    };
    let base = DeathCertificate {
        node_id: format!("worktree:{path}"),
        handle: None,
        label: label.unwrap_or_else(|| folder_name(&worktree)),
        name: None,
        kind: None,
        agent: Agent::Claude,
        repo: crate::model::repo_of(&path),
        worktree: Some(path.clone()),
        orca_worktree_id: orca_worktree_id(&sources, &path),
        branch: git(&["rev-parse", "--abbrev-ref", "HEAD"]),
        head: git(&["rev-parse", "--short", "HEAD"]),
        run_id: None,
        task_id: None,
        dispatch_id: None,
        pane_key: None,
        session_ids: Vec::new(),
        cause: Cause::Manual,
        finish: None,
        last_status: None,
        archive: None,
        previous_ghost: None,
        note: None,
        died_at_ms: crate::control::server::now_ms(),
    };
    let mut certs: Vec<_> = [Agent::Claude, Agent::Codex]
        .into_iter()
        .map(|agent| {
            let cert = DeathCertificate {
                agent,
                ..base.clone()
            };
            let finding = capture::find(&cert, &sources);
            (cert, finding)
        })
        .collect();
    // Every agent with sessions here, else one ghost with no soul.
    if certs.iter().any(|(_, f)| !f.found.is_empty()) {
        certs.retain(|(_, f)| !f.found.is_empty());
    } else {
        certs.truncate(1);
    }
    for (cert, finding) in certs {
        let result = if dry_run {
            graveyard
                .resolve(&cert, finding)
                .map(|plan| print_plan(&graveyard, &plan))
        } else {
            graveyard.bury_found(&cert, &sources, finding).map(|ghost| {
                let verb = if ghost.reburied { "Reburied" } else { "Buried" };
                println!("{verb} {} in {}", ghost.ghost_id, ghost.dir.display());
            })
        };
        match result {
            Ok(()) => {}
            Err(e) if e.is::<AlreadyBuried>() => println!("{} {e}", cert.agent.as_str()),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(super) fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// The Orca worktree id the session map recorded for this cwd.
fn orca_worktree_id(sources: &Sources, cwd: &str) -> Option<String> {
    let text = std::fs::read_to_string(sources.data_dir.join(SESSION_MAP_FILE)).ok()?;
    hook_records(&text)
        .filter(|r| r.cwd.as_deref() == Some(cwd))
        .filter_map(|r| r.worktree_id)
        .filter(|id| !id.is_empty())
        .last()
}

fn print_plan(graveyard: &Graveyard, plan: &Burial) {
    let verb = if plan.existing.is_some() {
        "rebury"
    } else {
        "bury"
    };
    println!(
        "Would {verb} {} in {}",
        plan.ghost_id,
        graveyard.root().join(&plan.rel_dir).display()
    );
    if plan.found.is_empty() {
        println!("  no sessions found: the ghost gets an epitaph and no soul");
    }
    for f in &plan.found {
        println!(
            "  {:<9} {} {:>9}  {}{}",
            f.role.label(),
            f.id,
            mb(f.bytes()),
            f.path.display(),
            match f.companions.len() {
                0 => String::new(),
                n => format!(" (+{n} files)"),
            }
        );
    }
    for warning in &plan.warnings {
        println!("  warning: {warning}");
    }
}

pub(super) fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

fn list(args: &[String]) -> Result<()> {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => bail!("{USAGE}"),
    };
    let entries = open()?.list()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }
    if entries.is_empty() {
        println!("The graveyard is empty.");
    }
    for e in entries {
        let soul = if e.soul_kept {
            mb(e.soul_bytes)
        } else {
            "pruned".into()
        };
        let name = e.name.as_deref().unwrap_or(&e.label);
        println!(
            "{}  {:<16} {:<6} {name} ({}) · {} · soul {soul} · {}",
            super::epitaph::local_time(e.died_at_ms),
            e.cause.label(),
            e.agent.as_str(),
            e.label,
            e.repo.as_deref().unwrap_or("-"),
            e.ghost_id
        );
        if !e.summary.is_empty() {
            println!("    {}", e.summary);
        }
    }
    Ok(())
}

/// Writes a ghost's eulogy now, keeping an earlier one; `--dry-run` prints what Haiku would
/// read instead.
fn eulogy(args: &[String]) -> Result<()> {
    let mut ghost_id = None;
    let mut dry_run = false;
    for arg in args {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            id if !id.starts_with("--") && ghost_id.is_none() => ghost_id = Some(id),
            _ => bail!("{USAGE}"),
        }
    }
    let Some(ghost_id) = ghost_id else {
        bail!("{USAGE}");
    };
    let graveyard = open()?;
    if dry_run {
        let evidence = graveyard.eulogy_evidence(ghost_id)?;
        println!(
            "## System prompt\n\n{}\n\n## Input ({} characters)\n\n{evidence}",
            eulogy::system_prompt(),
            evidence.chars().count()
        );
        return Ok(());
    }
    let voice =
        Voice::find(&Sources::from_env().data_dir).context("the Claude CLI isn't installed")?;
    match graveyard.write_eulogy(ghost_id, &voice)? {
        Some(text) => println!("{text}"),
        None => bail!("{ghost_id} was buried again meanwhile; run this again"),
    }
    Ok(())
}

/// Puts a ghost's soul files back where they were, never overwriting.
fn restore(ghost_id: &str) -> Result<()> {
    for file in open()?.restore_soul(ghost_id, &Sources::from_env())? {
        let outcome = file.outcome.label();
        println!("{outcome:<34} {}", file.path.display());
    }
    Ok(())
}
