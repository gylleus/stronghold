//! Palette reads and launches run off the UI thread; agent launches join the spawn runner.

use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui;

use super::StrongholdApp;
use crate::notify::{Incoming, Severity, Source};
use crate::orca::{
    OrcaClient,
    quick_commands::{self, Launch},
};
use crate::spawn::{SpawnArgs, catalog::Catalog};
use crate::ui::commands::QuickCommandEntry;

#[derive(Default)]
pub(super) struct AppQuickCommands {
    pub entries: Vec<QuickCommandEntry>,
    pub hint: Option<String>,
    list: Option<Receiver<Result<Vec<QuickCommandEntry>, String>>>,
    launches: Vec<Receiver<Result<Option<SpawnArgs>, String>>>,
}

impl StrongholdApp {
    pub(super) fn load_quick_commands(&mut self, ctx: &egui::Context) {
        let worktree = self
            .selected
            .as_ref()
            .and_then(|id| self.snapshot.as_ref()?.node(id))
            .and_then(crate::ui::terminal::watch_handle)
            .and_then(|handle| self.data.as_ref()?.terminal(handle))
            .and_then(|terminal| terminal.worktree_id.clone());
        let (tx, rx) = mpsc::channel();
        self.quick_commands.list = Some(rx);
        self.quick_commands.entries.clear();
        self.quick_commands.hint = Some("Loading Orca Quick Commands…".into());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let repo = worktree
                .as_deref()
                .and_then(|id| id.split_once("::").map(|(repo, _)| repo));
            let result = quick_commands::load().map(|commands| {
                commands
                    .into_iter()
                    .filter(|c| c.applies_to(repo))
                    .map(|c| QuickCommandEntry {
                        disabled_reason: c.disabled_reason(),
                        id: c.id,
                        label: c.label,
                        worktree: worktree.clone(),
                    })
                    .collect()
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn run_quick_command(&mut self, ctx: &egui::Context, id: String, worktree: String) {
        let (tx, rx) = mpsc::channel();
        self.quick_commands.launches.push(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let client = OrcaClient::new().without_sender_identity();
                let commands = quick_commands::load()?;
                let catalog = Catalog::fetch(&client)?;
                match quick_commands::prepare(&commands, Some(&id), None, &worktree, &catalog)? {
                    Launch::Terminal { args } => {
                        client.call_value(&args).map_err(|e| e.to_string())?;
                        Ok(None)
                    }
                    Launch::Agent(args) => Ok(Some(*args)),
                }
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_quick_commands(&mut self) {
        if let Some(rx) = &self.quick_commands.list {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Quick Commands reader stopped".into()))
                }
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.quick_commands.list = None;
                match result {
                    Ok(entries) => {
                        self.quick_commands.hint = entries
                            .is_empty()
                            .then(|| quick_commands::EMPTY_HINT.into());
                        self.quick_commands.entries = entries;
                    }
                    Err(e) => self.quick_commands.hint = Some(e),
                }
            }
        }
        let mut results = Vec::new();
        self.quick_commands.launches.retain(|rx| {
            match rx.try_recv() {
                Ok(result) => results.push(result),
                Err(TryRecvError::Disconnected) => {
                    results.push(Err("Quick Command launch stopped".into()))
                }
                Err(TryRecvError::Empty) => return true,
            }
            false
        });
        for result in results {
            match result {
                Ok(Some(args)) => {
                    if let Err(e) = self.spawn_quick_command(args) {
                        self.quick_command_notice(Err(e.message));
                    }
                }
                Ok(None) => {
                    self.quick_command_notice(Ok("Opened in a new Orca terminal tab.".into()))
                }
                Err(e) => self.quick_command_notice(Err(e)),
            }
        }
    }

    pub(super) fn quick_command_notice(&mut self, result: Result<String, String>) {
        self.result_notice("Quick Command", result);
    }

    /// Raises how something {user} started went: info when it went well, a warning if not.
    pub(super) fn result_notice(&mut self, title: &str, result: Result<String, String>) {
        let (severity, text) = match result {
            Ok(text) => (Severity::Info, text),
            Err(text) => (Severity::Warn, text),
        };
        self.raise(Incoming::new(Source::Agent, severity, title, &text));
    }
}
