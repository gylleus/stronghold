use super::*;
use serde_json::json;

fn clan() -> ClanData {
    let mut data = ClanData::default();
    data.runs
        .push(serde_json::from_value(json!({"id":"r"})).unwrap());
    data.tasks.insert(
        "r".into(),
        vec![
            serde_json::from_value(json!({
                "id":"t", "run_id":"r", "status":"failed", "dispatch_id":"d",
                "completed_at":1000, "display_name":"Checkout", "result":{"error":"Build failed"}
            }))
            .unwrap(),
        ],
    );
    data.workers.push(serde_json::from_value(json!({
        "dispatchId":"d", "taskId":"t", "runId":"r", "agentTerminalHandle":"w", "dispatchStatus":"failed"
    })).unwrap());
    data.terminals.push(crate::orca::Terminal {
        handle: "w".into(),
        preview: Some("error: missing import".into()),
        ..Default::default()
    });
    data
}

#[test]
fn failures_have_reasons_output_and_exact_age_thresholds() {
    let data = clan();
    let failures = for_run(&data, "r");
    assert_eq!(failures.len(), 1);
    let f = &failures[0];
    assert_eq!(f.reason, "Build failed");
    assert_eq!(f.last_output.as_deref(), Some("error: missing import"));
    assert!(!f.overdue(1000 + DIGEST_AFTER_MS - 1, DIGEST_AFTER_MS));
    assert!(f.overdue(1000 + DIGEST_AFTER_MS, DIGEST_AFTER_MS));
    assert!(!f.overdue(1000 + ATTENTION_AFTER_MS - 1, ATTENTION_AFTER_MS));
    assert!(f.overdue(1000 + ATTENTION_AFTER_MS, ATTENTION_AFTER_MS));
}

#[test]
fn revived_and_retried_tasks_are_not_failures() {
    let mut data = clan();
    data.tasks.get_mut("r").unwrap()[0].result = None;
    data.terminals[0].last_output_at =
        Some(Timestamp::Millis(1000 + crate::clan::REVIVAL_GRACE_MS + 1));
    assert!(for_run(&data, "r").is_empty());
    data.terminals[0].last_output_at = None;
    data.workers[0].dispatch_id = "retry".into();
    data.workers[0].dispatch_status = Some(DispatchStatus::Dispatched);
    assert!(for_run(&data, "r").is_empty());
    data.workers.clear();
    data.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Ready;
    assert!(for_run(&data, "r").is_empty());
}

#[test]
fn episodes_survive_partial_retry_chatter_missing_polls_and_new_failures() {
    let mut data = clan();
    let mut other = data.tasks["r"][0].clone();
    other.id = "other".into();
    data.tasks.get_mut("r").unwrap().push(other);
    let mut episodes = Episodes::new();
    reconcile(&mut episodes, &data);
    let key = episodes["r"].key.clone();
    data.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Completed;
    reconcile(&mut episodes, &data);
    assert_eq!(episodes["r"].key, key);
    let tasks = data.tasks.remove("r").unwrap();
    reconcile(&mut episodes, &data);
    assert_eq!(episodes["r"].key, key);
    data.tasks.insert("r".into(), tasks);
    data.tasks.get_mut("r").unwrap()[1].dispatch_id = Some("new-attempt".into());
    data.errors.push("failed poll".into());
    reconcile(&mut episodes, &data);
    assert_eq!(episodes["r"].key, key);
    data.errors.clear();
    reconcile(&mut episodes, &data);
    assert_ne!(episodes["r"].key, key);
    data.tasks.get_mut("r").unwrap().clear();
    reconcile(&mut episodes, &data);
    assert!(episodes.is_empty());
}

#[test]
fn missing_timestamp_is_visible_but_never_guessed_old() {
    let mut data = clan();
    data.tasks.get_mut("r").unwrap()[0].completed_at = None;
    let failures = for_run(&data, "r");
    assert_eq!(failures.len(), 1);
    assert!(!failures[0].overdue(i64::MAX, DIGEST_AFTER_MS));
}

#[test]
fn reused_terminal_output_is_not_attributed_to_an_old_failure() {
    let mut data = clan();
    let mut later = data.workers[0].clone();
    later.dispatch_id = "later".into();
    later.task_id = Some("another-task".into());
    later.dispatch_status = Some(DispatchStatus::Completed);
    data.workers.push(later);
    let failures = for_run(&data, "r");
    assert_eq!(failures.len(), 1);
    assert!(failures[0].last_output.is_none());
}
