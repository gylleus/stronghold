//! A drain: one Ledger snapshot, then Lorekeeper sessions one after another, each with a batch
//! from the work list, until nothing is due or the session cap is reached. The state lives on
//! disk, so a restart resumes it and a DRY RUN drain ends once every due path was handed out.

use super::session::{self, Paths, Saved};
use super::{Mode, Settings, index, reviews, usage};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const FILE: &str = "drain.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drain {
    pub started_ms: i64,
    pub settings: Settings,
    pub snapshot: Option<PathBuf>,
    pub sessions: usize,
    /// Every path handed to this drain's sessions; none is handed twice.
    pub handed: BTreeSet<String>,
    /// The latest session's batch and run id, saved before it launches.
    pub current: Vec<String>,
    pub run_id: Option<String>,
    pub ended: Option<Ended>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ended {
    pub at_ms: i64,
    pub reason: String,
}

impl Drain {
    pub fn active(&self) -> bool {
        self.ended.is_none()
    }

    /// One line for Settings.
    pub fn progress(&self) -> String {
        let mode = match self.settings.mode {
            Mode::DryRun => "dry run",
            Mode::Live => "live",
        };
        let done = format!(
            "{} of at most {} sessions, {} entries handed out",
            self.sessions,
            self.settings.max_sessions,
            self.handed.len()
        );
        match &self.ended {
            None => format!("Drain running ({mode}): {done}."),
            Some(ended) => format!("Last drain ({mode}) {}: {done}.", ended.reason),
        }
    }
}

