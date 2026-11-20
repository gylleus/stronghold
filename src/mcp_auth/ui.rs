//! Background login state; rendering never waits on Keychain or network operations.
use super::{Error, Identity, Result, Service, helper::Status};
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
                    if matches!(e, Error::NeedsLogin | Error::NeedsLoginPersistence) {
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
        }
    }
}
impl Runtime {
    pub fn configure(&mut self, service: Result<Service>) {
        self.service = Some(service);
    }
    pub fn tick(&mut self, snapshot: &Snapshot, ctx: &egui::Context) -> (Vec<String>, Vec<String>) {
        let identities = identities(snapshot);
        let keys: HashSet<_> = identities.iter().map(|i| i.file_key.clone()).collect();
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
                                self.states.remove(&identity.file_key);
                                if login {
                                    self.owned.insert(identity.file_key.clone());
                                    probes.push(identity.name);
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
        if Instant::now() >= self.next_check
            || identities.iter().any(|i| {
                !self.states.contains_key(&i.file_key)
                    && !self.checking.contains(&i.file_key)
                    && !self.active.contains(&i.file_key)
            })
        {
            self.next_check = Instant::now() + Duration::from_secs(30);
            for identity in identities {
                if self.active.contains(&identity.file_key)
                    || !self.checking.insert(identity.file_key.clone())
                {
                    continue;
                }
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
        }
        if !self.active.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        (probes, notices)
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
                self.start(identity, login, ui.ctx().clone());
            }
        }
    }
    fn start(&mut self, identity: Identity, login: bool, ctx: egui::Context) {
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
            let result = match service {
                Some(Ok(service)) if login => service
                    .login(
                        &identity,
                        |url| {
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
                        },
                        |text| {
                            let _ = tx.send(Update::Progress(identity.clone(), text.into()));
                            ctx.request_repaint();
                        },
                    )
                    .map(|_| None),
                Some(Ok(service)) => service.logout(&identity),
                Some(Err(e)) => Err(e),
                None => Err(Error::Storage),
            };
            let _ = tx.send(Update::Done(identity, result, login));
            ctx.request_repaint();
        });
    }
    pub fn needs_login(&self, identity: Identity, ctx: egui::Context) {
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
