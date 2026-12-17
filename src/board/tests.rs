use super::*;

const ME: Actor = Actor::User;

fn draft(title: &str, lane: &str) -> CardDraft {
    CardDraft {
        title: title.into(),
        lane: lane.into(),
        ..Default::default()
    }
}

fn board(cards: &[(&str, &str)]) -> Board {
    let mut board = Board::default();
    for (title, lane) in cards {
        board.create(draft(title, lane), ME, 1).unwrap();
    }
    board
}

fn lane_titles<'a>(board: &'a Board, lane: &str) -> Vec<&'a str> {
    board
        .cards()
        .iter()
        .filter(|c| c.lane == lane)
        .map(|c| c.title.as_str())
        .collect()
}

#[test]
fn a_new_board_has_the_agreed_lanes_and_labels() {
    let board = Board::default();
    let names: Vec<_> = board.lanes().iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Backlog",
            "To do",
            "In progress",
            "In review",
            "Ready to merge",
            "Done"
        ]
    );
    assert_eq!(board.labels(), BTreeSet::from(["needs-qa", "needs-review"]));
}

#[test]
fn cards_are_created_with_clean_fields_and_their_history() {
    let mut board = Board::default();
    let id = board
        .create(
            CardDraft {
                title: "  Fix it ".into(),
                description: "Why\n\n".into(),
                lane: "todo".into(),
                labels: BTreeSet::from(["Needs Review".into(), "  ".into()]),
                tags: BTreeSet::from(["#Stronghold".into(), "stronghold".into()]),
            },
            ME,
            7,
        )
        .unwrap();
    assert_eq!(id.to_string(), "B-1");
    assert_eq!("b-1".parse(), Ok(id));
    let card = board.card(id).unwrap();
    assert_eq!(card.title, "Fix it");
    assert_eq!(card.description, "Why");
    assert_eq!(card.labels, BTreeSet::from(["needs-review".to_owned()]));
    assert_eq!(card.tags, BTreeSet::from(["stronghold".to_owned()]));
    assert_eq!(
        card.history,
        [Event {
            at_ms: 7,
            by: ME,
            what: Change::Created {
                lane: "todo".into()
            }
        }]
    );
}

#[test]
fn bad_drafts_are_refused_and_take_no_id() {
    let mut board = Board::default();
    for bad in [
        draft(" ", "todo"),
        draft("x", "nowhere"),
        draft(&"x".repeat(MAX_TITLE_CHARS + 1), "todo"),
    ] {
        assert!(board.create(bad, ME, 1).is_err());
    }
    assert_eq!(board.create(draft("x", "todo"), ME, 1), Ok(CardId(1)));
    let base = draft("x", "todo");
    assert!(
        board
            .update(CardId(1), &base, draft("", "todo"), ME, 2)
            .is_err()
    );
    assert!(
        board
            .update(CardId(9), &base, draft("y", "todo"), ME, 2)
            .is_err()
    );
    assert_eq!(board.card(CardId(1)).unwrap().title, "x");
}

#[test]
fn moves_order_lanes_and_record_only_lane_changes() {
    let mut board = board(&[("a", "todo"), ("b", "todo"), ("c", "todo"), ("d", "done")]);
    let [a, b, c, d] = [1, 2, 3, 4].map(CardId);
    let mut go = |id, lane, before| board.move_card(id, lane, before, ME, 5).unwrap();
    assert!(go(c, "todo", Some(a)));
    assert!(!go(c, "todo", Some(a)), "already there");
    assert!(!go(b, "todo", None), "already last");
    assert!(!go(a, "todo", Some(a)), "onto itself");
    assert!(go(a, "done", Some(d)));
    assert!(go(b, "backlog", None), "into an empty lane");
    assert_eq!(lane_titles(&board, "todo"), ["c"]);
    assert_eq!(lane_titles(&board, "done"), ["a", "d"]);
    assert_eq!(board.card(c).unwrap().history.len(), 1);
    assert_eq!(
        board.card(a).unwrap().history[1].what,
        Change::Moved {
            from: "todo".into(),
            to: "done".into(),
            note: None,
        }
    );
    assert!(board.move_card(a, "nowhere", None, ME, 6).is_err());
    assert_eq!(board.cards().len(), 4);
}

#[test]
fn a_neighbour_in_another_lane_drops_the_card_at_the_bottom() {
    let mut board = board(&[("a", "todo"), ("b", "done"), ("c", "done")]);
    board
        .move_card(CardId(2), "done", Some(CardId(1)), ME, 2)
        .unwrap();
    assert_eq!(lane_titles(&board, "done"), ["c", "b"]);
}

#[test]
fn an_edit_that_changes_the_lane_moves_the_card() {
    let mut board = board(&[("a", "todo"), ("b", "done")]);
    let base = draft("a", "todo");
    assert_eq!(
        board.update(CardId(1), &base, draft("a", "todo"), ME, 2),
        Ok(false)
    );
    assert_eq!(
        board.update(CardId(1), &base, draft("a2", "done"), ME, 3),
        Ok(true)
    );
    assert_eq!(lane_titles(&board, "done"), ["b", "a2"]);
    assert_eq!(board.card(CardId(1)).unwrap().history.len(), 2);
}

