//! The dialog that creates or edits one card.

use std::collections::BTreeSet;

use eframe::egui::{self, Id, Key, Modifiers, Ui, vec2};

use crate::board::{Board, Card, CardDraft, CardId, Change, Event, MAX_TITLE_CHARS, tag};
use crate::ui::automations::format_time;
use crate::ui::kit;
use crate::ui::tokens::{self, space, ty};

const DIALOG_WIDTH: f32 = 560.0;
/// The header, footer and margins around the dialog's scrolling body.
const DIALOG_CHROME: f32 = 180.0;

pub(super) enum Outcome {
    Closed,
    Create(CardDraft),
    Update {
        card: CardId,
        base: CardDraft,
        draft: CardDraft,
    },
    Delete(CardId),
}

pub(super) struct Editor {
    /// `None` for a new card.
    card: Option<CardId>,
    original: CardDraft,
    draft: CardDraft,
    new_label: String,
    new_tag: String,
    /// Delete was clicked once.
    deleting: bool,
    /// Escape or a click outside was refused because it would lose edits.
    kept_open: bool,
    focused: bool,
}

impl Editor {
    pub fn create(lane: &str, tags: BTreeSet<String>) -> Self {
        Self::new(
            None,
            CardDraft {
                lane: lane.to_owned(),
                tags,
                ..Default::default()
            },
        )
    }

    pub fn edit(card: &Card) -> Self {
        Self::new(Some(card.id), card.into())
    }

    fn new(card: Option<CardId>, draft: CardDraft) -> Self {
        Self {
            card,
            original: draft.clone(),
            draft,
            new_label: String::new(),
            new_tag: String::new(),
            deleting: false,
            kept_open: false,
            focused: false,
        }
    }

    /// The draft with any label or tag still being typed.
    fn finished(&self) -> CardDraft {
        let mut draft = self.draft.clone();
        draft.labels.extend(tag(&self.new_label));
        draft.tags.extend(tag(&self.new_tag));
        draft
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        board: &Board,
        repos: &BTreeSet<String>,
    ) -> Option<Outcome> {
        let mut outcome = None;
        let title = match self.card {
            Some(id) => format!("Card {id}"),
            None => "New card".to_owned(),
        };
        let modal = egui::Modal::new(Id::new("board-card-editor"))
            .frame(kit::window_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(DIALOG_WIDTH.min(ctx.content_rect().width() - space::HUGE));
                ui.spacing_mut().item_spacing.y = 0.0;
                if kit::dialog_header(ui, &title, None) {
                    outcome = Some(Outcome::Closed);
                }
                egui::ScrollArea::vertical()
                    .id_salt("board-card-body")
                    .max_height((ctx.content_rect().height() - DIALOG_CHROME).max(120.0))
                    .show(ui, |ui| {
                        kit::dialog_body(ui, |ui| self.body(ui, board, repos));
                    });
                if let Some(picked) = self.footer(ui) {
                    outcome = Some(picked);
                }
            });
        if outcome.is_none() && modal.should_close() {
            if self.finished() == self.original {
                outcome = Some(Outcome::Closed);
            } else {
                self.kept_open = true;
            }
        }
        outcome
    }

    fn body(&mut self, ui: &mut Ui, board: &Board, repos: &BTreeSet<String>) {
        ui.spacing_mut().item_spacing.y = space::SM;
        let title = kit::field(&mut self.draft.title, "What needs doing")
            .id(Id::new("board-card-title"))
            .char_limit(MAX_TITLE_CHARS)
            .show(ui);
        if !std::mem::replace(&mut self.focused, true) {
            title.request_focus();
        }
        kit::text_area(
            &mut self.draft.description,
            "Description (optional)",
            5..=14,
        )
        .show(ui);
        section(ui, "Lane");
        let lanes: Vec<_> = board
            .lanes()
            .iter()
            .map(|l| (l.id.clone(), l.name.as_str()))
            .collect();
        kit::select(ui, "board-card-lane", 200.0, &mut self.draft.lane, &lanes);
        section(ui, "Labels");
        let known = board.labels().into_iter().map(str::to_owned).collect();
        picker(
            ui,
            "Add a label, then Enter",
            known,
            &mut self.draft.labels,
            &mut self.new_label,
        );
        section(ui, "Tags");
        let mut known: BTreeSet<String> = board.tags().into_iter().map(str::to_owned).collect();
        known.extend(repos.iter().filter_map(|r| tag(r)));
        picker(
            ui,
            "Add a repo or project, then Enter",
            known,
            &mut self.draft.tags,
            &mut self.new_tag,
        );
        if let Some(card) = self.card.and_then(|id| board.card(id)) {
            section(ui, "History");
            let t = tokens::of(ui);
            for event in card.history.iter().rev() {
                let line = format!(
                    "{} · {}",
                    format_time(Some(event.at_ms)),
                    says(event, board)
                );
                kit::text(ui, &line, ty::SMALL, t.p.text_secondary);
            }
        }
    }

    fn footer(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let t = tokens::of(ui);
        let mut outcome = None;
        let savable = !self.draft.title.trim().is_empty();
        let mut save = savable && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        let mut deleting = self.deleting;
        let hint = self.kept_open;
        let card = self.card;
        let cancel = kit::action_bar(
            ui,
            |ui| {
                if let Some(id) = card {
                    if !deleting {
                        deleting = kit::button(kit::Kind::Ghost, "Delete…").show(ui).clicked();
                    } else if kit::button(kit::Kind::Danger, "Delete this card")
                        .show(ui)
                        .clicked()
                    {
                        outcome = Some(Outcome::Delete(id));
                    }
                }
                if hint {
                    kit::text_line(ui, "Unsaved changes", ty::SMALL, t.p.text_secondary);
                }
            },
            |ui| {
                let cancel = kit::button(kit::Kind::Secondary, "Cancel")
                    .show(ui)
                    .clicked();
                let label = if card.is_some() { "Save" } else { "Create" };
                let button = kit::button(kit::Kind::Primary, label).kbd("⌘↩");
                save |= ui.add_enabled(savable, button).clicked();
                cancel
            },
        );
        self.deleting = deleting;
        if cancel {
            return Some(Outcome::Closed);
        }
        if save {
            let draft = self.finished();
            return Some(match card {
                Some(card) => Outcome::Update {
                    card,
                    base: self.original.clone(),
                    draft,
                },
                None => Outcome::Create(draft),
            });
        }
        outcome
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(space::SM);
    kit::caption(ui, title);
}

/// Chips for `known` and `picked` that toggle, and a field that adds one on Enter.
fn picker(
    ui: &mut Ui,
    placeholder: &str,
    mut known: BTreeSet<String>,
    picked: &mut BTreeSet<String>,
    typed: &mut String,
) {
    known.extend(picked.iter().cloned());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
        for item in &known {
            let on = picked.contains(item);
            if super::chip(ui, item, on).clicked() && !picked.remove(item) {
                picked.insert(item.clone());
            }
        }
    });
    let field = kit::field(typed, placeholder)
        .char_limit(crate::board::MAX_TAG_CHARS)
        .show(ui);
    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        picked.extend(tag(typed));
        typed.clear();
        field.request_focus();
    }
}

fn says(event: &Event, board: &Board) -> String {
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
    };
    let who = event.by.name();
    let mut chars = who.chars();
    let who: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    format!("{who} {what}")
}
