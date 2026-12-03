//! Protocol-independent messages and the app-owned channel boundary.

use serde::{Deserialize, Serialize};

use super::BridgeStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Mention,
    Dm,
    AgentComms,
    ThreadReply,
    /// A message newly pinned in a conversation the user can see.
    Pin,
    Email,
}

impl EventKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mention => "mention",
            Self::Dm => "dm",
            Self::AgentComms => "agent_comms",
            Self::ThreadReply => "thread_reply",
            Self::Pin => "pin",
            Self::Email => "email",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundEvent {
    pub channel_kind: String,
    pub conversation: String,
    pub ts: String,
    pub thread_ts: Option<String>,
    pub user: String,
    pub user_name: String,
    pub text: String,
    pub kind: EventKind,
    pub permalink: Option<String>,
    /// Boxed: Slack events, the bulk of the inbox, stay small.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<Box<EmailMeta>>,
}

/// Mail headers an email event carries; from, to and cc are bare lowercased addresses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailMeta {
    /// The Gmail message id.
    pub message_id: String,
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub labels: Vec<String>,
    pub attachments: Vec<Attachment>,
}

/// An attachment's metadata; its contents are never fetched.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub size: u64,
    pub mime: String,
}

impl InboundEvent {
    pub fn id(&self) -> String {
        format!("{}:{}", self.conversation, self.ts)
    }

    pub fn summary(&self) -> String {
        fn line(s: &str, max: usize) -> String {
            s.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(max)
                .collect()
        }
        let text = match &self.email {
            Some(email) => format!("{} — {}", line(&email.subject, 120), line(&self.text, 120)),
            None => line(&self.text, 120),
        };
        format!(
            "Envoy event: {} from {} in {}: {text} — id {}",
            self.kind.name(),
            line(&self.user_name, 80),
            line(&self.conversation, 80),
            self.id()
        )
    }
}

/// A Slack conversation id or a Gmail thread's `gmail_<id>`.
pub fn valid_conversation(conversation: &str) -> Result<(), String> {
    if super::gmail::thread_of(conversation).is_some() {
        return Ok(());
    }
    super::slack::validate_conversation(conversation)
        .map_err(|_| "Expected a Slack conversation ID or gmail_<thread ID>".into())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundMessage {
    pub conversation: String,
    pub thread_ts: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendReceipt {
    pub conversation: String,
    pub ts: String,
}

#[derive(Debug, Clone, Default)]
pub struct PollBatch {
    pub events: Vec<InboundEvent>,
    pub notices: Vec<String>,
}

pub trait Channel: Send {
    fn poll(&mut self, now_ms: i64) -> Result<PollBatch, String>;
    fn send(&mut self, approved: &OutboundMessage) -> Result<SendReceipt, String>;
    fn health(&self) -> BridgeStatus;
}
