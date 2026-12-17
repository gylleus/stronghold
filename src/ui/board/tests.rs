use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};

use super::*;
use crate::board::Actor;
use crate::graveyard::watch::Plot;
use crate::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use crate::ui::test_util::{shapes, text_center, texts};

/// The view over a board, with every action applied as the app does.
struct Run {
    ctx: egui::Context,
    time: f64,
    view: BoardView,
    board: Result<Board, String>,
    actions: Vec<Action>,
    /// The clan the Board finds owners in.
    clan: ClanSnapshot,
    plot: Plot,
    width: f32,
    /// The open card's messages, as the app would give them.
    thread: Vec<CardMessage>,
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
            clan: ClanSnapshot::default(),
            plot: Plot::default(),
            width: 1600.0,
            thread: Vec::new(),
        }
    }

    /// A live dwarf in the clan.
    fn dwarf(&mut self, handle: &str, name: &str, state: NodeState) {
        self.clan.nodes.push(Node {
            id: NodeId::terminal(handle),
            kind: NodeKind::Terminal,
            label: name.into(),
            terminal_handle: Some(handle.into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            status_summary: None,
            mission: None,
            state,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        });
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.width, 900.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let repos = BTreeSet::from(["myrstack".to_owned()]);
        let mut got = None;
        let roster = Roster::new(Some(&self.clan), &self.plot);
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let board = self.board.as_ref().map_err(String::as_str);
                let thread = &self.thread;
                got = got
                    .take()
                    .or(self.view.show(ui, board, &repos, None, &roster, thread));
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
            Action::Assign { card, owner } => {
                board.assign(card, owner, Actor::User, 2).unwrap();
            }
            Action::OpenOwner(_) | Action::OpenFile(_) | Action::Comment { .. } => {}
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
        self.click_at(at);
    }

    fn click_at(&mut self, at: Pos2) {
        self.frame(vec![Event::PointerMoved(at)]);
        self.button(at, true);
        self.button(at, false);
    }

    /// Clicks the last `label` drawn: the one in the opened card, over the Board behind it.
    fn click_last(&mut self, label: &str) {
        let output = self.settle();
        let at = shapes(&output)
            .into_iter()
            .rev()
            .find_map(|shape| match shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    let row = t.galley.rows.first()?.rect_without_leading_space();
                    Some(t.pos + row.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label:?} is not among {:?}", texts(&output)));
        self.click_at(at);
    }

    /// Opens a card and its edit form.
    fn edit(&mut self, title: &str) {
        self.click(title);
        self.click_last(&icons::PENCIL.to_string());
    }

    /// Where the first portrait is drawn.
    fn portrait(&mut self) -> Pos2 {
        let output = self.settle();
        shapes(&output)
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    Some(m.calc_bounds().center())
                }
                _ => None,
            })
            .expect("a portrait")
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
fn editing_a_card_keeps_a_half_typed_tag_and_goes_back_to_reading() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.edit("Fix login");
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
    assert!(run.shows("BRIEF") && !run.shows("Save"), "back to reading");
}

#[test]
fn a_card_opens_for_reading_with_the_brief_first() {
    let mut run = Run::new(&[("Fix login", "todo", &["depict"])]);
    let board = run.board.as_mut().unwrap();
    let base = CardDraft::from(&board.cards()[0]);
    let draft = CardDraft {
        description: "Sessions expire too early.".into(),
        ..base.clone()
    };
    board
        .update(CardId(1), &base, draft, Actor::User, 2)
        .unwrap();
    run.click("Fix login");
    for shown in [
        "BRIEF",
        "Sessions expire too early.",
        "ASSIGNEE",
        "No owner",
        "LANE",
        "More details",
        "depict · 1 change",
    ] {
        assert!(run.shows(shown), "{shown}");
    }
    assert!(
        !run.shows("Save") && !run.shows("History"),
        "no form, details folded"
    );
    run.click_last("More details");
    let shown = texts(&run.settle()).join("\n");
    assert!(shown.contains("created it in To do"), "{shown}");
    run.key(Key::Escape, Modifiers::NONE);
    assert!(!run.shows("BRIEF"), "Escape closes it");
    assert!(run.actions.is_empty());
}

#[test]
fn the_lane_select_moves_the_card() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.click("Fix login");
    run.click_last("To do");
    run.click_last("Done");
    assert_eq!(run.lane("done"), ["Fix login"]);
    assert!(run.shows("BRIEF"), "the card stays open");
}

#[test]
fn assign_picks_a_live_dwarf_and_no_owner_takes_it_away() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.dwarf("term_ulf", "Ulf Lanewright", NodeState::Working);
    run.dwarf("term_x", "term_x", NodeState::Working);
    run.click("Fix login");
    run.click_last("No owner");
    assert!(!run.shows("term_x"), "a nameless terminal can't own a card");
    run.click_last("Ulf Lanewright");
    let ulf = Owner {
        name: "Ulf Lanewright".into(),
        terminal: Some("term_ulf".into()),
    };
    assert_eq!(
        run.actions,
        [Action::Assign {
            card: CardId(1),
            owner: Some(ulf.clone())
        }]
    );
    assert!(run.shows("working"));
    run.click_last("Change");
    run.click_last("No owner");
    assert_eq!(run.board.as_ref().unwrap().cards()[0].owner, None);
    run.click_last("More details");
    let shown = texts(&run.settle()).join("\n");
    assert!(shown.contains("assigned it to Ulf Lanewright"), "{shown}");
}

