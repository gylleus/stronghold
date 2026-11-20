//! Google-shaped fake (authorize, token, revoke, Gmail API) and static-client login tests.
use super::store::{MemoryStore, TokenStore};
use super::*;
use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) type Log = Arc<Mutex<Vec<&'static str>>>;

#[derive(Default)]
pub(crate) struct FakeGoogle {
    pub authorize: HashMap<String, String>,
    pub forms: Vec<(String, HashMap<String, String>)>,
    pub refreshes: usize,
    pub logins: usize,
    pub refuse: bool,
    pub rotate: bool,
    pub scope: Option<String>,
    pub omit_refresh: bool,
    pub gmail: VecDeque<u16>,
    pub gmail_requests: Vec<(String, String)>,
    pub log: Log,
}
pub(crate) struct GoogleFake {
    pub url: String,
    pub state: Arc<Mutex<FakeGoogle>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}
impl GoogleFake {
    pub fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(FakeGoogle::default()));
        let (worker, stop) = (state.clone(), Arc::new(AtomicBool::new(false)));
        let done = stop.clone();
        let thread = thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &worker),
                    Err(_) => thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Self {
            url,
            state,
            stop,
            thread: Some(thread),
        }
    }
    pub fn provider(&self) -> StaticProvider {
        StaticProvider::fake(&self.url)
    }
    pub fn token_forms(&self) -> Vec<HashMap<String, String>> {
        let state = self.state.lock().unwrap();
        state
            .forms
            .iter()
            .filter(|(path, _)| path == "/token")
            .map(|(_, form)| form.clone())
            .collect()
    }
}
impl Drop for GoogleFake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
    }
}
/// Plays the browser: follows the authorization redirect to the loopback callback.
pub(crate) fn opener(url: &url::Url) -> Result<()> {
    let url = url.clone();
    thread::spawn(move || {
        let agent = discovery::agent(Duration::from_secs(5));
        let response = agent.get(url.as_str()).call().unwrap();
        let location = response.headers()["Location"].to_str().unwrap().to_owned();
        assert_eq!(agent.get(&location).call().unwrap().status().as_u16(), 200);
    });
    Ok(())
}
fn serve(mut stream: TcpStream, state: &Mutex<FakeGoogle>) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut header = Vec::new();
    let mut byte = [0];
    while !header.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        header.push(byte[0]);
    }
    let header = String::from_utf8(header).unwrap();
    let mut words = header.lines().next().unwrap().split_whitespace();
    let (method, target) = (words.next().unwrap(), words.next().unwrap());
    let length = header
        .lines()
        .find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .map(|(_, v)| v.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).unwrap();
    let form: HashMap<_, _> = url::form_urlencoded::parse(&body).into_owned().collect();
    let authorization = header
        .lines()
        .find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.trim().to_owned())
        })
        .unwrap_or_default();
    let mut state = state.lock().unwrap();
    let (mut status, mut extra) = (200, String::new());
    let value = match (method, url.path()) {
        ("GET", "/authorize") => {
            state.authorize = url.query_pairs().into_owned().collect();
            let mut callback = url::Url::parse(&state.authorize["redirect_uri"]).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("state", &state.authorize["state"])
                .append_pair("code", "fake-code")
                .append_pair("scope", GMAIL_SCOPE);
            status = 302;
            extra = format!("Location: {callback}\r\n");
            serde_json::json!({})
        }
        ("POST", "/token") => {
            state.forms.push(("/token".into(), form.clone()));
            // Refreshes count up; the first login issues "0" and later logins "L1", "L2", …
            let (tag, refresh) = if form["grant_type"] == "refresh_token" {
                state.refreshes += 1;
                (state.refreshes.to_string(), state.rotate)
            } else {
                state.logins += 1;
                let tag = match state.logins {
                    1 => "0".to_string(),
                    k => format!("L{}", k - 1),
                };
                (tag, !state.omit_refresh)
            };
            if state.refuse {
                status = 400;
                serde_json::json!({"error": "invalid_grant"})
            } else {
                let scope = state.scope.clone().unwrap_or(GMAIL_SCOPE.into());
                let mut v = serde_json::json!({"access_token": format!("access-{tag}"), "token_type": "Bearer", "expires_in": 3599, "scope": scope});
                if refresh {
                    v["refresh_token"] = format!("refresh-{tag}").into();
                }
                v
            }
        }
        ("POST", "/revoke") => {
            state.forms.push(("/revoke".into(), form));
            state.log.lock().unwrap().push("revoke");
            serde_json::json!({})
        }
        ("GET", path) if path.starts_with("/gmail/v1/users/me/") => {
            state.gmail_requests.push((target.into(), authorization));
            status = state.gmail.pop_front().unwrap_or(200);
            match (status, path) {
                (200, "/gmail/v1/users/me/profile") => {
                    serde_json::json!({"emailAddress": "someone@example.com", "historyId": "7"})
                }
                (200, _) => serde_json::json!({"id": "m1"}),
                _ => serde_json::json!({"error": {"code": status}}),
            }
        }
        _ => {
            status = 404;
            serde_json::json!({})
        }
    };
    let body = value.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    );
}

