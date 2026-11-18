//! Audited, reversible changes to the app's local stores.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    agent_reports::{Report, Store},
    ask::{Asks, PendingAsk},
    model::{Node, NodeId, NodeKind},
    review::{MarkSource, Origin, ReadyMark, ReviewQueue},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    DryRun,
    Live,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    MarkPrReady { pr_url: String },
    ReleaseReviewHold { pr_url: String },
    RestoreReviewHold { pr_url: String },
    AckReport { report_id: String },
    RaiseQuestion { question: String },
    ClearStaleAsk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub node_id: NodeId,
    pub terminal_handle: String,
    pub label: String,
}

impl Agent {
    pub fn from_node(node: &Node) -> Result<Self> {
        ensure!(
            node.kind != NodeKind::Worker && node.task_id.is_none() && node.dispatch_id.is_none(),
            "Inspector corrections cannot target run workers"
        );
        Ok(Self {
            node_id: node.id.clone(),
            terminal_handle: node
                .terminal_handle
                .clone()
                .context("agent has no terminal")?,
            label: node.label.clone(),
        })
    }

    fn origin(&self) -> Origin {
        Origin {
            terminal_handle: Some(self.terminal_handle.clone()),
            ..Origin::default()
        }
    }

    fn owns(&self, report: &Report) -> bool {
        report.node_id == self.node_id.as_str()
            || report.origin.terminal_handle.as_deref() == Some(&self.terminal_handle)
    }
}

