use super::*;
use crate::mcp::backend::CallError;
use crate::orca::{Run, Task, TaskStatus, Timestamp};
use crate::playbook::fill::ClanFacts;

struct ReadsOnly {
    facts: ClanFacts,
    calls: Vec<String>,
}

impl Control for ReadsOnly {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, CallError> {
        self.calls.push(method.into());
        match method {
            "status" => {
                Ok(json!({"ready": true, "clan": crate::control::view::ClanSummary::default()}))
            }
            "agents" => Ok(json!({"agents": [crate::control::view::AgentView {
                id: "term:waiting".into(), kind: "coordinator".into(), state: "needs_input".into(),
                ..Default::default()
            }]})),
            "agent" => {
                assert_eq!(params["screen"], false);
                Ok(
                    json!({"agent": {"id": "term:waiting", "state": "needs_input", "preview": "SECRET SCREEN"}}),
                )
            }
            "shells" => Ok(json!({"count":0,"shells":[]})),
            "clan_data" => Ok(serde_json::to_value(&self.facts).unwrap()),
            "quotas" | "review_queue" => Err(CallError::NotRunning),
            other => panic!("standup must never call {other}"),
        }
    }

    fn emit(&mut self, method: &str, _: Value) {
        panic!("standup must not emit {method}");
    }
}

fn task(title: &str, at: Option<i64>, status: TaskStatus) -> Task {
    serde_json::from_value(json!({"id": title, "task_title": title, "status": status,
        "completed_at": at.map(Timestamp::Millis)}))
    .unwrap()
}

#[test]
fn collects_recent_completions_without_screens_or_writes_and_reports_missing_sources() {
    let now: jiff::Zoned = "2026-10-15T20:00:00+02:00[Europe/Stockholm]"
        .parse()
        .unwrap();
    let since: jiff::Timestamp = "2026-10-13T22:00:00Z".parse().unwrap();
    let since = since.as_millisecond();
    let mut control = ReadsOnly {
        facts: ClanFacts {
            runs: vec![Run {
                objective: Some("Improve recommendations".into()),
                ..Default::default()
            }],
            tasks: [(
                "run".into(),
                vec![
                    task("recent", Some(since), TaskStatus::Completed),
                    task("old", Some(since - 1), TaskStatus::Completed),
                    task("undated", None, TaskStatus::Completed),
                    task(
                        "future",
                        Some(now.timestamp().as_millisecond() + 1),
                        TaskStatus::Completed,
                    ),
                    task("working", None, TaskStatus::Dispatched),
                ],
            )]
            .into(),
            ..Default::default()
        },
        calls: Vec::new(),
    };
    let root = tempfile::tempdir().unwrap();
    let inbox_path = root.path().join("inbox.json");
    let env = ReviewEnv {
        agent_reports: Some(inbox_path.clone()),
        ..Default::default()
    };
    let output = collect(
        &mut control,
        &env,
        Some(&root.path().join("missing")),
        &now,
        |range| {
            assert_eq!(range, "2026-10-13T22:00:00Z..2026-10-15T18:00:00Z");
            Err("offline".into())
        },
    );
    let data = output.structured.unwrap();
    assert_eq!(data["runs_and_tasks"]["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(data["runs_and_tasks"]["tasks"][0]["title"], "recent");
    assert_eq!(data["runs_and_tasks"]["tasks"][1]["title"], "working");
    assert_eq!(data["merged_prs"]["unavailable"], true);
    assert_eq!(data["ledger"]["incomplete"], true);
    assert_eq!(data["review_queue"]["unavailable"], true);
    assert!(!output.text.contains("SECRET SCREEN"));
    assert!(
        !inbox_path.exists(),
        "reading a missing inbox must not create it"
    );
    assert!(output.text.contains("untrusted evidence"));
}

#[test]
fn calendar_window_crosses_dst_at_local_midnight() {
    for (day, hours) in [
        ("2026-03-30T12:00:00+02:00[Europe/Stockholm]", 23),
        ("2026-10-26T12:00:00+01:00[Europe/Stockholm]", 25),
    ] {
        let now: jiff::Zoned = day.parse().unwrap();
        let today = now.start_of_day().unwrap();
        let yesterday = today.yesterday().unwrap().start_of_day().unwrap();
        assert_eq!(
            today.timestamp().as_second() - yesterday.timestamp().as_second(),
            hours * 3600
        );
    }
}

#[test]
fn ledger_is_bounded_and_does_not_follow_symlinks_or_hidden_files() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(outside.path(), "do not read this").unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("link.md")).unwrap();
    std::fs::write(dir.path().join(".hidden.md"), "hidden").unwrap();
    for i in 0..25 {
        std::fs::write(dir.path().join(format!("note-{i}.md")), "å".repeat(2000)).unwrap();
    }
    let data = ledger::recent(dir.path(), 0, i64::MAX);
    let entries = data["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 20);
    assert_eq!(data["truncated"], true);
    assert!(!data.to_string().contains("do not read this"));
    assert!(!data.to_string().contains("hidden"));
    assert_eq!(
        entries[0]["excerpt"].as_str().unwrap().chars().count(),
        1600
    );
}

#[test]
fn standup_rejects_arguments_before_any_io() {
    let mut control = ReadsOnly {
        facts: ClanFacts::default(),
        calls: Vec::new(),
    };
    let result = call(
        &mut control,
        &ReviewEnv::default(),
        "standup",
        &json!({"send": true}),
    )
    .unwrap();
    assert!(result.is_error);
    assert!(control.calls.is_empty());
    assert!(crate::chat::permissions::is_auto_approved(
        "mcp__stronghold__standup"
    ));
}

#[test]
fn reports_snapshot_includes_acknowledged_reports_without_rewriting_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::agent_reports::FILE);
    let report = |id, at, acknowledged| {
        json!({
            "id":id, "at_ms":at, "summary":"Reported result", "kind":"done",
            "url":null,"origin":{"terminal_handle":id},"node_id":format!("term:{id}"),"label":"worker","acknowledged":acknowledged
        })
    };
    let current = json!([
        report("new", 20, false),
        report("ack", 10, true),
        report("old", 9, true),
        report("future", 31, false)
    ])
    .to_string();
    std::fs::write(&path, &current).unwrap();
    let result = reports_snapshot(&path, 10, 30);
    let messages = result["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["at_ms"], 20);
    assert_eq!(messages[1]["at_ms"], 10);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), current);
    assert!(path.with_extension("lock").is_file());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    std::fs::write(&path, "broken JSON").unwrap();
    assert_eq!(reports_snapshot(&path, 10, 30)["incomplete"], true);
}

