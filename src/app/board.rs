//! The Board's state in the app: the only writer of `board.json`. The user's changes come from
//! the Board view, agents' through the control API.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eframe::egui;
use serde_json::{Value, json};

use super::StrongholdApp;
use crate::attention::navigation::{Destination, owner_destination};
use crate::board::request::{BoardChange, BoardRequest};
use crate::board::{Actor, Board, Card, CardDraft, CardId, Owner};
use crate::control::protocol::{ControlError, ErrorCode};
use crate::control::server::now_ms;
use crate::graveyard::watch::Plot;
use crate::model::label::display_label;
use crate::model::{ClanSnapshot, NO_REPO, NodeKind};
use crate::ui::board::{Action, BoardView, Roster};

mod comments;
use comments::{Comments, Done};

pub(super) struct AppBoard {
    pub view: BoardView,
    /// The error when the saved board couldn't be read; nothing is saved over it.
    board: Result<Board, String>,
    path: PathBuf,
    save_error: Option<String>,
    /// The open card's thread, and comments being saved.
    comments: Comments,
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
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        Self {
            view: BoardView::default(),
            board,
            path,
            save_error: None,
            comments: Comments::start(dir),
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
            Action::Assign { card, owner } => board.assign(card, owner, by, now_ms),
            // The app opens the dwarf or file, and saves comments; the board doesn't change.
            Action::OpenOwner(_) | Action::OpenFile(_) | Action::Comment { .. } => Ok(false),
        };
        match changed {
            Ok(true) => self.save_error = save(board, &self.path),
            Ok(false) => {}
            Err(e) => log::warn!("board: {e}"),
        }
    }

    /// An agent's change, made `by` it; `owner` is the dwarf a create or claim makes owner,
    /// already found in the clan. The reply names the card, its lane and owner, and carries
    /// `save_error` when the change couldn't be saved.
    fn agent_change(
        &mut self,
        change: BoardChange,
        by: Actor,
        owner: Option<Owner>,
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
        let (mut reply, changed) = match change {
            BoardChange::Create {
                title,
                description,
                lane,
                labels,
                tags,
                owner: _,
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
                let owner = owner
                    .map(Owner::checked)
                    .transpose()
                    .map_err(ControlError::invalid_params)?;
                let id = board
                    .create(draft, by.clone(), now_ms)
                    .map_err(ControlError::invalid_params)?;
                if owner.is_some() {
                    board
                        .assign(id, owner, by, now_ms)
                        .map_err(ControlError::invalid_params)?;
                }
                (
                    json!({ "created": true, "card": card_json(board, id) }),
                    true,
                )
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
                let reply = json!({
                    "moved": moved,
                    "from": from,
                    "from_name": board.lane(&from).map(|l| l.name.clone()),
                    "card": card_json(board, card),
                });
                (reply, moved)
            }
            BoardChange::Note { card, text } => {
                board
                    .card(card)
                    .ok_or_else(|| ControlError::not_found(format!("there is no card {card}")))?;
                let Actor::Agent {
                    terminal: Some(handle),
                    ..
                } = &by
                else {
                    return Err(ControlError::invalid_params(
                        "only a dwarf leaves a note on a card, and Stronghold couldn't tell which \
                         dwarf called",
                    ));
                };
                let dir = self.path.parent().unwrap_or(Path::new("."));
                let note = crate::messages::Store::new(dir)
                    .card_note(&card.to_string(), &format!("term:{handle}"), &text, now_ms)
                    .map_err(|e| ControlError::failed(format!("the note wasn't saved: {e}")))?;
                let reply = json!({
                    "noted": true,
                    "message": note.id,
                    "card": card_json(board, card),
                });
                (reply, false)
            }
            BoardChange::Claim { card, owner: _ } => {
                let owner = owner.ok_or_else(|| ControlError::failed("no owner to make"))?;
                let from = board
                    .card(card)
                    .ok_or_else(|| ControlError::not_found(format!("there is no card {card}")))?
                    .owner
                    .as_ref()
                    .map(|o| o.name.clone());
                let named = from.as_deref() != Some(owner.name.trim());
                let changed = board
                    .assign(card, Some(owner), by, now_ms)
                    .map_err(ControlError::invalid_params)?;
                let reply = json!({
                    "assigned": named,
                    "from": from.filter(|_| named),
                    "card": card_json(board, card),
                });
                (reply, changed)
            }
        };
        if changed {
            self.save_error = save(board, &self.path);
            reply["save_error"] = json!(self.save_error);
        }
        Ok(reply)
    }
}

