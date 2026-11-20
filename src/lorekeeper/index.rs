//! One row per Ledger entry: what it is, how agents use it, and whether it is due for
//! verification or forgetting. Also the drain's work list.

use super::reviews::{Review, Reviews};
use super::usage::{EntryUse, Usage};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// A flag review keeps an unchanged entry off both due lists this long.
const FLAG_HOLD_DAYS: i64 = 90;
const COLUMNS: [&str; 9] = [
    "path",
    "type",
    "core",
    "volatile",
    "idle_days",
    "opens",
    "top3_hits",
    "verify_due",
    "forget_due",
];
const DETAIL_COLUMNS: [&str; 18] = [
    "path",
    "title",
    "type",
    "core",
    "volatile",
    "created",
    "last_verified",
    "last_reviewed",
    "review_action",
    "size",
    "opens",
    "open_sessions",
    "last_open",
    "top3_hits",
    "last_top3",
    "idle_days",
    "verify_due",
    "forget_due",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub title: String,
    pub folder: String,
    /// Frontmatter `type`, lowercased, with `how-to` as `how_to`.
    pub kind: String,
    pub volatile: bool,
    pub last_verified: Option<Date>,
    /// File birth time; entries carry no creation date.
    pub created_ms: i64,
    pub mtime_ms: i64,
    pub size: u64,
}

fn ms(time: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    let since = time.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since.as_millis() as i64)
}

/// Every entry below `ledger`, sorted by path.
pub fn entries(ledger: &Path) -> Vec<Entry> {
    let mut files = Vec::new();
    crate::ledger::collect(ledger, &mut files);
    files.sort();
    files
        .into_iter()
        .filter_map(|(path, mtime_ms)| {
            let meta = std::fs::metadata(&path).ok()?;
            let text = std::fs::read_to_string(&path).ok()?;
            let rel = path
                .strip_prefix(ledger)
                .ok()?
                .to_string_lossy()
                .into_owned();
            let field = |key| crate::ledger::frontmatter(&text, key);
            Some(Entry {
                title: field("title").unwrap_or_else(|| {
                    path.file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
                }),
                folder: rel.rsplit_once('/').map_or("", |(f, _)| f).to_owned(),
                kind: field("type")
                    .unwrap_or_default()
                    .to_lowercase()
                    .replace('-', "_"),
                volatile: field("volatile").is_some_and(|v| v.eq_ignore_ascii_case("true")),
                last_verified: field("last_verified").and_then(|d| d.get(..10)?.parse().ok()),
                created_ms: ms(meta.created()).unwrap_or(mtime_ms),
                mtime_ms,
                size: meta.len(),
                path: rel,
            })
        })
        .collect()
}

/// Maps the lowercased identifiers agents use to entry indexes: a rel path with or without
/// `.md`, a file name without it, a title, `folder/title`, or an external_id learned from
/// search results. A key two entries share credits both, so neither looks unused.
pub struct Resolver<'a> {
    keys: HashMap<String, Vec<usize>>,
    ids: &'a BTreeMap<String, String>,
}

impl<'a> Resolver<'a> {
    pub fn new(entries: &[Entry], ids: &'a BTreeMap<String, String>) -> Self {
        let mut keys: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            let path = e.path.to_lowercase();
            let title = e.title.to_lowercase();
            let stem = path.trim_end_matches(".md");
            for key in [
                format!("{}/{title}", e.folder.to_lowercase()),
                stem.rsplit_once('/').map_or(stem, |(_, s)| s).to_owned(),
                stem.to_owned(),
                title,
                path.clone(),
            ] {
                let found = keys.entry(key).or_default();
                if found.last() != Some(&i) {
                    found.push(i);
                }
            }
        }
        Self { keys, ids }
    }

    pub fn resolve(&self, ident: &str) -> Vec<usize> {
        let found = self.keys.get(ident).or_else(|| {
            let title = self.ids.get(ident)?;
            self.keys.get(&title.to_lowercase())
        });
        found.cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub title: String,
    pub folder: String,
    pub kind: String,
    pub core: bool,
    pub volatile: bool,
    pub created: Option<Date>,
    pub last_verified: Option<Date>,
    pub last_reviewed: Option<Date>,
    pub review_action: Option<String>,
    pub size: u64,
    pub used: EntryUse,
    pub last_open: Option<Date>,
    pub last_top3: Option<Date>,
    pub idle_days: i64,
    pub verify_due: bool,
    pub forget_due: bool,
    /// Work-list priority: 1 forget-due, 2 never-reviewed non-core, 3 verify-due.
    pub tier: Option<u8>,
}

