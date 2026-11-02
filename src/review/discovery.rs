//! Automatic registration is observation, never a claim that a dwarf passed its gate.
use std::collections::BTreeSet;

use crate::agent_reports::Report;
use crate::clan::ClanData;
use crate::review::{MarkSource, Origin, PrRef, ReadyMark};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub repo: String,
    pub branch: String,
    pub origin: Origin,
}

/// Include sleeping and disconnected terminals; their worktrees still own open PRs.
/// An Orca worktree may outlive its terminal, in which case discovery still finds its PRs.
pub fn targets(data: &ClanData) -> Vec<Target> {
    data.worktrees
        .iter()
        .filter_map(|w| {
            let terminal = data
                .terminals
                .iter()
                .filter(|t| {
                    t.worktree_path.as_deref().map(|p| p.trim_end_matches('/'))
                        == Some(w.path.trim_end_matches('/'))
                })
                .max_by_key(|t| {
                    (
                        t.effective_identity().is_some() || data.agent_history.contains(&t.handle),
                        t.connected,
                    )
                });
            if w.is_main_worktree && terminal.is_none_or(|t| t.effective_identity().is_none()) {
                return None;
            }
            let repo = w.project_id.as_deref()?.strip_prefix("github:")?;
            let pr = PrRef::parse(&format!("https://github.com/{repo}/pull/1"))?;
            if format!("{}/{}", pr.owner, pr.repo) != repo {
                return None;
            }
            let branch = w.branch_name()?.trim();
            if branch.is_empty() {
                return None;
            }
            Some(Target {
                repo: repo.to_owned(),
                branch: branch.to_owned(),
                origin: Origin {
                    terminal_handle: terminal.map(|t| t.handle.clone()),
                    ..Origin::default()
                },
            })
        })
        .collect()
}

/// A lightweight item from the repository's paginated open-PR listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchPr {
    pub pr: PrRef,
    pub head_repo: String,
    pub branch: String,
}

pub fn match_branches(targets: &[Target], prs: &[BranchPr], now_ms: i64) -> Vec<ReadyMark> {
    let mut seen = BTreeSet::new();
    targets
        .iter()
        .flat_map(|t| {
            prs.iter()
                .filter(|p| t.repo.eq_ignore_ascii_case(&p.head_repo) && t.branch == p.branch)
                .map(|p| ReadyMark {
                    pr: p.pr.clone(),
                    title: None,
                    summary: None,
                    origin: t.origin.clone(),
                    source: MarkSource::Discovered,
                    at_ms: now_ms,
                })
        })
        .filter(|m| seen.insert(m.pr.clone()))
        .collect()
}

/// The authenticated user's PRs remain discoverable after a checkout or dwarf disappears.
/// Preserve exact branch attribution where available; authorship alone cannot name a dwarf.
pub fn authored_marks(targets: &[Target], prs: &[BranchPr], now_ms: i64) -> Vec<ReadyMark> {
    let matched = match_branches(targets, prs, now_ms);
    prs.iter()
        .map(|p| {
            matched
                .iter()
                .find(|m| m.pr == p.pr)
                .cloned()
                .unwrap_or_else(|| ReadyMark {
                    pr: p.pr.clone(),
                    title: None,
                    summary: None,
                    origin: Origin::default(),
                    source: MarkSource::Discovered,
                    at_ms: now_ms,
                })
        })
        .collect()
}

