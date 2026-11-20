//! Pre-registered OAuth clients with fixed endpoints, and an in-memory token cache that keeps
//! serving while the Keychain is locked.
use super::{Credentials, Error, Metadata, Result, Service, helper::Headers, now, oauth};
use super::{Identity, valid_token};
use std::{
    collections::HashMap,
    fmt,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const GMAIL_SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
const SAVE_RETRY: Duration = Duration::from_secs(60);

/// Fixed endpoints and the one scope of a client registered with the provider ahead of time.
#[derive(Clone)]
pub struct StaticProvider {
    pub identity: Identity,
    pub(super) issuer: String,
    pub(super) authorization: String,
    pub(super) token: String,
    pub(super) revocation: String,
    pub(super) scope: &'static str,
}
impl StaticProvider {
    pub fn gmail() -> Self {
        Self {
            identity: Identity::new("gmail", "https://gmail.googleapis.com/")
                .expect("fixed Gmail identity"),
            issuer: "https://accounts.google.com".into(),
            authorization: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revocation: "https://oauth2.googleapis.com/revoke".into(),
            scope: GMAIL_SCOPE,
        }
    }
    #[cfg(test)]
    pub(crate) fn fake(base: &str) -> Self {
        Self {
            identity: Identity::new("gmail", &format!("{base}/")).unwrap(),
            issuer: base.into(),
            authorization: format!("{base}/authorize"),
            token: format!("{base}/token"),
            revocation: format!("{base}/revoke"),
            scope: GMAIL_SCOPE,
        }
    }
    // An edited metadata file must not send the client secret elsewhere.
    fn owns(&self, m: &Metadata) -> bool {
        m.static_client
            && m.url == self.identity.url.as_str()
            && m.issuer == self.issuer
            && m.token_endpoint == self.token
            && m.revocation_endpoint.as_deref() == Some(self.revocation.as_str())
            && m.login_id.as_deref().is_some_and(|id| !id.is_empty())
    }
}

pub struct ClientSecret {
    pub(super) id: String,
    pub(super) secret: String,
}
impl ClientSecret {
    pub fn new(id: &str, secret: &str) -> Result<Self> {
        let (id, secret) = (id.trim(), secret.trim());
        if !valid_token(id) || !valid_token(secret) {
            return Err(Error::NoClient);
        }
        Ok(Self {
            id: id.into(),
            secret: secret.into(),
        })
    }
}
impl fmt::Debug for ClientSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClientSecret([redacted])")
    }
}

/// In-memory credentials of one static login; they outlive a locked Keychain and every client.
/// One process only: two processes refreshing from memory while the Keychain is unreadable are not
/// ordered beyond the file lock.
pub struct TokenCache {
    service: Service,
    provider: StaticProvider,
    cached: Option<Cached>,
    pub(super) expired: Option<String>,
    pub(super) next_retry: Instant,
}
struct Cached {
    login_id: String,
    metadata: Metadata,
    value: Credentials,
    // What the Keychain still holds while a newer refresh token waits in memory.
    unsaved: Option<String>,
}
enum Save {
    Written,
    Pending,
    Replaced(Box<(Metadata, Credentials)>),
    Gone,
}
type Registry = Mutex<HashMap<(PathBuf, String), Arc<Mutex<TokenCache>>>>;

