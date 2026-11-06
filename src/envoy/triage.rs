//! The Envoy's per-event verdicts, with the app's own view of each event, in an audit log.

use crate::logfile::RotatingFile;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;

pub const FILE: &str = "envoy-triage.jsonl";
const MAX_BYTES: u64 = 10 * 1024 * 1024;
const MAX_VERDICTS: usize = 50;
/// Newest records a [`Log`] keeps in memory.
const RECENT: usize = 50;
/// Read from the end of the log at startup; far more than [`RECENT`] records need.
const TAIL_BYTES: u64 = 256 * 1024;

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

/// Which triage records to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    FactFinders,
    Refused,
    Disagreements,
    Untriaged,
}

impl Filter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::FactFinders,
        Self::Refused,
        Self::Disagreements,
        Self::Untriaged,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::FactFinders => "Fact-finders",
            Self::Refused => "Refused",
            Self::Disagreements => "Disagreements",
            Self::Untriaged => "Untriaged",
        }
    }

    pub fn matches(self, record: &Record) -> bool {
        match self {
            Self::All => true,
            Self::FactFinders => record.verdict == "find_facts",
            Self::Refused => record.verdict == "find_facts_refused",
            Self::Untriaged => record.verdict == "untriaged",
            Self::Disagreements => disagrees(record),
        }
    }
}

/// A non-`ignore` Envoy verdict on a Slack event the app found irrelevant, or
/// `ignore`/`untriaged` on one addressed to the user.
fn disagrees(record: &Record) -> bool {
    match record.relevance {
        Relevance::None => {
            !matches!(record.kind.as_str(), "request" | "unknown")
                && serde_json::from_value::<Verdict>(Value::from(record.verdict.as_str()))
                    .is_ok_and(|v| v != Verdict::Ignore)
        }
        Relevance::Addressed => matches!(record.verdict.as_str(), "ignore" | "untriaged"),
        Relevance::OwnedArea => false,
    }
}

pub struct Log {
    path: PathBuf,
    file: Option<RotatingFile>,
    recent: Vec<Record>,
}

impl Log {
    pub fn new(path: PathBuf) -> Self {
        let mut recent = tail(&path);
        if recent.len() < RECENT {
            // Just after a rotation the newest records start in the previous file.
            let mut older = tail(&crate::logfile::RotatingFile::rotated(&path, 1));
            older.append(&mut recent);
            recent = older.split_off(older.len().saturating_sub(RECENT));
        }
        Self {
            path,
            file: None,
            recent,
        }
    }

    /// The newest [`RECENT`] records, oldest first.
    pub fn recent(&self) -> &[Record] {
        &self.recent
    }

    pub fn append(&mut self, records: &[Record]) -> Result<(), String> {
        let result = self.write(records);
        let over = self.recent.len().saturating_sub(RECENT);
        self.recent.drain(..over);
        result
    }

    fn write(&mut self, records: &[Record]) -> Result<(), String> {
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
            self.recent.push(record.clone());
        }
        Ok(())
    }
}

/// The last [`RECENT`] parsable records of the log.
fn tail(path: &std::path::Path) -> Vec<Record> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let start = file
        .metadata()
        .map_or(0, |m| m.len().saturating_sub(TAIL_BYTES));
    let mut bytes = Vec::new();
    if file
        .seek(SeekFrom::Start(start))
        .and_then(|_| file.read_to_end(&mut bytes))
        .is_err()
    {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    // A line cut by the seek doesn't parse and drops out.
    let mut records: Vec<Record> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let over = records.len().saturating_sub(RECENT);
    records.drain(..over);
    records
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

    fn record(kind: &str, relevance: Relevance, verdict: &str) -> Record {
        Record {
            at_ms: 1,
            event: "C1:1.000001".into(),
            conversation: "C1".into(),
            thread_ts: None,
            kind: kind.into(),
            user: "U2".into(),
            permalink: None,
            app_addressee: AppAddressee {
                value: "unclear".into(),
                why: "no mention".into(),
            },
            relevance,
            verdict: verdict.into(),
            reason: "r".into(),
        }
    }

    #[test]
    fn triage_filters_match_fact_finders_refusals_disagreements_and_untriaged() {
        use Relevance::{Addressed, None as Unaddressed, OwnedArea};
        let cases = [
            (
                record("mention", Addressed, "find_facts"),
                [true, true, false, false, false],
            ),
            (
                record("mention", Addressed, "find_facts_refused"),
                [true, false, true, false, false],
            ),
            (
                record("mention", Addressed, "ignore"),
                [true, false, false, true, false],
            ),
            (
                record("mention", Addressed, "untriaged"),
                [true, false, false, true, true],
            ),
            (
                record("thread_reply", Unaddressed, "note"),
                [true, false, false, true, false],
            ),
            (
                record("thread_reply", Unaddressed, "ignore"),
                [true, false, false, false, false],
            ),
            (
                record("thread_reply", Unaddressed, "untriaged"),
                [true, false, false, false, true],
            ),
            (
                record("thread_reply", Unaddressed, "find_facts_refused"),
                [true, false, true, false, false],
            ),
            (
                record("request", Unaddressed, "request"),
                [true, false, false, false, false],
            ),
            (
                record("unknown", Unaddressed, "find_facts_refused"),
                [true, false, true, false, false],
            ),
            (
                record("agent_comms", OwnedArea, "answer"),
                [true, false, false, false, false],
            ),
        ];
        for (record, expected) in cases {
            let got = Filter::ALL.map(|f| f.matches(&record));
            assert_eq!(
                got, expected,
                "{} {:?} {}",
                record.kind, record.relevance, record.verdict
            );
        }
    }

    #[test]
    fn the_newest_records_load_across_a_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let line = |n: i64| {
            let mut r = record("mention", Relevance::Addressed, "ignore");
            r.at_ms = n;
            serde_json::to_string(&r).unwrap() + "\n"
        };
        let older: String = (0..40).map(line).collect();
        std::fs::write(
            crate::logfile::RotatingFile::rotated(&path, 1),
            format!("{{\"cut\": 1}}\n{older}"),
        )
        .unwrap();
        let newer: String = (40..60).map(line).collect();
        std::fs::write(&path, format!("partial\n{newer}")).unwrap();
        let mut log = Log::new(path);
        let at: Vec<i64> = log.recent().iter().map(|r| r.at_ms).collect();
        assert_eq!(at, (10..60).collect::<Vec<_>>());
        log.append(&[record("mention", Relevance::Addressed, "note")])
            .unwrap();
        assert_eq!(log.recent().len(), RECENT);
        assert_eq!(log.recent().last().unwrap().verdict, "note");
    }
}
