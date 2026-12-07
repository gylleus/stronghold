use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};

use super::*;
use crate::board::Actor;
use crate::ui::test_util::{text_center, texts};

/// The view over a board, with every action applied as the app does.
struct Run {
    ctx: egui::Context,
    time: f64,
    view: BoardView,
    board: Result<Board, String>,
    actions: Vec<Action>,
}

impl Run {
    /// Cards as title, lane and tags.
    fn new(cards: &[(&str, &str, &[&str])]) -> Self {
        let mut board = Board::default();
        for (title, lane, tags) in cards {
            let draft = CardDraft {
                title: (*title).into(),
                lane: (*lane).into(),
                tags: tags.iter().map(|t| (*t).to_owned()).collect(),
                ..Default::default()
            };
            board.create(draft, Actor::User, 1).unwrap();
        }
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
            view: BoardView::default(),
            board: Ok(board),
            actions: Vec::new(),
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let repos = BTreeSet::from(["myrstack".to_owned()]);
        let mut got = None;
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let board = self.board.as_ref().map_err(String::as_str);
                got = got.take().or(self.view.show(ui, board, &repos, None));
            });
        });
        output.textures_delta.clear();
        if let Some(action) = got {
            self.apply(action.clone());
            self.actions.push(action);
        }
        output
    }

    fn apply(&mut self, action: Action) {
        let board = self.board.as_mut().unwrap();
        match action {
            Action::Create(draft) => drop(board.create(draft, Actor::User, 2).unwrap()),
            Action::Update { card, base, draft } => {
                board.update(card, &base, draft, Actor::User, 2).unwrap();
            }
            Action::Move { card, lane, before } => {
                board
                    .move_card(card, &lane, before, Actor::User, 2)
                    .unwrap();
            }
            Action::Delete(id) => board.delete(id).unwrap(),
        }
    }

    fn settle(&mut self) -> egui::FullOutput {
        for _ in 0..20 {
            self.frame(vec![]);
        }
        self.frame(vec![])
    }

    fn at(&mut self, label: &str) -> Pos2 {
        let output = self.settle();
        text_center(&output, label)
            .unwrap_or_else(|| panic!("{label:?} is not among {:?}", texts(&output)))
    }

    fn shows(&mut self, label: &str) -> bool {
        texts(&self.settle()).iter().any(|t| t == label)
    }

    fn button(&mut self, at: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }

    fn click(&mut self, label: &str) {
        let at = self.at(label);
        self.frame(vec![Event::PointerMoved(at)]);
        self.button(at, true);
        self.button(at, false);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.frame(vec![Event::PointerMoved(from)]);
        self.button(from, true);
        for step in 1..=4 {
            let at = from + (to - from) * (step as f32 / 4.0);
            self.frame(vec![Event::PointerMoved(at)]);
        }
        self.frame(vec![]);
        self.button(to, false);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }

    fn lane(&self, lane: &str) -> Vec<&str> {
        let cards = self.board.as_ref().unwrap().cards().iter();
        cards
            .filter(|c| c.lane == lane)
            .map(|c| c.title.as_str())
            .collect()
    }
}

#[test]
fn a_new_card_is_typed_and_created_in_the_first_lane() {
    let mut run = Run::new(&[]);
    run.click("New card");
    run.settle();
    run.frame(vec![Event::Text("Fix login".into())]);
    run.key(Key::Enter, Modifiers::COMMAND);
    assert_eq!(run.lane("backlog"), ["Fix login"]);
    assert!(!run.shows("Create"), "the dialog closed");
}

#[test]
fn a_blank_title_creates_nothing() {
    let mut run = Run::new(&[]);
    run.click("New card");
    run.click("Create");
    run.key(Key::Enter, Modifiers::COMMAND);
    assert!(run.actions.is_empty());
    assert!(run.shows("Create"), "the dialog stays open");
}

#[test]
fn clicking_a_card_edits_it_and_a_half_typed_tag_is_kept() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.click("Fix login");
    run.click("needs-qa");
    run.click("myrstack");
    run.click("Add a repo or project, then Enter");
    run.frame(vec![Event::Text("Web App".into())]);
    run.click("Save");
    let card = &run.board.as_ref().unwrap().cards()[0];
    assert_eq!(card.labels, BTreeSet::from(["needs-qa".to_owned()]));
    assert_eq!(
        card.tags,
        BTreeSet::from(["myrstack".to_owned(), "web-app".to_owned()])
    );
}

