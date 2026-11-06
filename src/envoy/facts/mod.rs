//! Read-only fact-finder jobs the app runs for the Envoy; only app-verified quotes count.

pub mod command;
pub mod gate;
pub mod helper;
pub mod prompt;
pub mod repos;
pub mod run;
pub mod store;
pub mod verify;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DIR: &str = "envoy-facts";
/// Set in the helper's stronghold MCP process; names the job it serves.
pub const RUN_ENV: &str = "STRONGHOLD_FACTFINDER_RUN";
pub const TRANSCRIPT: &str = "transcript.jsonl";
pub const MCP_FILE: &str = "mcp.json";
pub const JOB_FILE: &str = "job.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Code,
    Doc,
    Pr,
    Ticket,
    Log,
    Metric,
    Slack,
    Ledger,
}

impl Kind {
    /// Evidence beyond Slack and the Ledger, which the auto-reply gate requires.
    pub fn independent(self) -> bool {
        !matches!(self, Self::Slack | Self::Ledger)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Done,
    Failed,
    Timeout,
}

impl Status {
    pub fn active(self) -> bool {
        self == Self::Running
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub id: String,
    pub claim: String,
    pub kind: Kind,
    #[serde(rename = "ref")]
    pub reference: String,
    pub quote: String,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub event: String,
    pub conversation: String,
    pub thread_root: String,
    pub question: String,
    pub why_not_local: String,
    #[serde(default)]
    pub hints: Vec<String>,
    pub model: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_ms: i64,
    #[serde(default)]
    pub finished_ms: Option<i64>,
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default)]
    pub unknowns: Vec<String>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub delivered: bool,
    #[serde(default)]
    pub allowed_conversations: Vec<String>,
    #[serde(default)]
    pub github_owner: String,
}

impl Job {
    pub fn thread(&self) -> String {
        format!("{}:{}", self.conversation, self.thread_root)
    }

    /// The object typed to the Envoy and returned by `envoy_event`.
    pub fn result(&self, transcript: &std::path::Path) -> Value {
        let mut value = json!({
            "job": self.id,
            "event": self.event,
            "thread": self.thread(),
            "question": self.question,
            "status": self.status,
            "answer": self.answer,
            "facts": self.facts,
            "unknowns": self.unknowns,
            "transcript": transcript,
        });
        if let Some(error) = &self.error {
            value["error"] = json!(error);
        }
        value
    }
}

pub fn job_dir(data_dir: &std::path::Path, id: &str) -> std::path::PathBuf {
    data_dir.join(DIR).join(id)
}

/// A `conversations.replies` response as inbound events, through the ingest parser.
pub fn thread_from_replies(
    replies: &Value,
    conversation: &str,
) -> Result<Vec<crate::envoy::channel::InboundEvent>, String> {
    replies["messages"]
        .as_array()
        .ok_or("replies have no messages")?
        .iter()
        .map(|m| {
            crate::envoy::slack::event(
                m,
                conversation,
                crate::envoy::channel::EventKind::ThreadReply,
            )
        })
        .collect()
}

/// `ff-<ms>-<n>`: the only shape accepted where an id arrives from outside the app.
pub fn valid_id(id: &str) -> bool {
    let mut parts = id.split('-');
    parts.next() == Some("ff")
        && [parts.next(), parts.next()].iter().all(|p| {
            p.is_some_and(|p| {
                !p.is_empty() && p.len() <= 16 && p.bytes().all(|b| b.is_ascii_digit())
            })
        })
        && parts.next().is_none()
}

#[cfg(test)]
pub(crate) fn test_job(id: &str) -> Job {
    Job {
        id: id.into(),
        event: "C1:2.000002".into(),
        conversation: "C1".into(),
        thread_root: "1.000001".into(),
        question: "What does the alert mean?".into(),
        why_not_local: "needs logs".into(),
        hints: vec![],
        model: "sonnet".into(),
        status: Status::Running,
        error: None,
        created_ms: 1,
        finished_ms: None,
        answer: String::new(),
        facts: vec![],
        unknowns: vec![],
        cost_usd: None,
        delivered: false,
        allowed_conversations: vec!["C1".into()],
        github_owner: "acme".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_app_shaped_ids_are_valid() {
        assert!(valid_id("ff-1793898135929-1"));
        for bad in [
            "ff-1",
            "ff-1-2-3",
            "ff-a-1",
            "../ff-1-1",
            "ff-1-",
            "gg-1-1",
            "",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn slack_and_ledger_findings_are_not_independent() {
        assert!(Kind::Pr.independent() && Kind::Code.independent() && Kind::Metric.independent());
        assert!(!Kind::Slack.independent() && !Kind::Ledger.independent());
    }
}