#[test]
fn deleted_ids_are_not_reused_even_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub/board.json");
    let mut board = board(&[("a", "todo"), ("b", "todo")]);
    board.delete(CardId(2)).unwrap();
    assert!(board.delete(CardId(2)).is_err());
    board.save(&path).unwrap();
    let mut loaded = Board::load(&path).unwrap();
    assert_eq!(loaded, board);
    assert_eq!(loaded.create(draft("c", "todo"), ME, 2), Ok(CardId(3)));
}

#[test]
fn the_file_is_private_and_a_missing_one_is_a_new_board() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(BOARD_FILE);
    assert_eq!(Board::load(&path), Ok(Board::default()));
    Board::default().save(&path).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn unreadable_newer_and_inconsistent_files_are_errors_not_empty_boards() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(BOARD_FILE);
    let newer = r#"{"version":2,"whatever":[]}"#;
    let lost_lane = r#"{"version":1,"next_id":2,"lanes":[],"labels":[],
        "cards":[{"id":1,"title":"a","lane":"todo"}]}"#;
    for (text, says) in [
        ("{", "EOF"),
        (newer, "another Stronghold version"),
        (lost_lane, "B-1"),
    ] {
        std::fs::write(&path, text).unwrap();
        let error = Board::load(&path).unwrap_err();
        assert!(error.contains(says), "{error}");
    }
}

fn agent(name: &str) -> Actor {
    Actor::Agent {
        name: Some(name.into()),
        terminal: Some("term_1".into()),
    }
}

#[test]
fn an_edit_keeps_what_an_agent_changed_while_the_editor_was_open() {
    let mut board = board(&[("a", "todo")]);
    let base = CardDraft::from(board.card(CardId(1)).unwrap());
    board
        .move_with_note(CardId(1), "in_progress", None, agent("Ulf Lanewright"), 2)
        .unwrap();
    let mut edit = base.clone();
    edit.title = "a2".into();
    assert_eq!(board.update(CardId(1), &base, edit, ME, 3), Ok(true));
    let card = board.card(CardId(1)).unwrap();
    assert_eq!(
        (card.title.as_str(), card.lane.as_str()),
        ("a2", "in_progress")
    );
    // Saving the same edit again, or moving it where the agent already did, changes nothing.
    let mut same = base.clone();
    same.lane = "in_progress".into();
    assert_eq!(board.update(CardId(1), &base, same, ME, 4), Ok(false));
    assert_eq!(board.card(CardId(1)).unwrap().history.len(), 2);
}

#[test]
fn agents_moves_carry_their_name_and_note_and_skip_their_own_lane() {
    let mut board = board(&[("a", "todo"), ("b", "done")]);
    let ulf = agent("Ulf Lanewright");
    assert_eq!(
        board.move_with_note(CardId(1), "todo", Some("again"), ulf.clone(), 2),
        Ok(false)
    );
    assert!(
        board
            .move_with_note(CardId(9), "done", None, ulf.clone(), 2)
            .is_err()
    );
    let long = "x".repeat(MAX_NOTE_CHARS + 1);
    assert!(
        board
            .move_with_note(CardId(1), "done", Some(&long), ulf.clone(), 2)
            .is_err()
    );
    assert_eq!(
        board.move_with_note(
            CardId(1),
            "done",
            Some("  PR #12 merged \n"),
            ulf.clone(),
            3
        ),
        Ok(true)
    );
    assert_eq!(lane_titles(&board, "done"), ["b", "a"]);
    let last = board.card(CardId(1)).unwrap().history.last().unwrap();
    assert_eq!(last.by, ulf);
    assert_eq!(
        last.what,
        Change::Moved {
            from: "todo".into(),
            to: "done".into(),
            note: Some("PR #12 merged".into()),
        }
    );
    board
        .move_with_note(CardId(1), "todo", Some("  "), Actor::King, 4)
        .unwrap();
    let last = board.card(CardId(1)).unwrap().history.last().unwrap();
    assert!(matches!(last.what, Change::Moved { note: None, .. }));
}

#[test]
fn lanes_are_found_by_id_or_name() {
    let board = Board::default();
    for text in ["todo", "To do", " to DO "] {
        assert_eq!(board.find_lane(text).map(|l| l.id.as_str()), Some("todo"));
    }
    assert_eq!(board.find_lane("in progress").unwrap().id, "in_progress");
    assert!(board.find_lane("doing").is_none());
}