/// `inspector_fix`: `{agent: "node-id|handle|label", action: {kind: "mark_pr_ready",
/// pr_url: "..."}, evidence: "quoted facts", pass_id: "...", mode: "dry_run"|"live"}`.
/// `inspector_undo`: `{correction_id: "..."}`. Both return a [`Correction`] directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixRequest {
    pub agent: String,
    pub action: Action,
    pub evidence: String,
    pub pass_id: String,
    pub mode: Mode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Correction {
    pub id: String,
    pub pass_id: String,
    pub at_ms: i64,
    pub agent: Agent,
    pub action: Action,
    pub evidence: String,
    pub mode: Mode,
    pub applied: bool,
    pub undone_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Undo {
    None,
    AddedReview {
        pr_url: String,
    },
    Hold {
        pr_url: String,
        marked_ms: i64,
        released: bool,
    },
    Report {
        report_id: String,
    },
    Question {
        report_id: String,
        #[serde(default)]
        replaced: Vec<Report>,
    },
    Ask {
        ask: PendingAsk,
        report_ids: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    correction: Correction,
    undo: Undo,
}

pub struct Stores<'a> {
    pub review: &'a mut ReviewQueue,
    pub review_path: Option<&'a Path>,
    pub reports: &'a mut Store,
    pub asks: &'a mut Asks,
    pub inferred_ask: Option<PendingAsk>,
}

/// Latest record per correction ID; undo appends another record with the same ID.
/// Each JSONL line is a Correction plus private `undo` metadata for restart-safe undo.
pub struct Corrections {
    file: File,
    records: BTreeMap<String, Record>,
}

impl Corrections {
    pub fn default_path() -> PathBuf {
        crate::claude::hook::data_dir().join("inspector/corrections.jsonl")
    }

    pub fn open(path: &Path) -> Result<Self> {
        fs::create_dir_all(path.parent().context("corrections path has no parent")?)?;
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)?;
        file.lock()?;
        let mut records = BTreeMap::new();
        let len = file.metadata()?.len();
        let mut truncate_at = None;
        let mut needs_newline = false;
        {
            let mut reader = BufReader::new(&mut file);
            let mut offset = 0;
            let mut line = Vec::new();
            loop {
                line.clear();
                let start = offset;
                let read = reader.read_until(b'\n', &mut line)?;
                if read == 0 {
                    break;
                }
                offset += read as u64;
                needs_newline = !line.ends_with(b"\n");
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                match serde_json::from_slice::<Record>(&line) {
                    Ok(record) => {
                        records.insert(record.correction.id.clone(), record);
                    }
                    Err(error) if offset == len => {
                        log::warn!(
                            "discarding torn trailing correction in {}: {error}",
                            path.display()
                        );
                        truncate_at = Some(start);
                        break;
                    }
                    Err(error) => return Err(error).context("invalid corrections journal"),
                }
            }
        }
        if let Some(offset) = truncate_at {
            file.set_len(offset)?;
            file.sync_data()?;
        } else if needs_newline {
            file.write_all(b"\n")?;
            file.sync_data()?;
        }
        Ok(Self { file, records })
    }

    pub fn history(&self) -> Vec<Correction> {
        let mut result: Vec<_> = self
            .records
            .values()
            .map(|r| r.correction.clone())
            .collect();
        result.sort_by(|a, b| a.at_ms.cmp(&b.at_ms).then(a.id.cmp(&b.id)));
        result
    }

    pub fn restore_ask_suppressions(&self, asks: &mut Asks) {
        for correction in self.history() {
            if correction.applied
                && correction.undone_at_ms.is_none()
                && matches!(correction.action, Action::ClearStaleAsk)
            {
                asks.clear_stale(&correction.agent.terminal_handle, correction.at_ms);
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&Correction> {
        self.records.get(id).map(|r| &r.correction)
    }

    pub fn apply(
        &mut self,
        node: &Node,
        request: FixRequest,
        stores: &mut Stores<'_>,
        now: i64,
    ) -> Result<Correction> {
        let agent = Agent::from_node(node)?;
        if matches!(request.action, Action::MarkPrReady { .. }) {
            ensure!(
                matches!(
                    node.kind,
                    NodeKind::Terminal | NodeKind::Coordinator | NodeKind::Attendant
                ),
                "only standalone agents and coordinators can mark PRs ready"
            );
        }
        ensure!(!request.pass_id.trim().is_empty(), "pass_id is empty");
        ensure!(
            !request.evidence.trim().is_empty() && request.evidence.chars().count() <= 600,
            "evidence must contain 1–600 characters"
        );
        let mut correction = Correction {
            id: crate::chat::session::new_uuid(),
            pass_id: request.pass_id,
            at_ms: now,
            agent,
            action: request.action,
            evidence: request.evidence,
            mode: request.mode,
            applied: false,
            undone_at_ms: None,
        };
        let before = Snapshot::of(stores);
        let result = apply_action(&correction, stores);
        let undo = match result {
            Ok(undo) => undo,
            Err(error) => {
                before.restore_memory(stores);
                return Err(error);
            }
        };
        if correction.mode == Mode::DryRun {
            before.restore_memory(stores);
            self.append(Record {
                correction: correction.clone(),
                undo: Undo::None,
            })?;
        } else {
            correction.applied = undo != Undo::None;
            self.commit(
                stores,
                before,
                Record {
                    correction: correction.clone(),
                    undo,
                },
            )?;
        }
        Ok(correction)
    }

    pub fn undo(&mut self, id: &str, stores: &mut Stores<'_>, now: i64) -> Result<Correction> {
        let mut record = self
            .records
            .get(id)
            .context("correction not found")?
            .clone();
        ensure!(
            record.correction.applied && record.correction.undone_at_ms.is_none(),
            "only applied, not-yet-undone corrections can be undone"
        );
        let before = Snapshot::of(stores);
        if let Err(error) = undo_action(&record, stores) {
            before.restore_memory(stores);
            return Err(error);
        }
        record.correction.undone_at_ms = Some(now);
        self.commit(stores, before, record.clone())?;
        Ok(record.correction)
    }

    fn append(&mut self, record: Record) -> Result<()> {
        let mut bytes = serde_json::to_vec(&record)?;
        bytes.push(b'\n');
        let len = self.file.metadata()?.len();
        if let Err(error) = self
            .file
            .write_all(&bytes)
            .and_then(|()| self.file.sync_data())
        {
            self.file
                .set_len(len)
                .context("rolling back incomplete correction record")?;
            return Err(error.into());
        }
        self.records.insert(record.correction.id.clone(), record);
        Ok(())
    }

    fn commit(&mut self, stores: &mut Stores<'_>, before: Snapshot, record: Record) -> Result<()> {
        let review_changed = *stores.review != before.review;
        let reports_changed = stores.reports.reports != before.reports;
        let save = |stores: &Stores<'_>| -> Result<()> {
            if review_changed && let Some(path) = stores.review_path {
                stores.review.save(path)?;
            }
            if reports_changed {
                stores.reports.save()?;
            }
            Ok(())
        };
        if let Err(error) = save(stores).and_then(|()| self.append(record)) {
            before.restore_memory(stores);
            save(stores).context(format!("correction failed ({error}); rollback also failed"))?;
            return Err(error);
        }
        Ok(())
    }
}

struct Snapshot {
    review: ReviewQueue,
    reports: Vec<Report>,
    asks: Asks,
}
impl Snapshot {
    fn of(stores: &Stores<'_>) -> Self {
        Self {
            review: stores.review.clone(),
            reports: stores.reports.reports.clone(),
            asks: stores.asks.clone(),
        }
    }
    fn restore_memory(self, stores: &mut Stores<'_>) {
        *stores.review = self.review;
        stores.reports.reports = self.reports;
        *stores.asks = self.asks;
    }
}

fn apply_action(c: &Correction, stores: &mut Stores<'_>) -> Result<Undo> {
    let agent = &c.agent;
    Ok(match &c.action {
        Action::MarkPrReady { pr_url } => {
            let mark = ReadyMark::new(
                pr_url,
                None,
                None,
                agent.origin(),
                MarkSource::Tool,
                c.at_ms,
            )
            .map_err(anyhow::Error::msg)?;
            if stores.review.add_inspector(&mark, &c.id) {
                Undo::AddedReview {
                    pr_url: mark.pr.url(),
                }
            } else {
                Undo::None
            }
        }
        Action::ReleaseReviewHold { pr_url } | Action::RestoreReviewHold { pr_url } => {
            let entry = stores
                .review
                .get(pr_url)
                .context("PR is not in the review queue")?;
            ensure!(
                entry.origin.terminal_handle.as_deref() == Some(&agent.terminal_handle),
                "review entry belongs to another agent"
            );
            let released = entry.review_hold_released;
            let marked_ms = entry.marked_ms;
            let next = matches!(c.action, Action::ReleaseReviewHold { .. });
            if stores.review.set_review_hold(pr_url, next) {
                Undo::Hold {
                    pr_url: pr_url.clone(),
                    marked_ms,
                    released,
                }
            } else {
                Undo::None
            }
        }
        Action::AckReport { report_id } => {
            let report = stores
                .reports
                .reports
                .iter_mut()
                .find(|r| &r.id == report_id)
                .context("report not found")?;
            ensure!(agent.owns(report), "report belongs to another agent");
            if report.acknowledged {
                Undo::None
            } else {
                report.acknowledged = true;
                Undo::Report {
                    report_id: report_id.clone(),
                }
            }
        }
        Action::RaiseQuestion { question } => {
            let mut report = Report::new(
                &serde_json::json!({"kind":"question", "summary":question}),
                agent.origin(),
                c.at_ms,
            )
            .map_err(anyhow::Error::msg)?;
            report.node_id = agent.node_id.to_string();
            report.label = agent.label.clone();
            let report_id = report.id.clone();
            let replaced = stores
                .reports
                .reports
                .iter()
                .filter(|r| agent.owns(r))
                .cloned()
                .collect();
            stores.reports.reports.retain(|r| !agent.owns(r));
            stores.reports.reports.push(report);
            Undo::Question {
                report_id,
                replaced,
            }
        }
        Action::ClearStaleAsk => {
            let ask = stores
                .asks
                .get(&agent.terminal_handle)
                .cloned()
                .or_else(|| {
                    stores
                        .reports
                        .reports
                        .iter()
                        .find(|r| agent.owns(r) && r.from_ask && !r.acknowledged)
                        .map(|r| PendingAsk {
                            question: r.summary.clone(),
                            at_ms: r.at_ms,
                        })
                })
                .or_else(|| {
                    stores.inferred_ask.clone().filter(|q| {
                        stores
                            .asks
                            .suppressed_through(&agent.terminal_handle)
                            .is_none_or(|at| q.at_ms > at)
                    })
                });
            let Some(ask) = ask else {
                if stores
                    .asks
                    .suppressed_through(&agent.terminal_handle)
                    .is_some()
                {
                    return Ok(Undo::None);
                }
                bail!("agent has no pending ask");
            };
            let mut report_ids = Vec::new();
            for report in &mut stores.reports.reports {
                if agent.owns(report)
                    && report.from_ask
                    && !report.acknowledged
                    && report.at_ms <= c.at_ms
                {
                    report.acknowledged = true;
                    report_ids.push(report.id.clone());
                }
            }
            stores.asks.clear_stale(&agent.terminal_handle, c.at_ms);
            Undo::Ask { ask, report_ids }
        }
    })
}

fn undo_action(record: &Record, stores: &mut Stores<'_>) -> Result<()> {
    let c = &record.correction;
    match &record.undo {
        Undo::None => bail!("correction changed nothing"),
        Undo::AddedReview { pr_url } => {
            ensure!(
                stores.review.remove_inspector(pr_url, &c.id),
                "review entry is no longer owned by this correction; refusing undo"
            );
        }
        Undo::Hold {
            pr_url,
            marked_ms,
            released,
        } => {
            let entry = stores
                .review
                .get(pr_url)
                .context("review entry no longer exists")?;
            ensure!(
                entry.marked_ms == *marked_ms
                    && entry.origin.terminal_handle.as_deref() == Some(&c.agent.terminal_handle)
                    && entry.review_hold_released != *released,
                "review hold changed since this correction"
            );
            stores.review.set_review_hold(pr_url, *released);
        }
        Undo::Report { report_id } | Undo::Question { report_id, .. } => {
            let report = stores
                .reports
                .reports
                .iter_mut()
                .find(|r| &r.id == report_id)
                .context("report no longer exists")?;
            report.acknowledged = matches!(record.undo, Undo::Question { .. });
            if let Undo::Question { replaced, .. } = &record.undo {
                stores.reports.reports.extend(replaced.iter().cloned());
            }
        }
        Undo::Ask { ask, report_ids } => {
            ensure!(
                stores
                    .asks
                    .suppressed_through(&c.agent.terminal_handle)
                    .is_none_or(|at| at == c.at_ms),
                "a newer correction cleared this ask"
            );
            ensure!(
                stores
                    .inferred_ask
                    .as_ref()
                    .is_none_or(|q| q.at_ms <= c.at_ms),
                "agent has a newer transcript question; refusing to replace it"
            );
            ensure!(
                stores.asks.restore(&c.agent.terminal_handle, ask.clone()),
                "agent has a newer ask; refusing to replace it"
            );
            for report in &mut stores.reports.reports {
                if report_ids.contains(&report.id) {
                    report.acknowledged = false;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NodeState;

    const URL: &str = "https://github.com/o/r/pull/1";

    fn node() -> Node {
        Node {
            status_summary: None,
            mission: None,
            id: NodeId::terminal("t1"),
            kind: NodeKind::Terminal,
            label: "Dwarf".into(),
            terminal_handle: Some("t1".into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: Some("feature".into()),
            last_output_ms: None,
            preview: None,
            state: NodeState::Working,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        }
    }

    fn request(action: Action, mode: Mode) -> FixRequest {
        FixRequest {
            agent: "t1".into(),
            action,
            evidence: "Screen: 'Which branch?'".into(),
            pass_id: "pass-1".into(),
            mode,
        }
    }

    fn ready(at: i64) -> ReadyMark {
        ReadyMark::new(
            URL,
            None,
            None,
            Agent::from_node(&node()).unwrap().origin(),
            MarkSource::Tool,
            at,
        )
        .unwrap()
    }

    fn report() -> Report {
        let mut report = Report::new(
            &serde_json::json!({"kind":"question","summary":"Which branch?"}),
            Agent::from_node(&node()).unwrap().origin(),
            1,
        )
        .unwrap();
        report.from_ask = true;
        report
    }

    struct Fixture {
        dir: tempfile::TempDir,
        review: ReviewQueue,
        reports: Store,
        asks: Asks,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let reports = Store::open(&dir.path().join("reports.json")).unwrap();
            Self {
                dir,
                review: ReviewQueue::default(),
                reports,
                asks: Asks::new(),
            }
        }
        fn journal(&self) -> Corrections {
            Corrections::open(&self.dir.path().join("inspector/corrections.jsonl")).unwrap()
        }
        fn apply(
            &mut self,
            journal: &mut Corrections,
            action: Action,
            mode: Mode,
        ) -> Result<Correction> {
            let path = self.dir.path().join("review-queue.json");
            journal.apply(
                &node(),
                request(action, mode),
                &mut Stores {
                    review: &mut self.review,
                    review_path: Some(&path),
                    reports: &mut self.reports,
                    asks: &mut self.asks,
                    inferred_ask: None,
                },
                10,
            )
        }
        fn undo(&mut self, journal: &mut Corrections, id: &str) -> Result<Correction> {
            let path = self.dir.path().join("review-queue.json");
            journal.undo(
                id,
                &mut Stores {
                    review: &mut self.review,
                    review_path: Some(&path),
                    reports: &mut self.reports,
                    asks: &mut self.asks,
                    inferred_ask: None,
                },
                20,
            )
        }
    }

    #[test]
    fn every_action_applies_and_undoes_after_journal_restart() {
        for which in 0..6 {
            let mut f = Fixture::new();
            f.review.add(&ready(1));
            let mut report = report();
            if which == 4 {
                report.kind = "done".into();
                report.from_ask = false;
            }
            f.reports.accept(report.clone()).unwrap();
            let ask = PendingAsk {
                question: "Which branch?".into(),
                at_ms: 1,
            };
            f.asks.insert("t1", ask.clone());
            let action = match which {
                0 => Action::MarkPrReady {
                    pr_url: "https://github.com/o/r/pull/2".into(),
                },
                1 => Action::ReleaseReviewHold { pr_url: URL.into() },
                2 => {
                    f.review.set_review_hold(URL, true);
                    Action::RestoreReviewHold { pr_url: URL.into() }
                }
                3 => Action::AckReport {
                    report_id: report.id.clone(),
                },
                4 => Action::RaiseQuestion {
                    question: "Which next?".into(),
                },
                _ => Action::ClearStaleAsk,
            };
            let before_review = f.review.clone();
            let before_asks = f.asks.clone();
            let mut journal = f.journal();
            let correction = f.apply(&mut journal, action.clone(), Mode::Live).unwrap();
            assert!(correction.applied, "{action:?}");
            match which {
                0 => assert_eq!(f.review.entries().count(), 2),
                1 => assert!(f.review.get(URL).unwrap().review_hold_released),
                2 => assert!(!f.review.get(URL).unwrap().review_hold_released),
                3 => assert!(f.reports.reports[0].acknowledged),
                4 => {
                    assert_eq!(f.reports.reports.len(), 1);
                    assert_eq!(f.reports.reports[0].summary, "Which next?");
                }
                _ => {
                    assert!(f.asks.get("t1").is_none());
                    assert!(f.reports.reports[0].acknowledged);
                }
            }
            drop(journal);
            let mut journal = f.journal();
            assert_eq!(journal.get(&correction.id), Some(&correction));
            let undone = f.undo(&mut journal, &correction.id).unwrap();
            assert_eq!(undone.undone_at_ms, Some(20));
            assert!(f.undo(&mut journal, &correction.id).is_err());
            assert_eq!(f.review, before_review, "{action:?}");
            assert_eq!(f.asks, before_asks, "{action:?}");
            if which == 4 {
                assert!(f.reports.reports[0].acknowledged);
                assert_eq!(f.reports.reports[1], report);
                let saved: Vec<Report> =
                    serde_json::from_slice(&fs::read(f.dir.path().join("reports.json")).unwrap())
                        .unwrap();
                assert_eq!(saved[1], report);
                assert!(!saved[1].acknowledged);
            } else {
                assert!(!f.reports.reports[0].acknowledged);
            }
            assert_eq!(journal.history().len(), 1);
            let text =
                fs::read_to_string(f.dir.path().join("inspector/corrections.jsonl")).unwrap();
            assert_eq!(text.lines().count(), 2);
            assert_eq!(
                serde_json::from_str::<Correction>(text.lines().last().unwrap()).unwrap(),
                undone
            );
        }
    }

    #[test]
    fn every_dry_run_records_without_changing_stores() {
        for which in 0..6 {
            let mut f = Fixture::new();
            f.review.add(&ready(1));
            let report = report();
            f.reports.accept(report.clone()).unwrap();
            f.asks.insert(
                "t1",
                PendingAsk {
                    question: "Which branch?".into(),
                    at_ms: 1,
                },
            );
            let action = match which {
                0 => Action::MarkPrReady {
                    pr_url: "https://github.com/o/r/pull/2".into(),
                },
                1 => Action::ReleaseReviewHold { pr_url: URL.into() },
                2 => {
                    f.review.set_review_hold(URL, true);
                    Action::RestoreReviewHold { pr_url: URL.into() }
                }
                3 => Action::AckReport {
                    report_id: report.id.clone(),
                },
                4 => Action::RaiseQuestion {
                    question: "Which next?".into(),
                },
                _ => Action::ClearStaleAsk,
            };
            let review = f.review.clone();
            let asks = f.asks.clone();
            let reports = f.reports.reports.clone();
            let report_bytes = fs::read(f.dir.path().join("reports.json")).unwrap();
            let mut journal = f.journal();
            let correction = f.apply(&mut journal, action, Mode::DryRun).unwrap();
            assert!(!correction.applied);
            assert_eq!(f.review, review);
            assert_eq!(f.asks, asks);
            assert_eq!(f.reports.reports, reports);
            assert_eq!(
                fs::read(f.dir.path().join("reports.json")).unwrap(),
                report_bytes
            );
            assert!(!f.dir.path().join("review-queue.json").exists());
            assert!(f.undo(&mut journal, &correction.id).is_err());
            assert_eq!(journal.history(), [correction]);
        }
    }

    #[test]
    fn inspector_never_removes_an_existing_or_remarked_entry() {
        let mut f = Fixture::new();
        f.review.add(&ready(1));
        let before = f.review.clone();
        let mut journal = f.journal();
        let c = f
            .apply(
                &mut journal,
                Action::MarkPrReady { pr_url: URL.into() },
                Mode::Live,
            )
            .unwrap();
        assert!(!c.applied);
        assert!(f.undo(&mut journal, &c.id).is_err());
        assert_eq!(f.review, before);

        f.review = ReviewQueue::default();
        let c = f
            .apply(
                &mut journal,
                Action::MarkPrReady { pr_url: URL.into() },
                Mode::Live,
            )
            .unwrap();
        f.review.add(&ready(11));
        let remarked = f.review.clone();
        let error = f.undo(&mut journal, &c.id).unwrap_err();
        assert!(error.to_string().contains("no longer owned"));
        assert_eq!(f.review, remarked);
        assert_eq!(journal.get(&c.id).unwrap().undone_at_ms, None);
        drop(journal);
        assert_eq!(f.journal().get(&c.id).unwrap().undone_at_ms, None);
    }

    #[test]
    fn missing_draft_fix_preserves_attribution_and_repeated_fix_cannot_reset_queue_state() {
        let mut f = Fixture::new();
        let mut journal = f.journal();
        let action = Action::MarkPrReady { pr_url: URL.into() };
        assert!(
            f.apply(&mut journal, action.clone(), Mode::Live)
                .unwrap()
                .applied
        );
        assert_eq!(
            f.review.get(URL).unwrap().origin.terminal_handle.as_deref(),
            Some("t1")
        );
        let status = crate::review::github::parse_view(&serde_json::json!({
            "number":1,"title":"Draft","url":URL,"state":"OPEN","isDraft":true,"headRefOid":"abc","statusCheckRollup":[],"comments":[],"body":""
        }), 11).unwrap();
        f.review.apply_status(URL, Ok(status), 11);
        assert_eq!(
            crate::review::view::section(f.review.get(URL).unwrap()).0,
            crate::review::view::ReviewSection::NotReady
        );
        f.review.dismiss(URL, 12);
        let before = f.review.clone();
        assert!(!f.apply(&mut journal, action, Mode::Live).unwrap().applied);
        assert_eq!(f.review, before);
        assert_eq!(f.review.entries().count(), 1);
    }

    #[test]
    fn workers_are_refused_even_in_dry_run_or_with_mismatched_kind() {
        for which in 0..3 {
            let mut n = node();
            match which {
                0 => n.kind = NodeKind::Worker,
                1 => n.task_id = Some("task".into()),
                _ => n.dispatch_id = Some("dispatch".into()),
            }
            for mode in [Mode::DryRun, Mode::Live] {
                let mut f = Fixture::new();
                let mut journal = f.journal();
                let error = journal
                    .apply(
                        &n,
                        request(Action::MarkPrReady { pr_url: URL.into() }, mode),
                        &mut Stores {
                            review: &mut f.review,
                            review_path: None,
                            reports: &mut f.reports,
                            asks: &mut f.asks,
                            inferred_ask: None,
                        },
                        10,
                    )
                    .unwrap_err();
                assert!(error.to_string().contains("run workers"));
                assert!(journal.history().is_empty());
                assert!(f.review.entries().next().is_none());
            }
        }
    }

    #[test]
    fn undo_does_not_replace_a_newer_ask_or_remarked_hold() {
        let mut f = Fixture::new();
        f.asks.insert(
            "t1",
            PendingAsk {
                question: "old".into(),
                at_ms: 1,
            },
        );
        let mut journal = f.journal();
        let c = f
            .apply(&mut journal, Action::ClearStaleAsk, Mode::Live)
            .unwrap();
        let newer = PendingAsk {
            question: "new".into(),
            at_ms: 11,
        };
        f.asks.insert("t1", newer.clone());
        assert!(f.undo(&mut journal, &c.id).is_err());
        assert_eq!(f.asks.get("t1"), Some(&newer));
        f.review.add(&ready(1));
        let c = f
            .apply(
                &mut journal,
                Action::ReleaseReviewHold { pr_url: URL.into() },
                Mode::Live,
            )
            .unwrap();
        f.review.add(&ready(11));
        let before = f.review.clone();
        assert!(f.undo(&mut journal, &c.id).is_err());
        assert_eq!(f.review, before);
    }

    #[test]
    fn evidence_is_unicode_bounded_and_actions_are_closed() {
        let mut f = Fixture::new();
        let mut journal = f.journal();
        for size in [600, 601] {
            let mut req = request(
                Action::RaiseQuestion {
                    question: "Why?".into(),
                },
                Mode::DryRun,
            );
            req.evidence = "å".repeat(size);
            let result = journal.apply(
                &node(),
                req,
                &mut Stores {
                    review: &mut f.review,
                    review_path: None,
                    reports: &mut f.reports,
                    asks: &mut f.asks,
                    inferred_ask: None,
                },
                1,
            );
            assert_eq!(result.is_ok(), size == 600);
        }
        assert!(
            serde_json::from_value::<Action>(serde_json::json!({"kind":"merge_pr","pr_url":URL}))
                .is_err()
        );
        let params = serde_json::to_value(request(Action::ClearStaleAsk, Mode::DryRun)).unwrap();
        assert_eq!(
            params["action"],
            serde_json::json!({"kind":"clear_stale_ask"})
        );
        assert_eq!(params["mode"], "dry_run");
    }

    #[test]
    fn report_and_review_ownership_are_checked() {
        let mut f = Fixture::new();
        let mut mark = ready(1);
        mark.origin.terminal_handle = Some("someone-else".into());
        f.review.add(&mark);
        let mut r = report();
        r.origin.terminal_handle = Some("someone-else".into());
        r.node_id = "term:someone-else".into();
        f.reports.accept(r.clone()).unwrap();
        let mut journal = f.journal();
        for action in [
            Action::ReleaseReviewHold { pr_url: URL.into() },
            Action::AckReport { report_id: r.id },
        ] {
            assert!(f.apply(&mut journal, action, Mode::Live).is_err());
        }
        assert!(journal.history().is_empty());
        assert!(!f.reports.reports[0].acknowledged);
        assert!(!f.review.get(URL).unwrap().review_hold_released);
    }
    #[test]
    fn inferred_ask_clear_survives_restart_and_undo_refuses_newer_transcript_question() {
        let mut f = Fixture::new();
        let mut journal = f.journal();
        let old = PendingAsk {
            question: "Which branch?".into(),
            at_ms: 1,
        };
        let correction = journal
            .apply(
                &node(),
                request(Action::ClearStaleAsk, Mode::Live),
                &mut Stores {
                    review: &mut f.review,
                    review_path: None,
                    reports: &mut f.reports,
                    asks: &mut f.asks,
                    inferred_ask: Some(old),
                },
                10,
            )
            .unwrap();
        drop(journal);
        let mut journal = f.journal();
        let mut restored = Asks::new();
        journal.restore_ask_suppressions(&mut restored);
        assert_eq!(restored, f.asks);
        let before = f.asks.clone();
        assert!(
            journal
                .undo(
                    &correction.id,
                    &mut Stores {
                        review: &mut f.review,
                        review_path: None,
                        reports: &mut f.reports,
                        asks: &mut f.asks,
                        inferred_ask: Some(PendingAsk {
                            question: "New?".into(),
                            at_ms: 11
                        })
                    },
                    20
                )
                .is_err()
        );
        assert_eq!(f.asks, before);
        f.undo(&mut journal, &correction.id).unwrap();
        let mut after = Asks::new();
        journal.restore_ask_suppressions(&mut after);
        assert_eq!(after, Asks::new());
    }

    #[test]
    fn journal_failure_restores_saved_report_and_review_and_memory() {
        for action in [
            Action::MarkPrReady { pr_url: URL.into() },
            Action::RaiseQuestion {
                question: "Why?".into(),
            },
        ] {
            let mut f = Fixture::new();
            f.review
                .save(&f.dir.path().join("review-queue.json"))
                .unwrap();
            f.reports.accept(report()).unwrap();
            let old_reports = f.reports.reports.clone();
            let old_review = f.review.clone();
            let mut journal = f.journal();
            // A read-only descriptor forces the append to fail after the store saves.
            journal.file = File::open(f.dir.path().join("inspector/corrections.jsonl")).unwrap();
            assert!(f.apply(&mut journal, action, Mode::Live).is_err());
            assert_eq!(f.review, old_review);
            assert_eq!(
                ReviewQueue::load(&f.dir.path().join("review-queue.json")),
                old_review
            );
            assert_eq!(f.reports.reports, old_reports);
            let disk: Vec<Report> =
                serde_json::from_slice(&fs::read(f.dir.path().join("reports.json")).unwrap())
                    .unwrap();
            assert_eq!(disk, old_reports);
            assert!(journal.history().is_empty());
        }
    }

    #[test]
    fn torn_trailing_record_is_removed_and_journal_remains_appendable() {
        for tail in [b"{unfinished".as_slice(), b"{bad}\n", b"{\xff"] {
            let mut f = Fixture::new();
            let mut journal = f.journal();
            let first = f
                .apply(
                    &mut journal,
                    Action::RaiseQuestion {
                        question: "Why?".into(),
                    },
                    Mode::DryRun,
                )
                .unwrap();
            drop(journal);
            let path = f.dir.path().join("inspector/corrections.jsonl");
            let original = fs::read(&path).unwrap();
            OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap()
                .write_all(tail)
                .unwrap();
            let mut journal = f.journal();
            assert_eq!(journal.history(), std::slice::from_ref(&first));
            assert_eq!(fs::read(&path).unwrap(), original);
            let second = f
                .apply(
                    &mut journal,
                    Action::RaiseQuestion {
                        question: "What?".into(),
                    },
                    Mode::DryRun,
                )
                .unwrap();
            drop(journal);
            let journal = f.journal();
            assert_eq!(journal.get(&first.id), Some(&first));
            assert_eq!(journal.get(&second.id), Some(&second));
            assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 2);
        }
    }

    #[test]
    fn interior_corruption_is_preserved_and_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corrections.jsonl");
        fs::write(&path, "{unfinished\n{}\n").unwrap();
        assert!(Corrections::open(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{unfinished\n{}\n");
    }

    #[test]
    fn valid_trailing_record_without_newline_is_kept_separate_from_next_append() {
        let mut f = Fixture::new();
        let mut journal = f.journal();
        let first = f
            .apply(
                &mut journal,
                Action::RaiseQuestion {
                    question: "Why?".into(),
                },
                Mode::DryRun,
            )
            .unwrap();
        drop(journal);
        let path = f.dir.path().join("inspector/corrections.jsonl");
        let mut bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.pop(), Some(b'\n'));
        fs::write(&path, bytes).unwrap();
        let mut journal = f.journal();
        assert_eq!(journal.get(&first.id), Some(&first));
        f.apply(
            &mut journal,
            Action::RaiseQuestion {
                question: "What?".into(),
            },
            Mode::DryRun,
        )
        .unwrap();
        drop(journal);
        assert_eq!(f.journal().history().len(), 2);
    }
    #[test]
    fn repeated_inferred_clear_is_a_noop_and_newer_clears_prevent_old_undo() {
        let mut f = Fixture::new();
        let mut journal = f.journal();
        let clear = |journal: &mut Corrections, f: &mut Fixture, question_at, now| {
            journal
                .apply(
                    &node(),
                    request(Action::ClearStaleAsk, Mode::Live),
                    &mut Stores {
                        review: &mut f.review,
                        review_path: None,
                        reports: &mut f.reports,
                        asks: &mut f.asks,
                        inferred_ask: Some(PendingAsk {
                            question: "Why?".into(),
                            at_ms: question_at,
                        }),
                    },
                    now,
                )
                .unwrap()
        };
        let first = clear(&mut journal, &mut f, 1, 10);
        assert!(first.applied);
        let repeat = clear(&mut journal, &mut f, 1, 20);
        assert!(!repeat.applied);
        let newer = clear(&mut journal, &mut f, 21, 30);
        assert!(newer.applied);
        assert!(f.undo(&mut journal, &first.id).is_err());
        assert_eq!(f.asks.suppressed_through("t1"), Some(30));
    }
}