/// Memory store that can turn unreadable, records saves and deletes, and refuses nothing else.
#[derive(Default)]
pub(crate) struct TestStore {
    pub inner: MemoryStore,
    pub down: AtomicBool,
    pub log: Log,
    // The next this many loads fail, as a Keychain that unlocks mid-call.
    pub failing_loads: AtomicUsize,
}
impl TokenStore for TestStore {
    fn load(&self, account: &str, deadline: Instant) -> Result<Option<Credentials>> {
        let failing = self
            .failing_loads
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if failing || self.down.load(Ordering::SeqCst) {
            return Err(Error::Unavailable);
        }
        self.inner.load(account, deadline)
    }
    fn save(&self, account: &str, value: &Credentials, deadline: Instant) -> Result<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::Unavailable);
        }
        self.log.lock().unwrap().push("save");
        self.inner.save(account, value, deadline)
    }
    fn writable(&self, account: &str, deadline: Instant) -> Result<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::Unavailable);
        }
        self.inner.writable(account, deadline)
    }
    fn delete(&self, account: &str, deadline: Instant) -> Result<()> {
        self.log.lock().unwrap().push("delete");
        self.inner.delete(account, deadline)
    }
}
impl TestStore {
    pub fn get(&self, account: &str) -> Option<Credentials> {
        self.inner.load(account, Instant::now()).unwrap()
    }
}

pub(crate) struct Connected {
    pub fake: GoogleFake,
    pub root: tempfile::TempDir,
    pub store: Arc<TestStore>,
    pub service: Service,
    pub provider: StaticProvider,
}
pub(crate) fn connected() -> Connected {
    let fake = GoogleFake::new();
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(TestStore::default());
    fake.state.lock().unwrap().log = store.log.clone();
    let service = Service::new(store.clone(), root.path().join("auth"));
    let provider = fake.provider();
    let client = ClientSecret::new("fake-id.apps.example.com", "fake-secret").unwrap();
    service
        .login_static(&provider, Some(client), opener, |_| {})
        .unwrap();
    Connected {
        fake,
        root,
        store,
        service,
        provider,
    }
}
impl Connected {
    pub fn account(&self) -> &str {
        &self.provider.identity.account
    }
    fn metadata(&self) -> Metadata {
        self.service
            .metadata(&self.provider.identity)
            .unwrap()
            .unwrap()
    }
    pub fn cache(&self) -> Arc<Mutex<TokenCache>> {
        TokenCache::shared(&self.service, &self.provider)
    }
    /// The bearer the cache serves now, or its error.
    pub fn bearer(&self) -> Result<String> {
        self.cache()
            .lock()
            .unwrap()
            .headers()
            .map(|h| h.authorization)
    }
    /// Answers the current token with a 401 so the next call refreshes.
    pub fn reject(&self) {
        let cache = self.cache();
        let mut cache = cache.lock().unwrap();
        let headers = cache.headers().unwrap();
        cache.expire(&headers);
    }
    pub fn down(&self, down: bool) {
        self.store.down.store(down, Ordering::SeqCst);
    }
}

#[test]
fn static_authorize_url_is_offline_consent_one_scope_s256_without_resource() {
    let c = connected();
    let query = c.fake.state.lock().unwrap().authorize.clone();
    assert_eq!(query["access_type"], "offline");
    assert_eq!(query["prompt"], "consent");
    assert_eq!(query["scope"], GMAIL_SCOPE);
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["client_id"], "fake-id.apps.example.com");
    assert!(!query.contains_key("resource"));
    assert!(!query.contains_key("include_granted_scopes"));
    let redirect = url::Url::parse(&query["redirect_uri"]).unwrap();
    assert_eq!(redirect.host_str(), Some("127.0.0.1"));
    assert_eq!(redirect.path(), "/");
}

