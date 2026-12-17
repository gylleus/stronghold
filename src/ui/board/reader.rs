//! An opened card, for reading: direction B in `docs/board-design.md`. The title runs across the
//! top; the brief and the card's thread are on the left, with the comment box under them; the
//! assignee, the lane and the folded details sit in a side panel on the right, so the
//! conversation is in view as soon as the card opens. Below [`NARROW`] the side panel becomes one
//! row under the title. The pencil opens the edit form.

use eframe::egui::{self, Align, Id, Layout, Margin, Rect, Sense, Ui, pos2, vec2};

use super::owner::{self, Roster};
use super::thread::{self, CardMessage, Compose, Draft};
use crate::board::{Board, Card, CardId, Change, Event, Owner};
use crate::ui::automations::format_time;
use crate::ui::tokens::{self, Tone, height, radius, space, ty};
use crate::ui::{icons, kit};

/// The dialog's width when the window allows it.
const WIDTH: f32 = 920.0;
/// The side panel's width.
const RAIL: f32 = 276.0;
/// Narrower than this, the side panel is one row under the title.
pub(super) const NARROW: f32 = 760.0;
/// The header and margins around the dialog's scrolling body.
const CHROME: f32 = 120.0;
/// The width of a detail's name.
const KEY_WIDTH: f32 = 72.0;
/// Lines of the brief shown above a thread, until "Show more".
const BRIEF_LINES: usize = 4;

/// What the reader asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Read {
    Close,
    Edit,
    Move(String),
    /// A new owner, or nobody.
    Assign(Option<Owner>),
    /// Open the owner: its conversation, or its Graveyard entry.
    Open(Owner),
    /// Send the draft.
    Comment,
    /// Open a picture in the file viewer.
    OpenFile(std::path::PathBuf),
}

/// The card's conversation: its thread, and the comment being written.
pub(super) struct Talk<'a> {
    pub thread: &'a [CardMessage],
    pub draft: &'a mut Draft,
}

pub(super) struct Reader {
    pub card: CardId,
    /// More details is unfolded.
    details: bool,
    /// The whole brief shows over a thread.
    brief_open: bool,
    /// How tall the scrolling body may grow, this frame.
    max_height: f32,
}

