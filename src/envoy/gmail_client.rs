//! Read-only Gmail API client: GET under users/me/ with a gmail.readonly token.
use crate::mcp_auth::{self, Headers, Service, StaticProvider, TokenCache};
use std::{
    fmt,
    sync::{Arc, Mutex},
    time::Duration,
};
use url::Url;

const BASE: &str = "https://gmail.googleapis.com/gmail/v1/";
const BODY_LIMIT: u64 = 32 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    #[error("Needs login")]
    NeedsLogin,
    #[error("Keychain unavailable")]
    Unavailable,
    #[error("Gmail answered HTTP {0}")]
    Http(u16),
    #[error("Gmail request failed")]
    Network,
    #[error("Gmail path or query not allowed")]
    InvalidRequest,
}

/// Login state as of the last request; reading it does no I/O.
#[derive(Clone, PartialEq, Eq)]
pub enum Status {
    Unchecked,
    NotConnected,
    Connected { address: Option<String> },
    NeedsLogin,
    Unavailable,
}
impl fmt::Debug for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unchecked => "Unchecked",
            Self::NotConnected => "NotConnected",
            Self::Connected { address: None } => "Connected",
            Self::Connected { address: Some(_) } => "Connected([redacted])",
            Self::NeedsLogin => "NeedsLogin",
            Self::Unavailable => "Unavailable",
        })
    }
}

pub struct GmailClient {
    cache: Arc<Mutex<TokenCache>>,
    base: Url,
    agent: ureq::Agent,
    status: Status,
}
impl GmailClient {
    pub fn new(service: Service) -> Self {
        if cfg!(test) {
            panic!("tests must never reach Google");
        }
        Self::build(&service, &StaticProvider::gmail(), BASE)
    }
    #[cfg(test)]
    pub(crate) fn with_base(service: &Service, provider: &StaticProvider, base: &str) -> Self {
        assert!(base.starts_with("http://127.0.0.1:") && base.ends_with('/'));
        Self::build(service, provider, base)
    }
    fn build(service: &Service, provider: &StaticProvider, base: &str) -> Self {
        Self {
            cache: TokenCache::shared(service, provider),
            base: Url::parse(base).expect("fixed Gmail base"),
            agent: ureq::Agent::config_builder()
                // A bearer token never follows a redirect.
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(20)))
                .timeout_connect(Some(Duration::from_secs(5)))
                .build()
                .new_agent(),
            status: Status::Unchecked,
        }
    }
    pub fn status(&self) -> Status {
        self.status.clone()
    }
    /// GETs `users/me/…` and returns the JSON body; a 401 refreshes and retries once.
    pub fn get(
        &mut self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<serde_json::Value, ClientError> {
        let url = self.url(path, query).ok_or(ClientError::InvalidRequest)?;
        let kind = path.split('/').nth(2).unwrap_or_default();
        let mut retried = false;
        loop {
            let headers = self.headers()?;
            let mut response = self
                .agent
                .get(url.as_str())
                .header("Authorization", headers.authorization.as_str())
                .call()
                .map_err(|_| {
                    log::warn!("gmail: GET {kind} failed");
                    ClientError::Network
                })?;
            match response.status().as_u16() {
                200 => {
                    let value: serde_json::Value = response
                        .body_mut()
                        .with_config()
                        .limit(BODY_LIMIT)
                        .read_json()
                        .map_err(|_| ClientError::Network)?;
                    let known = match &self.status {
                        Status::Connected { address } => address.clone(),
                        _ => None,
                    };
                    let address = match path {
                        "users/me/profile" => value["emailAddress"].as_str().map(str::to_owned),
                        _ => known,
                    };
                    self.status = Status::Connected { address };
                    return Ok(value);
                }
                401 if !retried => {
                    retried = true;
                    if let Ok(mut cache) = self.cache.lock() {
                        cache.expire(&headers);
                    }
                }
                status => {
                    log::warn!("gmail: GET {kind} answered {status}");
                    return Err(ClientError::Http(status));
                }
            }
        }
    }
    fn headers(&mut self) -> Result<Headers, ClientError> {
        let (result, owned) = match self.cache.lock() {
            Ok(mut cache) => {
                let result = cache.headers();
                let owned = result.is_err() && cache.owned();
                (result, owned)
            }
            Err(_) => (Err(mcp_auth::Error::Unavailable), true),
        };
        result.map_err(|error| {
            let error = client_error(error);
            match error {
                ClientError::NeedsLogin if owned => self.status = Status::NeedsLogin,
                ClientError::NeedsLogin => self.status = Status::NotConnected,
                ClientError::Unavailable => self.status = Status::Unavailable,
                _ => {}
            }
            error
        })
    }
    fn url(&self, path: &str, query: &[(&str, &str)]) -> Option<Url> {
        let rest = path.strip_prefix("users/me/")?;
        // No '%' or '\\': URL parsing turns %2e%2e into .. and a backslash into a slash.
        let allowed = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'.' | b'-');
        if !path.bytes().all(allowed)
            || rest
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == "..")
            || !query
                .iter()
                .all(|(k, _)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return None;
        }
        let mut url = self.base.join(path).ok()?;
        let under = format!("{}users/me/", self.base.path());
        if url.scheme() != self.base.scheme()
            || url.host() != self.base.host()
            || url.port() != self.base.port()
            || !url.path().starts_with(&under)
        {
            return None;
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Some(url)
    }
}
fn client_error(error: mcp_auth::Error) -> ClientError {
    use mcp_auth::Error as E;
    match error {
        E::NeedsLogin | E::Refused | E::Identity | E::Discovery | E::NoClient | E::NotServed => {
            ClientError::NeedsLogin
        }
        E::Unavailable | E::Storage | E::Timeout | E::Random | E::Capacity => {
            ClientError::Unavailable
        }
        E::Network | E::Response | E::Unsupported | E::Callback | E::Browser => {
            ClientError::Network
        }
    }
}

#[cfg(test)]
mod tests;
