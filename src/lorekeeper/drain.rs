//! A drain: one Ledger snapshot, then one Lorekeeper session per batch until nothing is due or
//! the cap; its state on disk survives restarts.

use super::session::{self, Paths, Saved};
use super::{Mode, Settings, index, reviews, usage};
use anyhow::{Result, ensure};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const FILE: &str = "drain.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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
    /// Every session's run id, oldest first.
    pub runs: Vec<String>,
    /// Core entries earlier sessions created; a DRY RUN's exist only as proposals.
    pub cores: Vec<String>,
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

    /// Status line: mode, sessions and entries handed out.
    pub fn progress(&self) -> String {
        let mode = match self.settings.mode {
            Mode::DryRun => "dry run",
            Mode::Live => "live",
        };
        let done = format!(
            "{} of at most {} sessions, {} handed out",
            self.sessions,
            self.settings.max_sessions,
            entries(self.handed.len())
        );
        match &self.ended {
            None => format!("Drain running ({mode}): {done}."),
            Some(ended) => format!("Last drain ({mode}) {}: {done}.", ended.reason),
        }
    }
}

fn entries(n: usize) -> String {
    format!("{n} {}", if n == 1 { "entry" } else { "entries" })
}

pub fn load(root: &Path) -> Result<Option<Drain>> {
    super::read_json(&root.join(FILE))
}

fn end(root: &Path, mut drain: Drain, reason: String) -> Result<()> {
    let at_ms = crate::control::server::now_ms();
    crate::schedule::Run {
        at_ms,
        summary: format!(
            "Lorekeeper drain {reason} after {} sessions and {}",
            drain.sessions,
            entries(drain.handed.len())
        ),
    }
    .append(&root.join("runs.jsonl"))?;
    drain.ended = Some(Ended { at_ms, reason });
    super::write_json(&root.join(FILE), &drain)
}

/// Usage, today and the rows, after reading new transcripts and LIVE reports.
fn rows(paths: &Paths, sources: &usage::Sources) -> Result<(usage::Usage, Date, Vec<index::Row>)> {
    let root = paths.root();
    let usage = usage::refresh(&root, sources)?;
    reviews::sync(&root, &paths.ledger)?;
    let (today, rows) = index::load(&root, &paths.ledger, &usage)?;
    Ok((usage, today, rows))
}

/// Due paths not yet handed out.
fn due(paths: &Paths, sources: &usage::Sources, handed: &BTreeSet<String>) -> Result<Vec<String>> {
    Ok(index::work_list(&rows(paths, sources)?.2, handed))
}

fn launch_next(paths: &Paths, mut drain: Drain, work: Vec<String>) -> Result<Option<Saved>> {
    let root = paths.root();
    drain.sessions += 1;
    drain.current = work.into_iter().take(drain.settings.batch).collect();
    drain.handed.extend(drain.current.iter().cloned());
    drain.run_id = Some(session::new_run_id()?);
    drain.runs.extend(drain.run_id.clone());
    super::write_json(&root.join(FILE), &drain)?;
    match session::launch(paths, &drain) {
        Ok(saved) => Ok(Some(saved)),
        Err(e) => {
            end(&root, drain, format!("stopped: launch failed: {e:#}"))?;
            Err(e)
        }
    }
}

/// Starts a drain; None when nothing is due.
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
        ..Drain::default()
    };
    if let Err(e) = super::archive::purge(&super::archive::root(&paths.agents), drain.started_ms) {
        log::warn!("Cannot purge the Ledger archive: {e:#}");
    }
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
    // Another process is stepping the drain, or already launched its next session.
    if guard.try_lock().is_err() || session::load(&root)?.is_some() {
        return Ok(None);
    }
    let Some(mut drain) = load(&root)?.filter(Drain::active) else {
        return Ok(None);
    };
    // Ending on any error keeps the app from retrying a broken step every tick.
    match next(paths, &mut drain) {
        Ok(Ok(work)) => launch_next(paths, drain, work),
        Ok(Err(reason)) => end(&root, drain, reason).map(|()| None),
        Err(e) => {
            end(&root, drain, format!("stopped: {e:#}"))?;
            Err(e)
        }
    }
}

/// The next batch's work list, or why the drain ends.
fn next(paths: &Paths, drain: &mut Drain) -> Result<std::result::Result<Vec<String>, String>> {
    let report = drain.run_id.as_ref().map(|run| {
        let path = paths.root().join("reports").join(format!("{run}.json"));
        (path.exists(), path)
    });
    let Some((true, report)) = report else {
        let reason = format!("stopped: session {} filed no report", drain.sessions);
        return Ok(Err(reason));
    };
    absorb(drain, &super::report::read(&report)?);
    if drain.sessions >= drain.settings.max_sessions {
        return Ok(Err("reached its session cap".into()));
    }
    let work = due(paths, &usage::Sources::new(&paths.ledger), &drain.handed)?;
    Ok(if work.is_empty() {
        Err("finished: nothing left due".into())
    } else {
        Ok(work)
    })
}

/// Marks every path a session reported as handed, so cluster members it pulled in are not
/// handed out again, and keeps the core entries it created.
fn absorb(drain: &mut Drain, saved: &super::report::SavedReport) {
    for item in &saved.report.items {
        drain.handed.insert(item.path.clone());
        if item.action.name() == "core_create" && !drain.cores.contains(&item.path) {
            drain.cores.push(item.path.clone());
        }
    }
}

