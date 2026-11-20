//! Watch only the active reader. Parent watches also catch atomic replacements and recreation.
use super::Document;
use eframe::egui;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{path::Path, sync::mpsc};

pub(super) struct Loaded {
    pub document: Result<Document, String>,
    pub watcher: Option<FileWatch>,
    pub watch_error: Option<String>,
}

impl Loaded {
    pub fn read(path: &Path, ctx: &egui::Context) -> Self {
        let (watcher, watch_error) = match FileWatch::new(path, ctx.clone()) {
            Ok(watcher) => (Some(watcher), None),
            Err(error) => (None, Some(error)),
        };
        Self {
            document: Document::read(path),
            watcher,
            watch_error,
        }
    }
}

pub(super) struct FileWatch {
    _watcher: RecommendedWatcher,
    changes: mpsc::Receiver<()>,
    dirty: bool,
}

impl FileWatch {
    fn new(path: &Path, ctx: egui::Context) -> Result<Self, String> {
        let target = path.to_path_buf();
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| target.clone());
        let is_dir = path.is_dir();
        let observed = [target.clone(), canonical.clone()];
        let (tx, changes) = mpsc::sync_channel(1);
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let relevant = match event {
                Ok(event) => {
                    !matches!(event.kind, EventKind::Access(_))
                        && (event.paths.is_empty()
                            || event.paths.iter().any(|p| {
                                observed
                                    .iter()
                                    .any(|at| p == at || (is_dir && p.starts_with(at)))
                            }))
                }
                Err(_) => true,
            };
            if relevant {
                let _ = tx.try_send(());
                ctx.request_repaint();
            }
        })
        .map_err(|e| e.to_string())?;
        let mut paths = vec![
            target.parent().unwrap_or(&target).to_path_buf(),
            canonical.parent().unwrap_or(&canonical).to_path_buf(),
        ];
        if is_dir {
            paths.push(canonical);
        }
        paths.sort();
        paths.dedup();
        for path in paths {
            watcher
                .watch(&path, RecursiveMode::NonRecursive)
                .map_err(|e| e.to_string())?;
        }
        Ok(Self {
            _watcher: watcher,
            changes,
            dirty: false,
        })
    }

    pub fn changed(&mut self) -> bool {
        self.dirty |= self.changes.try_iter().next().is_some();
        self.dirty
    }
}
