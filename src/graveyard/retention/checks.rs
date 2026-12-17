//! A fresh, complete terminal list and the local overlays are required for every pass.
//! GitHub is queried once per repository, including for removed worktrees.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Result, ensure};
use serde::Deserialize;

use crate::claude::HookMappings;
use crate::graveyard::Manifest;
use crate::orca::{OrcaClient, spawn::Repo};
use crate::review::{PrRef, github};

#[derive(Default)]
pub(super) struct Checks {
    parked: HashSet<String>,
    live: HashSet<String>,
    risen: HashSet<String>,
    paths: HashSet<String>,
    repos: Vec<Repo>,
    pulls: HashMap<String, Option<Vec<Pull>>>,
}

#[derive(Deserialize)]
struct Pull {
    number: u64,
    head: Head,
}

#[derive(Deserialize)]
struct Head {
    #[serde(rename = "ref")]
    branch: String,
}

fn overlay<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Vec<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        // Never parked or summoned yet.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => Ok(vec![]),
        Err(e) => Err(e.into()),
    }
}

impl Checks {
    pub(super) fn load(data: &Path) -> Result<Self> {
        ensure!(data.is_dir());
        let client = OrcaClient::new().without_sender_identity();
        let list = client.terminal_list()?;
        ensure!(
            !list.truncated
                && !list.terminals.is_empty()
                && list
                    .total_count
                    .is_none_or(|n| n == list.terminals.len() as u64)
        );
        let mut checks = Self {
            repos: client.repo_list()?,
            ..Self::default()
        };
        for t in list.terminals {
            ensure!(!t.handle.is_empty());
            checks.live.insert(format!("term:{}", t.handle));
            if let Some(key) = HookMappings::pane_key(&t) {
                checks.live.insert(format!("pane:{key}"));
            }
            checks.paths.extend(t.worktree_path);
        }
        for p in overlay::<crate::park::ParkedAgent>(&data.join(crate::park::FILE))? {
            checks.parked.insert(p.node_id);
            checks.paths.extend(p.worktree_path);
        }
        for r in overlay::<crate::risen::RisenAgent>(&data.join(crate::risen::FILE))? {
            checks.risen.insert(r.ghost_id);
            checks.risen.insert(r.original_node_id);
        }
        Ok(checks)
    }

    pub(super) fn hold(&mut self, m: &Manifest) -> Option<&'static str> {
        let node = &m.orca.node_id;
        if self.parked.contains(node) || m.risings.iter().any(|r| self.parked.contains(&r.node_id))
        {
            return Some("parked");
        }
        if self.risen.contains(&m.ghost_id)
            || self.risen.contains(node)
            || m.risings.iter().any(|r| self.live.contains(&r.node_id))
        {
            return Some("risen");
        }
        if self.live.contains(node)
            || m.orca
                .handle
                .as_ref()
                .is_some_and(|h| self.live.contains(&format!("term:{h}")))
            || m.orca
                .pane_key
                .as_ref()
                .is_some_and(|p| self.live.contains(&format!("pane:{p}")))
        {
            return Some("live");
        }
        let Some(path) = m
            .worktree
            .path
            .as_deref()
            .map(Path::new)
            .filter(|p| p.is_absolute())
        else {
            return Some("unknown worktree");
        };
        if self.paths.iter().any(|p| Path::new(p) == path) {
            return Some("active worktree");
        }
        let checkout = match path.try_exists() {
            Ok(true) if path.is_dir() && !path.is_symlink() => {
                if !crate::finish::archive_git_problems(path).is_empty() {
                    return Some("unsaved or unverifiable work");
                }
                path
            }
            Ok(false) if !path.is_symlink() => {
                let Some(repo) = crate::graveyard::summon::find_repo(m, &self.repos) else {
                    return Some("unknown repo");
                };
                return self.pr_hold(m, Path::new(&repo.path));
            }
            _ => return Some("unknown worktree"),
        };
        self.pr_hold(m, checkout)
    }

    fn pr_hold(&mut self, m: &Manifest, checkout: &Path) -> Option<&'static str> {
        let Some(repo) = origin(checkout) else {
            return Some("unknown PR repo");
        };
        self.check_prs(m, &repo)
    }

    fn check_prs(&mut self, m: &Manifest, repo: &str) -> Option<&'static str> {
        let Some(branch) = m
            .worktree
            .branch
            .as_deref()
            .filter(|b| !b.is_empty() && *b != "HEAD")
        else {
            return Some("unknown PR branch");
        };
        let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        let Some(open) = self.open(repo) else {
            return Some("unknown PR state");
        };
        if open.iter().any(|p| p.head.branch == branch) {
            return Some("open branch PR");
        }
        // Transcript links include PRs the dwarf merely read. The finish PR,
        // unlike those links, is explicitly the dwarf's own.
        if let Some(url) = m.death.finish.as_ref().and_then(|f| f.pr_url.as_deref()) {
            let Some(pr) = PrRef::parse(url) else {
                return Some("unknown finish PR");
            };
            let Some(open) = self.open(&format!("{}/{}", pr.owner, pr.repo)) else {
                return Some("unknown PR state");
            };
            if open.iter().any(|p| p.number == pr.number) {
                return Some("open finish PR");
            }
        }
        None
    }

    fn open(&mut self, repo: &str) -> Option<&[Pull]> {
        self.pulls
            .entry(repo.to_lowercase())
            .or_insert_with(|| {
                let url = format!("repos/{repo}/pulls?state=open&per_page=100");
                let (ok, text, _) = github::run_with_timeout(
                    &github::GhCli::default().binary,
                    &["api", "--paginate", "--slurp", &url],
                    Duration::from_secs(30),
                )
                .ok()?;
                if !ok {
                    return None;
                }
                let pages: Vec<Vec<Pull>> = serde_json::from_str(&text).ok()?;
                if pages.is_empty() {
                    return None;
                }
                Some(pages.into_iter().flatten().collect())
            })
            .as_deref()
    }
}

