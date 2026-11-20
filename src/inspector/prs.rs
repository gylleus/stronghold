//! PR evidence is collected independently of prose truncation. Mentions are not ownership.
use super::candidates::Candidate;
use crate::review::{
    PrRef, ReviewQueue,
    github::{GhCli, GhSource, PrState, PrStatus},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
    time::Duration,
};

/// A pass reuses each fresh GitHub read across dossiers, including lookup failures.
#[derive(Default)]
pub struct Lookup {
    gh: GhCli,
    statuses: std::sync::Mutex<BTreeMap<String, Result<PrStatus, crate::review::github::GhError>>>,
    repos: std::sync::Mutex<
        BTreeMap<
            String,
            Result<Vec<crate::review::discovery::BranchPr>, crate::review::github::GhError>,
        >,
    >,
}
impl GhSource for Lookup {
    fn open_prs(
        &self,
        repo: &str,
    ) -> Result<Vec<crate::review::discovery::BranchPr>, crate::review::github::GhError> {
        self.repos
            .lock()
            .unwrap()
            .entry(repo.to_owned())
            .or_insert_with(|| self.gh.open_prs(repo))
            .clone()
    }

    fn view(&self, url: &str, now: i64) -> Result<PrStatus, crate::review::github::GhError> {
        self.statuses
            .lock()
            .unwrap()
            .entry(url.to_owned())
            .or_insert_with(|| self.gh.view(url, now))
            .clone()
    }
    fn authored_prs(
        &self,
    ) -> Result<Vec<crate::review::discovery::BranchPr>, crate::review::github::GhError> {
        self.gh.authored_prs()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub url: String,
    pub number: u64,
    pub sources: Vec<String>,
    pub status: Option<PrStatus>,
    pub error: Option<String>,
    pub in_review_queue: bool,
}
impl Evidence {
    fn queue_follow_up(&self) -> &'static str {
        if self.in_review_queue {
            return "none_already_queued";
        }
        match self.status.as_ref().map(|s| s.state) {
            Some(PrState::Open | PrState::Draft) => "fix_if_owned_otherwise_nudge",
            Some(PrState::Closed | PrState::Merged) => "none_closed_or_merged",
            None => "nudge_check_state_and_ownership",
        }
    }

    pub fn missing_open(&self) -> bool {
        !self.in_review_queue
            && self
                .status
                .as_ref()
                .is_some_and(|s| matches!(s.state, PrState::Open | PrState::Draft))
    }
}

/// Bare numbers remain unresolved: a screen can discuss several repositories at once.
/// Explicit owner/repo#123 is safe; short repo#123 resolves only against known full names.
pub fn extract(text: &str, repos: &BTreeSet<String>) -> BTreeSet<PrRef> {
    let mut prs: BTreeSet<_> = crate::review::pr::find_prs(text).into_iter().collect();
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || "_./-#".contains(c))) {
        let Some((repo, number)) = token.trim_end_matches('.').split_once('#') else {
            continue;
        };
        let Some(number) = number.parse::<u64>().ok().filter(|n| *n > 0) else {
            continue;
        };
        let resolved = if repo.contains('/') {
            Some(repo.to_owned())
        } else {
            let matches: Vec<_> = repos
                .iter()
                .filter(|r| r.rsplit('/').next() == Some(repo))
                .collect();
            (matches.len() == 1).then(|| matches[0].clone())
        };
        if let Some(repo) = resolved
            && let Some(pr) = PrRef::parse(&format!("https://github.com/{repo}/pull/{number}"))
        {
            prs.insert(pr);
        }
    }
    prs
}

fn excerpt(text: &str, needle: &str) -> String {
    let Some(at) = text.find(needle) else {
        return String::new();
    };
    let before: String = text[..at]
        .chars()
        .rev()
        .take(200)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let after: String = text[at..].chars().take(350).collect();
    format!("{before}{after}")
}

fn run_git(path: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.args(["-C", path]).args(args);
    crate::lorekeeper::lookup::run(&mut cmd, Duration::from_secs(5))
        .ok()
        .filter(|(status, _)| status.success())
        .map(|(_, out)| out)
}

