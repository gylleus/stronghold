//! History I/O stays on a worker; the UI uses its latest snapshot.
use super::StrongholdApp;
use crate::history::{History, Snapshot};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;

pub(super) struct Chronicle {
    pub panel: crate::ui::chronicle::Panel,
    pub snapshot: Snapshot,
    pub away: crate::history::away::Away,
    pub error: Option<String>,
    updates: Receiver<Result<Snapshot, String>>,
    data: Sender<Vec<crate::history::Event>>,
    queued: std::collections::BTreeSet<String>,
}
impl Chronicle {
    pub fn new(dir: std::path::PathBuf) -> Self {
        let (send, updates) = crossbeam_channel::bounded(1);
        let (data, receive) = crossbeam_channel::unbounded::<Vec<crate::history::Event>>();
        std::thread::spawn(move || {
            let history = History::new(&dir);
            let mut pending = Vec::new();
            let mut imported = false;
            let mut loaded = None;
            loop {
                let result = (|| {
                    if !imported {
                        history.migrate_finishes(&dir.join(crate::finish::LOG_FILE))?;
                        let reports = dir.join(crate::agent_reports::FILE);
                        if reports.exists() {
                            crate::agent_reports::Store::open(&reports)?.archive()?;
                        }
                        imported = true;
                    }
                    history.append(&pending)?;
                    pending.clear();
                    let fingerprint = std::fs::metadata(&history.path)
                        .ok()
                        .map(|m| (m.len(), m.modified().ok()));
                    if loaded.as_ref() == Some(&fingerprint) {
                        return Ok(None);
                    }
                    history.read().map(|snapshot| Some((snapshot, fingerprint)))
                })()
                .map_err(|e: std::io::Error| e.to_string());
                let (update, fingerprint) = match result {
                    Ok(Some((snapshot, fingerprint))) => (Some(Ok(snapshot)), Some(fingerprint)),
                    Ok(None) => (None, None),
                    Err(e) => (Some(Err(e)), None),
                };
                if let Some(update) = update {
                    match send.try_send(update) {
                        Ok(()) => loaded = fingerprint,
                        Err(crossbeam_channel::TrySendError::Disconnected(_)) => break,
                        Err(crossbeam_channel::TrySendError::Full(_)) => {}
                    }
                }
                match receive.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(events) => pending.extend(events),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self {
            panel: Default::default(),
            snapshot: Default::default(),
            away: Default::default(),
            error: None,
            updates,
            data,
            queued: Default::default(),
        }
    }
    pub fn observe(&mut self, data: &crate::clan::ClanData) {
        let events: Vec<_> = History::failure_events(data)
            .into_iter()
            .filter(|e| self.queued.insert(e.id.clone()))
            .collect();
        if !events.is_empty() {
            let _ = self.data.send(events);
        }
    }
    pub fn tick(&mut self, ctx: &egui::Context, now: i64) {
        self.away.tick(now, ctx.input(|i| i.focused));
        for result in self.updates.try_iter() {
            match result {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
    }
}
impl StrongholdApp {
    pub(super) fn chronicle_pane(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.chronicle.error {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("History unavailable: {error}"),
            );
        }
        if let Some(url) = self.chronicle.panel.show(ui, &self.chronicle.snapshot) {
            self.report_actions(
                ui.ctx(),
                crate::ui::agent_reports::Response {
                    open: Some(url),
                    ..Default::default()
                },
            );
        }
    }
    pub(super) fn away_card(&mut self, ui: &mut egui::Ui) -> Option<f32> {
        let (since, until) = self.chronicle.away.window?;
        let summary = crate::ui::chronicle::Summary::since(&self.chronicle.snapshot, since, until);
        let panel = egui::Panel::top("while-away").show(ui, |ui| {
            let (open, dismiss) = crate::ui::chronicle::away_card(ui, &summary);
            if let Some(error) = &self.chronicle.error {
                ui.weak(format!("History may be incomplete: {error}"));
            }
            if open {
                self.panes.open_chronicle();
            }
            if dismiss {
                self.chronicle.away.dismiss();
            }
        });
        Some(panel.response.rect.bottom())
    }
}