#[test]
fn who_made_a_card_is_saved_and_older_files_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(BOARD_FILE);
    let mut board = Board::default();
    let ulf = agent("Ulf Lanewright");
    for by in [ME, Actor::King, ulf.clone()] {
        board.create(draft("a", "backlog"), by, 1).unwrap();
    }
    let makers: Vec<_> = board
        .cards()
        .iter()
        .map(|c| c.created_by().unwrap().name())
        .collect();
    assert_eq!(
        makers,
        [
            crate::user::name(),
            "the King".into(),
            "Ulf Lanewright".into()
        ]
    );
    let unknown = Actor::Agent {
        name: None,
        terminal: None,
    };
    assert_eq!(unknown.name(), "an agent");
    board.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(r#""by": "king""#), "{text}");
    assert!(text.contains(r#""name": "Ulf Lanewright""#), "{text}");
    assert_eq!(Board::load(&path), Ok(board));
    // Step 1 saved only the user, and moves without a note.
    let older = r#"{"version":1,"next_id":2,"lanes":[{"id":"todo","name":"To do"}],"labels":[],
        "cards":[{"id":1,"title":"a","lane":"todo","history":[
            {"at_ms":1,"by":"user","change":"created","lane":"todo"},
            {"at_ms":2,"by":"user","change":"moved","from":"todo","to":"todo"}]}]}"#;
    std::fs::write(&path, older).unwrap();
    let loaded = Board::load(&path).unwrap();
    let card = loaded.card(CardId(1)).unwrap();
    assert_eq!(card.created_by(), Some(&ME));
    assert!(matches!(
        card.history[1].what,
        Change::Moved { note: None, .. }
    ));
}

fn owner(name: &str, terminal: &str) -> Owner {
    Owner {
        name: name.into(),
        terminal: Some(terminal.into()),
    }
}

#[test]
fn owners_are_assigned_with_history_and_a_new_terminal_is_quietly_kept() {
    let mut board = board(&[("a", "todo")]);
    let id = CardId(1);
    let ulf = owner(" Ulf Lanewright ", "term_1");
    assert_eq!(
        board.assign(id, Some(ulf.clone()), agent("Ulf"), 2),
        Ok(true)
    );
    assert_eq!(board.assign(id, Some(ulf.clone()), ME, 3), Ok(false));
    let card = board.card(id).unwrap();
    assert_eq!(card.owner, Some(owner("Ulf Lanewright", "term_1")));
    // Raised with a new terminal: the same owner, and no history line.
    let raised = owner("Ulf Lanewright", "term_2");
    assert_eq!(board.assign(id, Some(raised.clone()), ME, 4), Ok(true));
    let no_terminal = Owner {
        terminal: None,
        ..raised.clone()
    };
    assert_eq!(board.assign(id, Some(no_terminal), ME, 5), Ok(false));
    assert_eq!(board.card(id).unwrap().owner, Some(raised));
    assert_eq!(
        board.assign(id, Some(owner("Solveig Threadloom", "term_3")), ME, 6),
        Ok(true)
    );
    assert_eq!(board.assign(id, None, ME, 7), Ok(true));
    assert_eq!(board.assign(id, None, ME, 8), Ok(false));
    let changes: Vec<_> = board.card(id).unwrap().history[1..]
        .iter()
        .map(|e| (e.at_ms, e.what.clone()))
        .collect();
    let assigned = |from: Option<&str>, to: Option<&str>| Change::Assigned {
        from: from.map(str::to_owned),
        to: to.map(str::to_owned),
    };
    assert_eq!(
        changes,
        [
            (2, assigned(None, Some("Ulf Lanewright"))),
            (
                6,
                assigned(Some("Ulf Lanewright"), Some("Solveig Threadloom"))
            ),
            (7, assigned(Some("Solveig Threadloom"), None)),
        ]
    );
    let blank = owner("  ", "term_1");
    assert!(board.assign(id, Some(blank), ME, 9).is_err());
    let long = owner(&"x".repeat(MAX_OWNER_CHARS + 1), "term_1");
    assert!(board.assign(id, Some(long), ME, 9).is_err());
    assert!(board.assign(CardId(9), None, ME, 9).is_err());
}

#[test]
fn owners_are_saved_and_changes_from_a_newer_stronghold_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(BOARD_FILE);
    let mut board = board(&[("a", "todo")]);
    board
        .assign(CardId(1), Some(owner("Ulf", "term_1")), ME, 2)
        .unwrap();
    board.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(r#""change": "assigned""#), "{text}");
    assert_eq!(Board::load(&path), Ok(board));
    let newer = r#"{"version":1,"next_id":2,"lanes":[{"id":"todo","name":"To do"}],"labels":[],
        "cards":[{"id":1,"title":"a","lane":"todo","history":[
            {"at_ms":1,"by":"user","change":"created","lane":"todo"},
            {"at_ms":2,"by":"king","change":"split","into":["B-2","B-3"]}]}]}"#;
    std::fs::write(&path, newer).unwrap();
    let loaded = Board::load(&path).unwrap();
    let card = loaded.card(CardId(1)).unwrap();
    assert_eq!(card.owner, None);
    assert_eq!(card.history[1].what, Change::Unknown);
}