/// Only text and tool evidence, never private reasoning. Preserve whole messages before
/// condense() drops middle text and all but eight turns. File reads are capped at 1 MiB.
pub fn transcript_evidence(path: &Path) -> anyhow::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(
        file.metadata()?.len().saturating_sub(1_048_576),
    ))?;
    let mut bytes = Vec::new();
    file.take(1_048_576).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["isMeta"] == true {
            continue;
        }
        match v["type"].as_str() {
            Some("user" | "assistant") => {
                let content = &v["message"]["content"];
                if let Some(s) = content.as_str() {
                    out.push(s.to_owned());
                }
                for block in content.as_array().into_iter().flatten() {
                    if matches!(
                        block["type"].as_str(),
                        Some("text" | "tool_result" | "tool_use")
                    ) {
                        out.push(block.to_string());
                    }
                }
            }
            Some("response_item")
                if v["payload"]["channel"] != "analysis"
                    && matches!(
                        v["payload"]["type"].as_str(),
                        Some(
                            "message"
                                | "function_call"
                                | "function_call_output"
                                | "custom_tool_call"
                                | "custom_tool_call_output"
                        )
                    ) =>
            {
                out.push(v["payload"].to_string())
            }
            _ => {}
        }
    }
    Ok(out.join("\n"))
}

