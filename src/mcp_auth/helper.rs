//! Header-helper orchestration: exit 2 is a definitive login need; the helper never deletes.
use super::{
    ClientSecret, Credentials, Error, Identity, Metadata, Result, StaticProvider, now, oauth,
    remaining,
    store::{KeychainStore, TokenStore},
};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Headers {
    pub(crate) authorization: String,
    pub warning: Option<Error>,
}
impl std::fmt::Debug for Headers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Headers([redacted])")
    }
}
impl Headers {
    pub(super) fn new(value: &Credentials, warning: Option<Error>) -> Self {
        Self {
            authorization: format!("Bearer {}", value.access_token),
            warning,
        }
    }
    pub fn into_map(self) -> BTreeMap<String, String> {
        BTreeMap::from([("Authorization".into(), self.authorization)])
    }
}
#[derive(Clone)]
pub struct Service {
    pub(crate) store: Arc<dyn TokenStore>,
    pub(crate) root: PathBuf,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    LoggedIn {
        expires_at: u64,
        lifetime: Option<u64>,
    },
    NeedsLogin,
    Error(Error),
}

impl Service {
    /// Explicit construction keeps examples and tests away from production storage.
    pub fn new(store: Arc<dyn TokenStore>, root: PathBuf) -> Self {
        Self { store, root }
    }
    pub fn production() -> Result<Self> {
        let root = production_root(directories::BaseDirs::new().map(|b| b.data_dir().to_owned()))?;
        Ok(Self::new(
            Arc::new(KeychainStore::new("Stronghold MCP")?),
            root,
        ))
    }
    fn path(&self, identity: &Identity, suffix: &str) -> PathBuf {
        self.root.join(format!("{}.{}", identity.file_key, suffix))
    }
    pub(super) fn metadata(&self, identity: &Identity) -> Result<Option<Metadata>> {
        let bytes = read_private(&self.path(identity, "json"))?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        let m: Metadata = serde_json::from_slice(&bytes).map_err(|_| Error::Storage)?;
        if m.url != identity.url.as_str() {
            return Err(Error::NeedsLogin);
        }
        identity.endpoint(&m.issuer)?;
        identity.endpoint(&m.token_endpoint)?;
        if let Some(u) = &m.revocation_endpoint {
            identity.endpoint(u)?;
        }
        Ok(Some(m))
    }
    pub(super) fn write_metadata(&self, identity: &Identity, metadata: &Metadata) -> Result<()> {
        let bytes = serde_json::to_vec(metadata).map_err(|_| Error::Storage)?;
        atomic_write(&self.root, &self.path(identity, "json"), &bytes)
    }
    pub(super) fn load(
        &self,
        identity: &Identity,
        deadline: Instant,
    ) -> Result<(Metadata, Credentials)> {
        let metadata = self.metadata(identity)?.ok_or(Error::NeedsLogin)?;
        if metadata.needs_login {
            return Err(Error::NeedsLogin);
        }
        let value = self
            .store
            .load(&identity.account, deadline)?
            .ok_or(Error::NeedsLogin)?;
        if value.url_hash != identity.hash
            || value.issuer != metadata.issuer
            || !value.valid_secrets()
        {
            return Err(Error::NeedsLogin);
        }
        Ok((metadata, value))
    }
    pub fn owns(&self, identity: &Identity) -> Result<bool> {
        Ok(self.metadata(identity)?.is_some())
    }
    pub fn status(&self, identity: &Identity) -> Status {
        match self.load(identity, Instant::now() + Duration::from_secs(2)) {
            Ok((_, c)) if c.valid(now()) || c.refresh_token.is_some() => Status::LoggedIn {
                expires_at: c.expires_at,
                lifetime: c.lifetime,
            },
            Ok(_) | Err(Error::NeedsLogin) => Status::NeedsLogin,
            Err(e) => Status::Error(e),
        }
    }
    pub fn headers(&self, identity: &Identity) -> Result<Headers> {
        self.headers_with_budget(identity, Duration::from_secs(9))
    }
    pub(crate) fn headers_with_budget(
        &self,
        identity: &Identity,
        budget: Duration,
    ) -> Result<Headers> {
        let deadline = Instant::now() + budget;
        // Static-client tokens stay in-process. The raw metadata is checked first, so a flagged
        // static login isn't reported as needing login; every loaded pair is checked too, since
        // a static login can replace a DCR one between loads.
        if self
            .metadata(identity)
            .ok()
            .flatten()
            .is_some_and(|m| m.static_client)
        {
            return Err(Error::NotServed);
        }
        let dcr = |loaded: Result<(Metadata, Credentials)>| match loaded {
            Ok((m, _)) if m.static_client => Err(Error::NotServed),
            loaded => loaded,
        };
        let initial = dcr(self.load(
            identity,
            deadline.min(Instant::now() + Duration::from_secs(1)),
        ));
        match &initial {
            Ok((_, value)) if value.valid(now()) && !value.refresh_due(now()) => {
                return Ok(Headers::new(value, None));
            }
            Err(e) if *e != Error::NeedsLogin => return Err(*e),
            _ => {}
        }
        let fallback = initial
            .as_ref()
            .ok()
            .map(|(_, c)| c)
            .filter(|c| c.valid(now()));
        let lock = self.try_lock(identity)?;
        let _lock = match (lock, fallback) {
            (Some(lock), _) => lock,
            (None, Some(value)) => return Ok(Headers::new(value, None)),
            (None, None) => self.lock(
                identity,
                deadline
                    .checked_sub(Duration::from_millis(1500))
                    .ok_or(Error::Timeout)?,
            )?,
        };
        let (mut metadata, old) = dcr(self.load(
            identity,
            deadline.min(Instant::now() + Duration::from_secs(1)),
        ))?;
        let serve_or = |error| {
            if old.valid(now()) {
                Ok(Headers::new(&old, Some(error)))
            } else {
                Err(error)
            }
        };
        if !old.refresh_due(now()) && old.valid(now()) {
            return Ok(Headers::new(&old, None));
        }
        if old.refresh_token.is_none() {
            return if old.valid(now()) {
                Ok(Headers::new(&old, None))
            } else {
                Err(Error::NeedsLogin)
            };
        }
        if let Err(error) = self.store.writable(
            &identity.account,
            deadline.min(Instant::now() + Duration::from_secs(1)),
        ) {
            return serve_or(error);
        }
        // Reserve three seconds for HTTP and two for saving a rotated token.
        if remaining(deadline).unwrap_or_default() < Duration::from_secs(5) {
            return serve_or(Error::Timeout);
        }
        match oauth::refresh(identity, &metadata, &old, Duration::from_secs(3)) {
            Ok(value) => {
                // Rotation has already happened remotely: always attempt persistence and serve it.
                let warning = self
                    .store
                    .save(
                        &identity.account,
                        &value,
                        Instant::now() + Duration::from_secs(2),
                    )
                    .err();
                Ok(Headers::new(&value, warning))
            }
            Err(Error::Refused) => {
                metadata.needs_login = true;
                let _ = self.write_metadata(identity, &metadata);
                Err(Error::NeedsLogin)
            }
            Err(error) => serve_or(error),
        }
    }
    pub fn login(
        &self,
        identity: &Identity,
        opener: impl FnOnce(&url::Url) -> Result<()>,
        progress: impl Fn(&str),
    ) -> Result<()> {
        {
            let deadline = Instant::now() + Duration::from_secs(3);
            let _lock = self.lock(identity, deadline)?;
            self.store.writable(&identity.account, deadline)?;
        }
        let (metadata, credentials) = oauth::login(identity, opener, progress)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let _lock = self.lock(identity, deadline)?;
        self.store.save(&identity.account, &credentials, deadline)?;
        self.write_metadata(identity, &metadata)?;
        remove_file(&self.path(identity, "episode"))?;
        Ok(())
    }
    /// Logs in a pre-registered client; `None` reuses the client stored with the previous login.
    pub fn login_static(
        &self,
        provider: &StaticProvider,
        client: Option<ClientSecret>,
        opener: impl FnOnce(&url::Url) -> Result<()>,
        progress: impl Fn(&str),
    ) -> Result<()> {
        let identity = &provider.identity;
        let client = {
            let deadline = Instant::now() + Duration::from_secs(3);
            let _lock = self.lock(identity, deadline)?;
            self.store.writable(&identity.account, deadline)?;
            match client {
                Some(client) => client,
                None => self.stored_client(identity, deadline)?,
            }
        };
        let (metadata, credentials) = oauth::login_static(provider, &client, opener, progress)?;
        // Consent is already given: wait out a refresh holding the lock, then save on its own budget.
        let _lock = self.lock(identity, Instant::now() + Duration::from_secs(15))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        self.store.save(&identity.account, &credentials, deadline)?;
        self.write_metadata(identity, &metadata)?;
        remove_file(&self.path(identity, "episode"))?;
        Ok(())
    }
    fn stored_client(&self, identity: &Identity, deadline: Instant) -> Result<ClientSecret> {
        let stored = match self.store.load(&identity.account, deadline) {
            Ok(stored) => stored,
            Err(Error::NeedsLogin) => None,
            Err(error) => return Err(error),
        };
        stored
            .filter(|c| c.url_hash == identity.hash)
            .and_then(|c| ClientSecret::new(&c.client_id, c.client_secret.as_deref()?).ok())
            .ok_or(Error::NoClient)
    }
    /// A revocation failure is returned as a warning after local logout succeeds.
    pub fn logout(&self, identity: &Identity) -> Result<Option<Error>> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let _lock = self.lock(identity, deadline)?;
        let metadata = self.metadata(identity).ok().flatten();
        let value = match self.store.load(&identity.account, deadline) {
            Ok(value) => value,
            Err(Error::NeedsLogin) => None,
            Err(error) => return Err(error),
        };
        let warning = match (&metadata, &value) {
            (Some(m), Some(c)) if c.url_hash == identity.hash && c.issuer == m.issuer => {
                oauth::revoke(identity, m, c).err()
            }
            _ => None,
        };
        self.store.delete(&identity.account, deadline)?;
        remove_file(&self.path(identity, "json"))?;
        // An intentional logout must not nag until the next login resets the episode.
        atomic_write(&self.root, &self.path(identity, "episode"), b"notified")?;
        Ok(warning)
    }
    pub fn begin_episode(&self, identity: &Identity) -> Result<bool> {
        let _lock = self.lock(identity, Instant::now() + Duration::from_millis(100))?;
        match self.load(identity, Instant::now() + Duration::from_secs(1)) {
            Ok((_, value)) if value.valid(now()) || value.refresh_token.is_some() => {
                return Ok(false);
            }
            Err(error) if error != Error::NeedsLogin => return Err(error),
            _ => {}
        }
        if read_private(&self.path(identity, "episode"))?.is_some() {
            return Ok(false);
        }
        atomic_write(&self.root, &self.path(identity, "episode"), b"notified")?;
        Ok(true)
    }
    fn try_lock(&self, identity: &Identity) -> Result<Option<Lock>> {
        private_dir(&self.root)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.path(identity, "lock"))
            .map_err(|_| Error::Storage)?;
        // SAFETY: the live File owns the descriptor throughout the lock's lifetime.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(Lock(file)));
        }
        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(Error::Storage)
        }
    }
    pub(super) fn lock(&self, identity: &Identity, deadline: Instant) -> Result<Lock> {
        loop {
            if let Some(lock) = self.try_lock(identity)? {
                return Ok(lock);
            }
            remaining(deadline)?;
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
pub(super) struct Lock(File);
impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: the descriptor remains owned by this guard until after unlocking.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}
pub(crate) fn production_root(base: Option<PathBuf>) -> Result<PathBuf> {
    base.filter(|p| p.is_absolute())
        .map(|p| p.join("Stronghold MCP"))
        .ok_or(Error::Storage)
}
fn private_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if !m.is_dir() || m.file_type().is_symlink() => return Err(Error::Storage),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|_| Error::Storage)?;
        }
        Err(_) => return Err(Error::Storage),
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|_| Error::Storage)
}
fn read_private(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::Storage),
    };
    let mut bytes = Vec::new();
    file.take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Storage)?;
    if bytes.len() > 65536 {
        return Err(Error::Storage);
    }
    Ok(Some(bytes))
}
fn atomic_write(root: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    private_dir(root)?;
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|_| Error::Storage)?;
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|_| Error::Storage)?;
    temp.write_all(bytes).map_err(|_| Error::Storage)?;
    temp.as_file().sync_all().map_err(|_| Error::Storage)?;
    temp.persist(path).map_err(|_| Error::Storage)?;
    Ok(())
}
fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Error::Storage),
    }
}

