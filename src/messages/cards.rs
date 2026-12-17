//! Card threads are views of the same messages as dwarf threads. Only
//! comments defer addressing until delivery. Replies keep their recipient.
use super::*;
use crate::board::{BOARD_FILE, Board, Card, CardId, Change, Owner};

impl Store {
    /// Save a comment even on an inactive or unassigned card. The first
    /// delivery reservation records its recipient in Message::to.
    pub fn comment(
        &self,
        card: &str,
        text: &str,
        attachments: Vec<PathBuf>,
        at_ms: i64,
    ) -> io::Result<Message> {
        let id = card.parse::<CardId>().map_err(io::Error::other)?;
        self.outgoing(Message {
            at_ms,
            kind: "comment".into(),
            card: Some(id.to_string()),
            text: text.into(),
            attachments,
            ..Default::default()
        })
    }
}

impl Snapshot {
    /// One chronological list, including an answer shared by several threads
    /// or a report attributed to a different, more recently claimed card.
    pub fn card_thread(&self, card: &str) -> Vec<&Message> {
        let on_card = |m: &Message| m.card.as_deref() == Some(card);
        let mut thread: Vec<_> = self
            .messages
            .iter()
            .filter(|m| {
                on_card(m)
                    || m.reply_to
                        .iter()
                        .chain(self.also_answers.get(&m.id).into_iter().flatten())
                        .any(|id| self.message(id).is_some_and(on_card))
            })
            .collect();
        thread.sort_by_key(|m| m.at_ms);
        thread
    }
}

/// The plan is provisional until the first durable reservation. The title
/// then stays fixed for receipt matching even if the card is edited or deleted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Route {
    pub node: String,
    pub title: String,
    owner: Owner,
    lane: String,
    assignment: Option<(usize, i64)>,
}

fn title(card: &Card) -> String {
    card.title.chars().filter(|ch| !ch.is_control()).collect()
}

fn assignment(card: &Card) -> Option<(usize, i64)> {
    card.history
        .iter()
        .enumerate()
        .rev()
        .find(|(_, e)| matches!(e.what, Change::Assigned { .. }))
        .map(|(i, e)| (i, e.at_ms))
}

fn active<'a>(board: Option<&'a Board>, m: &Message) -> Result<&'a Card, Stage> {
    let c = board
        .and_then(|b| b.card(m.card.as_deref()?.parse().ok()?))
        .ok_or(Stage::CardUnavailable)?;
    active_lane(c)?;
    Ok(c)
}

fn active_lane(c: &Card) -> Result<(), Stage> {
    match c.lane.as_str() {
        "in_progress" | "in_review" | "ready_to_merge" => Ok(()),
        "backlog" => Err(Stage::Backlog),
        "todo" => Err(Stage::ToDo),
        "done" => Err(Stage::Done),
        _ => Err(Stage::CardUnavailable),
    }
}

fn distinctive(name: &str) -> bool {
    let name = crate::model::label::strip_spinner(name);
    crate::model::label::display_label(name).is_some()
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "dwarf"
                | "claude"
                | "claude code"
                | "codex"
                | "openai codex"
                | "codex ready"
                | "claude ready"
                | "claude code ready"
                | "worker"
                | "coordinator"
                | "terminal"
                | "agent"
                | "attendant"
                | "envoy"
                | "lorekeeper"
                | "inspector"
                | "shell"
                | "bash"
                | "zsh"
        )
}

impl Snapshot {
    fn saved_owner(&self, owner: &Owner) -> Option<String> {
        owner
            .terminal
            .as_ref()
            .map(|h| self.latest(&format!("term:{h}")))
    }

    fn owner_node(&self, owner: &Owner, fleet: &Fleet, lost: &[String]) -> Result<String, Stage> {
        let saved = self.saved_owner(owner);
        if let Some(node) = &saved
            && self.current_terminal(node, &fleet.terminals).is_some()
        {
            return Ok(node.clone());
        }
        // Only a complete list proves absence and uniqueness. A saved
        // terminal that is present needs neither inference.
        if !fleet.complete {
            return Err(Stage::Unverified);
        }
        if let Some(node) = saved
            && lost.contains(&node)
        {
            return Ok(node);
        }
        if !distinctive(&owner.name) {
            return Err(Stage::Dead);
        }
        let mut named = fleet
            .owners
            .iter()
            .filter(|o| o.name == owner.name)
            .filter_map(|o| o.terminal.as_deref());
        let handle = named.next().ok_or(Stage::Dead)?;
        if named.next().is_some() {
            return Err(Stage::Unverified);
        }
        Ok(format!("term:{handle}"))
    }
}

