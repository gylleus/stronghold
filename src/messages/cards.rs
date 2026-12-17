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
        // A joined report can have several parents, and may have been
        // archived before its parent. Walk descendants once in any log order.
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut pending = Vec::new();
        for m in &self.messages {
            if m.card.as_deref() == Some(card) {
                pending.push(m.id.as_str());
            }
            for parent in m
                .reply_to
                .iter()
                .chain(self.also_answers.get(&m.id).into_iter().flatten())
            {
                children.entry(parent).or_default().push(&m.id);
            }
        }
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = pending.pop() {
            if seen.insert(id)
                && let Some(next) = children.get(id)
            {
                pending.extend_from_slice(next);
            }
        }
        let mut thread: Vec<_> = self
            .messages
            .iter()
            .filter(|m| seen.contains(m.id.as_str()))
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
    /// Prefer the saved terminal (including raises), then an exact, unique
    /// non-default label. Reports supply their own origin and label.
    fn owner_node<'a>(
        &self,
        owner: &Owner,
        present: impl Fn(&str) -> bool,
        candidates: impl Iterator<Item = (&'a str, String)>,
    ) -> Result<String, Stage> {
        if let Some(h) = &owner.terminal {
            let node = self.latest(&format!("term:{h}"));
            if present(&node) {
                return Ok(node);
            }
        }
        if !distinctive(&owner.name) {
            return Err(Stage::Dead);
        }
        let mut named = candidates.filter(|(name, _)| *name == owner.name);
        let (_, node) = named.next().ok_or(Stage::Dead)?;
        if named.next().is_some() {
            return Err(Stage::Unverified);
        }
        Ok(node)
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
        if !fleet.complete {
            return Err(Stage::Unverified);
        }
        let node = view.owner_node(
            owner,
            |node| {
                lost.iter().any(|n| n == node)
                    || view.current_terminal(node, &fleet.terminals).is_some()
            },
            fleet.owners.iter().filter_map(|o| {
                Some((o.name.as_str(), format!("term:{}", o.terminal.as_deref()?)))
            }),
        )?;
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
                self.owner_node(
                    owner,
                    |n| n == node,
                    std::iter::once_with(|| (label, node.clone())),
                )
                .ok()?;
                Some((active_lane(c).is_ok(), claimed, c.id))
            })
            .max()
            .map(|(_, _, id)| id.to_string())
    }
}
