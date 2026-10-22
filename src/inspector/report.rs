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

pub fn persist(root: &Path, saved: &Saved, summary: &str) -> Result<Report> {
    ensure!(
        !summary.trim().is_empty() && summary.chars().count() <= 2000,
        "Summary must contain 1..2000 characters"
    );
    let path = root.join("reports").join(format!("{}.json", saved.run_id));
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
            let r: Report = match std::fs::read(&path)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
            {
                Ok(report) => report,
                Err(error) => {
                    log::warn!("Inspector report {}: {error}", path.display());
                    continue;
                }
            };
            if seen.insert(r.pass_id.clone()) && (r.applied > 0 || !r.warnings.is_empty()) {
                reports.push(r);
            }
        }
        if seen != self.seen {
            crate::lorekeeper::write_json(&self.root.join("receipts.json"), &seen)?;
            self.seen = seen;
        }
        Ok(reports)
    }
}