// Report writers may run in a separate MCP process. Share only the exceptions
// proved by the poller, never assume a reporter is the sole bearer of its name.
pub(super) type NamedOwners = HashMap<String, (Owner, String)>;

impl Snapshot {
    pub(super) fn named_matches(
        &self,
        board: &Board,
        fleet: &Fleet,
        lost: &[String],
    ) -> NamedOwners {
        board
            .cards()
            .iter()
            .filter_map(|c| {
                let owner = c.owner.as_ref()?;
                let node = self.owner_node(owner, fleet, lost).ok()?;
                (self.saved_owner(owner).as_ref() != Some(&node))
                    .then(|| (c.id.to_string(), (owner.clone(), node)))
            })
            .collect()
    }
}

impl Store {
    pub(super) fn board(&self) -> Option<Board> {
        Board::load(&self.dir.join(BOARD_FILE)).ok()
    }
}

impl Route {
    pub fn resolve(
        board: Option<&Board>,
        m: &Message,
        view: &Snapshot,
        fleet: &Fleet,
        lost: &[String],
    ) -> Result<Self, Stage> {
        let c = active(board, m)?;
        let owner = c.owner.as_ref().ok_or(Stage::NoOwner)?;
        let node = view.owner_node(owner, fleet, lost)?;
        Ok(Self {
            node,
            title: title(c),
            owner: owner.clone(),
            lane: c.lane.clone(),
            assignment: assignment(c),
        })
    }

    /// Reassignment is permanent for an already attempted comment, even
    /// after assigning it back. A quiet terminal update for a raise is fine.
    pub fn retry(
        &mut self,
        board: Option<&Board>,
        m: &Message,
        view: &Snapshot,
    ) -> Result<(), Stage> {
        let c = active(board, m)?;
        let Some(owner) = c.owner.as_ref() else {
            return Err(Stage::NoReceipt);
        };
        if assignment(c) != self.assignment
            || owner.name != self.owner.name
            || (owner.terminal != self.owner.terminal
                && owner
                    .terminal
                    .as_ref()
                    .is_none_or(|h| view.latest(&format!("term:{h}")) != view.latest(&self.node)))
        {
            return Err(Stage::NoReceipt);
        }
        self.owner = owner.clone();
        self.lane = c.lane.clone();
        Ok(())
    }

    fn matches(&self, store: &Store, m: &Message) -> bool {
        active(store.board().as_ref(), m).is_ok_and(|c| {
            c.owner.as_ref() == Some(&self.owner)
                && assignment(c) == self.assignment
                && self.lane == c.lane
                && (!m.to.is_empty() || self.title == title(c))
        })
    }
}

impl Delivery {
    pub(super) fn recipient<'a>(&'a self, m: &'a Message) -> &'a str {
        if m.kind == "comment"
            && m.to.is_empty()
            && let Some(route) = &self.route
        {
            return &route.node;
        }
        m.dwarf()
    }

    pub(super) fn still_addressed(&self, store: &Store, m: &Message) -> bool {
        m.kind != "comment" || self.route.as_ref().is_some_and(|r| r.matches(store, m))
    }
}

impl Snapshot {
    pub(super) fn report_card(
        &self,
        board: &Board,
        from: &str,
        label: &str,
        at: i64,
    ) -> Option<String> {
        self.card_for(board, from, Some(label), at, None)
    }

    /// Keep a direct answer on its active card while the sender still owns it.
    /// Otherwise prefer terminal matches, then active lanes and recent claims.
    pub(super) fn card_for(
        &self,
        board: &Board,
        from: &str,
        label: Option<&str>,
        at: i64,
        answering: Option<&str>,
    ) -> Option<String> {
        let answering = answering.and_then(|id| id.parse::<CardId>().ok());
        let node = self.latest(from);
        board
            .cards()
            .iter()
            .filter_map(|c| {
                let owner = c.owner.as_ref()?;
                let claimed = assignment(c).map_or(0, |(_, at)| at);
                if claimed > at {
                    return None;
                }
                let direct = self.saved_owner(owner).as_ref() == Some(&node);
                if !direct
                    && !self
                        .named_owners
                        .get(&c.id.to_string())
                        .is_some_and(|(saved, target)| {
                            saved == owner
                                && label.is_none_or(|name| name == owner.name)
                                && self.latest(target) == node
                        })
                {
                    return None;
                }
                let active = active_lane(c).is_ok();
                let preferred = active && answering == Some(c.id);
                Some((preferred, direct, active, claimed, c.id))
            })
            .max()
            .map(|(_, _, _, _, id)| id.to_string())
    }
}
