//! The Board's state in the app: the only writer of `board.json`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui;

use super::StrongholdApp;
use crate::board::{Actor, Board};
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
            Action::Update(id, draft) => board.update(id, draft, by, now_ms),
            Action::Move { card, lane, before } => board.move_card(card, &lane, before, by, now_ms),
            Action::Delete(id) => board.delete(id).map(|()| true),
        };
        match changed {
            Ok(true) => self.save_error = board.save(&self.path).err().map(|e| e.to_string()),
            Ok(false) => {}
            Err(e) => log::warn!("board: {e}"),
        }
    }
}

impl StrongholdApp {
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
