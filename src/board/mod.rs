//! The Board: cards in lanes, saved to `<data dir>/board.json`. The app is the file's only
//! writer; `stronghold mcp` processes read it. Design: `docs/board-design.md`.

mod store;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub use store::BOARD_FILE;

/// The lanes of a new board: id and name.
const DEFAULT_LANES: [(&str, &str); 6] = [
    ("backlog", "Backlog"),
    ("todo", "To do"),
    ("in_progress", "In progress"),
    ("in_review", "In review"),
    ("ready_to_merge", "Ready to merge"),
    ("done", "Done"),
];
/// The labels of a new board.
const DEFAULT_LABELS: [&str; 2] = ["needs-review", "needs-qa"];

pub const MAX_TITLE_CHARS: usize = 200;
/// Longest label or tag.
pub const MAX_TAG_CHARS: usize = 40;

/// A card's number, shown and passed to tools as `B-12`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CardId(pub u64);

impl fmt::Display for CardId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "B-{}", self.0)
    }
}

impl FromStr for CardId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        s.strip_prefix("B-")
            .or_else(|| s.strip_prefix("b-"))
            .and_then(|n| n.parse().ok())
            .map(Self)
            .ok_or_else(|| format!("{s:?} is not a card id like B-12"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lane {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: CardId,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// A [`Lane::id`].
    pub lane: String,
    /// What can trigger a lane agent, e.g. `needs-review`.
    #[serde(default)]
    pub labels: BTreeSet<String>,
    /// Repos and projects, for filtering.
    #[serde(default)]
    pub tags: BTreeSet<String>,
    /// Oldest first.
    #[serde(default)]
    pub history: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at_ms: i64,
    pub by: Actor,
    #[serde(flatten)]
    pub what: Change,
}

/// Who changed a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    Created { lane: String },
    Moved { from: String, to: String },
}

/// The fields a person edits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardDraft {
    pub title: String,
    pub description: String,
    pub lane: String,
    pub labels: BTreeSet<String>,
    pub tags: BTreeSet<String>,
}

impl From<&Card> for CardDraft {
    fn from(card: &Card) -> Self {
        Self {
            title: card.title.clone(),
            description: card.description.clone(),
            lane: card.lane.clone(),
            labels: card.labels.clone(),
            tags: card.tags.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    next_id: u64,
    lanes: Vec<Lane>,
    labels: BTreeSet<String>,
    /// In lane order: a lane's cards from top to bottom are its cards in this order.
    cards: Vec<Card>,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            next_id: 1,
            lanes: DEFAULT_LANES
                .iter()
                .map(|(id, name)| Lane {
                    id: (*id).into(),
                    name: (*name).into(),
                })
                .collect(),
            labels: DEFAULT_LABELS.iter().map(|l| (*l).to_owned()).collect(),
            cards: Vec::new(),
        }
    }
}

impl Board {
    pub fn lanes(&self) -> &[Lane] {
        &self.lanes
    }

    pub fn lane(&self, id: &str) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.id == id)
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn card(&self, id: CardId) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
    }

    /// The board's labels and any other label a card carries.
    pub fn labels(&self) -> BTreeSet<&str> {
        self.labels
            .iter()
            .chain(self.cards.iter().flat_map(|c| &c.labels))
            .map(String::as_str)
            .collect()
    }

    /// Every tag on a card.
    pub fn tags(&self) -> BTreeSet<&str> {
        self.cards
            .iter()
            .flat_map(|c| &c.tags)
            .map(String::as_str)
            .collect()
    }

    /// Adds a card at the bottom of its lane.
    pub fn create(&mut self, draft: CardDraft, by: Actor, now_ms: i64) -> Result<CardId, String> {
        let draft = self.checked(draft)?;
        let id = CardId(self.next_id);
        self.next_id += 1;
        self.cards.push(Card {
            id,
            title: draft.title,
            description: draft.description,
            labels: draft.labels,
            tags: draft.tags,
            history: vec![Event {
                at_ms: now_ms,
                by,
                what: Change::Created {
                    lane: draft.lane.clone(),
                },
            }],
            lane: draft.lane,
        });
        Ok(id)
    }

    /// Saves an edit; a changed lane moves the card to that lane's bottom. Returns whether
    /// anything changed.
    pub fn update(
        &mut self,
        id: CardId,
        draft: CardDraft,
        by: Actor,
        now_ms: i64,
    ) -> Result<bool, String> {
        let draft = self.checked(draft)?;
        let card = self.card_mut(id)?;
        if CardDraft::from(&*card) == draft {
            return Ok(false);
        }
        card.title = draft.title;
        card.description = draft.description;
        card.labels = draft.labels;
        card.tags = draft.tags;
        if card.lane != draft.lane {
            self.move_card(id, &draft.lane, None, by, now_ms)?;
        }
        Ok(true)
    }

    /// Puts a card in `lane`, above `before` or at the bottom. Returns whether it moved.
    pub fn move_card(
        &mut self,
        id: CardId,
        lane: &str,
        before: Option<CardId>,
        by: Actor,
        now_ms: i64,
    ) -> Result<bool, String> {
        if self.lane(lane).is_none() {
            return Err(format!("There is no lane {lane:?}"));
        }
        let from = self.position(id)?;
        if before == Some(id) {
            return Ok(false);
        }
        let order: Vec<CardId> = self.cards.iter().map(|c| c.id).collect();
        let mut card = self.cards.remove(from);
        let changed_lane = card.lane != lane;
        if changed_lane {
            card.history.push(Event {
                at_ms: now_ms,
                by,
                what: Change::Moved {
                    from: std::mem::replace(&mut card.lane, lane.to_owned()),
                    to: lane.to_owned(),
                },
            });
        }
        let to = before
            .and_then(|b| self.cards.iter().position(|c| c.id == b && c.lane == lane))
            .or_else(|| {
                // Below the lane's last card, so a drop on its own place is no move.
                let last = self.cards.iter().rposition(|c| c.lane == lane)?;
                Some(last + 1)
            })
            .unwrap_or(from);
        self.cards.insert(to, card);
        Ok(changed_lane || !self.cards.iter().map(|c| c.id).eq(order))
    }

    pub fn delete(&mut self, id: CardId) -> Result<(), String> {
        let at = self.position(id)?;
        self.cards.remove(at);
        Ok(())
    }

    fn position(&self, id: CardId) -> Result<usize, String> {
        self.cards
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| format!("There is no card {id}"))
    }

    fn card_mut(&mut self, id: CardId) -> Result<&mut Card, String> {
        let at = self.position(id)?;
        Ok(&mut self.cards[at])
    }

    fn checked(&self, draft: CardDraft) -> Result<CardDraft, String> {
        let title = draft.title.trim();
        if title.is_empty() {
            return Err("A card needs a title".into());
        }
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(format!("A title has at most {MAX_TITLE_CHARS} characters"));
        }
        if self.lane(&draft.lane).is_none() {
            return Err(format!("There is no lane {:?}", draft.lane));
        }
        Ok(CardDraft {
            title: title.to_owned(),
            description: draft.description.trim_end().to_owned(),
            lane: draft.lane,
            labels: draft.labels.iter().filter_map(|l| tag(l)).collect(),
            tags: draft.tags.iter().filter_map(|t| tag(t)).collect(),
        })
    }
}

/// A label or tag as saved: lower case, words joined by `-`; `None` when nothing is left.
pub fn tag(text: &str) -> Option<String> {
    let joined = text
        .trim()
        .trim_start_matches('#')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase();
    let tag: String = joined.chars().take(MAX_TAG_CHARS).collect();
    (!tag.is_empty()).then_some(tag)
}
