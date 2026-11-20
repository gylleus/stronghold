//! When the Lorekeeper last reviewed each entry, from LIVE reports' items.

use super::report::SavedReport;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const FILE: &str = "reviews.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub at_ms: i64,
    /// The report item's action name, whatever actions reports gain.
    pub action: String,
    /// The file's mtime when the review was recorded; a later edit makes the entry due again.
    pub mtime_ms: i64,
}

/// Ledger rel path → its newest review.
pub type Reviews = BTreeMap<String, Review>;

pub fn load(root: &Path) -> Result<Reviews> {
    match std::fs::read(root.join(FILE)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Reviews::new()),
        Err(e) => Err(e.into()),
    }
}

fn mtime_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Records a LIVE report's items. A report already recorded keeps its mtimes, so applying it
/// again cannot hide an edit made after the review.
fn record(reviews: &mut Reviews, ledger: &Path, saved: &SavedReport) {
    if saved.report.dry_run {
        return;
    }
    for item in &saved.report.items {
        // The playbook files a failed action as a keep whose reason says so; it stays due.
        if item.reason.trim_start().starts_with("failed ") {
            continue;
        }
        if reviews
            .get(&item.path)
            .is_some_and(|r| r.at_ms >= saved.at_ms)
        {
            continue;
        }
        let action = serde_json::to_value(item.action)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        reviews.insert(
            item.path.clone(),
            Review {
                at_ms: saved.at_ms,
                action,
                mtime_ms: mtime_ms(&ledger.join(&item.path)),
            },
        );
    }
}

fn update(root: &Path, change: impl FnOnce(&mut Reviews)) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("reviews.lock"))?;
    lock.lock()?;
    let mut reviews = load(root)?;
    let before = reviews.clone();
    change(&mut reviews);
    if reviews != before {
        super::write_json(&root.join(FILE), &reviews)?;
    }
    Ok(())
}

/// Records one freshly persisted report.
pub fn apply(root: &Path, ledger: &Path, saved: &SavedReport) -> Result<()> {
    update(root, |reviews| record(reviews, ledger, saved))
}

/// Records every readable LIVE report under `<root>/reports`, oldest first.
pub fn sync(root: &Path, ledger: &Path) -> Result<()> {
    let mut reports = Vec::new();
    match std::fs::read_dir(root.join("reports")) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| e == "json") {
                    match super::report::read(&path) {
                        Ok(saved) => reports.push(saved),
                        Err(e) => log::debug!("skipping {}: {e:#}", path.display()),
                    }
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    reports.sort_by_key(|r| r.at_ms);
    update(root, |reviews| {
        for saved in &reports {
            record(reviews, ledger, saved);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lorekeeper::report::{Action, Item, Report};

    fn saved(at_ms: i64, dry_run: bool, items: &[(&str, Action)]) -> SavedReport {
        let count = |want: &[Action]| items.iter().filter(|(_, a)| want.contains(a)).count() as u32;
        SavedReport {
            at_ms,
            run_id: at_ms.to_string(),
            terminal: "terminal".into(),
            snapshot: "/snapshot".into(),
            report: Report {
                checked: items.len() as u32,
                kept: count(&[Action::Keep, Action::Unverifiable]),
                updated: count(&[Action::Update]),
                superseded: count(&[Action::Supersede]),
                merged: count(&[Action::Merge]),
                deleted: count(&[Action::Delete]),
                flagged: count(&[Action::Flag]),
                dry_run,
                items: items
                    .iter()
                    .map(|(path, action)| Item {
                        path: (*path).into(),
                        action: *action,
                        reason: "checked".into(),
                        target: None,
                    })
                    .collect(),
            },
        }
    }

    #[test]
    fn live_items_are_recorded_newest_first_and_dry_runs_never() {
        let dir = tempfile::tempdir().unwrap();
        let (root, ledger) = (dir.path().join("data"), dir.path().join("ledger"));
        std::fs::create_dir_all(ledger.join("repo")).unwrap();
        std::fs::write(ledger.join("repo/a.md"), "a").unwrap();
        apply(
            &root,
            &ledger,
            &saved(10, true, &[("repo/a.md", Action::Keep)]),
        )
        .unwrap();
        assert!(load(&root).unwrap().is_empty(), "dry run");
        let first = saved(20, false, &[("repo/a.md", Action::Unverifiable)]);
        apply(&root, &ledger, &first).unwrap();
        let recorded = load(&root).unwrap()["repo/a.md"].clone();
        assert_eq!(
            (recorded.at_ms, recorded.action.as_str()),
            (20, "unverifiable")
        );
        assert!(recorded.mtime_ms > 0);
        let mut failed = saved(30, false, &[("repo/a.md", Action::Keep)]);
        failed.report.items[0].reason = "failed update: edit_note refused".into();
        apply(&root, &ledger, &failed).unwrap();
        assert_eq!(load(&root).unwrap()["repo/a.md"], recorded, "failed action");
        apply(
            &root,
            &ledger,
            &saved(15, false, &[("repo/a.md", Action::Flag)]),
        )
        .unwrap();
        assert_eq!(load(&root).unwrap()["repo/a.md"], recorded, "older report");
        std::fs::write(ledger.join("repo/a.md"), "edited later").unwrap();
        apply(&root, &ledger, &first).unwrap();
        assert_eq!(load(&root).unwrap()["repo/a.md"], recorded, "reapplied");
    }

    #[test]
    fn sync_reads_every_live_report_and_skips_broken_ones() {
        let dir = tempfile::tempdir().unwrap();
        let (root, ledger) = (dir.path().join("data"), dir.path().join("ledger"));
        let reports = root.join("reports");
        for report in [
            saved(30, false, &[("repo/b.md", Action::Update)]),
            saved(40, true, &[("repo/c.md", Action::Keep)]),
            saved(
                20,
                false,
                &[("repo/b.md", Action::Keep), ("repo/d.md", Action::Flag)],
            ),
        ] {
            crate::lorekeeper::write_json(
                &reports.join(format!("{}.json", report.run_id)),
                &report,
            )
            .unwrap();
        }
        std::fs::write(reports.join("50.json"), "broken").unwrap();
        sync(&root, &ledger).unwrap();
        let reviews = load(&root).unwrap();
        assert_eq!(
            reviews.keys().collect::<Vec<_>>(),
            ["repo/b.md", "repo/d.md"]
        );
        assert_eq!(reviews["repo/b.md"].action, "update");
        assert_eq!(reviews["repo/d.md"].mtime_ms, 0, "missing file");
    }
}
