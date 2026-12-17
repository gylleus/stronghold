//! Messages UI. All data and decoded images arrive from the app's reader thread.
mod bubble;
pub use bubble::karl_bubble;
mod choices;
pub mod model;
#[cfg(test)]
mod tests;
mod view;

use eframe::egui;
pub use model::Model;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub pictures: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub enum Command {
    Send {
        dwarf: String,
        key: String,
        parent: Option<String>,
        draft: Draft,
    },
    Attach {
        key: String,
        path: PathBuf,
    },
    Paste {
        key: String,
    },
    Pick {
        key: String,
    },
    Load(PathBuf),
    SendAnyway(String),
    Chat,
    OpenLink {
        dwarf: String,
        url: String,
    },
    Run {
        dwarf: String,
        command: String,
    },
    Grave {
        dwarf: String,
        ask: bool,
    },
    OpenRaised(String),
}

const READER_STOPPED: &str =
    "Messages stopped. Trying again shortly. Check the thread before sending again.";

pub struct Panel {
    pub model: Arc<Model>,
    pub ready: bool,
    pub error: Option<String>,
    pub active: bool,
    selected: String,
    threads: HashMap<String, String>,
    draft_owners: HashMap<String, String>,
    draft_targets: HashMap<String, Option<String>>,
    pending_targets: HashMap<String, Option<String>>,
    follow_saved: HashMap<String, String>,
    returned: HashSet<String>,
    saved_replies: HashMap<String, String>,
    preserve_drafts: HashSet<String>,
    attaching: HashMap<String, usize>,
    focus_was_text: HashMap<egui::ViewportId, bool>,
    frame_blocks_shortcuts: bool,
    seen: HashMap<String, usize>,
    pub drafts: HashMap<String, Draft>,
    pub pending: HashMap<String, Draft>,
    pub approving: HashSet<String>,
    pub shortcuts_blocked: bool,
    pub delivery_override_allowed: bool,
    pub outbox: Vec<Command>,
    pub paste_targets: HashMap<egui::ViewportId, (egui::Id, String)>,
    shown_images: HashSet<PathBuf>,
    view_images: HashMap<(egui::ViewportId, egui::Id), (u64, HashSet<PathBuf>)>,
    pub statuses_open: bool,
    pub finished_open: bool,
    pub images: HashMap<PathBuf, egui::TextureHandle>,
    requested_images: HashSet<PathBuf>,
    image_errors: HashMap<PathBuf, String>,
    enlarged: Option<PathBuf>,
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessagesPanel").finish_non_exhaustive()
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            model: Arc::default(),
            ready: false,
            error: None,
            active: true,
            selected: String::new(),
            threads: HashMap::new(),
            draft_owners: HashMap::new(),
            draft_targets: HashMap::new(),
            pending_targets: HashMap::new(),
            follow_saved: HashMap::new(),
            returned: HashSet::new(),
            saved_replies: HashMap::new(),
            preserve_drafts: HashSet::new(),
            attaching: HashMap::new(),
            focus_was_text: HashMap::new(),
            frame_blocks_shortcuts: false,
            seen: HashMap::new(),
            drafts: HashMap::new(),
            pending: HashMap::new(),
            approving: HashSet::new(),
            shortcuts_blocked: false,
            delivery_override_allowed: true,
            outbox: Vec::new(),
            statuses_open: false,
            finished_open: false,
            images: HashMap::new(),
            requested_images: HashSet::new(),
            image_errors: HashMap::new(),
            enlarged: None,
            paste_targets: HashMap::new(),
            shown_images: HashSet::new(),
            view_images: HashMap::new(),
        }
    }
}

