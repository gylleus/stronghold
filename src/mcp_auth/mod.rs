//! Owned MCP logins. Helper errors are fixed text; only explicit logout deletes credentials.
mod discovery;
mod helper;
mod oauth;
mod static_client;
#[cfg(test)]
pub(crate) mod static_tests;
pub mod store;
#[cfg(test)]
mod tests;
pub mod ui;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
pub(crate) use discovery::agent as http_agent;
pub use helper::{Headers, Service, Status, header_helper_command, run_cli};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
pub use static_client::{ClientSecret, GMAIL_SCOPE, StaticProvider, TokenCache};
use std::{
    fmt,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Needs login")]
    NeedsLogin,
    #[error("Keychain unavailable")]
    Unavailable,
    #[error("OAuth credential exceeds Keychain command capacity")]
    Capacity,
    #[error("Invalid MCP login identity")]
    Identity,
    #[error("OAuth metadata unavailable or invalid")]
    Discovery,
    #[error("Authorization server does not support public DCR with PKCE S256")]
    Unsupported,
    #[error("Invalid OAuth response")]
    Response,
    #[error("OAuth request failed")]
    Network,
    #[error("OAuth credentials refused")]
    Refused,
    #[error("Login cancelled or timed out")]
    Callback,
    #[error("Could not open authorization page")]
    Browser,
    #[error("MCP credential metadata unavailable")]
    Storage,
    #[error("MCP login operation timed out")]
    Timeout,
    #[error("Secure randomness unavailable")]
    Random,
    #[error("Paste a valid client id and secret")]
    NoClient,
    #[error("Login not served to the header helper")]
    NotServed,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub url: Url,
    pub(crate) account: String,
    pub(crate) hash: String,
    pub(crate) file_key: String,
}
impl Identity {
    pub fn new(name: &str, raw: &str) -> Result<Self> {
        if name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || raw.chars().any(char::is_control)
        {
            return Err(Error::Identity);
        }
        let url = Url::parse(raw).map_err(|_| Error::Identity)?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.host_str().is_none()
            || !(url.scheme() == "https"
                || url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
        {
            return Err(Error::Identity);
        }
        let hash = hex(&Sha256::digest(url.as_str().as_bytes()))[..16].to_owned();
        let account = format!("{name}|{hash}");
        let file_key = hex(&Sha256::digest(account.as_bytes()));
        Ok(Self {
            name: name.into(),
            url,
            account,
            hash,
            file_key,
        })
    }
    pub(crate) fn endpoint(&self, raw: &str) -> Result<Url> {
        let u = Url::parse(raw).map_err(|_| Error::Discovery)?;
        let local = self.url.scheme() == "http" && self.url.host_str() == Some("127.0.0.1");
        if u.host_str().is_none()
            || !u.username().is_empty()
            || u.password().is_some()
            || u.fragment().is_some()
            || !(u.scheme() == "https"
                || local && u.scheme() == "http" && u.host_str() == Some("127.0.0.1"))
        {
            return Err(Error::Discovery);
        }
        Ok(u)
    }
}
impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Identity([redacted])")
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub(crate) client_id: String,
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    pub(crate) client_secret: Option<String>,
    pub(crate) expires_at: u64,
    // None uses a local reuse window, never a claimed server expiry.
    pub(crate) lifetime: Option<u64>,
    pub(crate) issuer: String,
    pub(crate) url_hash: String,
}
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials([redacted])")
    }
}
impl Credentials {
    fn valid_secrets(&self) -> bool {
        valid_token(&self.access_token)
            && valid_token(&self.client_id)
            && self.refresh_token.as_ref().is_none_or(|s| valid_token(s))
            && self.client_secret.as_ref().is_none_or(|s| valid_token(s))
    }
    fn valid(&self, now: u64) -> bool {
        self.expires_at > now && valid_token(&self.access_token)
    }
    fn refresh_due(&self, now: u64) -> bool {
        let remaining = self.expires_at.saturating_sub(now);
        match self.lifetime {
            Some(life) => remaining == 0 || remaining < 120.min(life / 2),
            None => remaining == 0,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Metadata {
    url: String,
    issuer: String,
    token_endpoint: String,
    revocation_endpoint: Option<String>,
    scopes: Vec<String>,
    #[serde(default)]
    needs_login: bool,
    #[serde(default)]
    static_client: bool,
    // A reconnect writes a new id, so a cache can tell its login is stale.
    #[serde(default)]
    login_id: Option<String>,
}
impl fmt::Debug for Metadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Metadata([redacted])")
    }
}
fn valid_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn remaining(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or(Error::Timeout)
}
fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Random)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
