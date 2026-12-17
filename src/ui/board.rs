//! The Board: lanes of cards the user creates, opens, edits, filters by tag and drags, and agents
//! add through MCP. Drawn from a [`Board`]; the user's changes come back as [`Action`]s.

mod editor;
pub mod owner;
mod reader;
#[cfg(test)]
mod tests;
pub mod thread;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use eframe::egui::{
    self, DragAndDrop, Id, Rect, Response, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};

use crate::board::{Actor, Board, Card, CardDraft, CardId, Lane, Owner};
use crate::ui::tokens::{self, Tone, radius, space, ty};
use crate::ui::{icons, kit, widgets};
use editor::{Editor, Outcome};
pub use owner::Roster;
use reader::{Read, Reader, Talk};
pub use thread::{CardMessage, Draft};

/// Lanes share the width down to this, then the board scrolls sideways.
const LANE_MIN_WIDTH: f32 = 210.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Create(CardDraft),
    /// An edit made from `base`, the card as the editor opened it.
    Update {
        card: CardId,
        base: CardDraft,
        draft: CardDraft,
    },
    Move {
        card: CardId,
        lane: String,
        /// The card it goes above; `None` puts it at the bottom.
        before: Option<CardId>,
    },
    Delete(CardId),
    /// Makes a dwarf the card's owner, or nobody.
    Assign {
        card: CardId,
        owner: Option<Owner>,
    },
    /// Opens the owner: its conversation, or its Graveyard entry.
    OpenOwner(Owner),
    /// Saves a comment on the card; the app delivers it as the card's lane and owner allow.
    Comment {
        card: CardId,
        draft: Draft,
    },
    /// Opens a picture in the file viewer.
    OpenFile(PathBuf),
}

/// The card dialog: reading a card, or the form.
enum Opened {
    Reading(Reader),
    Editing(Box<Editor>),
}

#[derive(Default)]
pub struct BoardView {
    /// The Board fills the main window instead of the panes.
    pub focused: bool,
    pub pop_requested: bool,
    /// Show only cards with one of these tags; empty shows all.
    filter: BTreeSet<String>,
    opened: Option<Opened>,
    /// Comments being written, by card, kept while their card is closed.
    drafts: HashMap<CardId, Draft>,
}

impl BoardView {
    /// The card open for reading, whose thread [`Self::show`] wants.
    pub fn open_card(&self) -> Option<CardId> {
        match &self.opened {
            Some(Opened::Reading(reader)) => Some(reader.card),
            _ => None,
        }
    }

    /// A comment couldn't be saved: it goes back in its card's comment box, with why.
    pub fn comment_failed(&mut self, card: CardId, mut draft: Draft, error: String) {
        let typed = self.drafts.remove(&card).unwrap_or_default();
        if !typed.text.trim().is_empty() {
            draft.text = format!("{}\n{}", draft.text, typed.text);
        }
        draft.pictures.extend(typed.pictures);
        draft.error = Some(error);
        self.drafts.insert(card, draft);
    }

