//! Maintenance sessions use their own worktree and an explicit tool-restricted command.

use super::{Catalog, SpawnPlan, SpawnTarget, Step};
use anyhow::{Context, Result, ensure};
use std::path::Path;

pub fn home(catalog: &Catalog, home_name: &str) -> Result<SpawnTarget> {
    let repo = ["stronghold", "myrstack"]
        .iter()
        .find_map(|name| catalog.find_repo(name))
        .context("Orca has no stronghold repo")?;
    let home = catalog.worktrees.iter().find(|w| {
        w.repo() == Some(repo.id.as_str())
            && Path::new(&w.path)
                .file_name()
                .is_some_and(|n| n == home_name)
    });
    let target = match home {
        Some(w) => {
            ensure!(
                !w.is_main_worktree && w.path != repo.path && !w.is_archived,
                "Restore the maintenance home; it must be a non-main active worktree"
            );
            SpawnTarget::Worktree {
                worktree_id: w.id.clone(),
                path: w.path.clone(),
            }
        }
        None => SpawnTarget::NewWorktree {
            repo_id: repo.id.clone(),
            name: home_name.into(),
            base_branch: Some("main".into()),
        },
    };
    Ok(target)
}

pub fn install(plan: &mut SpawnPlan, command: &str) -> Result<()> {
    let mut new_terminal = false;
    for step in &mut plan.steps {
        match step {
            Step::CreateWorktree(c) => {
                new_terminal = c.agent.take().is_some();
                c.prompt = None;
            }
            Step::CreateTerminal { command: c, .. } => *c = command.to_owned(),
            Step::Verify { allow_bypass, .. } => *allow_bypass = false,
            _ => {}
        }
    }
    if new_terminal {
        let i = plan
            .steps
            .iter()
            .position(|s| matches!(s, Step::WaitIdle { .. }))
            .context("Missing terminal wait step")?;
        plan.steps.insert(
            i,
            Step::CreateTerminal {
                worktree_id: None,
                command: command.to_owned(),
            },
        );
    }
    Ok(())
}
