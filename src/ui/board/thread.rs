//! A card's thread and comment box, in the opened card under the brief. Your comments sit on the
//! right; the owner's answers, its reports and other dwarves' notes on the left. The app turns
//! the message store's card thread into [`CardMessage`]s and saves what [`composer`] sends.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Id, Key, Layout, Margin, Modifiers, Stroke, Ui, vec2};

use super::owner::{self, Roster};
use crate::board::{Card, Owner};
use crate::ui::tokens::{self, Tone, Weight, height, radius, space, ty};
use crate::ui::{icons, kit};

/// The most a picture or file may weigh, as the message store takes it.
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
const FACE: f32 = 20.0;
/// One line of the comment box.
const LINE: f32 = 16.0;

/// One message on a card, as the card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardMessage {
    pub id: String,
    pub at_ms: i64,
    pub author: Author,
    pub text: String,
    pub pictures: Vec<PathBuf>,
    pub report: Option<Report>,
    /// The message it answers: its id and first line, quoted unless it's the one just above.
    pub answers: Option<(String, String)>,
    /// Your own comment: where its delivery stands, e.g. "Read 16:12".
    pub receipt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Author {
    You,
    King,
    Dwarf(Owner),
}

/// A report's kind, shown over its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    Question,
    Blocked,
    NeedsYou,
    Done,
}

impl Report {
    fn label(self) -> (&'static str, Tone, char) {
        match self {
            Self::Question => ("Question", Tone::Attention, icons::QUESTION),
            Self::Blocked => ("Blocked", Tone::Danger, icons::WARNING_CIRCLE),
            Self::NeedsYou => ("Needs you", Tone::Attention, icons::KEY),
            Self::Done => ("Done", Tone::Success, icons::CHECK_CIRCLE),
        }
    }
}

/// A comment being written: its text and the files to send with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    pub pictures: Vec<PathBuf>,
    /// Why the last drop or send didn't work.
    pub error: Option<String>,
}

impl Draft {
    fn sendable(&self) -> bool {
        !self.text.trim().is_empty() || !self.pictures.is_empty()
    }

    /// Adds dropped files, refusing any over [`MAX_FILE_BYTES`] or that can't be read.
    pub fn add_files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            match std::fs::metadata(&path) {
                Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE_BYTES => {
                    if !self.pictures.contains(&path) {
                        self.pictures.push(path);
                    }
                    self.error = None;
                }
                Ok(meta) if meta.is_file() => {
                    self.error = Some(format!("{} is over 20 MB", file_name(&path)));
                }
                _ => self.error = Some(format!("{} isn't a file", file_name(&path))),
            }
        }
    }
}

/// What the comment box says before you type: who gets the comment, and when.
pub fn placeholder(card: &Card) -> String {
    match (card.lane.as_str(), &card.owner) {
        ("backlog" | "todo", _) => "Comment. It's saved for whoever starts the card".to_owned(),
        ("done", _) => "Note. The card is done, so it isn't sent".to_owned(),
        (_, Some(owner)) => {
            let first = owner.name.split_whitespace().next().unwrap_or(&owner.name);
            format!("Comment to {first}. Drop pictures here")
        }
        (_, None) => "Comment. It waits until the card has an owner".to_owned(),
    }
}

/// The thread, oldest first. Returns a picture that was clicked.
pub fn messages(ui: &mut Ui, roster: &Roster<'_>, thread: &[CardMessage]) -> Option<PathBuf> {
    let mut opened = None;
    ui.spacing_mut().item_spacing.y = space::LG;
    let mut above: Option<&str> = None;
    for message in thread {
        let quote = message
            .answers
            .as_ref()
            .filter(|(id, _)| Some(id.as_str()) != above)
            .map(|(_, line)| line.as_str());
        opened = opened.or(match message.author {
            Author::You => mine(ui, message, quote),
            _ => theirs(ui, roster, message, quote),
        });
        above = Some(&message.id);
    }
    opened
}

/// Your comment, in the Messages tab's own block for Karl: the text, its pictures, and where its
/// delivery stands.
fn mine(ui: &mut Ui, message: &CardMessage, quote: Option<&str>) -> Option<PathBuf> {
    let t = tokens::of(ui);
    crate::ui::messages::karl_bubble(ui, &when(message.at_ms), |ui| {
        ui.spacing_mut().item_spacing.y = space::SM;
        let opened = body(ui, message, quote);
        if let Some(receipt) = &message.receipt {
            kit::text(ui, receipt, ty::SMALL, t.p.text_tertiary);
        }
        opened
    })
    .inner
}

/// A dwarf's or the King's message, as the Messages tab shows a dwarf's: who and when over the
/// text, with no bubble. A report says what kind it is.
fn theirs(
    ui: &mut Ui,
    roster: &Roster<'_>,
    message: &CardMessage,
    quote: Option<&str>,
) -> Option<PathBuf> {
    let t = tokens::of(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = space::SM;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            let (rect, _) = ui.allocate_exact_size(vec2(FACE, FACE), egui::Sense::hover());
            let name = match &message.author {
                Author::Dwarf(dwarf) => {
                    owner::paint_face(ui, rect, roster, dwarf);
                    dwarf.name.as_str()
                }
                _ => {
                    ui.put(rect, crate::ui::art::king_avatar(ui.ctx(), FACE));
                    "The King"
                }
            };
            let line = format!("{name} {}", when(message.at_ms));
            kit::text_line(ui, &line, ty::SMALL, t.p.text_tertiary);
            if let Some(report) = message.report {
                let (label, tone, glyph) = report.label();
                kit::icon_text(ui, glyph, 13.0, t.tone(tone));
                let font = ty::SMALL.weight(Weight::Semibold);
                kit::text_line(ui, label, font, t.tone_text(tone));
            }
        });
        body(ui, message, quote)
    })
    .inner
}

