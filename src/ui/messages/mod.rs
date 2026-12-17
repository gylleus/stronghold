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
    Chat {
        dwarf: String,
        text: String,
    },
    Run {
        dwarf: String,
        command: String,
    },
    Grave {
        dwarf: String,
        ask: bool,
    },
}

pub struct Panel {
    pub model: Arc<Model>,
    pub ready: bool,
    pub error: Option<String>,
    pub active: bool,
    selected: String,
    pub thread: Option<String>,
    seen: HashMap<String, usize>,
    pub drafts: HashMap<String, Draft>,
    pub pending: HashMap<String, Draft>,
    pub approving: HashSet<String>,
    pub shortcuts_blocked: bool,
    pub delivery_override_allowed: bool,
    pub outbox: Vec<Command>,
    pub paste_target: Option<(egui::Id, String)>,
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
            thread: None,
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
            paste_target: None,
        }
    }
}

impl Panel {
    pub fn draft_key(&self, dwarf: &str) -> String {
        self.thread
            .as_deref()
            .and_then(|id| self.model.thread(id))
            .map_or_else(|| format!("new:{dwarf}"), |t| t.id.clone())
    }
    pub fn input_id(&self, dwarf: &str) -> egui::Id {
        input_id(&self.draft_key(dwarf))
    }
    pub fn select(&mut self, dwarf: &str) {
        if self.selected != dwarf {
            self.selected = dwarf.into();
            self.active = true;
            self.thread = None;
            self.statuses_open = false;
            self.finished_open = false;
        }
    }
    pub fn open(&mut self, dwarf: &str, message: &str) {
        self.select(dwarf);
        self.active = true;
        self.thread = Some(message.into());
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
        for (old, count) in self.seen.clone() {
            self.seen
                .entry(model.latest(&old).to_owned())
                .and_modify(|seen| *seen = (*seen).max(count))
                .or_insert(count);
        }
        self.model = model;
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
    pub fn saved(&mut self, key: &str, result: Result<(), String>) {
        if let Some(sent) = self.pending.remove(key) {
            match result {
                Ok(()) => {
                    if self.drafts.get(key) == Some(&sent) {
                        self.drafts.remove(key);
                    }
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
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
        if self.pending.contains_key(key)
            || (draft.text.trim().is_empty() && draft.pictures.is_empty())
        {
            return;
        }
        self.pending.insert(key.into(), draft.clone());
        self.outbox.push(Command::Send {
            dwarf: dwarf.into(),
            key: key.into(),
            parent,
            draft,
        });
    }
    pub fn show(&mut self, ui: &mut egui::Ui, dwarf: &str, name: &str, dead: bool, now: i64) {
        self.mark_seen(dwarf);
        view::show(ui, self, dwarf, name, dead, now);
    }
}

pub fn input_id(key: &str) -> egui::Id {
    egui::Id::new(("message-draft", key))
}