/// Shared account listing is also how terminal-only numbers can be resolved across repos.
/// A ref's presence in the shared git repository does not prove this dwarf owns it.
pub fn collect(
    candidate: &mut Candidate,
    authored: &Result<Vec<crate::review::discovery::BranchPr>, crate::review::github::GhError>,
    queue: &ReviewQueue,
    gh: &dyn GhSource,
    historical_reports: &[crate::agent_reports::Report],
) {
    let mut sources: BTreeMap<PrRef, BTreeSet<String>> = BTreeMap::new();
    let mut texts = vec![
        ("terminal".to_owned(), candidate.screen.join("\n")),
        (
            "reports".into(),
            serde_json::to_string(&candidate.reports).unwrap_or_default(),
        ),
    ];
    let historical_text: BTreeSet<_> = historical_reports
        .iter()
        .filter(|r| {
            r.origin.terminal_handle.as_deref() == Some(&candidate.handle)
                || r.node_id == candidate.id
        })
        .map(|r| format!("{} {}", r.summary, r.url.as_deref().unwrap_or("")))
        .collect();
    for text in historical_text {
        texts.push((
            "historical report (PR evidence only; not actionable)".into(),
            text,
        ));
    }
    if let Some(path) = &candidate.transcript {
        match transcript_evidence(path) {
            Ok(text) => texts.push(("transcript (messages and tools)".into(), text)),
            Err(e) => candidate
                .pr_errors
                .push(format!("Transcript PR evidence: {e}")),
        }
    }
    let mut repos: BTreeSet<String> = queue
        .entries()
        .map(|e| format!("{}/{}", e.pr.owner, e.pr.repo))
        .collect();
    if let Ok(prs) = authored {
        repos.extend(prs.iter().map(|p| format!("{}/{}", p.pr.owner, p.pr.repo)));
    }
    for (_, text) in &texts {
        repos.extend(
            crate::review::pr::find_prs(text)
                .iter()
                .map(|p| format!("{}/{}", p.owner, p.repo)),
        );
    }
    for (source, text) in &texts {
        for pr in extract(text, &repos) {
            let quote = if text.contains(&pr.url()) {
                excerpt(text, &pr.url())
            } else {
                excerpt(text, &format!("#{}", pr.number))
            };
            sources
                .entry(pr)
                .or_default()
                .insert(format!("{source}: {quote}"));
        }
    }
    // Resolve explicit PR #N / #N only through the account's known open PRs, and retain
    // ambiguity rather than guessing a repository. The model must still establish ownership.
    if let Ok(prs) = authored {
        for (source, text) in &texts {
            for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '#')) {
                if let Some(n) = word.strip_prefix('#').and_then(|n| n.parse::<u64>().ok()) {
                    let matches: Vec<_> = prs.iter().filter(|p| p.pr.number == n).collect();
                    if matches.len() == 1 {
                        sources
                            .entry(matches[0].pr.clone())
                            .or_default()
                            .insert(format!(
                                "{source}: #{n} (unique authored open PR; verify ownership): {}",
                                excerpt(text, &format!("#{n}"))
                            ));
                    }
                }
            }
        }
    }
    if let Some(path) = &candidate.worktree {
        let remote = run_git(path, &["remote", "get-url", "origin"]).unwrap_or_else(|| {
            candidate
                .pr_errors
                .push("Git origin unavailable; branch PR lookup incomplete".into());
            String::new()
        });
        let repo = crate::envoy::facts::repos::github_of(&remote);
        if repo.is_none() && !remote.trim().is_empty() {
            candidate
                .pr_errors
                .push("Git origin is not a GitHub repository URL; branch PR lookup skipped".into());
        }
        let repo = repo.as_deref();
        let refs = run_git(
            path,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads",
                "refs/remotes",
            ],
        )
        .unwrap_or_default();
        let local_branches: BTreeSet<_> = refs
            .lines()
            .filter_map(|r| r.strip_prefix("refs/heads/"))
            .collect();
        let own_prs: BTreeSet<_> = authored
            .as_ref()
            .map(|prs| prs.iter().map(|p| &p.pr).collect())
            .unwrap_or_default();
        let mut matched_refs = BTreeSet::new();
        let branch_prs = repo.map(|repo| gh.open_prs(repo));
        if let Some(Err(e)) = &branch_prs {
            candidate.pr_errors.push(format!("Branch PR lookup: {e}"));
        }
        let mut prs = authored.as_ref().cloned().unwrap_or_default();
        if let Some(Ok(branch_prs)) = branch_prs {
            prs.extend(branch_prs);
        }
        {
            for pr in &prs {
                if repo.is_some_and(|r| r.eq_ignore_ascii_case(&pr.head_repo)) {
                    for reference in refs.lines() {
                        let branch = reference.strip_prefix("refs/heads/").or_else(|| {
                            reference
                                .strip_prefix("refs/remotes/")
                                .and_then(|r| r.split_once('/').map(|(_, b)| b))
                        });
                        if branch == Some(&pr.branch)
                            && (local_branches.contains(pr.branch.as_str())
                                || candidate.branch.as_deref() == branch
                                || own_prs.contains(&pr.pr))
                        {
                            matched_refs.insert(reference.to_owned());
                            let own = candidate.branch.as_deref() == Some(&pr.branch);
                            sources.entry(pr.pr.clone()).or_default().insert(format!(
                                "git {reference}{}",
                                if own {
                                    " (dwarf worktree branch)"
                                } else {
                                    " (shared ref; ownership unproven)"
                                }
                            ));
                        }
                    }
                }
            }
        }
        candidate.git_refs = matched_refs.into_iter().collect();
    }
    if let Err(e) = authored {
        candidate
            .pr_errors
            .push(format!("Authored open PR lookup: {e}"));
    }
    // Limit expensive status reads, but expose that evidence was truncated instead of silently
    // treating an unexamined URL as absent. Most dwarves have fewer than ten references.
    if sources.len() > 40 {
        candidate
            .pr_errors
            .push(format!("{} PR references; first 40 checked", sources.len()));
    }
    let open: BTreeSet<_> = authored
        .as_ref()
        .map(|prs| prs.iter().map(|p| p.pr.clone()).collect())
        .unwrap_or_default();
    let mut sources: Vec<_> = sources.into_iter().collect();
    sources.sort_by_key(|(pr, _)| (!open.contains(pr), pr.clone()));
    candidate.prs = sources
        .into_iter()
        .take(40)
        .map(|(pr, sources)| {
            let url = pr.url();
            let status = gh.view(&url, crate::control::server::now_ms());
            Evidence {
                number: pr.number,
                in_review_queue: queue.get(&url).is_some(),
                url,
                sources: sources.into_iter().collect(),
                error: status.as_ref().err().map(ToString::to_string),
                status: status.ok(),
            }
        })
        .collect();
}

