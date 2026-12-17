//! Read-only native file reader. Disk I/O and Markdown parsing run outside the UI thread.

mod document;
#[cfg(test)]
mod folder_tests;
mod folders;
mod html;
mod images;
mod navigation;
#[cfg(test)]
mod reader_tests;
mod tabs;
mod watch;
pub use document::Document;
pub use tabs::FileViewer;

use crate::file_paths::Location;
use eframe::egui::{self, RichText, Ui};
use std::{path::Path, sync::mpsc};

pub const MAX_BYTES: u64 = 512 * 1024;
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

#[derive(Default)]
struct Reader {
    current: Option<Location>,
    input: String,
    focus_path: bool,
    document: Option<Document>,
    error: Option<String>,
    pending: Option<mpsc::Receiver<watch::Loaded>>,
    place: navigation::Place,
    jump: bool,
    revision: u64,
    texture: Option<egui::TextureHandle>,
    saved: std::collections::VecDeque<(Location, navigation::Place)>,
    watcher: Option<watch::FileWatch>,
    watch_error: Option<String>,
    last_read: Option<std::time::Instant>,
    sidebar_open: bool,
    sidebar: Option<Box<Reader>>,
    sidebar_focused: bool,
    new_tab: Option<Location>,
    browser: html::Browser,
    history: Vec<Location>,
    history_index: usize,
}

impl Reader {
    pub fn open(&mut self, ctx: &egui::Context, location: Location) {
        if let Some(location) = self.browser.route(ctx, location) {
            self.navigate(ctx, location);
        } else if let Some(current) = &self.current {
            self.input = current.path.display().to_string();
        }
    }

    fn navigate(&mut self, ctx: &egui::Context, location: Location) {
        if self.history.get(self.history_index) != Some(&location) {
            self.history.truncate(self.history_index + 1);
            self.history.push(location.clone());
            if self.history.len() > 100 {
                self.history.remove(0);
            }
            self.history_index = self.history.len() - 1;
        }
        let source_line = location.line.is_some() && html::is_document(&location.path);
        self.load(ctx, location);
        self.jump |= source_line;
    }

    fn history_step(&mut self, ctx: &egui::Context, forward: bool) {
        let index = if forward {
            self.history_index.checked_add(1)
        } else {
            self.history_index.checked_sub(1)
        };
        if let Some(index) = index.filter(|i| *i < self.history.len()) {
            self.history_index = index;
            self.load(ctx, self.history[index].clone());
        }
    }

    fn load(&mut self, ctx: &egui::Context, location: Location) {
        self.browser = html::Browser::default();
        self.save_place();
        self.place = self
            .saved
            .iter()
            .find(|(at, _)| at == &location)
            .map(|(_, place)| place.clone())
            .unwrap_or_else(|| navigation::Place {
                source: location.line.is_some(),
                ..Default::default()
            });
        self.jump = location.line.is_some() && !self.saved.iter().any(|(at, _)| at == &location);
        self.input = location.path.display().to_string();
        self.focus_path = false;
        self.current = Some(location);
        self.document = None;
        self.watcher = None;
        self.texture = None;
        self.revision += 1;
        self.reload(ctx);
    }