/// Exact command used for managed CLI definitions; the URL argument is required by Codex.
pub fn header_helper_command(name: &str, url: &str, explicit_url: bool) -> Result<String> {
    let identity = Identity::new(name, url)?;
    let home = directories::BaseDirs::new().ok_or(Error::Storage)?;
    let executable = home.home_dir().join(".cargo/bin/stronghold");
    let executable = executable.to_str().ok_or(Error::Storage)?;
    let mut command = format!(
        "{} mcp-headers {}",
        crate::spawn::shell_quote(executable),
        crate::spawn::shell_quote(name)
    );
    if explicit_url {
        command.push_str(&format!(
            " --url {}",
            crate::spawn::shell_quote(identity.url.as_str())
        ));
    }
    Ok(command)
}

pub fn run_cli(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("mcp-headers") {
        return None;
    }
    let env = std::env::var("CLAUDE_CODE_MCP_SERVER_URL").ok();
    let identity = cli_identity(&args[1..], env.as_deref());
    let outcome = identity
        .as_ref()
        .map_err(|e| *e)
        .and_then(|i| Service::production()?.headers(i));
    let (code, stdout, reason) = output(outcome);
    if let Some(reason) = reason {
        eprintln!("stronghold: {reason}");
    }
    if !stdout.is_empty() {
        print!("{stdout}");
    }
    if code == 2
        && let Ok(identity) = identity
    {
        signal_login(&identity);
    }
    Some(code)
}
pub(crate) fn cli_identity(args: &[String], env: Option<&str>) -> Result<Identity> {
    let (name, explicit) = match args {
        [name] => (name.as_str(), None),
        [name, flag, url] if flag == "--url" => (name.as_str(), Some(url.as_str())),
        _ => return Err(Error::Identity),
    };
    let identity = Identity::new(name, explicit.or(env).ok_or(Error::Identity)?)?;
    if let Some(env) = env
        && Identity::new(name, env)? != identity
    {
        return Err(Error::Identity);
    }
    Ok(identity)
}
pub(crate) fn output(result: Result<Headers>) -> (i32, String, Option<Error>) {
    match result {
        Ok(headers) => {
            let warning = headers.warning;
            (
                0,
                format!("{}\n", serde_json::to_string(&headers.into_map()).unwrap()),
                warning,
            )
        }
        Err(e) => (
            if e == Error::NeedsLogin { 2 } else { 1 },
            String::new(),
            Some(e),
        ),
    }
}
fn signal_login(identity: &Identity) {
    let identity = identity.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(mut stream) = UnixStream::connect(crate::control::socket_path()) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));
            let request = serde_json::json!({
                "v": 1, "id": "mcp-headers", "method": "mcp_needs_login",
                "params": {"name": identity.name, "url": identity.url.as_str()}
            });
            let _ = writeln!(stream, "{request}");
        }
        let _ = tx.send(());
    });
    // A full socket backlog must not hold up the short-lived helper process.
    let _ = rx.recv_timeout(Duration::from_millis(100));
}
