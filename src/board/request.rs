//! Agents' changes to the Board, as the control API carries them from `stronghold mcp` to the
//! app, which applies them (it is `board.json`'s only writer).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{CardId, MAX_NOTE_CHARS, MAX_OWNER_CHARS, MAX_TITLE_CHARS};
use crate::control::protocol::{ControlError, Params};
use crate::review::mark::Origin;

/// Longest description an agent may give a card.
pub const MAX_DESCRIPTION_CHARS: usize = 10_000;
/// Most labels, or most tags, an agent may give a card.
pub const MAX_TAGS: usize = 20;

pub const CREATE: &str = "board_create_card";
pub const MOVE: &str = "board_move_card";
pub const CLAIM: &str = "board_claim_card";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardRequest {
    pub change: BoardChange,
    /// The calling agent's Orca identity.
    pub origin: Origin,
    /// The King's chat called.
    pub king: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardChange {
    Create {
        title: String,
        description: String,
        /// A lane id or name; `None` is the first lane (Backlog).
        lane: Option<String>,
        labels: BTreeSet<String>,
        tags: BTreeSet<String>,
        /// The dwarf that will drive it, by name or terminal handle.
        owner: Option<String>,
    },
    Move {
        card: CardId,
        /// A lane id or name.
        lane: String,
        note: Option<String>,
    },
    /// A note on the card's thread from the calling dwarf: `board_move_card` with no lane.
    Note { card: CardId, text: String },
    /// Makes the caller the card's owner, or `owner` (a dwarf's name or terminal handle).
    Claim { card: CardId, owner: Option<String> },
}

impl BoardRequest {
    /// The control method that carries it.
    pub fn method(&self) -> &'static str {
        match self.change {
            BoardChange::Create { .. } => CREATE,
            BoardChange::Move { .. } | BoardChange::Note { .. } => MOVE,
            BoardChange::Claim { .. } => CLAIM,
        }
    }

    pub fn to_params(&self) -> Value {
        let mut params = match &self.change {
            BoardChange::Create {
                title,
                description,
                lane,
                labels,
                tags,
                owner,
            } => json!({
                "title": title,
                "description": description,
                "lane": lane,
                "labels": labels,
                "tags": tags,
                "owner": owner,
            }),
            BoardChange::Move { card, lane, note } => json!({
                "id": card.to_string(),
                "lane": lane,
                "note": note,
            }),
            BoardChange::Note { card, text } => json!({
                "id": card.to_string(),
                "note": text,
            }),
            BoardChange::Claim { card, owner } => json!({
                "id": card.to_string(),
                "owner": owner,
            }),
        };
        params["origin"] = json!(self.origin);
        params["king"] = json!(self.king);
        params
    }

    /// The request a control `method` carries; `None` for other methods.
    pub fn from_params(method: &str, params: &Value) -> Option<Result<Self, ControlError>> {
        let change = match method {
            CREATE => create(params),
            MOVE => move_card(params),
            CLAIM => claim(params),
            _ => return None,
        };
        Some(change.and_then(|change| {
            let origin = match params.get("origin") {
                None | Some(Value::Null) => Origin::default(),
                Some(o) => serde_json::from_value(o.clone()).map_err(|e| {
                    ControlError::invalid_params(format!("\"origin\" must be an object: {e}"))
                })?,
            };
            Ok(Self {
                change,
                origin,
                king: Params::new(params).bool("king")?.unwrap_or(false),
            })
        }))
    }
}

fn create(params: &Value) -> Result<BoardChange, ControlError> {
    let p = Params::new(params);
    let invalid = ControlError::invalid_params;
    let title = p.required_str("title")?.trim();
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(invalid(format!(
            "a title has at most {MAX_TITLE_CHARS} characters"
        )));
    }
    let description = p.str("description")?.unwrap_or_default().trim_end();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(invalid(format!(
            "a description has at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(BoardChange::Create {
        title: title.to_owned(),
        description: description.to_owned(),
        lane: p
            .str("lane")?
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned),
        labels: tags(&p, "labels")?,
        tags: tags(&p, "tags")?,
        owner: owner(&p)?,
    })
}

fn move_card(params: &Value) -> Result<BoardChange, ControlError> {
    let p = Params::new(params);
    let card = card_id(&p)?;
    let note = p.str("note")?.map(str::trim).filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS) {
        return Err(ControlError::invalid_params(format!(
            "a note has at most {MAX_NOTE_CHARS} characters"
        )));
    }
    let lane = p.str("lane")?.map(str::trim).filter(|l| !l.is_empty());
    match (lane, note) {
        (Some(lane), note) => Ok(BoardChange::Move {
            card,
            lane: lane.to_owned(),
            note: note.map(str::to_owned),
        }),
        (None, Some(text)) => Ok(BoardChange::Note {
            card,
            text: text.to_owned(),
        }),
        (None, None) => Err(ControlError::invalid_params(
            "give a lane to move the card, or a note to leave on it",
        )),
    }
}

