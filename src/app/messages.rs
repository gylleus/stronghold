//! Disk reads, image decoding and durable writes live on a worker; egui consumes snapshots.
use super::StrongholdApp;
mod paste;
use crate::{
    messages::Store,
    ui::messages::{Command, Model, Panel},
};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

enum Update {
    Model(Arc<Model>),
    Saved(String, Result<(), String>),
    Attached(String, Result<PathBuf, String>),
    Image(PathBuf, Result<egui::ColorImage, String>),
    Error(String),
}

pub(super) struct Messages {
    commands: Sender<Command>,
    updates: Receiver<Update>,
    pub dead: Option<(String, String)>,
    paste: paste::Paste,
}

impl Messages {
    pub fn new(dir: PathBuf, ctx: egui::Context) -> Self {
        let paste = paste::Paste::new(ctx.clone());
        let (commands, rx) = crossbeam_channel::unbounded();
        let (tx, updates) = crossbeam_channel::unbounded();
        let picker_tx = commands.clone();
        std::thread::spawn(move || {
            let store = Store::new(&dir);
            let mut stamp = None;
            let mut initial = true;
            loop {
                let command = match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(c) => Some(c),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                    Err(_) => break,
                };
                if let Some(command) = command {
                    match command {
                        Command::Send {
                            dwarf,
                            key,
                            parent,
                            draft,
                        } => {
                            let result = if let Some(parent) = parent {
                                store.reply(&parent, &draft.text, draft.pictures, super::now_ms())
                            } else {
                                store.send(&dwarf, &draft.text, draft.pictures, super::now_ms())
                            };
                            let _ = tx.send(Update::Saved(
                                key,
                                result.map(|_| ()).map_err(|e| e.to_string()),
                            ));
                            initial = true;
                        }
                        Command::Attach { key, path } => {
                            let result = decode(&path)
                                .and_then(|_| store.attach(&path).map_err(|e| e.to_string()));
                            let _ = tx.send(Update::Attached(key, result));
                        }
                        Command::Paste { key } => {
                            // A text paste is normal; no image on the clipboard is not an error.
                            if let Ok(mut clipboard) = arboard::Clipboard::new()
                                && let Ok(image) = clipboard.get_image()
                            {
                                let result = encode_clipboard(image).and_then(|bytes| {
                                    store.attach_bytes(&bytes, "png").map_err(|e| e.to_string())
                                });
                                let _ = tx.send(Update::Attached(key, result));
                            }
                        }
                        Command::Pick { key } => {
                            let sender = picker_tx.clone();
                            let errors = tx.clone();
                            std::thread::spawn(move || match pick() {
                                Ok(Some(path)) => {
                                    let _ = sender.send(Command::Attach { key, path });
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    let _ = errors.send(Update::Error(e));
                                }
                            });
                        }
                        Command::Load(path) => {
                            let result = decode(&path);
                            let _ = tx.send(Update::Image(path, result));
                        }
                        _ => {}
                    }
                }
                let next_stamp = std::fs::metadata(dir.join(crate::messages::FILE))
                    .ok()
                    .map(|m| (m.len(), m.modified().ok()));
                if initial || next_stamp != stamp {
                    match store.read() {
                        Ok(snapshot) => {
                            let _ =
                                tx.send(Update::Model(Arc::new(Model::from_snapshot(snapshot))));
                            stamp = next_stamp;
                            initial = false;
                        }
                        Err(e) => {
                            let _ = tx.send(Update::Error(format!("Cannot read messages: {e}")));
                            initial = false;
                        }
                    }
                }
                ctx.request_repaint();
            }
        });
        Self {
            commands,
            updates,
            dead: None,
            paste,
        }
    }
}

fn decode(path: &Path) -> Result<egui::ColorImage, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Choose a picture file.".into());
    }
    let mut bytes = Vec::new();
    file.take(20 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err("Pictures must be at most 20 MB.".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|_| "Could not read this picture.".to_owned())?
        .thumbnail(2048, 2048)
        .to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    ))
}

fn encode_clipboard(image: arboard::ImageData<'_>) -> Result<Vec<u8>, String> {
    if image.bytes.len() > 64 * 1024 * 1024 {
        return Err("This picture is too large.".into());
    }
    let buffer = image::RgbaImage::from_raw(
        image.width as u32,
        image.height as u32,
        image.bytes.into_owned(),
    )
    .ok_or("Could not read this picture.")?;
    let mut bytes = std::io::Cursor::new(Vec::new());
    buffer
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(bytes.into_inner())
}

#[cfg(target_os = "macos")]
fn pick() -> Result<Option<PathBuf>, String> {
    let output = std::process::Command::new("osascript").args(["-e", "POSIX path of (choose file with prompt \"Choose a picture\" of type {\"public.image\"})"]).output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return if error.contains("-128") {
            Ok(None)
        } else {
            Err("Could not open the picture picker. Drop or paste a picture instead.".into())
        };
    }
    Ok(Some(PathBuf::from(
        String::from_utf8_lossy(&output.stdout).trim(),
    )))
}
#[cfg(not(target_os = "macos"))]
fn pick() -> Result<Option<PathBuf>, String> {
    Err("Drop or paste a picture to attach it.".into())
}