fn date(ms: i64, tz: &TimeZone) -> Option<Date> {
    let at = jiff::Timestamp::from_millisecond(ms)
        .ok()
        .filter(|_| ms > 0)?;
    Some(at.to_zoned(tz.clone()).date())
}

fn days(from: Date, to: Date) -> i64 {
    i64::from((to - from).get_days())
}

pub fn rows(
    entries: &[Entry],
    usage: &Usage,
    reviews: &Reviews,
    today: Date,
    tz: &TimeZone,
) -> Vec<Row> {
    let resolver = Resolver::new(entries, &usage.ids);
    let used = usage.tally(entries.len(), |ident| resolver.resolve(ident));
    entries
        .iter()
        .zip(used)
        .map(|(e, used)| row(e, used, reviews.get(&e.path), today, tz))
        .collect()
}

fn row(e: &Entry, used: EntryUse, review: Option<&Review>, today: Date, tz: &TimeZone) -> Row {
    let core = e.kind == "core";
    let long_lived = matches!(e.kind.as_str(), "decision" | "how_to");
    let created = date(e.created_ms, tz);
    let last_open = date(used.last_open_ms, tz);
    let last_top3 = date(used.last_top3_ms, tz);
    let reviewed = review.and_then(|r| date(r.at_ms, tz));
    let changed = review.is_some_and(|r| e.mtime_ms > r.mtime_ms);
    let hold = !changed
        && review.is_some_and(|r| r.action == "flag")
        && reviewed.is_some_and(|d| days(d, today) < FLAG_HOLD_DAYS);
    let shelf = match (e.volatile, core, long_lived) {
        (true, ..) => 14,
        (_, true, _) => 90,
        (_, _, true) => 180,
        _ => 60,
    };
    let verified = e.last_verified.max(reviewed);
    let verify_due = !hold && (changed || verified.is_none_or(|d| days(d, today) >= shelf));
    let idle_from = [created, last_open, last_top3].into_iter().flatten().max();
    let idle_days = idle_from.map_or(0, |d| days(d, today).max(0));
    let forget_after = match (e.volatile, long_lived) {
        (true, _) => 30,
        (_, true) => 180,
        _ => 90,
    };
    let forget_due = !core && !hold && idle_days >= forget_after;
    // Reviewed after becoming forget-due means kept; it waits until verify-due.
    let kept =
        !changed && reviewed.is_some_and(|d| idle_from.is_none_or(|f| days(f, d) >= forget_after));
    let tier = if forget_due && (!kept || verify_due) {
        Some(1)
    } else if !core && review.is_none() {
        Some(2)
    } else {
        verify_due.then_some(3)
    };
    Row {
        path: e.path.clone(),
        title: e.title.clone(),
        folder: e.folder.clone(),
        kind: e.kind.clone(),
        core,
        volatile: e.volatile,
        created,
        last_verified: e.last_verified,
        last_reviewed: reviewed,
        review_action: review.map(|r| r.action.clone()),
        size: e.size,
        used,
        last_open,
        last_top3,
        idle_days,
        verify_due,
        forget_due,
        tier,
    }
}

/// Rows for the current Ledger, usage and review record under `root`.
pub fn load(root: &Path, ledger: &Path, today: Date, tz: &TimeZone) -> anyhow::Result<Vec<Row>> {
    let usage = Usage::load(root)?;
    let reviews = super::reviews::load(root)?;
    let mut entries = entries(ledger);
    first_seen(root, &mut entries)?;
    Ok(rows(&entries, &usage, &reviews, today, tz))
}

/// basic-memory replaces a file on every edit, resetting its birth time, so an entry's creation
/// is the birth time first seen for its path, kept in `created.json`.
fn first_seen(root: &Path, entries: &mut [Entry]) -> anyhow::Result<()> {
    std::fs::create_dir_all(root)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("created.lock"))?;
    lock.lock()?;
    let path = root.join("created.json");
    let mut seen: BTreeMap<String, i64> = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e.into()),
    };
    let before = seen.len();
    for e in entries.iter_mut() {
        e.created_ms = *seen.entry(e.path.clone()).or_insert(e.created_ms);
    }
    if seen.len() != before {
        super::write_json(&path, &seen)?;
    }
    Ok(())
}

