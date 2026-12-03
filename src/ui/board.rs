//! The Board: lanes of cards the user creates, edits, filters by tag and drags, and agents add
//! through MCP. Drawn from a [`Board`]; the user's changes come back as [`Action`]s.

mod editor;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use eframe::egui::{self, DragAndDrop, Id, Rect, Response, Sense, Stroke, Ui, UiBuilder, vec2};

use crate::board::{Actor, Board, Card, CardDraft, CardId, Lane};
use crate::ui::tokens::{self, Tone, radius, space, ty};
use crate::ui::{icons, kit, widgets};
use editor::{Editor, Outcome};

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
}

#[derive(Default)]
pub struct BoardView {
    /// The Board fills the main window instead of the panes.
    pub focused: bool,
    pub pop_requested: bool,
    /// Show only cards with one of these tags; empty shows all.
    filter: BTreeSet<String>,
    editor: Option<Editor>,
}

impl BoardView {
    /// `board` is the error when the saved board couldn't be read, `repos` are offered as tags.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        board: Result<&Board, &str>,
        repos: &BTreeSet<String>,
        save_error: Option<&str>,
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
                        let got = lane_column(ui, lane, &cards, size);
                        action = action.take().or(got.dropped);
                        opened = opened.or(got.opened);
                        if got.new_card {
                            new_card_in = Some(lane);
                        }
                    }
                });
            });
        if self.editor.is_none() {
            if let Some(card) = opened.and_then(|id| board.card(id)) {
                self.editor = Some(Editor::edit(card));
            } else if let Some(lane) = new_card_in {
                // A new card carries the filter's tags, or the filter would hide it.
                self.editor = Some(Editor::create(&lane.id, self.filter.clone()));
            }
        }
        let Some(outcome) = self
            .editor
            .as_mut()
            .and_then(|editor| editor.show(ui.ctx(), board, repos))
        else {
            return action;
        };
        self.editor = None;
        match outcome {
            Outcome::Closed => action,
            Outcome::Create(draft) => Some(Action::Create(draft)),
            Outcome::Update { card, base, draft } => Some(Action::Update { card, base, draft }),
            Outcome::Delete(id) => Some(Action::Delete(id)),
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
    new_card: bool,
}

fn lane_column(ui: &mut Ui, lane: &Lane, cards: &[&Card], size: egui::Vec2) -> LaneResponse {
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
                let tile = card_tile(ui, card);
                if tile.clicked() {
                    out.opened = Some(card.id);
                }
                tile.dnd_set_drag_payload(card.id);
                if tile.dragged() {
                    drag_ghost(ui, card, tile.rect.width());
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

fn card_tile(ui: &mut Ui, card: &Card) -> Response {
    let t = tokens::of(ui);
    let id = Id::new(("board-card", card.id));
    let hovered = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let lifted = DragAndDrop::payload::<CardId>(ui.ctx()).is_some_and(|c| *c == card.id);
    let rect = ui
        .scope(|ui| {
            if lifted {
                ui.set_opacity(0.4);
            }
            let stroke = if hovered {
                Stroke::new(1.0, t.p.border_strong)
            } else {
                t.border()
            };
            tile_contents(ui, card, stroke);
        })
        .response
        .rect;
    let response = ui.interact(rect, id, Sense::click_and_drag());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, card.title.as_str())
    });
    if response.has_focus() {
        kit::focus_ring(ui, rect, radius::MD);
    }
    response
}

fn tile_contents(ui: &mut Ui, card: &Card, stroke: Stroke) {
    let t = tokens::of(ui);
    kit::card_frame(ui.ctx())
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
                kit::text_line(ui, &card.id.to_string(), ty::MONO_SMALL, t.p.text_tertiary);
                if let Some((glyph, name)) = card.created_by().and_then(maker) {
                    ui.add_space(space::XS);
                    kit::icon_text(ui, glyph, ty::SMALL.size, t.p.text_tertiary);
                    kit::text_line(ui, &name, ty::SMALL, t.p.text_tertiary);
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
fn drag_ghost(ui: &Ui, card: &Card, width: f32) {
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
            tile_contents(ui, card, Stroke::new(1.0, t.p.accent));
        });
}