#[test]
fn dragging_moves_a_card_to_a_lane_and_orders_it_there() {
    let mut run = Run::new(&[
        ("one", "todo", &[]),
        ("two", "todo", &[]),
        ("three", "in_progress", &[]),
    ]);
    let (one, three) = (run.at("one"), run.at("three"));
    run.drag(one, three - vec2(0.0, 30.0));
    assert_eq!(run.lane("todo"), ["two"]);
    assert_eq!(run.lane("in_progress"), ["one", "three"]);
    let (one, empty) = (run.at("one"), run.at("Done") + vec2(0.0, 300.0));
    run.drag(one, empty);
    assert_eq!(run.lane("done"), ["one"]);
    assert!(!run.shows("Save"), "a drag opens nothing");
}

#[test]
fn dropping_outside_every_lane_moves_nothing() {
    let mut run = Run::new(&[("one", "todo", &[])]);
    let (one, title) = (run.at("one"), run.at("Board"));
    run.drag(one, title);
    assert!(run.actions.is_empty());
}

#[test]
fn tags_filter_cards_and_new_cards_carry_the_filter() {
    let mut run = Run::new(&[
        ("one", "todo", &["depict"]),
        ("two", "todo", &["stronghold"]),
        ("three", "todo", &[]),
    ]);
    run.click("depict");
    assert!(run.shows("one") && !run.shows("two") && !run.shows("three"));
    run.click("New card");
    run.settle();
    run.frame(vec![Event::Text("four".into())]);
    run.key(Key::Enter, Modifiers::COMMAND);
    assert!(run.shows("four"));
    run.click("Clear");
    assert!(run.shows("two") && run.shows("three"));
}

#[test]
fn escape_closes_an_untouched_dialog_but_keeps_edits() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.click("Fix login");
    run.settle();
    run.key(Key::Escape, Modifiers::NONE);
    run.key(Key::Escape, Modifiers::NONE);
    assert!(!run.shows("Save"));
    run.click("Fix login");
    run.click("needs-qa");
    run.key(Key::Escape, Modifiers::NONE);
    run.key(Key::Escape, Modifiers::NONE);
    assert!(run.shows("Save") && run.shows("Unsaved changes"));
    run.click("Cancel");
    assert!(run.actions.is_empty() && !run.shows("Save"));
}

#[test]
fn deleting_takes_two_clicks() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.click("Fix login");
    run.click("Delete…");
    assert!(run.actions.is_empty());
    run.click("Delete this card");
    assert_eq!(run.actions, [Action::Delete(CardId(1))]);
}

#[test]
fn an_unreadable_board_shows_why_and_offers_no_changes() {
    let mut run = Run::new(&[]);
    run.board = Err("board.json: EOF".into());
    let shown = texts(&run.settle()).join("\n");
    assert!(shown.contains("board.json: EOF"));
    run.click("New card");
    assert!(!run.shows("Create"));
}

#[test]
fn a_failed_save_is_shown() {
    let board = Board::default();
    let mut view = BoardView::default();
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        view.show(ui, Ok(&board), &BTreeSet::new(), Some("disk full"));
    });
    output.textures_delta.clear();
    assert!(texts(&output).join("\n").contains("disk full"));
}

#[test]
fn cards_agents_made_or_moved_say_who_and_why() {
    let mut run = Run::new(&[("Mine", "todo", &[])]);
    let board = run.board.as_mut().unwrap();
    let ulf = Actor::Agent {
        name: Some("Ulf Lanewright".into()),
        terminal: None,
    };
    let draft = |title: &str| CardDraft {
        title: title.into(),
        lane: "backlog".into(),
        ..Default::default()
    };
    board.create(draft("Ulf's"), ulf.clone(), 1).unwrap();
    board.create(draft("King's"), Actor::King, 1).unwrap();
    board
        .move_with_note(CardId(1), "done", Some("PR #3 merged"), ulf, 2)
        .unwrap();
    for shown in ["Ulf Lanewright", "King"] {
        assert!(run.shows(shown), "{shown}");
    }
    assert_eq!(
        texts(&run.settle())
            .iter()
            .filter(|t| t.as_str() == "Ulf Lanewright")
            .count(),
        1,
        "only the card Ulf made names him"
    );
    run.click("Mine");
    let history = texts(&run.settle()).join("\n");
    assert!(
        history.contains("Ulf Lanewright moved it from To do to Done: PR #3 merged"),
        "{history}"
    );
}

#[test]
fn saving_an_edit_keeps_a_move_an_agent_made_while_the_dialog_was_open() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.click("Fix login");
    let ulf = Actor::Agent {
        name: Some("Ulf Lanewright".into()),
        terminal: None,
    };
    let board = run.board.as_mut().unwrap();
    board
        .move_with_note(CardId(1), "in_review", None, ulf, 2)
        .unwrap();
    run.click("needs-qa");
    run.click("Save");
    let card = &run.board.as_ref().unwrap().cards()[0];
    assert_eq!(card.lane, "in_review");
    assert_eq!(card.labels, BTreeSet::from(["needs-qa".to_owned()]));
}