fn origin(dir: &Path) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(["remote", "get-url", "origin"]);
    let out = crate::subprocess::output(&mut cmd, &[], Duration::from_secs(5)).ok()?;
    if !out.status.success() {
        return None;
    }
    let url = std::str::from_utf8(&out.stdout)
        .ok()?
        .trim()
        .trim_end_matches('/');
    let slug = [
        "git@github.com:",
        "ssh://git@github.com/",
        "https://github.com/",
    ]
    .into_iter()
    .find_map(|s| url.strip_prefix(s))?;
    let slug = slug.strip_suffix(".git").unwrap_or(slug);
    let pr = PrRef::parse(&format!("github.com/{slug}/pull/1"))?;
    (format!("{}/{}", pr.owner, pr.repo) == slug).then(|| slug.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graveyard::{
        Agent, FinishInfo, Rising,
        tests::{Fixture, cert},
    };

    #[test]
    fn held_for_parked_live_risen_unknown_work_and_own_pr() {
        let fx = Fixture::new();
        let g = fx
            .graveyard
            .bury(&cert(Agent::Claude), &fx.sources)
            .unwrap();
        let mut m = fx.graveyard.get(&g.ghost_id).unwrap().unwrap().manifest;
        let mut checks = Checks::default();
        checks.parked.insert(m.orca.node_id.clone());
        assert_eq!(checks.hold(&m), Some("parked"));
        checks.parked.clear();
        checks.live.insert(m.orca.node_id.clone());
        assert_eq!(checks.hold(&m), Some("live"));
        checks.live.clear();
        checks.risen.insert(g.ghost_id);
        assert_eq!(checks.hold(&m), Some("risen"));
        checks.risen.clear();
        m.risings.push(Rising {
            node_id: "term:risen".into(),
            at_ms: 1,
            mode: "seance".into(),
            worktree: None,
        });
        checks.live.insert("term:risen".into());
        assert_eq!(checks.hold(&m), Some("risen"));
        checks.live.clear();
        m.worktree.path = None;
        assert_eq!(checks.hold(&m), Some("unknown worktree"));
        let repo = "demo/app";
        checks.pulls.insert(repo.into(), None);
        assert_eq!(checks.check_prs(&m, repo), Some("unknown PR state"));
        checks.pulls.insert(
            repo.into(),
            Some(vec![Pull {
                number: 42,
                head: Head {
                    branch: "test/feature-x".into(),
                },
            }]),
        );
        assert_eq!(checks.check_prs(&m, repo), Some("open branch PR"));
        m.worktree.branch = None;
        assert_eq!(checks.check_prs(&m, repo), Some("unknown PR branch"));
        m.worktree.branch = Some("other".into());
        m.links
            .prs
            .push("https://github.com/demo/app/pull/42".into());
        assert_eq!(checks.check_prs(&m, repo), None);
        m.death.finish = Some(FinishInfo {
            outcome: None,
            summary: String::new(),
            pr_url: Some(m.links.prs[0].clone()),
        });
        assert_eq!(checks.check_prs(&m, repo), Some("open finish PR"));
    }

    #[test]
    fn dirty_unpushed_and_unreadable_work_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .current_dir(path)
                    .args([
                        "-c",
                        "user.name=Test",
                        "-c",
                        "user.email=test@example.com",
                        "-c",
                        "commit.gpgsign=false"
                    ])
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        let held = || !crate::finish::archive_git_problems(path).is_empty();
        assert!(held());
        git(&["init", "-b", "main"]);
        assert!(held());
        git(&["commit", "--allow-empty", "-m", "base"]);
        git(&["switch", "-c", "topic"]);
        assert!(!held());
        fs::write(path.join("new"), []).unwrap();
        assert!(held());
        git(&["add", "new"]);
        git(&["commit", "-m", "local"]);
        assert!(held());
        fs::write(path.join("parked.json"), b"[").unwrap();
        assert!(overlay::<crate::park::ParkedAgent>(&path.join("parked.json")).is_err());
    }
}
