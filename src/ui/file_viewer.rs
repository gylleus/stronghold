//! Read-only native file reader. Disk I/O and Markdown parsing run outside the UI thread.

use super::chat::PreparedMarkdown;
use crate::file_paths::Location;
use eframe::egui::{self, RichText, Ui};
use std::{io::Read, path::Path, sync::mpsc};

pub const MAX_BYTES: u64 = 512 * 1024;
const MAX_LINES: usize = 10_000;
const RECENTS: usize = 12;

pub fn request_open(ctx: &egui::Context, location: Location) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("open_file"), location));
    ctx.request_repaint();
}

pub fn take_request(ctx: &egui::Context) -> Option<Location> {
    ctx.data_mut(|data| {
        let id = egui::Id::new("open_file");
        let location = data.get_temp::<Location>(id);
        data.remove::<Location>(id);
        location
    })
}

#[derive(Debug)]
pub struct Document {
    text: String,
    markdown: Option<PreparedMarkdown>,
    lines: Vec<std::ops::Range<usize>>,
}

impl Document {
    pub fn read(path: &Path) -> Result<Self, String> {
        let metadata =
            std::fs::metadata(path).map_err(|e| format!("Could not read this file: {e}"))?;
        if !metadata.is_file() {
            return Err(
                "This is not a regular file. Use Reveal in Finder to browse folders.".into(),
            );
        }
        if metadata.len() > MAX_BYTES {
            return Err(
                "This file is too large for the viewer (limit: 512 KiB). Use Open in default app."
                    .into(),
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
        let file = options.open(path).map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("This is not a regular file.".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("This file is too large for the viewer (limit: 512 KiB).".into());
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| "This is not a UTF-8 text file. Use Open in default app.")?;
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

    fn from_text(path: &Path, text: String) -> Self {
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
        }
    }
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx"))
}

#[derive(Default)]
pub struct FileViewer {
    pub focused: bool,
    pub requested: Option<Location>,
    pub pop_requested: bool,
    current: Option<Location>,
    recent: Vec<Location>,
    input: String,
    document: Option<Document>,
    error: Option<String>,
    pending: Option<mpsc::Receiver<Result<Document, String>>>,
    source: bool,
    jump: bool,
    revision: u64,
}

impl FileViewer {
    pub fn recent(&self) -> &[Location] {
        &self.recent
    }

    pub fn restore_recent(&mut self, recent: Vec<Location>) {
        self.recent = recent
            .into_iter()
            .filter(|location| location.path.is_absolute())
            .take(RECENTS)
            .collect();
    }

    pub fn open(&mut self, ctx: &egui::Context, location: Location) {
        self.input = location.path.display().to_string();
        self.recent.retain(|entry| entry.path != location.path);
        self.recent.insert(0, location.clone());
        self.recent.truncate(RECENTS);
        self.source = location.line.is_some();
        self.jump = true;
        self.current = Some(location);
        self.revision += 1;
        self.reload(ctx);
    }

    fn reload(&mut self, ctx: &egui::Context) {
        let Some(location) = &self.current else {
            return;
        };
        self.document = None;
        self.error = None;
        let path = location.path.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        // A receiver belongs to exactly one navigation; late replies are discarded.
        self.pending = Some(rx);
        if let Err(error) = std::thread::Builder::new()
            .name("file-reader".into())
            .spawn(move || {
                let _ = tx.send(Document::read(&path));
                ctx.request_repaint();
            })
        {
            self.pending = None;
            self.error = Some(error.to_string());
        }
    }

    pub fn poll(&mut self) {
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    match result {
                        Ok(document) => self.document = Some(document),
                        Err(error) => self.error = Some(error),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.error = Some("The file reader stopped. Try Reload.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        self.poll();
        ui.horizontal_wrapped(|ui| {
            ui.heading("Files");
            ui.weak("Read only");
            if self.focused && ui.button("Back to Hold").clicked() {
                self.focused = false;
            }
            if ui.button("Pop out").clicked() {
                self.pop_requested = true;
            }
            let mut selected = None;
            egui::ComboBox::from_id_salt("recent_files")
                .selected_text("Recent files")
                .show_ui(ui, |ui| {
                    for location in &self.recent {
                        if ui
                            .selectable_label(
                                self.current.as_ref() == Some(location),
                                location.path.display().to_string(),
                            )
                            .clicked()
                        {
                            selected = Some(location.clone());
                        }
                    }
                });
            if let Some(location) = selected {
                self.open(ui.ctx(), location);
            }
        });
        ui.horizontal(|ui| {
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .hint_text("/path/to/report.md or ~/Documents/…")
                    .desired_width((ui.available_width() - 70.0).max(80.0)),
            );
            if ui.button("Open").clicked()
                || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                if let Some(location) = Location::resolve(self.input.trim(), None) {
                    self.open(ui.ctx(), location);
                } else {
                    self.error = Some("Enter a local file path or file:// URL.".into());
                }
            }
        });
        if let Some(location) = self.current.clone() {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Reload").clicked() {
                    self.reload(ui.ctx());
                }
                if ui.button("Reveal in Finder").clicked() {
                    self.system_action(&location.path, true);
                }
                if ui.button("Open in default app").clicked() {
                    self.system_action(&location.path, false);
                }
                if self.document.as_ref().is_some_and(|d| d.markdown.is_some()) {
                    ui.selectable_value(&mut self.source, false, "Rendered");
                    ui.selectable_value(&mut self.source, true, "Source");
                }
                if let Some(line) = location.line {
                    ui.weak(format!("Line {line}"));
                }
            });
        }
        ui.separator();
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if self.pending.is_some() {
            ui.spinner();
            ui.label("Reading file…");
        }
        let Some(document) = &self.document else {
            if self.current.is_none() {
                ui.add_space(24.0);
                ui.label("Open a report, plan, or source file by clicking its path in any agent message.");
            }
            return;
        };
        let source = self.source || document.markdown.is_none();
        let mut scroll = egui::ScrollArea::both()
            .id_salt(("file_content", self.revision, source))
            .auto_shrink([false, false]);
        if source {
            let height = ui
                .text_style_height(&egui::TextStyle::Monospace)
                .max(ui.spacing().interact_size.y);
            let row_height = height + ui.spacing().item_spacing.y;
            if self.jump {
                let line = self
                    .current
                    .as_ref()
                    .and_then(|l| l.line)
                    .unwrap_or(1)
                    .min(document.lines.len());
                scroll = scroll.vertical_scroll_offset(line.saturating_sub(1) as f32 * row_height);
                self.jump = false;
            }
            scroll.show_rows(ui, height, document.lines.len(), |ui, rows| {
                for row in rows {
                    let text = &document.text[document.lines[row].clone()];
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{:>5}  ", row + 1))
                                .monospace()
                                .weak(),
                        );
                        super::file_links::text_with_wrap(ui, text, true, false);
                    });
                }
            });
        } else {
            scroll.show(ui, |ui| {
                egui::Frame::new().inner_margin(20).show(ui, |ui| {
                    ui.set_max_width(1000.0_f32.min(ui.available_width()));
                    if let Some(markdown) = &document.markdown {
                        markdown.show(ui);
                    }
                });
            });
        }
    }

    fn system_action(&mut self, path: &Path, reveal: bool) {
        let result = if reveal {
            reveal_in_finder(path)
        } else {
            crate::links::open_local(path)
        };
        if let Err(error) = result {
            self.error = Some(error.to_string());
        }
    }
}

