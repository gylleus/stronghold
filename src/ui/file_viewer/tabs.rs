//! A small tab shell around independent readers. Inactive tabs retain places, not decoded images.
use super::{RECENTS, Reader, html::Browser};
use crate::file_paths::Location;
use eframe::egui::{self, Ui};

const MAX_TABS: usize = 12;
struct Tab {
    id: u64,
    reader: Reader,
}

pub struct FileViewer {
    pub focused: bool,
    pub requested: Option<Location>,
    pub pop_requested: bool,
    incoming: Browser,
    browser: Browser,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    recent: Vec<Location>,
    notice: Option<String>,
    reveal_tab: bool,
}

impl Default for FileViewer {
    fn default() -> Self {
        Self {
            focused: false,
            requested: None,
            pop_requested: false,
            incoming: Browser::default(),
            browser: Browser::default(),
            tabs: vec![Tab {
                id: 0,
                reader: Reader {
                    focus_path: true,
                    ..Default::default()
                },
            }],
            active: 0,
            next_id: 1,
            recent: Vec::new(),
            notice: None,
            reveal_tab: true,
        }
    }
}

impl FileViewer {
    pub fn recent(&self) -> &[Location] {
        &self.recent
    }
    pub fn restore_recent(&mut self, recent: Vec<Location>) {
        self.recent = recent
            .into_iter()
            .filter(|l| l.path.is_absolute())
            .take(RECENTS)
            .collect();
    }
    fn remember(&mut self) {
        if let Some(location) = &self.tabs[self.active].reader.current {
            self.recent.retain(|l| l.path != location.path);
            self.recent.insert(0, location.clone());
            self.recent.truncate(RECENTS);
        }
    }
    fn activate(&mut self, ctx: &egui::Context, index: usize) {
        if index == self.active {
            return;
        }
        self.tabs[self.active].reader.suspend();
        self.active = index;
        self.reveal_tab = true;
        self.tabs[index].reader.reload(ctx);
        self.notice = None;
        self.remember();
    }
    fn new_tab(&mut self, ctx: &egui::Context) -> bool {
        if self.tabs.len() == MAX_TABS {
            self.notice = Some("12 tabs are open. Close a tab before opening another.".into());
            return false;
        }
        self.tabs.push(Tab {
            id: self.next_id,
            reader: Reader {
                focus_path: true,
                ..Default::default()
            },
        });
        self.next_id += 1;
        self.activate(ctx, self.tabs.len() - 1);
        true
    }
    fn close(&mut self, ctx: &egui::Context, index: usize) {
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.tabs.push(Tab {
                id: self.next_id,
                reader: Reader {
                    focus_path: true,
                    ..Default::default()
                },
            });
            self.next_id += 1;
            self.active = 0;
        } else if index == self.active {
            self.active = index.min(self.tabs.len() - 1);
            self.tabs[self.active].reader.reload(ctx);
        } else if index < self.active {
            self.active -= 1;
        }
        self.notice = None;
        self.reveal_tab = true;
        self.remember();
    }
    /// Only in-app requests should switch views or close the originating panel.
    pub(crate) fn open_requested(&mut self, ctx: &egui::Context) -> bool {
        let target = match super::take_request(ctx).or(self.requested.take()) {
            Some(location) => self.incoming.route(ctx, location),
            None => self.incoming.poll(),
        };
        if let Some(location) = target {
            self.open_tab(ctx, location);
            return true;
        }
        if let Some(error) = &self.incoming.error {
            let modal = egui::Modal::new(egui::Id::new("html_open_error")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.colored_label(ui.visuals().error_fg_color, error);
                if ui.button("Dismiss").clicked() {
                    ui.close();
                }
            });
            if modal.should_close() {
                self.incoming.error = None;
            }
        }
        false
    }

    pub fn open(&mut self, ctx: &egui::Context, location: Location) {
        if let Some(location) = self.browser.route(ctx, location) {
            self.open_tab(ctx, location);
        }
    }

    fn open_tab(&mut self, ctx: &egui::Context, location: Location) {
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.reader
                .current
                .as_ref()
                .is_some_and(|at| at.path == location.path)
        }) {
            self.activate(ctx, index);
            if location.line.is_some() {
                let reader = &mut self.tabs[index].reader;
                reader.navigate(ctx, location);
                reader.jump = true;
                reader.place.source = true;
            }
            self.remember();
            return;
        }
        if self.tabs[self.active].reader.current.is_some() && !self.new_tab(ctx) {
            return;
        }
        self.tabs[self.active].reader.navigate(ctx, location);
        self.remember();
    }

    /// Called before global shortcuts, only when the Files surface is active.
    pub fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.top_modal_layer().is_some()) || egui::Popup::is_any_open(ctx) {
            return;
        }
        let typing = ctx.text_edit_focused();
        let reader = &self.tabs[self.active].reader;
        let browsing = reader
            .document
            .as_ref()
            .is_some_and(|d| d.directory.is_some())
            || (reader.sidebar_open && reader.sidebar_focused);
        let commands = take_keys(ctx, typing, browsing);
        for command in commands {
            match command {
                Command::New => {
                    self.new_tab(ctx);
                }
                Command::Close => self.close(ctx, self.active),
                Command::Cycle(forward) => {
                    let count = self.tabs.len();
                    self.activate(
                        ctx,
                        (self.active + if forward { 1 } else { count - 1 }) % count,
                    );
                }
                Command::History(forward) => {
                    self.tabs[self.active].reader.history_step(ctx, forward)
                }
                Command::Up => self.tabs[self.active].reader.up(ctx),
                Command::Browse(key) => self.tabs[self.active].reader.browse_key(ctx, key),
            }
        }
        self.remember();
    }

    pub fn show(&mut self, ui: &mut Ui) {
        if let Some(folder) = self.browser.poll() {
            self.open_tab(ui.ctx(), folder);
        }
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
                .selected_text("Recent files & folders")
                .show_ui(ui, |ui| {
                    for location in &self.recent {
                        if ui
                            .selectable_label(false, location.path.display().to_string())
                            .clicked()
                        {
                            selected = Some(location.clone());
                        }
                    }
                });
            if let Some(location) = selected {
                self.open(ui.ctx(), location);
            }
            ui.menu_button("?", |ui| {
                ui.strong("Files shortcuts");
                for line in [
                    "⌘T: new tab · ⌘W: close tab",
                    "Ctrl+Tab / Ctrl+Shift+Tab: switch tabs",
                    "⌘[ / ⌘]: Back / Forward",
                    "⌘↑: parent folder",
                    "↑ / ↓: select file · Enter: open",
                    "⌘-click / middle-click: open in new tab",
                ] {
                    ui.label(line);
                }
            })
            .response
            .on_hover_text("Files shortcuts");
        });
        let mut activate = None;
        let mut close = None;
        let reveal = std::mem::take(&mut self.reveal_tab);
        ui.horizontal(|ui| {
            egui::ScrollArea::horizontal()
                .id_salt("file_tabs")
                .max_width((ui.available_width() - 40.0).max(100.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (index, tab) in self.tabs.iter().enumerate() {
                            ui.push_id(tab.id, |ui| {
                                let path = tab.reader.current.as_ref().map(|l| &l.path);
                                let name = path
                                    .map(|p| {
                                        p.file_name()
                                            .unwrap_or(p.as_os_str())
                                            .to_string_lossy()
                                            .into_owned()
                                    })
                                    .unwrap_or_else(|| "New tab".into());
                                let width =
                                    (name.chars().count() as f32 * 8.0 + 20.0).clamp(70.0, 180.0);
                                let response = ui
                                    .add_sized(
                                        [width, 26.0],
                                        egui::Button::selectable(index == self.active, name)
                                            .truncate(),
                                    )
                                    .on_hover_text(
                                        path.map(|p| p.display().to_string()).unwrap_or_default(),
                                    );
                                if reveal && index == self.active {
                                    response.scroll_to_me(Some(egui::Align::Center));
                                }
                                if response.clicked() {
                                    activate = Some(index);
                                }
                                if response.middle_clicked()
                                    || ui
                                        .small_button("×")
                                        .on_hover_text("Close tab (⌘W)")
                                        .clicked()
                                {
                                    close = Some(index);
                                }
                            });
                        }
                    });
                });
            if ui.button("+ Tab").on_hover_text("New tab (⌘T)").clicked() {
                self.new_tab(ui.ctx());
            }
        });
        if let Some(index) = activate {
            self.activate(ui.ctx(), index);
        }
        if let Some(index) = close {
            self.close(ui.ctx(), index);
        }
        self.browser.show_error(ui);
        if let Some(notice) = &self.notice {
            ui.label(notice);
        }
        let tab = &mut self.tabs[self.active];
        ui.push_id(tab.id, |ui| tab.reader.show(ui));
        if let Some(location) = self.tabs[self.active].reader.new_tab.take() {
            self.open(ui.ctx(), location);
        }
        self.remember();
    }
}

