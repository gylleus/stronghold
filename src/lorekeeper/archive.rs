//! Forgotten Ledger entries: moved outside the Ledger, listed in a manifest, purged after 90 days.

use super::report::relative_path;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

pub const MAX_ITEMS: usize = 100;
const RETENTION_MS: i64 = 90 * 86_400_000;
const RESTORED: &str = "restored";
const USAGE: &str = "usage: stronghold ledger restore <path inside the Ledger>";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Unused,
    Closed,
    Transient,
    Superseded,
    TooNarrow,
    Folded,
}

impl Category {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unused => "unused",
            Self::Closed => "closed",
            Self::Transient => "transient",
            Self::Superseded => "superseded",
            Self::TooNarrow => "too_narrow",
            Self::Folded => "folded",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub path: String,
    pub category: Category,
    pub reason: String,
    pub folded_into: Option<String>,
}

/// One `manifest.jsonl` line. A restore appends a line with category `restored` and no run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub at_ms: i64,
    pub run_id: Option<String>,
    pub path: String,
    pub title: String,
    pub category: String,
    pub reason: String,
    pub folded_into: Option<String>,
    /// Relative to the archive root.
    pub archived_to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn root(agents: &Path) -> PathBuf {
    agents.join("archive/ledger-forgotten")
}

pub fn manifest(root: &Path) -> PathBuf {
    root.join("manifest.jsonl")
}

fn entry_path(path: &str) -> bool {
    relative_path(path) && Path::new(path).extension().is_some_and(|e| e == "md")
}

fn roots(ledger: &Path, root: &Path) -> Result<(PathBuf, PathBuf)> {
    let ledger = ledger
        .canonicalize()
        .context("Ledger folder is unavailable")?;
    std::fs::create_dir_all(root)?;
    let root = root.canonicalize()?;
    ensure!(
        !root.starts_with(&ledger) && !ledger.starts_with(&root),
        "Archive overlaps the Ledger"
    );
    Ok((ledger, root))
}

/// Serialises archive, purge and restore across processes.
fn lock(root: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".lock"))?;
    file.lock()?;
    Ok(file)
}

fn append(root: &Path, line: &Line) -> Result<()> {
    crate::inspector::report::append(&manifest(root), line)
}

/// Manifest lines still describing their file: the last line per `archived_to`, minus restores
/// and paths that leave the root. Unreadable lines are skipped, which keeps their files.
fn current(root: &Path) -> Result<Vec<Line>> {
    let text = match std::fs::read_to_string(manifest(root)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut latest = BTreeMap::new();
    for (index, line) in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Line>(l).ok())
        .enumerate()
    {
        latest.insert(line.archived_to.clone(), (index, line));
    }
    let mut lines: Vec<_> = latest
        .into_values()
        .filter(|(_, l)| l.category != RESTORED && relative_path(&l.archived_to))
        .collect();
    lines.sort_by_key(|(index, _)| *index);
    Ok(lines.into_iter().map(|(_, l)| l).collect())
}

/// Moves each item to `<root>/<YYYY-MM>/<path>` and records it; one result per item.
pub fn archive(
    ledger: &Path,
    root: &Path,
    run_id: &str,
    items: Vec<Item>,
    now_ms: i64,
) -> Result<Vec<Outcome>> {
    ensure!(
        (1..=MAX_ITEMS).contains(&items.len()),
        "Archive 1..{MAX_ITEMS} items per call"
    );
    let (ledger, root) = roots(ledger, root)?;
    let _lock = lock(&root)?;
    let month = jiff::Timestamp::from_millisecond(now_ms)?
        .to_zoned(jiff::tz::TimeZone::system())
        .strftime("%Y-%m")
        .to_string();
    Ok(items
        .into_iter()
        .map(|item| {
            let result = archive_one(&ledger, &root, run_id, &month, &item, now_ms);
            Outcome {
                archived_to: result.as_ref().ok().cloned(),
                error: result.err().map(|e| format!("{e:#}")),
                path: item.path,
            }
        })
        .collect())
}