#[test]
fn static_code_exchange_stores_client_and_tokens_in_one_item() {
    let c = connected();
    let query = c.fake.state.lock().unwrap().authorize.clone();
    let form = &c.fake.token_forms()[0];
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["client_secret"], "fake-secret");
    assert_eq!(form["redirect_uri"], query["redirect_uri"]);
    assert!(!form.contains_key("resource"));
    assert_eq!(
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(form["code_verifier"].as_bytes())),
        query["code_challenge"]
    );
    let saved = c.store.get(c.account()).unwrap();
    assert_eq!(saved.client_id, "fake-id.apps.example.com");
    assert_eq!(saved.client_secret.as_deref(), Some("fake-secret"));
    assert_eq!(saved.access_token, "access-0");
    assert_eq!(saved.refresh_token.as_deref(), Some("refresh-0"));
    assert!(c.account().starts_with("gmail|"));
    assert_eq!(*c.store.log.lock().unwrap(), ["save"]);
    let metadata = c.metadata();
    assert!(metadata.static_client);
    assert!(metadata.login_id.is_some_and(|id| !id.is_empty()));
    assert_eq!(metadata.scopes, [GMAIL_SCOPE]);
}

#[test]
fn static_login_requires_refresh_token_and_exact_scope() {
    for (scope, omit_refresh) in [
        (
            Some(format!(
                "{GMAIL_SCOPE} https://www.googleapis.com/auth/gmail.send"
            )),
            false,
        ),
        (Some(String::new()), false),
        (None, true),
    ] {
        let fake = GoogleFake::new();
        let root = tempfile::tempdir().unwrap();
        let store = Arc::new(TestStore::default());
        let service = Service::new(store.clone(), root.path().into());
        {
            let mut state = fake.state.lock().unwrap();
            state.scope = scope;
            state.omit_refresh = omit_refresh;
        }
        let client = ClientSecret::new("fake-id", "fake-secret").unwrap();
        let result = service.login_static(&fake.provider(), Some(client), opener, |_| {});
        assert_eq!(result, Err(Error::Response));
        assert!(store.log.lock().unwrap().is_empty());
        assert_eq!(service.owns(&fake.provider().identity), Ok(false));
    }
}

#[test]
fn static_reconnect_reuses_stored_client() {
    let c = connected();
    c.fake.state.lock().unwrap().refuse = true;
    c.reject();
    assert_eq!(c.bearer(), Err(Error::NeedsLogin));
    c.fake.state.lock().unwrap().refuse = false;
    c.service
        .login_static(&c.provider, None, opener, |_| {})
        .unwrap();
    let forms = c.fake.token_forms();
    let last = forms.last().unwrap();
    assert_eq!(last["grant_type"], "authorization_code");
    assert_eq!(last["client_id"], "fake-id.apps.example.com");
    assert_eq!(last["client_secret"], "fake-secret");
    assert_eq!(c.bearer().unwrap(), "Bearer access-L1");
}

#[test]
fn static_login_without_client_needs_one() {
    let fake = GoogleFake::new();
    let root = tempfile::tempdir().unwrap();
    let service = Service::new(Arc::new(TestStore::default()), root.path().into());
    assert_eq!(
        service.login_static(&fake.provider(), None, opener, |_| {}),
        Err(Error::NoClient)
    );
    for (id, secret) in [("", "s"), ("i", " "), ("a\"b", "s"), ("i", "with space")] {
        assert_eq!(ClientSecret::new(id, secret).unwrap_err(), Error::NoClient);
    }
    assert!(fake.state.lock().unwrap().authorize.is_empty());
}

#[test]
fn static_refresh_sends_secret_and_no_resource() {
    let c = connected();
    c.reject();
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    let forms = c.fake.token_forms();
    let refresh = forms.last().unwrap();
    assert_eq!(refresh["grant_type"], "refresh_token");
    assert_eq!(refresh["refresh_token"], "refresh-0");
    assert_eq!(refresh["client_id"], "fake-id.apps.example.com");
    assert_eq!(refresh["client_secret"], "fake-secret");
    assert!(!refresh.contains_key("resource"));
    let saved = c.store.get(c.account()).unwrap();
    assert_eq!(saved.access_token, "access-1");
    assert_eq!(saved.refresh_token.as_deref(), Some("refresh-0"));
}

