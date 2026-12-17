use super::{Reader, folders};
use crate::file_paths::Location;
use eframe::egui::{self, Ui};
use std::{path::PathBuf, time::Duration};

#[derive(Clone)]
pub(super) struct Place {
    pub source: bool,
    pub image_actual_size: bool,
    pub image_zoom: f32,
    pub fit_zoom: f32,
    pub scroll: egui::Vec2,
    pub folder: folders::FolderState,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            source: false,
            image_actual_size: false,
            image_zoom: 1.0,
            fit_zoom: 1.0,
            scroll: egui::Vec2::ZERO,
            folder: folders::FolderState::default(),
        }
    }
}

impl Place {
    pub fn zoom_image(&mut self, factor: f32) {
        let old = if self.image_actual_size {
            self.image_zoom
        } else {
            self.fit_zoom
        };
        self.image_zoom = (old * factor).clamp(0.1, 8.0);
        self.image_actual_size = true;
        self.scroll *= self.image_zoom / old;
    }
}

impl Reader {
    pub(super) fn save_place(&mut self) {
        if let Some(location) = &self.current {
            self.saved.retain(|(at, _)| at != location);
            self.saved.push_back((location.clone(), self.place.clone()));
            if self.saved.len() > 100 {
                self.saved.pop_front();
            }
        }
    }

    pub(super) fn suspend(&mut self) {
        self.browser = Default::default();
        self.save_place();
        self.document = None;
        self.texture = None;
        self.pending = None;
        self.watcher = None;
        if let Some(sidebar) = &mut self.sidebar {
            sidebar.suspend();
        }
    }

    pub(super) fn tick(&mut self, ctx: &egui::Context) {
        if let Some(folder) = self.browser.poll() {
            self.navigate(ctx, folder);
        }
        self.poll();
        if self.pending.is_none()
            && self.watcher.as_mut().is_some_and(|w| w.changed())
            && self
                .last_read
                .is_none_or(|last| last.elapsed() >= Duration::from_millis(350))
        {
            self.reload(ctx);
        }
        if self.current.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    pub(super) fn up(&mut self, ctx: &egui::Context) {
        if let Some(parent) = self
            .current
            .as_ref()
            .and_then(|c| c.path.parent())
            .map(PathBuf::from)
        {
            self.open(
                ctx,
                Location {
                    path: parent,
                    line: None,
                },
            );
        }
    }

    pub(super) fn browse_key(&mut self, ctx: &egui::Context, key: egui::Key) {
        let reader = if self.sidebar_focused && self.sidebar_open {
            self.sidebar.as_deref_mut()
        } else {
            Some(&mut *self)
        };
        let location = reader.and_then(|reader| {
            reader
                .document
                .as_ref()
                .and_then(|d| d.directory.as_ref())
                .and_then(|directory| directory.key(key, &mut reader.place.folder))
        });
        if let Some(location) = location {
            self.open(ctx, location);
        }
    }

    pub(super) fn breadcrumbs(&mut self, ui: &mut Ui) {
        let Some(current) = &self.current else {
            return;
        };
        let paths = breadcrumbs(&current.path);
        let mut open = None;
        ui.horizontal_wrapped(|ui| {
            let start = paths.len().saturating_sub(3);
            for (i, (label, path)) in paths.iter().enumerate() {
                if i > 0 && i < start {
                    continue;
                }
                if i > 0 {
                    ui.weak("›");
                }
                if i == start && start > 1 {
                    ui.menu_button("…", |ui| {
                        for (label, path) in &paths[1..start] {
                            if ui.button(label).clicked() {
                                open = Some(Location {
                                    path: path.clone(),
                                    line: None,
                                });
                                ui.close();
                            }
                        }
                    });
                    ui.weak("›");
                }
                let width = (label.chars().count() as f32 * 8.0 + 16.0).clamp(24.0, 160.0);
                if ui
                    .add_sized([width, 20.0], egui::Button::new(label).small().truncate())
                    .on_hover_text(path.display().to_string())
                    .clicked()
                {
                    open = Some(Location {
                        path: path.clone(),
                        line: None,
                    });
                }
            }
        });
        if let Some(location) = open {
            self.open(ui.ctx(), location);
        }
    }

    pub(super) fn show_with_sidebar(&mut self, ui: &mut Ui) {
        let is_file = self
            .document
            .as_ref()
            .is_some_and(|d| d.directory.is_none());
        if self.sidebar_open && is_file && ui.available_width() >= 640.0 {
            let parent = self
                .current
                .as_ref()
                .and_then(|c| c.path.parent())
                .map(PathBuf::from);
            if let Some(parent) = parent {
                let sidebar = self
                    .sidebar
                    .get_or_insert_with(|| Box::new(Reader::default()));
                if sidebar.current.as_ref().is_none_or(|c| c.path != parent) {
                    sidebar.navigate(
                        ui.ctx(),
                        Location {
                            path: parent,
                            line: None,
                        },
                    );
                } else if sidebar.document.is_none()
                    && sidebar.pending.is_none()
                    && sidebar.error.is_none()
                {
                    sidebar.reload(ui.ctx());
                }
                sidebar.tick(ui.ctx());
                let mut opened = None;
                let panel = egui::Panel::left(ui.id().with("folder_sidebar"))
                    .default_size(240.0)
                    .min_size(180.0)
                    .max_size(ui.available_width() * 0.45)
                    .show(ui, |ui| {
                        if let Some(error) = &sidebar.error {
                            ui.label(error);
                        }
                        if let Some(directory) =
                            sidebar.document.as_ref().and_then(|d| d.directory.as_ref())
                        {
                            opened = directory.show(
                                ui,
                                &mut sidebar.place.folder,
                                sidebar.revision,
                                true,
                            );
                        } else if sidebar.pending.is_some() {
                            ui.spinner();
                        }
                    });
                if ui.input(|i| i.pointer.any_pressed()) {
                    self.sidebar_focused = ui
                        .input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| panel.response.rect.contains(p));
                }
                if let Some(open) = opened {
                    if open.new_tab {
                        self.new_tab = Some(open.location);
                    } else {
                        self.open(ui.ctx(), open.location);
                    }
                }
            }
        } else {
            if self.sidebar_open && is_file {
                ui.weak("Widen the window to show the folder sidebar.");
            }
            if let Some(sidebar) = &mut self.sidebar {
                sidebar.suspend();
            }
            self.sidebar_focused = false;
        }
        self.show_content(ui);
    }
}

pub(super) fn breadcrumbs(path: &std::path::Path) -> Vec<(String, PathBuf)> {
    path.ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|part| {
            let label = part
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "/".into());
            (label, part.to_path_buf())
        })
        .collect()
}
