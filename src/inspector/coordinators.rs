//! Deterministic, read-only checks of abandoned Orca runs, before any model launch.

use crate::{clan::ClanData, orca::TaskStatus};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub run_id: String,
    pub objective: String,
    pub coordinator: String,
    pub terminal_state: String,
    pub open_tasks: Vec<(String, String)>,
    pub failed_tasks: Vec<String>,
    pub waiting_messages: Vec<String>,
}
impl Finding {
    pub fn summary(&self) -> String {
        format!(
            "Dead coordinator: run {} ({}) — {} is {}; {} open tasks, {} failed tasks, {} waiting messages. Flag only; nothing restarted or closed.",
            self.run_id,
            self.objective,
            self.coordinator,
            self.terminal_state,
            self.open_tasks.len(),
            self.failed_tasks.len(),
            self.waiting_messages.len()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Liveness {
    Live,
    Dead(&'static str),
    Unknown,
}

fn terminal_state(data: &ClanData, handle: &str) -> Liveness {
    use crate::orca::processes::AgentProcess;
    let Some(terminal) = data.terminal(handle) else {
        return Liveness::Dead("gone");
    };
    match terminal.agent_process {
        AgentProcess::Running { .. } => Liveness::Live,
        AgentProcess::Absent => Liveness::Dead("without an agent process"),
        // Metadata and preview can outlive an agent or disappear while it runs. They
        // cannot prove death; process evidence also handles multiline/powerlevel prompts.
        AgentProcess::Unknown => Liveness::Unknown,
    }
}

type History = BTreeMap<String, Finding>;

/// Retain receipts for runs with incomplete polls; clear resolved ones so a later death is new.
fn evaluate(data: &ClanData, previous: &History, now: i64) -> (Vec<Finding>, History) {
    let mut next = previous.clone();
    let mut findings = vec![];
    if data
        .terminals_polled_at_ms
        .is_none_or(|t| now.saturating_sub(t) > 30_000)
        || data.errors.iter().any(|e| {
            ["terminal list", "run list", "worker list", "inbox"]
                .iter()
                .any(|p| e.starts_with(p))
        })
    {
        return (findings, next);
    }
    let active = crate::poller::active_run_ids(
        &data.runs,
        &data.workers,
        &data.terminals,
        now,
        crate::poller::ACTIVE_RUN_WINDOW,
    );
    next.retain(|id, _| active.contains(id));
    for run in data.runs.iter().filter(|r| active.contains(&r.id)) {
        if data
            .errors
            .iter()
            .any(|e| e.starts_with(&format!("task list for {}:", run.id)))
        {
            continue;
        }
        let Some(tasks) = data.tasks.get(&run.id) else {
            continue;
        };
        let Some(handle) = run.coordinator_handle.as_deref() else {
            continue;
        };
        let state = match terminal_state(data, handle) {
            Liveness::Unknown => continue,
            Liveness::Live => {
                next.remove(&run.id);
                continue;
            }
            Liveness::Dead(state) => state,
        };
        next.remove(&run.id);
        let mut finding = Finding {
            run_id: run.id.clone(),
            objective: run.objective.clone().unwrap_or_default(),
            coordinator: handle.into(),
            terminal_state: state.into(),
            open_tasks: vec![],
            failed_tasks: vec![],
            waiting_messages: vec![],
        };
        for task in tasks {
            match task.status {
                TaskStatus::Completed | TaskStatus::Other(_) => {}
                TaskStatus::Failed => finding.failed_tasks.push(task.id.clone()),
                TaskStatus::Pending
                | TaskStatus::Ready
                | TaskStatus::Dispatched
                | TaskStatus::Blocked => finding
                    .open_tasks
                    .push((task.id.clone(), task.status.to_string())),
            }
        }
        let run_address = format!("run:{}", run.id);
        finding.waiting_messages = data.inbox.iter().filter(|m| {
            m.run_id.as_deref() == Some(run.id.as_str())
                && matches!(m.to_handle.as_deref(), Some(to) if to == handle || to == run_address)
                && (!m.read || m.delivered_at.is_none())
        }).map(|m| m.id.clone()).collect();
        finding.open_tasks.sort();
        finding.failed_tasks.sort();
        finding.waiting_messages.sort();
        finding.waiting_messages.dedup();
        if finding.open_tasks.is_empty()
            && finding.failed_tasks.is_empty()
            && finding.waiting_messages.is_empty()
        {
            continue;
        }
        next.insert(run.id.clone(), finding.clone());
        findings.push(finding);
    }
    (findings, next)
}

/// Runs in the launcher thread even on an unchanged/no-model pass, identically in both modes.
pub fn inspect(root: &Path, data: &ClanData, now: i64) -> Result<Vec<Finding>> {
    let path = root.join("coordinators.json");
    let previous: History = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => History::new(),
        Err(e) => return Err(e.into()),
    };
    let (findings, next) = evaluate(data, &previous, now);
    let warnings = findings
        .iter()
        .filter(|f| previous.get(&f.run_id) != Some(*f))
        .map(Finding::summary)
        .collect();
    let report = super::report::Report {
        pass_id: format!("coordinators-{}", crate::chat::session::new_uuid()),
        at_ms: now,
        summary: if findings.is_empty() {
            "Coordinator check: no confirmed dead coordinator in available poll data".into()
        } else {
            findings
                .iter()
                .map(Finding::summary)
                .collect::<Vec<_>>()
                .join("\n")
        },
        applied: 0,
        warnings,
    };
    super::report::append(&root.join("runs.jsonl"), &report)?;
    // The log records every pass, but only new findings need a UI receipt.
    if !report.warnings.is_empty() {
        crate::lorekeeper::write_json(&super::report::path(root, &report.pass_id), &report)?;
    }
    if next != previous {
        crate::lorekeeper::write_json(&path, &next)?;
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::{AgentIdentity, Terminal};
    use serde_json::json;
    fn data() -> ClanData {
        ClanData {
            terminals_polled_at_ms: Some(100),
            runs: vec![serde_json::from_value(json!({"id":"r", "objective":"Build", "coordinator_handle":"c", "updated_at":100})).unwrap()],
            tasks: BTreeMap::from([("r".into(), vec![serde_json::from_value(json!({"id":"t", "status":"ready"})).unwrap()])]),
            ..Default::default()
        }
    }
    #[test]
    fn live_coordinator_is_not_flagged_but_gone_or_bare_shell_is() {
        let mut d = data();
        assert_eq!(evaluate(&d, &History::new(), 100).0.len(), 1);
        d.terminals.push(Terminal {
            handle: "c".into(),
            agent_identity: Some(AgentIdentity::Claude),
            preview: Some("❯".into()),
            ..Default::default()
        });
        assert!(evaluate(&d, &History::new(), 100).0.is_empty());
        d.terminals[0].agent_identity = Some(AgentIdentity::Codex);
        d.terminals[0].preview = Some("› Explain the code".into());
        assert!(evaluate(&d, &History::new(), 100).0.is_empty());
        d.terminals[0].preview = Some("Context left until auto-compact: 13%".into());
        assert!(evaluate(&d, &History::new(), 100).0.is_empty());
        d.terminals[0].preview = Some("user@host repo %".into());
        d.terminals[0].agent_process = crate::orca::processes::AgentProcess::Absent;
        assert_eq!(evaluate(&d, &History::new(), 100).0.len(), 1);
        d.terminals[0].agent_identity = None;
        d.terminals[0].preview = None;
        d.terminals[0].agent_process = crate::orca::processes::AgentProcess::Unknown;
        assert!(
            evaluate(&d, &History::new(), 100).0.is_empty(),
            "missing metadata is not proof"
        );
    }
    #[test]
    fn long_powerlevel_and_multiline_prompts_with_no_agent_are_dead() {
        for preview in [
            "~/repo main ✔  2h13m",
            "~/repo main ✔  7d1h",
            "~/repo main ✔  2h13m\n❯",
        ] {
            let mut d = data();
            d.terminals.push(Terminal {
                handle: "c".into(),
                preview: Some(preview.into()),
                agent_process: crate::orca::processes::AgentProcess::Absent,
                ..Default::default()
            });
            assert_eq!(evaluate(&d, &History::new(), 100).0.len(), 1, "{preview}");
        }
    }

    #[test]
    fn unknown_liveness_keeps_dedupe_until_evidence_returns() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = data();
        inspect(dir.path(), &d, 100).unwrap();
        let mut watch = super::super::report::Watch::new(dir.path().into());
        assert_eq!(watch.poll().unwrap().len(), 1);
        d.terminals.push(Terminal {
            handle: "c".into(),
            ..Default::default()
        });
        inspect(dir.path(), &d, 101).unwrap();
        assert!(watch.poll().unwrap().is_empty());
        d.terminals.clear();
        inspect(dir.path(), &d, 102).unwrap();
        assert!(watch.poll().unwrap().is_empty());
    }

    #[test]
    fn archived_tasks_are_not_open_and_quiet_checks_create_no_report_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = data();
        d.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Other("archived".into());
        for now in [100, 101] {
            assert!(inspect(dir.path(), &d, now).unwrap().is_empty());
        }
        assert!(!dir.path().join("reports").exists());
        assert!(dir.path().join("runs.jsonl").exists());
    }

    #[test]
    fn process_evidence_overrides_stale_preview_and_identity() {
        use crate::orca::processes::AgentProcess;
        let mut d = data();
        d.terminals.push(Terminal {
            handle: "c".into(),
            preview: Some("user@host %".into()),
            orphaned: true,
            agent_process: AgentProcess::Running {
                agent: AgentIdentity::Codex,
                foreground: false,
            },
            ..Default::default()
        });
        assert!(evaluate(&d, &History::new(), 100).0.is_empty());
        d.terminals[0].agent_process = AgentProcess::Absent;
        d.terminals[0].preview = Some("›".into());
        d.terminals[0].agent_identity = Some(AgentIdentity::Codex);
        assert_eq!(evaluate(&d, &History::new(), 100).0.len(), 1);
    }
    #[test]
    fn done_tasks_without_messages_are_quiet_but_failed_tasks_or_waiting_messages_flag() {
        let mut d = data();
        d.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Completed;
        assert!(evaluate(&d, &History::new(), 100).0.is_empty());
        d.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Failed;
        assert_eq!(evaluate(&d, &History::new(), 100).0[0].failed_tasks, ["t"]);
        d.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Completed;
        d.inbox.push(
            serde_json::from_value(json!({"id":"m", "run_id":"r", "to_handle":"c", "read":false}))
                .unwrap(),
        );
        assert_eq!(
            evaluate(&d, &History::new(), 100).0[0].waiting_messages,
            ["m"]
        );
        d.inbox[0].to_handle = Some("worker".into());
        assert!(evaluate(&d, &History::new(), 100).0.is_empty());
        d.inbox[0].to_handle = Some("run:r".into());
        d.inbox[0].read = true;
        d.inbox[0].delivered_at = Some(crate::orca::Timestamp::Millis(100));
        assert!(evaluate(&d, &History::new(), 100).0.is_empty());
    }
    #[test]
    fn same_facts_notify_once_across_restarts_and_changed_facts_notify_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = data();
        let mut watch = super::super::report::Watch::new(dir.path().into());
        inspect(dir.path(), &d, 100).unwrap();
        assert_eq!(watch.poll().unwrap()[0].warnings.len(), 1);
        inspect(dir.path(), &d, 101).unwrap();
        assert!(watch.poll().unwrap().is_empty());
        let mut watch = super::super::report::Watch::new(dir.path().into());
        d.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Failed;
        inspect(dir.path(), &d, 102).unwrap();
        assert_eq!(watch.poll().unwrap().len(), 1);
        d.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Completed;
        inspect(dir.path(), &d, 103).unwrap();
        assert!(watch.poll().unwrap().is_empty());
        d.tasks.get_mut("r").unwrap()[0].status = TaskStatus::Failed;
        inspect(dir.path(), &d, 104).unwrap();
        assert_eq!(watch.poll().unwrap().len(), 1);
    }
    #[test]
    fn failed_or_stale_polls_do_not_flag_or_forget_previous_facts() {
        let mut d = data();
        let (_, previous) = evaluate(&d, &History::new(), 100);
        d.errors.push("terminal list: unavailable".into());
        assert_eq!(evaluate(&d, &previous, 101), (vec![], previous.clone()));
        d.errors.clear();
        assert_eq!(evaluate(&d, &previous, 40_000), (vec![], previous));
    }
}
