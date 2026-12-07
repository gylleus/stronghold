//! The Board's state in the app: the only writer of `board.json`. The user's changes come from
//! the Board view, agents' through the control API.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eframe::egui;
use serde_json::{Value, json};

use super::StrongholdApp;
use crate::board::request::{BoardChange, BoardRequest};
use crate::board::{Actor, Board, Card, CardDraft};
use crate::control::protocol::{ControlError, ErrorCode};
use crate::control::server::now_ms;
use crate::model::NO_REPO;
use crate::ui::board::{Action, BoardView};

pub(super) struct AppBoard {
    pub view: BoardView,
    /// The error when the saved board couldn't be read; nothing is saved over it.
    board: Result<Board, String>,
    path: PathBuf,
    save_error: Option<String>,
}

impl AppBoard {
    pub fn start() -> Self {
        Self::load(Board::default_path())
    }

    fn load(path: PathBuf) -> Self {
        let board = Board::load(&path);
        if let Err(e) = &board {
            log::warn!("board: {e}");
        }
        Self {
            view: BoardView::default(),
            board,
            path,
            save_error: None,
        }
    }

    fn apply(&mut self, action: Action, now_ms: i64) {
        let Ok(board) = &mut self.board else { return };
        let by = Actor::User;
        let changed = match action {
            Action::Create(draft) => board.create(draft, by, now_ms).map(|_| true),
            Action::Update { card, base, draft } => board.update(card, &base, draft, by, now_ms),
            Action::Move { card, lane, before } => board.move_card(card, &lane, before, by, now_ms),
            Action::Delete(id) => board.delete(id).map(|()| true),
        };
        match changed {
            Ok(true) => self.save_error = save(board, &self.path),
            Ok(false) => {}
            Err(e) => log::warn!("board: {e}"),
        }
    }

    /// An agent's change, made `by` it. The reply names the card and its lane, and carries
    /// `save_error` when the change couldn't be saved.
    fn agent_change(
        &mut self,
        change: BoardChange,
        by: Actor,
        now_ms: i64,
    ) -> Result<Value, ControlError> {
        let board = self.board.as_mut().map_err(|e| {
            ControlError::new(
                ErrorCode::Unavailable,
                format!(
                    "{{user}}'s Board can't be read, so nothing can change it until they fix \
                     the file: {e}"
                ),
            )
        })?;
        let lane_of = |board: &Board, text: &str| {
            board.find_lane(text).map(|l| l.id.clone()).ok_or_else(|| {
                let known: Vec<_> = board.lanes().iter().map(|l| l.id.as_str()).collect();
                ControlError::invalid_params(format!(
                    "there is no lane {text:?}; lanes: {}",
                    known.join(", ")
                ))
            })
        };
        let mut reply = match change {
            BoardChange::Create {
                title,
                description,
                lane,
                labels,
                tags,
            } => {
                let lane = match lane {
                    Some(lane) => lane_of(board, &lane)?,
                    None => board
                        .lanes()
                        .first()
                        .map(|l| l.id.clone())
                        .ok_or_else(|| ControlError::failed("the Board has no lanes"))?,
                };
                let draft = CardDraft {
                    title,
                    description,
                    lane,
                    labels,
                    tags,
                };
                let id = board
                    .create(draft, by, now_ms)
                    .map_err(ControlError::invalid_params)?;
                json!({ "created": true, "card": card_json(board, id) })
            }
            BoardChange::Move { card, lane, note } => {
                let lane = lane_of(board, &lane)?;
                let from = board
                    .card(card)
                    .map(|c| c.lane.clone())
                    .ok_or_else(|| ControlError::not_found(format!("there is no card {card}")))?;
                let moved = board
                    .move_with_note(card, &lane, note.as_deref(), by, now_ms)
                    .map_err(ControlError::invalid_params)?;
                json!({
                    "moved": moved,
                    "from": from,
                    "from_name": board.lane(&from).map(|l| l.name.clone()),
                    "card": card_json(board, card),
                })
            }
        };
        let changed = reply["created"] == true || reply["moved"] == true;
        if changed {
            self.save_error = save(board, &self.path);
            reply["save_error"] = json!(self.save_error);
        }
        Ok(reply)
    }
}

/// Saves `board`; the error, if any.
fn save(board: &Board, path: &Path) -> Option<String> {
    board.save(path).err().map(|e| e.to_string())
}

fn card_json(board: &Board, id: crate::board::CardId) -> Value {
    let Some(card) = board.card(id) else {
        return Value::Null;
    };
    let Card {
        title,
        lane,
        labels,
        tags,
        ..
    } = card;
    json!({
        "id": id.to_string(),
        "title": title,
        "lane": lane,
        "lane_name": board.lane(lane).map(|l| l.name.clone()),
        "labels": labels,
        "tags": tags,
    })
}

impl StrongholdApp {
    /// The control API's `board_create_card` and `board_move_card`, made as the King or as the
    /// calling agent (by its label, when Stronghold can tell who called).
    pub(super) fn control_board(&mut self, request: BoardRequest) -> Result<Value, ControlError> {
        let by = if request.king {
            Actor::King
        } else {
            let node = self.caller(&request.origin);
            Actor::Agent {
                name: node
                    .and_then(|n| crate::model::label::display_label(&n.label))
                    .map(str::to_owned),
                terminal: node
                    .and_then(|n| n.terminal_handle.clone())
                    .or_else(|| request.origin.terminal_handle.clone()),
            }
        };
        self.board.agent_change(request.change, by, now_ms())
    }

