//! Slow card lookups stay off the terminal poller.

use std::collections::BTreeMap;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};

use super::ClanSource;
use crate::orca::cards::LinearIssue;
use crate::orca::spawn::Worktree;

const INTERVAL: Duration = Duration::from_secs(30);
const ISSUE_TTL: Duration = Duration::from_secs(300);
type IssueKey = (String, Option<String>);
type Update = Vec<(Worktree, Worktree)>;

#[derive(Default)]
struct Cache {
    issues: BTreeMap<IssueKey, (Duration, Option<LinearIssue>)>,
}

impl Cache {
    fn refresh(
        &mut self,
        source: &dyn ClanSource,
        worktrees: Vec<Worktree>,
        now: Duration,
    ) -> Update {
        let keys: Vec<_> = worktrees
            .iter()
            .filter_map(Worktree::linear_lookup_key)
            .collect();
        self.issues.retain(|k, _| keys.contains(k));
        if let Some(key) = keys
            .iter()
            .filter(|key| {
                self.issues
                    .get(*key)
                    .is_none_or(|(at, _)| now.saturating_sub(*at) >= ISSUE_TTL)
            })
            .min_by_key(|key| self.issues.get(*key).map(|(at, _)| *at))
        {
            let issue = source.linear_issue(&key.0, key.1.as_deref()).ok().flatten();
            let previous = self.issues.get(key).and_then(|(_, issue)| issue.clone());
            self.issues.insert(key.clone(), (now, issue.or(previous)));
        }
        let cards = source.worktree_cards().unwrap_or_default();
        worktrees
            .into_iter()
            .map(|original| {
                let mut enriched = original.clone();
                if let Some(card) = cards.iter().find(|c| {
                    c.id == original.id
                        && c.branch == original.branch
                        && original
                            .linked_pr_number()
                            .is_none_or(|n| c.linked_pr_number() == Some(n))
                }) {
                    enriched.linked_pr = card.linked_pr.clone();
                }
                enriched.linear_issue_details = original
                    .linear_lookup_key()
                    .and_then(|k| self.issues.get(&k))
                    .and_then(|(_, issue)| issue.clone());
                (original, enriched)
            })
            .collect()
    }
}

pub(super) struct CardPoller {
    requests: Option<Sender<Vec<Worktree>>>,
    updates: Receiver<Update>,
    latest: Update,
    thread: Option<JoinHandle<()>>,
}

impl CardPoller {
    pub fn spawn(source: impl ClanSource) -> Self {
        let (tx, rx) = bounded::<Vec<Worktree>>(1);
        let (updates_tx, updates) = bounded(1);
        let thread = std::thread::Builder::new()
            .name("orca-cards".into())
            .spawn(move || {
                let start = Instant::now();
                let mut due = Duration::ZERO;
                let mut cache = Cache::default();
                while let Ok(worktrees) = rx.recv() {
                    let now = start.elapsed();
                    if now < due {
                        continue;
                    }
                    due = now + INTERVAL;
                    let worktrees = rx.try_iter().last().unwrap_or(worktrees);
                    let update = cache.refresh(&source, worktrees, now);
                    let _ = updates_tx.try_send(update);
                }
            })
            .expect("spawn card poller thread");
        Self {
            requests: Some(tx),
            updates,
            latest: Vec::new(),
            thread: Some(thread),
        }
    }

    pub fn enrich(&mut self, worktrees: &mut [Worktree]) {
        if let Some(requests) = &self.requests {
            let _ = requests.try_send(worktrees.to_vec());
        }
        if let Some(update) = self.updates.try_iter().last() {
            self.latest = update;
        }
        apply(worktrees, &self.latest);
    }
}

fn apply(worktrees: &mut [Worktree], update: &Update) {
    for worktree in worktrees {
        let Some((original, enriched)) = update
            .iter()
            .find(|(o, _)| o.id == worktree.id && o.branch == worktree.branch)
        else {
            continue;
        };
        if original.linked_pr == worktree.linked_pr {
            worktree.linked_pr = enriched.linked_pr.clone();
        }
        if original.linear_lookup_key() == worktree.linear_lookup_key() {
            worktree.linear_issue_details = enriched.linear_issue_details.clone();
        }
    }
}

impl Drop for CardPoller {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::cards::LinearLink;
    use crate::orca::{InboxMessage, OrcaError, Run, Task, Terminal, Worker};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Source {
        calls: Arc<Mutex<Vec<IssueKey>>>,
        fail: bool,
        block: Option<(Sender<()>, Receiver<()>)>,
    }