    /// `board` is the error when the saved board couldn't be read, `repos` are offered as tags,
    /// `roster` finds cards' owners, and `thread` is the [`Self::open_card`]'s messages.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        board: Result<&Board, &str>,
        repos: &BTreeSet<String>,
        save_error: Option<&str>,
        roster: &Roster<'_>,
        thread: &[CardMessage],
    ) -> Option<Action> {
        ui.spacing_mut().item_spacing.y = space::MD;
        let mut new_card_in = None;
        ui.horizontal(|ui| {
            let t = tokens::of(ui);
            ui.spacing_mut().item_spacing.x = space::SM;
            if self.focused
                && kit::button(kit::Kind::Ghost, "Back to Hold")
                    .icon(icons::ARROW_LEFT)
                    .small()
                    .show(ui)
                    .clicked()
            {
                self.focused = false;
            }
            kit::text_line(ui, "Board", ty::TITLE, t.p.text);
            let new_card = kit::button(kit::Kind::Primary, "New card")
                .icon(icons::PLUS)
                .small();
            if ui.add_enabled(board.is_ok(), new_card).clicked()
                && let Ok(board) = board
            {
                new_card_in = board.lanes().first();
            }
            if kit::button(kit::Kind::Ghost, "Pop out")
                .icon(icons::ARROW_SQUARE_OUT)
                .small()
                .show(ui)
                .clicked()
            {
                self.pop_requested = true;
            }
        });
        let board = match board {
            Ok(board) => board,
            Err(error) => {
                widgets::callout_text(
                    ui,
                    Tone::Danger,
                    &format!(
                        "The Board can't be read, so nothing here can change it. Fix or move the \
                         file, then reopen Stronghold. {error}"
                    ),
                );
                return None;
            }
        };
        if let Some(error) = save_error {
            widgets::callout_text(
                ui,
                Tone::Danger,
                &format!("The last change isn't saved and will be lost on quit: {error}"),
            );
        }
        self.filter_row(ui, board);
        let mut action = None;
        let mut opened = None;
        egui::ScrollArea::horizontal()
            .id_salt("board-lanes")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let gap = space::MD;
                let lanes = board.lanes().len() as f32;
                let width = ((ui.available_width() - gap * (lanes - 1.0)) / lanes)
                    .floor()
                    .max(LANE_MIN_WIDTH);
                let size = vec2(width, ui.available_height());
                ui.spacing_mut().item_spacing.x = gap;
                ui.horizontal_top(|ui| {
                    for lane in board.lanes() {
                        let cards: Vec<_> = board
                            .cards()
                            .iter()
                            .filter(|c| c.lane == lane.id && self.shows(c))
                            .collect();
                        let got = lane_column(ui, lane, &cards, size, roster);
                        action = action.take().or(got.dropped).or(got.open_owner);
                        opened = opened.or(got.opened);
                        if got.new_card {
                            new_card_in = Some(lane);
                        }
                    }
                });
            });
        if self.opened.is_none() {
            if let Some(card) = opened.filter(|id| board.card(*id).is_some()) {
                self.opened = Some(Opened::Reading(Reader::new(card)));
            } else if let Some(lane) = new_card_in {
                // A new card carries the filter's tags, or the filter would hide it.
                self.opened = Some(Opened::Editing(Box::new(Editor::create(
                    &lane.id,
                    self.filter.clone(),
                ))));
            }
        }
        let dialog = self.dialog(ui.ctx(), board, repos, roster, thread);
        let elsewhere =
            |a: &Option<Action>| matches!(a, Some(Action::OpenOwner(_) | Action::OpenFile(_)));
        if elsewhere(&dialog) || elsewhere(&action) {
            // The dwarf or the file opens in the panes, which a focused Board covers.
            self.focused = false;
        }
        dialog.or(action)
    }

    /// The opened card, reading or editing; what it asks for.
    fn dialog(
        &mut self,
        ctx: &egui::Context,
        board: &Board,
        repos: &BTreeSet<String>,
        roster: &Roster<'_>,
        thread: &[CardMessage],
    ) -> Option<Action> {
        match self.opened.as_mut()? {
            Opened::Reading(reader) => {
                let card = reader.card;
                let talk = Talk {
                    thread,
                    draft: self.drafts.entry(card).or_default(),
                };
                match reader.show(ctx, board, roster, talk)? {
                    Read::Close => self.opened = None,
                    Read::Edit => {
                        let card = board.card(card)?;
                        self.opened = Some(Opened::Editing(Box::new(Editor::edit(card))));
                    }
                    Read::Move(lane) => {
                        return Some(Action::Move {
                            card,
                            lane,
                            before: None,
                        });
                    }
                    Read::Assign(owner) => return Some(Action::Assign { card, owner }),
                    Read::Open(owner) => {
                        self.opened = None;
                        return Some(Action::OpenOwner(owner));
                    }
                    Read::Comment => {
                        let draft = self.drafts.remove(&card)?;
                        return Some(Action::Comment { card, draft });
                    }
                    Read::OpenFile(path) => return Some(Action::OpenFile(path)),
                }
                None
            }
            Opened::Editing(editor) => {
                let outcome = editor.show(ctx, board, repos)?;
                // An existing card goes back to reading; a new one closes.
                self.opened = editor.card().map(|id| Opened::Reading(Reader::new(id)));
                match outcome {
                    Outcome::Closed => None,
                    Outcome::Create(draft) => Some(Action::Create(draft)),
                    Outcome::Update { card, base, draft } => {
                        Some(Action::Update { card, base, draft })
                    }
                    Outcome::Delete(id) => {
                        self.opened = None;
                        Some(Action::Delete(id))
                    }
                }
            }
        }
    }

    fn shows(&self, card: &Card) -> bool {
        self.filter.is_empty() || !self.filter.is_disjoint(&card.tags)
    }

    fn filter_row(&mut self, ui: &mut Ui, board: &Board) {
        let tags = board.tags();
        self.filter.retain(|tag| tags.contains(tag.as_str()));
        if tags.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
            let t = tokens::of(ui);
            kit::text_line(ui, "Tags", ty::SMALL, t.p.text_tertiary);
            for tag in tags {
                let on = self.filter.contains(tag);
                if chip(ui, tag, on).clicked() && !self.filter.remove(tag) {
                    self.filter.insert(tag.to_owned());
                }
            }
            if !self.filter.is_empty()
                && kit::button(kit::Kind::Ghost, "Clear")
                    .small()
                    .show(ui)
                    .clicked()
            {
                self.filter.clear();
            }
        });
    }
}

