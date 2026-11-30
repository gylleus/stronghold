//! Bounded, non-recursive directory snapshots. No filesystem work happens while drawing.
use crate::file_paths::Location;
use eframe::egui::{self, RichText, Ui};
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Folder,
    File,
    Link,
    Special,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::File => "File",
            Self::Link => "Link",
            Self::Special => "Special file",
        }
    }
}

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    name: String,
    search_name: String,
    kind: Kind,
    bytes: Option<u64>,
    hidden: bool,
}

#[derive(Clone, Default)]
pub(super) struct FolderState {
    pub filter: String,
    pub show_hidden: bool,
    pub selected: Option<PathBuf>,
    pub scroll: f32,
    pub reveal_selection: bool,
}

pub(super) struct OpenRequest {
    pub location: Location,
    pub new_tab: bool,
}

#[derive(Debug)]
pub(super) struct Directory {
    entries: Vec<Entry>,
    truncated: bool,
}

impl Directory {
    pub fn read(path: &Path) -> Result<Self, String> {
        Self::read_with_limit(path, MAX_ENTRIES)
    }

    fn read_with_limit(path: &Path, limit: usize) -> Result<Self, String> {
        let error = |e| format!("Could not list this folder: {e}");
        let mut entries = Vec::new();
        let mut truncated = false;
        for result in std::fs::read_dir(path).map_err(error)? {
            let entry = result.map_err(error)?;
            if entries.len() == limit {
                truncated = true;
                break;
            }
            let ty = entry.file_type().map_err(error)?;
            let kind = if ty.is_dir() {
                Kind::Folder
            } else if ty.is_symlink() {
                Kind::Link
            } else if ty.is_file() {
                Kind::File
            } else {
                Kind::Special
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            entries.push(Entry {
                path: entry.path(),
                hidden: name.starts_with('.'),
                search_name: name.to_lowercase(),
                name,
                kind,
                // Never follow a symlink during enumeration; resolve only on an explicit click.
                bytes: (kind == Kind::File)
                    .then(|| entry.metadata().ok().map(|m| m.len()))
                    .flatten(),
            });
        }
        entries.sort_by(|a, b| {
            (a.kind != Kind::Folder, &a.search_name, &a.path).cmp(&(
                b.kind != Kind::Folder,
                &b.search_name,
                &b.path,
            ))
        });
        Ok(Self { entries, truncated })
    }

    fn visible(&self, filter: &str, show_hidden: bool) -> Vec<&Entry> {
        let filter = filter.to_lowercase();
        self.entries
            .iter()
            .filter(|entry| (show_hidden || !entry.hidden) && entry.search_name.contains(&filter))
            .collect()
    }

    pub fn key(&self, key: egui::Key, state: &mut FolderState) -> Option<Location> {
        let visible = self
            .visible(&state.filter, state.show_hidden)
            .into_iter()
            .filter(|e| e.kind != Kind::Special)
            .collect::<Vec<_>>();
        if visible.is_empty() {
            return None;
        }
        let at = state
            .selected
            .as_ref()
            .and_then(|path| visible.iter().position(|e| &e.path == path));
        if key == egui::Key::Enter {
            return at.map(|i| Location {
                path: visible[i].path.clone(),
                line: None,
            });
        }
        let index = match key {
            egui::Key::ArrowDown => at.map_or(0, |i| (i + 1).min(visible.len() - 1)),
            egui::Key::ArrowUp => at.map_or(visible.len() - 1, |i| i.saturating_sub(1)),
            _ => return None,
        };
        state.selected = Some(visible[index].path.clone());
        state.reveal_selection = true;
        None
    }

    pub fn show(
        &self,
        ui: &mut Ui,
        state: &mut FolderState,
        revision: u64,
        compact: bool,
    ) -> Option<OpenRequest> {
        ui.horizontal_wrapped(|ui| {
            ui.heading(if compact { "Folder" } else { "Folder contents" });
            if !compact {
                ui.weak("Click a name to open · ⌘-click for new tab");
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.filter)
                    .hint_text("Filter names…")
                    .desired_width(220.0_f32.min(ui.available_width())),
            );
            ui.checkbox(&mut state.show_hidden, "Show hidden files");
        });
        let visible = self.visible(&state.filter, state.show_hidden);
        ui.weak(if compact {
            format!("{} of {} items", visible.len(), self.entries.len())
        } else {
            format!(
                "{} shown · {} entries loaded",
                visible.len(),
                self.entries.len()
            )
        });
        if self.truncated {
            ui.colored_label(ui.visuals().warn_fg_color,
                "Large folder: only the first 5,000 entries were loaded. Filtering searches this subset. Use Reveal in Finder for the full folder.");
        }
        if self.entries.is_empty() {
            ui.label("This folder is empty.");
        } else if visible.is_empty() {
            ui.label("No matching files. Clear the filter or show hidden files.");
        }
        let gap = ui.spacing().item_spacing.x;
        let name_width = if compact {
            ui.available_width()
        } else {
            (ui.available_width() - 170.0 - 2.0 * gap).max(60.0)
        };
        let row_height = ui.spacing().interact_size.y.max(26.0);
        ui.horizontal(|ui| {
            cell(ui, name_width, row_height, |ui| {
                ui.strong("Name");
            });
            if !compact {
                cell(ui, 90.0, row_height, |ui| {
                    ui.strong("Kind");
                });
                cell(ui, 80.0, row_height, |ui| {
                    ui.strong("Size");
                });
            }
        });
        ui.separator();
        let mut opened = None;
        if state.reveal_selection {
            if let Some(index) = visible
                .iter()
                .position(|e| Some(&e.path) == state.selected.as_ref())
            {
                let y = index as f32 * (row_height + ui.spacing().item_spacing.y);
                state.scroll = state
                    .scroll
                    .min(y)
                    .max(y + row_height - ui.available_height())
                    .max(0.0);
            }
            state.reveal_selection = false;
        }
        let output = egui::ScrollArea::vertical()
            .vertical_scroll_offset(state.scroll)
            .id_salt(("folder_entries", revision))
            .auto_shrink([false, false])
            .show_rows(ui, row_height, visible.len(), |ui, rows| {
                for row in rows {
                    let entry = visible[row];
                    if state.selected.as_ref() == Some(&entry.path) {
                        let rect = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(ui.available_width(), row_height),
                        );
                        ui.painter()
                            .rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
                    }
                    ui.push_id(&entry.path, |ui| {
                        ui.horizontal(|ui| {
                            cell(ui, name_width, row_height, |ui| {
                                let text =
                                    RichText::new(&entry.name).color(ui.visuals().hyperlink_color);
                                let text = if entry.kind == Kind::Folder {
                                    text.strong()
                                } else {
                                    text
                                };
                                let response = ui
                                    .add_enabled(
                                        entry.kind != Kind::Special,
                                        egui::Label::new(text)
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(entry.path.display().to_string())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                let mut new_tab = response.middle_clicked()
                                    || (response.clicked() && ui.input(|i| i.modifiers.command));
                                response.context_menu(|ui| {
                                    if ui.button("Open in new tab").clicked() {
                                        new_tab = true;
                                        ui.close();
                                    }
                                });
                                if (response.clicked() || new_tab) && entry.kind != Kind::Special {
                                    state.selected = Some(entry.path.clone());
                                    opened = Some(OpenRequest {
                                        location: Location {
                                            path: entry.path.clone(),
                                            line: None,
                                        },
                                        new_tab,
                                    });
                                }
                            });
                            if !compact {
                                cell(ui, 90.0, row_height, |ui| {
                                    ui.weak(entry.kind.label());
                                });
                                cell(ui, 80.0, row_height, |ui| {
                                    ui.weak(
                                        entry.bytes.map(byte_size).unwrap_or_else(|| "—".into()),
                                    );
                                });
                            }
                        });
                    });
                }
            });
        state.scroll = output.state.offset.y;
        opened
    }
}