#[test]
fn the_owner_opens_from_the_card_and_from_the_tile() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.dwarf("term_ulf", "Ulf Lanewright", NodeState::NeedsInput);
    let ulf = Owner {
        name: "Ulf Lanewright".into(),
        terminal: Some("term_ulf".into()),
    };
    let board = run.board.as_mut().unwrap();
    board
        .assign(CardId(1), Some(ulf.clone()), Actor::King, 2)
        .unwrap();
    let face = run.portrait();
    run.click_at(face);
    assert_eq!(run.actions, [Action::OpenOwner(ulf.clone())]);
    assert!(
        !run.shows("BRIEF"),
        "the portrait opens the dwarf, not the card"
    );
    run.click("Fix login");
    assert!(run.shows("waiting on you"));
    run.click_last("Ulf Lanewright");
    assert_eq!(run.actions.last(), Some(&Action::OpenOwner(ulf)));
    assert!(!run.shows("BRIEF"), "the card closes as the dwarf opens");
}

#[test]
fn an_owner_that_isnt_running_says_so() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    let ulf = Owner {
        name: "Ulf Lanewright".into(),
        terminal: Some("term_ulf".into()),
    };
    let board = run.board.as_mut().unwrap();
    board.assign(CardId(1), Some(ulf), Actor::King, 2).unwrap();
    run.click("Fix login");
    assert!(run.shows("not running"));
}

#[test]
fn a_narrow_card_puts_the_side_panel_in_one_row() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.width = 640.0;
    run.click("Fix login");
    for shown in ["No owner", "Assign", "More details", "BRIEF"] {
        assert!(run.shows(shown), "{shown}");
    }
    assert!(!run.shows("ASSIGNEE"), "no side panel");
    run.click_last("More details");
    assert!(run.shows("History"));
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
fn escape_leaves_an_untouched_form_for_reading_but_keeps_edits() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.edit("Fix login");
    run.settle();
    run.key(Key::Escape, Modifiers::NONE);
    assert!(!run.shows("Save") && run.shows("BRIEF"), "back to reading");
    run.click_last(&icons::PENCIL.to_string());
    run.click("needs-qa");
    run.key(Key::Escape, Modifiers::NONE);
    run.key(Key::Escape, Modifiers::NONE);
    assert!(run.shows("Save") && run.shows("Unsaved changes"));
    run.click("Cancel");
    assert!(run.actions.is_empty() && !run.shows("Save"));
    assert!(run.shows("BRIEF"));
}

#[test]
fn deleting_takes_two_clicks() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.edit("Fix login");
    run.click("Delete…");
    assert!(run.actions.is_empty());
    run.click("Delete this card");
    assert_eq!(run.actions, [Action::Delete(CardId(1))]);
    assert!(!run.shows("BRIEF"), "nothing left to read");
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
        view.show(
            ui,
            Ok(&board),
            &BTreeSet::new(),
            Some("disk full"),
            &Roster::default(),
            &[],
        );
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
    run.click_last("More details");
    let history = texts(&run.settle()).join("\n");
    assert!(
        history.contains("Ulf Lanewright moved it from To do to Done: PR #3 merged"),
        "{history}"
    );
}

#[test]
fn saving_an_edit_keeps_a_move_an_agent_made_while_the_dialog_was_open() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.edit("Fix login");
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

fn message(id: &str, author: thread::Author, text: &str) -> CardMessage {
    CardMessage {
        id: id.into(),
        at_ms: 1_764_600_000_000,
        author,
        text: text.into(),
        pictures: Vec::new(),
        report: None,
        answers: None,
        receipt: None,
    }
}

fn ulf() -> Owner {
    Owner {
        name: "Ulf Lanewright".into(),
        terminal: Some("term_ulf".into()),
    }
}

#[test]
fn a_comment_is_typed_and_sent_with_command_enter() {
    let mut run = Run::new(&[("Fix login", "in_progress", &[])]);
    run.dwarf("term_ulf", "Ulf Lanewright", NodeState::Working);
    let board = run.board.as_mut().unwrap();
    board
        .assign(CardId(1), Some(ulf()), Actor::King, 2)
        .unwrap();
    run.click("Fix login");
    run.click_last("Comment to Ulf. Drop pictures here");
    run.frame(vec![Event::Text("Make the empty state quieter".into())]);
    run.key(Key::Enter, Modifiers::COMMAND);
    let Ok([Action::Comment { card, draft }]) = <[Action; 1]>::try_from(run.actions.clone()) else {
        panic!("{:?}", run.actions)
    };
    assert_eq!(card, CardId(1));
    assert_eq!(draft.text, "Make the empty state quieter");
    assert!(run.shows("BRIEF"), "the card stays open");
    assert!(
        !run.shows("Make the empty state quieter"),
        "the box is empty again"
    );
    // A comment the app couldn't save comes back, with why.
    run.view
        .comment_failed(CardId(1), draft.clone(), "disk full".into());
    assert!(run.shows("Make the empty state quieter") && run.shows("disk full"));
}