/// A tag or label that toggles.
fn chip(ui: &mut Ui, text: &str, on: bool) -> Response {
    let kind = if on {
        kit::Kind::Secondary
    } else {
        kit::Kind::Ghost
    };
    let mut button = kit::button(kind, text).small().held(on);
    if on {
        button = button.icon(icons::CHECK);
    }
    button.show(ui)
}

#[derive(Default)]
struct LaneResponse {
    dropped: Option<Action>,
    opened: Option<CardId>,
    /// A tile's owner was clicked.
    open_owner: Option<Action>,
    new_card: bool,
}

fn lane_column(
    ui: &mut Ui,
    lane: &Lane,
    cards: &[&Card],
    size: egui::Vec2,
    roster: &Roster<'_>,
) -> LaneResponse {
    let t = tokens::of(ui);
    let mut out = LaneResponse::default();
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let column = ui.interact(rect, Id::new(("board-lane", &lane.id)), Sense::hover());
    let target = column.dnd_hover_payload::<CardId>().is_some();
    ui.painter().rect(
        rect,
        radius::LG,
        t.p.sunken,
        if target {
            Stroke::new(1.5, t.p.accent)
        } else {
            t.hairline()
        },
        egui::StrokeKind::Inside,
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("board-lane", &lane.id))
            .max_rect(rect.shrink(space::MD))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut ui;
    ui.spacing_mut().item_spacing.y = space::MD;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::text_line(ui, &lane.name, ty::LABEL, t.p.text);
        kit::text_line(ui, &cards.len().to_string(), ty::SMALL, t.p.text_tertiary);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            out.new_card = kit::icon_button(icons::PLUS)
                .small()
                .show(ui)
                .on_hover_text(format!("New card in {}", lane.name))
                .clicked();
        });
    });
    let mut tiles: Vec<(CardId, Rect)> = Vec::with_capacity(cards.len());
    egui::ScrollArea::vertical()
        .id_salt("cards")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for card in cards {
                let (tile, owner) = card_tile(ui, card, roster);
                if let Some(owner) = owner.filter(Response::clicked).and(card.owner.as_ref()) {
                    out.open_owner = Some(Action::OpenOwner(owner.clone()));
                } else if tile.clicked() {
                    out.opened = Some(card.id);
                }
                tile.dnd_set_drag_payload(card.id);
                if tile.dragged() {
                    drag_ghost(ui, card, tile.rect.width(), roster);
                }
                tiles.push((card.id, tile.rect));
            }
            if target && let Some(pointer) = ui.ctx().pointer_interact_pos() {
                let before = tiles.iter().find(|(_, r)| pointer.y < r.center().y);
                let y = match (before, tiles.last()) {
                    (Some((_, r)), _) => r.top() - space::MD / 2.0,
                    (None, Some((_, r))) => r.bottom() + space::MD / 2.0,
                    (None, None) => ui.min_rect().top() + space::XXS,
                };
                ui.painter()
                    .hline(ui.max_rect().x_range(), y, Stroke::new(2.0, t.p.accent));
            }
        });
    if let Some(card) = column.dnd_release_payload::<CardId>() {
        let before = column
            .interact_pointer_pos()
            .or(ui.ctx().pointer_interact_pos());
        let before = before.and_then(|pointer| {
            tiles
                .iter()
                .find(|(_, r)| pointer.y < r.center().y)
                .map(|(id, _)| *id)
        });
        out.dropped = Some(Action::Move {
            card: *card,
            lane: lane.id.clone(),
            before,
        });
    }
    out
}

