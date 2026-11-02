//! Worktree card links and read-only Linear issue context.

use serde::{Deserialize, Serialize};

use super::client::{OrcaClient, OrcaError, parse_result};
use super::spawn::{WORKTREE_LIST_LIMIT, Worktree, WorktreeList};

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct LinearIssue {
    #[serde(alias = "key")]
    pub identifier: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum LinearLink {
    Identifier(String),
    Issue(LinearIssue),
}

#[derive(Deserialize)]
struct IssueResult {
    issue: Option<LinearIssue>,
}

pub fn worktree_ps_args() -> Vec<String> {
    vec![
        "worktree".into(),
        "ps".into(),
        format!("--limit={WORKTREE_LIST_LIMIT}"),
    ]
}

pub fn linear_issue_args(issue: &str, workspace: Option<&str>) -> Vec<String> {
    let mut args = vec!["linear".into(), "issue".into(), format!("--id={issue}")];
    if let Some(workspace) = workspace {
        args.push(format!("--workspace={workspace}"));
    }
    args
}

pub fn worktree_linear_issue_args(worktree: &str, issue: &str) -> Vec<String> {
    vec![
        "worktree".into(),
        "set".into(),
        format!("--worktree=id:{worktree}"),
        format!("--linear-issue={issue}"),
    ]
}

pub fn parse_linear_issue(stdout: &[u8]) -> Result<Option<LinearIssue>, OrcaError> {
    parse_result::<IssueResult>(stdout).map(|r| r.issue)
}

pub fn parse_worktree_ps(stdout: &[u8]) -> Result<WorktreeList, OrcaError> {
    parse_result(stdout)
}

impl OrcaClient {
    pub fn worktree_ps(&self) -> Result<WorktreeList, OrcaError> {
        self.call(&worktree_ps_args())
    }

    pub fn linear_issue(
        &self,
        issue: &str,
        workspace: Option<&str>,
    ) -> Result<Option<LinearIssue>, OrcaError> {
        self.call::<IssueResult, _>(&linear_issue_args(issue, workspace))
            .map(|r| r.issue)
    }
}

pub fn valid_linear_issue(input: &str) -> bool {
    fn key(s: &str) -> bool {
        let Some((team, number)) = s.rsplit_once('-') else {
            return false;
        };
        team.starts_with(|c: char| c.is_ascii_alphabetic())
            && team.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
    }
    if key(input) {
        return true;
    }
    let Ok(url) = url::Url::parse(input) else {
        return false;
    };
    if !matches!(url.scheme(), "https" | "http") || url.host_str() != Some("linear.app") {
        return false;
    }
    let parts: Vec<_> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    parts.len() >= 3 && parts[1] == "issue" && key(parts[2])
}

impl Worktree {
    pub fn linear_issue(&self) -> Option<LinearIssue> {
        if let Some(issue) = &self.linear_issue_details {
            return Some(issue.clone());
        }
        match self.linked_linear_issue.as_ref()? {
            LinearLink::Issue(issue) => Some(issue.clone()),
            LinearLink::Identifier(identifier) => {
                let url = if identifier.starts_with("https://") || identifier.starts_with("http://")
                {
                    identifier.clone()
                } else if let Some(org) = &self.linked_linear_issue_organization_url_key {
                    let mut url = url::Url::parse("https://linear.app").unwrap();
                    url.path_segments_mut()
                        .unwrap()
                        .extend([org, "issue", identifier]);
                    url.to_string()
                } else {
                    String::new()
                };
                Some(LinearIssue {
                    identifier: identifier.clone(),
                    url,
                    ..Default::default()
                })
            }
        }
    }

    /// Include workspace identity so equal keys in different Linear accounts never share titles.
    pub fn linear_lookup_key(&self) -> Option<(String, Option<String>)> {
        let issue = self.linear_issue()?;
        let reference = if issue.url.is_empty() {
            issue.identifier
        } else {
            issue.url
        };
        Some((reference, self.linked_linear_issue_workspace_id.clone()))
    }

    pub fn linked_pr_url(&self) -> Option<String> {
        if let Some(url) = self.linked_pr.as_ref()?.get("url").and_then(|v| v.as_str()) {
            return Some(url.to_owned());
        }
        let repo = self.project_id.as_deref()?.strip_prefix("github:")?;
        Some(format!(
            "https://github.com/{repo}/pull/{}",
            self.linked_pr_number()?
        ))
    }

    pub fn linked_pr_state(&self) -> Option<&str> {
        self.linked_pr.as_ref()?.get("state")?.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::spawn::parse_worktree_list;

    #[test]
    fn captured_cards_accept_list_ps_and_older_missing_fields() {
        let list = parse_worktree_list(include_bytes!(
            "../../tests/fixtures/orca/worktree_cards.json"
        ))
        .unwrap();
        let card = &list.worktrees[0];
        assert_eq!(
            card.comment.as_deref(),
            Some("Tests pass; checking the card.")
        );
        assert_eq!(card.workspace_status.as_deref(), Some("in-review"));
        assert!(card.is_unread);
        assert_eq!(card.linear_issue().unwrap().identifier, "ENG-123");
        assert_eq!(
            card.linked_pr_url().as_deref(),
            Some("https://github.com/example/repo/pull/42")
        );
        for old in &list.worktrees[1..] {
            assert!(old.linear_issue().is_none());
            assert!(old.comment.is_none());
            assert!(!old.is_unread);
        }
        let ps = parse_worktree_ps(include_bytes!("../../tests/fixtures/orca/worktree_ps.json"))
            .unwrap();
        assert_eq!(ps.worktrees[0].id, card.id);
        assert_eq!(ps.worktrees[0].linked_pr_number(), Some(42));
        assert_eq!(ps.worktrees[0].linked_pr_state(), Some("merged"));
        assert!(ps.worktrees[0].is_unread);
    }

    #[test]
    fn issue_context_and_richer_card_links_keep_title_and_url() {
        let issue = parse_linear_issue(include_bytes!(
            "../../tests/fixtures/orca/linear_issue.json"
        ))
        .unwrap()
        .unwrap();
        let card: Worktree = serde_json::from_value(serde_json::json!({
            "linkedLinearIssue": {"key": "ENG-123", "title": issue.title, "url": issue.url},
            "linkedPR": {"number": 42, "state": "open", "url": "https://github.com/example/fork/pull/42"}
        })).unwrap();
        assert_eq!(card.linear_issue(), Some(issue));
        assert_eq!(
            card.linked_pr_url().as_deref(),
            Some("https://github.com/example/fork/pull/42")
        );
        assert_eq!(card.linked_pr_state(), Some("open"));
    }

    #[test]
    fn linear_flags_preserve_urls_and_workspace_scope() {
        let url = "https://linear.app/example/issue/ENG-123/title";
        assert_eq!(
            linear_issue_args(url, Some("ws1")),
            ["linear", "issue", &format!("--id={url}"), "--workspace=ws1"]
        );
        assert_eq!(
            worktree_linear_issue_args("r::/a b", "ENG-123"),
            [
                "worktree",
                "set",
                "--worktree=id:r::/a b",
                "--linear-issue=ENG-123"
            ]
        );
        for input in [url, "ENG-123", "team_2-1"] {
            assert!(valid_linear_issue(input), "{input}");
        }
        for input in [
            "null",
            "--help",
            "file://linear.app/example/issue/ENG-123",
            "https://example.com/issue/ENG-123",
            "ENG-x",
        ] {
            assert!(!valid_linear_issue(input), "{input}");
        }
    }
}