fn reveal_in_finder(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg("-R").arg("--").arg(path);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    std::thread::Builder::new()
        .name("reveal-file".into())
        .spawn(move || {
            let _ = command.status();
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_reader_rejects_missing_large_binary_and_special_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Document::read(&dir.path().join("missing")).is_err());
        assert!(Document::read(dir.path()).unwrap_err().contains("regular"));
        let file = dir.path().join("large.md");
        std::fs::File::create(&file)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert!(Document::read(&file).unwrap_err().contains("512 KiB"));
        std::fs::write(&file, b"hello\0world").unwrap();
        assert!(Document::read(&file).unwrap_err().contains("Binary"));
        std::fs::write(&file, b"\xff").unwrap();
        assert!(Document::read(&file).unwrap_err().contains("UTF-8"));
        std::fs::write(&file, "x\n".repeat(MAX_LINES + 1)).unwrap();
        assert!(Document::read(&file).unwrap_err().contains("10,000"));
    }
    fn wait_for_read(viewer: &mut FileViewer) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while viewer.pending.is_some() && std::time::Instant::now() < deadline {
            viewer.poll();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(viewer.pending.is_none(), "reader timed out");
        assert!(viewer.error.is_none(), "{:?}", viewer.error);
    }

    #[test]
    fn source_line_jump_uses_the_drawn_row_height() {
        let mut viewer = FileViewer {
            current: Some(Location {
                path: "/tmp/source.rs".into(),
                line: Some(100),
            }),
            document: Some(Document::from_text(
                Path::new("/tmp/source.rs"),
                (1..=200).map(|i| format!("line_{i}\n")).collect(),
            )),
            source: true,
            jump: true,
            ..Default::default()
        };
        let output = crate::ui::test_util::after_clicks(&[], |ui| viewer.show(ui));
        assert!(crate::ui::test_util::text_center(&output, "line_100").is_some());
        assert!(crate::ui::test_util::text_center(&output, "line_1").is_none());
    }

    #[test]
    fn reload_reads_new_contents_and_recent_files_survive_restore() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.md");
        std::fs::write(&path, "# Before").unwrap();
        let mut viewer = FileViewer::default();
        viewer.open(
            &egui::Context::default(),
            Location {
                path: path.clone(),
                line: None,
            },
        );
        wait_for_read(&mut viewer);
        assert_eq!(viewer.document.as_ref().unwrap().text, "# Before");
        std::fs::write(&path, "# After").unwrap();
        crate::ui::test_util::click_label("Reload", |ui| viewer.show(ui));
        wait_for_read(&mut viewer);
        assert_eq!(viewer.document.as_ref().unwrap().text, "# After");
        assert_eq!(viewer.recent.len(), 1);
        let mut restored = FileViewer::default();
        restored.restore_recent(
            serde_json::from_str(&serde_json::to_string(viewer.recent()).unwrap()).unwrap(),
        );
        assert_eq!(restored.recent(), viewer.recent());
    }

    #[test]
    fn html_is_source_text_and_deep_markdown_gets_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let html = dir.path().join("script.html");
        std::fs::write(&html, "<script>alert('hello')</script>").unwrap();
        let document = Document::read(&html).unwrap();
        assert!(document.markdown.is_none());
        assert!(document.text.contains("<script>"));
        let nested = dir.path().join("nested.md");
        std::fs::write(&nested, format!("{}hello", "> ".repeat(100))).unwrap();
        assert!(
            Document::read(&nested)
                .unwrap_err()
                .contains("nested too deeply")
        );
    }

    #[test]
    fn markdown_smoke_and_local_navigation_never_launch_a_browser() {
        let mut viewer = FileViewer { document: Some(Document::from_text(Path::new("/tmp/report.md"), "# Report\n\n- Done\n\n| Part | State |\n| --- | --- |\n| Reader | Ready |\n\n```rust\nlet x = 3;\n```\n\n[Next](next.md:7)\n\n<script>alert(1)</script>".into())), ..Default::default() };
        let target = crate::ui::test_util::click_label("Next", |ui| {
            viewer.show(ui);
            take_request(ui.ctx())
        });
        assert_eq!(
            target,
            Some(Location {
                path: "/tmp/next.md".into(),
                line: Some(7)
            })
        );
    }
}