/// Due paths not yet `handed` out: by tier, then folder, then title, so related entries share
/// a batch.
pub fn work_list(rows: &[Row], handed: &BTreeSet<String>) -> Vec<String> {
    let mut due: Vec<_> = rows
        .iter()
        .filter(|r| r.tier.is_some() && !handed.contains(&r.path))
        .map(|r| (r.tier, &r.folder, r.title.to_lowercase(), &r.path))
        .collect();
    due.sort();
    due.into_iter().map(|(.., path)| path.clone()).collect()
}

fn day(date: Option<Date>) -> Value {
    date.map_or(Value::Null, |d| json!(d.to_string()))
}

impl Row {
    fn compact(&self) -> Value {
        json!([
            self.path,
            self.kind,
            self.core,
            self.volatile,
            self.idle_days,
            self.used.opens,
            self.used.top3_hits,
            self.verify_due,
            self.forget_due,
        ])
    }

    fn detail(&self) -> Value {
        json!([
            self.path,
            self.title,
            self.kind,
            self.core,
            self.volatile,
            day(self.created),
            day(self.last_verified),
            day(self.last_reviewed),
            self.review_action,
            self.size,
            self.used.opens,
            self.used.open_sessions,
            day(self.last_open),
            self.used.top3_hits,
            day(self.last_top3),
            self.idle_days,
            self.verify_due,
            self.forget_due,
        ])
    }
}

