//! HTML uses the platform browser; only bounded, inert source text enters the native reader.
use super::{Document, Location, MAX_BYTES};
use eframe::egui;
use std::{io::Read, path::Path, sync::mpsc};

pub(super) fn is_document(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "html" | "htm" | "xhtml"))
}

pub(super) fn source(mut file: std::fs::File, length: u64) -> Result<String, String> {
    if length > MAX_BYTES {
        return Err(
            "HTML source is too large to display (limit: 512 KiB). Open it in the browser.".into(),
        );
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(
            "HTML source is too large to display (limit: 512 KiB). Open it in the browser.".into(),
        );
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| "HTML source is not UTF-8. The browser can handle its declared encoding.")?;
    if text.contains('\0') {
        return Err("Binary HTML source cannot be displayed here. Open it in the browser.".into());
    }
    if text.lines().count() > 10_000 {
        return Err(
            "HTML source has too many lines (limit: 10,000). Open it in the browser.".into(),
        );
    }
    Ok(text)
}

/// Defer only explicit HTML opens. A directory with an HTML suffix comes back
/// to the original navigation route without ever being sent to the browser.
#[derive(Default)]
pub(super) struct Browser {
    pending: Option<mpsc::Receiver<Result<Option<Location>, String>>>,
    pub error: Option<String>,
    #[cfg(test)]
    launches: Option<mpsc::Sender<url::Url>>,
}

impl Browser {
    pub fn route(&mut self, ctx: &egui::Context, location: Location) -> Option<Location> {
        self.pending = None;
        self.error = None;
        if location.line.is_some() || !is_document(&location.path) {
            return Some(location);
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        #[cfg(not(test))]
        let launch = |url: url::Url| webbrowser::open(url.as_str());
        #[cfg(test)]
        let launch = {
            let launches = self.launches.clone();
            move |url| {
                launches
                    .and_then(|tx| tx.send(url).ok())
                    .ok_or_else(|| std::io::Error::other("Test browser unavailable"))
            }
        };
        let result = std::thread::Builder::new()
            .name("open-html".into())
            .spawn(move || {
                let result = open(&location.path, launch).map_err(|error| {
                    format!("Could not open {}: {error}", location.path.display())
                });
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        match result {
            Ok(_) => self.pending = Some(rx),
            Err(error) => self.error = Some(format!("Could not start browser: {error}")),
        }
        None
    }

    pub fn show_error(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
            if ui.small_button("Dismiss").clicked() {
                self.error = None;
            }
        }
    }

    pub fn poll(&mut self) -> Option<Location> {
        let result = self.pending.as_ref()?.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        self.pending = None;
        match result {
            Ok(Ok(folder)) => return folder,
            Ok(Err(message)) => self.error = Some(message),
            Err(_) => self.error = Some("The browser request stopped unexpectedly.".into()),
        }
        None
    }
}

fn open(
    path: &Path,
    launch: impl FnOnce(url::Url) -> std::io::Result<()>,
) -> Result<Option<Location>, String> {
    let Some((_file, _)) = Document::open_file(path)? else {
        return Ok(Some(Location {
            path: path.to_owned(),
            line: None,
        }));
    };
    let url = url::Url::from_file_path(path)
        .map_err(|_| "Could not convert this HTML path to a browser URL.")?;
    launch(url).map_err(|e| format!("Could not start the browser: {e}"))?;
    Ok(None)
}

#[cfg(test)]
mod tests;
