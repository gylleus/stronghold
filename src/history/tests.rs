use super::*;
use serde_json::json;

fn report() -> Report {
    Report::new(&json!({"kind":"done","summary":"Shipped search","url":"https://github.com/example/shop/pull/1"}),
        Origin { terminal_handle: Some("dwarf".into()), ..Default::default() }, 100).unwrap()
}
fn event(id: &str) -> Event {
    let mut e = Event::report(&report(), Kind::Report, 100);
    e.id = id.into();
    e
}
#[test]
fn migration_is_idempotent_and_retains_the_legacy_file() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::new(dir.path());
    let old = dir.path().join(crate::finish::LOG_FILE);
    let row = json!({"node_id":"term:a","label":"A","outcome":"done","summary":"Merged search","at_ms":42});
    let bytes = format!("{row}\n{{torn");
    fs::write(&old, &bytes).unwrap();
    history.migrate_finishes(&old).unwrap();
    history.migrate_finishes(&old).unwrap();
    assert_eq!(fs::read_to_string(old).unwrap(), bytes);
    let snapshot = history.read().unwrap();
    assert_eq!(snapshot.merges_and_finishes("term:a").count(), 1);
    assert_eq!(snapshot.events[0].at_ms, 42);
}
#[test]
fn torn_tail_does_not_swallow_the_next_write() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::new(dir.path());
    history.append(&[event("one")]).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&history.path)
        .unwrap()
        .write_all(b"{torn")
        .unwrap();
    history.append(&[event("two")]).unwrap();
    let snapshot = history.read().unwrap();
    assert!(snapshot.incomplete);
    assert_eq!(snapshot.events.len(), 2);
    history.append(&[event("two")]).unwrap();
    assert_eq!(history.read().unwrap().events.len(), 2);
}
#[test]
fn replacement_acknowledgement_and_wrap_up_remain_readable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::agent_reports::FILE);
    let first = report();
    let second = report();
    {
        let mut store = crate::agent_reports::Store::open(&path).unwrap();
        store.accept(first.clone()).unwrap();
        store.acknowledge(&first.id).unwrap();
        store.wrapped(&first.id).unwrap();
        store.accept(second).unwrap();
    }
    let snapshot = History::new(dir.path()).read().unwrap();
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|e| e.kind == Kind::Report)
            .count(),
        2
    );
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|e| e.kind == Kind::Acknowledged)
            .count(),
        1
    );
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|e| e.kind == Kind::WrappedUp)
            .count(),
        1
    );
    assert!(
        snapshot
            .events
            .iter()
            .any(|e| e.report.as_ref().is_some_and(|r| r.id == first.id))
    );
    let counts = crate::ui::chronicle::Summary::since(&snapshot, 0, i64::MAX);
    assert_eq!(counts.reports, 2); // Acknowledgement and wrap-up are not new reports.
}
#[test]
fn merge_survives_pruning_and_uses_githubs_completion_time() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::new(dir.path());
    let mut queue = crate::review::queue::ReviewQueue::default();
    let mark = crate::review::mark::ReadyMark::new(
        "https://github.com/example/shop/pull/1",
        Some("Search"),
        None,
        Origin {
            terminal_handle: Some("dwarf".into()),
            ..Default::default()
        },
        crate::review::mark::MarkSource::Tool,
        1,
    )
    .unwrap();
    queue.add(&mark);
    let mut status = crate::review::github::PrStatus {
        number: 1,
        title: "Search".into(),
        url: mark.pr.url(),
        state: crate::review::github::PrState::Merged,
        head_sha: "abc".into(),
        ci: crate::review::github::Ci::None,
        ankra: None,
        marker: None,
        review_decision: None,
        merged_at: None,
        fetched_at_ms: 123,
    };
    status.merged_at = Some("2026-10-23T08:00:00Z".into());
    queue.apply_status(&mark.pr.url(), Ok(status), 500_000);
    queue.archive_merges(&history, 500_000).unwrap();
    queue.archive_merges(&history, 600_000).unwrap();
    queue.prune(600_000);
    assert_eq!(queue.entries().count(), 0);
    let snapshot = history.read().unwrap();
    assert_eq!(snapshot.merges_and_finishes("term:dwarf").count(), 1);
    assert_eq!(
        snapshot.events[0].at_ms,
        crate::orca::parse_timestamp_ms("2026-10-23T08:00:00Z").unwrap()
    );
    assert!(!snapshot.events[0].observed);
}
#[test]
fn failed_tasks_count_runs_once_and_keep_original_times() {
    let data = crate::clan::ClanData {
        polled_at_ms: 500,
        tasks: [(
            "run".into(),
            ["a", "b"]
                .into_iter()
                .map(|id| {
                    serde_json::from_value(json!({"id":id,"status":"failed","completed_at":100}))
                        .unwrap()
                })
                .collect(),
        )]
        .into(),
        ..Default::default()
    };
    let events = History::failure_events(&data);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].at_ms, 100);
    let summary = crate::ui::chronicle::Summary::since(
        &Snapshot {
            events,
            incomplete: false,
        },
        0,
        500,
    );
    assert_eq!(summary.failed, 1);
}
#[test]
fn concurrent_processes_append_without_lost_or_duplicate_records() {
    let dir = tempfile::tempdir().unwrap();
    let children: Vec<_> = (0..4)
        .map(|n| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "history::tests::writer_process", "--ignored"])
                .env("CHRONICLE_TEST_DIR", dir.path())
                .env("CHRONICLE_TEST_WRITER", n.to_string())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let snapshot = History::new(dir.path()).read().unwrap();
    assert!(!snapshot.incomplete);
    assert_eq!(snapshot.events.len(), 41);
}
#[test]
#[ignore = "subprocess helper for concurrent_processes_append_without_lost_or_duplicate_records"]
fn writer_process() {
    let Some(dir) = std::env::var_os("CHRONICLE_TEST_DIR") else {
        return;
    };
    let writer = std::env::var("CHRONICLE_TEST_WRITER").unwrap();
    let history = History::new(Path::new(&dir));
    for n in 0..10 {
        history
            .append(&[event("shared"), event(&format!("{writer}:{n}"))])
            .unwrap();
    }
}

#[test]
fn report_replacement_keeps_the_source_when_history_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::agent_reports::FILE);
    let old = report();
    crate::envoy::inbox::save(&path, &vec![old.clone()]).unwrap();
    fs::create_dir(dir.path().join(FILE)).unwrap();
    assert!(
        crate::agent_reports::Store::open(&path)
            .unwrap()
            .accept(report())
            .is_err()
    );
    assert_eq!(
        crate::agent_reports::Store::open(&path).unwrap().reports,
        [old]
    );
}