/// Columnar rows (full detail with a `folder`) plus the batch in full detail.
pub fn payload(
    rows: &[Row],
    today: Date,
    batch: &[String],
    folder: Option<&str>,
    due_only: bool,
) -> Value {
    let detail = folder.is_some();
    let shown: Vec<Value> = rows
        .iter()
        .filter(|r| folder.is_none_or(|f| r.folder == f) && (!due_only || r.tier.is_some()))
        .map(|r| if detail { r.detail() } else { r.compact() })
        .collect();
    let by_path: HashMap<&str, &Row> = rows.iter().map(|r| (r.path.as_str(), r)).collect();
    json!({
        "today": today.to_string(),
        "columns": if detail { &DETAIL_COLUMNS[..] } else { &COLUMNS[..] },
        "rows": shown,
        "work_list_columns": DETAIL_COLUMNS,
        "work_list": batch
            .iter()
            .filter_map(|p| by_path.get(p.as_str()).map(|r| r.detail()))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-11-20";

    fn noon(day: &str) -> i64 {
        let date: Date = day.parse().unwrap();
        date.at(12, 0, 0, 0)
            .to_zoned(TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_millisecond()
    }

    fn entry(
        path: &str,
        kind: &str,
        volatile: bool,
        verified: Option<&str>,
        created: &str,
    ) -> Entry {
        Entry {
            path: path.into(),
            title: path
                .rsplit_once('/')
                .unwrap()
                .1
                .trim_end_matches(".md")
                .into(),
            folder: path.split_once('/').unwrap().0.into(),
            kind: kind.into(),
            volatile,
            last_verified: verified.map(|d| d.parse().unwrap()),
            created_ms: noon(created),
            mtime_ms: noon(created),
            size: 10,
        }
    }

    fn review(day: &str, action: &str, mtime_ms: i64) -> Review {
        Review {
            at_ms: noon(day),
            action: action.into(),
            mtime_ms,
        }
    }

    fn check(e: &Entry, used: EntryUse, r: Option<Review>) -> (bool, bool, Option<u8>) {
        let row = row(e, used, r.as_ref(), TODAY.parse().unwrap(), &TimeZone::UTC);
        (row.verify_due, row.forget_due, row.tier)
    }

    #[test]
    fn verify_shelf_lives_follow_type_volatility_and_reviews() {
        let created = "2026-11-19";
        for (kind, volatile, due, fresh) in [
            ("finding", false, "2026-09-21", "2026-09-22"),
            ("finding", true, "2026-11-06", "2026-11-07"),
            ("decision", false, "2026-05-24", "2026-05-25"),
            ("how_to", false, "2026-05-24", "2026-05-25"),
            ("core", false, "2026-08-22", "2026-08-23"),
            ("core", true, "2026-11-06", "2026-11-07"),
        ] {
            let at = |d| entry("repo/a.md", kind, volatile, Some(d), created);
            assert!(check(&at(due), EntryUse::default(), None).0, "{kind} {due}");
            assert!(
                !check(&at(fresh), EntryUse::default(), None).0,
                "{kind} {fresh}"
            );
        }
        let never = entry("repo/a.md", "finding", false, None, created);
        assert_eq!(
            check(&never, EntryUse::default(), None),
            (true, false, Some(2))
        );
        let old = entry("repo/a.md", "finding", false, Some("2026-08-01"), created);
        let reviewed = review("2026-11-01", "unverifiable", old.mtime_ms);
        assert_eq!(
            check(&old, EntryUse::default(), Some(reviewed.clone())),
            (false, false, None)
        );
        let edited = Entry {
            mtime_ms: old.mtime_ms + 1,
            ..old.clone()
        };
        assert_eq!(
            check(&edited, EntryUse::default(), Some(reviewed)),
            (true, false, Some(3))
        );
    }

    #[test]
    fn flags_hold_both_due_rules_for_ninety_days_unless_the_entry_changes() {
        let idle = entry("repo/a.md", "finding", false, None, "2026-01-01");
        let flagged = |day| Some(review(day, "flag", idle.mtime_ms));
        assert_eq!(
            check(&idle, EntryUse::default(), flagged("2026-08-23")),
            (false, false, None)
        );
        assert_eq!(
            check(&idle, EntryUse::default(), flagged("2026-08-22")),
            (true, true, Some(1))
        );
        let edited = Entry {
            mtime_ms: idle.mtime_ms + 1,
            ..idle.clone()
        };
        assert_eq!(
            check(&edited, EntryUse::default(), flagged("2026-11-19")),
            (true, true, Some(1))
        );
    }

    #[test]
    fn forget_thresholds_count_idle_days_from_creation_or_use_and_spare_core() {
        for (kind, volatile, days) in [
            ("finding", false, 90),
            ("finding", true, 30),
            ("decision", false, 180),
            ("how_to", false, 180),
        ] {
            let today: Date = TODAY.parse().unwrap();
            let created = |n: i64| (today - jiff::Span::new().days(n)).to_string();
            let at = |n| entry("repo/a.md", kind, volatile, Some(TODAY), &created(n));
            assert!(check(&at(days), EntryUse::default(), None).1, "{kind}");
            assert!(!check(&at(days - 1), EntryUse::default(), None).1, "{kind}");
            let recent = EntryUse {
                last_top3_ms: noon("2026-11-19"),
                ..EntryUse::default()
            };
            assert!(!check(&at(days), recent, None).1, "{kind} used");
        }
        let core = entry("repo/core.md", "core", false, Some(TODAY), "2025-01-01");
        assert_eq!(
            check(&core, EntryUse::default(), None),
            (false, false, None)
        );
    }

    #[test]
    fn a_kept_forget_candidate_waits_until_it_is_verify_due_again() {
        let idle = entry("repo/a.md", "finding", false, None, "2026-07-01");
        let kept = |day| Some(review(day, "keep", idle.mtime_ms));
        // Forget-eligible since 2026-09-29.
        assert_eq!(
            check(&idle, EntryUse::default(), kept("2026-09-29")),
            (false, true, None)
        );
        assert_eq!(
            check(&idle, EntryUse::default(), kept("2026-09-28")),
            (false, true, Some(1))
        );
        assert_eq!(
            check(&idle, EntryUse::default(), kept("2026-09-01")),
            (true, true, Some(1))
        );
        let edited = Entry {
            mtime_ms: idle.mtime_ms + 1,
            ..idle.clone()
        };
        assert_eq!(
            check(&edited, EntryUse::default(), kept("2026-10-15")),
            (true, true, Some(1))
        );
    }

    #[test]
    fn work_list_orders_by_tier_folder_and_title_and_skips_handed_paths() {
        let today: Date = TODAY.parse().unwrap();
        let entries = [
            entry("zeta/b.md", "finding", false, None, TODAY),
            entry("alpha/B.md", "finding", false, None, TODAY),
            entry("alpha/a.md", "finding", false, None, TODAY),
            entry("zeta/old.md", "finding", false, None, "2026-01-01"),
            entry("alpha/fresh.md", "finding", false, Some(TODAY), TODAY),
            entry("alpha/core.md", "core", false, Some("2026-01-01"), TODAY),
        ];
        let reviews = Reviews::from([(
            "alpha/fresh.md".to_owned(),
            review(TODAY, "keep", entries[4].mtime_ms),
        )]);
        let rows = rows(&entries, &Usage::default(), &reviews, today, &TimeZone::UTC);
        assert_eq!(
            work_list(&rows, &BTreeSet::new()),
            [
                "zeta/old.md",
                "alpha/a.md",
                "alpha/B.md",
                "zeta/b.md",
                "alpha/core.md"
            ]
        );
        let handed = BTreeSet::from(["alpha/a.md".to_owned(), "zeta/old.md".to_owned()]);
        assert_eq!(
            work_list(&rows, &handed),
            ["alpha/B.md", "zeta/b.md", "alpha/core.md"]
        );
    }

    #[test]
    fn payload_is_columnar_with_detail_for_the_batch_and_a_folder() {
        let today: Date = TODAY.parse().unwrap();
        let entries = [
            entry(
                "alpha/a.md",
                "finding",
                true,
                Some("2026-11-01"),
                "2026-11-01",
            ),
            entry("zeta/b.md", "how_to", false, Some(TODAY), TODAY),
        ];
        let rows = rows(
            &entries,
            &Usage::default(),
            &Reviews::new(),
            today,
            &TimeZone::UTC,
        );
        let batch = ["zeta/b.md".to_owned(), "missing.md".to_owned()];
        let all = payload(&rows, today, &batch, None, false);
        assert_eq!(all["today"], TODAY);
        assert_eq!(all["columns"], json!(COLUMNS));
        assert_eq!(
            all["rows"][0],
            json!(["alpha/a.md", "finding", false, true, 19, 0, 0, true, false])
        );
        assert_eq!(all["work_list_columns"], json!(DETAIL_COLUMNS));
        assert_eq!(
            all["work_list"],
            json!([[
                "zeta/b.md",
                "b",
                "how_to",
                false,
                false,
                TODAY,
                TODAY,
                null,
                null,
                10,
                0,
                0,
                null,
                0,
                null,
                0,
                false,
                false
            ]])
        );
        let folder = payload(&rows, today, &[], Some("alpha"), false);
        assert_eq!(folder["columns"], json!(DETAIL_COLUMNS));
        assert_eq!(folder["rows"].as_array().unwrap().len(), 1);
        assert_eq!(folder["rows"][0][1], "a");
        let due = payload(&rows, today, &[], None, true);
        assert_eq!(due["rows"].as_array().unwrap().len(), 2, "never reviewed");
    }

    #[test]
    fn entries_read_folded_titles_and_normalized_frontmatter() {
        let dir = tempfile::tempdir().unwrap();
        let write = |rel: &str, text: &str| {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "repo/Long- title.md",
            "---\ntitle: 'Long: title that ''folds''\n  onto a second line'\ntype: How-To\nvolatile: true\nlast_verified: '2026-11-10'\ntags:\n- a\n---\nbody\n",
        );
        write("repo/plain.md", "no frontmatter");
        write(".git/hidden.md", "---\ntitle: hidden\n---\n");
        let got = entries(dir.path());
        assert_eq!(got.len(), 2);
        let e = &got[0];
        assert_eq!(e.path, "repo/Long- title.md");
        assert_eq!(e.title, "Long: title that 'folds' onto a second line");
        assert_eq!(
            (e.kind.as_str(), e.volatile, e.folder.as_str()),
            ("how_to", true, "repo")
        );
        assert_eq!(e.last_verified, Some("2026-11-10".parse().unwrap()));
        assert!(e.created_ms > 0 && e.size > 0);
        assert_eq!((got[1].title.as_str(), got[1].kind.as_str()), ("plain", ""));
        let ids = BTreeMap::from([(
            "uuid-1".to_owned(),
            "LONG: title that 'folds' onto a second line".to_owned(),
        )]);
        let resolver = Resolver::new(&got, &ids);
        for ident in [
            "repo/long- title.md",
            "repo/long- title",
            "long- title",
            "long: title that 'folds' onto a second line",
            "repo/long: title that 'folds' onto a second line",
            "uuid-1",
        ] {
            assert_eq!(resolver.resolve(ident), [0], "{ident}");
        }
        assert!(resolver.resolve("other").is_empty());
        let mut twin = got[0].clone();
        twin.path = "other/Long- title.md".into();
        twin.folder = "other".into();
        let both = [got[0].clone(), twin];
        let resolver = Resolver::new(&both, &ids);
        assert_eq!(resolver.resolve("uuid-1"), [0, 1]);
        assert_eq!(resolver.resolve("other/long- title"), [1]);

        let root = dir.path().join("data");
        let mut first = both.to_vec();
        first_seen(&root, &mut first).unwrap();
        let mut edited = both.to_vec();
        edited[0].created_ms += 86_400_000;
        first_seen(&root, &mut edited).unwrap();
        assert_eq!(
            edited[0].created_ms, first[0].created_ms,
            "kept across rewrites"
        );
    }
}
