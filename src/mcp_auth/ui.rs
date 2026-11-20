//! Background login state; rendering never waits on Keychain or network operations.
use super::{ClientSecret, Error, Identity, Result, Service, StaticProvider, helper::Status};
use crate::mcp_servers::{AuthHeaders, AuthUnavailable, ServerView, Snapshot};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

pub const TARGET: &str = "mcp-login:";
pub fn provider(service: Service) -> AuthHeaders {
    Arc::new(move |name, raw| {
        let identity = match Identity::new(name, raw) {
            Ok(i) => i,
            Err(_) => return Ok(BTreeMap::new()),
        };
        match service.owns(&identity) {
            Ok(false) => Ok(BTreeMap::new()),
            Ok(true) => service
                .headers(&identity)
                .map(|h| h.into_map())
                .map_err(|e| {
                    if e == Error::NeedsLogin {
                        AuthUnavailable::NeedsLogin
                    } else {
                        AuthUnavailable::Unavailable
                    }
                }),
            Err(Error::NeedsLogin) => Err(AuthUnavailable::NeedsLogin),
            Err(_) => Err(AuthUnavailable::Unavailable),
        }
    })
}
#[derive(Clone, Debug)]
pub enum RowState {
    Status(Status),
    Working(String),
    Error(Error),
    LoggedOut(Option<Error>),
}
enum Job {
    Login,
    Logout,
    LoginStatic(Box<(StaticProvider, Option<ClientSecret>)>),
}
enum Update {
    Status(Identity, u64, Status, bool),
    Progress(Identity, String),
    Done(Identity, Result<Option<Error>>, bool),
    Notice(String),
}
pub struct Runtime {
    service: Option<Result<Service>>,
    pub states: BTreeMap<String, RowState>,
    active: HashSet<String>,
    owned: HashSet<String>,
    checking: HashSet<String>,
    generations: BTreeMap<String, u64>,
    tx: Sender<Update>,
    rx: Receiver<Update>,
    next_check: Instant,
    pending_status: HashSet<String>,
    // Logins outside the MCP snapshot, with their next status read; `tick` keeps their states.
    tracked: BTreeMap<String, Instant>,
}
impl Default for Runtime {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            service: None,
            states: BTreeMap::new(),
            active: HashSet::new(),
            owned: HashSet::new(),
            checking: HashSet::new(),
            generations: BTreeMap::new(),
            tx,
            rx,
            next_check: Instant::now(),
            pending_status: HashSet::new(),
            tracked: BTreeMap::new(),
        }
    }
}
impl Runtime {
    pub fn configure(&mut self, service: Result<Service>) {
        self.service = Some(service);
    }
    pub fn tick(
        &mut self,
        snapshot: &Snapshot,
        ctx: &egui::Context,
        visible: bool,
    ) -> (Vec<String>, Vec<String>) {
        let identities = identities(snapshot);
        let mut keys: HashSet<_> = identities.iter().map(|i| i.file_key.clone()).collect();
        keys.extend(self.tracked.keys().cloned());
        self.states.retain(|k, _| keys.contains(k));
        let mut probes = Vec::new();
        let mut notices = Vec::new();
        while let Ok(update) = self.rx.try_recv() {
            match update {
                Update::Status(identity, generation, status, owned) => {
                    self.checking.remove(&identity.file_key);
                    if keys.contains(&identity.file_key)
                        && self
                            .generations
                            .get(&identity.file_key)
                            .copied()
                            .unwrap_or(0)
                            == generation
                        && !self.active.contains(&identity.file_key)
                    {
                        if owned {
                            self.owned.insert(identity.file_key.clone());
                        } else {
                            self.owned.remove(&identity.file_key);
                        }
                        self.states
                            .insert(identity.file_key, RowState::Status(status));
                    }
                }
                Update::Progress(identity, text) if keys.contains(&identity.file_key) => {
                    self.states
                        .insert(identity.file_key, RowState::Working(text));
                }
                Update::Done(identity, result, login) => {
                    self.active.remove(&identity.file_key);
                    if keys.contains(&identity.file_key) {
                        match result {
                            Ok(warning) => {
                                let tracked = self.tracked.get_mut(&identity.file_key);
                                let mcp = tracked.is_none();
                                match tracked {
                                    Some(next_read) => *next_read = Instant::now(),
                                    None => {
                                        self.pending_status.insert(identity.file_key.clone());
                                    }
                                }
                                self.states.remove(&identity.file_key);
                                if login {
                                    self.owned.insert(identity.file_key.clone());
                                    if mcp {
                                        probes.push(identity.name);
                                    }
                                } else {
                                    self.owned.remove(&identity.file_key);
                                    self.states
                                        .insert(identity.file_key, RowState::LoggedOut(warning));
                                }
                            }
                            Err(e) => {
                                self.states.insert(identity.file_key, RowState::Error(e));
                            }
                        }
                        self.next_check = Instant::now() + Duration::from_secs(2);
                    }
                }
                Update::Notice(name) => notices.push(name),
                _ => {}
            }
        }
        let periodic = visible
            && (Instant::now() >= self.next_check
                || identities.iter().any(|i| {
                    !self.states.contains_key(&i.file_key)
                        && !self.checking.contains(&i.file_key)
                        && !self.active.contains(&i.file_key)
                }));
        if periodic {
            self.next_check = Instant::now() + Duration::from_secs(30);
        } else if !visible {
            self.next_check = Instant::now();
        }
        for identity in identities {
            if (!periodic && !self.pending_status.contains(&identity.file_key))
                || self.active.contains(&identity.file_key)
                || !self.checking.insert(identity.file_key.clone())
            {
                continue;
            }
            self.pending_status.remove(&identity.file_key);
            self.read_status(identity, ctx);
        }
        if !self.active.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        (probes, notices)
    }
    /// Reads a login outside the MCP snapshot at most every 30 s while its owner draws it.
    pub fn watch(&mut self, identity: &Identity, ctx: &egui::Context) {
        let key = &identity.file_key;
        let due = self.tracked.get(key).is_none_or(|t| Instant::now() >= *t);
        if !due || self.active.contains(key) || !self.checking.insert(key.clone()) {
            return;
        }
        self.tracked
            .insert(key.clone(), Instant::now() + Duration::from_secs(30));
        self.read_status(identity.clone(), ctx);
    }
    /// The drawn state of `identity` and whether a login is stored for it.
    pub fn state(&self, identity: &Identity) -> (RowState, bool) {
        let state = self.states.get(&identity.file_key).cloned();
        (
            state.unwrap_or_else(|| RowState::Working("Checking Keychain…".into())),
            self.owned.contains(&identity.file_key),
        )
    }
    pub fn service(&self) -> Option<Service> {
        self.service.as_ref()?.as_ref().ok().cloned()
    }
    pub fn login_static(
        &mut self,
        provider: StaticProvider,
        client: Option<ClientSecret>,
        ctx: egui::Context,
    ) {
        let identity = provider.identity.clone();
        self.start(
            identity,
            Job::LoginStatic(Box::new((provider, client))),
            ctx,
        );
    }
    pub fn logout(&mut self, identity: Identity, ctx: egui::Context) {
        self.start(identity, Job::Logout, ctx);
    }
    fn read_status(&self, identity: Identity, ctx: &egui::Context) {
        let generation = self
            .generations
            .get(&identity.file_key)
            .copied()
            .unwrap_or(0);
        let service = self.service.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let owned = service
                .as_ref()
                .and_then(|s| s.as_ref().ok())
                .is_some_and(|s| s.owns(&identity) != Ok(false));
            let status = match service {
                Some(Ok(s)) => s.status(&identity),
                Some(Err(e)) => Status::Error(e),
                None => Status::NeedsLogin,
            };
            let _ = tx.send(Update::Status(identity, generation, status, owned));
            ctx.request_repaint();
        });
    }
    pub fn row(&mut self, ui: &mut egui::Ui, server: &ServerView) {
        let mut seen = HashSet::new();
        for endpoint in &server.endpoints {
            if endpoint.status == crate::mcp_servers::Status::Disabled {
                continue;
            }
            let Some(raw) = endpoint.canonical_url.as_deref() else {
                continue;
            };
            let Ok(identity) = Identity::new(&server.name, raw) else {
                continue;
            };
            if !seen.insert(identity.file_key.clone()) {
                continue;
            }
            let state = self
                .states
                .get(&identity.file_key)
                .cloned()
                .unwrap_or(RowState::Status(Status::NeedsLogin));
            if let Some(login) = controls(
                ui,
                &state,
                self.service.is_some(),
                self.owned.contains(&identity.file_key),
                endpoint.source.title(),
            ) {
                let job = if login { Job::Login } else { Job::Logout };
                self.start(identity, job, ui.ctx().clone());
            }
        }
    }
    fn start(&mut self, identity: Identity, job: Job, ctx: egui::Context) {
        let login = !matches!(job, Job::Logout);
        if !self.active.insert(identity.file_key.clone()) {
            return;
        }
        *self
            .generations
            .entry(identity.file_key.clone())
            .or_default() += 1;
        let service = self.service.clone();
        let tx = self.tx.clone();
        self.states.insert(
            identity.file_key.clone(),
            RowState::Working(
                if login {
                    "Starting login…"
                } else {
                    "Logging out…"
                }
                .into(),
            ),
        );
        std::thread::spawn(move || {
            let progress = |text: &str| {
                let _ = tx.send(Update::Progress(identity.clone(), text.into()));
                ctx.request_repaint();
            };
            let result = match (service, job) {
                (Some(Ok(service)), Job::Login) => service
                    .login(&identity, open_browser, progress)
                    .map(|_| None),
                (Some(Ok(service)), Job::LoginStatic(job)) => {
                    let (provider, client) = *job;
                    service
                        .login_static(&provider, client, open_browser, progress)
                        .map(|_| None)
                }
                (Some(Ok(service)), Job::Logout) => service.logout(&identity),
                (Some(Err(e)), _) => Err(e),
                (None, _) => Err(Error::Storage),
            };
            let _ = tx.send(Update::Done(identity, result, login));
            ctx.request_repaint();
        });
    }
    pub fn needs_login(&mut self, identity: Identity, ctx: egui::Context) {
        self.pending_status.insert(identity.file_key.clone());
        let Some(Ok(service)) = &self.service else {
            return;
        };
        let service = service.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            if service.begin_episode(&identity) == Ok(true) {
                let _ = tx.send(Update::Notice(identity.name));
                ctx.request_repaint();
            }
        });
    }
}
fn open_browser(url: &url::Url) -> Result<()> {
    let status = std::process::Command::new("/usr/bin/open")
        .arg(url.as_str())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|_| Error::Browser)?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Browser)
    }
}
fn identities(snapshot: &Snapshot) -> Vec<Identity> {
    snapshot
        .servers
        .iter()
        .flat_map(|s| {
            s.endpoints
                .iter()
                .filter(|e| e.status != crate::mcp_servers::Status::Disabled)
                .filter_map(|e| {
                    e.canonical_url
                        .as_ref()
                        .and_then(|u| Identity::new(&s.name, u).ok())
                })
        })
        .collect()
}
/// Shared by the app and the headless harness; returns a user-requested login/logout action.
pub fn controls(
    ui: &mut egui::Ui,
    state: &RowState,
    enabled: bool,
    owned: bool,
    source: &str,
) -> Option<bool> {
    let mut action = None;
    ui.vertical(|ui| {
        let (label, busy, logged_in) = match state {
            RowState::Status(Status::LoggedIn {
                expires_at,
                lifetime,
            }) => (
                match lifetime {
                    Some(life) => format!(
                        "Logged in (Stronghold) · token expires in {}s · lifetime {life}s",
                        expires_at.saturating_sub(super::now())
                    ),
                    None => "Logged in (Stronghold) · expiry unknown".into(),
                },
                false,
                true,
            ),
            RowState::Status(Status::NeedsLogin) | RowState::LoggedOut(None) => {
                ("Needs login".into(), false, false)
            }
            RowState::Status(Status::Error(e)) | RowState::Error(e) => {
                (e.to_string(), false, false)
            }
            RowState::LoggedOut(Some(e)) => (format!("Logged out · {e}"), false, false),
            RowState::Working(text) => (text.clone(), true, false),
        };
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
            }
            ui.add(
                egui::Label::new(egui::RichText::new(format!("{source}: {label}")).small()).wrap(),
            );
        });
        ui.horizontal(|ui| {
            if !logged_in
                && ui
                    .add_enabled(enabled && !busy, egui::Button::new("Log in"))
                    .clicked()
            {
                action = Some(true);
            }
            if owned
                && ui
                    .add_enabled(enabled && !busy, egui::Button::new("Log out"))
                    .clicked()
            {
                action = Some(false);
            }
        });
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_auth::{Credentials, store::TokenStore};
    use crate::mcp_servers::{EndpointView, Source, Transport};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Reads {
        total: AtomicUsize,
        blocked: Option<(String, Receiver<()>)>,
    }
    impl TokenStore for Reads {
        fn load(&self, account: &str, _: Instant) -> Result<Option<Credentials>> {
            self.total.fetch_add(1, Ordering::SeqCst);
            if let Some((blocked, release)) = &self.blocked
                && blocked == account
            {
                release.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            Ok(None)
        }
        fn save(&self, _: &str, _: &Credentials, _: Instant) -> Result<()> {
            panic!("status never saves")
        }
        fn writable(&self, _: &str, _: Instant) -> Result<()> {
            panic!("status never writes")
        }
        fn delete(&self, _: &str, _: Instant) -> Result<()> {
            panic!("status never deletes")
        }
    }

    #[test]
    fn closed_panel_reads_only_after_login_events() {
        let root = tempfile::tempdir().unwrap();
        let identity = Identity::new("fake", "https://example.com/mcp").unwrap();
        let metadata = super::super::Metadata {
            url: identity.url.to_string(),
            issuer: "https://example.com/".into(),
            token_endpoint: "https://example.com/token".into(),
            revocation_endpoint: None,
            scopes: vec![],
            needs_login: false,
            static_client: false,
            login_id: None,
        };
        std::fs::write(
            root.path().join(format!("{}.json", identity.file_key)),
            serde_json::to_vec(&metadata).unwrap(),
        )
        .unwrap();
        let reads = Arc::new(Reads::default());
        let mut runtime = Runtime::default();
        runtime.configure(Ok(Service::new(reads.clone(), root.path().to_owned())));
        let snapshot = Snapshot {
            loading: false,
            errors: vec![],
            servers: vec![ServerView {
                name: "fake".into(),
                presence: vec![Source::Claude],
                differs: false,
                endpoints: vec![EndpointView {
                    canonical_url: Some(identity.url.to_string()),
                    source: Source::Claude,
                    transport: Transport::Http,
                    status: crate::mcp_servers::Status::OAuthRequired,
                    reason: None,
                    tools_count: None,
                    last_checked_ms: None,
                    resource_metadata_hint: false,
                    detail: String::new(),
                    stderr_tail: String::new(),
                }],
            }],
        };
        let ctx = egui::Context::default();
        for _ in 0..10 {
            runtime.tick(&snapshot, &ctx, false);
        }
        assert_eq!(reads.total.load(Ordering::SeqCst), 0);
        runtime.tick(&snapshot, &ctx, true);
        let drain = |runtime: &mut Runtime| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !runtime.checking.is_empty() {
                runtime.tick(&snapshot, &ctx, false);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        drain(&mut runtime);
        assert_eq!(reads.total.load(Ordering::SeqCst), 1);
        runtime.next_check = Instant::now() - Duration::from_secs(60);
        for _ in 0..10 {
            runtime.tick(&snapshot, &ctx, false);
        }
        assert_eq!(reads.total.load(Ordering::SeqCst), 1);
        for login in [true, false] {
            let before = reads.total.load(Ordering::SeqCst);
            runtime
                .tx
                .send(Update::Done(identity.clone(), Ok(None), login))
                .unwrap();
            runtime.tick(&snapshot, &ctx, false);
            drain(&mut runtime);
            assert_eq!(reads.total.load(Ordering::SeqCst), before + 1);
        }
        runtime.needs_login(identity, ctx.clone());
        runtime.tick(&snapshot, &ctx, false);
        drain(&mut runtime);
        let deadline = Instant::now() + Duration::from_secs(2);
        while reads.total.load(Ordering::SeqCst) < 5 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(reads.total.load(Ordering::SeqCst), 5);
    }
    #[test]
    fn a_slow_status_read_does_not_restart_other_rows() {
        let root = tempfile::tempdir().unwrap();
        let slow = Identity::new("slow", "https://example.com/mcp").unwrap();
        let fast = Identity::new("fast", "https://example.com/mcp").unwrap();
        let (release, wait) = crossbeam_channel::bounded(1);
        let reads = Arc::new(Reads {
            total: AtomicUsize::new(0),
            blocked: Some((slow.account.clone(), wait)),
        });
        let mut runtime = Runtime::default();
        runtime.configure(Ok(Service::new(reads.clone(), root.path().to_owned())));
        let mut snapshot = Snapshot::default();
        for identity in [&slow, &fast] {
            let metadata = super::super::Metadata {
                url: identity.url.to_string(),
                issuer: "https://example.com/".into(),
                token_endpoint: "https://example.com/token".into(),
                revocation_endpoint: None,
                scopes: vec![],
                needs_login: false,
                static_client: false,
                login_id: None,
            };
            std::fs::write(
                root.path().join(format!("{}.json", identity.file_key)),
                serde_json::to_vec(&metadata).unwrap(),
            )
            .unwrap();
            snapshot.servers.push(ServerView {
                name: identity.name.clone(),
                presence: vec![Source::Claude],
                differs: false,
                endpoints: vec![EndpointView {
                    canonical_url: Some(identity.url.to_string()),
                    source: Source::Claude,
                    transport: Transport::Http,
                    status: crate::mcp_servers::Status::OAuthRequired,
                    reason: None,
                    tools_count: None,
                    last_checked_ms: None,
                    resource_metadata_hint: false,
                    detail: String::new(),
                    stderr_tail: String::new(),
                }],
            });
        }
        let ctx = egui::Context::default();
        runtime.tick(&snapshot, &ctx, true);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !runtime.states.contains_key(&fast.file_key) || reads.total.load(Ordering::SeqCst) < 2
        {
            runtime.tick(&snapshot, &ctx, true);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        for _ in 0..20 {
            runtime.tick(&snapshot, &ctx, true);
            std::thread::sleep(Duration::from_millis(2));
        }
        let calls_while_blocked = reads.total.load(Ordering::SeqCst);
        release.send(()).unwrap();
        while !runtime.checking.is_empty() {
            runtime.tick(&snapshot, &ctx, true);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(calls_while_blocked, 2);
        assert_eq!(reads.total.load(Ordering::SeqCst), 2);
    }
    #[test]
    fn tracked_identity_reads_on_its_own_timer() {
        let root = tempfile::tempdir().unwrap();
        let identity = Identity::new("gmail", "https://gmail.googleapis.com/").unwrap();
        let metadata = super::super::Metadata {
            url: identity.url.to_string(),
            issuer: "https://accounts.google.com".into(),
            token_endpoint: "https://oauth2.googleapis.com/token".into(),
            revocation_endpoint: None,
            scopes: vec![],
            needs_login: false,
            static_client: true,
            login_id: Some("one".into()),
        };
        std::fs::write(
            root.path().join(format!("{}.json", identity.file_key)),
            serde_json::to_vec(&metadata).unwrap(),
        )
        .unwrap();
        let reads = Arc::new(Reads::default());
        let mut runtime = Runtime::default();
        runtime.configure(Ok(Service::new(reads.clone(), root.path().to_owned())));
        let (ctx, snapshot) = (egui::Context::default(), Snapshot::default());
        let settle = |runtime: &mut Runtime| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !runtime.checking.is_empty() {
                runtime.tick(&snapshot, &ctx, false);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        for _ in 0..3 {
            for _ in 0..20 {
                runtime.watch(&identity, &ctx);
                runtime.tick(&snapshot, &ctx, false);
            }
            settle(&mut runtime);
        }
        assert_eq!(reads.total.load(Ordering::SeqCst), 1);
        assert!(matches!(
            runtime.state(&identity),
            (RowState::Status(Status::NeedsLogin), true)
        ));
        runtime
            .tx
            .send(Update::Done(identity.clone(), Ok(None), true))
            .unwrap();
        let (probes, _) = runtime.tick(&snapshot, &ctx, false);
        assert!(probes.is_empty());
        runtime.watch(&identity, &ctx);
        settle(&mut runtime);
        assert_eq!(reads.total.load(Ordering::SeqCst), 2);
    }
}