impl Reader {
    pub fn new(card: CardId) -> Self {
        Self {
            card,
            details: false,
            brief_open: false,
            max_height: 0.0,
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        board: &Board,
        roster: &Roster<'_>,
        mut talk: Talk<'_>,
    ) -> Option<Read> {
        let Some(card) = board.card(self.card) else {
            return Some(Read::Close);
        };
        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width() - space::HUGE).max(280.0);
        self.max_height = (screen.height() - CHROME).max(240.0);
        let mut read = None;
        let modal = egui::Modal::new(Id::new("board-card-reader"))
            .frame(kit::window_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                read = header(ui, card);
                let body = if width >= NARROW {
                    self.wide(ui, card, board, roster, &mut talk)
                } else {
                    self.narrow(ui, card, board, roster, &mut talk)
                };
                read = read.take().or(body);
            });
        if read.is_none() && modal.should_close() {
            read = Some(Read::Close);
        }
        read
    }

    /// The conversation on the left; the side panel on the right, on the canvas colour.
    fn wide(
        &mut self,
        ui: &mut Ui,
        card: &Card,
        board: &Board,
        roster: &Roster<'_>,
        talk: &mut Talk<'_>,
    ) -> Option<Read> {
        let t = tokens::of(ui);
        let mut read = None;
        let top = ui.cursor().top();
        let full = ui.max_rect().x_range();
        let rail_bg = ui.painter().add(egui::Shape::Noop);
        let left_width = full.span() - RAIL;
        let max_height = self.max_height;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let left = Layout::top_down(Align::Min);
            ui.allocate_ui_with_layout(vec2(left_width, max_height), left, |ui| {
                ui.set_width(left_width);
                read = self.conversation(ui, card, roster, talk, |_| {});
            });
            column(ui, "board-card-side", RAIL, max_height, |ui| {
                read = read.take().or(self.side(ui, card, board, roster));
            });
        });
        let rail = Rect::from_min_max(
            pos2(full.min + left_width, top),
            pos2(full.max, ui.min_rect().bottom()),
        );
        let corner = egui::CornerRadius {
            se: kit::window_frame(ui.ctx()).corner_radius.se,
            ..Default::default()
        };
        ui.painter()
            .set(rail_bg, egui::Shape::rect_filled(rail, corner, t.p.canvas));
        ui.painter()
            .vline(rail.left() + 0.5, rail.y_range(), t.hairline());
        read
    }

    /// The assignee, the lane and More details.
    fn side(
        &mut self,
        ui: &mut Ui,
        card: &Card,
        board: &Board,
        roster: &Roster<'_>,
    ) -> Option<Read> {
        let mut read = None;
        ui.spacing_mut().item_spacing.y = space::SM;
        let mut change = None;
        ui.horizontal(|ui| {
            ui.set_min_height(height::SM);
            kit::caption(ui, "Assignee");
            if card.owner.is_some() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    change = Some(kit::button(kit::Kind::Ghost, "Change").small().show(ui));
                });
            }
        });
        let block = owner::block(ui, roster, card.owner.as_ref());
        if let Some(owner) = card.owner.as_ref().filter(|_| block.clicked()) {
            read = Some(Read::Open(owner.clone()));
        }
        let anchor = change.as_ref().unwrap_or(&block);
        let menu = Id::new(("board-card-assign", card.id));
        if let Some(pick) = owner::assign_menu(anchor, menu, roster, card.owner.as_ref()) {
            read = Some(Read::Assign(pick));
        }
        ui.add_space(space::LG);
        kit::caption(ui, "Lane");
        read = read.or(lane(ui, card, board, ui.available_width()));
        ui.add_space(space::LG);
        self.details_toggle(ui, card);
        if self.details {
            ui.add_space(space::XS);
            facts(ui, card, board);
        }
        read
    }

    /// The side panel as one row under the title, then the details when open, then the
    /// conversation.
    fn narrow(
        &mut self,
        ui: &mut Ui,
        card: &Card,
        board: &Board,
        roster: &Roster<'_>,
        talk: &mut Talk<'_>,
    ) -> Option<Read> {
        let mut read = None;
        let mut details = self.details;
        let top = |ui: &mut Ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
                let chip = owner::chip(ui, roster, card.owner.as_ref());
                if let Some(owner) = card.owner.as_ref().filter(|_| chip.clicked()) {
                    read = Some(Read::Open(owner.clone()));
                }
                let anchor = if card.owner.is_some() {
                    kit::icon_button(icons::CARET_DOWN)
                        .small()
                        .show(ui)
                        .on_hover_text("Change the owner")
                } else {
                    chip
                };
                let menu = Id::new(("board-card-assign-narrow", card.id));
                if let Some(pick) = owner::assign_menu(&anchor, menu, roster, card.owner.as_ref()) {
                    read = Some(Read::Assign(pick));
                }
                read = read.take().or(lane(ui, card, board, 170.0));
                let caret = if details {
                    icons::CARET_DOWN
                } else {
                    icons::CARET_RIGHT
                };
                if kit::button(kit::Kind::Ghost, "More details")
                    .icon(caret)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    details = !details;
                }
            });
            if details {
                ui.add_space(space::MD);
                facts(ui, card, board);
            }
            ui.add_space(space::LG);
        };
        let talked = self.conversation(ui, card, roster, talk, top);
        self.details = details;
        talked.or(read)
    }

    /// `top`, the brief and the thread, scrolling, with the comment box under them.
    fn conversation(
        &mut self,
        ui: &mut Ui,
        card: &Card,
        roster: &Roster<'_>,
        talk: &mut Talk<'_>,
        top: impl FnOnce(&mut Ui),
    ) -> Option<Read> {
        let mut read = None;
        let thread = talk.thread;
        let pictures = if talk.draft.pictures.is_empty() {
            0.0
        } else {
            32.0
        };
        let error = if talk.draft.error.is_some() {
            20.0
        } else {
            0.0
        };
        let room = 64.0 + pictures + error;
        egui::ScrollArea::vertical()
            .id_salt(("board-card-talk", card.id))
            .max_height(self.max_height - room)
            .auto_shrink([false, true])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                padded(ui, |ui| {
                    top(ui);
                    self.brief(ui, card, !thread.is_empty());
                    if !thread.is_empty() {
                        ui.add_space(space::XL);
                        if let Some(path) = thread::messages(ui, roster, thread) {
                            read = Some(Read::OpenFile(path));
                        }
                    }
                });
            });
        egui::Frame::new()
            .inner_margin(Margin {
                left: space::XL as i8,
                right: space::XL as i8,
                top: 0,
                bottom: space::XL as i8,
            })
            .show(ui, |ui| {
                let id = Id::new(("board-card-comment", card.id));
                let hint = thread::placeholder(card);
                match thread::composer(ui, id, talk.draft, &hint) {
                    Some(Compose::Send) => read = Some(Read::Comment),
                    Some(Compose::Open(path)) => read = Some(Read::OpenFile(path)),
                    None => {}
                }
            });
        read
    }

    /// The card's description: whole, or its first [`BRIEF_LINES`] over a thread until "Show
    /// more".
    fn brief(&mut self, ui: &mut Ui, card: &Card, cut: bool) {
        let t = tokens::of(ui);
        egui::Frame::new()
            .fill(t.p.sunken)
            .corner_radius(radius::LG)
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = space::XS;
                kit::caption(ui, "Brief");
                if card.description.is_empty() {
                    let empty = "No brief yet. The pencil adds one.";
                    kit::text(ui, empty, ty::BODY, t.p.text_tertiary);
                    return;
                }
                if !cut || self.brief_open {
                    kit::text(ui, &card.description, ty::BODY, t.p.text_secondary);
                    if cut && link(ui, "Show less") {
                        self.brief_open = false;
                    }
                    return;
                }
                let width = ui.available_width();
                let color = t.p.text_secondary;
                // Paragraphs close up, so the lines shown are all text.
                let text = card
                    .description
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut job = kit::job(ui.ctx(), &text, ty::BODY, color, width);
                job.wrap.max_rows = BRIEF_LINES;
                job.wrap.overflow_character = Some('…');
                let galley = ui.painter().layout_job(job);
                let elided = galley.elided;
                ui.add(egui::Label::new(galley));
                if elided && link(ui, "Show more") {
                    self.brief_open = true;
                }
            });
    }

    /// "More details", and what it holds in one line while folded.
    fn details_toggle(&mut self, ui: &mut Ui, card: &Card) {
        let t = tokens::of(ui);
        let caret = if self.details {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        let row = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                kit::icon_text(ui, caret, 12.0, t.p.text_tertiary);
                kit::text_line(ui, "More details", ty::LABEL, t.p.text_secondary);
            })
            .response;
        let toggle = ui.interact(
            row.rect,
            Id::new(("board-card-details", card.id)),
            Sense::click(),
        );
        toggle.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "More details")
        });
        if toggle.has_focus() {
            kit::focus_ring(ui, row.rect.expand(2.0), radius::SM);
        }
        if toggle.clicked() {
            self.details = !self.details;
        }
        if !self.details {
            kit::text(ui, &summary(card), ty::SMALL, t.p.text_tertiary);
        }
    }
}