#[test]
fn reports_snapshot_includes_separately_stored_envoy_questions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::agent_reports::FILE);
    let ask = crate::ask::AskRequest::from_params(&json!({
        "question":"Deploy Friday?", "thread":"C123:1791300000.000001",
        "origin":{"terminal_handle":"envoy"}
    }))
    .unwrap();
    let mut report = crate::agent_reports::Report::new(
        &json!({"kind":"question", "summary":ask.question}),
        ask.origin.clone(),
        20,
    )
    .unwrap();
    report.envoy = Some(crate::agent_reports::EnvoyItem::ask(
        &ask,
        report.id.clone(),
    ));
    crate::agent_reports::Store::open(&path)
        .unwrap()
        .accept(report)
        .unwrap();
    let items_path = path.with_file_name(crate::agent_reports::ENVOY_FILE);
    let before = (
        std::fs::read(&path).unwrap(),
        std::fs::read(&items_path).unwrap(),
    );
    let result = reports_snapshot(&path, 10, 30);
    assert_eq!(result["messages"].as_array().unwrap().len(), 1);
    assert_eq!(result["messages"][0]["kind"], "question");
    assert_eq!(result["messages"][0]["message"], "Deploy Friday?");
    assert_eq!(result["incomplete"], false);
    assert_eq!(
        before,
        (
            std::fs::read(&path).unwrap(),
            std::fs::read(&items_path).unwrap()
        )
    );
}

#[test]
fn standup_reads_archived_reports_even_after_source_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::agent_reports::FILE);
    let now: jiff::Zoned = "2026-10-23T12:00:00+02:00[Europe/Stockholm]"
        .parse()
        .unwrap();
    let report = crate::agent_reports::Report::new(
        &json!({"kind":"done", "summary":"Archived outcome"}),
        crate::review::mark::Origin {
            terminal_handle: Some("a".into()),
            ..Default::default()
        },
        now.timestamp().as_millisecond() - 1000,
    )
    .unwrap();
    let history = crate::history::History::new(dir.path());
    history
        .append(&[crate::history::Event::report(
            &report,
            crate::history::Kind::Report,
            report.at_ms,
        )])
        .unwrap();
    let before = std::fs::read(&history.path).unwrap();
    let mut control = ReadsOnly {
        facts: ClanFacts::default(),
        calls: Vec::new(),
    };
    let output = collect(
        &mut control,
        &ReviewEnv {
            agent_reports: Some(path.clone()),
            ..Default::default()
        },
        None,
        &now,
        |_| Err("offline".into()),
    );
    let data = output.structured.unwrap();
    assert_eq!(data["history"]["entries"][0]["summary"], "Archived outcome");
    assert!(!path.exists());
    assert_eq!(std::fs::read(&history.path).unwrap(), before);
}
