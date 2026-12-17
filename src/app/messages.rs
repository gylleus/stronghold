//! Disk reads, image decoding and durable writes live on a worker; egui consumes snapshots.
use super::StrongholdApp;
mod paste;
mod recovery;
use crate::{
    messages::Store,
    ui::messages::{Command, Model, Panel},
};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

enum Update {
    Model(Arc<Model>),
    Saved(String, Result<String, String>),
    Attached(String, Result<Option<PathBuf>, String>),
    Image(PathBuf, Result<egui::ColorImage, String>),
    Error(String),
    Approved(String, Result<(), String>),
    Picked(String, Result<Option<PathBuf>, String>),
    Stopped,
}

pub(super) struct Messages {
    commands: Sender<Option<Command>>,
    updates: Receiver<Update>,
    update_tx: Sender<Update>,
    dir: PathBuf,
    recovery: recovery::Recovery,
    pub dead: Option<(String, String)>,
    paste: paste::Paste,
}

impl Messages {
    pub fn new(dir: PathBuf, ctx: egui::Context) -> Self {
        let paste = paste::Paste::new(ctx.clone());
        let (tx, updates) = crossbeam_channel::unbounded();
        let commands = start_reader(dir.clone(), ctx, tx.clone());
        Self {
            commands,
            updates,
            update_tx: tx,
            dir,
            recovery: recovery::Recovery::default(),
            dead: None,
            paste,
        }
    }
    fn restart(&mut self, ctx: &egui::Context) {
        self.commands = start_reader(self.dir.clone(), ctx.clone(), self.update_tx.clone());
    }
}

fn start_reader(dir: PathBuf, ctx: egui::Context, tx: Sender<Update>) -> Sender<Option<Command>> {
    let (commands, rx) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        recovery::watch(|| reader(dir, ctx.clone(), rx, tx.clone()));
        let _ = tx.send(Update::Stopped);
        ctx.request_repaint();
    });
    commands
}

// Independent of the reader: an open native dialog neither blocks Send nor loses
// its result when the reader restarts.
fn start_picker(
    dir: PathBuf,
    ctx: egui::Context,
    tx: Sender<Update>,
    key: String,
    choose: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static,
) {
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            choose()?
                .map(|path| {
                    decode(&path)
                        .and_then(|_| Store::new(&dir).attach(&path).map_err(|e| e.to_string()))
                })
                .transpose()
        }))
        .unwrap_or_else(|_| Err("Could not read the chosen picture.".into()));
        let _ = tx.send(Update::Picked(key, result));
        ctx.request_repaint();
    });
}

fn reader(dir: PathBuf, ctx: egui::Context, rx: Receiver<Option<Command>>, tx: Sender<Update>) {
    let store = Store::new(&dir);
    let mut stamp = [None, None, None];
    let mut initial = true;
    loop {
        let command = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Some(c)) => Some(c),
            Ok(None) => break,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
            Err(_) => break,
        };
        let mut changed = command.is_some();
        if let Some(command) = command {
            match command {
                Command::SendAnyway(id) => {
                    let result = store
                        .send_anyway(&id, super::now_ms())
                        .map_err(|e| e.to_string());
                    let _ = tx.send(Update::Approved(id, result));
                    initial = true;
                }
                Command::Send {
                    dwarf,
                    key,
                    parent,
                    draft,
                } => {
                    let result = save_reply(&store, &dwarf, parent.as_deref(), draft);
                    let _ = tx.send(Update::Saved(
                        key,
                        result.map(|m| m.id).map_err(|e| e.to_string()),
                    ));
                    initial = true;
                }
                Command::Attach { key, path } => {
                    let result =
                        decode(&path).and_then(|_| store.attach(&path).map_err(|e| e.to_string()));
                    let _ = tx.send(Update::Attached(key, result.map(Some)));
                }
                Command::Paste { key } => {
                    // A text paste is normal; no image on the clipboard is not an error.
                    let result = match arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
                        Ok(image) => encode_clipboard(image)
                            .and_then(|bytes| {
                                store.attach_bytes(&bytes, "png").map_err(|e| e.to_string())
                            })
                            .map(Some),
                        Err(_) => Ok(None),
                    };
                    let _ = tx.send(Update::Attached(key, result));
                }
                Command::Load(path) => {
                    let result = decode(&path);
                    let _ = tx.send(Update::Image(path, result));
                }
                _ => {}
            }
        }
        let next_stamp = [
            crate::messages::FILE,
            crate::agent_reports::FILE,
            crate::history::FILE,
        ]
        .map(|file| {
            std::fs::metadata(dir.join(file))
                .ok()
                .map(|m| (m.len(), m.modified().ok()))
        });
        if initial || next_stamp != stamp {
            changed = true;
            match read_model(&store, &dir) {
                Ok(model) => {
                    let _ = tx.send(Update::Model(Arc::new(model)));
                    stamp = next_stamp;
                    initial = false;
                }
                Err(e) => {
                    stamp = next_stamp;
                    let _ = tx.send(Update::Error(format!("Cannot read messages: {e}")));
                    initial = false;
                }
            }
        }
        if changed {
            ctx.request_repaint();
        }
    }
}

