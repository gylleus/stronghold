//! Validated reports and durable notification receipts.

use super::archive::Category;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

const MAX_ENTRIES: usize = 400;
const MAX_DRAFT_CHARS: usize = 12_000;
/// Fits 400 full-length reasons; also the read cap, so `persist` refuses anything larger.
const MAX_BYTES: usize = 8_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Keep,
    Update,
    Supersede,
    Merge,
    Delete,
    Flag,
    Unverifiable,
    Fold,
    Archive,
    CoreCreate,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Update => "update",
            Self::Supersede => "supersede",
            Self::Merge => "merge",
            Self::Delete => "delete",
            Self::Flag => "flag",
            Self::Unverifiable => "unverifiable",
            Self::Fold => "fold",
            Self::Archive => "archive",
            Self::CoreCreate => "core_create",
        }
    }

    /// Its index in [`Report::counts_by_action`].
    fn slot(self) -> usize {
        match self {
            Self::Keep | Self::Unverifiable => 0,
            Self::Update => 1,
            Self::Supersede => 2,
            Self::Merge => 3,
            Self::Delete => 4,
            Self::Flag => 5,
            Self::Fold => 6,
            Self::Archive => 7,
            Self::CoreCreate => 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub path: String,
    pub action: Action,
    pub reason: String,
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    /// The entry's full proposed markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
}

impl Item {
    pub fn new(path: &str, action: Action, reason: &str) -> Self {
        Self {
            path: path.into(),
            action,
            reason: reason.into(),
            target: None,
            category: None,
            draft: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub checked: u32,
    pub kept: u32,
    pub updated: u32,
    pub superseded: u32,
    pub merged: u32,
    pub deleted: u32,
    pub flagged: u32,
    #[serde(default)]
    pub folded: u32,
    #[serde(default)]
    pub archived: u32,
    #[serde(default)]
    pub cores_created: u32,
    pub dry_run: bool,
    pub items: Vec<Item>,
}

pub(crate) fn relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.contains('\0')
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

pub fn core_entry(ledger: &Path, path: &str) -> bool {
    crate::ledger::search::note_path(ledger, Path::new(path))
        .and_then(|file| Ok(std::fs::read_to_string(file)?))
        .is_ok_and(|text| crate::ledger::frontmatter(&text, "type").as_deref() == Some("core"))
}

impl Report {
    fn counts_by_action(&self) -> [u32; 9] {
        [
            self.kept,
            self.updated,
            self.superseded,
            self.merged,
            self.deleted,
            self.flagged,
            self.folded,
            self.archived,
            self.cores_created,
        ]
    }

    /// Rules every stored report meets, including ones that omit keep items. Returns the item
    /// count per slot.
    fn check(&self) -> Result<[u32; 9]> {
        ensure!(
            self.items.len() <= MAX_ENTRIES && self.checked as usize <= MAX_ENTRIES,
            "Report exceeds {MAX_ENTRIES} entries"
        );
        let counts = self.counts_by_action();
        // core_create items are outputs, not checked entries.
        ensure!(
            counts[..Action::CoreCreate.slot()]
                .iter()
                .map(|n| u64::from(*n))
                .sum::<u64>()
                == u64::from(self.checked),
            "Counts must sum to checked"
        );
        let mut actual = [0_u32; 9];
        let mut paths = BTreeSet::new();
        for item in &self.items {
            ensure!(
                relative_path(&item.path) && paths.insert(&item.path),
                "Invalid or repeated item path"
            );
            ensure!(
                !item.reason.trim().is_empty() && item.reason.chars().count() <= 4000,
                "Reason must contain 1..4000 characters"
            );
            ensure!(
                item.target.as_ref().is_none_or(|p| relative_path(p)),
                "Invalid target path"
            );
            actual[item.action.slot()] += 1;
        }
        ensure!(
            actual[0] <= counts[0] && actual[1..] == counts[1..],
            "Item actions do not match counts (unverifiable is kept)"
        );
        Ok(actual)
    }

    /// Rules for a newly filed report, on top of [`Self::check`].
    pub fn validate(&self, is_core: impl Fn(&str) -> bool) -> Result<()> {
        let actual = self.check()?;
        ensure!(
            actual[0] == self.kept,
            "File one item for every checked entry, keeps included"
        );
        for item in &self.items {
            ensure!(
                (item.action == Action::Archive) == item.category.is_some(),
                "Archive items need a category; other actions take none"
            );
            ensure!(
                item.category != Some(Category::Folded),
                "Report a folded entry with action fold, not archive"
            );
            ensure!(
                item.action != Action::Fold || item.target.is_some(),
                "Fold items need the core entry as target"
            );
            if let Some(draft) = &item.draft {
                ensure!(
                    matches!(item.action, Action::CoreCreate | Action::Update),
                    "Only core_create and update items carry a draft"
                );
                ensure!(
                    !draft.trim().is_empty() && draft.chars().count() <= MAX_DRAFT_CHARS,
                    "Draft must contain 1..{MAX_DRAFT_CHARS} characters"
                );
            }
            if self.dry_run && item.draft.is_none() {
                ensure!(
                    item.action != Action::CoreCreate
                        && !(item.action == Action::Update && is_core(&item.path)),
                    "Dry-run core_create items and updates of core entries need the full draft"
                );
            }
        }
        Ok(())
    }

    /// Every count summed over `reports`, without items.
    pub fn total<'a>(reports: impl IntoIterator<Item = &'a Report>) -> Self {
        reports.into_iter().fold(Self::default(), |t, r| Self {
            checked: t.checked + r.checked,
            kept: t.kept + r.kept,
            updated: t.updated + r.updated,
            superseded: t.superseded + r.superseded,
            merged: t.merged + r.merged,
            deleted: t.deleted + r.deleted,
            flagged: t.flagged + r.flagged,
            folded: t.folded + r.folded,
            archived: t.archived + r.archived,
            cores_created: t.cores_created + r.cores_created,
            dry_run: r.dry_run,
            items: Vec::new(),
        })
    }

    pub fn counts(&self) -> String {
        format!(
            "{} checked · {} kept · {} updated · {} superseded · {} merged · {} deleted · {} flagged · {} folded into {} new core · {} archived",
            self.checked,
            self.kept,
            self.updated,
            self.superseded,
            self.merged,
            self.deleted,
            self.flagged,
            self.folded,
            self.cores_created,
            self.archived
        )
    }
}

/// The saved report format. A file without one is 1, or 2 when it has the v2 counts.
pub const VERSION: u32 = 2;
/// The first format whose Lorekeeper could fold and archive; earlier reviews hold nothing back.
pub const FIRST_REVIEWED: u32 = 2;

fn first_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedReport {
    #[serde(default = "first_version")]
    pub version: u32,
    pub at_ms: i64,
    pub run_id: String,
    pub terminal: String,
    pub snapshot: PathBuf,
    pub report: Report,
}

pub fn read(path: &Path) -> Result<SavedReport> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_BYTES, "Report is too large");
    let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
    if value.get("version").is_none() && value["report"].get("archived").is_some() {
        value["version"] = FIRST_REVIEWED.into();
    }
    let saved: SavedReport = serde_json::from_value(value)?;
    saved.report.check()?;
    Ok(saved)
}