#[test]
fn callback_path_is_exact() {
    for (path, wrong, right) in [
        ("/", "/callback?state=s&code=no", "/?state=s&code=yes"),
        (
            "/callback",
            "/?state=s&code=no",
            "/callback?state=s&code=yes",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            oauth::callback(
                listener,
                "s",
                "https://issuer.example/",
                path,
                Duration::from_secs(2),
            )
        });
        for target in [wrong, "/favicon.ico", "/x/?state=s&code=no"] {
            let mut stream = TcpStream::connect(addr).unwrap();
            write!(stream, "GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 400"), "{path} {target}");
        }
        let mut stream = TcpStream::connect(addr).unwrap();
        write!(stream, "GET {right} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        assert_eq!(worker.join().unwrap().unwrap(), "yes");
    }
}

#[test]
fn cache_refreshes_from_memory_while_store_unavailable() {
    let c = connected();
    c.fake.state.lock().unwrap().rotate = true;
    assert_eq!(c.bearer().unwrap(), "Bearer access-0");
    c.down(true);
    c.reject();
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    assert_eq!(
        c.fake.token_forms().last().unwrap()["refresh_token"],
        "refresh-0"
    );
    assert_eq!(
        c.store.get(c.account()).unwrap().refresh_token.as_deref(),
        Some("refresh-0")
    );
    // A second rotation while still unsaved refreshes with the newest token from memory.
    c.reject();
    assert_eq!(c.bearer().unwrap(), "Bearer access-2");
    assert_eq!(
        c.fake.token_forms().last().unwrap()["refresh_token"],
        "refresh-1"
    );
    c.down(false);
    c.cache().lock().unwrap().next_retry = Instant::now();
    assert_eq!(c.bearer().unwrap(), "Bearer access-2");
    let saved = c.store.get(c.account()).unwrap();
    assert_eq!(saved.refresh_token.as_deref(), Some("refresh-2"));
    assert_eq!(saved.access_token, "access-2");
    assert!(!c.store.log.lock().unwrap().contains(&"delete"));
}

#[test]
fn cache_store_turning_readable_with_a_different_token_wins() {
    let c = connected();
    c.fake.state.lock().unwrap().rotate = true;
    c.bearer().unwrap();
    c.down(true);
    c.reject();
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    let mut other = c.store.get(c.account()).unwrap();
    other.refresh_token = Some("refresh-elsewhere".into());
    other.access_token = "access-elsewhere".into();
    c.store
        .inner
        .save(c.account(), &other, Instant::now())
        .unwrap();
    c.down(false);
    c.cache().lock().unwrap().next_retry = Instant::now();
    assert_eq!(c.bearer().unwrap(), "Bearer access-elsewhere");
    let saved = c.store.get(c.account()).unwrap();
    assert_eq!(saved.refresh_token.as_deref(), Some("refresh-elsewhere"));
}

#[test]
fn cache_save_after_refresh_compares_even_when_the_keychain_unlocks_mid_call() {
    let c = connected();
    c.fake.state.lock().unwrap().rotate = true;
    c.bearer().unwrap();
    c.reject();
    let mut other = c.store.get(c.account()).unwrap();
    other.refresh_token = Some("refresh-elsewhere".into());
    other.access_token = "access-elsewhere".into();
    c.store
        .inner
        .save(c.account(), &other, Instant::now())
        .unwrap();
    // The reload under the lock fails; the compare read before the save succeeds.
    c.store.failing_loads.store(1, Ordering::SeqCst);
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 1);
    let saved = c.store.get(c.account()).unwrap();
    assert_eq!(saved.refresh_token.as_deref(), Some("refresh-elsewhere"));
    assert_eq!(c.bearer().unwrap(), "Bearer access-elsewhere");
}

