use stronghold::orca::{OrcaClient, OutgoingMessage, TaskStatus, commands, gates, spawn};

const RUNS: &[u8] = include_bytes!("fixtures/orca/1.4.287/run_list.full.json");
const TASKS: &[u8] = include_bytes!("fixtures/orca/1.4.287/task_list.full.json");

#[test]
fn parsed_orchestration_records_request_full_output() {
    let start = spawn::WorkerStart {
        task_id: "task_1".into(),
        run_id: "run_1".into(),
        coordinator: "term_1".into(),
        placement: spawn::WorkerPlacement::Terminal {
            worktree_id: "tree_1".into(),
            handle: "term_2".into(),
        },
        agent: "codex".into(),
        model: None,
        effort: None,
        timeout_ms: None,
    };
    for args in [
        commands::run_list_args(),
        commands::worker_list_args(None),
        commands::worker_list_args(Some("run_1")),
        commands::worker_stop_args("dispatch_1"),
        commands::task_list_args("run_1"),
        commands::inbox_args(Some(1000), None),
        commands::orchestration_send_args(&OutgoingMessage::default()),
        gates::gate_list_args("run_1"),
        gates::gate_resolve_args("gate_1", "Approved", "term_1"),
        spawn::task_create_args("run_1", "term_1", "spec", None, None),
        spawn::worker_start_args(&start),
    ] {
        assert_eq!(
            args.iter().filter(|arg| *arg == "--full").count(),
            1,
            "{} needs the full record",
            args.join(" ")
        );
    }
}

#[test]
fn full_1_4_287_records_restore_run_and_task_fields() {
    let runs = commands::parse_run_list(RUNS).unwrap();
    let run = &runs[0];
    assert_eq!(run.id, "run_11a8c311b758");
    assert_eq!(
        run.coordinator_handle.as_deref(),
        Some("term_4c0a0e1a-a0a0-41d1-aa75-aa47d5a6a797")
    );
    assert!(run.consumer_generation.is_some());
    assert!(run.created_at.as_ref().unwrap().epoch_ms().is_some());
    assert!(run.updated_at.as_ref().unwrap().epoch_ms().is_some());

    let tasks = commands::parse_task_list(TASKS).unwrap();
    let task = &tasks[0];
    assert_eq!(task.id, "task_b630b4973612");
    assert_eq!(task.run_id.as_deref(), Some("run_de6b5d03cf99"));
    assert_eq!(task.task_title.as_deref(), Some("Full task fixture"));
    assert_eq!(task.label(), "Fixture worker");
    assert_eq!(task.spec.as_deref(), Some("Read the full task record."));
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.deps.is_empty());
    assert_eq!(task.parsed_result().unwrap()["outcome"], "succeeded");
    assert_eq!(
        task.created_by_terminal_handle.as_deref(),
        Some("term_db61e6f9-0aa5-4daa-96b3-f09de11e3424")
    );
    assert!(task.created_by_pane_key.is_some());
    assert!(task.created_at.as_ref().unwrap().epoch_ms().is_some());
    assert!(task.completed_at.as_ref().unwrap().epoch_ms().is_some());
    // This runtime's completed tasks omit these optional fields even in full mode.
    assert!(task.assignee_handle.is_none());
    assert!(task.dispatch_id.is_none());
}

#[test]
fn full_1_4_287_workers_restore_terminal_and_resource_fields() {
    let list = commands::parse_worker_list(include_bytes!(
        "fixtures/orca/1.4.287/worker_list.full.json"
    ))
    .unwrap();
    let worker = &list.workers[0];
    assert_eq!(worker.dispatch_id, "ctx_d9cb97fa17bf");
    assert_eq!(worker.task_id.as_deref(), Some("task_f16bbc628f7c"));
    assert_eq!(worker.run_id.as_deref(), Some("run_de6b5d03cf99"));
    assert_eq!(
        worker.worker_state,
        Some(stronghold::orca::WorkerState::Succeeded)
    );
    assert_eq!(
        worker.dispatch_status,
        Some(stronghold::orca::DispatchStatus::Completed)
    );
    assert_eq!(
        worker.terminal_state,
        Some(stronghold::orca::WorkerTerminalState::Retained)
    );
    assert_eq!(
        worker.agent_terminal_handle.as_deref(),
        Some("term_99674984-0591-4549-a241-cffccf87ba7c")
    );
    let resource = worker.resource.as_ref().unwrap();
    assert_eq!(resource.terminal_handle, worker.agent_terminal_handle);
    assert_eq!(resource.ownership_state.as_deref(), Some("external"));
    assert_eq!(resource.release_state.as_deref(), Some("not_requested"));
    assert_eq!(
        resource.retained_reason.as_deref(),
        Some("external_terminal")
    );
    assert_eq!(
        resource.owner_dispatch_id.as_deref(),
        Some(worker.dispatch_id.as_str())
    );
    assert!(!list.counts.is_empty());
}