pub fn load(root: &Path) -> Result<Option<Drain>> {
    match std::fs::read(root.join(FILE)) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn end(root: &Path, mut drain: Drain, reason: String) -> Result<()> {
    let at_ms = crate::control::server::now_ms();
    crate::schedule::Run {
        at_ms,
        summary: format!(
            "Lorekeeper drain {reason} after {} sessions and {} entries",
            drain.sessions,
            drain.handed.len()
        ),
    }
    .append(&root.join("runs.jsonl"))?;
    drain.ended = Some(Ended { at_ms, reason });
    super::write_json(&root.join(FILE), &drain)
}

/// Due paths not yet handed out, after reading new transcripts and LIVE reports.
fn due(paths: &Paths, sources: &usage::Sources, handed: &BTreeSet<String>) -> Result<Vec<String>> {
    let root = paths.root();
    usage::refresh(&root, sources)?;
    reviews::sync(&root, &paths.ledger)?;
    let tz = jiff::tz::TimeZone::system();
    let today = jiff::Timestamp::now().to_zoned(tz.clone()).date();
    let rows = index::load(&root, &paths.ledger, today, &tz)?;
    Ok(index::work_list(&rows, handed))
}

fn launch_next(paths: &Paths, mut drain: Drain, work: Vec<String>) -> Result<Option<Saved>> {
    let root = paths.root();
    drain.sessions += 1;
    drain.current = work.into_iter().take(drain.settings.batch).collect();
    drain.handed.extend(drain.current.iter().cloned());
    let run_id = session::new_run_id()?;
    drain.run_id = Some(run_id.clone());
    super::write_json(&root.join(FILE), &drain)?;
    let snapshot = drain.snapshot.clone().unwrap_or_default();
    match session::launch(
        paths,
        &drain.settings,
        run_id,
        &drain.current,
        drain.sessions,
        snapshot,
    ) {
        Ok(saved) => Ok(Some(saved)),
        Err(e) => {
            end(&root, drain, format!("stopped: launch failed: {e:#}"))?;
            Err(e)
        }
    }
}

/// Starts a drain for Run now, the schedule or the CLI. None when nothing is due.
pub fn start(paths: &Paths, settings: &Settings) -> Result<Option<Saved>> {
    ensure!(
        (1..=200).contains(&settings.batch),
        "Batch must be 1..200 entries"
    );
    ensure!(
        settings.max_sessions >= 1,
        "A drain needs at least one session"
    );
    session::validate(settings)?;
    let root = paths.root();
    let guard = session::lock(&root)?;
    ensure!(guard.try_lock().is_ok(), "Lorekeeper is already starting");
    ensure!(
        !load(&root)?.is_some_and(|d| d.active()),
        "A Lorekeeper drain is already running"
    );
    let mut drain = Drain {
        started_ms: crate::control::server::now_ms(),
        settings: settings.clone(),
        snapshot: None,
        sessions: 0,
        handed: BTreeSet::new(),
        current: Vec::new(),
        run_id: None,
        ended: None,
    };
    let work = due(paths, &usage::Sources::new(&paths.ledger), &drain.handed)?;
    if work.is_empty() {
        end(&root, drain, "found nothing due".into())?;
        return Ok(None);
    }
    drain.snapshot = Some(super::snapshot::create(
        &paths.ledger,
        &paths.agents.join("archive/ledger"),
        &jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S").to_string(),
    )?);
    launch_next(paths, drain, work)
}

/// Starts the next session of the active drain, whose last session has finished. None when the
/// drain ends instead.
pub fn resume(paths: &Paths) -> Result<Option<Saved>> {
    let root = paths.root();
    let guard = session::lock(&root)?;
    ensure!(guard.try_lock().is_ok(), "Lorekeeper is already starting");
    let Some(drain) = load(&root)?.filter(Drain::active) else {
        return Ok(None);
    };
    let reported = drain
        .run_id
        .as_ref()
        .is_some_and(|run| root.join("reports").join(format!("{run}.json")).exists());
    if !reported {
        let reason = format!("stopped: session {} filed no report", drain.sessions);
        end(&root, drain, reason)?;
        return Ok(None);
    }
    if drain.sessions >= drain.settings.max_sessions {
        end(&root, drain, "reached its session cap".into())?;
        return Ok(None);
    }
    let work = due(paths, &usage::Sources::new(&paths.ledger), &drain.handed)?;
    if work.is_empty() {
        end(&root, drain, "finished: nothing left due".into())?;
        return Ok(None);
    }
    launch_next(paths, drain, work)
}

/// Lets the running session finish but starts no further one.
pub fn stop(root: &Path) -> Result<()> {
    let guard = session::lock(root)?;
    ensure!(
        guard.try_lock().is_ok(),
        "Lorekeeper is starting a session; stop again in a moment"
    );
    if let Some(drain) = load(root)?.filter(Drain::active) {
        end(root, drain, "stopped by you".into())?;
    }
    Ok(())
}

/// What a drain would hand out now, without launching or snapshotting anything.
pub fn plan(paths: &Paths, batch: usize) -> Result<serde_json::Value> {
    let root = paths.root();
    let started = std::time::Instant::now();
    let usage = usage::refresh(&root, &usage::Sources::new(&paths.ledger))?;
    let scan_s = started.elapsed().as_secs_f32();
    reviews::sync(&root, &paths.ledger)?;
    let tz = jiff::tz::TimeZone::system();
    let today = jiff::Timestamp::now().to_zoned(tz.clone()).date();
    let rows = index::load(&root, &paths.ledger, today, &tz)?;
    let work = index::work_list(&rows, &BTreeSet::new());
    let tier = |t| rows.iter().filter(|r| r.tier == Some(t)).count();
    let batch: Vec<String> = work.iter().take(batch.max(1)).cloned().collect();
    let index = index::payload(&rows, today, &batch, None, false);
    let entries = index::entries(&paths.ledger);
    let resolver = index::Resolver::new(&entries, &usage.ids);
    let unresolved: BTreeSet<&String> = usage
        .files
        .values()
        .filter(|t| !t.lorekeeper)
        .flat_map(|t| t.uses.keys())
        .filter(|ident| resolver.resolve(ident).is_none())
        .collect();
    let count = |f: fn(&index::Row) -> u32| rows.iter().filter(|r| f(r) > 0).count();
    let sum = |f: fn(&index::Row) -> u32| rows.iter().map(f).sum::<u32>();
    Ok(serde_json::json!({
        "transcripts": usage.files.len(),
        "scan_seconds": scan_s,
        "usage": {
            "entries_with_opens": count(|r| r.used.opens),
            "opens": sum(|r| r.used.opens),
            "open_sessions": sum(|r| r.used.open_sessions),
            "entries_with_top3": count(|r| r.used.top3_hits),
            "top3_hits": sum(|r| r.used.top3_hits),
            "forget_due": rows.iter().filter(|r| r.forget_due).count(),
            "unresolved_identifiers": unresolved.len(),
            "unresolved_sample": unresolved.iter().take(40).collect::<Vec<_>>(),
        },
        "entries": rows.len(),
        "due": work.len(),
        "batches": work.len().div_ceil(batch.len().max(1)),
        "forget_due_first": tier(1),
        "never_reviewed": tier(2),
        "verify_due": tier(3),
        "first_batch": batch,
        "index_bytes": index.to_string().len(),
        "index": index,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(sessions: usize, handed: &[&str]) -> Drain {
        Drain {
            started_ms: 1,
            settings: Settings::default(),
            snapshot: Some("/archive/snapshot".into()),
            sessions,
            handed: handed.iter().map(|s| s.to_string()).collect(),
            current: Vec::new(),
            run_id: Some("00000000000000000007".into()),
            ended: None,
        }
    }

    #[test]
    fn ending_keeps_the_record_and_logs_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let d = drain(2, &["repo/a.md"]);
        assert!(
            d.progress()
                .starts_with("Drain running (dry run): 2 of at most 20 sessions")
        );
        end(root, d, "finished: nothing left due".into()).unwrap();
        let saved = load(root).unwrap().unwrap();
        assert!(!saved.active());
        assert!(saved.progress().contains("finished: nothing left due"));
        assert_eq!(
            crate::schedule::Run::load_last(&root.join("runs.jsonl"))
                .unwrap()
                .summary,
            "Lorekeeper drain finished: nothing left due after 2 sessions and 1 entries"
        );
        stop(root).unwrap();
        assert_eq!(
            load(root).unwrap().unwrap().ended,
            saved.ended,
            "already ended"
        );
    }

    fn paths(dir: &Path) -> Paths {
        Paths {
            data: dir.join("data"),
            agents: dir.join("agents"),
            ledger: dir.join("ledger"),
            endpoint: "http://127.0.0.1:1/mcp".into(),
            home: dir.join("home"),
        }
    }

    #[test]
    fn a_session_without_a_report_or_at_the_cap_ends_the_drain_without_launching() {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(dir.path());
        let root = p.root();
        super::super::write_json(&root.join(FILE), &drain(1, &["repo/a.md"])).unwrap();
        assert!(resume(&p).unwrap().is_none());
        let ended = load(&root).unwrap().unwrap().ended.unwrap();
        assert_eq!(ended.reason, "stopped: session 1 filed no report");

        let mut capped = drain(20, &["repo/a.md"]);
        capped.settings.max_sessions = 20;
        super::super::write_json(&root.join(FILE), &capped).unwrap();
        std::fs::create_dir_all(root.join("reports")).unwrap();
        std::fs::write(root.join("reports/00000000000000000007.json"), "{}").unwrap();
        assert!(resume(&p).unwrap().is_none());
        assert_eq!(
            load(&root).unwrap().unwrap().ended.unwrap().reason,
            "reached its session cap"
        );
        assert!(resume(&p).unwrap().is_none(), "ended drains stay ended");
    }

    #[test]
    fn a_drain_with_nothing_due_takes_no_snapshot_and_refuses_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(dir.path());
        std::fs::create_dir_all(&p.ledger).unwrap();
        // An empty Ledger and transcript roots that do not exist: nothing to read, nothing due.
        let sources = usage::Sources {
            claude: dir.path().join("claude"),
            codex: dir.path().join("codex"),
            ledger: p.ledger.clone(),
        };
        assert!(due(&p, &sources, &BTreeSet::new()).unwrap().is_empty());
        let root = p.root();
        super::super::write_json(&root.join(FILE), &drain(1, &[])).unwrap();
        let error = start(&p, &Settings::default()).unwrap_err();
        assert!(error.to_string().contains("already running"), "{error}");
        assert!(!p.agents.join("archive").exists());
    }
}