fn claim(params: &Value) -> Result<BoardChange, ControlError> {
    let p = Params::new(params);
    Ok(BoardChange::Claim {
        card: card_id(&p)?,
        owner: owner(&p)?,
    })
}

/// The `id` argument: `B-12`, or just `12`.
fn card_id(p: &Params<'_>) -> Result<CardId, ControlError> {
    let card = p.required_str("id")?.trim();
    card.parse::<CardId>()
        .or_else(|e| card.parse().map(CardId).map_err(|_| e))
        .map_err(ControlError::invalid_params)
}

/// The `owner` argument, trimmed; `None` when it's missing or blank.
fn owner(p: &Params<'_>) -> Result<Option<String>, ControlError> {
    let owner = p.str("owner")?.map(str::trim).filter(|o| !o.is_empty());
    if owner.is_some_and(|o| o.chars().count() > MAX_OWNER_CHARS) {
        return Err(ControlError::invalid_params(format!(
            "an owner has at most {MAX_OWNER_CHARS} characters"
        )));
    }
    Ok(owner.map(str::to_owned))
}

/// Labels or tags as saved, at most [`MAX_TAGS`].
fn tags(p: &Params<'_>, key: &str) -> Result<BTreeSet<String>, ControlError> {
    let items: BTreeSet<String> = p
        .strings(key)?
        .unwrap_or_default()
        .iter()
        .filter_map(|t| super::tag(t))
        .collect();
    if items.len() > MAX_TAGS {
        return Err(ControlError::invalid_params(format!(
            "at most {MAX_TAGS} {key}"
        )));
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::commands::ControlCommand;

    #[test]
    fn requests_travel_to_the_app_unchanged() {
        let origin = Origin {
            terminal_handle: Some("term_ulf".into()),
            ..Default::default()
        };
        for change in [
            BoardChange::Create {
                title: "Fix it".into(),
                description: "Why".into(),
                lane: Some("To do".into()),
                labels: BTreeSet::from(["needs-qa".into()]),
                tags: BTreeSet::from(["stronghold".into()]),
                owner: Some("Ulf Lanewright".into()),
            },
            BoardChange::Move {
                card: CardId(12),
                lane: "done".into(),
                note: Some("merged".into()),
            },
            BoardChange::Note {
                card: CardId(12),
                text: "Found the cause in render.rs".into(),
            },
            BoardChange::Claim {
                card: CardId(12),
                owner: None,
            },
            BoardChange::Claim {
                card: CardId(4),
                owner: Some("term_ulf".into()),
            },
        ] {
            let request = BoardRequest {
                change,
                origin: origin.clone(),
                king: true,
            };
            let params = request.to_params();
            let parsed = ControlCommand::parse(request.method(), &params);
            assert_eq!(parsed, Some(Ok(ControlCommand::Board(request))));
        }
    }

    #[test]
    fn arguments_are_cleaned_and_checked() {
        let parsed = BoardRequest::from_params(
            CREATE,
            &serde_json::json!({"title": " a ", "lane": " ", "labels": "Needs QA", "tags": ["", "#X"], "owner": " "}),
        );
        let Some(Ok(BoardRequest {
            change:
                BoardChange::Create {
                    title,
                    lane,
                    labels,
                    tags,
                    owner: None,
                    ..
                },
            king: false,
            ..
        })) = parsed
        else {
            panic!("{parsed:?}")
        };
        assert_eq!((title.as_str(), lane), ("a", None));
        assert_eq!(labels, BTreeSet::from(["needs-qa".to_owned()]));
        assert_eq!(tags, BTreeSet::from(["x".to_owned()]));
        let many: Vec<String> = (0..=MAX_TAGS).map(|i| format!("t{i}")).collect();
        let long = "x".repeat(MAX_DESCRIPTION_CHARS + 1);
        let note = "x".repeat(MAX_NOTE_CHARS + 1);
        let name = "x".repeat(MAX_OWNER_CHARS + 1);
        for (method, params) in [
            (CREATE, serde_json::json!({"title": "a", "tags": many})),
            (
                CREATE,
                serde_json::json!({"title": "a", "description": long}),
            ),
            (
                MOVE,
                serde_json::json!({"id": "B-1", "lane": "done", "note": note}),
            ),
            (
                MOVE,
                serde_json::json!({"id": "B-1", "lane": "done", "origin": 3}),
            ),
            (CLAIM, serde_json::json!({"id": "card one"})),
            (MOVE, serde_json::json!({"id": "B-1", "lane": " "})),
            (CLAIM, serde_json::json!({"id": "B-1", "owner": name})),
        ] {
            assert!(
                matches!(BoardRequest::from_params(method, &params), Some(Err(_))),
                "{params}"
            );
        }
        assert_eq!(
            BoardRequest::from_params("board", &serde_json::json!({})),
            None
        );
    }
}