    impl ClanSource for Source {
        fn terminals(&self) -> Result<Vec<Terminal>, OrcaError> {
            Ok(Vec::new())
        }
        fn runs(&self) -> Result<Vec<Run>, OrcaError> {
            Ok(Vec::new())
        }
        fn workers(&self) -> Result<Vec<Worker>, OrcaError> {
            Ok(Vec::new())
        }
        fn tasks(&self, _: &str) -> Result<Vec<Task>, OrcaError> {
            Ok(Vec::new())
        }
        fn inbox(&self, _: u64) -> Result<Vec<InboxMessage>, OrcaError> {
            Ok(Vec::new())
        }
        fn worktree_cards(&self) -> Result<Vec<Worktree>, OrcaError> {
            Ok(crate::orca::cards::parse_worktree_ps(include_bytes!(
                "../../tests/fixtures/orca/worktree_ps.json"
            ))
            .unwrap()
            .worktrees)
        }
        fn linear_issue(
            &self,
            issue: &str,
            workspace: Option<&str>,
        ) -> Result<Option<LinearIssue>, OrcaError> {
            self.calls
                .lock()
                .unwrap()
                .push((issue.into(), workspace.map(str::to_owned)));
            if let Some((entered, release)) = &self.block {
                entered.send(()).unwrap();
                release.recv().unwrap();
            }
            if self.fail {
                return Err(OrcaError::Timeout {
                    args: "linear issue".into(),
                    after: Duration::from_secs(5),
                });
            }
            Ok(Some(LinearIssue {
                identifier: "ENG-123".into(),
                title: "Card details".into(),
                url: "https://linear.app/example/issue/ENG-123".into(),
            }))
        }
    }

    fn card() -> Worktree {
        crate::orca::spawn::parse_worktree_list(include_bytes!(
            "../../tests/fixtures/orca/worktree_cards.json"
        ))
        .unwrap()
        .worktrees
        .remove(0)
    }

    #[test]
    fn caches_failures_and_successes_and_separates_workspaces() {
        for fail in [false, true] {
            let source = Source {
                fail,
                ..Default::default()
            };
            let mut cache = Cache::default();
            let update = cache.refresh(&source, vec![card()], Duration::ZERO);
            assert_eq!(update[0].1.linked_pr_state(), Some("merged"));
            assert_eq!(update[0].1.linear_issue_details.is_some(), !fail);
            cache.refresh(&source, vec![card()], Duration::from_secs(299));
            assert_eq!(source.calls.lock().unwrap().len(), 1);
            cache.refresh(&source, vec![card()], ISSUE_TTL);
            assert_eq!(source.calls.lock().unwrap().len(), 2);
            let mut other = card();
            other.linked_linear_issue_workspace_id = Some("other".into());
            cache.refresh(&source, vec![card(), other], ISSUE_TTL);
            assert_eq!(
                source.calls.lock().unwrap().last().unwrap().1.as_deref(),
                Some("other")
            );
        }
    }

    #[test]
    fn uncached_issues_are_not_starved_by_expired_earlier_entries() {
        let source = Source::default();
        let mut cache = Cache::default();
        let cards: Vec<_> = (0..12)
            .map(|n| {
                let mut c = card();
                c.linked_linear_issue = Some(LinearLink::Identifier(format!("ENG-{n}")));
                c
            })
            .collect();
        for n in 0..12 {
            cache.refresh(&source, cards.clone(), INTERVAL * n);
        }
        let calls = source.calls.lock().unwrap();
        assert_eq!(calls.len(), 12);
        assert_eq!(calls.last().unwrap().0, "ENG-11");
    }

    #[test]
    fn a_different_pr_in_ps_does_not_replace_the_explicit_link() {
        let mut original = card();
        original.linked_pr = Some(serde_json::json!(99));
        let update = Cache::default().refresh(&Source::default(), vec![original], Duration::ZERO);
        assert_eq!(update[0].1.linked_pr_number(), Some(99));
        assert!(update[0].1.linked_pr_state().is_none());
    }

    #[test]
    fn late_results_never_restore_cleared_or_changed_links_or_comments() {
        let update = Cache::default().refresh(&Source::default(), vec![card()], Duration::ZERO);
        for link in [None, Some(LinearLink::Identifier("ENG-456".into()))] {
            let mut changed = card();
            changed.linked_linear_issue = link.clone();
            changed.linked_pr = None;
            changed.comment = Some("New checkpoint".into());
            let mut current = vec![changed];
            apply(&mut current, &update);
            assert_eq!(current[0].comment.as_deref(), Some("New checkpoint"));
            assert_eq!(current[0].linked_linear_issue, link);
            assert!(current[0].linear_issue_details.is_none());
            assert!(current[0].linked_pr.is_none());
        }
    }

    #[test]
    fn enrichment_does_not_wait_for_linear_and_joins_after_release() {
        let (entered_tx, entered_rx) = bounded(1);
        let (release_tx, release_rx) = bounded(1);
        let source = Source {
            block: Some((entered_tx, release_rx)),
            ..Default::default()
        };
        let mut worker = CardPoller::spawn(source);
        let mut cards = vec![card()];
        worker.enrich(&mut cards);
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // The lookup is blocked until this test releases it; enrichment must still return.
        worker.enrich(&mut cards);
        assert!(cards[0].linear_issue_details.is_none());
        release_tx.send(()).unwrap();
        let update = worker.updates.recv_timeout(Duration::from_secs(2)).unwrap();
        apply(&mut cards, &update);
        assert_eq!(
            cards[0].linear_issue_details.as_ref().unwrap().title,
            "Card details"
        );
    }
}
