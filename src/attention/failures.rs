//! One durable attention report per unresolved run, without a notification per task.

use std::{io, path::Path};

use crate::{
    agent_reports::{Report, Store},
    clan::ClanData,
    whip::rules::failures,
};

const FILE: &str = "failure-episodes.json";
pub(super) const NODE_PREFIX: &str = "run-failures:";

pub(super) fn refresh(
    store: &mut Store,
    directory: &Path,
    data: &ClanData,
    now: i64,
) -> io::Result<bool> {
    if !data.errors.is_empty() {
        return Ok(false);
    }
    let path = directory.join(FILE);
    let mut episodes: failures::Episodes = crate::envoy::inbox::load(&path)?;
    let before = episodes.clone();
    failures::reconcile(&mut episodes, data);
    if before != episodes {
        crate::envoy::inbox::save(&path, &episodes)?;
    }
    let mut changed = false;
    for report in &mut store.reports {
        if let Some(run) = report.node_id.strip_prefix(NODE_PREFIX)
            && !report.acknowledged
            && episodes.get(run).is_none_or(|e| e.key != report.id)
        {
            report.acknowledged = true;
            changed = true;
        }
    }
    for (run, episode) in episodes {
        let current = failures::for_run(data, &run);
        if current.is_empty() {
            continue;
        }
        let summary: String = failures::summary(&current).chars().take(500).collect();
        if let Some(report) = store.reports.iter_mut().find(|r| r.id == episode.key) {
            // Acknowledgement survives refresh and restart for the whole episode.
            if report.summary != summary {
                report.summary = summary;
                changed = true;
            }
            continue;
        }
        if !current
            .iter()
            .any(|f| f.overdue(now, failures::ATTENTION_AFTER_MS))
        {
            continue;
        }
        let node_id = format!("{NODE_PREFIX}{run}");
        store.reports.retain(|r| r.node_id != node_id);
        store.reports.push(Report {
            id: episode.key,
            at_ms: now,
            kind: "blocked".into(),
            summary,
            url: None,
            action: None,
            action_type: None,
            snoozed_until_ms: None,
            origin: Default::default(),
            node_id,
            label: data
                .run(&run)
                .and_then(|r| r.objective.clone())
                .unwrap_or(run),
            acknowledged: false,
            from_ask: false,
            agent_inputs: Vec::new(),
            envoy: None,
        });
        changed = true;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_run_report_survives_restart_dismissal_and_partial_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::agent_reports::FILE);
        let mut data = ClanData::default();
        data.runs
            .push(serde_json::from_value(json!({"id":"r", "objective":"Fix checkout"})).unwrap());
        data.tasks.insert(
            "r".into(),
            ["a", "b"]
                .into_iter()
                .map(|id| {
                    serde_json::from_value(json!({
                        "id":id, "status":"failed", "completed_at":1000, "result":"tests failed"
                    }))
                    .unwrap()
                })
                .collect(),
        );
        let hour = failures::ATTENTION_AFTER_MS;
        let mut store = Store::open(&path).unwrap();
        assert!(!refresh(&mut store, dir.path(), &data, hour).unwrap());
        assert!(refresh(&mut store, dir.path(), &data, hour + 1000).unwrap());
        assert_eq!(store.reports.len(), 1);
        assert!(store.reports[0].summary.starts_with("2 failed"));
        store.save().unwrap();
        let id = store.reports[0].id.clone();
        store.acknowledge(&id).unwrap();
        drop(store);
        let mut store = Store::open(&path).unwrap();
        data.tasks.get_mut("r").unwrap()[0].status = crate::orca::TaskStatus::Dispatched;
        refresh(&mut store, dir.path(), &data, hour * 2).unwrap();
        assert_eq!(store.reports.len(), 1);
        assert_eq!(store.reports[0].id, id);
        assert!(store.reports[0].acknowledged);
        data.tasks.get_mut("r").unwrap()[1].status = crate::orca::TaskStatus::Completed;
        refresh(&mut store, dir.path(), &data, hour * 2).unwrap();
        data.tasks.get_mut("r").unwrap()[0].status = crate::orca::TaskStatus::Failed;
        data.tasks.get_mut("r").unwrap()[0].completed_at =
            Some(crate::orca::Timestamp::Millis(hour * 2));
        refresh(&mut store, dir.path(), &data, hour * 3).unwrap();
        assert_eq!(store.reports.len(), 1);
        assert_ne!(store.reports[0].id, id);
        assert!(!store.reports[0].acknowledged);
        data.tasks.get_mut("r").unwrap()[0].status = crate::orca::TaskStatus::Completed;
        refresh(&mut store, dir.path(), &data, hour * 4).unwrap();
        assert!(store.reports[0].acknowledged);
    }
}
