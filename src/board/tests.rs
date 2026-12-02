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
    assert!(board.update(CardId(1), draft("", "todo"), ME, 2).is_err());
    assert!(board.update(CardId(9), draft("y", "todo"), ME, 2).is_err());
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
            to: "done".into()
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
    assert_eq!(
        board.update(CardId(1), draft("a", "todo"), ME, 2),
        Ok(false)
    );
    assert_eq!(
        board.update(CardId(1), draft("a2", "done"), ME, 3),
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
