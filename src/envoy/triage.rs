//! The Envoy's per-event verdicts, with the app's own view of each event, in an audit log.

use crate::logfile::RotatingFile;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;

pub const FILE: &str = "envoy-triage.jsonl";
const MAX_BYTES: u64 = 10 * 1024 * 1024;
const MAX_VERDICTS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Ignore,
    Fyi,
    Note,
    Relay,
    Answer,
    AskKarl,
    FindFacts,
    Request,
}

/// Computed by the app, never claimed by the Envoy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relevance {
    Addressed,
    OwnedArea,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAddressee {
    pub value: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub at_ms: i64,
    pub event: String,
    pub conversation: String,
    pub thread_ts: Option<String>,
    pub kind: String,
    pub user: String,
    pub permalink: Option<String>,
    pub app_addressee: AppAddressee,
    pub relevance: Relevance,
    /// A [`Verdict`], or `untriaged` / `find_facts_refused`, which only the app writes.
    pub verdict: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub event: String,
    pub verdict: Verdict,
    pub reason: String,
}

pub fn parse(args: &Value) -> Result<Vec<Entry>, String> {
    let items = args["verdicts"]
        .as_array()
        .filter(|v| (1..=MAX_VERDICTS).contains(&v.len()))
        .ok_or("verdicts must hold 1 to 50 entries")?;
    items
        .iter()
        .map(|item| {
            let event = item["event"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("each verdict needs an event")?;
            let verdict = serde_json::from_value(item["verdict"].clone())
                .map_err(|_| format!("unknown verdict for {event}"))?;
            let reason = item["reason"]
                .as_str()
                .map(str::trim)
                .filter(|r| !r.is_empty() && r.chars().count() <= 200)
                .ok_or_else(|| format!("reason for {event} must be 1 to 200 characters"))?;
            Ok(Entry {
                event: event.into(),
                verdict,
                reason: reason.into(),
            })
        })
        .collect()
}

pub fn verdict_name(verdict: Verdict) -> String {
    serde_json::to_value(verdict)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub struct Log {
    path: PathBuf,
    file: Option<RotatingFile>,
}

impl Log {
    pub fn new(path: PathBuf) -> Self {
        Self { path, file: None }
    }

    pub fn append(&mut self, records: &[Record]) -> Result<(), String> {
        if self.file.is_none() {
            self.file = Some(
                RotatingFile::open(&self.path, MAX_BYTES, 2)
                    .map_err(|e| format!("Cannot open {}: {e}", self.path.display()))?,
            );
        }
        let file = self.file.as_mut().expect("opened above");
        for record in records {
            let mut line = serde_json::to_vec(record).map_err(|e| e.to_string())?;
            line.push(b'\n');
            file.write_all(&line)
                .and_then(|()| file.flush())
                .map_err(|e| format!("Cannot write {}: {e}", self.path.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn verdicts_parse_with_bounded_reasons() {
        let entries = parse(&json!({"verdicts": [
            {"event": "C1:1.000001", "verdict": "find_facts", "reason": "asks what an alert means"},
            {"event": "C1:2.000002", "verdict": "ask_karl", "reason": "needs a decision"},
        ]}))
        .unwrap();
        assert_eq!(entries[0].verdict, Verdict::FindFacts);
        assert_eq!(verdict_name(entries[1].verdict), "ask_karl");
        for bad in [
            json!({"verdicts": []}),
            json!({"verdicts": [{"event": "C1:1.1", "verdict": "maybe", "reason": "x"}]}),
            json!({"verdicts": [{"event": "C1:1.1", "verdict": "ignore", "reason": "x".repeat(201)}]}),
            json!({"verdicts": [{"verdict": "ignore", "reason": "x"}]}),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn records_append_as_private_jsonl_lines() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut log = Log::new(path.clone());
        let record = Record {
            at_ms: 1,
            event: "C1:1.000001".into(),
            conversation: "C1".into(),
            thread_ts: None,
            kind: "mention".into(),
            user: "U2".into(),
            permalink: None,
            app_addressee: AppAddressee {
                value: "karl".into(),
                why: "a DM".into(),
            },
            relevance: Relevance::Addressed,
            verdict: "untriaged".into(),
            reason: "no verdict before the Envoy's turn ended".into(),
        };
        log.append(&[record.clone(), record.clone()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<Record> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines, [record.clone(), record]);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