    fn reload(&mut self, ctx: &egui::Context) {
        let Some(location) = &self.current else {
            return;
        };
        self.error = None;
        self.last_read = Some(std::time::Instant::now());
        let path = location.path.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        // A receiver belongs to exactly one navigation; late replies are discarded.
        self.pending = Some(rx);
        if let Err(error) = std::thread::Builder::new()
            .name("file-reader".into())
            .spawn(move || {
                let _ = tx.send(watch::Loaded::read(&path, &ctx));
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
                    self.watcher = result.watcher;
                    self.watch_error = result.watch_error;
                    self.texture = None;
                    match result.document {
                        Ok(document) => {
                            self.document = Some(document);
                            self.error = None;
                        }
                        Err(error) => {
                            self.document = None;
                            self.error = Some(error);
                        }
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
        self.tick(ui.ctx());
        ui.horizontal(|ui| {
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .hint_text("/path/to/file or folder, ~/Documents/…")
                    .desired_width((ui.available_width() - 70.0).max(80.0)),
            );
            if std::mem::take(&mut self.focus_path) {
                input.request_focus();
            }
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
                if ui
                    .add_enabled(self.history_index > 0, egui::Button::new("Back"))
                    .clicked()
                {
                    self.history_step(ui.ctx(), false);
                }
                if ui
                    .add_enabled(
                        self.history_index + 1 < self.history.len(),
                        egui::Button::new("Forward"),
                    )
                    .clicked()
                {
                    self.history_step(ui.ctx(), true);
                }
                ui.toggle_value(&mut self.sidebar_open, "Folder sidebar");
                let parent = location.path.parent();
                if ui
                    .add_enabled(parent.is_some(), egui::Button::new("Up"))
                    .on_hover_text("Open parent folder")
                    .clicked()
                    && let Some(parent) = parent
                {
                    self.open(
                        ui.ctx(),
                        Location {
                            path: parent.to_path_buf(),
                            line: None,
                        },
                    );
                }
                if ui.button("Reload").clicked() {
                    self.reload(ui.ctx());
                }
                if ui.button("Reveal in Finder").clicked() {
                    self.system_action(&location.path, true);
                }
                if self.document.as_ref().map_or_else(
                    || html::is_document(&location.path),
                    |document| document.html,
                ) {
                    if ui.button("Open in browser").clicked() {
                        self.open(
                            ui.ctx(),
                            Location {
                                path: location.path.clone(),
                                line: None,
                            },
                        );
                    }
                } else if ui.button("Open in default app").clicked() {
                    self.system_action(&location.path, false);
                }
                if self.document.as_ref().is_some_and(|d| d.markdown.is_some()) {
                    ui.selectable_value(&mut self.place.source, false, "Rendered");
                    ui.selectable_value(&mut self.place.source, true, "Source");
                }
                if let Some(image) = self.document.as_ref().and_then(|d| d.image.as_ref()) {
                    ui.weak(format!("{} × {} pixels", image.width(), image.height()));
                    ui.selectable_value(&mut self.place.image_actual_size, false, "Fit image");
                    if ui
                        .selectable_label(
                            self.place.image_actual_size && self.place.image_zoom == 1.0,
                            "Actual size",
                        )
                        .clicked()
                    {
                        self.place.image_actual_size = true;
                        self.place.image_zoom = 1.0;
                    }
                    if ui.button("−").on_hover_text("Zoom out").clicked() {
                        self.place.zoom_image(1.0 / 1.25);
                    }
                    ui.label(format!(
                        "{:.0}%",
                        if self.place.image_actual_size {
                            self.place.image_zoom * 100.0
                        } else {
                            self.place.fit_zoom * 100.0
                        }
                    ));
                    if ui.button("+").on_hover_text("Zoom in").clicked() {
                        self.place.zoom_image(1.25);
                    }
                }
                if let Some(line) = location.line {
                    ui.weak(format!("Line {line}"));
                }
            });
        }
        self.breadcrumbs(ui);
        ui.separator();
        if let Some(warning) = &self.watch_error {
            ui.weak(format!("Auto refresh unavailable: {warning}. Use Reload."));
        }
        self.browser.show_error(ui);
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if self.pending.is_some() && self.document.is_none() {
            ui.spinner();
            ui.label("Reading…");
        }
        self.show_with_sidebar(ui);
    }

    fn show_content(&mut self, ui: &mut Ui) {
        let Some(document) = &self.document else {
            if self.current.is_none() {
                ui.add_space(24.0);
                ui.label("Open a folder, report, image, or source file by clicking its path in any agent message.");
            }
            return;
        };
        if let Some(error) = &document.source_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
            return;
        }
        if let Some(directory) = &document.directory {
            if let Some(open) = directory.show(ui, &mut self.place.folder, self.revision, false) {
                if open.new_tab {
                    self.new_tab = Some(open.location);
                } else {
                    self.open(ui.ctx(), open.location);
                }
            }
            return;
        }
        if let Some(image) = &document.image {
            let texture_limit = ui.input(|input| input.max_texture_side);
            if image.width().max(image.height()) > texture_limit {
                ui.colored_label(ui.visuals().error_fg_color, format!("This image exceeds the renderer's {texture_limit}-pixel texture limit. Use Open in default app."));
                return;
            }
            let texture = self.texture.get_or_insert_with(|| {
                ui.ctx()
                    .load_texture("file_preview", image.clone(), egui::TextureOptions::LINEAR)
            });
            let size = images::display_size(
                texture.size_vec2()
                    * if self.place.image_actual_size {
                        self.place.image_zoom
                    } else {
                        1.0
                    },
                ui.available_size() - egui::vec2(12.0, 12.0),
                self.place.image_actual_size,
            );
            if !self.place.image_actual_size {
                self.place.fit_zoom = size.x / texture.size_vec2().x;
            }
            let output = egui::ScrollArea::both()
                .scroll_offset(self.place.scroll)
                .scroll_source(egui::scroll_area::ScrollSource::ALL)
                .id_salt(("file_image", self.revision, self.place.image_actual_size))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(egui::Image::new((texture.id(), size)).alt_text("Image file preview"));
                });
            self.place.scroll = output.state.offset;
            return;
        }
        let source = self.place.source || document.markdown.is_none();
        let mut scroll = egui::ScrollArea::both()
            .id_salt(("file_content", self.revision, source))
            .auto_shrink([false, false])
            .scroll_offset(self.place.scroll);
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
            let output = scroll.show_rows(ui, height, document.lines.len(), |ui, rows| {
                for row in rows {
                    let text = &document.text[document.lines[row].clone()];
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{:>5}  ", row + 1))
                                .monospace()
                                .weak(),
                        );
                        if document.html {
                            ui.add(
                                egui::Label::new(RichText::new(text).monospace())
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        } else {
                            super::file_links::text_with_wrap(ui, text, true, false);
                        }
                    });
                }
            });
            self.place.scroll = output.state.offset;
        } else {
            let output = scroll.show(ui, |ui| {
                egui::Frame::new().inner_margin(20).show(ui, |ui| {
                    ui.set_max_width(1000.0_f32.min(ui.available_width()));
                    if let Some(markdown) = &document.markdown {
                        markdown.show(ui);
                    }
                });
            });
            self.place.scroll = output.state.offset;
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