impl Panel {
    /// Selection belongs to the displayed dwarf, never whichever pane drew last.
    pub fn thread_id(&self, dwarf: &str) -> Option<&str> {
        self.threads
            .get(self.model.latest(dwarf))
            .map(String::as_str)
            .filter(|id| {
                self.model
                    .thread(id)
                    .is_some_and(|t| t.dwarf == self.model.latest(dwarf))
            })
    }
    pub fn draft_key(&self, dwarf: &str) -> String {
        self.thread_id(dwarf).map(str::to_owned).unwrap_or_else(|| {
            let dwarf = self.model.latest(dwarf);
            self.draft_owners
                .get(dwarf)
                .cloned()
                .unwrap_or_else(|| format!("new:{dwarf}"))
        })
    }
    /// Once writing starts, incoming messages cannot change what the draft answers.
    pub fn reply_target(&self, dwarf: &str) -> Option<String> {
        self.target_for_key(self.thread_id(dwarf)?)
    }
    fn target_for_key(&self, opened: &str) -> Option<String> {
        if self.has_draft(opened) || self.attaching.get(opened).copied().unwrap_or(0) > 0 {
            return self.draft_targets.get(opened).cloned().unwrap_or_else(|| {
                // Older drafts carry their original message in the storage key.
                self.model
                    .thread(opened)?
                    .messages
                    .iter()
                    .find(|m| m.id == opened && m.from != crate::messages::KARL)
                    .map(|m| m.id.clone())
            });
        }
        if let Some(target) = self.pending_targets.get(opened) {
            return target.clone();
        }
        self.fresh_target(opened)
    }
    fn fresh_target(&self, opened: &str) -> Option<String> {
        if self.model.is_open(opened) {
            return Some(opened.into());
        }
        self.model
            .thread(opened)?
            .messages
            .iter()
            .rev()
            .find(|m| m.from != crate::messages::KARL)
            .map(|m| m.id.clone())
    }
    fn has_draft(&self, key: &str) -> bool {
        self.drafts
            .get(key)
            .is_some_and(|d| !d.text.is_empty() || !d.pictures.is_empty())
    }
    fn remember_target(&mut self, key: &str, target: Option<String>) {
        if self.has_draft(key) || self.attaching.get(key).copied().unwrap_or(0) > 0 {
            self.follow_saved.remove(key);
            self.draft_targets.entry(key.into()).or_insert(target);
        } else {
            self.draft_targets.remove(key);
        }
    }
    pub fn set_returned(&mut self, dwarf: &str, returned: bool) {
        if returned {
            self.returned.insert(dwarf.into());
        } else {
            self.returned.remove(dwarf);
        }
    }
    /// A row reopens the unfinished draft; explicit question navigation uses open().
    pub fn open_thread(&mut self, dwarf: &str, root: &str) {
        let Some(thread) = self.model.thread(root) else {
            return;
        };
        let target = thread
            .messages
            .iter()
            .rev()
            .find(|m| {
                self.drafts
                    .get(&m.id)
                    .is_some_and(|d| !d.text.is_empty() || !d.pictures.is_empty())
            })
            .map(|m| m.id.clone())
            .or_else(|| thread.waiting.clone())
            .unwrap_or_else(|| thread.id.clone());
        self.open(dwarf, &target);
    }
    pub fn input_id(&self, dwarf: &str) -> egui::Id {
        input_id(&self.draft_key(dwarf))
    }
    pub fn select(&mut self, dwarf: &str) {
        // Tab choice is global across dwarves; explicit navigation uses open().
        if self.model.latest(&self.selected) != self.model.latest(dwarf) {
            self.follow_saved.clear();
        }
        self.selected = dwarf.into();
    }
    pub fn set_active(&mut self, active: bool) {
        if !active {
            self.follow_saved.clear();
        }
        self.active = active;
    }
    pub fn back(&mut self, dwarf: &str) {
        self.follow_saved.clear();
        self.threads.remove(self.model.latest(dwarf));
    }
    pub fn open(&mut self, dwarf: &str, message: &str) {
        if self
            .model
            .thread(message)
            .is_some_and(|t| t.dwarf == self.model.latest(dwarf))
        {
            self.follow_saved.clear();
            self.threads
                .insert(self.model.latest(dwarf).into(), message.into());
            self.active = true;
        }
    }
    pub fn update(&mut self, model: Arc<Model>) {
        if !self.ready {
            self.seen = model
                .dwarves
                .iter()
                .map(|(id, d)| (id.clone(), d.incoming))
                .collect();
        }
        // A resurrected terminal carries its read position with the history.
        for (old, count) in std::mem::take(&mut self.seen) {
            self.seen
                .entry(model.latest(&old).to_owned())
                .and_modify(|seen| *seen = (*seen).max(count))
                .or_insert(count);
        }
        // Preserve the actual keys (and thus widget focus) across a raise.
        let mut owners = std::mem::take(&mut self.draft_owners);
        let registered: HashSet<_> = owners.values().cloned().collect();
        for key in self
            .drafts
            .keys()
            .chain(self.pending.keys())
            .chain(self.attaching.keys())
        {
            if !registered.contains(key)
                && let Some(old) = key.strip_prefix("new:")
            {
                owners.entry(old.to_owned()).or_insert_with(|| key.clone());
            }
        }
        for (old, key) in owners {
            let latest = model.latest(&old).to_owned();
            let occupied = |key: &str| {
                self.drafts
                    .get(key)
                    .is_some_and(|d| !d.text.is_empty() || !d.pictures.is_empty())
                    || self.busy(key)
            };
            let replace = self
                .draft_owners
                .get(&latest)
                .is_none_or(|current| !occupied(current) && occupied(&key));
            if replace {
                self.draft_owners.insert(latest, key);
            }
        }
        for (old, message) in std::mem::take(&mut self.threads) {
            self.threads
                .entry(model.latest(&old).into())
                .or_insert(message);
        }
        self.model = model;
        self.finish_saved();
        self.ready = true;
    }
    pub fn unread(&self, dwarf: &str) -> bool {
        self.model
            .dwarf(dwarf)
            .is_some_and(|d| d.incoming > *self.seen.get(self.model.latest(dwarf)).unwrap_or(&0))
    }
    pub fn mark_seen(&mut self, dwarf: &str) {
        if let Some(d) = self.model.dwarf(dwarf) {
            self.seen
                .insert(self.model.latest(dwarf).into(), d.incoming);
        }
    }
    pub fn saved(&mut self, key: &str, result: Result<String, String>) {
        match result {
            Ok(id) => {
                self.saved_replies.insert(key.into(), id);
                self.error = None;
                self.finish_saved();
            }
            Err(error) => {
                self.restore_pending(key);
                self.error = Some(error);
            }
        }
    }
    fn finish_saved(&mut self) {
        let complete: Vec<_> = self
            .saved_replies
            .iter()
            .filter(|(_, id)| self.model.roots.contains_key(*id))
            .map(|(key, _)| key.clone())
            .collect();
        for key in complete {
            let id = self.saved_replies.remove(&key).unwrap();
            self.preserve_drafts.remove(&key);
            self.pending.remove(&key);
            self.pending_targets.remove(&key);
            if let Some(dwarf) = self.follow_saved.remove(&key)
                && self.active
                && self.model.latest(&self.selected) == self.model.latest(&dwarf)
                && self.draft_key(&dwarf) == key
                && !self.has_draft(&key)
                && !self.busy(&key)
            {
                self.open(&dwarf, &id);
            }
        }
    }
    fn restore_pending(&mut self, key: &str) {
        self.follow_saved.remove(key);
        let target = self.pending_targets.remove(key);
        let preserve = self.preserve_drafts.remove(key);
        if let Some(sent) = self.pending.remove(key)
            && !preserve
        {
            let next = self.drafts.entry(key.into()).or_default();
            if !sent.text.is_empty() {
                next.text = if next.text.is_empty() {
                    sent.text
                } else {
                    format!("{}\n{}", sent.text, next.text)
                };
            }
            for path in sent.pictures {
                if !next.pictures.contains(&path) {
                    next.pictures.push(path);
                }
            }
            if let Some(target) = target {
                self.draft_targets.insert(key.into(), target);
            }
        }
    }
    /// No automatic resend: a stopped worker may have persisted the command already.
    pub fn reader_stopped(&mut self, report: bool) {
        let queued: HashSet<_> = self
            .outbox
            .iter()
            .filter_map(|command| match command {
                Command::Send { key, .. } => Some(key.clone()),
                _ => None,
            })
            .collect();
        for key in self.pending.keys().cloned().collect::<Vec<_>>() {
            if queued.contains(&key) {
                continue;
            }
            if self.saved_replies.remove(&key).is_some() {
                self.follow_saved.remove(&key);
                self.pending.remove(&key);
                self.pending_targets.remove(&key);
                self.preserve_drafts.remove(&key);
            } else {
                self.restore_pending(&key);
            }
        }
        self.attaching.clear();
        self.approving.clear();
        for command in &self.outbox {
            match command {
                Command::Attach { key, .. } | Command::Paste { key } => {
                    *self.attaching.entry(key.clone()).or_default() += 1
                }
                Command::SendAnyway(id) => {
                    self.approving.insert(id.clone());
                }
                _ => {}
            }
        }
        self.requested_images.clear();
        if report {
            self.error = Some(READER_STOPPED.into());
        }
    }
    pub fn reader_ready(&mut self) {
        if self.error.as_deref() == Some(READER_STOPPED) {
            self.error = None;
        }
    }
    pub fn busy(&self, key: &str) -> bool {
        self.pending.contains_key(key) || self.attaching.get(key).copied().unwrap_or(0) > 0
    }
    pub fn attach(&mut self, command: Command) {
        let key = match &command {
            Command::Attach { key, .. } | Command::Paste { key } | Command::Pick { key } => key,
            _ => return,
        };
        self.follow_saved.remove(key);
        // A picker can stay open indefinitely. Its result belongs to the next draft
        // if Karl sends while it is open; paste/drop decoding still locks Send.
        if !matches!(command, Command::Pick { .. }) {
            let target = self.target_for_key(key);
            self.draft_targets.entry(key.clone()).or_insert(target);
            *self.attaching.entry(key.clone()).or_default() += 1;
        }
        self.outbox.push(command);
    }
    pub fn attached(&mut self, key: &str, result: Result<Option<PathBuf>, String>) {
        if let Some(count) = self.attaching.get_mut(key) {
            *count = count.saturating_sub(1);
        }
        self.picked(key, result);
        if !self.has_draft(key) && self.attaching.get(key).copied().unwrap_or(0) == 0 {
            self.draft_targets.remove(key);
        }
    }
    pub fn picked(&mut self, key: &str, result: Result<Option<PathBuf>, String>) {
        match result {
            Ok(Some(path)) => {
                let target = self
                    .draft_targets
                    .get(key)
                    .cloned()
                    .or_else(|| self.pending_targets.get(key).cloned())
                    .unwrap_or_else(|| self.target_for_key(key));
                let draft = self.drafts.entry(key.into()).or_default();
                if !draft.pictures.contains(&path) {
                    draft.pictures.push(path);
                }
                self.remember_target(key, target);
            }
            Ok(None) => {}
            Err(e) => self.error = Some(e),
        }
    }
    pub fn paste(&mut self, ctx: &egui::Context) {
        if !self.active {
            return;
        }
        let key = self.paste_targets.iter().find_map(|(viewport, (id, key))| {
            let focused_window = ctx.input(|i| {
                i.raw
                    .viewports
                    .get(viewport)
                    .is_some_and(|v| v.focused == Some(true))
            });
            let focused_field = *viewport != ctx.viewport_id() || ctx.memory(|m| m.has_focus(*id));
            (focused_window && focused_field).then(|| key.clone())
        });
        if let Some(key) = key {
            self.attach(Command::Paste { key });
        }
    }
    pub fn accept_drop(&mut self, ui: &mut egui::Ui, dwarf: &str, dead: bool) {
        if dead
            || ui
                .ctx()
                .pointer_hover_pos()
                .is_some_and(|p| !ui.max_rect().contains(p))
        {
            return;
        }
        let key = self.draft_key(dwarf);
        for file in ui.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)) {
            self.attach(Command::Attach {
                key: key.clone(),
                path: file.path().to_path_buf(),
            });
        }
    }
    pub fn image_ready(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        image: Result<egui::ColorImage, String>,
    ) {
        match image {
            Ok(image) => {
                self.images.insert(
                    path.clone(),
                    ctx.load_texture(path.to_string_lossy(), image, egui::TextureOptions::LINEAR),
                );
            }
            Err(error) => {
                self.image_errors.insert(path, error);
            }
        }
    }
    pub fn submit(&mut self, dwarf: &str, key: &str, parent: Option<String>) {
        let draft = self.drafts.entry(key.into()).or_default().clone();
        let parent = self.draft_targets.get(key).cloned().unwrap_or(parent);
        self.send(dwarf, key, parent, draft, false);
    }
    fn answer(&mut self, dwarf: &str, parent: &str, text: &str) {
        self.send(
            dwarf,
            parent,
            Some(parent.into()),
            Draft {
                text: text.into(),
                ..Default::default()
            },
            true,
        );
    }
    fn send(
        &mut self,
        dwarf: &str,
        key: &str,
        parent: Option<String>,
        draft: Draft,
        preserve: bool,
    ) {
        if self.busy(key) || (draft.text.trim().is_empty() && draft.pictures.is_empty()) {
            return;
        }
        if parent.as_deref().is_some_and(|id| {
            self.model
                .thread(id)
                .is_none_or(|t| t.dwarf != self.model.latest(dwarf))
        }) {
            self.error = Some("This question belongs to another dwarf. Open it again.".into());
            return;
        }
        self.pending.insert(key.into(), draft.clone());
        if preserve {
            self.preserve_drafts.insert(key.into());
        } else {
            self.pending_targets.insert(key.into(), parent.clone());
            self.draft_targets.remove(key);
            self.drafts.insert(key.into(), Draft::default());
            // Follow only this send's view, and only after its durable model arrives.
            // Explicit navigation or starting another draft cancels the follow.
            if parent.is_none()
                && self.active
                && self.model.latest(&self.selected) == self.model.latest(dwarf)
                && self.draft_key(dwarf) == key
            {
                self.follow_saved.insert(key.into(), dwarf.into());
            }
        }
        self.outbox.push(Command::Send {
            dwarf: self.model.latest(dwarf).into(),
            key: key.into(),
            parent,
            draft,
        });
    }
    pub fn prune_images(&mut self, ctx: &egui::Context) {
        let viewport = ctx.viewport_id();
        let frame = ctx.cumulative_frame_nr();
        self.view_images.retain(|(v, _), (at, _)| {
            if *v == viewport {
                at.saturating_add(1) >= frame
            } else {
                ctx.input(|i| i.raw.viewports.contains_key(v))
            }
        });
        let visible: HashSet<_> = self
            .view_images
            .values()
            .flat_map(|(_, paths)| paths.iter().cloned())
            .collect();
        self.images.retain(|path, _| visible.contains(path));
        self.requested_images.retain(|path| visible.contains(path));
        // Store attachments are immutable. Remember failures even while hidden so
        // a decoder panic cannot be retried on every visit or reader restart.
    }
    pub fn show(&mut self, ui: &mut egui::Ui, dwarf: &str, name: &str, dead: bool, now: i64) {
        self.mark_seen(dwarf);
        let viewport = ui.ctx().viewport_id();
        let focused = ui.ctx().text_edit_focused();
        self.frame_blocks_shortcuts =
            focused || self.focus_was_text.get(&viewport).copied().unwrap_or(false);
        self.shown_images.clear();
        view::show(ui, self, dwarf, name, dead, now);
        let frame = ui.ctx().cumulative_frame_nr();
        self.view_images.insert(
            (viewport, ui.id()),
            (frame, std::mem::take(&mut self.shown_images)),
        );
        self.prune_images(ui.ctx());
        self.focus_was_text
            .insert(viewport, ui.ctx().text_edit_focused());
    }
}

pub fn input_id(key: &str) -> egui::Id {
    egui::Id::new(("message-draft", key))
}

#[cfg(test)]
mod review_regressions;

#[cfg(test)]
mod final_regressions;