pub fn persist(
    dir: &Path,
    session: &super::session::Saved,
    terminal: &str,
    report: Report,
) -> Result<SavedReport> {
    // A dry run leaves the Ledger as the run's snapshot holds it.
    report.validate(|path| core_entry(&session.snapshot, path))?;
    ensure!(
        report.dry_run == (session.mode == super::Mode::DryRun),
        "Report mode does not match this run"
    );
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".lock"))?;
    lock.lock()?;
    let path = dir.join(format!("{}.json", session.run_id));
    if path.exists() {
        let old = read(&path)?;
        ensure!(
            old.report == report && old.terminal == terminal,
            "This run already filed a different report"
        );
        return Ok(old);
    }
    let saved = SavedReport {
        version: VERSION,
        at_ms: crate::control::server::now_ms(),
        run_id: session.run_id.clone(),
        terminal: terminal.into(),
        snapshot: session.snapshot.clone(),
        report,
    };
    ensure!(
        serde_json::to_vec_pretty(&saved)?.len() <= MAX_BYTES,
        "Report is too large to store; shorten reasons or drafts"
    );
    super::write_json(&path, &saved)?;
    Ok(saved)
}

pub struct Watch {
    root: PathBuf,
    acknowledged: BTreeSet<String>,
    pub latest: Option<SavedReport>,
    pub error: Option<String>,
}