fn archive_one(
    ledger: &Path,
    root: &Path,
    run_id: &str,
    month: &str,
    item: &Item,
    now_ms: i64,
) -> Result<String> {
    ensure!(
        entry_path(&item.path),
        "Path must be a relative .md path inside the Ledger"
    );
    ensure!(
        !item.reason.trim().is_empty() && item.reason.chars().count() <= 4000,
        "Reason must contain 1..4000 characters"
    );
    ensure!(
        (item.category == Category::Folded) == item.folded_into.is_some(),
        "Category folded needs folded_into; other categories take none"
    );
    // The facts must already live in another core entry before their only copy leaves.
    ensure!(
        item.folded_into.as_deref().is_none_or(|core| {
            entry_path(core) && core != item.path && super::report::core_entry(ledger, core)
        }),
        "folded_into must be another core entry in the Ledger"
    );
    let kind = std::fs::symlink_metadata(ledger.join(&item.path))
        .with_context(|| format!("No Ledger entry at {}", item.path))?
        .file_type();
    ensure!(kind.is_file(), "Only regular files can be archived");
    let source = ledger.join(&item.path).canonicalize()?;
    ensure!(source.starts_with(ledger), "Path leaves the Ledger");
    let text = std::fs::read_to_string(&source).unwrap_or_default();
    let path = Path::new(&item.path);
    let stem = path.file_stem().unwrap().to_string_lossy();
    let title = crate::ledger::frontmatter(&text, "title").unwrap_or_else(|| stem.to_string());
    let folder = Path::new(month).join(path.parent().unwrap());
    let archived_to = (0..)
        .map(|n| match n {
            0 => folder.join(path.file_name().unwrap()),
            n => folder.join(format!("{stem}-{n}.md")),
        })
        .find(|p| std::fs::symlink_metadata(root.join(p)).is_err())
        .unwrap();
    let target = root.join(&archived_to);
    std::fs::create_dir_all(target.parent().unwrap())?;
    std::fs::rename(&source, &target)?;
    let archived_to = archived_to.to_string_lossy().into_owned();
    let line = Line {
        at_ms: now_ms,
        run_id: Some(run_id.into()),
        path: item.path.clone(),
        title,
        category: item.category.name().into(),
        reason: item.reason.clone(),
        folded_into: item.folded_into.clone(),
        archived_to: archived_to.clone(),
    };
    if let Err(e) = append(root, &line) {
        // A copy without its line could be neither restored nor purged.
        return Err(match std::fs::rename(&target, &source) {
            Ok(()) => e,
            Err(back) => e.context(format!("and it stays at {}: {back}", target.display())),
        });
    }
    Ok(archived_to)
}