/// The id, the title, and edit and close.
fn header(ui: &mut Ui, card: &Card) -> Option<Read> {
    let t = tokens::of(ui);
    let mut read = None;
    egui::Frame::new()
        .inner_margin(Margin {
            left: space::XL as i8,
            right: space::MD as i8,
            top: space::LG as i8,
            bottom: space::LG as i8,
        })
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = space::MD;
                ui.vertical(|ui| {
                    // Down to the title's first line.
                    ui.add_space(6.0);
                    kit::text_line(ui, &card.id.to_string(), ty::MONO_SMALL, t.p.text_tertiary);
                });
                let buttons = 2.0 * height::MD + space::XS;
                let title = ui.available_width() - buttons - space::MD;
                ui.allocate_ui_with_layout(vec2(title, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(title);
                    ui.add_space(2.0);
                    kit::text(ui, &card.title, ty::TITLE, t.p.text);
                });
                ui.spacing_mut().item_spacing.x = space::XS;
                if kit::icon_button(icons::PENCIL)
                    .show(ui)
                    .on_hover_text("Edit the card")
                    .clicked()
                {
                    read = Some(Read::Edit);
                }
                if kit::icon_button(icons::X)
                    .show(ui)
                    .on_hover_text("Close")
                    .clicked()
                {
                    read = Some(Read::Close);
                }
            });
        });
    kit::hairline(ui);
    read
}

/// A column `width` wide, padded, that scrolls past `max_height`.
fn column(ui: &mut Ui, salt: &str, width: f32, max_height: f32, body: impl FnOnce(&mut Ui)) {
    let layout = Layout::top_down(Align::Min);
    ui.allocate_ui_with_layout(vec2(width, max_height), layout, |ui| {
        ui.set_width(width);
        egui::ScrollArea::vertical()
            .id_salt(salt)
            .max_height(max_height)
            .auto_shrink([false, true])
            .show(ui, |ui| padded(ui, body));
    });
}

