//! Review navigation in Orca.

use serde::{Deserialize, Serialize};

use super::client::parse_result;
use super::spawn::{Worktree, WorktreeList};
use super::{OrcaClient, OrcaError, Terminal, TerminalList};
use crate::review::{PrRef, github::GhCli};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenWhat {
    Diff,
    Pr,
    Url(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    pub what: OpenWhat,
    /// The PR whose worktree should be opened.
    pub pr: Option<PrRef>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFiles {
    pub total_changed: usize,
    pub opened: Vec<ChangedFile>,
    pub skipped: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ChangedFile {
    pub path: String,
    pub opened: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTab {
    pub browser_page_id: String,
}

pub fn open_changed_args(selector: &str) -> Vec<String> {
    vec![
        "file".into(),
        "open-changed".into(),
        "--mode=diff".into(),
        format!("--worktree={selector}"),
    ]
}

pub fn tab_create_args(selector: &str, url: &str) -> Vec<String> {
    vec![
        "tab".into(),
        "create".into(),
        format!("--worktree={selector}"),
        format!("--url={url}"),
    ]
}

pub fn parse_changed_files(stdout: &[u8]) -> Result<ChangedFiles, OrcaError> {
    parse_result(stdout)
}

pub fn parse_browser_tab(stdout: &[u8]) -> Result<BrowserTab, OrcaError> {
    parse_result(stdout)
}

pub fn validate_url(text: &str) -> Result<String, String> {
    let url = url::Url::parse(text.trim()).map_err(|_| "Enter a full HTTP or HTTPS URL")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Only HTTP and HTTPS links can open in Orca".into());
    }
    Ok(url.to_string())
}

fn same_project(worktree: &Worktree, pr: &PrRef) -> bool {
    worktree
        .project_id
        .as_deref()
        .is_some_and(|id| id.eq_ignore_ascii_case(&format!("github:{}/{}", pr.owner, pr.repo)))
}

fn only<'a, T>(mut items: impl Iterator<Item = &'a T>, missing: &str) -> Result<&'a T, String> {
    let first = items.next().ok_or_else(|| missing.to_owned())?;
    if items.next().is_some() {
        return Err(format!("Ambiguous match: {missing}"));
    }
    Ok(first)
}

pub fn terminal_worktree<'a>(
    terminal: &Terminal,
    worktrees: &'a [Worktree],
) -> Result<&'a Worktree, String> {
    only(
        worktrees
            .iter()
            .filter(|w| !w.is_archived && belongs(terminal, w)),
        "No unique Orca worktree for this terminal",
    )
}

pub fn linked_worktree<'a>(
    pr: &PrRef,
    worktrees: &'a [Worktree],
) -> Result<Option<&'a Worktree>, String> {
    let mut matches = worktrees.iter().filter(|w| {
        !w.is_archived && same_project(w, pr) && w.linked_pr_number() == Some(pr.number)
    });
    let first = matches.next();
    if matches.next().is_some() {
        return Err("Multiple Orca worktrees are linked to this PR".into());
    }
    Ok(first)
}

pub fn branch_worktree<'a>(
    pr: &PrRef,
    branch: &str,
    worktrees: &'a [Worktree],
) -> Result<&'a Worktree, String> {
    only(
        worktrees.iter().filter(|w| {
            !w.is_archived
                && same_project(w, pr)
                && !branch.is_empty()
                && w.branch_name() == Some(branch)
                && (w.linked_pr.is_none() || w.linked_pr_number() == Some(pr.number))
        }),
        "No unique Orca worktree matches the PR head branch; link the PR to its worktree in Orca",
    )
}

fn belongs(terminal: &Terminal, worktree: &Worktree) -> bool {
    match &terminal.worktree_id {
        Some(id) => id == &worktree.id,
        None => terminal.worktree_path.as_deref() == Some(worktree.path.as_str()),
    }
}

pub fn focus_terminal<'a>(
    origin: &'a Terminal,
    worktree: &Worktree,
    terminals: &'a [Terminal],
) -> Result<&'a Terminal, String> {
    if belongs(origin, worktree) {
        return Ok(origin);
    }
    only(
        terminals.iter().filter(|t| {
            t.connected && !t.orphaned && t.agent_identity.is_some() && belongs(t, worktree)
        }),
        "No unique live agent terminal in the PR worktree; select the intended dwarf",
    )
}