fn read_model(store: &Store, dir: &Path) -> std::io::Result<Model> {
    let history = crate::history::History::new(dir).read()?;
    let current: Vec<crate::agent_reports::Report> =
        crate::envoy::inbox::load(&dir.join(crate::agent_reports::FILE))?;
    Ok(Model::from_snapshot(store.read()?).with_reports(
        history
            .events
            .into_iter()
            .filter_map(|e| e.report)
            .chain(current),
    ))
}

fn save_reply(
    store: &Store,
    dwarf: &str,
    parent: Option<&str>,
    draft: crate::ui::messages::Draft,
) -> std::io::Result<crate::messages::Message> {
    if let Some(parent) = parent {
        let snapshot = store.read()?;
        let message = snapshot
            .messages
            .iter()
            .find(|m| m.id == parent)
            .ok_or_else(|| std::io::Error::other("The question could not be found."))?;
        if snapshot.latest(message.dwarf()) != snapshot.latest(dwarf) {
            return Err(std::io::Error::other(
                "The question belongs to another dwarf.",
            ));
        }
        store.reply(parent, &draft.text, draft.pictures, super::now_ms())
    } else {
        store.send(dwarf, &draft.text, draft.pictures, super::now_ms())
    }
}

fn decode(path: &Path) -> Result<egui::ColorImage, String> {
    decode_guard(|| decode_picture(path))
}

// A corrupt picture must produce a per-file failure before supervision restarts
// the reader, otherwise the view would request the same poison picture again.
fn decode_guard(
    body: impl FnOnce() -> Result<egui::ColorImage, String>,
) -> Result<egui::ColorImage, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body))
        .unwrap_or_else(|_| Err("Could not read this picture.".into()))
}

