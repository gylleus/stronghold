//! Gmail as a read-only Envoy source: the poller, MIME parsing and the noise filter. Requests are
//! GETs under `users/me/`; nothing here can send, label or delete mail.

use serde::{Deserialize, Serialize};

use crate::envoy::gmail_client::{ClientError, GmailClient};
use crate::envoy::settings::{EnvoySettings, GmailSource};

#[cfg(test)]
pub(crate) mod fixtures;
mod noise;
mod parse;
mod poll;

pub use poll::GmailPoller;

/// Read-only GETs to the Gmail API.
pub trait GmailIo: Send {
    /// GET `path` (under `users/me/`) with `query`.
    fn get(&mut self, path: &str, query: &[(&str, &str)]) -> Result<serde_json::Value, GmailError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GmailError {
    NeedsLogin,
    /// The Keychain is locked or unreadable.
    Unavailable,
    NotFound,
    RateLimited,
    /// Ids and statuses only, never mail content.
    Other(String),
}

/// A source with no login; every read answers [`GmailError::NeedsLogin`].
pub struct Offline;

impl GmailIo for Offline {
    fn get(&mut self, _: &str, _: &[(&str, &str)]) -> Result<serde_json::Value, GmailError> {
        Err(GmailError::NeedsLogin)
    }
}

impl GmailIo for GmailClient {
    fn get(&mut self, path: &str, query: &[(&str, &str)]) -> Result<serde_json::Value, GmailError> {
        GmailClient::get(self, path, query).map_err(|e| match e {
            ClientError::NeedsLogin | ClientError::Http(401) => GmailError::NeedsLogin,
            ClientError::Unavailable => GmailError::Unavailable,
            ClientError::Http(404) => GmailError::NotFound,
            // Gmail answers per-user rate and quota limits with 403.
            ClientError::Http(403 | 429) => GmailError::RateLimited,
            ClientError::Http(status) => GmailError::Other(format!("HTTP {status}")),
            ClientError::Network => GmailError::Other("network".into()),
            ClientError::InvalidRequest => GmailError::Other("request refused".into()),
        })
    }
}

/// The signed-in client, built on the first read so a disabled Gmail never opens the Keychain.
#[derive(Default)]
pub struct Live(Option<GmailClient>);

impl GmailIo for Live {
    fn get(&mut self, path: &str, query: &[(&str, &str)]) -> Result<serde_json::Value, GmailError> {
        if self.0.is_none() {
            let service =
                crate::mcp_auth::Service::production().map_err(|_| GmailError::Unavailable)?;
            self.0 = Some(GmailClient::new(service));
        }
        GmailIo::get(self.0.as_mut().expect("built above"), path, query)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GmailHealth {
    #[default]
    Off,
    Ok,
    NeedsLogin,
    Unavailable,
    RateLimited,
    Error,
}

impl GmailHealth {
    /// Short status text; `None` when healthy or off.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Off | Self::Ok => None,
            Self::NeedsLogin => Some("Gmail: needs login"),
            Self::Unavailable => Some("Gmail: Keychain unavailable"),
            Self::RateLimited => Some("Gmail: rate limited"),
            Self::Error => Some("Gmail: error"),
        }
    }
}

/// Gmail's checkpoint, saved in the inbox file with the events it produced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GmailState {
    /// The user's account address.
    pub address: String,
    /// Their send-as addresses.
    pub aliases: Vec<String>,
    pub history_id: Option<u64>,
    /// Ingestion never backfills mail from before the first enable.
    pub enabled_ms: Option<i64>,
    pub synced_ms: Option<i64>,
    /// Message ids found and not yet fetched.
    pub pending: Vec<String>,
    pub filtered: Vec<FilteredMail>,
}

impl GmailState {
    /// Every address the user's own mail comes from or goes to.
    pub fn own(&self) -> Vec<String> {
        let mut own = vec![self.address.clone()];
        own.extend(self.aliases.iter().filter(|a| **a != self.address).cloned());
        own.retain(|a| !a.is_empty());
        own
    }
}

/// Mail the filter kept from the Envoy. No body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilteredMail {
    pub message_id: String,
    pub thread_id: String,
    pub from: String,
    pub from_name: String,
    pub subject: String,
    pub reason: String,
    pub at_ms: i64,
}

/// Gmail's settings; `None` while it is off.
pub fn config(settings: &EnvoySettings) -> Option<GmailSource> {
    let gmail = &settings.sources.gmail;
    gmail.enabled.then(|| gmail.clone())
}

/// Drafts, spam and trash are never ingested or read.
const JUNK: [&str; 3] = ["DRAFT", "SPAM", "TRASH"];

/// Gmail message and thread ids are short lowercase hex.
pub fn is_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A thread's conversation id. No `:`, which splits ask and thread keys.
pub fn conversation(thread: &str) -> String {
    format!("gmail_{thread}")
}

/// The Gmail thread id of a `gmail_<id>` conversation.
pub fn thread_of(conversation: &str) -> Option<&str> {
    conversation.strip_prefix("gmail_").filter(|id| is_id(id))
}

/// The thread in Gmail's web app, in the account that owns it.
pub fn link(thread: &str, address: &str) -> String {
    let account = address.replace('+', "%2B");
    format!("https://mail.google.com/mail/?authuser={account}#all/{thread}")
}

/// `internalDate` milliseconds as an inbox ts, `seconds.micros`.
pub fn ts(ms: i64) -> String {
    format!("{}.{:06}", ms / 1000, (ms % 1000) * 1000)
}