#[test]
fn cache_reconnect_wins_over_cached_and_unsaved_tokens() {
    let c = connected();
    c.fake.state.lock().unwrap().rotate = true;
    assert_eq!(c.bearer().unwrap(), "Bearer access-0");
    let first = c.metadata().login_id;
    c.service
        .login_static(
            &c.provider,
            Some(ClientSecret::new("second-id", "second-secret").unwrap()),
            opener,
            |_| {},
        )
        .unwrap();
    assert_ne!(c.metadata().login_id, first);
    assert_eq!(c.bearer().unwrap(), "Bearer access-L1");
    c.reject();
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    assert_eq!(
        c.fake.token_forms().last().unwrap()["client_id"],
        "second-id"
    );
    // A pending save of one login never lands on the next login's item.
    c.down(true);
    c.reject();
    c.bearer().unwrap();
    c.down(false);
    c.service
        .login_static(
            &c.provider,
            Some(ClientSecret::new("third-id", "third-secret").unwrap()),
            opener,
            |_| {},
        )
        .unwrap();
    c.cache().lock().unwrap().next_retry = Instant::now();
    assert_eq!(c.bearer().unwrap(), "Bearer access-L2");
    let saved = c.store.get(c.account()).unwrap();
    assert_eq!(saved.client_id, "third-id");
    assert_eq!(saved.refresh_token.as_deref(), Some("refresh-L2"));
}

#[test]
fn cache_logout_between_check_and_lock_recreates_nothing() {
    let c = connected();
    c.reject();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(
            c.service
                .root
                .join(format!("{}.lock", c.provider.identity.file_key)),
        )
        .unwrap();
    use std::os::fd::AsRawFd;
    // SAFETY: the test owns the descriptor and keeps it alive while locked.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let cache = c.cache();
    let worker = thread::spawn(move || cache.lock().unwrap().headers().map(|_| ()));
    thread::sleep(Duration::from_millis(100));
    std::fs::remove_file(
        c.service
            .root
            .join(format!("{}.json", c.provider.identity.file_key)),
    )
    .unwrap();
    c.store.inner.delete(c.account(), Instant::now()).unwrap();
    drop(lock);
    assert_eq!(worker.join().unwrap(), Err(Error::NeedsLogin));
    assert!(c.store.get(c.account()).is_none());
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 0);
}

#[test]
fn cache_invalid_grant_needs_login_and_deletes_nothing() {
    let c = connected();
    c.fake.state.lock().unwrap().refuse = true;
    c.reject();
    assert_eq!(c.bearer(), Err(Error::NeedsLogin));
    assert_eq!(c.bearer(), Err(Error::NeedsLogin));
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 1);
    assert!(c.metadata().needs_login);
    assert!(c.store.get(c.account()).is_some());
    assert!(!c.store.log.lock().unwrap().contains(&"delete"));
    assert_eq!(c.service.status(&c.provider.identity), Status::NeedsLogin);
}

#[test]
fn cache_is_shared_per_login_and_outlives_its_clients() {
    let c = connected();
    assert!(Arc::ptr_eq(&c.cache(), &c.cache()));
    c.reject();
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 1);
    c.down(true);
    assert_eq!(c.bearer().unwrap(), "Bearer access-1");
    let other = Service::new(c.store.clone(), c.root.path().join("other"));
    assert!(!Arc::ptr_eq(
        &c.cache(),
        &TokenCache::shared(&other, &c.provider)
    ));
}

#[test]
fn cache_with_nothing_cached_and_store_unavailable_is_unavailable() {
    let c = connected();
    c.down(true);
    assert_eq!(c.bearer(), Err(Error::Unavailable));
    assert_eq!(
        c.service.status(&c.provider.identity),
        Status::Error(Error::Unavailable)
    );
}

#[test]
fn static_logout_revokes_then_deletes() {
    let c = connected();
    assert_eq!(c.bearer().unwrap(), "Bearer access-0");
    assert_eq!(c.service.logout(&c.provider.identity), Ok(None));
    assert_eq!(*c.store.log.lock().unwrap(), ["save", "revoke", "delete"]);
    let forms = c.fake.state.lock().unwrap().forms.clone();
    let (path, revoke) = forms.last().unwrap();
    assert_eq!(path, "/revoke");
    assert_eq!(revoke.len(), 1);
    assert_eq!(revoke["token"], "refresh-0");
    assert_eq!(c.bearer(), Err(Error::NeedsLogin));
    assert_eq!(c.service.owns(&c.provider.identity), Ok(false));
}

#[test]
fn header_helper_refuses_static_logins() {
    let c = connected();
    let identity = &c.provider.identity;
    let (code, out, reason) = helper::output(c.service.headers(identity));
    assert_eq!(
        (code, out.as_str(), reason),
        (1, "", Some(Error::NotServed))
    );
    let lock =
        std::fs::File::open(c.service.root.join(format!("{}.lock", identity.file_key))).unwrap();
    use std::os::fd::AsRawFd;
    // SAFETY: the test owns the descriptor and keeps it alive while locked.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let mut value = c.store.get(c.account()).unwrap();
    value.expires_at = now() + 30;
    c.store
        .inner
        .save(c.account(), &value, Instant::now())
        .unwrap();
    assert_eq!(c.service.headers(identity).unwrap_err(), Error::NotServed);
    drop(lock);
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 0);
}