impl Watch {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            acknowledged: BTreeSet::new(),
            error: None,
            latest: None,
        }
    }

    pub fn poll(&mut self) -> Vec<SavedReport> {
        let previous_error = self.error.take();
        let reports = self.scan();
        if self.error != previous_error
            && let Some(error) = &self.error
        {
            log::warn!("Lorekeeper report watch: {error}");
        }
        reports
    }

    fn scan(&mut self) -> Vec<SavedReport> {
        let mut errors = Vec::new();
        let persisted = match std::fs::read(self.root.join("report-receipts.json")) {
            Ok(bytes) => {
                serde_json::from_slice::<BTreeSet<String>>(&bytes).map_err(anyhow::Error::from)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
            Err(e) => Err(e.into()),
        }
        .unwrap_or_else(|e| {
            errors.push(format!("Cannot read notification receipts: {e}"));
            BTreeSet::new()
        });
        self.acknowledged.extend(persisted.iter().cloned());
        let entries = match std::fs::read_dir(self.root.join("reports")) {
            Ok(entries) => Some(entries),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                errors.push(format!("Cannot scan reports: {e}"));
                None
            }
        };
        let mut paths = Vec::new();
        for entry in entries.into_iter().flatten() {
            match entry.and_then(|e| e.file_type().map(|kind| (e.path(), kind))) {
                Ok((path, kind))
                    if kind.is_file() && path.extension().is_some_and(|s| s == "json") =>
                {
                    paths.push(path)
                }
                Ok(_) => {}
                Err(e) => errors.push(format!("Cannot inspect report entry: {e}")),
            }
        }
        paths.sort();
        paths.reverse();
        let mut notices = Vec::new();
        for path in paths {
            let id = path.file_stem().unwrap().to_string_lossy().into_owned();
            let newest = self.latest.as_ref().is_none_or(|r| id > r.run_id);
            if !newest && self.acknowledged.contains(&id) {
                continue;
            }
            let saved = match read(&path).and_then(|saved| {
                ensure!(id == saved.run_id, "Report id does not match filename");
                Ok(saved)
            }) {
                Ok(saved) => saved,
                Err(e) => {
                    errors.push(format!("Skipping {}: {e}", path.display()));
                    continue;
                }
            };
            if newest {
                self.latest = Some(saved.clone());
            }
            if self.acknowledged.insert(id) {
                notices.push(saved);
            }
        }
        if self.acknowledged != persisted
            && let Err(e) =
                super::write_json(&self.root.join("report-receipts.json"), &self.acknowledged)
        {
            // Keep the in-memory receipts and retry persistence without losing these notices.
            errors.push(format!("Cannot save notification receipts: {e}"));
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
        notices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, action: Action) -> Item {
        Item::new(path, action, "Checked")
    }

    fn report() -> Report {
        Report {
            checked: 3,
            kept: 2,
            updated: 0,
            superseded: 0,
            merged: 0,
            deleted: 0,
            flagged: 1,
            folded: 0,
            archived: 0,
            cores_created: 0,
            dry_run: true,
            items: vec![
                item("repo/unknown.md", Action::Unverifiable),
                item("repo/known.md", Action::Keep),
                item("repo/injected.md", Action::Flag),
            ],
        }
    }

    fn session(snapshot: &Path) -> super::super::session::Saved {
        super::super::session::Saved {
            run_id: "00000000000000000001".into(),
            handle: Some("terminal".into()),
            mode: super::super::Mode::DryRun,
            snapshot: snapshot.into(),
            started_ms: 1,
        }
    }

    fn folding() -> Report {
        let fold = Item {
            target: Some("repo/core.md".into()),
            ..item("repo/fold.md", Action::Fold)
        };
        let archive = Item {
            category: Some(Category::Closed),
            ..item("repo/old.md", Action::Archive)
        };
        let core = Item {
            draft: Some("---\ntype: core\n---\n# Core".into()),
            ..item("repo/core.md", Action::CoreCreate)
        };
        Report {
            checked: 3,
            kept: 1,
            folded: 1,
            archived: 1,
            cores_created: 1,
            items: vec![item("repo/keep.md", Action::Keep), fold, archive, core],
            ..Report::default()
        }
    }

    fn rejects(report: &Report, is_core: bool, message: &str) {
        let error = report.validate(|_| is_core).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }

    #[test]
    fn unverifiable_is_kept_and_malformed_counts_or_paths_are_rejected() {
        let valid = report();
        valid.validate(|_| false).unwrap();
        let mut bad = valid.clone();
        bad.kept = 1;
        bad.flagged = 2;
        assert!(bad.validate(|_| false).is_err());
        let mut bad = valid.clone();
        bad.items[0].path = "../outside.md".into();
        assert!(bad.validate(|_| false).is_err());
        let mut bad = valid.clone();
        bad.items[0].reason = "x".repeat(4001);
        assert!(bad.validate(|_| false).is_err());
        let mut bad = valid;
        bad.kept = u32::MAX;
        assert!(bad.validate(|_| false).is_err());
        assert!(serde_json::from_value::<Report>(serde_json::json!({"checked":-1})).is_err());
    }

    #[test]
    fn fold_and_archive_count_as_checked_and_core_create_as_output() {
        let valid = folding();
        valid.validate(|_| false).unwrap();
        assert!(
            valid
                .counts()
                .ends_with("1 folded into 1 new core · 1 archived")
        );
        let mut bad = valid.clone();
        bad.checked = 4;
        rejects(&bad, false, "sum to checked");
        for count in [
            |r: &mut Report| r.folded = 2,
            |r: &mut Report| r.archived = 0,
            |r: &mut Report| r.cores_created = 2,
        ] {
            let mut bad = valid.clone();
            count(&mut bad);
            bad.checked = bad.kept + bad.folded + bad.archived;
            rejects(&bad, false, "do not match counts");
        }
    }

    #[test]
    fn total_sums_every_count_and_drops_items() {
        let (one, two) = (report(), folding());
        let total = Report::total([&one, &two]);
        assert_eq!(
            total.counts(),
            "6 checked · 3 kept · 0 updated · 0 superseded · 0 merged · 0 deleted · 1 flagged · 1 folded into 1 new core · 1 archived"
        );
        assert!(total.items.is_empty());
        assert_eq!(Report::total([]), Report::default());
    }

    #[test]
    fn every_checked_entry_needs_an_item_but_stored_reports_without_keeps_still_load() {
        let mut bad = report();
        bad.items.retain(|i| i.action != Action::Keep);
        rejects(&bad, false, "every checked entry");
        let dir = tempfile::tempdir().unwrap();
        let old = serde_json::json!({
            "at_ms": 1, "run_id": "1", "terminal": "t", "snapshot": "/s",
            "report": {"checked": 2, "kept": 2, "updated": 0, "superseded": 0, "merged": 0,
                "deleted": 0, "flagged": 0, "dry_run": false, "items": [{"path": "repo/a.md",
                "action": "unverifiable", "reason": "No evidence", "target": null}]}
        });
        let path = dir.path().join("1.json");
        std::fs::write(&path, old.to_string()).unwrap();
        let loaded = read(&path).unwrap().report;
        assert_eq!(
            (loaded.folded, loaded.archived, loaded.cores_created),
            (0, 0, 0)
        );
        assert!(
            loaded.validate(|_| false).is_err(),
            "new filings list keeps"
        );
    }

    #[test]
    fn items_and_counts_go_up_to_400() {
        let mut full = report();
        full.items = (0..400)
            .map(|n| item(&format!("repo/{n}.md"), Action::Keep))
            .collect();
        (full.checked, full.kept, full.flagged) = (400, 400, 0);
        full.validate(|_| false).unwrap();
        full.items.push(item("repo/400.md", Action::Keep));
        (full.checked, full.kept) = (401, 401);
        rejects(&full, false, "exceeds 400");
    }

    #[test]
    fn archive_needs_a_non_folded_category_and_fold_a_target() {
        let valid = folding();
        let mut bad = valid.clone();
        bad.items[2].category = None;
        rejects(&bad, false, "need a category");
        let mut bad = valid.clone();
        bad.items[2].category = Some(Category::Folded);
        rejects(&bad, false, "action fold");
        let mut bad = valid.clone();
        bad.items[0].category = Some(Category::Unused);
        rejects(&bad, false, "other actions take none");
        let mut bad = valid;
        bad.items[1].target = None;
        rejects(&bad, false, "core entry as target");
    }

    #[test]
    fn dry_run_core_creates_and_core_updates_carry_a_draft_of_at_most_12000_chars() {
        let mut dry = folding();
        dry.dry_run = true;
        dry.validate(|_| false).unwrap();
        let mut bad = dry.clone();
        bad.items[3].draft = None;
        rejects(&bad, false, "need the full draft");
        let mut live = bad.clone();
        live.dry_run = false;
        live.validate(|_| false).unwrap();
        let mut update = dry.clone();
        update.items[0].action = Action::Update;
        (update.kept, update.updated) = (0, 1);
        update.validate(|_| false).unwrap();
        rejects(&update, true, "need the full draft");
        update.items[0].draft = Some("# Core v2".into());
        update.validate(|_| true).unwrap();
        let mut bad = dry.clone();
        bad.items[3].draft = Some("x".repeat(12_001));
        rejects(&bad, false, "1..12000 characters");
        bad.items[3].draft = Some(" ".into());
        rejects(&bad, false, "1..12000 characters");
        let mut bad = dry;
        bad.items[0].draft = Some("# Keep".into());
        rejects(&bad, false, "Only core_create and update");
    }

    #[test]
    fn persist_reads_core_type_from_the_snapshot_and_refuses_an_unloadable_size() {
        let dir = tempfile::tempdir().unwrap();
        let snapshot = dir.path().join("snapshot");
        std::fs::create_dir_all(snapshot.join("repo")).unwrap();
        std::fs::write(snapshot.join("repo/keep.md"), "---\ntype: core\n---\n").unwrap();
        let mut update = folding();
        update.dry_run = true;
        update.items[0].action = Action::Update;
        (update.kept, update.updated) = (0, 1);
        let reports = dir.path().join("reports");
        let saved = session(&snapshot);
        let error = persist(&reports, &saved, "terminal", update.clone()).unwrap_err();
        assert!(error.to_string().contains("full draft"), "{error}");
        update.items[0].draft = Some("# Core".into());
        persist(&reports, &saved, "terminal", update).unwrap();
        let mut huge = Report {
            cores_created: 300,
            dry_run: true,
            ..Report::default()
        };
        huge.items = (0..300)
            .map(|n| Item {
                draft: Some("€".repeat(MAX_DRAFT_CHARS)),
                reason: "€".repeat(4000),
                ..item(&format!("repo/{n}.md"), Action::CoreCreate)
            })
            .collect();
        huge.validate(|_| false).unwrap();
        let later = super::super::session::Saved {
            run_id: "00000000000000000002".into(),
            ..saved
        };
        let error = persist(&reports, &later, "terminal", huge).unwrap_err();
        assert!(error.to_string().contains("too large"), "{error}");
        assert!(!reports.join("00000000000000000002.json").exists());
    }

    #[test]
    fn bad_report_does_not_block_other_or_later_notifications() {
        for bad in ["not json", "wrong id", "invalid counts"] {
            let dir = tempfile::tempdir().unwrap();
            let reports = dir.path().join("reports");
            let mut saved = session(&dir.path().join("snapshot"));
            let first = persist(&reports, &saved, "terminal", report()).unwrap();
            let bad_path = reports.join("00000000000000000002.json");
            if bad == "not json" {
                std::fs::write(&bad_path, bad).unwrap();
            } else {
                let mut invalid = first;
                if bad == "invalid counts" {
                    invalid.run_id = "00000000000000000002".into();
                    invalid.report.checked = 200;
                }
                super::super::write_json(&bad_path, &invalid).unwrap();
            }
            saved.run_id = "00000000000000000003".into();
            persist(&reports, &saved, "terminal", report()).unwrap();
            let mut watch = Watch::new(dir.path().into());
            assert_eq!(watch.poll().len(), 2, "{bad}");
            assert!(
                watch
                    .error
                    .as_ref()
                    .unwrap()
                    .contains("00000000000000000002.json")
            );
            saved.run_id = "00000000000000000004".into();
            persist(&reports, &saved, "terminal", report()).unwrap();
            let later = watch.poll();
            assert_eq!(later.len(), 1, "{bad}");
            assert_eq!(later[0].run_id, saved.run_id);
            assert!(watch.poll().is_empty());
            std::fs::remove_file(bad_path).unwrap();
            assert!(watch.poll().is_empty());
            assert!(watch.error.is_none());
            assert!(Watch::new(dir.path().into()).poll().is_empty());
        }
    }

    #[test]
    fn corrupt_receipts_recover_from_in_memory_history() {
        let dir = tempfile::tempdir().unwrap();
        let saved = session(&dir.path().join("snapshot"));
        persist(&dir.path().join("reports"), &saved, "terminal", report()).unwrap();
        let mut watch = Watch::new(dir.path().into());
        assert_eq!(watch.poll().len(), 1);
        std::fs::write(dir.path().join("report-receipts.json"), "not json").unwrap();
        let mut later = saved.clone();
        later.run_id = "00000000000000000002".into();
        persist(&dir.path().join("reports"), &later, "terminal", report()).unwrap();
        let notices = watch.poll();
        assert!(watch.error.is_some());
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].run_id, later.run_id);
        assert!(watch.poll().is_empty());
        assert!(watch.error.is_none());
        assert!(Watch::new(dir.path().into()).poll().is_empty());
    }

    #[test]
    fn corrupt_receipts_at_startup_do_not_block_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let saved = session(&dir.path().join("snapshot"));
        persist(&dir.path().join("reports"), &saved, "terminal", report()).unwrap();
        std::fs::write(dir.path().join("report-receipts.json"), "not json").unwrap();
        let mut watch = Watch::new(dir.path().into());
        assert_eq!(watch.poll().len(), 1);
        assert!(watch.error.is_some());
        assert!(watch.poll().is_empty());
        assert!(watch.error.is_none());
        assert!(Watch::new(dir.path().into()).poll().is_empty());
    }

    #[test]
    fn scan_and_receipt_write_failures_retry_without_losing_reports() {
        for write_failure in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let reports = dir.path().join("reports");
            let saved = session(&dir.path().join("snapshot"));
            if write_failure {
                persist(&reports, &saved, "terminal", report()).unwrap();
                std::fs::create_dir(dir.path().join("report-receipts.tmp")).unwrap();
            } else {
                std::fs::write(&reports, "not a directory").unwrap();
            }
            let mut watch = Watch::new(dir.path().into());
            assert_eq!(watch.poll().len(), usize::from(write_failure));
            assert!(watch.error.is_some());
            if write_failure {
                std::fs::remove_dir(dir.path().join("report-receipts.tmp")).unwrap();
            } else {
                std::fs::remove_file(&reports).unwrap();
                persist(&reports, &saved, "terminal", report()).unwrap();
            }
            assert_eq!(watch.poll().len(), usize::from(!write_failure));
            assert!(watch.error.is_none());
            assert!(watch.poll().is_empty());
            assert!(Watch::new(dir.path().into()).poll().is_empty());
        }
    }

    #[test]
    fn app_down_report_is_idempotent_and_notification_receipt_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let saved = session(&dir.path().join("snapshot"));
        let reports = dir.path().join("reports");
        let first = persist(&reports, &saved, "terminal", report()).unwrap();
        assert_eq!(
            read(&reports.join(format!("{}.json", saved.run_id)))
                .unwrap()
                .version,
            VERSION
        );
        assert_eq!(
            persist(&reports, &saved, "terminal", report())
                .unwrap()
                .at_ms,
            first.at_ms
        );
        let mut changed = report();
        changed.items[0].reason = "Different".into();
        assert!(persist(&reports, &saved, "terminal", changed).is_err());
        let mut live = report();
        live.dry_run = false;
        assert!(persist(&reports, &saved, "terminal", live).is_err());
        let mut watch = Watch::new(dir.path().into());
        assert_eq!(watch.poll().len(), 1);
        assert_eq!(watch.latest.as_ref().unwrap().snapshot, saved.snapshot);
        let mut restarted = Watch::new(dir.path().into());
        assert!(restarted.poll().is_empty());
        assert!(restarted.latest.is_some());
    }
}
