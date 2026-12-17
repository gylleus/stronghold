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
/// Widest a bubble grows, as a share of the thread's width.
const BUBBLE_SHARE: f32 = 0.78;
const FACE: f32 = 26.0;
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

/// Your comment: a bubble on the right, and where its delivery stands under it.
fn mine(ui: &mut Ui, message: &CardMessage, quote: Option<&str>) -> Option<PathBuf> {
    let t = tokens::of(ui);
    let max = ui.available_width() * BUBBLE_SHARE;
    ui.with_layout(Layout::top_down(Align::Max), |ui| {
        ui.spacing_mut().item_spacing.y = space::XS;
        let opened = bubble(ui, message, quote, max, t.p.active);
        let mut line = when(message.at_ms);
        if let Some(receipt) = &message.receipt {
            line = format!("{line} · {receipt}");
        }
        kit::text_line(ui, &line, ty::SMALL, t.p.text_tertiary);
        opened
    })
    .inner
}

/// A dwarf's or the King's message: face, name and time, then the bubble.
fn theirs(
    ui: &mut Ui,
    roster: &Roster<'_>,
    message: &CardMessage,
    quote: Option<&str>,
) -> Option<PathBuf> {
    let t = tokens::of(ui);
    let max = ui.available_width() * BUBBLE_SHARE;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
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
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::XS;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                let who = ty::SMALL.weight(Weight::Medium);
                kit::text_line(ui, name, who, t.p.text_secondary);
                kit::text_line(ui, &when(message.at_ms), ty::SMALL, t.p.text_tertiary);
            });
            let fill = match message.report {
                Some(report) => t.tone_bg(report.label().1),
                None => t.p.raised,
            };
            bubble(ui, message, quote, max, fill)
        })
        .inner
    })
    .inner
}

fn bubble(
    ui: &mut Ui,
    message: &CardMessage,
    quote: Option<&str>,
    max: f32,
    fill: egui::Color32,
) -> Option<PathBuf> {
    let t = tokens::of(ui);
    // As wide as the text needs, so a short answer is a short bubble.
    let mut width = kit::galley(ui, &message.text, ty::BODY, t.p.text).size().x;
    if let Some(quote) = quote {
        width = width.max(kit::galley(ui, quote, ty::SMALL, t.p.text).size().x + 16.0);
    }
    if !message.pictures.is_empty() {
        width = width.max(220.0);
    }
    let width = width.min(max - 28.0).max(40.0);
    let mut opened = None;
    egui::Frame::new()
        .fill(fill)
        .stroke(if fill == t.p.raised {
            t.hairline()
        } else {
            Stroke::NONE
        })
        .corner_radius(radius::XL)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::SM;
                if let Some(report) = message.report {
                    let (label, tone, glyph) = report.label();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        kit::icon_text(ui, glyph, 15.0, t.tone(tone));
                        let font = ty::SMALL.weight(Weight::Semibold);
                        kit::text_line(ui, label, font, t.tone_text(tone));
                    });
                }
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
                for picture in &message.pictures {
                    if file_chip(ui, picture, false).0.clicked() {
                        opened = Some(picture.clone());
                    }
                }
            });
        });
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
                        let (chip, remove) = file_chip(ui, picture, true);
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
fn file_chip(ui: &mut Ui, path: &Path, removable: bool) -> (egui::Response, bool) {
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
                    kit::text_line(ui, &file_name(path), ty::SMALL, t.p.text_secondary);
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

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// A message's time: the clock today, else the date too.
fn when(at_ms: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let Ok(at) = jiff::Timestamp::from_millisecond(at_ms) else {
        return String::new();
    };
    let at = at.to_zoned(zone.clone());
    let today = jiff::Timestamp::now().to_zoned(zone).date();
    if at.date() == today {
        at.strftime("%H:%M").to_string()
    } else {
        at.strftime("%b %d %H:%M").to_string()
    }
}
