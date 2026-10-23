//! Unretried failures, shared by the forwarder, run cards and Karl's attention queue.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    clan::ClanData,
    orca::{DispatchStatus, TaskStatus, Timestamp},
};

pub const DIGEST_AFTER_MS: i64 = 15 * 60_000;
pub const ATTENTION_AFTER_MS: i64 = 60 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub attempt: String,
    pub task_id: String,
    pub label: String,
    pub reason: String,
    pub last_output: Option<String>,
    pub failed_at_ms: Option<i64>,
}

impl Failure {
    pub fn overdue(&self, now_ms: i64, age_ms: i64) -> bool {
        self.failed_at_ms
            .is_some_and(|at| now_ms.saturating_sub(at) >= age_ms)
    }
}

/// A retry changes task status/dispatch. A new live dispatch also wins over a stale failed
/// task row. Chatter from the coordinator is deliberately not evidence of handling a failure.
pub fn for_run(data: &ClanData, run: &str) -> Vec<Failure> {
    data.tasks
        .get(run)
        .into_iter()
        .flatten()
        .filter_map(|task| {
            if task.status != TaskStatus::Failed || data.alive_after_failure(task, None).is_some() {
                return None;
            }
            if data.workers.iter().any(|w| {
                w.run_id.as_deref() == Some(run)
                    && w.task_id.as_deref() == Some(&task.id)
                    && w.dispatch_status == Some(DispatchStatus::Dispatched)
                    && task
                        .dispatch_id
                        .as_deref()
                        .is_some_and(|id| id != w.dispatch_id)
            }) {
                return None;
            }
            let failed_at_ms = task.completed_at.as_ref().and_then(Timestamp::epoch_ms);
            let worker = data.workers.iter().find(|w| {
                w.run_id.as_deref() == Some(run)
                    && w.task_id.as_deref() == Some(&task.id)
                    && task
                        .dispatch_id
                        .as_deref()
                        .is_none_or(|id| id == w.dispatch_id)
            });
            let handle = worker
                .and_then(|w| w.agent_terminal_handle.as_deref())
                .or(task.assignee_handle.as_deref());
            // A terminal reused by another dispatch no longer shows this attempt's output.
            let reused = handle.is_some_and(|h| {
                data.workers.iter().any(|w| {
                    w.agent_terminal_handle.as_deref() == Some(h)
                        && w.dispatch_status == Some(DispatchStatus::Dispatched)
                        && w.task_id.as_deref() != Some(&task.id)
                })
            });
            let last_output = (!reused)
                .then(|| {
                    handle
                        .and_then(|h| data.terminal(h))
                        .and_then(|t| t.preview.clone())
                })
                .flatten();
            let reason = task
                .parsed_result()
                .and_then(|v| {
                    v.as_str().map(str::to_owned).or_else(|| {
                        ["reason", "error", "message", "summary"]
                            .into_iter()
                            .find_map(|key| v.get(key).and_then(|v| v.as_str()).map(str::to_owned))
                    })
                })
                .or_else(|| task.result.clone())
                .filter(|s| !s.trim().is_empty() && s != "null")
                .or_else(|| {
                    data.inbox
                        .iter()
                        .find(|m| {
                            m.run_id.as_deref() == Some(run)
                                && m.parsed_payload().is_some_and(|p| {
                                    p.task_id.as_deref() == Some(&task.id)
                                        && p.outcome.as_deref() == Some("failed")
                                        && p.dispatch_id == task.dispatch_id
                                })
                        })
                        .and_then(|m| m.body.clone().or(m.subject.clone()))
                })
                .unwrap_or_else(|| "No failure reason recorded".into());
            Some(Failure {
                attempt: serde_json::to_string(&(&task.id, &task.dispatch_id, failed_at_ms))
                    .unwrap(),
                task_id: task.id.clone(),
                label: task.label().to_owned(),
                reason,
                last_output,
                failed_at_ms,
            })
        })
        .collect()
}

pub fn summary(failures: &[Failure]) -> String {
    let reasons: Vec<_> = failures
        .iter()
        .take(5)
        .map(|f| format!("{}: {}", one_line(&f.label, 80), one_line(&f.reason, 160)))
        .collect();
    let more = if failures.len() > 5 {
        format!("; and {} more", failures.len() - 5)
    } else {
        String::new()
    };
    format!(
        "{} failed, no retry: {}{more}",
        failures.len(),
        reasons.join("; ")
    )
}

fn one_line(s: &str, limit: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

/// An episode ends when no failed attempt overlaps the previous poll. Keeping the key while
/// some tasks are retried prevents one digest per task as a coordinator works through a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Episode {
    pub key: String,
    attempts: BTreeSet<String>,
}

pub type Episodes = BTreeMap<String, Episode>;

pub fn reconcile(episodes: &mut Episodes, data: &ClanData) {
    // Failed polls retain old data; they cannot establish or end an episode.
    if !data.errors.is_empty() {
        return;
    }
    episodes.retain(|run, _| data.run(run).is_some());
    for run in &data.runs {
        if !data.tasks.contains_key(&run.id) {
            continue;
        }
        let failures = for_run(data, &run.id);
        let attempts: BTreeSet<_> = failures.iter().map(|f| f.attempt.clone()).collect();
        if attempts.is_empty() {
            episodes.remove(&run.id);
            continue;
        }
        let previous = episodes.get(&run.id);
        let key = previous
            .filter(|e| !e.attempts.is_disjoint(&attempts))
            .map(|e| e.key.clone())
            .unwrap_or_else(|| format!("failed-run:{}:{}", run.id, attempts.first().unwrap()));
        episodes.insert(run.id.clone(), Episode { key, attempts });
    }
}

#[cfg(test)]
mod tests;