/// Both MCP report names persist the same Report; replay also covers reports made offline
/// or before automatic discovery existed. A report can mention more than one PR.
pub fn report_marks(report: &Report) -> Vec<ReadyMark> {
    let mut prs: BTreeSet<_> = std::iter::once(report.summary.as_str())
        .chain(report.url.as_deref())
        .flat_map(crate::review::pr::find_prs)
        .collect();
    let repos: BTreeSet<_> = prs
        .iter()
        .map(|p| (p.owner.clone(), p.repo.clone()))
        .collect();
    // Reports often link one PR and say "delivery PR #123" for another. Resolve that
    // explicit PR reference only when the report's full URLs name one unambiguous repo.
    if repos.len() == 1 {
        let (owner, repo) = repos.into_iter().next().unwrap();
        let words: Vec<_> = report.summary.split_whitespace().collect();
        for pair in words.windows(2) {
            if pair[0].eq_ignore_ascii_case("PR")
                && let Some(number) = pair[1]
                    .trim_end_matches(['.', ',', ';', ')'])
                    .strip_prefix('#')
                    .and_then(|n| n.parse::<u64>().ok())
                    .filter(|n| *n > 0)
            {
                prs.insert(PrRef {
                    owner: owner.clone(),
                    repo: repo.clone(),
                    number,
                });
            }
        }
    }
    prs.into_iter()
        .map(|pr| ReadyMark {
            pr,
            title: None,
            summary: Some(report.summary.clone()),
            origin: report.origin.clone(),
            source: MarkSource::Discovered,
            at_ms: report.at_ms,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::spawn::Worktree;
    use crate::orca::{AgentIdentity, Terminal};
    use crate::review::{
        ReviewQueue,
        github::{Ci, Marker, MarkerKind, PrState, PrStatus},
        view::{ReviewSection, section},
    };
    use serde_json::json;

    fn target(repo: &str, branch: &str) -> Target {
        Target {
            repo: repo.into(),
            branch: branch.into(),
            origin: Origin {
                terminal_handle: Some("dwarf".into()),
                ..Origin::default()
            },
        }
    }
    fn pr(repo: &str, branch: &str, number: u64) -> BranchPr {
        BranchPr {
            pr: PrRef::parse(&format!("https://github.com/{repo}/pull/{number}")).unwrap(),
            head_repo: repo.into(),
            branch: branch.into(),
        }
    }
    fn status(state: PrState, marker: Option<Marker>) -> PrStatus {
        PrStatus {
            number: 1,
            title: "Discovered".into(),
            url: "https://github.com/o/r/pull/1".into(),
            state,
            head_sha: "abcdef123456".into(),
            ci: Ci::None,
            ankra: None,
            marker,
            review_decision: None,
            merged_at: None,
            fetched_at_ms: 2,
        }
    }
    #[test]
    fn branches_match_exactly_with_repository_identity_and_dedupe() {
        let t = target("o/r", "feature");
        let found = match_branches(
            &[t.clone(), t],
            &[
                pr("o/r", "feature", 1),
                pr("other/r", "feature", 2),
                pr("o/r", "feature-more", 3),
                pr("o/r", "Feature", 4),
            ],
            1,
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].pr.number, 1);
        assert_eq!(found[0].origin.terminal_handle.as_deref(), Some("dwarf"));
    }
    #[test]
    fn worktrees_include_parked_disconnected_and_terminal_less_dwarves() {
        let data = ClanData {
            worktrees: vec![Worktree {
                path: "/w".into(),
                project_id: Some("github:o/r".into()),
                branch: Some("refs/heads/feature".into()),
                ..Worktree::default()
            }],
            terminals: vec![Terminal {
                handle: "sleeping".into(),
                connected: false,
                worktree_path: Some("/w/".into()),
                agent_identity: Some(AgentIdentity::Codex),
                ..Terminal::default()
            }],
            ..ClanData::default()
        };
        let found = targets(&data);
        assert_eq!(found[0].branch, "feature");
        assert_eq!(found[0].origin.terminal_handle.as_deref(), Some("sleeping"));
        let mut data = data;
        data.terminals.clear();
        assert_eq!(targets(&data).len(), 1);
        data.worktrees[0].is_main_worktree = true;
        assert!(targets(&data).is_empty());
    }
    #[test]
    fn persisted_report_captures_summary_and_url_without_claiming_ready() {
        let report = Report::new(
            &json!({"kind":"done", "summary":
            "PRs https://github.com/o/r/pull/1 and [second](https://github.com/o/r/pull/2/files).",
            "url":"https://github.com/o/r/pull/1#discussion"}),
            target("o/r", "feature").origin,
            1,
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reports.json");
        crate::agent_reports::Store::open(&path)
            .unwrap()
            .accept(report)
            .unwrap();
        let store = crate::agent_reports::Store::open(&path).unwrap();
        let marks = report_marks(&store.reports[0]);
        assert_eq!(
            marks.iter().map(|m| m.pr.number).collect::<Vec<_>>(),
            [1, 2]
        );
        let mut queue = ReviewQueue::default();
        for mark in &marks {
            queue.add(mark);
        }
        assert_eq!(queue.entries().count(), 2);
        assert!(
            queue
                .entries()
                .all(|e| section(e).0 == ReviewSection::NeedsLook)
        );
        assert!(marks.iter().all(|m| m.origin == store.reports[0].origin));
    }

    #[test]
    fn report_pr_shorthand_requires_one_explicit_repository() {
        let mut report = Report::new(
            &json!({"kind":"done", "summary":"Delivery PR #3; issue #4 is separate.",
            "url":"https://github.com/o/r/pull/1"}),
            target("o/r", "feature").origin,
            1,
        )
        .unwrap();
        assert_eq!(
            report_marks(&report)
                .iter()
                .map(|m| m.pr.number)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        report
            .summary
            .push_str(" Also https://github.com/other/repo/pull/2");
        assert_eq!(
            report_marks(&report).len(),
            2,
            "ambiguous shorthand is not guessed"
        );
        report.url = None;
        report.summary = "Delivery PR #3".into();
        assert!(report_marks(&report).is_empty());
    }
    #[test]
    fn discovery_does_not_overwrite_marks_or_undo_dismissal_and_review() {
        let mark =
            match_branches(&[target("o/r", "feature")], &[pr("o/r", "feature", 1)], 1).remove(0);
        let mut queue = ReviewQueue::default();
        queue.add(&mark);
        queue.apply_status(&mark.pr.url(), Ok(status(PrState::Open, None)), 2);
        queue.mark_reviewed(&mark.pr.url(), 3);
        let mut repeated = mark.clone();
        repeated.at_ms = 4;
        assert_eq!(
            queue.add(&repeated),
            crate::review::queue::AddOutcome::Unchanged
        );
        assert!(queue.visible(4).is_empty());
        let mut explicit = mark.clone();
        explicit.at_ms = 5;
        explicit.source = MarkSource::Tool;
        explicit.summary = Some("verified summary".into());
        queue.add(&explicit);
        queue.dismiss(&mark.pr.url(), 6);
        repeated.at_ms = 7;
        queue.add(&repeated);
        let entry = queue.get(&mark.pr.url()).unwrap();
        assert_eq!(entry.summary.as_deref(), Some("verified summary"));
        assert_eq!(entry.marked_ms, 5);
        assert_eq!(entry.source, MarkSource::Tool);
        assert!(queue.visible(7).is_empty());
    }
    #[test]
    fn discovered_drafts_markers_and_closed_prs_use_the_shared_queue() {
        let mut mark =
            match_branches(&[target("o/r", "feature")], &[pr("o/r", "feature", 1)], 1).remove(0);
        // A worker's PR is discoverable, even though the worker cannot claim gate approval.
        mark.origin.task_id = Some("task".into());
        for (state, kind, sha, expected) in [
            (
                PrState::Draft,
                Some(MarkerKind::Ready),
                "abcdef1",
                ReviewSection::NotReady,
            ),
            (
                PrState::Open,
                Some(MarkerKind::NotReady),
                "0000000",
                ReviewSection::NotReady,
            ),
            (
                PrState::Open,
                Some(MarkerKind::Ready),
                "abcdef1",
                ReviewSection::Ready,
            ),
            (
                PrState::Open,
                Some(MarkerKind::Ready),
                "0000000",
                ReviewSection::NeedsLook,
            ),
            (PrState::Open, None, "", ReviewSection::NeedsLook),
        ] {
            let mut queue = ReviewQueue::default();
            queue.add(&mark);
            queue.apply_status(
                &mark.pr.url(),
                Ok(status(
                    state,
                    kind.map(|kind| Marker {
                        kind,
                        sha: Some(sha.into()),
                        note: None,
                    }),
                )),
                2,
            );
            assert_eq!(section(queue.get(&mark.pr.url()).unwrap()).0, expected);
            assert_eq!(queue.visible(2).len(), 1);
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("queue.json");
            queue.save(&path).unwrap();
            assert_eq!(ReviewQueue::load(&path).visible(3).len(), 1);
        }
        for state in [PrState::Merged, PrState::Closed] {
            let mut queue = ReviewQueue::default();
            queue.add(&mark);
            queue.apply_status(&mark.pr.url(), Ok(status(state, None)), 2);
            assert!(queue.visible(2).is_empty());
            assert!(queue.poll_urls().is_empty());
            assert!(queue.prune(2));
        }
    }
}
