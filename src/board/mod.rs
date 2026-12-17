//! The Board: cards in lanes, saved to `<data dir>/board.json`. The app is the file's only
//! writer; `stronghold mcp` processes read it, and agents' changes reach it through the app.
//! Design: `docs/board-design.md`.

pub mod request;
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
/// Longest note on a move.
pub const MAX_NOTE_CHARS: usize = 1_000;
/// Longest label or tag.
pub const MAX_TAG_CHARS: usize = 40;
/// Longest owner name.
pub const MAX_OWNER_CHARS: usize = 100;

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

impl Card {
    /// Who created the card, from its history.
    pub fn created_by(&self) -> Option<&Actor> {
        self.history
            .first()
            .filter(|e| matches!(e.what, Change::Created { .. }))
            .map(|e| &e.by)
    }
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
    /// The dwarf driving the card; cards saved before owners have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<Owner>,
    /// Oldest first.
    #[serde(default)]
    pub history: Vec<Event>,
}

/// The one dwarf driving a card: the one its comments will go to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    /// Its label, e.g. "Ulf Lanewright". A raised or summoned dwarf keeps its name, so the card
    /// finds it by name when its terminal is gone.
    pub name: String,
    /// Its last known Orca terminal handle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
}

impl Owner {
    /// The owner as saved: a trimmed name of at most [`MAX_OWNER_CHARS`], and no blank terminal.
    pub fn checked(self) -> Result<Self, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("An owner needs a name".into());
        }
        if name.chars().count() > MAX_OWNER_CHARS {
            return Err(format!("A name has at most {MAX_OWNER_CHARS} characters"));
        }
        Ok(Self {
            name: name.to_owned(),
            terminal: self
                .terminal
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty()),
        })
    }

    /// The live dwarf `node` as an owner: its name and terminal; `None` when it has no name
    /// (its label is still a terminal handle).
    pub fn of(node: &crate::model::Node) -> Option<Self> {
        Some(Self {
            name: crate::model::label::display_label(&node.label)?.to_owned(),
            terminal: node.terminal_handle.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at_ms: i64,
    pub by: Actor,
    #[serde(flatten)]
    pub what: Change,
}

/// Who changed a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    User,
    King,
    /// A dwarf or another agent, through the MCP tools.
    Agent {
        /// Its label, e.g. "Ulf Lanewright"; `None` when Stronghold couldn't tell who called.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Its Orca terminal handle.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<String>,
    },
}

impl Actor {
    /// Who it is, for a sentence: the user's name, "the King", or the agent's label.
    pub fn name(&self) -> String {
        match self {
            Self::User => crate::user::name(),
            Self::King => "the King".to_owned(),
            Self::Agent { name, .. } => name.clone().unwrap_or_else(|| "an agent".to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    Created {
        lane: String,
    },
    Moved {
        from: String,
        to: String,
        /// Why, when an agent said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// The owner changed; both are dwarves' names, `None` for nobody.
    Assigned {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    /// A change a newer Stronghold wrote, so its files still load here.
    #[serde(other)]
    Unknown,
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

    /// The lane `text` names: its id, or its name in any case (`todo`, `To do`, `to do`).
    pub fn find_lane(&self, text: &str) -> Option<&Lane> {
        let text = text.trim();
        self.lane(text).or_else(|| {
            self.lanes
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(text))
        })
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
            owner: None,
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

    /// Saves an edit made from `base`, the card as the editor opened it: only the fields the
    /// edit changed are written, so a move an agent made meanwhile stays. A changed lane moves
    /// the card to that lane's bottom. Returns whether anything changed.
    pub fn update(
        &mut self,
        id: CardId,
        base: &CardDraft,
        draft: CardDraft,
        by: Actor,
        now_ms: i64,
    ) -> Result<bool, String> {
        let draft = self.checked(draft)?;
        let card = self.card_mut(id)?;
        let before = CardDraft::from(&*card);
        if draft.title != base.title.trim() {
            card.title = draft.title;
        }
        if draft.description != base.description.trim_end() {
            card.description = draft.description;
        }
        if draft.labels != base.labels {
            card.labels = draft.labels;
        }
        if draft.tags != base.tags {
            card.tags = draft.tags;
        }
        if draft.lane != base.lane && card.lane != draft.lane {
            self.move_card(id, &draft.lane, None, by, now_ms)?;
        }
        let card = self.card(id).expect("the card was just edited");
        Ok(CardDraft::from(card) != before)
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
        self.place(id, lane, before, by, None, now_ms)
    }

    /// Moves a card to the bottom of another lane, saying why in its history. A card already in
    /// `lane` stays where it is. Returns whether it moved.
    pub fn move_with_note(
        &mut self,
        id: CardId,
        lane: &str,
        note: Option<&str>,
        by: Actor,
        now_ms: i64,
    ) -> Result<bool, String> {
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        if note.is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS) {
            return Err(format!("A note has at most {MAX_NOTE_CHARS} characters"));
        }
        let card = self
            .card(id)
            .ok_or_else(|| format!("There is no card {id}"))?;
        if card.lane == lane {
            return Ok(false);
        }
        self.place(id, lane, None, by, note.map(str::to_owned), now_ms)
    }

    fn place(
        &mut self,
        id: CardId,
        lane: &str,
        before: Option<CardId>,
        by: Actor,
        note: Option<String>,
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
                    note,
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

    /// Makes `owner` the card's owner, or nobody, and says so in its history. The same dwarf
    /// with a new terminal (it was raised or summoned) only updates the terminal, with no
    /// history line. Returns whether anything changed.
    pub fn assign(
        &mut self,
        id: CardId,
        owner: Option<Owner>,
        by: Actor,
        now_ms: i64,
    ) -> Result<bool, String> {
        let owner = owner.map(Owner::checked).transpose()?;
        let card = self.card_mut(id)?;
        let name = |o: &Option<Owner>| o.as_ref().map(|o| o.name.clone());
        if name(&card.owner) == name(&owner) {
            let Some((now, new)) = card.owner.as_mut().zip(owner) else {
                return Ok(false);
            };
            let moved = new.terminal.is_some() && new.terminal != now.terminal;
            if moved {
                now.terminal = new.terminal;
            }
            return Ok(moved);
        }
        card.history.push(Event {
            at_ms: now_ms,
            by,
            what: Change::Assigned {
                from: name(&card.owner),
                to: name(&owner),
            },
        });
        card.owner = owner;
        Ok(true)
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