fn cell(ui: &mut Ui, width: f32, height: f32, draw: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(egui::vec2(width, height));
            draw(ui);
        },
    );
}

fn byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_first_filter_hidden_and_preserve_exact_names() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("Z folder")).unwrap();
        for name in ["a.md", "Report #1:7.md", ".hidden"] {
            std::fs::write(temp.path().join(name), b"hello").unwrap();
        }
        let listing = Directory::read(temp.path()).unwrap();
        assert_eq!(listing.entries[0].name, "Z folder");
        assert_eq!(
            listing
                .visible("", false)
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["Z folder", "a.md", "Report #1:7.md"]
        );
        assert_eq!(listing.visible("", true).len(), 4);
        let matched = listing.visible("REPORT", false);
        assert_eq!(matched[0].path, temp.path().join("Report #1:7.md"));
        assert_eq!(matched[0].bytes, Some(5));
        assert!(listing.visible("no match", true).is_empty());
    }

    #[test]
    fn empty_missing_and_bounded_folders() {
        let temp = tempfile::tempdir().unwrap();
        assert!(Directory::read(temp.path()).unwrap().entries.is_empty());
        assert!(
            Directory::read(&temp.path().join("missing"))
                .unwrap_err()
                .contains("Could not list")
        );
        for name in ["one", "two", "three"] {
            std::fs::write(temp.path().join(name), "").unwrap();
        }
        assert!(
            !Directory::read_with_limit(temp.path(), 3)
                .unwrap()
                .truncated
        );
        let limited = Directory::read_with_limit(temp.path(), 2).unwrap();
        assert!(limited.truncated);
        assert_eq!(limited.entries.len(), 2);
        assert!(Directory::read(&temp.path().join("one")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_traversed() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        symlink(temp.path(), temp.path().join("loop")).unwrap();
        symlink(temp.path().join("missing"), temp.path().join("broken")).unwrap();
        let listing = Directory::read(temp.path()).unwrap();
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(
            listing
                .entries
                .iter()
                .filter(|e| e.kind == Kind::Link)
                .count(),
            2
        );
    }

    #[cfg(unix)]
    #[test]
    fn clicking_a_lossy_display_name_keeps_the_original_path_bytes() {
        use std::os::unix::ffi::OsStringExt;
        // APFS rejects these names on disk; other Unix filesystems allow them.
        let path = PathBuf::from(std::ffi::OsString::from_vec(
            b"/tmp/report-\xff.md".to_vec(),
        ));
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let listing = Directory {
            entries: vec![Entry {
                path: path.clone(),
                name: name.clone(),
                search_name: name.to_lowercase(),
                kind: Kind::File,
                bytes: Some(5),
                hidden: false,
            }],
            truncated: false,
        };
        let clicked = crate::ui::test_util::click_label(&name, |ui| {
            listing.show(ui, &mut FolderState::default(), 0, false)
        });
        assert_eq!(clicked.unwrap().location.path, path);
    }
}
