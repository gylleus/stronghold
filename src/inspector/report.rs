//! Pass summaries and notification receipts; dry runs stay quiet.

use super::session::Saved;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Effect {
    pub at_ms: i64,
    pub pass_id: String,
    pub agent: String,
    pub kind: String,
    pub applied: bool,
    pub detail: String,
}

pub fn append(path: &Path, value: &impl Serialize) -> Result<()> {
    std::fs::create_dir_all(
        path.parent()
            .ok_or_else(|| anyhow::anyhow!("Missing parent"))?,
    )?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{}", serde_json::to_string(value)?)?;
    file.sync_data()?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub pass_id: String,
    pub at_ms: i64,
    pub summary: String,
    pub applied: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Keep the hot report directory and its receipt set bounded. Archived reports remain
/// available to session authentication and are never scanned by the UI watcher.
const MAX_RECEIPTS: usize = 256;

/// Check both locations in move order, so archiving between checks cannot reopen a pass.
pub fn exists(root: &Path, pass_id: &str) -> bool {
    root.join("reports")
        .join(format!("{pass_id}.json"))
        .exists()
        || root
            .join("reports/archive")
            .join(format!("{pass_id}.json"))
            .exists()
}

pub fn path(root: &Path, pass_id: &str) -> PathBuf {
    let current = root.join("reports").join(format!("{pass_id}.json"));
    let archived = root.join("reports/archive").join(format!("{pass_id}.json"));
    if !current.exists() && archived.exists() {
        archived
    } else {
        current
    }
}

pub fn persist(root: &Path, saved: &Saved, summary: &str) -> Result<Report> {
    ensure!(
        !summary.trim().is_empty() && summary.chars().count() <= 2000,
        "Summary must contain 1..2000 characters"
    );
    let path = path(root, &saved.run_id);
    if path.exists() {
        return Ok(serde_json::from_slice(&std::fs::read(path)?)?);
    }
    let effects = std::fs::read_to_string(root.join("effects.jsonl")).unwrap_or_default();
    let applied = effects
        .lines()
        .filter_map(|l| serde_json::from_str::<Effect>(l).ok())
        .filter(|e| e.pass_id == saved.run_id && e.applied)
        .count();
    let findings_path = saved.pass_dir.join("coordinators.json");
    let findings: Vec<super::coordinators::Finding> = match std::fs::read(findings_path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(e.into()),
    };
    let mut summary = summary.to_owned();
    for finding in findings {
        summary.push('\n');
        summary.push_str(&finding.summary());
    }
    let report = Report {
        pass_id: saved.run_id.clone(),
        at_ms: crate::control::server::now_ms(),
        summary,
        applied,
        warnings: vec![],
    };
    super::session::record_fingerprints(root, saved, report.at_ms)?;
    append(&root.join("runs.jsonl"), &report)?;
    crate::lorekeeper::write_json(&path, &report)?;
    let _ = std::fs::remove_file(root.join("current.json"));
    Ok(report)
}

pub struct Watch {
    root: PathBuf,
    seen: BTreeSet<String>,
}
impl Watch {
    pub fn new(root: PathBuf) -> Self {
        let seen = std::fs::read(root.join("receipts.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { root, seen }
    }
    pub fn poll(&mut self) -> Result<Vec<Report>> {
        self.poll_with(|path| std::fs::read(path))
    }

    fn poll_with(
        &mut self,
        mut read: impl FnMut(&Path) -> std::io::Result<Vec<u8>>,
    ) -> Result<Vec<Report>> {
        let dir = match std::fs::read_dir(self.root.join("reports")) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let mut reports = vec![];
        let mut seen = self.seen.clone();
        for entry in dir {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if seen.contains(id) {
                continue;
            }
            let r: Report = match read(&path)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
            {
                Ok(report) => report,
                Err(error) => {
                    log::warn!("Inspector report {}: {error}", path.display());
                    continue;
                }
            };
            if r.pass_id != id {
                log::warn!("Inspector report id does not match {}", path.display());
                continue;
            }
            if seen.insert(r.pass_id.clone()) && (r.applied > 0 || !r.warnings.is_empty()) {
                reports.push(r);
            }
        }
        while seen.len() > MAX_RECEIPTS {
            let id = seen.first().expect("nonempty receipts").clone();
            let current = self.root.join("reports").join(format!("{id}.json"));
            if current.exists() {
                let archive = self.root.join("reports/archive");
                std::fs::create_dir_all(&archive)?;
                std::fs::rename(current, archive.join(format!("{id}.json")))?;
            }
            seen.remove(&id);
        }
        if seen != self.seen {
            crate::lorekeeper::write_json(&self.root.join("receipts.json"), &seen)?;
            self.seen = seen;
        }
        Ok(reports)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(id: &str) -> Report {
        Report {
            pass_id: id.into(),
            at_ms: 1,
            summary: "Finding".into(),
            applied: 1,
            warnings: vec![],
        }
    }

    #[test]
    fn seen_reports_are_not_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = path(dir.path(), "pass");
        crate::lorekeeper::write_json(&file, &report("pass")).unwrap();
        let mut watch = Watch::new(dir.path().into());
        assert_eq!(watch.poll().unwrap().len(), 1);
        assert!(
            watch
                .poll_with(|_| panic!("seen report opened again"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn archived_reports_still_authorize_only_the_registered_sessions_finish() {
        let dir = tempfile::tempdir().unwrap();
        let saved = Saved {
            run_id: "pass".into(),
            handle: Some("inspector".into()),
            mode: super::super::Mode::DryRun,
            pass_dir: dir.path().join("passes/pass"),
            started_ms: 1,
            candidates: vec![],
        };
        crate::lorekeeper::write_json(&dir.path().join("session.json"), &saved).unwrap();
        persist(dir.path(), &saved, "Quiet pass").unwrap();
        std::fs::create_dir_all(dir.path().join("reports/archive")).unwrap();
        std::fs::rename(
            path(dir.path(), "pass"),
            dir.path().join("reports/archive/pass.json"),
        )
        .unwrap();
        assert!(
            super::super::session::authorize_finish(dir.path(), Some("pass"), Some("inspector"))
                .is_ok()
        );
        assert!(
            super::super::session::authenticate(dir.path(), Some("pass"), Some("inspector"))
                .is_err()
        );
        assert!(
            super::super::session::authorize_finish(dir.path(), Some("pass"), Some("other"))
                .is_err()
        );
    }

    #[test]
    fn receipts_and_hot_reports_are_bounded_without_replaying_archived_reports() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..MAX_RECEIPTS + 2 {
            let id = format!("pass-{i:04}");
            crate::lorekeeper::write_json(&path(dir.path(), &id), &report(&id)).unwrap();
        }
        let mut watch = Watch::new(dir.path().into());
        assert_eq!(watch.poll().unwrap().len(), MAX_RECEIPTS + 2);
        let seen: BTreeSet<String> =
            serde_json::from_slice(&std::fs::read(dir.path().join("receipts.json")).unwrap())
                .unwrap();
        assert_eq!(seen.len(), MAX_RECEIPTS);
        assert_eq!(
            std::fs::read_dir(dir.path().join("reports/archive"))
                .unwrap()
                .count(),
            2
        );
        assert!(Watch::new(dir.path().into()).poll().unwrap().is_empty());
        let archived: Report =
            serde_json::from_slice(&std::fs::read(path(dir.path(), "pass-0000")).unwrap()).unwrap();
        assert_eq!(archived.pass_id, "pass-0000");
    }
}
