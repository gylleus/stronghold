//! Recovery state shares one lock across the app, CLI and control connections.
use super::{Fallen, Row, Status};
use crate::graveyard::{
    Cause, DeathCertificate,
    queue::{Entry, Queue},
    store,
};
use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub roster: BTreeMap<String, Row>,
    pub fallen: BTreeMap<String, Fallen>,
}

pub struct Store {
    pub dir: PathBuf,
}
pub struct Locked {
    pub state: State,
    before: State,
    dir: PathBuf,
    _lock: File,
}
impl Store {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_owned(),
        }
    }
    /// Atomic file replacement makes a read safe without taking the writer's lock.
    pub fn fallen(&self) -> Result<BTreeMap<String, Fallen>> {
        read(&self.dir.join("fallen.json"))
    }

    pub fn lock(&self) -> Result<Locked> {
        store::private_dir(&self.dir)?;
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(self.dir.join("recovery.lock"))?;
        lock.lock()?;
        let state = State {
            roster: read(&self.dir.join("roster.json"))?,
            fallen: read(&self.dir.join("fallen.json"))?,
        };
        Ok(Locked {
            before: state.clone(),
            state,
            dir: self.dir.clone(),
            _lock: lock,
        })
    }
}
fn read<T: DeserializeOwned + Default>(p: &Path) -> Result<T> {
    match fs::read(p) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid recovery state {}", p.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e).with_context(|| format!("read {}", p.display())),
    }
}
fn write(p: &Path, value: &impl Serialize) -> Result<()> {
    Ok(store::write_private(p, &serde_json::to_vec_pretty(value)?)?)
}
impl Locked {
    pub fn maintain(&mut self, now: i64) -> Result<()> {
        let released: Vec<_> = self
            .state
            .fallen
            .values()
            .filter(|f| {
                f.status == Status::Pending
                    && f.held_since.is_some_and(|at| now - at >= super::WEEK_MS)
            })
            .map(|f| f.id.clone())
            .collect();
        if !released.is_empty() {
            self.dismiss(&released, now)?;
        }
        self.state.fallen.retain(|_, f| {
            matches!(f.status, Status::Pending | Status::Attempted)
                || now - f.settled_at_ms.unwrap_or(f.at_ms) < 30 * 24 * 60 * 60 * 1000
        });
        self.save()
    }
    pub fn save(&mut self) -> Result<()> {
        // Fallen goes first: replay deduplicates a roster row left behind by an interrupted save.
        if self.state.fallen != self.before.fallen {
            write(&self.dir.join("fallen.json"), &self.state.fallen)?;
        }
        if self.state.roster != self.before.roster {
            write(&self.dir.join("roster.json"), &self.state.roster)?;
        }
        self.before = self.state.clone();
        Ok(())
    }
    pub fn dismiss(&mut self, ids: &[String], now: i64) -> Result<()> {
        let mut entries = Vec::new();
        for id in ids {
            let f = self
                .state
                .fallen
                .get(id)
                .with_context(|| format!("unknown fallen dwarf {id}"))?;
            if matches!(
                f.status,
                Status::Raised | Status::Dismissed | Status::Released
            ) || f.held_since.is_some()
                || f.row.dwarf.kind == Some(crate::model::NodeKind::Envoy)
            {
                continue;
            }
            entries.push(Entry::with_id(
                format!("restart:{}", f.id),
                DeathCertificate {
                    cause: Cause::Restart,
                    died_at_ms: now.max(f.row.first_seen_ms),
                    ..f.row.dwarf.clone()
                },
                now,
            ));
        }
        // Queue first: a crash before the state save replays the same certificate id.
        if !entries.is_empty() {
            Queue::in_dir(&self.dir).push(entries)?;
        }
        for id in ids {
            if let Some(f) = self.state.fallen.get_mut(id)
                && matches!(f.status, Status::Pending | Status::Attempted)
            {
                f.status = if f.held_since.is_some() {
                    Status::Released
                } else {
                    Status::Dismissed
                };
                f.settled_at_ms = Some(now);
                if self
                    .state
                    .roster
                    .get(f.row.handle())
                    .is_some_and(|r| r.id() == f.id)
                {
                    self.state.roster.remove(f.row.handle());
                }
            }
        }
        self.save()
    }
}

/// Roster and unsettled fallen rows hold burial; an unreadable store holds all.
#[derive(Default)]
pub struct Holds {
    pub all: bool,
    pub rows: Vec<Row>,
    pub fallen: Vec<Row>,
    pub retired: Vec<Row>,
}
impl Holds {
    pub fn load(dir: &Path) -> Self {
        match Store::new(dir).lock() {
            Err(e) => {
                log::warn!("recovery: holding automatic burials: {e:#}");
                Self {
                    all: true,
                    ..Self::default()
                }
            }
            Ok(s) => {
                let mut rows: Vec<_> = s.state.roster.values().cloned().collect();
                let fallen: Vec<_> = s
                    .state
                    .fallen
                    .values()
                    .filter(|f| matches!(f.status, Status::Pending | Status::Attempted))
                    .map(|f| f.row.clone())
                    .collect();
                rows.extend(fallen.iter().cloned());
                let retired = s
                    .state
                    .fallen
                    .values()
                    .filter(|f| matches!(f.status, Status::Raised | Status::Dismissed))
                    .map(|f| f.row.clone())
                    .collect();
                Self {
                    all: false,
                    rows,
                    fallen,
                    retired,
                }
            }
        }
    }
    pub fn holds(&self, c: &DeathCertificate) -> bool {
        self.all
            || if c.cause == Cause::Aging {
                self.fallen.iter().any(|r| same(r, c))
            } else {
                self.rows.iter().any(|r| same(r, c))
            }
    }
    pub fn retired(&self, c: &DeathCertificate) -> bool {
        self.retired.iter().any(|r| same(r, c))
    }
}
fn same(r: &Row, c: &DeathCertificate) -> bool {
    r.dwarf.node_id == c.node_id
        || (c.handle.is_none()
            && r.dwarf.pane_key.is_some()
            && r.dwarf.pane_key == c.pane_key
            && c.died_at_ms <= r.last_seen_ms
            && r.session()
                .is_none_or(|id| c.session_ids.iter().any(|s| s == id)))
}