/// One drain step for scripts, safe to repeat: the new session's handle, `drain ended:
/// <reason>`, or `not ready` while the current session runs.
pub fn step(paths: &Paths) -> Result<String> {
    if session::settle(paths)? {
        return Ok("not ready".into());
    }
    match resume(paths) {
        Ok(launched) => stepped(paths, launched),
        // A failed step ends the drain; scripts see that rather than a bare error.
        Err(e) => match load(&paths.root())? {
            Some(Drain {
                ended: Some(ended), ..
            }) => Ok(format!("drain ended: {}", ended.reason)),
            _ => Err(e),
        },
    }
}

fn stepped(paths: &Paths, launched: Option<Saved>) -> Result<String> {
    Ok(match (launched, load(&paths.root())?) {
        (Some(saved), _) => saved.handle.unwrap_or_else(|| "starting".into()),
        (
            None,
            Some(Drain {
                ended: Some(ended), ..
            }),
        ) => format!("drain ended: {}", ended.reason),
        (None, Some(_)) => "not ready".into(),
        (None, None) => "drain ended: no drain was started".into(),
    })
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
    let started = std::time::Instant::now();
    let (usage, today, rows) = rows(paths, &usage::Sources::new(&paths.ledger))?;
    let seconds = started.elapsed().as_secs_f32();
    let work = index::work_list(&rows, &BTreeSet::new());
    let tier = |t| rows.iter().filter(|r| r.tier == Some(t)).count();
    let batch: Vec<String> = work.iter().take(batch.max(1)).cloned().collect();
    let index = index::payload(&rows, today, &batch, None, false);
    let count = |f: fn(&index::Row) -> u32| rows.iter().filter(|r| f(r) > 0).count();
    let sum = |f: fn(&index::Row) -> u32| rows.iter().map(f).sum::<u32>();
    Ok(serde_json::json!({
        "transcripts": usage.files.len(),
        "seconds": seconds,
        "usage": {
            "entries_with_opens": count(|r| r.used.opens),
            "opens": sum(|r| r.used.opens),
            "open_sessions": sum(|r| r.used.open_sessions),
            "entries_with_top3": count(|r| r.used.top3_hits),
            "top3_hits": sum(|r| r.used.top3_hits),
            "forget_due": rows.iter().filter(|r| r.forget_due).count(),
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
            snapshot: Some("/archive/snapshot".into()),
            sessions,
            handed: handed.iter().map(|s| s.to_string()).collect(),
            run_id: Some("00000000000000000007".into()),
            ..Drain::default()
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
            "Lorekeeper drain finished: nothing left due after 2 sessions and 1 entry"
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
        let report = serde_json::json!({"at_ms": 5, "run_id": "00000000000000000007",
        "terminal": "t", "snapshot": "/s", "report": {"checked": 1, "kept": 1,
        "updated": 0, "superseded": 0, "merged": 0, "deleted": 0, "flagged": 0,
        "dry_run": true, "items": [
            {"path": "repo/b.md", "action": "keep", "reason": "pulled into a cluster", "target": null}
        ]}});
        std::fs::write(
            root.join("reports/00000000000000000007.json"),
            report.to_string(),
        )
        .unwrap();
        assert!(resume(&p).unwrap().is_none());
        let ended = load(&root).unwrap().unwrap();
        assert_eq!(ended.ended.unwrap().reason, "reached its session cap");
        assert_eq!(
            ended.handed.iter().collect::<Vec<_>>(),
            ["repo/a.md", "repo/b.md"]
        );
        assert!(resume(&p).unwrap().is_none(), "ended drains stay ended");
        let legacy = serde_json::json!({"started_ms": 1, "settings": {}, "snapshot": null,
            "sessions": 1, "handed": [], "current": [], "run_id": null, "ended": null});
        std::fs::write(root.join(FILE), legacy.to_string()).unwrap();
        assert!(load(&root).unwrap().unwrap().cores.is_empty());

        let mut broken = drain(1, &[]);
        broken.run_id = Some("00000000000000000008".into());
        super::super::write_json(&root.join(FILE), &broken).unwrap();
        std::fs::write(root.join("reports/00000000000000000008.json"), "not json").unwrap();
        assert!(resume(&p).is_err());
        let ended = load(&root).unwrap().unwrap().ended.unwrap();
        assert!(ended.reason.starts_with("stopped: "), "{}", ended.reason);
    }

    #[test]
    fn a_scripted_step_reports_the_handle_the_end_or_not_ready() {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(dir.path());
        let root = p.root();
        let step = || stepped(&p, resume(&p).unwrap()).unwrap();
        assert_eq!(step(), "drain ended: no drain was started");
        super::super::write_json(&root.join(FILE), &drain(1, &[])).unwrap();
        let guard = session::lock(&root).unwrap();
        guard.lock().unwrap();
        assert_eq!(step(), "not ready", "another process holds the lock");
        guard.unlock().unwrap();
        super::super::write_json(
            &root.join("session.json"),
            &serde_json::json!({
                "run_id": "2", "handle": null, "mode": "dry_run", "snapshot": "/s", "started_ms": 2
            }),
        )
        .unwrap();
        assert_eq!(step(), "not ready", "the next session was already launched");
        std::fs::remove_file(root.join("session.json")).unwrap();
        assert_eq!(step(), "drain ended: stopped: session 1 filed no report");
        let saved = Saved {
            run_id: "1".into(),
            handle: Some("term_lorekeeper".into()),
            mode: Mode::DryRun,
            snapshot: "/s".into(),
            started_ms: 1,
        };
        assert_eq!(stepped(&p, Some(saved)).unwrap(), "term_lorekeeper");
    }

    #[test]
    fn a_drain_with_nothing_due_takes_no_snapshot_and_refuses_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(dir.path());
        std::fs::create_dir_all(&p.ledger).unwrap();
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
