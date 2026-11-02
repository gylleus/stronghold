//! On-demand retained output reads. Only the selected terminal is kept in memory.

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui;

use crate::orca::{OrcaClient, TerminalRead};

const INITIAL_LINES: u64 = 1_000;
const MAX_LINES: u64 = 10_000;

type ReadResult = Result<TerminalRead, String>;

#[derive(Debug, Default)]
pub(super) struct Scrollback {
    handle: String,
    limit: u64,
    read: Option<TerminalRead>,
    pending: Option<Receiver<ReadResult>>,
    error: Option<String>,
}

impl Scrollback {
    fn select(&mut self, handle: &str) {
        if self.handle != handle {
            *self = Self {
                handle: handle.into(),
                limit: INITIAL_LINES,
                ..Default::default()
            };
        }
    }

    fn load(&mut self, ctx: &egui::Context) {
        let handle = self.handle.clone();
        let limit = self.limit;
        self.start(ctx, move || {
            OrcaClient::new()
                .timeout(Duration::from_secs(5))
                .terminal_read(&handle, None, Some(limit))
                .map_err(|e| e.to_string())
        });
    }

    fn start(&mut self, ctx: &egui::Context, read: impl FnOnce() -> ReadResult + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.error = None;
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(read());
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("Scrollback reader stopped".into()),
        };
        self.pending = None;
        match result {
            Ok(read) => self.read = Some(read),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, handle: &str) {
        self.select(handle);
        self.poll();
        if self.read.is_none() && self.pending.is_none() && self.error.is_none() {
            self.load(ui.ctx());
        }
        ui.weak(
            "Retained terminal output · TUI redraws may repeat. Chat has the clean transcript.",
        );
        ui.horizontal_wrapped(|ui| {
            let idle = self.pending.is_none();
            if ui
                .add_enabled(idle, egui::Button::new("Refresh output"))
                .clicked()
            {
                self.load(ui.ctx());
            }
            if ui
                .add_enabled(
                    idle && self.limit < MAX_LINES,
                    egui::Button::new("Load more history"),
                )
                .clicked()
            {
                self.limit = (self.limit * 2).min(MAX_LINES);
                self.load(ui.ctx());
            }
            if self.pending.is_some() {
                ui.spinner();
            }
            if let Some(read) = &self.read {
                ui.weak(format!(
                    "{} rows · up to {} requested",
                    read.tail.len(),
                    self.limit
                ));
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, format!("Scrollback: {error}"));
        }
        let Some(read) = &self.read else { return };
        if read.truncated || read.oldest_cursor.is_some_and(|cursor| cursor > 0) {
            ui.weak("Older output may have been discarded by Orca.");
        }
        if read.limited {
            ui.weak(if self.limit < MAX_LINES {
                "More retained output is available; load more history."
            } else {
                "Showing at most 10,000 rows. Use Chat for earlier transcript history."
            });
        }
        if read.tail.is_empty() {
            ui.weak("No retained output.");
        }
        let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both()
            .id_salt(("terminal_scrollback", handle))
            .auto_shrink([false, false])
            .show_rows(ui, row_height, read.tail.len(), |ui, rows| {
                for row in rows {
                    ui.add(
                        egui::Label::new(egui::RichText::new(&read.tail[row]).monospace()).extend(),
                    );
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_terminals_drops_old_output_and_pending_results() {
        let mut state = Scrollback::default();
        state.select("old");
        let (tx, rx) = mpsc::channel();
        state.pending = Some(rx);
        state.read =
            Some(serde_json::from_value(serde_json::json!({"tail":["old output"]})).unwrap());
        state.select("new");
        assert!(
            tx.send(Ok(serde_json::from_value(serde_json::json!({})).unwrap()))
                .is_err()
        );
        state.poll();
        assert!(state.read.is_none());
        assert!(state.pending.is_none());
        assert_eq!(state.limit, INITIAL_LINES);
    }

    #[test]
    fn read_runs_off_caller_thread_and_errors_preserve_only_current_output() {
        let mut state = Scrollback::default();
        state.select("t");
        let caller = std::thread::current().id();
        state.start(&egui::Context::default(), move || {
            assert_ne!(std::thread::current().id(), caller);
            Ok(serde_json::from_value(serde_json::json!({"tail":["earlier output"]})).unwrap())
        });
        let result = state
            .pending
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        state.read = Some(result.unwrap());
        let (tx, rx) = mpsc::channel();
        state.pending = Some(rx);
        tx.send(Err("unavailable".into())).unwrap();
        state.poll();
        assert_eq!(state.error.as_deref(), Some("unavailable"));
        assert_eq!(state.read.unwrap().tail, ["earlier output"]);
    }
}