/// Deletes archived copies past [`RETENTION_MS`]; their manifest lines stay.
pub fn purge(root: &Path, now_ms: i64) -> Result<usize> {
    if !root.is_dir() {
        return Ok(0);
    }
    let root = root.canonicalize()?;
    let _lock = lock(&root)?;
    let mut purged = 0;
    let mut errors = Vec::new();
    for line in current(&root)?
        .into_iter()
        .filter(|l| now_ms.saturating_sub(l.at_ms) > RETENTION_MS)
    {
        let file = root.join(&line.archived_to);
        let parent = file.parent().unwrap();
        // A symlinked folder could otherwise point a delete outside the archive.
        if !parent.canonicalize().is_ok_and(|p| p.starts_with(&root)) {
            continue;
        }
        match std::fs::remove_file(&file) {
            Ok(()) => purged += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                errors.push(format!("{}: {e}", file.display()));
                continue;
            }
        }
        let mut dir = Some(parent);
        while let Some(d) = dir.filter(|d| *d != root) {
            if std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
    ensure!(errors.is_empty(), "Cannot purge {}", errors.join("; "));
    Ok(purged)
}

/// Moves the newest archived copy of `path` back into the Ledger.
pub fn restore(ledger: &Path, root: &Path, path: &str, now_ms: i64) -> Result<PathBuf> {
    ensure!(
        entry_path(path),
        "Path must be a relative .md path inside the Ledger"
    );
    let (ledger, root) = roots(ledger, root)?;
    let _lock = lock(&root)?;
    let target = ledger.join(path);
    ensure!(
        matches!(std::fs::symlink_metadata(&target), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
        "The Ledger already has {path}"
    );
    let line = current(&root)?
        .into_iter()
        .rev()
        .find(|l| l.path == path && root.join(&l.archived_to).is_file())
        .with_context(|| format!("No archived copy of {path}"))?;
    let source = root.join(&line.archived_to).canonicalize()?;
    ensure!(
        source.starts_with(&root),
        "Archived copy leaves the archive"
    );
    std::fs::create_dir_all(target.parent().unwrap())?;
    ensure!(
        target
            .parent()
            .unwrap()
            .canonicalize()?
            .starts_with(&ledger),
        "Path leaves the Ledger"
    );
    std::fs::rename(&source, &target)?;
    let restored = Line {
        at_ms: now_ms,
        run_id: None,
        category: RESTORED.into(),
        reason: "stronghold ledger restore".into(),
        folded_into: None,
        ..line
    };
    if let Err(e) = append(&root, &restored) {
        // Without its line the manifest would still offer this slot as an archived copy.
        return Err(match std::fs::rename(&target, &source) {
            Ok(()) => e,
            Err(back) => e.context(format!("and it stays at {}: {back}", target.display())),
        });
    }
    Ok(target)
}

pub fn run_cli(args: &[String]) -> Option<Result<()>> {
    (args.first()?.as_str() == "ledger").then(|| {
        let [_, verb, path] = args else {
            anyhow::bail!(USAGE)
        };
        ensure!(verb == "restore", USAGE);
        let agents = crate::paths::agents_dir().context("Agents directory is unavailable")?;
        let ledger = crate::ledger::default_dir().context("Ledger directory is unavailable")?;
        ensure!(
            ledger == agents.join("ledger") || agents != super::home()?.join("Documents/agents"),
            "An overridden Ledger requires its own STRONGHOLD_AGENTS_DIR for the archive"
        );
        let restored = restore(
            &ledger,
            &root(&agents),
            path,
            crate::control::server::now_ms(),
        )?;
        println!("Restored {}", restored.display());
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;
    const NOW: i64 = 1_795_000_000_000;

    struct Dirs {
        _temp: tempfile::TempDir,
        ledger: PathBuf,
        root: PathBuf,
    }

    fn dirs() -> Dirs {
        let temp = tempfile::tempdir().unwrap();
        let ledger = temp.path().join("agents/ledger");
        std::fs::create_dir_all(ledger.join("repo")).unwrap();
        std::fs::write(ledger.join("repo/core.md"), "---\ntype: core\n---\n").unwrap();
        Dirs {
            ledger,
            root: root(&temp.path().join("agents")),
            _temp: temp,
        }
    }

    fn write(dir: &Path, path: &str, text: &str) {
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.join(path), text).unwrap();
    }

    fn item(path: &str, category: Category) -> Item {
        Item {
            path: path.into(),
            category,
            reason: "Topic closed".into(),
            folded_into: (category == Category::Folded).then(|| "repo/core.md".into()),
        }
    }

    fn lines(root: &Path) -> Vec<Line> {
        std::fs::read_to_string(manifest(root))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn month(now_ms: i64) -> String {
        jiff::Timestamp::from_millisecond(now_ms)
            .unwrap()
            .to_zoned(jiff::tz::TimeZone::system())
            .strftime("%Y-%m")
            .to_string()
    }

    #[test]
    fn archives_into_the_month_folder_with_a_manifest_line_and_suffix_on_clash() {
        let d = dirs();
        write(
            &d.ledger,
            "repo/a.md",
            "---\ntitle: 'A fact'\ntype: finding\n---\nBody",
        );
        let out = archive(
            &d.ledger,
            &d.root,
            "7",
            vec![item("repo/a.md", Category::Folded)],
            NOW,
        )
        .unwrap();
        let first = format!("{}/repo/a.md", month(NOW));
        assert_eq!(
            out,
            [Outcome {
                path: "repo/a.md".into(),
                archived_to: Some(first.clone()),
                error: None
            }]
        );
        assert!(!d.ledger.join("repo/a.md").exists());
        assert!(
            std::fs::read_to_string(d.root.join(&first))
                .unwrap()
                .ends_with("Body")
        );
        assert_eq!(
            lines(&d.root),
            [Line {
                at_ms: NOW,
                run_id: Some("7".into()),
                path: "repo/a.md".into(),
                title: "A fact".into(),
                category: "folded".into(),
                reason: "Topic closed".into(),
                folded_into: Some("repo/core.md".into()),
                archived_to: first,
            }]
        );
        write(&d.ledger, "repo/a.md", "No frontmatter");
        let out = archive(
            &d.ledger,
            &d.root,
            "8",
            vec![item("repo/a.md", Category::Unused)],
            NOW,
        )
        .unwrap();
        let second = format!("{}/repo/a-1.md", month(NOW));
        assert_eq!(out[0].archived_to.as_deref(), Some(second.as_str()));
        let manifest = lines(&d.root);
        assert_eq!(manifest[1].title, "a");
        assert_eq!(manifest[1].folded_into, None);
        assert_eq!(manifest[1].archived_to, second);
    }

    #[test]
    fn refusals_fail_their_item_without_stopping_the_others() {
        let d = dirs();
        write(&d.ledger, "repo/good.md", "good");
        write(&d.ledger, "repo/notes.txt", "text");
        let outside = d._temp.path().join("outside");
        write(&outside, "secret.md", "secret");
        std::os::unix::fs::symlink(outside.join("secret.md"), d.ledger.join("repo/link.md"))
            .unwrap();
        std::os::unix::fs::symlink(&outside, d.ledger.join("escape")).unwrap();
        std::fs::create_dir(d.ledger.join("repo/folder.md")).unwrap();
        let mut folded = item("repo/good.md", Category::Folded);
        folded.folded_into = None;
        let mut blank = item("repo/good.md", Category::Closed);
        blank.reason = " ".into();
        let bad_targets = [
            "../core.md",
            "repo/good.md",
            "repo/notes.txt",
            "repo/missing.md",
        ]
        .map(|target| Item {
            folded_into: Some(target.into()),
            ..item("repo/good.md", Category::Folded)
        });
        write(&d.ledger, "repo/loose.md", "---\ntype: finding\n---\n");
        let loose_target = Item {
            folded_into: Some("repo/loose.md".into()),
            ..item("repo/good.md", Category::Folded)
        };
        let unfolded_target = Item {
            folded_into: Some("repo/core.md".into()),
            ..item("repo/good.md", Category::Superseded)
        };
        let mut refused = vec![
            item("../outside/secret.md", Category::Unused),
            item("/etc/hosts.md", Category::Unused),
            item("repo/notes.txt", Category::Unused),
            item("repo/link.md", Category::Unused),
            item("escape/secret.md", Category::Unused),
            item("repo/folder.md", Category::Unused),
            item("repo/missing.md", Category::Unused),
            folded,
            blank,
            loose_target,
            unfolded_target,
        ];
        refused.extend(bad_targets);
        let mut items = refused.clone();
        items.push(item("repo/good.md", Category::Transient));
        let out = archive(&d.ledger, &d.root, "7", items, NOW).unwrap();
        for result in &out[..refused.len()] {
            assert!(
                result.error.is_some() && result.archived_to.is_none(),
                "{result:?}"
            );
        }
        assert!(out.last().unwrap().error.is_none());
        assert_eq!(lines(&d.root).len(), 1);
        assert!(outside.join("secret.md").exists());
        assert!(d.ledger.join("repo/link.md").exists());
        assert!(d.ledger.join("repo/notes.txt").exists());
        let too_many = vec![item("repo/good.md", Category::Unused); MAX_ITEMS + 1];
        assert!(archive(&d.ledger, &d.root, "7", too_many, NOW).is_err());
        assert!(archive(&d.ledger, &d.root, "7", vec![], NOW).is_err());
        assert!(
            archive(
                &d.ledger,
                &d.ledger.join("archive"),
                "7",
                refused[..1].to_vec(),
                NOW
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<Request>(serde_json::json!({
                "items": [{"path": "repo/a.md", "category": "folded_away", "reason": "x"}]
            }))
            .is_err()
        );
    }

    #[test]
    fn a_failed_manifest_write_moves_the_entry_back() {
        let d = dirs();
        write(&d.ledger, "repo/a.md", "a");
        std::fs::create_dir_all(manifest(&d.root)).unwrap();
        let out = archive(
            &d.ledger,
            &d.root,
            "7",
            vec![item("repo/a.md", Category::Unused)],
            NOW,
        )
        .unwrap();
        assert!(out[0].error.is_some());
        assert_eq!(
            std::fs::read_to_string(d.ledger.join("repo/a.md")).unwrap(),
            "a"
        );
    }

    #[test]
    fn a_failed_manifest_write_leaves_the_restored_copy_in_the_archive() {
        let d = dirs();
        write(&d.ledger, "repo/a.md", "a");
        let out = archive(
            &d.ledger,
            &d.root,
            "7",
            vec![item("repo/a.md", Category::Unused)],
            NOW,
        )
        .unwrap();
        let slot = d.root.join(out[0].archived_to.as_ref().unwrap());
        std::fs::set_permissions(
            &manifest(&d.root),
            std::os::unix::fs::PermissionsExt::from_mode(0o444),
        )
        .unwrap();
        assert!(restore(&d.ledger, &d.root, "repo/a.md", NOW).is_err());
        assert!(slot.exists() && !d.ledger.join("repo/a.md").exists());
        std::fs::set_permissions(
            &manifest(&d.root),
            std::os::unix::fs::PermissionsExt::from_mode(0o644),
        )
        .unwrap();
        restore(&d.ledger, &d.root, "repo/a.md", NOW).unwrap();
    }

    #[test]
    fn restore_refuses_a_target_folder_outside_the_ledger() {
        let d = dirs();
        let outside = d._temp.path().join("outside");
        std::fs::create_dir_all(outside.join("escape")).unwrap();
        write(&d.ledger, "escape/a.md", "a");
        archive(
            &d.ledger,
            &d.root,
            "7",
            vec![item("escape/a.md", Category::Unused)],
            NOW,
        )
        .unwrap();
        std::fs::remove_dir(d.ledger.join("escape")).unwrap();
        std::os::unix::fs::symlink(outside.join("escape"), d.ledger.join("escape")).unwrap();
        let error = restore(&d.ledger, &d.root, "escape/a.md", NOW).unwrap_err();
        assert!(error.to_string().contains("leaves the Ledger"), "{error}");
        assert!(!outside.join("escape/a.md").exists());
    }

    #[test]
    fn purge_deletes_only_copies_older_than_90_days_and_keeps_the_manifest() {
        let d = dirs();
        let ages = [("old", 120), ("edge", 91), ("new", 89)];
        for (name, days) in ages {
            write(&d.ledger, &format!("repo/{name}.md"), name);
            let item = item(&format!("repo/{name}.md"), Category::Closed);
            archive(&d.ledger, &d.root, "1", vec![item], NOW - days * DAY).unwrap();
        }
        let before = lines(&d.root);
        assert_eq!(purge(&d.root, NOW).unwrap(), 2);
        assert!(
            !d.root.join(month(NOW - 120 * DAY)).exists(),
            "empty folders go too"
        );
        assert!(!d.root.join(&before[1].archived_to).exists());
        assert!(d.root.join(&before[2].archived_to).exists());
        assert_eq!(lines(&d.root), before);
        assert_eq!(purge(&d.root, NOW).unwrap(), 0);
        assert_eq!(purge(&d.root.join("missing"), NOW).unwrap(), 0);
        let outside = d._temp.path().join("outside");
        write(&outside, "kept.md", "kept");
        std::os::unix::fs::symlink(&outside, d.root.join("2000-01")).unwrap();
        append(
            &d.root,
            &Line {
                at_ms: 0,
                archived_to: "2000-01/kept.md".into(),
                ..before[0].clone()
            },
        )
        .unwrap();
        assert_eq!(purge(&d.root, NOW).unwrap(), 0);
        assert!(outside.join("kept.md").exists());
    }

    #[test]
    fn restore_round_trips_the_newest_copy_and_refuses_an_existing_entry() {
        let d = dirs();
        write(&d.ledger, "repo/a.md", "first");
        archive(
            &d.ledger,
            &d.root,
            "1",
            vec![item("repo/a.md", Category::Unused)],
            NOW - DAY,
        )
        .unwrap();
        write(&d.ledger, "repo/a.md", "second");
        assert!(
            restore(&d.ledger, &d.root, "repo/a.md", NOW)
                .unwrap_err()
                .to_string()
                .contains("already has")
        );
        archive(
            &d.ledger,
            &d.root,
            "2",
            vec![item("repo/a.md", Category::Closed)],
            NOW,
        )
        .unwrap();
        let restored = restore(&d.ledger, &d.root, "repo/a.md", NOW + 1).unwrap();
        assert_eq!(std::fs::read_to_string(restored).unwrap(), "second");
        let manifest = lines(&d.root);
        let last = manifest.last().unwrap();
        assert_eq!(
            (last.category.as_str(), last.run_id.as_ref()),
            (RESTORED, None)
        );
        assert_eq!(last.archived_to, manifest[1].archived_to);
        std::fs::remove_file(d.ledger.join("repo/a.md")).unwrap();
        restore(&d.ledger, &d.root, "repo/a.md", NOW + 2).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.ledger.join("repo/a.md")).unwrap(),
            "first"
        );
        std::fs::remove_file(d.ledger.join("repo/a.md")).unwrap();
        assert!(
            restore(&d.ledger, &d.root, "repo/a.md", NOW + 3)
                .unwrap_err()
                .to_string()
                .contains("No archived copy")
        );
        assert!(restore(&d.ledger, &d.root, "../a.md", NOW).is_err());
    }

    #[test]
    fn only_the_newest_line_for_a_reused_slot_governs_it() {
        let d = dirs();
        let slot = "2026-01/repo/a-1.md";
        write(&d.root, slot, "a-1");
        let old = Line {
            at_ms: NOW - 100 * DAY,
            run_id: Some("1".into()),
            path: "repo/a.md".into(),
            title: "A".into(),
            category: "unused".into(),
            reason: "Idle".into(),
            folded_into: None,
            archived_to: slot.into(),
        };
        let restored = Line {
            category: RESTORED.into(),
            run_id: None,
            ..old.clone()
        };
        let reused = Line {
            at_ms: NOW,
            path: "repo/a-1.md".into(),
            ..old.clone()
        };
        for line in [&old, &restored, &reused] {
            append(&d.root, line).unwrap();
        }
        std::fs::write(
            manifest(&d.root),
            std::fs::read_to_string(manifest(&d.root)).unwrap() + "not json\n",
        )
        .unwrap();
        assert_eq!(purge(&d.root, NOW).unwrap(), 0);
        assert!(restore(&d.ledger, &d.root, "repo/a.md", NOW).is_err());
        restore(&d.ledger, &d.root, "repo/a-1.md", NOW).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.ledger.join("repo/a-1.md")).unwrap(),
            "a-1"
        );
    }

    #[test]
    fn cli_parses_restore_and_rejects_anything_else() {
        assert!(run_cli(&["lorekeeper".into()]).is_none());
        for args in [vec!["ledger"], vec!["ledger", "forget", "repo/a.md"]] {
            let args: Vec<String> = args.into_iter().map(Into::into).collect();
            let error = run_cli(&args).unwrap().unwrap_err();
            assert!(error.to_string().contains("usage"), "{error}");
        }
    }
}