/// The tile, and its owner's portrait when it has one: a click on it opens the dwarf.
fn card_tile(ui: &mut Ui, card: &Card, roster: &Roster<'_>) -> (Response, Option<Response>) {
    let t = tokens::of(ui);
    let id = Id::new(("board-card", card.id));
    let hovered = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let lifted = DragAndDrop::payload::<CardId>(ui.ctx()).is_some_and(|c| *c == card.id);
    let (rect, face) = ui
        .scope(|ui| {
            if lifted {
                ui.set_opacity(0.4);
            }
            let stroke = if hovered {
                Stroke::new(1.0, t.p.border_strong)
            } else {
                t.border()
            };
            tile_contents(ui, card, stroke, roster)
        })
        .inner;
    let response = ui.interact(rect, id, Sense::click_and_drag());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, card.title.as_str())
    });
    if response.has_focus() {
        kit::focus_ring(ui, rect, radius::MD);
    }
    // Made after the tile, so it takes the clicks over it.
    let owner = card.owner.as_ref().zip(face).map(|(owner, face)| {
        let presence = roster.presence(owner);
        let tip = format!("{} · {}", owner.name, owner::state(presence).0);
        ui.interact(face, id.with("owner"), Sense::click())
            .on_hover_text(format!("{tip}\n{}", owner::opens(owner, presence)))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    });
    (response, owner)
}

/// Draws the tile; its rect, and the owner portrait's.
fn tile_contents(
    ui: &mut Ui,
    card: &Card,
    stroke: Stroke,
    roster: &Roster<'_>,
) -> (Rect, Option<Rect>) {
    let t = tokens::of(ui);
    let mut face = None;
    let frame = kit::card_frame(ui.ctx())
        .stroke(stroke)
        .corner_radius(radius::MD)
        .inner_margin(space::LG)
        .show(ui, |ui| {
            // Selectable text would take the tile's clicks and drags.
            ui.style_mut().interaction.selectable_labels = false;
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            // Rows as tall as their text or pills, not a button.
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::XS;
                let right = ui.max_rect().right();
                // Room for the owner's portrait at the row's end.
                let reserve = if card.owner.is_some() {
                    owner::TILE_FACE + space::SM
                } else {
                    0.0
                };
                ui.set_max_width(ui.available_width() - reserve);
                kit::text_line(ui, &card.id.to_string(), ty::MONO_SMALL, t.p.text_tertiary);
                if let Some((glyph, name)) = card.created_by().and_then(maker) {
                    ui.add_space(space::XS);
                    kit::icon_text(ui, glyph, ty::SMALL.size, t.p.text_tertiary);
                    kit::text_line(ui, &name, ty::SMALL, t.p.text_tertiary);
                }
                if let Some(owner) = &card.owner {
                    let center = pos2(right - owner::TILE_FACE / 2.0, ui.min_rect().center().y);
                    face = Some(owner::tile_face(ui, center, roster, owner));
                }
            });
            kit::text(ui, &card.title, ty::LABEL, t.p.text);
            if !card.labels.is_empty() || !card.tags.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
                    for label in &card.labels {
                        kit::pill(ui, Tone::Accent, true, label);
                    }
                    for tag in &card.tags {
                        kit::pill(ui, Tone::Neutral, false, tag);
                    }
                });
            }
        });
    (frame.response.rect, face)
}

/// The icon and name a tile shows for a card an agent made; nothing for the user's own.
fn maker(by: &Actor) -> Option<(char, String)> {
    match by {
        Actor::User => None,
        Actor::King => Some((icons::CROWN, "King".to_owned())),
        Actor::Agent { .. } => Some((icons::HARD_HAT, by.name())),
    }
}

/// The dragged card under the pointer.
fn drag_ghost(ui: &Ui, card: &Card, width: f32, roster: &Roster<'_>) {
    let Some(pointer) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    let t = tokens::of(ui);
    egui::Area::new(Id::new("board-drag"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pointer + vec2(space::MD, space::MD))
        .show(ui.ctx(), |ui| {
            ui.set_width(width);
            ui.set_opacity(0.9);
            tile_contents(ui, card, Stroke::new(1.0, t.p.accent), roster);
        });
}