/// A message's quote, text and pictures. Returns a picture that was clicked.
fn body(ui: &mut Ui, message: &CardMessage, quote: Option<&str>) -> Option<PathBuf> {
    let t = tokens::of(ui);
    let mut opened = None;
    if let Some(quote) = quote {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            kit::icon_text(ui, icons::ARROW_RIGHT, 11.0, t.p.text_tertiary);
            kit::text_line(ui, quote, ty::SMALL, t.p.text_tertiary);
        });
    }
    if !message.text.is_empty() {
        kit::text(ui, &message.text, ty::BODY, t.p.text);
    }
    if !message.pictures.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
            for (i, picture) in message.pictures.iter().enumerate() {
                if file_chip(ui, picture, i, false).0.clicked() {
                    opened = Some(picture.clone());
                }
            }
        });
    }
    opened
}

/// What [`composer`] asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Compose {
    Send,
    Open(PathBuf),
}

/// The comment box: a field that grows as you type, the files to send, and send. ⌘↩ sends.
/// Files dropped on the window while the card is open land here.
pub fn composer(ui: &mut Ui, id: Id, draft: &mut Draft, placeholder: &str) -> Option<Compose> {
    let t = tokens::of(ui);
    let mut out = None;
    let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
    let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    });
    draft.add_files(dropped);
    let border = if hovering {
        Stroke::new(1.5, t.p.accent)
    } else {
        Stroke::new(1.0, t.p.border)
    };
    egui::Frame::new()
        .fill(t.p.raised)
        .stroke(border)
        .corner_radius(radius::LG)
        .inner_margin(Margin::symmetric(space::MD as i8, space::SM as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            if !draft.pictures.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
                    let mut removed = None;
                    for (i, picture) in draft.pictures.iter().enumerate() {
                        let (chip, remove) = file_chip(ui, picture, i, true);
                        if remove {
                            removed = Some(i);
                        } else if chip.clicked() {
                            out = Some(Compose::Open(picture.clone()));
                        }
                    }
                    if let Some(i) = removed {
                        draft.pictures.remove(i);
                    }
                });
            }
            // Room to grow: in a row only as tall as a button, egui's scroll area under the
            // field would hold it at 64 px.
            let row = Layout::left_to_right(Align::Min);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 240.0), row, |ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                let field_width = ui.available_width() - height::MD - space::SM;
                let field = ui
                    .vertical(|ui| {
                        // A line's text sits level with the send button's middle.
                        ui.add_space((height::MD - LINE) / 2.0);
                        let hint = if hovering {
                            "Drop to attach"
                        } else {
                            placeholder
                        };
                        kit::text_area(&mut draft.text, hint, 1..=8)
                            .id(id)
                            .width(field_width)
                            .bare()
                            .show(ui)
                    })
                    .inner;
                let sendable = draft.sendable();
                let send = kit::button(kit::Kind::Primary, "")
                    .icon(icons::ARROW_UP)
                    .force(if sendable {
                        kit::Force::None
                    } else {
                        kit::Force::Disabled
                    });
                let clicked = ui
                    .add_enabled(sendable, send)
                    .on_hover_text("Send (⌘↩)")
                    .clicked();
                let keyed = field.has_focus()
                    && sendable
                    && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
                if clicked || keyed {
                    out = Some(Compose::Send);
                }
            });
        });
    if let Some(error) = &draft.error {
        kit::text_line(ui, error, ty::SMALL, t.tone_text(Tone::Danger));
    }
    out
}

/// A file as a chip with its name, which opens it; with `removable`, an × after it that takes it
/// out. Returns the chip and whether the × was clicked.
fn file_chip(ui: &mut Ui, path: &Path, index: usize, removable: bool) -> (egui::Response, bool) {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::XXS;
        let frame = egui::Frame::new()
            .fill(t.p.hover)
            .corner_radius(radius::SM)
            .inner_margin(Margin::symmetric(space::SM as i8, space::XXS as i8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XS;
                    kit::icon_text(ui, icons::IMAGE, 14.0, t.p.text_tertiary);
                    let name = shown_name(path, index);
                    kit::text_line(ui, &name, ty::SMALL, t.p.text_secondary);
                });
            })
            .response;
        let chip = ui
            .interact(
                frame.rect,
                Id::new(("board-file", path)),
                egui::Sense::click(),
            )
            .on_hover_text("Open")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let remove = removable
            && kit::icon_button(icons::X)
                .small()
                .show(ui)
                .on_hover_text("Remove")
                .clicked();
        (chip, remove)
    })
    .inner
}

/// A file's name as shown: the store names its copies by checksum, so those read "Picture 2".
fn shown_name(path: &Path, index: usize) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit()) {
        let image = matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "tiff" | "bmp")
        );
        let kind = if image { "Picture" } else { "File" };
        return format!("{kind} {}", index + 1);
    }
    file_name(path)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// A message's age, as the Messages tab says it: "just now", "4m", "2h", "3d".
fn when(at_ms: i64) -> String {
    let age = jiff::Timestamp::now().as_millisecond() - at_ms;
    if age < 60_000 {
        "just now".to_owned()
    } else {
        crate::ui::clan_view::format_age(age)
    }
}
