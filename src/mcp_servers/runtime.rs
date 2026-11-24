use super::{ConfigPaths, EndpointView, Snapshot, Source, Status, Transport, config, probe};
use crossbeam_channel::{Receiver, Sender};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone)]
enum Scope {
    Import,
    All,
    Http,
    Server(String),
}
enum Update {
    Imported(config::Inventory),
    Probed(String, EndpointView),
    Done,
    Edited(super::manage::Report, Scope),
}

pub struct Runtime {
    pub snapshot: Snapshot,
    pub edit_report: super::manage::Report,
    editing: bool,
    paths: ConfigPaths,
    auth_headers: Option<super::AuthHeaders>,
    inventory: Option<config::Inventory>,
    tx: Sender<Update>,
    rx: Receiver<Update>,
    cancel: Arc<probe::Cancellation>,
    busy: bool,
    pending: Option<Scope>,
    active: Scope,
    next_http: Instant,
}
impl Default for Runtime {
    fn default() -> Self {
        Self::new(ConfigPaths::default())
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.cancel.stop();
    }
}
impl Runtime {
    pub fn new(paths: ConfigPaths) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            snapshot: Snapshot::default(),
            edit_report: super::manage::Report::default(),
            editing: false,
            paths,
            auth_headers: None,
            inventory: None,
            tx,
            rx,
            cancel: probe::cancellation(),
            busy: false,
            pending: None,
            active: Scope::Import,
            next_http: Instant::now() + Duration::from_secs(600),
        }
    }
    pub fn set_auth_headers(&mut self, provider: super::AuthHeaders) {
        self.auth_headers = Some(provider);
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn editing(&self) -> bool {
        self.editing
    }
    pub fn edit(&mut self, operation: super::manage::Operation) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.editing = true;
        self.edit_report = super::manage::Report::default();
        let paths = self.paths.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let scope = if operation.is_add() {
                Scope::Server(operation.name().into())
            } else {
                Scope::Import
            };
            let report = super::manage::apply(&paths, &operation, |command| {
                super::manage::run_cli(&paths, command)
            });
            let _ = tx.send(Update::Edited(report, scope));
        });
    }
    pub fn refresh(&mut self) {
        self.start(Scope::All);
    }
    pub fn test(&mut self, name: &str) {
        self.start(Scope::Server(name.into()));
    }
    pub fn status(&mut self) -> serde_json::Value {
        self.tick();
        if self.inventory.is_none() && !self.busy {
            self.start(Scope::Import);
        }
        serde_json::to_value(&self.snapshot).unwrap()
    }
    pub fn tick(&mut self) {
        while let Ok(update) = self.rx.try_recv() {
            match update {
                Update::Imported(inventory) => {
                    let mut servers = inventory.views();
                    for row in &mut servers {
                        for view in &mut row.endpoints {
                            let new = find(&inventory, &row.name, view.source);
                            let old = self
                                .inventory
                                .as_ref()
                                .and_then(|i| find(i, &row.name, view.source));
                            if old == new
                                && old.is_some()
                                && let Some(previous) = self
                                    .snapshot
                                    .servers
                                    .iter()
                                    .find(|r| r.name == row.name)
                                    .and_then(|r| {
                                        r.endpoints.iter().find(|e| e.source == view.source)
                                    })
                            {
                                *view = previous.clone();
                            }
                            if new.is_some_and(|c| selected(&self.active, &row.name, c)) {
                                view.status = Status::Checking;
                                view.reason = None;
                                view.tools_count = None;
                            }
                        }
                    }
                    self.snapshot = Snapshot {
                        loading: false,
                        errors: inventory.errors.clone(),
                        servers,
                    };
                    self.inventory = Some(inventory);
                }
                Update::Probed(name, view) => {
                    if let Some(target) = self
                        .snapshot
                        .servers
                        .iter_mut()
                        .find(|s| s.name == name)
                        .and_then(|s| s.endpoints.iter_mut().find(|e| e.source == view.source))
                    {
                        *target = view;
                    }
                }
                Update::Edited(report, scope) => {
                    self.edit_report = report;
                    self.editing = false;
                    self.busy = false;
                    self.pending = Some(scope);
                }
                Update::Done => {
                    self.busy = false;
                    self.snapshot.loading = false;
                }
            }
        }
        if !self.busy {
            if let Some(scope) = self.pending.take() {
                self.start(scope);
            } else if self.inventory.is_some() && Instant::now() >= self.next_http {
                self.start(Scope::Http);
            }
        }
    }
    fn start(&mut self, scope: Scope) {
        if self.busy {
            self.pending = Some(scope);
            return;
        }
        self.busy = true;
        self.snapshot.loading = true;
        self.active = scope.clone();
        self.next_http = Instant::now() + Duration::from_secs(600);
        let paths = self.paths.clone();
        let auth_headers = self.auth_headers.clone();
        let tx = self.tx.clone();
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            let mut inventory = config::read(&paths);
            if let Some(provider) = auth_headers {
                for entry in &mut inventory.entries {
                    if selected(&scope, &entry.name, &entry.connection)
                        && entry.connection.transport == Transport::Http
                    {
                        match provider(&entry.name, &entry.connection.url) {
                            Ok(headers) => {
                                if headers
                                    .keys()
                                    .any(|key| key.eq_ignore_ascii_case("Authorization"))
                                {
                                    entry.connection.auth_error = None;
                                }
                                entry.connection.secrets.extend(headers.values().cloned());
                                for key in headers.keys() {
                                    entry
                                        .connection
                                        .headers
                                        .retain(|existing, _| !existing.eq_ignore_ascii_case(key));
                                }
                                entry.connection.headers.extend(headers);
                            }
                            Err(error) => entry.connection.auth_error = Some(error),
                        }
                    }
                }
            }
            let jobs: Vec<_> = inventory
                .entries
                .iter()
                .filter(|e| selected(&scope, &e.name, &e.connection))
                .map(|e| (e.name.clone(), e.source, e.connection.clone()))
                .collect();
            if tx.send(Update::Imported(inventory)).is_err() {
                return;
            }
            let (jobs_tx, jobs_rx) = crossbeam_channel::unbounded();
            for job in jobs {
                let _ = jobs_tx.send(job);
            }
            drop(jobs_tx);
            std::thread::scope(|threads| {
                for _ in 0..4 {
                    let jobs = jobs_rx.clone();
                    let tx = tx.clone();
                    let cancel = cancel.clone();
                    threads.spawn(move || {
                        for (name, source, c) in jobs {
                            if cancel.stopped() {
                                break;
                            }
                            let view = probe::run(&c, source, Duration::from_secs(30), &cancel);
                            let _ = tx.send(Update::Probed(name, view));
                        }
                    });
                }
            });
            let _ = tx.send(Update::Done);
        });
    }
}
fn find<'a>(
    inventory: &'a config::Inventory,
    name: &str,
    source: Source,
) -> Option<&'a config::Connection> {
    inventory
        .entries
        .iter()
        .find(|e| e.name == name && e.source == source)
        .map(|e| &e.connection)
}
fn selected(scope: &Scope, name: &str, c: &config::Connection) -> bool {
    c.enabled
        && c.invalid.is_none()
        && match scope {
            Scope::Import => false,
            Scope::All => true,
            Scope::Http => c.transport == Transport::Http,
            Scope::Server(n) => n == name,
        }
}