pub fn render(candidate: &Candidate) -> Value {
    json!({"git_refs":candidate.git_refs,"errors":candidate.pr_errors,"prs":candidate.prs.iter().map(|p| json!({"evidence":p,"missing_open_pr":p.missing_open(),"queue_follow_up":p.queue_follow_up(),"ownership":"Assess from quoted evidence; a mention or shared ref alone is insufficient"})).collect::<Vec<_>>()})
}

pub fn validate_fix(candidate: &Candidate, url: &str, status: &PrStatus) -> anyhow::Result<()> {
    let pr = PrRef::parse(url).ok_or_else(|| anyhow::anyhow!("Invalid PR URL"))?;
    anyhow::ensure!(
        candidate
            .prs
            .iter()
            .any(|p| PrRef::parse(&p.url).as_ref() == Some(&pr)),
        "PR is absent from this dwarf's dossier evidence"
    );
    anyhow::ensure!(
        matches!(status.state, PrState::Open | PrState::Draft),
        "PR is no longer open"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::github::Ci;
    fn status(state: PrState) -> PrStatus {
        PrStatus {
            number: 2328,
            title: "Draft on another checkout".into(),
            url: "https://github.com/depict-org/infrastructure-gitops/pull/2328".into(),
            state,
            head_sha: "abc".into(),
            ci: Ci::None,
            ankra: None,
            marker: None,
            review_decision: None,
            merged_at: None,
            fetched_at_ms: 1,
        }
    }
    fn candidate() -> Candidate {
        serde_json::from_value(json!({"id":"term:a","handle":"a","label":"Builder","state":"Idle","room":"Chamber","branch":"topic","worktree":null,"reviews":[],"reports":[],"ask":null,"screen":[],"transcript":null})).unwrap()
    }
    #[test]
    fn dossier_queue_follow_up_covers_open_draft_unknown_closed_and_queued_prs() {
        for (state, expected) in [
            (Some(PrState::Open), "fix_if_owned_otherwise_nudge"),
            (Some(PrState::Draft), "fix_if_owned_otherwise_nudge"),
            (None, "nudge_check_state_and_ownership"),
            (Some(PrState::Merged), "none_closed_or_merged"),
            (Some(PrState::Closed), "none_closed_or_merged"),
        ] {
            let mut c = candidate();
            let url = "https://github.com/example/project/pull/379";
            c.prs.push(Evidence {
                url: url.into(),
                number: 379,
                sources: vec![format!("terminal: Discussed {url}; ownership unclear")],
                status: state.map(|state| PrStatus {
                    url: url.into(),
                    number: 379,
                    ..status(state)
                }),
                error: state.is_none().then(|| "GitHub lookup failed".into()),
                in_review_queue: false,
            });
            let rendered = render(&c);
            let row = &rendered["prs"][0];
            assert_eq!(row["queue_follow_up"], expected);
            assert_eq!(row["evidence"]["url"], url);
            assert_eq!(row["evidence"]["in_review_queue"], false);
            assert!(row["ownership"].as_str().unwrap().contains("insufficient"));
            let dossier = super::super::dossier::render(&c, &[], &json!([])).unwrap();
            assert!(dossier.contains(expected));
            assert!(dossier.contains(url));
            if state.is_none() {
                assert!(dossier.contains("GitHub lookup failed"));
                assert!(!c.prs[0].missing_open());
            }
            c.prs[0].in_review_queue = true;
            assert_eq!(
                render(&c)["prs"][0]["queue_follow_up"],
                "none_already_queued"
            );
        }
    }
    #[test]
    fn extraction_normalizes_urls_and_resolves_only_unambiguous_repo_numbers() {
        let repos = BTreeSet::from([
            "depict-org/depict".into(),
            "other/depict".into(),
            "depict-org/infrastructure-gitops".into(),
        ]);
        let prs = extract(
            "[PR](https://github.com/depict-org/depict/pull/1/files). depict-org/depict#1 infrastructure-gitops#2328 depict#7 PR #8",
            &repos,
        );
        assert_eq!(prs.iter().map(|p| p.number).collect::<Vec<_>>(), [1, 2328]);
    }
    #[test]
    fn transcript_tools_preserve_pr_links_without_private_reasoning_or_prose_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        let url = status(PrState::Open).url;
        let rows = [
            json!({"type":"assistant","message":{"content":[{"type":"thinking","thinking":"SECRET"},{"type":"text","text":format!("{} {url} {}", "a".repeat(2000),"b".repeat(2000))}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","content":url}]}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","output":url}}),
            json!({"type":"response_item","payload":{"type":"message","channel":"analysis","content":"SECRET"}}),
        ];
        std::fs::write(
            &path,
            rows.iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let text = transcript_evidence(&path).unwrap();
        assert_eq!(text.matches(&url).count(), 3);
        assert!(!text.contains("SECRET"));
    }
    #[test]
    fn dossier_includes_local_and_pushed_refs_without_claiming_shared_ref_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "topic"]);
        git(&[
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ]);
        git(&[
            "remote",
            "add",
            "origin",
            "git@github.com:depict-org/infrastructure-gitops.git",
        ]);
        git(&["branch", "other"]);
        git(&["update-ref", "refs/remotes/origin/other", "HEAD"]);
        let mut c = candidate();
        c.worktree = Some(dir.path().to_string_lossy().into());
        let pr = PrRef::parse(&status(PrState::Draft).url).unwrap();
        collect(
            &mut c,
            &Ok(vec![crate::review::discovery::BranchPr {
                pr,
                head_repo: "depict-org/infrastructure-gitops".into(),
                branch: "other".into(),
            }]),
            &ReviewQueue::default(),
            &Fake,
            &[],
        );
        assert_eq!(c.prs.len(), 1);
        let sources = c.prs[0].sources.join("\n");
        assert!(sources.contains("refs/heads/other"));
        assert!(sources.contains("refs/remotes/origin/other"));
        assert!(sources.contains("ownership unproven"));
        assert!(!sources.contains("dwarf worktree branch"));
        let rendered = super::super::dossier::render(&c, &[], &json!([])).unwrap();
        assert!(rendered.contains("missing_open_pr"));
        assert!(rendered.contains("in_review_queue"));
    }

    #[test]
    fn an_origin_that_is_not_a_github_url_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        for args in [
            &["init", "-b", "topic"][..],
            &[
                "remote",
                "add",
                "origin",
                "git@github.com-work:acme/web.git",
            ],
        ] {
            let ok = Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .status()
                .unwrap();
            assert!(ok.success());
        }
        let mut c = candidate();
        c.worktree = Some(dir.path().to_string_lossy().into());
        collect(&mut c, &Ok(vec![]), &ReviewQueue::default(), &Fake, &[]);
        assert!(
            c.pr_errors
                .iter()
                .any(|e| e.contains("not a GitHub repository URL")),
            "{:?}",
            c.pr_errors
        );
        assert!(!c.pr_errors.iter().any(|e| e.contains("github.com-work")));
    }

    #[test]
    fn a_missing_origin_is_one_error() {
        let bare = tempfile::tempdir().unwrap();
        let ok = Command::new("git")
            .current_dir(bare.path())
            .args(["init", "-b", "topic"])
            .status()
            .unwrap();
        assert!(ok.success());
        let mut c = candidate();
        c.worktree = Some(bare.path().to_string_lossy().into());
        collect(&mut c, &Ok(vec![]), &ReviewQueue::default(), &Fake, &[]);
        assert_eq!(
            c.pr_errors,
            ["Git origin unavailable; branch PR lookup incomplete"]
        );
    }

    struct Fake;
    impl GhSource for Fake {
        fn view(&self, _: &str, _: i64) -> Result<PrStatus, crate::review::github::GhError> {
            Ok(status(PrState::Draft))
        }
    }
    #[test]
    fn failed_pr_lookup_keeps_mentioned_url_for_ownership_nudge() {
        struct Unavailable;
        impl GhSource for Unavailable {
            fn view(&self, _: &str, _: i64) -> Result<PrStatus, crate::review::github::GhError> {
                Err(crate::review::github::GhError::Failed(
                    "lookup timed out".into(),
                ))
            }
        }
        let mut c = candidate();
        let url = "https://github.com/example/project/pull/2144";
        c.screen = vec![format!("Discussed {url}")];
        collect(
            &mut c,
            &Ok(vec![]),
            &ReviewQueue::default(),
            &Unavailable,
            &[],
        );
        assert_eq!(c.prs.len(), 1);
        assert!(c.prs[0].status.is_none());
        assert_eq!(c.prs[0].error.as_deref(), Some("lookup timed out"));
        let rendered = super::super::dossier::render(&c, &[], &json!([])).unwrap();
        for evidence in [
            url,
            "terminal:",
            "lookup timed out",
            "nudge_check_state_and_ownership",
        ] {
            assert!(rendered.contains(evidence), "Missing evidence: {evidence}");
        }
    }

    #[test]
    fn historical_pr_reports_never_become_actionable_open_reports() {
        let mut c = candidate();
        let report = crate::agent_reports::Report::new(
            &json!({"kind":"done","summary":"Opened draft","url":status(PrState::Draft).url}),
            crate::review::Origin {
                terminal_handle: Some(c.handle.clone()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        collect(
            &mut c,
            &Ok(vec![]),
            &ReviewQueue::default(),
            &Fake,
            std::slice::from_ref(&report),
        );
        assert!(c.reports.is_empty());
        assert_eq!(c.prs.len(), 1);
        let rendered = super::super::dossier::render(&c, &[], &json!([])).unwrap();
        assert!(rendered.contains("historical report"));
        assert!(!rendered.contains(&report.id));
        assert!(c.prs[0].missing_open());
    }

    #[test]
    fn terminal_only_cross_repo_draft_is_detected_and_existing_queue_entry_is_not_missing() {
        let mut c = candidate();
        c.screen = vec!["I opened PR #2328 in another checkout".into()];
        let pr = PrRef::parse(&status(PrState::Draft).url).unwrap();
        let authored = Ok(vec![crate::review::discovery::BranchPr {
            pr: pr.clone(),
            head_repo: "depict-org/infrastructure-gitops".into(),
            branch: "other".into(),
        }]);
        let mut queue = ReviewQueue::default();
        collect(&mut c, &authored, &queue, &Fake, &[]);
        assert_eq!(c.prs.len(), 1);
        assert!(c.prs[0].missing_open());
        assert!(validate_fix(&c, &pr.url(), &status(PrState::Draft)).is_ok());
        assert!(validate_fix(&c, &pr.url(), &status(PrState::Merged)).is_err());
        assert!(validate_fix(&candidate(), &pr.url(), &status(PrState::Open)).is_err());
        let fingerprint = c.fingerprint();
        let unchanged_head = c.head_sha.clone();
        c.prs[0].status = Some(status(PrState::Closed));
        assert_ne!(fingerprint, c.fingerprint());
        assert_eq!(unchanged_head, c.head_sha);
        c.prs[0].status = Some(status(PrState::Draft));
        queue.add(
            &crate::review::ReadyMark::new(
                &pr.url(),
                None,
                None,
                Default::default(),
                crate::review::MarkSource::Discovered,
                1,
            )
            .unwrap(),
        );
        collect(&mut c, &authored, &queue, &Fake, &[]);
        assert!(!c.prs[0].missing_open());
        assert_ne!(fingerprint, c.fingerprint());
        for state in [PrState::Merged, PrState::Closed] {
            c.prs[0].in_review_queue = false;
            c.prs[0].status = Some(status(state));
            assert!(!c.prs[0].missing_open());
        }
    }
}