#[test]
fn a_draft_waits_while_its_card_is_closed() {
    let mut run = Run::new(&[("Fix login", "todo", &[])]);
    run.click("Fix login");
    run.click_last("Comment. It's saved for whoever starts the card");
    run.frame(vec![Event::Text("Half a thought".into())]);
    run.key(Key::Escape, Modifiers::NONE);
    run.key(Key::Escape, Modifiers::NONE);
    assert!(!run.shows("BRIEF"));
    run.click("Fix login");
    assert!(run.shows("Half a thought"));
    assert!(run.actions.is_empty());
}

#[test]
fn the_comment_box_says_who_gets_the_comment() {
    let card = |lane: &str, owner: Option<Owner>| {
        let mut board = Board::default();
        let draft = CardDraft {
            title: "a".into(),
            lane: lane.into(),
            ..Default::default()
        };
        let id = board.create(draft, Actor::User, 1).unwrap();
        board.assign(id, owner, Actor::User, 1).unwrap();
        thread::placeholder(board.card(id).unwrap())
    };
    assert_eq!(
        card("in_review", Some(ulf())),
        "Comment to Ulf. Drop pictures here"
    );
    assert_eq!(
        card("in_progress", None),
        "Comment. It waits until the card has an owner"
    );
    assert_eq!(
        card("todo", Some(ulf())),
        "Comment. It's saved for whoever starts the card"
    );
    assert_eq!(
        card("done", Some(ulf())),
        "Note. The card is done, so it isn't sent"
    );
}

#[test]
fn the_thread_shows_answers_reports_and_receipts_under_a_shorter_brief() {
    let mut run = Run::new(&[("Fix login", "in_progress", &[])]);
    run.dwarf("term_ulf", "Ulf Lanewright", NodeState::Working);
    let board = run.board.as_mut().unwrap();
    board
        .assign(CardId(1), Some(ulf()), Actor::King, 2)
        .unwrap();
    let base = CardDraft::from(&board.cards()[0]);
    let long: Vec<String> = (1..=12)
        .map(|i| format!("Line {i} of the brief."))
        .collect();
    let draft = CardDraft {
        description: long.join("\n"),
        ..base.clone()
    };
    board
        .update(CardId(1), &base, draft, Actor::User, 2)
        .unwrap();
    let mut comment = message("M-1", thread::Author::You, "Make the empty state quieter");
    comment.receipt = Some("Read 16:12".into());
    let mut answer = message(
        "M-2",
        thread::Author::Dwarf(ulf()),
        "Done, it's quieter now.",
    );
    answer.answers = Some(("M-1".into(), "Make the empty state quieter".into()));
    let mut report = message(
        "M-3",
        thread::Author::Dwarf(ulf()),
        "Shall I also hide the icon?",
    );
    report.report = Some(thread::Report::Question);
    report.answers = Some(("M-1".into(), "Make the empty state quieter".into()));
    run.thread = vec![comment, answer, report];
    run.click("Fix login");
    let shown = texts(&run.settle()).join("\n");
    for text in [
        "Done, it's quieter now.",
        "Question",
        "Shall I also hide the icon?",
        "Ulf Lanewright",
        // Only a cut brief offers more.
        "Show more",
    ] {
        assert!(shown.contains(text), "{text} in {shown}");
    }
    assert!(shown.contains("Read 16:12"), "{shown}");
    // The answer right under the comment needs no quote; the later report does.
    let quotes = texts(&run.settle())
        .iter()
        .filter(|t| t.as_str() == "Make the empty state quieter")
        .count();
    assert_eq!(quotes, 2, "the comment, and the report's quote");
    run.click_last("Show more");
    assert!(run.shows("Show less"));
}

#[test]
fn dropped_files_over_the_limit_or_missing_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let small = dir.path().join("shot.png");
    std::fs::write(&small, b"png").unwrap();
    let big = dir.path().join("huge.mov");
    let file = std::fs::File::create(&big).unwrap();
    file.set_len(thread::MAX_FILE_BYTES + 1).unwrap();
    let mut draft = Draft::default();
    draft.add_files([small.clone(), small.clone()]);
    assert_eq!(draft.pictures, std::slice::from_ref(&small));
    draft.add_files([big]);
    assert_eq!(draft.error.as_deref(), Some("huge.mov is over 20 MB"));
    draft.add_files([dir.path().join("gone.png")]);
    assert_eq!(draft.error.as_deref(), Some("gone.png isn't a file"));
    assert_eq!(draft.pictures, [small]);
}