impl AppBoard {
    /// Keeps each owner's terminal current: a dwarf raised or summoned into a new terminal is
    /// found by name, and its card keeps the new terminal. No history line; saved when changed.
    fn follow_owners(&mut self, snapshot: Option<&ClanSnapshot>, plot: &Plot, now_ms: i64) {
        let Ok(board) = &mut self.board else { return };
        let moved: Vec<(CardId, Owner)> = board
            .cards()
            .iter()
            .filter_map(|card| {
                let owner = card.owner.as_ref()?;
                let terminal = owner.terminal.as_deref();
                let Destination::Live(id) =
                    owner_destination(snapshot, plot, &owner.name, terminal)
                else {
                    return None;
                };
                let node = snapshot?.nodes.iter().find(|n| n.id == id)?;
                let now = node.terminal_handle.clone()?;
                (Some(now.as_str()) != terminal).then(|| {
                    let owner = Owner {
                        terminal: Some(now),
                        ..owner.clone()
                    };
                    (card.id, owner)
                })
            })
            .collect();
        let mut changed = false;
        for (card, owner) in moved {
            changed |= board
                .assign(card, Some(owner), Actor::User, now_ms)
                .unwrap_or(false);
        }
        if changed {
            self.save_error = save(board, &self.path);
        }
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
        owner,
        ..
    } = card;
    json!({
        "id": id.to_string(),
        "title": title,
        "lane": lane,
        "lane_name": board.lane(lane).map(|l| l.name.clone()),
        "labels": labels,
        "tags": tags,
        "owner": owner,
    })
}

/// The dwarf `text` names, as a card's owner: a live one by terminal handle, node id or name;
/// else, by name, one that isn't running yet, such as a dwarf the King is starting.
fn named_owner(snapshot: Option<&ClanSnapshot>, text: &str) -> Result<Owner, ControlError> {
    let nodes = || {
        snapshot
            .into_iter()
            .flat_map(|s| &s.nodes)
            .filter(|n| n.live && !matches!(n.kind, NodeKind::King | NodeKind::Subagent))
    };
    let found = nodes()
        .find(|n| n.terminal_handle.as_deref() == Some(text) || n.id.as_str() == text)
        .or_else(|| {
            nodes().find(|n| display_label(&n.label).is_some_and(|l| l.eq_ignore_ascii_case(text)))
        });
    if let Some(node) = found {
        return Owner::of(node).ok_or_else(|| {
            ControlError::invalid_params(format!(
                "{text} has no name yet, so it can't own a card; name it by its label once it has one"
            ))
        });
    }
    if display_label(text).is_none() || text.contains(':') {
        return Err(ControlError::not_found(format!(
            "no live dwarf is {text}; name a dwarf by its label or terminal handle"
        )));
    }
    Ok(Owner {
        name: text.to_owned(),
        terminal: None,
    })
}

/// Who a claim or a create makes owner, as `caller` asked. Only the King names another dwarf;
/// a dwarf may name only itself.
fn claimed_owner(
    snapshot: Option<&ClanSnapshot>,
    change: &BoardChange,
    king: bool,
    caller: Option<Owner>,
) -> Result<Option<Owner>, ControlError> {
    let (named, claim) = match change {
        BoardChange::Create { owner, .. } => (owner.as_deref(), false),
        BoardChange::Claim { owner, .. } => (owner.as_deref(), true),
        BoardChange::Move { .. } | BoardChange::Note { .. } => return Ok(None),
    };
    let owner = match (named, king) {
        (Some(text), _) => named_owner(snapshot, text)?,
        (None, _) if !claim => return Ok(None),
        (None, true) => {
            return Err(ControlError::invalid_params(
                "the King isn't a card's owner; name the dwarf with owner",
            ));
        }
        (None, false) => caller.clone().ok_or_else(|| {
            ControlError::failed(
                "Stronghold couldn't tell which dwarf called, so it can't make you the owner; \
                 ask {user} to assign the card",
            )
        })?,
    };
    let is_caller = caller.is_some_and(|me| {
        me.name.eq_ignore_ascii_case(&owner.name)
            || (me.terminal.is_some() && me.terminal == owner.terminal)
    });
    if !king && !is_caller {
        return Err(ControlError::invalid_params(
            "only the King names another dwarf as owner; leave owner out to claim the card \
             yourself",
        ));
    }
    Ok(Some(owner))
}