    pub(super) fn board_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let repos: BTreeSet<String> = match &self.snapshot {
            Some(snapshot) => {
                let repos = self.sidebar_cache.repos(snapshot).keys();
                repos.filter(|r| *r != NO_REPO).cloned().collect()
            }
            None => BTreeSet::new(),
        };
        let board = &mut self.board;
        let action = board.view.show(
            ui,
            board.board.as_ref().map_err(String::as_str),
            &repos,
            board.save_error.as_deref(),
        );
        if let Some(action) = action {
            board.apply(action, now_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{BOARD_FILE, CardDraft, CardId};

    fn create(title: &str) -> Action {
        Action::Create(CardDraft {
            title: title.into(),
            lane: "todo".into(),
            ..Default::default()
        })
    }

    #[test]
    fn changes_are_saved_as_they_happen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        app.apply(create("a"), 1);
        app.apply(
            Action::Move {
                card: CardId(1),
                lane: "done".into(),
                before: None,
            },
            2,
        );
        let saved = Board::load(&path).unwrap();
        assert_eq!(saved.card(CardId(1)).unwrap().lane, "done");
        assert_eq!(Ok(saved), app.board);
        app.apply(Action::Delete(CardId(1)), 3);
        assert!(Board::load(&path).unwrap().cards().is_empty());
    }

    #[test]
    fn an_unreadable_board_is_never_saved_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        std::fs::write(&path, "not json").unwrap();
        let mut app = AppBoard::load(path.clone());
        app.apply(create("a"), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
    }

    fn ulf() -> Actor {
        Actor::Agent {
            name: Some("Ulf Lanewright".into()),
            terminal: Some("term_ulf".into()),
        }
    }

    fn agent_create(lane: Option<&str>) -> BoardChange {
        BoardChange::Create {
            title: "Follow-up".into(),
            description: "Found while fixing B-1.".into(),
            lane: lane.map(str::to_owned),
            labels: BTreeSet::new(),
            tags: BTreeSet::from(["stronghold".to_owned()]),
        }
    }

    #[test]
    fn agents_cards_land_in_backlog_or_the_lane_they_name_and_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        let reply = app.agent_change(agent_create(None), ulf(), 1).unwrap();
        assert_eq!(reply["card"]["id"], "B-1");
        assert_eq!(reply["card"]["lane_name"], "Backlog");
        assert_eq!(reply["save_error"], Value::Null);
        let reply = app
            .agent_change(agent_create(Some("In review")), Actor::King, 2)
            .unwrap();
        assert_eq!(reply["card"]["lane"], "in_review");
        let error = app
            .agent_change(agent_create(Some("doing")), ulf(), 3)
            .unwrap_err();
        assert!(error.message.contains("backlog, todo"), "{}", error.message);
        let saved = Board::load(&path).unwrap();
        assert_eq!(saved.cards().len(), 2);
        assert_eq!(saved.card(CardId(1)).unwrap().created_by(), Some(&ulf()));
        assert_eq!(
            saved.card(CardId(2)).unwrap().created_by(),
            Some(&Actor::King)
        );
    }

    #[test]
    fn agents_move_cards_with_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        app.apply(create("a"), 1);
        let to_done = |lane: &str| BoardChange::Move {
            card: CardId(1),
            lane: lane.into(),
            note: Some("PR merged".into()),
        };
        let reply = app.agent_change(to_done("done"), ulf(), 2).unwrap();
        assert_eq!(reply["moved"], true);
        assert_eq!(reply["from_name"], "To do");
        assert_eq!(reply["card"]["lane_name"], "Done");
        let again = app.agent_change(to_done("Done"), ulf(), 3).unwrap();
        assert_eq!(again["moved"], false);
        let saved = Board::load(&path).unwrap();
        let history = &saved.card(CardId(1)).unwrap().history;
        assert_eq!(history.len(), 2);
        assert_eq!(history[1].by, ulf());
        let missing = BoardChange::Move {
            card: CardId(9),
            lane: "done".into(),
            note: None,
        };
        let error = app.agent_change(missing, ulf(), 4).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
    }

    #[test]
    fn agents_cant_change_an_unreadable_board() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        std::fs::write(&path, "not json").unwrap();
        let mut app = AppBoard::load(path.clone());
        let error = app.agent_change(agent_create(None), ulf(), 1).unwrap_err();
        assert_eq!(error.code, ErrorCode::Unavailable);
        assert!(
            error.message.contains("until they fix the file"),
            "{}",
            error.message
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
    }

    #[test]
    fn a_failed_save_is_kept_until_one_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        std::fs::create_dir(&path).unwrap();
        app.apply(create("a"), 1);
        assert!(app.save_error.is_some());
        std::fs::remove_dir(&path).unwrap();
        app.apply(create("b"), 2);
        assert_eq!(app.save_error, None);
        assert_eq!(Board::load(&path).unwrap().cards().len(), 2);
    }
}