pub fn linked_pr(worktree: &Worktree) -> Option<PrRef> {
    let project = worktree.project_id.as_deref()?.strip_prefix("github:")?;
    PrRef::parse(&format!(
        "https://github.com/{project}/pull/{}",
        worktree.linked_pr_number()?
    ))
}

pub fn check_listings(terminals: &TerminalList, worktrees: &WorktreeList) -> Result<(), String> {
    if terminals.truncated || worktrees.truncated {
        return Err(
            "Orca returned a truncated listing; cannot safely resolve the review target".into(),
        );
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrBranch {
    head_ref_name: String,
    is_cross_repository: bool,
}

fn parse_pr_branch(stdout: &str) -> Result<String, String> {
    let head: PrBranch =
        serde_json::from_str(stdout).map_err(|e| format!("Cannot read PR branch: {e}"))?;
    if head.is_cross_repository {
        return Err(
            "This PR comes from a fork; link it to its worktree in Orca before opening it".into(),
        );
    }
    Ok(head.head_ref_name)
}

fn pr_branch(pr: &PrRef) -> Result<String, String> {
    let url = pr.url();
    let args = [
        "pr",
        "view",
        &url,
        "--json",
        "headRefName,isCrossRepository",
    ];
    let (ok, stdout, stderr) = crate::review::github::run_with_timeout(
        &GhCli::default().binary,
        &args,
        crate::review::github::GH_TIMEOUT,
    )
    .map_err(|e| e.to_string())?;
    if !ok {
        return Err(crate::review::github::classify_failure(&stderr).to_string());
    }
    parse_pr_branch(&stdout)
}

impl OrcaClient {
    /// Opens in the dwarf's worktree, including a closed dwarf whose path is still known.
    pub fn open_report_link(
        &self,
        handle: Option<&str>,
        path: Option<&str>,
        url: &str,
    ) -> Result<String, String> {
        let url = validate_url(url)?;
        let worktrees = self.worktree_list().map_err(|e| e.to_string())?;
        if worktrees.truncated {
            return Err("Orca worktree list was truncated".into());
        }
        let terminal = if let Some(path) = path {
            Terminal {
                worktree_path: Some(path.into()),
                ..Default::default()
            }
        } else {
            let terminals = self.terminal_list().map_err(|e| e.to_string())?;
            if terminals.truncated {
                return Err("Orca terminal list was truncated".into());
            }
            terminals
                .terminals
                .into_iter()
                .find(|t| Some(t.handle.as_str()) == handle)
                .ok_or("No worktree for this report")?
        };
        let worktree = terminal_worktree(&terminal, &worktrees.worktrees)?;
        self.open_browser_tab(&worktree.selector(), &url)
    }

    fn open_browser_tab(&self, selector: &str, url: &str) -> Result<String, String> {
        let tab: BrowserTab = self
            .call(&tab_create_args(selector, url))
            .map_err(|e| e.to_string())?;
        Ok(format!(
            "Opened {url} in Orca (page {})",
            tab.browser_page_id
        ))
    }

    pub fn open_review(&self, handle: &str, request: &OpenRequest) -> Result<String, String> {
        let url = match &request.what {
            OpenWhat::Url(url) => Some(validate_url(url)?),
            _ => None,
        };
        let terminals = self.terminal_list().map_err(|e| e.to_string())?;
        let worktrees = self.worktree_list().map_err(|e| e.to_string())?;
        check_listings(&terminals, &worktrees)?;
        let origin = terminals
            .terminals
            .iter()
            .find(|t| t.handle == handle && t.connected && !t.orphaned);
        let pr = match (&request.pr, &request.what) {
            (Some(pr), _) => Some(pr.clone()),
            (None, OpenWhat::Pr) => Some(
                linked_pr(terminal_worktree(
                    origin.ok_or("The selected terminal is no longer live")?,
                    &worktrees.worktrees,
                )?)
                .ok_or("No linked PR; choose a review queue item or supply its PR URL")?,
            ),
            _ => None,
        };
        let worktree = if let Some(pr) = &pr {
            match linked_worktree(pr, &worktrees.worktrees)? {
                Some(worktree) => worktree,
                None => {
                    let branch = pr_branch(pr)?;
                    branch_worktree(pr, &branch, &worktrees.worktrees)?
                }
            }
        } else {
            terminal_worktree(
                origin.ok_or("The selected terminal is no longer live")?,
                &worktrees.worktrees,
            )?
        };
        // A PR browser tab is addressed by worktree and needs no marking terminal.
        // Preserve terminal focus for the terminal-only actions.
        if request.pr.is_none() {
            let focus = focus_terminal(
                origin.ok_or("The selected terminal is no longer live")?,
                worktree,
                &terminals.terminals,
            )?;
            self.terminal_switch(&focus.handle)
                .map_err(|e| e.to_string())?;
        }
        match &request.what {
            OpenWhat::Diff => {
                let result: ChangedFiles = self
                    .call(&open_changed_args(&worktree.selector()))
                    .map_err(|e| e.to_string())?;
                if result.total_changed == 0 {
                    Ok(
                        "No uncommitted changes. Committed work is available through PR in Orca."
                            .into(),
                    )
                } else {
                    let opened = result.opened.iter().filter(|f| f.opened).count();
                    Ok(format!(
                        "Opened {opened} of {} changed files in Orca ({} skipped)",
                        result.total_changed,
                        result.skipped.len()
                    ))
                }
            }
            OpenWhat::Pr | OpenWhat::Url(_) => {
                let url = url.unwrap_or_else(|| {
                    format!("{}/files", pr.as_ref().expect("PR resolved").url())
                });
                self.open_browser_tab(&worktree.selector(), &url)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::commands::parse_terminal_list;
    use crate::orca::spawn::parse_worktree_list;
    use serde_json::json;

    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../../tests/fixtures/orca/", $name))
        };
    }

    fn worktree(id: &str, project: &str, branch: &str, pr: Option<u64>) -> Worktree {
        Worktree {
            id: id.into(),
            path: format!("/tmp/{id}"),
            project_id: Some(format!("github:{project}")),
            branch: Some(format!("refs/heads/{branch}")),
            linked_pr: pr.map(|n| json!(n)),
            ..Default::default()
        }
    }
    fn terminal(handle: &str, worktree: &str) -> Terminal {
        Terminal {
            handle: handle.into(),
            worktree_id: Some(worktree.into()),
            connected: true,
            agent_identity: Some(crate::orca::AgentIdentity::Codex),
            ..Default::default()
        }
    }
    fn pr() -> PrRef {
        PrRef::parse("https://github.com/o/r/pull/7").unwrap()
    }

    #[test]
    fn captured_results_distinguish_committed_and_uncommitted_work() {
        let clean = parse_changed_files(fixture!("review_diff-committed.json")).unwrap();
        assert_eq!(clean.total_changed, 0);
        assert!(clean.opened.is_empty());
        let dirty = parse_changed_files(fixture!("review_diff-dirty.json")).unwrap();
        assert_eq!(dirty.total_changed, 1);
        assert_eq!(
            dirty.opened[0].path,
            "tests/fixtures/orca/review_terminals.json"
        );
        assert!(dirty.opened[0].opened);
        assert!(
            !parse_browser_tab(fixture!("review_tab.json"))
                .unwrap()
                .browser_page_id
                .is_empty()
        );
        assert!(parse_changed_files(br#"{"ok":true,"result":{}}"#).is_err());
        assert!(parse_browser_tab(br#"{"ok":true,"result":{}}"#).is_err());
        assert_eq!(
            parse_changed_files(fixture!("error_invalid_argument.json"))
                .unwrap_err()
                .code(),
            Some("invalid_argument")
        );
    }

    #[test]
    fn flags_preserve_paths_and_urls_as_single_values() {
        assert_eq!(
            open_changed_args("path:/tmp/my tree"),
            [
                "file",
                "open-changed",
                "--mode=diff",
                "--worktree=path:/tmp/my tree"
            ]
        );
        assert_eq!(
            tab_create_args("id:r::/tmp/tree", "https://example.com/?q=--help&x=2"),
            [
                "tab",
                "create",
                "--worktree=id:r::/tmp/tree",
                "--url=https://example.com/?q=--help&x=2"
            ]
        );
    }

    #[test]
    fn captured_terminal_resolves_by_id_and_path() {
        let terminals = parse_terminal_list(fixture!("review_terminals.json")).unwrap();
        let worktrees = parse_worktree_list(fixture!("review_worktrees.json")).unwrap();
        check_listings(&terminals, &worktrees).unwrap();
        let mut terminal = terminals.terminals[0].clone();
        assert_eq!(
            terminal_worktree(&terminal, &worktrees.worktrees)
                .unwrap()
                .id,
            worktrees.worktrees[0].id
        );
        terminal.worktree_id = None;
        assert_eq!(
            terminal_worktree(&terminal, &worktrees.worktrees)
                .unwrap()
                .id,
            worktrees.worktrees[0].id
        );
        terminal.worktree_id = Some("stale".into());
        assert!(terminal_worktree(&terminal, &worktrees.worktrees).is_err());
    }

    #[test]
    fn review_item_uses_worker_pr_not_marking_coordinator_or_other_repo() {
        let worktrees = vec![
            worktree("coord", "o/r", "main", None),
            worktree("other", "o/other", "feature", Some(7)),
            worktree("worker", "o/r", "feature", Some(7)),
        ];
        let terminals = vec![
            terminal("marking", "coord"),
            terminal("worker-term", "worker"),
        ];
        let target = linked_worktree(&pr(), &worktrees).unwrap().unwrap();
        assert_eq!(target.id, "worker");
        assert_eq!(
            focus_terminal(&terminals[0], target, &terminals)
                .unwrap()
                .handle,
            "worker-term"
        );
        assert_eq!(
            focus_terminal(&terminals[1], target, &terminals)
                .unwrap()
                .handle,
            "worker-term"
        );
    }

    #[test]
    fn unlinked_worker_requires_verified_head_branch() {
        let worktrees = vec![
            worktree("coord", "o/r", "main", None),
            worktree("worker", "o/r", "feature", None),
            worktree("other", "x/y", "feature", None),
        ];
        assert!(linked_worktree(&pr(), &worktrees).unwrap().is_none());
        assert_eq!(
            branch_worktree(&pr(), "feature", &worktrees).unwrap().id,
            "worker"
        );
        assert!(branch_worktree(&pr(), "absent", &worktrees).is_err());
        assert!(branch_worktree(&pr(), "", &worktrees).is_err());
        let mut duplicates = worktrees.clone();
        duplicates.push(worktree("duplicate", "o/r", "feature", None));
        assert!(branch_worktree(&pr(), "feature", &duplicates).is_err());
    }

    #[test]
    fn rejects_conflicting_malformed_archived_and_ambiguous_associations() {
        for linked in [json!(9), json!({"bad":"shape"}), json!("garbage")] {
            let mut w = worktree("w", "o/r", "feature", None);
            w.linked_pr = Some(linked);
            assert!(branch_worktree(&pr(), "feature", &[w]).is_err());
        }
        let mut w = worktree("w", "o/r", "feature", Some(7));
        assert!(linked_worktree(&pr(), &[w.clone(), w.clone()]).is_err());
        w.is_archived = true;
        assert!(linked_worktree(&pr(), &[w]).unwrap().is_none());
        let target = worktree("w", "o/r", "feature", Some(7));
        let origin = terminal("coord", "main");
        assert!(focus_terminal(&origin, &target, &[]).is_err());
        assert!(
            focus_terminal(&origin, &target, &[terminal("a", "w"), terminal("b", "w")]).is_err()
        );
    }

    #[test]
    fn refuses_truncated_listings_and_non_web_links() {
        assert!(
            check_listings(
                &TerminalList {
                    truncated: true,
                    ..Default::default()
                },
                &WorktreeList::default()
            )
            .is_err()
        );
        assert!(
            check_listings(
                &TerminalList::default(),
                &WorktreeList {
                    truncated: true,
                    ..Default::default()
                }
            )
            .is_err()
        );
        for url in [
            "javascript:alert(1)",
            "file:///tmp/a",
            "about:blank",
            "example.com",
            "--help",
        ] {
            assert!(validate_url(url).is_err(), "{url}");
        }
        assert_eq!(
            validate_url(" https://example.com/a?q=1#f ").unwrap(),
            "https://example.com/a?q=1#f"
        );
    }
    #[cfg(unix)]
    #[test]
    fn navigation_resolves_before_switching_and_opening() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("orca");
        let log = dir.path().join("calls");
        let terminals = json!({"ok":true,"result":{"terminals":[terminal("coord", "main"), terminal("worker", "work")], "truncated":false}});
        let worktrees = json!({"ok":true,"result":{"worktrees":[worktree("main", "o/r", "main", None), worktree("work", "o/r", "feature", Some(7))], "truncated":false}});
        let script = format!(
            r##"#!/bin/sh
printf '%s\n' "$*" >> '{}'
case "$1 $2" in
  'terminal list') cat <<'JSON'
{terminals}
JSON
;;
  'worktree list') cat <<'JSON'
{worktrees}
JSON
;;
  'terminal switch') echo '{{"ok":true,"result":{{"focus":{{}}}}}}' ;;
  'file open-changed') echo '{{"ok":true,"result":{{"totalChanged":0,"opened":[],"skipped":[]}}}}' ;;
  'tab create') echo '{{"ok":true,"result":{{"browserPageId":"page"}}}}' ;;
  *) exit 1 ;;
esac
"##,
            log.display().to_string().replace('\'', "'\\''")
        );
        std::fs::write(&binary, script).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let client = OrcaClient::with_binary(binary);
        let request = OpenRequest {
            what: OpenWhat::Pr,
            pr: Some(pr()),
        };
        client
            .open_report_link(Some("worker"), None, "https://example.com/report")
            .unwrap();
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("tab create --worktree=id:work --url=https://example.com/report"));
        assert!(!calls.contains("terminal switch"));
        std::fs::write(&log, "").unwrap();
        client
            .open_report_link(
                Some("gone"),
                Some("/tmp/work"),
                "https://example.com/closed",
            )
            .unwrap();
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.contains("tab create --worktree=id:work --url=https://example.com/closed"));
        assert!(!calls.contains("terminal list"));
        std::fs::write(&log, "").unwrap();
        assert!(
            client
                .open_report_link(Some("gone"), None, "https://example.com/fallback")
                .is_err()
        );
        assert!(
            client
                .open_report_link(None, Some("/tmp/missing"), "https://example.com/fallback")
                .is_err()
        );
        assert!(
            client
                .open_report_link(Some("worker"), None, "javascript:alert(1)")
                .is_err()
        );
        assert!(
            !std::fs::read_to_string(&log)
                .unwrap()
                .contains("tab create")
        );
        std::fs::write(&log, "").unwrap();
        let note = client.open_review("coord", &request).unwrap();
        assert!(note.contains("https://github.com/o/r/pull/7/files"));
        let calls = std::fs::read_to_string(&log).unwrap();
        let calls: Vec<_> = calls.lines().collect();
        assert_eq!(calls.len(), 3);
        assert!(calls[0].starts_with("terminal list"));
        assert!(calls[1].starts_with("worktree list"));
        assert!(calls[2].starts_with(
            "tab create --worktree=id:work --url=https://github.com/o/r/pull/7/files"
        ));
        std::fs::write(&log, "").unwrap();
        assert!(client.open_review("gone", &request).is_ok());
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(!calls.contains("switch") && calls.contains("tab create --worktree=id:work"));
        let note = client
            .open_review(
                "coord",
                &OpenRequest {
                    what: OpenWhat::Diff,
                    pr: Some(pr()),
                },
            )
            .unwrap();
        assert!(note.contains("No uncommitted changes"));
    }
    #[test]
    fn fork_head_cannot_match_the_coordinators_main_branch() {
        let worktrees = [worktree("coordinator", "o/r", "main", None)];
        let resolve = |stdout| {
            parse_pr_branch(stdout).and_then(|branch| branch_worktree(&pr(), &branch, &worktrees))
        };
        assert!(resolve(r#"{"headRefName":"main","isCrossRepository":true}"#).is_err());
        assert!(resolve(r#"{"headRefName":"main"}"#).is_err());
        assert_eq!(
            resolve(r#"{"headRefName":"main","isCrossRepository":false}"#)
                .unwrap()
                .id,
            "coordinator"
        );
    }
}
