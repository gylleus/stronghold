use super::*;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::Arc;
use std::time::Duration;

/// A dedicated scanner, independent of the current terminal set. Only small aggregate
/// snapshots cross into egui; checkpoint loading and transcript discovery stay here.
pub struct SpendWorker {
    snapshots: Receiver<Arc<Snapshot>>,
    names: Sender<BTreeMap<String, String>>,
    stop: Sender<()>,
}

impl SpendWorker {
    pub fn spawn(repaint: Box<dyn Fn() + Send + Sync>) -> Self {
        let (tx, snapshots) = bounded(1);
        let discard = snapshots.clone();
        let (names, rx_names) = bounded(1);
        let (stop, rx_stop) = bounded(1);
        std::thread::Builder::new()
            .name("daily-spend".into())
            .spawn(move || {
                let publish = |snapshot: Snapshot| {
                    let _ = discard.try_recv();
                    let _ = tx.try_send(Arc::new(snapshot));
                    repaint();
                };
                let path = crate::claude::hook::data_dir().join("daily-spend.json");
                let run = || -> anyhow::Result<()> {
                    fs::create_dir_all(path.parent().unwrap())?;
                    let lock = fs::OpenOptions::new()
                        .create(true)
                        .truncate(false)
                        .write(true)
                        .open(path.with_extension("lock"))?;
                    lock.try_lock().map_err(|e| {
                        anyhow::anyhow!("another Stronghold owns the daily spend ledger: {e}")
                    })?;
                    let mut ledger = Ledger::load(&path)?;
                    publish(ledger.snapshot(true, None));
                    let codex = crate::codex::rollouts::default_sessions_root();
                    let roots = [
                        (crate::claude::sessions::default_projects_root(), "Claude"),
                        (codex.clone(), "Codex"),
                        (
                            codex.parent().unwrap_or(&codex).join("archived_sessions"),
                            "Codex",
                        ),
                    ];
                    let mut files = Vec::new();
                    let mut next = 0;
                    let mut dirty = false;
                    let mut sweep_pending = false;
                    let mut sweep_error = None;
                    loop {
                        if rx_stop.try_recv().is_ok() {
                            break;
                        }
                        let mut error = sweep_error.take();
                        if next == 0 {
                            files.clear();
                            sweep_pending = false;
                            for (root, provider) in &roots {
                                let mut paths = Vec::new();
                                if let Err(e) = discover(root, &mut paths) {
                                    error = Some(format!("{}: {e}", root.display()));
                                }
                                paths.sort();
                                files.extend(paths.into_iter().map(|p| (p, *provider)));
                            }
                        }
                        if next == 0 {
                            files.sort_by_cached_key(|(p, _)| {
                                std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok())
                            });
                        }
                        for names in rx_names.try_iter() {
                            for (id, name) in names {
                                if ledger.names.get(&id) != Some(&name) {
                                    ledger.names.insert(id, name);
                                    dirty = true;
                                }
                            }
                        }
                        let zone = TimeZone::system();
                        let mut bytes = 0;

                        while next < files.len() && bytes < PASS_BUDGET {
                            let (path, provider) = &files[next];
                            match ledger.read(path, provider, &zone) {
                                Ok((read, pending)) => {
                                    bytes += read;
                                    dirty |= read > 0;
                                    sweep_pending |= pending;
                                }
                                Err(e) => {
                                    error = Some(format!("{}: {e}", path.display()));
                                }
                            }
                            next += 1;
                        }
                        let scanning = next < files.len() || sweep_pending;
                        if next == files.len() {
                            next = 0;
                        }
                        if dirty {
                            match ledger.save(&path) {
                                Ok(()) => dirty = false,
                                Err(e) => error = Some(format!("Could not save daily spend: {e}")),
                            }
                        }
                        if next != 0 {
                            sweep_error = error.clone();
                        }
                        publish(ledger.snapshot(scanning, error));
                        let delay = if scanning {
                            Duration::from_millis(100)
                        } else {
                            Duration::from_secs(10)
                        };
                        if rx_stop.recv_timeout(delay).is_ok() {
                            break;
                        }
                    }
                    Ok(())
                };
                if let Err(e) = run() {
                    publish(Snapshot {
                        error: Some(format!("Daily spend unavailable: {e}")),
                        ..Default::default()
                    });
                }
            })
            .expect("start daily spend worker");
        Self {
            snapshots,
            names,
            stop,
        }
    }

    pub fn latest(&self) -> Option<Arc<Snapshot>> {
        self.snapshots.try_iter().last()
    }

    /// Labels enrich stable provider/session identities; unmapped sessions still count.
    pub fn name_dwarves(
        &self,
        snapshot: Option<&crate::model::ClanSnapshot>,
        claude: Option<&crate::claude::ClaudeData>,
    ) {
        let (Some(snapshot), Some(claude)) = (snapshot, claude) else {
            return;
        };
        let mut names = BTreeMap::new();
        for node in &snapshot.nodes {
            if let Some((session, agent)) = node.id.subagent_parts() {
                names.insert(
                    format!("Claude:{session}/agent-{agent}"),
                    node.label.clone(),
                );
                continue;
            }
            let Some(handle) = &node.terminal_handle else {
                continue;
            };
            if let Some(session) = claude
                .session_by_handle
                .get(handle)
                .and_then(|m| m.session())
            {
                names.insert(format!("Claude:{}", session.session_id), node.label.clone());
            }
            if let Some(session) = claude.codex.get(handle) {
                names.insert(
                    format!("Codex:{}", session.rollout.rollout.session_id),
                    node.label.clone(),
                );
            }
        }
        let _ = self.names.try_send(names);
    }
}

impl Drop for SpendWorker {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
    }
}