impl StrongholdApp {
    /// The control API's `board_create_card`, `board_move_card` and `board_claim_card`, made as
    /// the King or as the calling agent (by its label, when Stronghold can tell who called).
    pub(super) fn control_board(&mut self, request: BoardRequest) -> Result<Value, ControlError> {
        let node = self.caller(&request.origin);
        let name = node
            .and_then(|n| display_label(&n.label))
            .map(str::to_owned);
        let terminal = node
            .and_then(|n| n.terminal_handle.clone())
            .or_else(|| request.origin.terminal_handle.clone());
        let caller = name.clone().map(|name| Owner {
            name,
            terminal: terminal.clone(),
        });
        let by = if request.king {
            Actor::King
        } else {
            Actor::Agent { name, terminal }
        };
        let owner = claimed_owner(
            self.snapshot.as_ref(),
            &request.change,
            request.king,
            caller,
        )?;
        self.board.agent_change(request.change, by, owner, now_ms())
    }

    pub(super) fn board_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let repos: BTreeSet<String> = match &self.snapshot {
            Some(snapshot) => {
                let repos = self.sidebar_cache.repos(snapshot).keys();
                repos.filter(|r| *r != NO_REPO).cloned().collect()
            }
            None => BTreeSet::new(),
        };
        let plot = self.graveyard.poll().clone();
        let board = &mut self.board;
        board.follow_owners(self.snapshot.as_ref(), &plot, now_ms);
        let roster = Roster::new(self.snapshot.as_ref(), &plot);
        let open = board.view.open_card();
        for done in board.comments.poll(open, now_ms) {
            if let Done::Failed { card, draft, error } = done {
                board.view.comment_failed(card, draft, error);
            }
        }
        let open_card = open
            .zip(board.board.as_ref().ok())
            .and_then(|(id, b)| b.card(id));
        let thread = match (&board.comments.read, open_card) {
            (Some((_, read)), Some(card)) => comments::thread(read, card, &roster),
            (None, Some(card)) => comments::thread(&Default::default(), card, &roster),
            _ => Vec::new(),
        };
        let action = board.view.show(
            ui,
            board.board.as_ref().map_err(String::as_str),
            &repos,
            board.save_error.as_deref(),
            &roster,
            &thread,
        );
        match action {
            Some(Action::OpenOwner(owner)) => {
                let to = owner_destination(
                    self.snapshot.as_ref(),
                    &plot,
                    &owner.name,
                    owner.terminal.as_deref(),
                );
                self.open_dwarf_at(to);
            }
            Some(Action::OpenFile(path)) => {
                let at = crate::file_paths::Location { path, line: None };
                crate::ui::file_viewer::request_open(ui.ctx(), at);
            }
            Some(Action::Comment { card, draft }) => board.comments.comment(card, draft, now_ms),
            Some(action) => board.apply(action, now_ms),
            None => {}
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
            owner: None,
        }
    }

    #[test]
    fn agents_cards_land_in_backlog_or_the_lane_they_name_and_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        let reply = app
            .agent_change(agent_create(None), ulf(), None, 1)
            .unwrap();
        assert_eq!(reply["card"]["id"], "B-1");
        assert_eq!(reply["card"]["lane_name"], "Backlog");
        assert_eq!(reply["save_error"], Value::Null);
        let reply = app
            .agent_change(agent_create(Some("In review")), Actor::King, None, 2)
            .unwrap();
        assert_eq!(reply["card"]["lane"], "in_review");
        let error = app
            .agent_change(agent_create(Some("doing")), ulf(), None, 3)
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
        let reply = app.agent_change(to_done("done"), ulf(), None, 2).unwrap();
        assert_eq!(reply["moved"], true);
        assert_eq!(reply["from_name"], "To do");
        assert_eq!(reply["card"]["lane_name"], "Done");
        let again = app.agent_change(to_done("Done"), ulf(), None, 3).unwrap();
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
        let error = app.agent_change(missing, ulf(), None, 4).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
    }

    #[test]
    fn a_dwarf_s_note_goes_on_the_card_s_thread_and_moves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        app.apply(create("a"), 1);
        let note = |card: u64| BoardChange::Note {
            card: CardId(card),
            text: "Found the cause in render.rs".into(),
        };
        let reply = app.agent_change(note(1), ulf(), None, 2).unwrap();
        assert_eq!(reply["noted"], true);
        let snapshot = crate::messages::Store::new(dir.path()).read().unwrap();
        let thread = snapshot.card_thread("B-1");
        let [saved] = &thread[..] else {
            panic!("{thread:?}")
        };
        assert_eq!(saved.from, "term:term_ulf");
        assert_eq!(saved.text, "Found the cause in render.rs");
        let card = Board::load(&path).unwrap();
        assert_eq!(card.card(CardId(1)).unwrap().history.len(), 1, "no move");
        let king = app.agent_change(note(1), Actor::King, None, 3).unwrap_err();
        assert!(king.message.contains("only a dwarf"), "{}", king.message);
        let missing = app.agent_change(note(9), ulf(), None, 3).unwrap_err();
        assert_eq!(missing.code, ErrorCode::NotFound);
    }

    #[test]
    fn agents_cant_change_an_unreadable_board() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        std::fs::write(&path, "not json").unwrap();
        let mut app = AppBoard::load(path.clone());
        let error = app
            .agent_change(agent_create(None), ulf(), None, 1)
            .unwrap_err();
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

    fn clan() -> ClanSnapshot {
        let mut clan = ClanSnapshot::default();
        for (handle, label, kind) in [
            ("term_ulf", "Ulf Lanewright", NodeKind::Terminal),
            ("term_sol", "Solveig Threadloom", NodeKind::Coordinator),
            ("term_new", "term_new", NodeKind::Terminal),
            ("term_sub", "Helper", NodeKind::Subagent),
        ] {
            clan.nodes.push(crate::model::Node {
                id: crate::model::NodeId::terminal(handle),
                kind,
                label: label.into(),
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
                state: crate::model::NodeState::Working,
                worker_state: None,
                dispatch_status: None,
                worker_terminal_state: None,
                released_at_ms: None,
                parked_at_ms: None,
            });
        }
        clan
    }

    fn owner(name: &str, terminal: Option<&str>) -> Owner {
        Owner {
            name: name.into(),
            terminal: terminal.map(str::to_owned),
        }
    }

    #[test]
    fn owners_are_named_by_terminal_id_or_name_or_are_yet_to_start() {
        let clan = clan();
        let ulf = owner("Ulf Lanewright", Some("term_ulf"));
        for text in ["term_ulf", "term:term_ulf", "ulf lanewright"] {
            assert_eq!(named_owner(Some(&clan), text), Ok(ulf.clone()), "{text}");
        }
        let starting = named_owner(Some(&clan), "Brokk Ironmantle");
        assert_eq!(starting, Ok(owner("Brokk Ironmantle", None)));
        for text in ["term_gone", "term:term_gone", "term_new", "term:term_sub"] {
            assert!(named_owner(Some(&clan), text).is_err(), "{text}");
        }
        // A subagent never owns a card; its name could be a dwarf still starting.
        assert_eq!(
            named_owner(Some(&clan), "Helper"),
            Ok(owner("Helper", None))
        );
    }

    #[test]
    fn dwarves_claim_cards_for_themselves_and_only_the_king_names_others() {
        let clan = clan();
        let ulf = owner("Ulf Lanewright", Some("term_ulf"));
        let claim = |owner: Option<&str>| BoardChange::Claim {
            card: CardId(1),
            owner: owner.map(str::to_owned),
        };
        let me = Some(ulf.clone());
        let mine = claimed_owner(Some(&clan), &claim(None), false, me.clone());
        assert_eq!(mine, Ok(Some(ulf.clone())));
        let by_name = claimed_owner(Some(&clan), &claim(Some("term_ulf")), false, me.clone());
        assert_eq!(by_name, Ok(Some(ulf.clone())));
        let other = claimed_owner(Some(&clan), &claim(Some("term_sol")), false, me.clone());
        assert!(other.unwrap_err().message.contains("only the King"));
        let unknown = claimed_owner(Some(&clan), &claim(None), false, None);
        assert!(unknown.unwrap_err().message.contains("couldn't tell"));
        let king = claimed_owner(Some(&clan), &claim(Some("term_sol")), true, None);
        assert_eq!(
            king,
            Ok(Some(owner("Solveig Threadloom", Some("term_sol"))))
        );
        let king_alone = claimed_owner(Some(&clan), &claim(None), true, None);
        assert!(king_alone.is_err());
        let create = agent_create(None);
        assert_eq!(claimed_owner(Some(&clan), &create, false, me), Ok(None));
    }

    #[test]
    fn claims_and_creates_set_the_owner_and_say_who_had_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        let ulf = owner("Ulf Lanewright", Some("term_ulf"));
        let BoardChange::Create {
            title,
            description,
            labels,
            tags,
            ..
        } = agent_create(None)
        else {
            unreachable!()
        };
        let create = BoardChange::Create {
            title,
            description,
            lane: Some("todo".into()),
            labels,
            tags,
            owner: Some("Ulf Lanewright".into()),
        };
        let reply = app
            .agent_change(create, Actor::King, Some(ulf.clone()), 1)
            .unwrap();
        assert_eq!(reply["card"]["owner"]["name"], "Ulf Lanewright");
        let claim = BoardChange::Claim {
            card: CardId(1),
            owner: None,
        };
        let solveig = owner("Solveig Threadloom", Some("term_sol"));
        let reply = app
            .agent_change(
                claim.clone(),
                ulf_actor_of(&solveig),
                Some(solveig.clone()),
                2,
            )
            .unwrap();
        assert_eq!(reply["assigned"], true);
        assert_eq!(reply["from"], "Ulf Lanewright");
        let again = app
            .agent_change(claim, ulf_actor_of(&solveig), Some(solveig), 3)
            .unwrap();
        assert_eq!(
            (again["assigned"].clone(), again["from"].clone()),
            (json!(false), Value::Null)
        );
        let saved = Board::load(&path).unwrap();
        let history = &saved.card(CardId(1)).unwrap().history;
        assert_eq!(history.len(), 3, "created, assigned, claimed: {history:?}");
        let missing = BoardChange::Claim {
            card: CardId(9),
            owner: None,
        };
        let error = app
            .agent_change(missing, Actor::King, Some(ulf), 4)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
    }

    fn ulf_actor_of(owner: &Owner) -> Actor {
        Actor::Agent {
            name: Some(owner.name.clone()),
            terminal: owner.terminal.clone(),
        }
    }

    #[test]
    fn a_raised_owner_s_new_terminal_is_kept_on_its_card() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOARD_FILE);
        let mut app = AppBoard::load(path.clone());
        app.apply(create("a"), 1);
        let old = owner("Ulf Lanewright", Some("term_old"));
        app.apply(
            Action::Assign {
                card: CardId(1),
                owner: Some(old),
            },
            2,
        );
        let clan = clan();
        let plot = Plot::default();
        app.follow_owners(Some(&clan), &plot, 3);
        let saved = Board::load(&path).unwrap();
        let card = saved.card(CardId(1)).unwrap();
        assert_eq!(card.owner, Some(owner("Ulf Lanewright", Some("term_ulf"))));
        assert_eq!(card.history.len(), 2, "no history line for a new terminal");
    }
}