/// Replaces the DCR metadata with a static login's right after the helper's first load.
struct Swap {
    inner: Arc<TestStore>,
    path: std::path::PathBuf,
    metadata: Vec<u8>,
    swapped: AtomicBool,
}
impl TokenStore for Swap {
    fn load(&self, account: &str, deadline: Instant) -> Result<Option<Credentials>> {
        let loaded = self.inner.load(account, deadline);
        if !self.swapped.swap(true, Ordering::SeqCst) {
            std::fs::write(&self.path, &self.metadata).unwrap();
        }
        loaded
    }
    fn save(&self, _: &str, _: &Credentials, _: Instant) -> Result<()> {
        panic!("never saves")
    }
    fn writable(&self, _: &str, _: Instant) -> Result<()> {
        panic!("never refreshes")
    }
    fn delete(&self, _: &str, _: Instant) -> Result<()> {
        panic!("never deletes")
    }
}

#[test]
fn static_login_replacing_a_dcr_login_is_never_served() {
    let c = connected();
    let identity = &c.provider.identity;
    let path = c.service.root.join(format!("{}.json", identity.file_key));
    let static_metadata = std::fs::read(&path).unwrap();
    let mut dcr = c.metadata();
    dcr.static_client = false;
    dcr.login_id = None;
    std::fs::write(&path, serde_json::to_vec(&dcr).unwrap()).unwrap();
    assert_eq!(c.bearer(), Err(Error::NeedsLogin));
    let mut value = c.store.get(c.account()).unwrap();
    value.expires_at = now().saturating_sub(1);
    c.store
        .inner
        .save(c.account(), &value, Instant::now())
        .unwrap();
    let swap = Service::new(
        Arc::new(Swap {
            inner: c.store.clone(),
            path: path.clone(),
            metadata: static_metadata,
            swapped: AtomicBool::new(false),
        }),
        c.service.root.clone(),
    );
    assert_eq!(swap.headers(identity).unwrap_err(), Error::NotServed);
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 0);
}

#[test]
fn edited_metadata_endpoints_are_never_used() {
    let c = connected();
    let path = c
        .service
        .root
        .join(format!("{}.json", c.provider.identity.file_key));
    let mut metadata = c.metadata();
    metadata.token_endpoint = format!("{}/elsewhere", c.fake.url);
    std::fs::write(&path, serde_json::to_vec(&metadata).unwrap()).unwrap();
    assert_eq!(c.bearer(), Err(Error::NeedsLogin));
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 0);
}

#[test]
fn gmail_provider_is_https_and_fixed() {
    let gmail = StaticProvider::gmail();
    assert_eq!(gmail.identity.url.as_str(), "https://gmail.googleapis.com/");
    assert!(gmail.identity.account.starts_with("gmail|"));
    for endpoint in [
        &gmail.issuer,
        &gmail.authorization,
        &gmail.token,
        &gmail.revocation,
    ] {
        assert_eq!(gmail.identity.endpoint(endpoint).unwrap().scheme(), "https");
    }
    assert_eq!(
        gmail.scope,
        "https://www.googleapis.com/auth/gmail.readonly"
    );
}

#[test]
#[should_panic(expected = "tests must never reach Google")]
fn tests_cannot_log_in_to_google() {
    let root = tempfile::tempdir().unwrap();
    let service = Service::new(Arc::new(TestStore::default()), root.path().into());
    let client = ClientSecret::new("fake-id", "fake-secret").unwrap();
    let _ = service.login_static(&StaticProvider::gmail(), Some(client), |_| Ok(()), |_| {});
}

#[test]
fn secret_holders_redact_debug() {
    let c = connected();
    let client = ClientSecret::new("visible-id", "visible-secret").unwrap();
    let headers = c.cache().lock().unwrap().headers().unwrap();
    let printed = format!("{client:?} {headers:?}");
    for secret in ["visible-id", "visible-secret", "access-0"] {
        assert!(!printed.contains(secret), "{printed}");
    }
}
