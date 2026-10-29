//! Changed candidates, with fingerprints committed only after a completed pass.

use crate::model::{Node, NodeKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub handle: String,
    pub label: String,
    pub state: String,
    pub room: String,
    pub branch: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    pub worktree: Option<String>,
    pub reviews: Vec<Value>,
    pub reports: Vec<Value>,
    pub ask: Option<String>,
    pub screen: Vec<String>,
    pub transcript: Option<PathBuf>,
    #[serde(default)]
    pub prs: Vec<super::prs::Evidence>,
    #[serde(default)]
    pub git_refs: Vec<String>,
    #[serde(default)]
    pub pr_errors: Vec<String>,
}

pub fn eligible(node: &Node) -> bool {
    node.live
        && !node.is_parked()
        && node.terminal_handle.is_some()
        && node.dispatch_id.is_none()
        && node.task_id.is_none()
        && matches!(
            node.kind,
            NodeKind::Terminal | NodeKind::Coordinator | NodeKind::Attendant
        )
}

// FNV-1a is fixed across process and compiler versions; these are change detectors, not credentials.
fn digest(value: impl Serialize) -> String {
    let bytes = serde_json::to_vec(&value).expect("serializable fingerprint");
    let hash = bytes.iter().fold(0xcbf29ce484222325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

impl Candidate {
    pub fn fingerprint(&self) -> Vec<String> {
        let mut reviews = self.reviews.clone();
        for entry in &mut reviews {
            if let Some(status) = entry.get_mut("status").and_then(Value::as_object_mut) {
                status.remove("fetched_at_ms");
            }
            if let Some(entry) = entry.as_object_mut() {
                entry.remove("notified");
            }
        }
        vec![
            digest((&self.state, &self.room)),
            // Working tails contain spinners, token counters and elapsed timers.
            // State transitions still trigger inspection; preserve the raw tail in dossiers.
            digest(if self.state == "Working" {
                &[][..]
            } else {
                &self.screen
            }),
            digest((&self.branch, &self.head_sha, &reviews)),
            digest(
                self.prs
                    .iter()
                    .map(|p| {
                        (
                            &p.url,
                            p.in_review_queue,
                            p.status.as_ref().map(|s| (&s.state, &s.head_sha)),
                        )
                    })
                    .collect::<Vec<_>>(),
            ),
            digest((&self.reports, &self.ask)),
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inspected {
    pub fingerprint: Vec<String>,
    pub at_ms: i64,
}
pub type History = BTreeMap<String, Inspected>;

pub fn load(path: &Path) -> anyhow::Result<History> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(History::new()),
        Err(e) => Err(e.into()),
    }
}

pub fn select(candidates: Vec<Candidate>, history: &History, cap: usize) -> Vec<Candidate> {
    let mut changed: Vec<_> = candidates
        .into_iter()
        .filter_map(|c| {
            let fingerprint = c.fingerprint();
            let previous = history.get(&c.id);
            let changes = previous.map_or(fingerprint.len(), |p| {
                fingerprint
                    .iter()
                    .zip(&p.fingerprint)
                    .filter(|(a, b)| a != b)
                    .count()
            });
            (changes > 0).then_some((changes, previous.map_or(0, |p| p.at_ms), c))
        })
        .collect();
    changed.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.id.cmp(&b.2.id)));
    changed.into_iter().take(cap).map(|(_, _, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn candidate(id: &str) -> Candidate {
        Candidate {
            id: id.into(),
            handle: id.into(),
            label: id.into(),
            state: "Idle".into(),
            room: "Chamber".into(),
            branch: None,
            head_sha: None,
            worktree: None,
            reviews: vec![],
            reports: vec![],
            ask: None,
            screen: vec![],
            transcript: None,
            prs: vec![],
            git_refs: vec![],
            pr_errors: vec![],
        }
    }
    #[test]
    fn working_spinner_and_elapsed_churn_do_not_start_another_pass() {
        let mut c = candidate("a");
        c.state = "Working".into();
        c.screen = vec!["✢ Brewing… 12s · 300 tokens".into()];
        let fingerprint = c.fingerprint();
        let history = History::from([(
            c.id.clone(),
            Inspected {
                fingerprint: fingerprint.clone(),
                at_ms: 10,
            },
        )]);
        c.screen = vec!["✻ Brewing… 22s · 450 tokens".into()];
        assert_eq!(c.fingerprint(), fingerprint);
        assert!(select(vec![c.clone()], &history, 8).is_empty());
        c.state = "Idle".into();
        assert_eq!(select(vec![c], &history, 8).len(), 1);
    }
    #[test]
    fn unchanged_skipped_changed_ranked_and_capped() {
        let a = candidate("a");
        let b = candidate("b");
        let history = History::from([
            (
                a.id.clone(),
                Inspected {
                    fingerprint: a.fingerprint(),
                    at_ms: 20,
                },
            ),
            (
                b.id.clone(),
                Inspected {
                    fingerprint: b.fingerprint(),
                    at_ms: 10,
                },
            ),
        ]);
        assert!(select(vec![a.clone(), b.clone()], &history, 8).is_empty());
        let mut a = a;
        let mut b = b;
        a.ask = Some("Question?".into());
        b.ask = Some("Question?".into());
        assert_eq!(select(vec![a.clone(), b.clone()], &history, 1)[0].id, "b");
        a.screen.push("new output".into());
        assert_eq!(select(vec![a, b], &history, 1)[0].id, "a");
        assert!(select(vec![candidate("c")], &history, 0).is_empty());
    }
}

#[cfg(test)]
mod stability_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn review_poll_timestamps_do_not_trigger_another_pass_but_head_changes_do() {
        let mut c:Candidate=serde_json::from_value(json!({"id":"term:a","handle":"a","label":"A","state":"Working","room":"Storage","branch":"topic","worktree":"/repo","reviews":[{"notified":false,"status":{"fetched_at_ms":1,"head_sha":"abc"}}],"reports":[],"ask":null,"screen":[],"transcript":null})).unwrap();
        let fingerprint = c.fingerprint();
        c.reviews[0]["notified"] = json!(true);
        c.reviews[0]["status"]["fetched_at_ms"] = json!(2);
        assert_eq!(c.fingerprint(), fingerprint);
        c.reviews[0]["status"]["head_sha"] = json!("def");
        assert_ne!(c.fingerprint(), fingerprint);
    }
}