impl StrongholdApp {
    pub(super) fn poll_messages(&mut self, ctx: &egui::Context) {
        if self.messages.paste.take()
            && let Some(panel) = self.input.messages.as_ref().filter(|p| p.active)
            && let Some((id, key)) = &panel.paste_target
            && ctx.memory(|m| m.has_focus(*id))
        {
            let _ = self
                .messages
                .commands
                .send(Command::Paste { key: key.clone() });
        }
        let updates: Vec<_> = self.messages.updates.try_iter().collect();
        for update in updates {
            let panel = self.input.messages.get_or_insert_with(Panel::default);
            match update {
                Update::Model(model) => {
                    let old = panel.model.clone();
                    let ready = panel.ready;
                    panel.update(model.clone());
                    self.clear_message_notices(&old, &model);
                    if ready {
                        let new: Vec<_> = model
                            .threads
                            .values()
                            .flat_map(|t| &t.messages)
                            .filter(|m| {
                                !old.roots.contains_key(&m.id)
                                    && m.from != crate::messages::KARL
                                    && m.report_id.is_none()
                                    && m.kind != "notify"
                            })
                            .cloned()
                            .collect();
                        for message in new {
                            let name = self
                                .snapshot
                                .as_ref()
                                .and_then(|s| {
                                    s.nodes
                                        .iter()
                                        .find(|n| n.id.as_str() == model.latest(message.dwarf()))
                                })
                                .map(|n| n.label.clone())
                                .unwrap_or_else(|| "Dwarf".into());
                            let mut notice = crate::notify::Incoming::new(
                                crate::notify::Source::Agent,
                                crate::notify::Severity::Info,
                                &name,
                                &message.text,
                            )
                            .with_target(format!("message:{}", message.id));
                            notice.sender = Some(message.dwarf().into());
                            notice.agent_label = Some(name);
                            self.raise(notice);
                        }
                    }
                }
                Update::Saved(key, result) => panel.saved(&key, result),
                Update::Attached(key, result) => match result {
                    Ok(path) => {
                        let draft = panel.drafts.entry(key).or_default();
                        if !draft.pictures.contains(&path) {
                            draft.pictures.push(path);
                        }
                    }
                    Err(e) => panel.error = Some(e),
                },
                Update::Image(path, image) => panel.image_ready(ctx, path, image),
                Update::Error(e) => panel.error = Some(e),
            }
        }
        let commands = self
            .input
            .messages
            .as_mut()
            .map(|p| std::mem::take(&mut p.outbox))
            .unwrap_or_default();
        for command in commands {
            match command {
                Command::Chat { dwarf, text } => {
                    if let Some(panel) = self.input.messages.as_mut() {
                        panel.active = false;
                    }
                    self.input.show_screen = false;
                    self.input.show_scrollback = false;
                    if !text.is_empty() {
                        *self
                            .input
                            .draft_mut(dwarf.strip_prefix("term:").unwrap_or(&dwarf)) = text;
                    }
                }
                Command::Run { dwarf, command } => self.input.review_command(
                    dwarf.strip_prefix("term:").unwrap_or(&dwarf).into(),
                    command,
                ),
                Command::Grave(dwarf) => {
                    let destination = crate::attention::navigation::destination(
                        self.snapshot.as_ref(),
                        self.graveyard.poll(),
                        &dwarf,
                    );
                    self.open_dwarf_at(destination);
                }
                command => {
                    let _ = self.messages.commands.send(command);
                }
            }
        }
    }

    pub(super) fn messages_window(&mut self, ctx: &egui::Context) {
        if let Some((dwarf, name)) = self.messages.dead.clone() {
            let mut open = true;
            egui::Window::new(format!("{name} · Messages"))
                .id(egui::Id::new("dead-dwarf-messages"))
                .open(&mut open)
                .default_size([560.0, 680.0])
                .show(ctx, |ui| {
                    if let Some(panel) = self.input.messages.as_mut() {
                        panel.show(ui, &dwarf, &name, true, super::now_ms());
                    }
                });
            if !open {
                self.messages.dead = None;
            }
        }
    }

    pub(super) fn open_message(&mut self, dwarf: &str, message: &str) {
        let panel = self.input.messages.get_or_insert_with(Panel::default);
        let dwarf = panel.model.latest(dwarf).to_owned();
        panel.open(&dwarf, message);
        let destination = crate::attention::navigation::destination(
            self.snapshot.as_ref(),
            self.graveyard.poll(),
            &dwarf,
        );
        match destination {
            crate::attention::navigation::Destination::Live(id) => {
                self.messages.dead = None;
                self.select_and_focus(id);
                self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
            }
            crate::attention::navigation::Destination::Grave(ref id) => {
                let name = self
                    .graveyard
                    .poll()
                    .graves
                    .iter()
                    .find(|g| &g.entry.ghost_id == id)
                    .map(|g| g.entry.name.as_deref().unwrap_or(&g.entry.label).to_owned())
                    .unwrap_or_else(|| "Dwarf".into());
                self.messages.dead = Some((dwarf, name));
            }
            _ => self.messages.dead = Some((dwarf, "Dwarf".into())),
        }
    }
}