/// `body` with the dialog's padding, full width.
fn padded(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .inner_margin(Margin::same(space::XL as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

/// A small text button in the accent colour; whether it was clicked.
fn link(ui: &mut Ui, text: &str) -> bool {
    let t = tokens::of(ui);
    let font = ty::SMALL.weight(tokens::Weight::Medium);
    let galley = kit::galley(ui, text, font, t.p.accent_text);
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::click());
    ui.painter().galley(rect.min, galley, t.p.text);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// The lane as a select: picking one moves the card to its bottom.
fn lane(ui: &mut Ui, card: &Card, board: &Board, width: f32) -> Option<Read> {
    let lanes: Vec<_> = board
        .lanes()
        .iter()
        .map(|l| (l.id.clone(), l.name.as_str()))
        .collect();
    let mut picked = card.lane.clone();
    let salt = ("board-card-lane", card.id);
    kit::select(ui, salt, width, &mut picked, &lanes).then_some(Read::Move(picked))
}

/// Everything More details holds, in one line: labels, tags and the number of changes.
fn summary(card: &Card) -> String {
    let changes = match card.history.len() {
        1 => "1 change".to_owned(),
        n => format!("{n} changes"),
    };
    card.labels
        .iter()
        .chain(&card.tags)
        .cloned()
        .chain([changes])
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The details as name and value rows: labels, tags, who made the card, and its history.
fn facts(ui: &mut Ui, card: &Card, board: &Board) {
    let t = tokens::of(ui);
    ui.spacing_mut().item_spacing.y = space::MD;
    let fact = |ui: &mut Ui, key: &str, body: &mut dyn FnMut(&mut Ui)| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (rect, _) = ui.allocate_exact_size(vec2(KEY_WIDTH, 20.0), Sense::hover());
            let key = kit::galley(ui, key, ty::SMALL, t.p.text_tertiary);
            ui.painter().galley(
                pos2(rect.left(), rect.center().y - key.size().y / 2.0),
                key,
                t.p.text,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::XXS;
                body(ui);
            });
        });
    };
    let pills = |ui: &mut Ui, items: &std::collections::BTreeSet<String>, tone: Tone| {
        if items.is_empty() {
            kit::text_line(ui, "None", ty::UI, t.p.text_tertiary);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
            for item in items {
                kit::pill(ui, tone, tone == Tone::Accent, item);
            }
        });
    };
    fact(ui, "Labels", &mut |ui| {
        pills(ui, &card.labels, Tone::Accent)
    });
    fact(ui, "Tags", &mut |ui| pills(ui, &card.tags, Tone::Neutral));
    if let Some(made) = card.history.first() {
        fact(ui, "Made by", &mut |ui| {
            let line = format!("{} · {}", made.by.name(), format_time(Some(made.at_ms)));
            kit::text(ui, &line, ty::UI, t.p.text_secondary);
        });
    }
    fact(ui, "History", &mut |ui| {
        for event in card.history.iter().rev() {
            let when = format_time(Some(event.at_ms));
            kit::text(ui, &says(event, board), ty::UI, t.p.text_secondary);
            kit::text_line(ui, &when, ty::SMALL, t.p.text_tertiary);
        }
    });
}

/// One history line: who did what.
pub(super) fn says(event: &Event, board: &Board) -> String {
    let lane = |id: &str| {
        board
            .lane(id)
            .map_or_else(|| id.to_owned(), |l| l.name.clone())
    };
    let what = match &event.what {
        Change::Created { lane: id } => format!("created it in {}", lane(id)),
        Change::Moved { from, to, note } => {
            let moved = format!("moved it from {} to {}", lane(from), lane(to));
            match note {
                Some(note) => format!("{moved}: {note}"),
                None => moved,
            }
        }
        Change::Assigned { from, to } => match (from, to) {
            (_, Some(to)) if event.by.name() == *to => "claimed it".to_owned(),
            (None, Some(to)) => format!("assigned it to {to}"),
            (Some(from), Some(to)) => format!("assigned it to {to}, from {from}"),
            (Some(from), None) => format!("took it from {from}"),
            (None, None) => "left it with no owner".to_owned(),
        },
        Change::Unknown => "changed it".to_owned(),
    };
    let who = event.by.name();
    let mut chars = who.chars();
    let who: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    format!("{who} {what}")
}