impl TokenCache {
    /// One cache per login per process, so a rotated refresh token has one owner.
    pub fn shared(service: &Service, provider: &StaticProvider) -> Arc<Mutex<TokenCache>> {
        static REGISTRY: OnceLock<Registry> = OnceLock::new();
        let mut caches = REGISTRY
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        caches
            .entry((service.root.clone(), provider.identity.account.clone()))
            .or_insert_with(|| {
                Arc::new(Mutex::new(Self {
                    service: service.clone(),
                    provider: provider.clone(),
                    cached: None,
                    expired: None,
                    next_retry: Instant::now(),
                }))
            })
            .clone()
    }
    /// Whether a login is stored at all, valid or not.
    pub fn owned(&self) -> bool {
        self.service.owns(&self.provider.identity) == Ok(true)
    }
    /// The provider answered 401 to this token; the next call refreshes.
    pub fn expire(&mut self, headers: &Headers) {
        self.expired = headers
            .authorization
            .strip_prefix("Bearer ")
            .map(str::to_owned);
    }
    pub fn headers(&mut self) -> Result<Headers> {
        // Readable while locked, so a logout or reconnect ends the cached login here.
        match self.current()? {
            Some(id) if self.cached.as_ref().is_some_and(|c| c.login_id == id) => {}
            Some(_) => self.cached = None,
            None => {
                self.cached = None;
                return Err(Error::NeedsLogin);
            }
        }
        if let Some(c) = &self.cached
            && fresh(&c.value, self.expired.as_deref())
            && (c.unsaved.is_none() || Instant::now() < self.next_retry)
        {
            return Ok(Headers::new(&c.value, None));
        }
        self.renew()
    }
    fn current(&self) -> Result<Option<String>> {
        match self.service.metadata(&self.provider.identity) {
            Ok(Some(m)) if self.provider.owns(&m) && !m.needs_login => Ok(m.login_id),
            Ok(_) | Err(Error::NeedsLogin | Error::Discovery) => Ok(None),
            Err(_) => Err(Error::Unavailable),
        }
    }
    fn load(&self, login_id: &str) -> Result<(Metadata, Credentials)> {
        let deadline = Instant::now() + Duration::from_secs(1);
        let (metadata, value) = self.service.load(&self.provider.identity, deadline)?;
        if !self.provider.owns(&metadata) || metadata.login_id.as_deref() != Some(login_id) {
            return Err(Error::NeedsLogin);
        }
        Ok((metadata, value))
    }
    fn renew(&mut self) -> Result<Headers> {
        let identity = self.provider.identity.clone();
        if self.cached.as_ref().is_some_and(|c| c.unsaved.is_some()) {
            self.next_retry = Instant::now() + SAVE_RETRY;
        }
        let Ok(_lock) = self
            .service
            .lock(&identity, Instant::now() + Duration::from_secs(1))
        else {
            return self.fallback(Error::Unavailable);
        };
        // Login and logout change the item and its metadata under this lock.
        let Some(login_id) = self.current()? else {
            self.cached = None;
            return Err(Error::NeedsLogin);
        };
        let mut cached = self.cached.take().filter(|c| c.login_id == login_id);
        let memory = match self.load(&login_id) {
            // The memory copy is newer while the item still holds the token it replaced.
            Ok((metadata, value)) => {
                cached = match cached {
                    Some(mut c) if c.unsaved.is_some() && value.refresh_token == c.unsaved => {
                        c.metadata = metadata;
                        Some(c)
                    }
                    _ => Some(Cached {
                        login_id: login_id.clone(),
                        metadata,
                        value,
                        unsaved: None,
                    }),
                };
                false
            }
            Err(Error::NeedsLogin) => return Err(Error::NeedsLogin),
            Err(_) if cached.is_some() => true,
            Err(error) => return Err(error),
        };
        let cached = cached.expect("loaded or kept");
        if fresh(&cached.value, self.expired.as_deref()) {
            if !memory && cached.unsaved.is_some() {
                let expected = cached.unsaved.clone();
                let value = cached.value.clone();
                return self.settle(cached, expected, value, false);
            }
            let headers = Headers::new(&cached.value, None);
            self.cached = Some(cached);
            return Ok(headers);
        }
        if cached.value.refresh_token.is_none() {
            self.cached = Some(cached);
            return self.fallback(Error::NeedsLogin);
        }
        // A locked Keychain also fails the write-check; memory holds the result instead.
        if !memory
            && let Err(error) = self
                .service
                .store
                .writable(&identity.account, Instant::now() + Duration::from_secs(1))
        {
            self.cached = Some(cached);
            return self.fallback(error);
        }
        match oauth::refresh(
            &identity,
            &cached.metadata,
            &cached.value,
            Duration::from_secs(3),
        ) {
            Ok(new) => {
                let expected = cached
                    .unsaved
                    .clone()
                    .or_else(|| cached.value.refresh_token.clone());
                let rotated = new.refresh_token != cached.value.refresh_token;
                self.settle(cached, expected, new, rotated)
            }
            Err(Error::Refused) => {
                let mut metadata = cached.metadata;
                metadata.needs_login = true;
                let _ = self.service.write_metadata(&identity, &metadata);
                Err(Error::NeedsLogin)
            }
            Err(error) => {
                self.cached = Some(cached);
                self.fallback(error)
            }
        }
    }
    // Saves `value` only over `expected`, under the caller's lock, and serves `value` either way.
    fn settle(
        &mut self,
        mut cached: Cached,
        expected: Option<String>,
        value: Credentials,
        rotated: bool,
    ) -> Result<Headers> {
        let headers = Headers::new(&value, None);
        match self.compare_and_save(&cached.login_id, expected.as_deref(), &value) {
            Save::Written => {
                cached.value = value;
                cached.unsaved = None;
            }
            Save::Pending => {
                if rotated || cached.unsaved.is_some() {
                    if cached.unsaved.is_none() {
                        self.next_retry = Instant::now() + SAVE_RETRY;
                        log::warn!(
                            "{} login: refreshed token kept in memory until the Keychain accepts it",
                            self.provider.identity.name
                        );
                    }
                    cached.unsaved = expected;
                }
                cached.value = value;
            }
            Save::Replaced(stored) => {
                (cached.metadata, cached.value) = *stored;
                cached.unsaved = None;
            }
            Save::Gone => return Err(Error::NeedsLogin),
        }
        self.cached = Some(cached);
        Ok(headers)
    }
    fn compare_and_save(
        &self,
        login_id: &str,
        expected: Option<&str>,
        value: &Credentials,
    ) -> Save {
        match self.load(login_id) {
            Ok((_, stored)) if stored.refresh_token.as_deref() == expected => {
                let deadline = Instant::now() + Duration::from_secs(1);
                match self
                    .service
                    .store
                    .save(&self.provider.identity.account, value, deadline)
                {
                    Ok(()) => Save::Written,
                    Err(_) => Save::Pending,
                }
            }
            // Another writer got there first: the stored token wins.
            Ok(stored) => Save::Replaced(Box::new(stored)),
            // Never recreate an item a logout removed.
            Err(Error::NeedsLogin) => Save::Gone,
            Err(_) => Save::Pending,
        }
    }
    fn fallback(&self, error: Error) -> Result<Headers> {
        match &self.cached {
            Some(c) if usable(&c.value, self.expired.as_deref()) => {
                Ok(Headers::new(&c.value, Some(error)))
            }
            _ => Err(error),
        }
    }
}
fn usable(value: &Credentials, expired: Option<&str>) -> bool {
    value.valid(now()) && expired != Some(value.access_token.as_str())
}
fn fresh(value: &Credentials, expired: Option<&str>) -> bool {
    usable(value, expired) && !value.refresh_due(now())
}