#[cfg(unix)]
#[test]
fn client_requests_full_records_from_cli() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        ("run-list.full", RUNS),
        ("task-list.full", TASKS),
        (
            "run-list.concise",
            include_bytes!("fixtures/orca/1.4.287/run_list.concise.json").as_slice(),
        ),
        (
            "task-list.concise",
            include_bytes!("fixtures/orca/1.4.287/task_list.concise.json").as_slice(),
        ),
    ] {
        std::fs::write(dir.path().join(name), bytes).unwrap();
    }
    let binary = dir.path().join("orca");
    std::fs::write(
        &binary,
        r#"#!/bin/sh
mode=concise
for arg in "$@"; do
    if [ "$arg" = --full ]; then mode=full; fi
done
cat "$(dirname "$0")/$2.$mode"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let client = OrcaClient::with_binary(binary);
    assert!(client.run_list().unwrap()[0].coordinator_handle.is_some());
    let tasks = client.task_list("run_de6b5d03cf99").unwrap();
    assert_eq!(tasks[0].label(), "Fixture worker");
    assert_eq!(tasks[0].parsed_result().unwrap()["outcome"], "succeeded");
}

#[cfg(unix)]
#[test]
fn client_preserves_uncertain_stop_receipt_on_nonzero_exit() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let full = include_bytes!("fixtures/orca/worker_stop_unknown.json");
    let mut concise: serde_json::Value = serde_json::from_slice(full).unwrap();
    concise["ok"] = false.into();
    std::fs::write(dir.path().join("full"), full).unwrap();
    std::fs::write(dir.path().join("concise"), concise.to_string()).unwrap();
    let binary = dir.path().join("orca");
    std::fs::write(
        &binary,
        r#"#!/bin/sh
mode=concise
for arg in "$@"; do
    if [ "$arg" = --full ]; then mode=full; fi
done
cat "$(dirname "$0")/$mode"
exit 1
"#,
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let stop = OrcaClient::with_binary(binary)
        .worker_stop("dispatch_1")
        .unwrap();
    assert!(stop.outcome_unknown());
    assert_eq!(
        stop.process_action.as_deref(),
        Some("closed_agent_terminal")
    );
    assert_eq!(
        stop.last_error.as_deref(),
        Some("The agent terminal was closed but its PTY may still be live.")
    );
}

#[test]
#[ignore = "needs live Orca; reads run-list and task-list only"]
fn live_full_records() {
    let client = OrcaClient::new();
    let runs = client.run_list().expect("run-list");
    let mut coordinators = 0;
    let mut task_count = 0;
    for run in &runs {
        if let Some(handle) = &run.coordinator_handle {
            coordinators += 1;
            println!("{} → {handle}", run.id);
        }
        let tasks = client.task_list(&run.id).expect("task-list");
        for task in &tasks {
            assert_eq!(task.run_id.as_deref(), Some(run.id.as_str()));
            assert!(task.task_title.is_some() || task.spec.is_some());
        }
        task_count += tasks.len();
        if !tasks.is_empty() {
            println!(
                "  {} tasks: run_id={}, title={}, spec={}, result={}",
                tasks.len(),
                tasks.iter().filter(|t| t.run_id.is_some()).count(),
                tasks.iter().filter(|t| t.task_title.is_some()).count(),
                tasks.iter().filter(|t| t.spec.is_some()).count(),
                tasks.iter().filter(|t| t.result.is_some()).count(),
            );
        }
    }
    assert!(coordinators > 0, "no coordinator handles returned");
    assert!(task_count > 0, "no tasks available to verify");
    println!(
        "{} runs, {coordinators} coordinators, {task_count} tasks",
        runs.len()
    );
    println!("— Ylva Fullview, Karl's AI agent");
}