fn decode_picture(path: &Path) -> Result<egui::ColorImage, String> {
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
        .map_err(|_| "Could not read this picture.".to_owned())?;
    let image = if image.width() > 2048 || image.height() > 2048 {
        image.thumbnail(2048, 2048)
    } else {
        image
    }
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

fn raised_target(
    model: &Model,
    snapshot: Option<&crate::model::ClanSnapshot>,
    plot: &crate::graveyard::watch::Plot,
    dwarf: &str,
) -> Option<crate::model::NodeId> {
    match crate::attention::navigation::destination(snapshot, plot, model.latest(dwarf)) {
        crate::attention::navigation::Destination::Live(id) => Some(id),
        _ => None,
    }
}

impl StrongholdApp {
    pub(super) fn poll_messages(&mut self, ctx: &egui::Context) {
        if let Some(panel) = self.input.messages.as_mut() {
            panel.prune_images(ctx);
        }
        if let Some(selected) = &self.selected
            && self.messages.dead.is_none()
            && let Some(panel) = self.input.messages.as_mut()
        {
            panel.select(selected.as_str());
        }
        if self.messages.paste.take()
            && let Some(panel) = self.input.messages.as_mut()
        {
            panel.paste(ctx);
        }
        let updates: Vec<_> = self.messages.updates.try_iter().collect();
        for update in updates {
            let panel = self.input.messages.get_or_insert_with(Panel::default);
            match update {
                Update::Model(model) => {
                    self.messages.recovery.working(Instant::now());
                    panel.reader_ready();
                    let old = panel.model.clone();
                    let ready = panel.ready;
                    panel.update(model.clone());
                    self.clear_message_notices(&old, &model);
                    if ready {
                        let mut seen = std::collections::HashSet::new();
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
                            .filter(|m| seen.insert(m.id.clone()))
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
                Update::Attached(key, result) => panel.attached(&key, result),
                Update::Picked(key, result) => panel.picked(&key, result),
                Update::Stopped => {
                    let report = self.messages.recovery.stopped(Instant::now());
                    panel.reader_stopped(report);
                }
                Update::Image(path, image) => panel.image_ready(ctx, path, image),
                Update::Error(e) => {
                    self.messages.recovery.read_error();
                    panel.error = Some(e);
                }
                Update::Approved(id, result) => {
                    panel.approving.remove(&id);
                    panel.error = result.err();
                }
            }
        }
        let now = Instant::now();
        if self.messages.recovery.restart_due(now) {
            self.messages.restart(ctx);
        }
        if let Some(wait) = self.messages.recovery.wait(now) {
            ctx.request_repaint_after(wait);
        }
        let commands = self
            .input
            .messages
            .as_mut()
            .map(|p| std::mem::take(&mut p.outbox))
            .unwrap_or_default();
        for command in commands {
            match command {
                Command::Pick { key } => start_picker(
                    self.messages.dir.clone(),
                    ctx.clone(),
                    self.messages.update_tx.clone(),
                    key,
                    pick,
                ),
                Command::OpenRaised(dwarf) => {
                    let target = self.input.messages.as_ref().and_then(|panel| {
                        raised_target(
                            &panel.model,
                            self.snapshot.as_ref(),
                            self.graveyard.poll(),
                            &dwarf,
                        )
                    });
                    if let Some(id) = target {
                        self.messages.dead = None;
                        if let Some(panel) = self.input.messages.as_mut() {
                            panel.active = true;
                        }
                        self.select_and_focus(id);
                        self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
                    }
                }
                Command::Chat => {
                    if let Some(panel) = self.input.messages.as_mut() {
                        panel.active = false;
                    }
                    self.input.show_screen = false;
                    self.input.show_scrollback = false;
                }
                Command::OpenLink { dwarf, url } => {
                    self.open_agent_link(Some(&crate::model::NodeId(dwarf)), &url)
                }
                Command::Run { dwarf, command } => self.input.review_command(
                    dwarf.strip_prefix("term:").unwrap_or(&dwarf).into(),
                    command,
                ),
                Command::Grave { dwarf, ask } => {
                    let destination = crate::attention::navigation::destination(
                        self.snapshot.as_ref(),
                        self.graveyard.poll(),
                        &dwarf,
                    );
                    if let crate::attention::navigation::Destination::Grave(id) = destination {
                        if ask {
                            self.graveyard_panel.request_consult(id);
                        } else {
                            self.graveyard_panel.request_resurrect(id);
                        }
                    } else {
                        self.open_dwarf_at(destination);
                    }
                }
                command => {
                    // Preserve commands Karl has not dispatched yet during backoff.
                    // A failed send also stays queued until the Stopped update arrives.
                    let queued = if self.messages.recovery.wait(now).is_some() {
                        Some(command)
                    } else {
                        self.messages
                            .commands
                            .send(Some(command))
                            .err()
                            .and_then(|e| e.0)
                    };
                    if let Some(command) = queued
                        && let Some(panel) = self.input.messages.as_mut()
                    {
                        panel.outbox.push(command);
                    }
                }
            }
        }
    }

    pub(super) fn messages_window(&mut self, ctx: &egui::Context) {
        if let Some((dwarf, name)) = self.messages.dead.clone() {
            let returned = self.input.messages.as_ref().is_some_and(|panel| {
                raised_target(
                    &panel.model,
                    self.snapshot.as_ref(),
                    self.graveyard.poll(),
                    &dwarf,
                )
                .is_some()
            });
            let mut open = true;
            egui::Window::new(format!("{name} · Messages"))
                .id(egui::Id::new("dead-dwarf-messages"))
                .open(&mut open)
                .default_size([560.0, 680.0])
                .show(ctx, |ui| {
                    if let Some(panel) = self.input.messages.as_mut() {
                        panel.set_returned(&dwarf, returned);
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

impl Drop for Messages {
    fn drop(&mut self) {
        let _ = self.commands.send(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pictures_are_decoded_off_thread_and_invalid_files_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("receipt.png");
        image::RgbaImage::from_pixel(32, 24, image::Rgba([255, 255, 255, 255]))
            .save(&path)
            .unwrap();
        let decoded = std::thread::spawn(move || decode(&path).unwrap())
            .join()
            .unwrap();
        assert_eq!(decoded.size, [32, 24]);
        let text = dir.path().join("not-a-picture.png");
        std::fs::write(&text, "hello").unwrap();
        assert!(decode(&text).is_err());
        assert!(decode(dir.path()).is_err());
        let large = dir.path().join("large.png");
        std::fs::File::create(&large)
            .unwrap()
            .set_len(20 * 1024 * 1024 + 1)
            .unwrap();
        assert!(decode(&large).is_err());
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::ui::messages::Draft;

    #[test]
    fn worker_refuses_a_parent_from_another_dwarf() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let question = store.send("term:a", "Hello", vec![], 1).unwrap();
        assert!(
            save_reply(
                &store,
                "term:b",
                Some(&question.id),
                Draft {
                    text: "Yes".into(),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert_eq!(store.read().unwrap().messages.len(), 1);
    }

    #[test]
    fn unchanged_reader_does_not_send_updates_or_request_repaints() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let (wake, wakes) = crossbeam_channel::unbounded();
        ctx.set_request_repaint_callback(move |_| {
            let _ = wake.send(());
        });
        let (commands, rx) = crossbeam_channel::unbounded();
        let (tx, updates) = crossbeam_channel::unbounded();
        let path = dir.path().to_path_buf();
        let worker = std::thread::spawn(move || reader(path, ctx, rx, tx));
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Model(_)
        ));
        wakes.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(updates.recv_timeout(Duration::from_millis(1100)).is_err());
        assert!(wakes.try_recv().is_err());
        commands.send(None).unwrap();
        worker.join().unwrap();
    }
}

#[cfg(test)]
mod final_tests {
    use super::*;

    #[test]
    fn decoder_panic_is_a_per_picture_error_and_does_not_stop_the_reader() {
        std::thread::spawn(|| {
            let failed = decode_guard(|| panic!("synthetic decoder failure"));
            assert_eq!(failed.unwrap_err(), "Could not read this picture.");
            let valid = decode_guard(|| Ok(egui::ColorImage::filled([1, 1], egui::Color32::WHITE)));
            assert_eq!(valid.unwrap().size, [1, 1]);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn stopped_reader_reports_termination_and_a_replacement_can_save() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let (tx, updates) = crossbeam_channel::unbounded();
        let commands = start_reader(dir.path().into(), ctx.clone(), tx.clone());
        commands.send(None).unwrap();
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Stopped
        ));
        let commands = start_reader(dir.path().into(), ctx, tx);
        commands
            .send(Some(Command::Send {
                dwarf: "term:a".into(),
                key: "new:term:a".into(),
                parent: None,
                draft: crate::ui::messages::Draft {
                    text: "After restart".into(),
                    pictures: vec![],
                },
            }))
            .unwrap();
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Saved(_, Ok(_))
        ));
        assert_eq!(
            Store::new(dir.path()).read().unwrap().messages[0].text,
            "After restart"
        );
        commands.send(None).unwrap();
    }

    #[test]
    fn reader_panic_wakes_the_ui_with_a_stopped_update() {
        // read_model uses History, but a synthetic panic in the repaint callback is
        // also inside the supervised reader, after its first successful snapshot.
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
        ctx.set_request_repaint_callback(move |_| {
            if once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                panic!("reader fixture");
            }
        });
        let (tx, updates) = crossbeam_channel::unbounded();
        let _commands = start_reader(dir.path().into(), ctx, tx);
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Model(_)
        ));
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Stopped
        ));
    }

    #[test]
    fn picker_survives_reader_replacement_and_does_not_block_a_send() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("receipt.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .save(&image)
            .unwrap();
        let ctx = egui::Context::default();
        let (tx, updates) = crossbeam_channel::unbounded();
        let (choose, chosen) = crossbeam_channel::bounded(1);
        start_picker(
            dir.path().into(),
            ctx.clone(),
            tx.clone(),
            "draft".into(),
            move || chosen.recv().unwrap(),
        );
        let reader = start_reader(dir.path().into(), ctx.clone(), tx.clone());
        reader.send(None).unwrap();
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Stopped
        ));
        let reader = start_reader(dir.path().into(), ctx, tx);
        reader
            .send(Some(Command::Send {
                dwarf: "term:a".into(),
                key: "draft".into(),
                parent: None,
                draft: crate::ui::messages::Draft {
                    text: "While picking".into(),
                    pictures: vec![],
                },
            }))
            .unwrap();
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Saved(_, Ok(_))
        ));
        assert!(matches!(
            updates.recv_timeout(Duration::from_secs(5)).unwrap(),
            Update::Model(_)
        ));
        choose.send(Ok(Some(image))).unwrap();
        match updates.recv_timeout(Duration::from_secs(5)).unwrap() {
            Update::Picked(key, Ok(Some(path))) => {
                assert_eq!(key, "draft");
                assert!(path.exists());
            }
            _ => panic!("picker result lost after reader restart"),
        }
        reader.send(None).unwrap();
        assert!(
            Store::new(dir.path()).read().unwrap().messages[0]
                .attachments
                .is_empty()
        );
    }

    #[test]
    fn explicit_open_resolves_the_raised_dwarfs_live_pane() {
        use crate::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
        let mut history = crate::messages::Snapshot::default();
        history.messages.push(crate::messages::Message {
            id: "M-1".into(),
            from: "term:old".into(),
            to: crate::messages::KARL.into(),
            kind: "question".into(),
            text: "Resume?".into(),
            ..Default::default()
        });
        history.links.push(
            serde_json::from_value(
                serde_json::json!({"old":"term:old","new":"term:new","at_ms":20}),
            )
            .unwrap(),
        );
        let model = Model::from_snapshot(history);
        let mut live = ClanSnapshot::default();
        live.nodes.push(Node {
            status_summary: None,
            mission: None,
            id: NodeId::terminal("new"),
            kind: NodeKind::Terminal,
            label: "Tova".into(),
            terminal_handle: Some("new".into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            state: NodeState::Idle,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        });
        assert_eq!(
            raised_target(&model, None, &Default::default(), "term:old"),
            None
        );
        assert_eq!(
            raised_target(&model, Some(&live), &Default::default(), "term:old"),
            Some(NodeId::terminal("new"))
        );
    }
}
