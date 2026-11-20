use super::{MAX_BYTES, folders, html, images};
use crate::ui::chat::PreparedMarkdown;
use eframe::egui;
use std::{io::Read, path::Path};
const MAX_LINES: usize = 10_000;

#[derive(Debug)]
pub struct Document {
    pub(super) text: String,
    pub(super) markdown: Option<PreparedMarkdown>,
    pub(super) lines: Vec<std::ops::Range<usize>>,
    pub(super) image: Option<egui::ColorImage>,
    pub(super) directory: Option<folders::Directory>,
    pub(super) html: bool,
    pub(super) source_error: Option<String>,
}

impl Document {
    pub fn read(path: &Path) -> Result<Self, String> {
        let metadata =
            std::fs::metadata(path).map_err(|e| format!("Could not read this path: {e}"))?;
        if metadata.is_dir() {
            return Ok(Self {
                text: String::new(),
                markdown: None,
                lines: Vec::new(),
                image: None,
                directory: Some(folders::Directory::read(path)?),
                html: false,
                source_error: None,
            });
        }
        if !metadata.is_file() {
            return Err(
                "This is not a regular file or folder. Special files cannot be displayed.".into(),
            );
        }
        // O_NONBLOCK also prevents a file replaced by a FIFO between metadata and open from hanging.
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let mut file = options.open(path).map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("This is not a regular file.".into());
        }
        if html::is_document(path) {
            let source = html::source(file, metadata.len());
            let mut document = Self::from_text(path, source.as_ref().cloned().unwrap_or_default());
            document.source_error = source.err();
            return Ok(document);
        }
        let mut bytes = Vec::new();
        file.by_ref()
            .take(32)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let image_format = image::guess_format(&bytes).ok();
        let (limit, too_large) = if image_format.is_some() {
            (
                images::MAX_BYTES,
                "This image file is too large for the viewer (limit: 20 MiB). Use Open in default app.",
            )
        } else {
            (
                MAX_BYTES,
                "This file is too large for the viewer (limit: 512 KiB). Use Open in default app.",
            )
        };
        if metadata.len() > limit {
            return Err(too_large.into());
        }
        file.take(limit + 1 - bytes.len() as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > limit {
            return Err(too_large.into());
        }
        if let Some(format) = image_format {
            return Ok(Self {
                text: String::new(),
                markdown: None,
                lines: Vec::new(),
                image: Some(images::decode(&bytes, format)?),
                directory: None,
                html: false,
                source_error: None,
            });
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| "This is not UTF-8 text or a supported image. Use Open in default app.")?;
        if text.contains('\0') {
            return Err("Binary files cannot be displayed as text.".into());
        }
        if text.lines().count() > MAX_LINES {
            return Err(
                "This file has too many lines (limit: 10,000). Use Open in default app.".into(),
            );
        }
        if is_markdown(path) {
            let mut depth: usize = 0;
            for event in pulldown_cmark::Parser::new(&text) {
                match event {
                    pulldown_cmark::Event::Start(_) => {
                        depth += 1;
                        if depth > 64 {
                            return Err(
                                "This document is nested too deeply to display (limit: 64).".into(),
                            );
                        }
                    }
                    pulldown_cmark::Event::End(_) => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
        }
        Ok(Self::from_text(path, text))
    }

    pub(super) fn from_text(path: &Path, text: String) -> Self {
        let markdown = is_markdown(path)
            .then(|| PreparedMarkdown::new(&text, path.parent().unwrap_or(Path::new("/"))));
        let mut start = 0;
        let lines = text
            .split('\n')
            .map(|line| {
                let range = start..start + line.len();
                start += line.len() + 1;
                range
            })
            .collect();
        Self {
            text,
            markdown,
            lines,
            image: None,
            directory: None,
            html: html::is_document(path),
            source_error: None,
        }
    }
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx"))
}