#[derive(Debug, PartialEq)]
enum Command {
    New,
    Close,
    Cycle(bool),
    History(bool),
    Up,
    Browse(egui::Key),
}

fn take_keys(ctx: &egui::Context, typing: bool, browsing: bool) -> Vec<Command> {
    let mut commands = Vec::new();
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                modifiers: m,
                pressed: true,
                ..
            } = event
            else {
                return true;
            };
            use egui::Key;
            let command = if m.ctrl && !m.alt && !m.mac_cmd && *key == Key::Tab {
                Some(Command::Cycle(!m.shift))
            } else if m.command && !m.alt && !m.shift {
                match key {
                    Key::T => Some(Command::New),
                    Key::W => Some(Command::Close),
                    Key::OpenBracket => Some(Command::History(false)),
                    Key::CloseBracket => Some(Command::History(true)),
                    Key::ArrowUp if !typing => Some(Command::Up),
                    _ => None,
                }
            } else if m.is_none()
                && !typing
                && browsing
                && matches!(key, Key::ArrowUp | Key::ArrowDown | Key::Enter)
            {
                Some(Command::Browse(*key))
            } else {
                None
            };
            if let Some(command) = command {
                commands.push(command);
                false
            } else {
                true
            }
        })
    });
    commands
}

#[cfg(test)]
mod tests;
