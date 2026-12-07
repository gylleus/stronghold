use super::*;

fn event(at_ms: i64, dwarf: &str, ok: bool) -> Event {
    Event {
        tool: "clan_status".into(),
        dwarf: dwarf.into(),
        repo: "/repo/stronghold".into(),
        at_ms,
        ok,
    }
}

#[test]
fn rolling_windows_include_boundary_and_exclude_future() {
    let now = 40 * DAY_MS;
    let journal = Journal {
        started_ms: Some(0),
        events: vec![
            event(now - DAY_MS, "a", true),
            event(now - DAY_MS - 1, "a", false),
            event(now - 7 * DAY_MS, "b", false),
            event(now - 30 * DAY_MS, "b", true),
            event(now - 30 * DAY_MS - 1, "b", true),
            event(now + 1, "a", true),
        ],
        ..Journal::default()
    };
    for (days, calls, errors) in [(1, 1, 0), (7, 3, 2), (30, 4, 2)] {
        let tools = journal.tools(now, days);
        let tool = tools.iter().find(|t| t.name == "clan_status").unwrap();
        assert_eq!((tool.counts.calls, tool.counts.errors), (calls, errors));
        assert_eq!(tool.repos["/repo/stronghold"].calls, calls);
        assert!(
            tools
                .iter()
                .any(|t| t.name == "tool_usage" && t.counts.calls == 0)
        );
        assert!(!journal.incomplete(now, days));
    }
    assert_eq!(journal.tools(now, 7)[0].dwarves["b"].errors, 1);
}

#[test]
fn concurrent_writers_and_restart_preserve_every_call() {
    let temp = tempfile::tempdir().unwrap();
    let now = 40 * DAY_MS;
    std::thread::scope(|scope| {
        for n in 0..8 {
            let root = temp.path();
            scope.spawn(move || {
                for i in 0..25 {
                    append(root, &event(now + i, &format!("dwarf-{n}"), i % 2 == 0)).unwrap();
                }
            });
        }
    });
    let journal = read(temp.path(), now + 100).unwrap();
    assert_eq!(journal.events.len(), 200);
    assert_eq!(journal.tools(now + 100, 1)[0].dwarves.len(), 8);
    let text = fs::read_to_string(temp.path().join("40.jsonl")).unwrap();
    let fields = serde_json::from_str::<Value>(text.lines().next().unwrap()).unwrap();
    assert_eq!(fields.as_object().unwrap().len(), 5);
    assert!(fields.get("arguments").is_none());
    assert!(fields.get("result").is_none());
}

#[test]
fn retention_and_size_cap_are_explicit() {
    let temp = tempfile::tempdir().unwrap();
    append(temp.path(), &event(0, "old", true)).unwrap();
    for i in 0..40 {
        append_bounded(temp.path(), &event(31 * DAY_MS + i, "new", true), 1024).unwrap();
    }
    assert!(!temp.path().join("0.jsonl").exists());
    assert!(fs::metadata(temp.path().join("31.jsonl")).unwrap().len() <= 1024);
    let journal = read(temp.path(), 31 * DAY_MS + 100).unwrap();
    assert!(!journal.events.is_empty());
    assert!(journal.events.len() < 40);
    assert_eq!(journal.truncated_days, vec![31]);
    assert!(journal.incomplete(31 * DAY_MS + 100, 1));
    append(temp.path(), &event(62 * DAY_MS, "later", true)).unwrap();
    assert!(!temp.path().join("31.truncated").exists());
    assert!(
        !read(temp.path(), 62 * DAY_MS)
            .unwrap()
            .incomplete(62 * DAY_MS, 30)
    );
}

#[test]
fn malformed_journal_is_an_error_not_zero_and_query_validates_window() {
    let temp = tempfile::tempdir().unwrap();
    append(temp.path(), &event(0, "a", true)).unwrap();
    fs::write(temp.path().join("0.jsonl"), "torn record\n").unwrap();
    assert!(read(temp.path(), 0).is_err());
    assert!(query(temp.path(), &json!({"days":7}), 0).is_error);
    for days in [json!(0), json!(2), json!(-1), json!("7"), json!(null)] {
        assert!(query(temp.path(), &json!({"days":days}), 0).is_error);
    }
}

#[test]
fn arbitrary_names_are_not_persisted_and_aliases_are_canonical() {
    assert_eq!(
        tool_name(Some("secret arbitrary request")),
        "(unknown tool)"
    );
    assert_eq!(tool_name(None), "(missing tool name)");
    assert_eq!(tool_name(Some("fleet_status")), "clan_status");
    assert_eq!(
        dwarf(&crate::review::mark::Origin::default()),
        "(unattributed)"
    );
}
