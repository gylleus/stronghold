//! HTML uses the platform browser; only bounded, inert source text enters the native reader.
use super::{MAX_BYTES, Reader};
use eframe::egui;
use std::{io::Read, path::Path};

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

impl Reader {
    pub(super) fn open_html_browser(&mut self, ctx: &egui::Context) {
        // Only a successfully validated regular HTML document can reach the browser.
        if !self.document.as_ref().is_some_and(|d| d.html) {
            return;
        }
        let Some(location) = &self.current else {
            return;
        };
        match url::Url::from_file_path(&location.path) {
            Ok(url) => ctx.open_url(egui::OpenUrl::new_tab(url.to_string())),
            Err(_) => {
                self.error = Some("Could not convert this HTML path to a browser URL.".into())
            }
        }
    }

    pub(super) fn dispatch_html_open(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() && std::mem::take(&mut self.browser_on_load) {
            self.open_html_browser(ctx);
        }
    }
}

#[cfg(test)]
mod tests;
