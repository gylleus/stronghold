//! Durable dwarf correspondence. Use Store::new(data_dir).read() off the UI
//! thread, Snapshot::threads and Snapshot::statuses_for with a node id (term:…).
//! Store::send starts a thread and Store::reply saves Karl's answer; the app handles delivery and turn tracking.
//! Show Send anyway only for Delivery::can_send_anyway(), an actionable Stage::Unverified.
//! Store::send_anyway(reply_id, at_ms) checks the live terminal off the UI thread.
//! Stage::NoReceipt means no candidate has shown the text, Stage::MultipleReceipts
//! means several did. Neither is resent automatically.
//! Stage::ClosedBeforeAnswer is terminal. The dwarf read the message and closed before answering.
//! Settlement::old marks inactive reports from first history import. Settlement::unanswered
//! marks a question closed with the terminal, without an answer in Chat.
//! Snapshot::answers includes every reply answered by one closing message. Snapshot::threads
//! includes that same message in each relevant thread. Message ids are permanent.
mod anyway;
mod attachments;
mod cards;
mod delivery;
mod guard;
mod notes;
mod turn;
pub use delivery::Envelope;
#[doc(hidden)]
pub use delivery::{Fleet, Plan, Poller};
mod identity;
mod sessions;
#[doc(hidden)]
pub use sessions::Sessions;
mod sources;
use crate::history::History;
pub use identity::Link;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

pub const FILE: &str = "messages.jsonl";
pub const KARL: &str = "Karl";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub id: String,
    pub at_ms: i64,
    pub from: String,
    pub to: String,
    /// question, blocked, todo, done, notify, finish, message, comment, reply, chat or answer.
    pub kind: String,
    pub text: String,
    pub url: Option<String>,
    pub action: Option<String>,
    pub action_type: Option<String>,
    pub attachments: Vec<PathBuf>,
    pub reply_to: Option<String>,
    pub card: Option<String>,
    pub report_id: Option<String>,
    pub source: Option<String>,
}
impl Message {
    pub fn dwarf(&self) -> &str {
        if self.from == KARL {
            &self.to
        } else {
            &self.from
        }
    }
    fn requires_reply(&self) -> bool {
        matches!(self.kind.as_str(), "question" | "blocked" | "todo")
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub dwarf: String,
    pub at_ms: i64,
    pub text: String,
    pub automatic: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    WaitsOnKarl,
    WaitsOnDwarf,
    Settled,
}
#[derive(Debug)]
pub struct Thread<'a> {
    pub messages: Vec<&'a Message>,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// A card note waiting for the lane to become active.
    Backlog,
    ToDo,
    Done,
    NoOwner,
    /// Missing card, unreadable board or unknown lane.
    CardUnavailable,
    Prompt,
    Draft,
    Waking,
    Lost,
    Dead,
    Unverified,
    /// Two ordinary attempts or one Send anyway, still no matching input. Never retried.
    NoReceipt,
    /// More than one candidate recorded the text. No answer can be attributed.
    MultipleReceipts,
    Sending,
    Sent,
    Retry,
    Read,
    Interrupted,
    ClosedBeforeAnswer,
    Answered,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    pub id: String,
    pub at_ms: i64,
    pub stage: Stage,
    pub attempts: u32,
    pub retry_at_ms: i64,
    pub read_at_ms: Option<i64>,
    #[serde(default)]
    cursors: Vec<turn::Cursor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anyway: Option<anyway::Override>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    typed_into: Option<crate::prompt::PromptTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    typed_started_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    route: Option<Box<cards::Route>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settlement {
    pub id: String,
    pub at_ms: i64,
    pub in_chat: bool,
    #[serde(default)]
    pub old: bool,
    #[serde(default)]
    pub unanswered: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Record {
    Message(Box<Message>),
    Status(Status),
    Delivery(Delivery),
    Settled(Settlement),
    Imported,
    Link(Link),
    NamedOwners {
        matches: cards::NamedOwners,
    },
    Joined {
        id: String,
        reply_to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card: Option<String>,
    },
}

#[derive(Default, Debug, Clone)]
pub struct Snapshot {
    pub messages: Vec<Message>,
    pub statuses: Vec<Status>,
    pub deliveries: HashMap<String, Delivery>,
    pub settled: HashMap<String, Settlement>,
    pub links: Vec<Link>,
    pub incomplete: bool,
    ids: HashMap<String, usize>,
    sources: HashMap<String, String>,
    also_answers: HashMap<String, Vec<String>>,
    comment_reserved_at: HashMap<String, i64>,
    named_owners: cards::NamedOwners,
    next: u64,
    imported: bool,
}

impl Snapshot {
    fn decode(bytes: &[u8]) -> Self {
        let mut snapshot = Self::default();
        for line in bytes.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            match serde_json::from_slice(line) {
                Ok(r) => snapshot.apply(r),
                Err(_) => {
                    // Reserve ids even for a record with an unfamiliar shape.
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) {
                        if let Some(id) = v["id"].as_str() {
                            snapshot.reserve(id);
                        }
                    } else {
                        snapshot.incomplete = true;
                    }
                }
            }
        }
        snapshot
    }
    fn reserve(&mut self, id: &str) {
        if let Some(n) = id.strip_prefix("M-").and_then(|n| n.parse::<u64>().ok()) {
            self.next = self.next.max(n);
        }
    }
    fn apply(&mut self, r: Record) {
        match r {
            Record::Message(m) => {
                self.reserve(&m.id);
                if m.id.is_empty() || self.ids.contains_key(&m.id) {
                    return;
                }
                self.ids.insert(m.id.clone(), self.messages.len());
                if let Some(key) = &m.source {
                    self.sources.insert(key.clone(), m.id.clone());
                }
                self.messages.push(*m);
            }
            Record::Imported => self.imported = true,
            Record::Settled(s) => {
                self.settled.entry(s.id.clone()).or_insert(s);
            }
            Record::Delivery(d) => {
                // Commit the recipient in the same log record as the first attempt.
                if let Some(target) = &d.typed_into
                    && let Some(i) = self.ids.get(&d.id)
                    && self.messages[*i].kind == "comment"
                    && self.messages[*i].to.is_empty()
                {
                    self.messages[*i].to = format!("term:{}", target.handle);
                    self.comment_reserved_at.insert(d.id.clone(), d.at_ms);
                }
                self.deliveries.insert(d.id.clone(), d);
            }
            Record::Link(l) => self.links.push(l),
            Record::Status(s) => self.statuses.push(s),
            Record::NamedOwners { matches } => self.named_owners = matches,
            Record::Joined { id, reply_to, card } => {
                if let Some(i) = self.ids.get(&id) {
                    if let Some(first) = &self.messages[*i].reply_to {
                        if *first != reply_to {
                            self.also_answers.entry(id).or_default().push(reply_to);
                        }
                    } else {
                        self.messages[*i].reply_to = Some(reply_to);
                        if let Some(card) = card {
                            self.messages[*i].card = Some(card.clone());
                            // Karl can have answered before the turn scanner
                            // linked this report to its initiating comment.
                            for child in self.messages.iter_mut().skip(*i + 1) {
                                if child.from == KARL && child.reply_to.as_ref() == Some(&id) {
                                    child.card = Some(card.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    pub fn message(&self, id: &str) -> Option<&Message> {
        self.messages.get(*self.ids.get(id)?)
    }
    /// Includes secondary replies answered by a single shared turn.
    pub fn answers(&self, message: &Message, reply_id: &str) -> bool {
        message.reply_to.as_deref() == Some(reply_id)
            || self
                .also_answers
                .get(&message.id)
                .is_some_and(|ids| ids.iter().any(|id| id == reply_id))
    }
    /// Parents of a closing message, including the other inputs from its turn.
    /// Lets cached readers index shared answers without scanning every reply.
    pub fn answer_ids<'a>(&'a self, message: &'a Message) -> impl Iterator<Item = &'a str> {
        message.reply_to.as_deref().into_iter().chain(
            self.also_answers
                .get(&message.id)
                .into_iter()
                .flatten()
                .map(String::as_str),
        )
    }
    /// Only unanswered questions, blockers and todos belong in Needs you.
    pub fn is_open(&self, m: &Message) -> bool {
        m.requires_reply()
            && !self.settled.contains_key(&m.id)
            && !self
                .messages
                .iter()
                .any(|r| r.reply_to.as_ref() == Some(&m.id))
    }
    pub fn statuses_for(&self, dwarf: &str) -> impl DoubleEndedIterator<Item = &Status> {
        let current = self.latest(dwarf);
        self.statuses
            .iter()
            .filter(move |s| self.latest(&s.dwarf) == current)
    }
    /// Oldest first. Group by ancestry, not adjacency: a late report may
    /// have been linked to its turn after other threads opened.
    pub fn threads(&self, dwarf: &str) -> Vec<Thread<'_>> {
        let mut threads: Vec<Thread> = Vec::new();
        let mut roots = HashMap::new();
        let current = self.latest(dwarf);
        for m in self
            .messages
            .iter()
            .filter(|m| self.latest(m.dwarf()) == current)
        {
            // One closing message can answer several inputs in the same turn.
            let mut parents = vec![m];
            let mut seen = std::collections::HashSet::new();
            while let Some(root) = parents.pop() {
                if !seen.insert(&root.id) {
                    continue;
                }
                if let Some(parent) = root.reply_to.as_deref().and_then(|id| self.message(id)) {
                    parents.push(parent);
                    if let Some(others) = self.also_answers.get(&root.id) {
                        parents.extend(others.iter().filter_map(|id| self.message(id)));
                    }
                    continue;
                }
                let i = *roots.entry(&root.id).or_insert_with(|| {
                    threads.push(Thread {
                        messages: vec![],
                        state: State::Settled,
                    });
                    threads.len() - 1
                });
                threads[i].messages.push(m);
            }
        }
        for thread in &mut threads {
            thread.messages.sort_by_key(|m| m.at_ms);
            thread.state = if thread.messages.iter().any(|m| self.is_open(m)) {
                State::WaitsOnKarl
            } else if thread.messages.iter().any(|m| {
                m.from == KARL
                    && !self.settled.contains_key(&m.id)
                    && !thread
                        .messages
                        .iter()
                        .any(|r| r.reply_to.as_ref() == Some(&m.id))
            }) {
                State::WaitsOnDwarf
            } else {
                State::Settled
            };
        }
        threads.sort_by_key(|t| t.messages[0].at_ms);
        threads
    }
}

struct Write<'a> {
    view: Snapshot,
    pending: &'a mut Vec<u8>,
}
impl Write<'_> {
    fn push(&mut self, r: Record) -> io::Result<()> {
        serde_json::to_writer(&mut *self.pending, &r)?;
        self.pending.push(b'\n');
        self.view.apply(r);
        Ok(())
    }
    fn add(&mut self, mut m: Message) -> io::Result<String> {
        if let Some(id) = m.source.as_ref().and_then(|k| self.view.sources.get(k)) {
            return Ok(id.clone());
        }
        let n = self
            .view
            .next
            .checked_add(1)
            .ok_or_else(|| io::Error::other("message id exhausted"))?;
        let id = format!("M-{n}");
        m.id = id.clone();
        self.push(Record::Message(Box::new(m)))?;
        Ok(id)
    }
    fn settle(&mut self, id: &str, at_ms: i64, in_chat: bool) -> io::Result<()> {
        if !self.view.settled.contains_key(id) {
            self.push(Record::Settled(Settlement {
                id: id.into(),
                at_ms,
                in_chat,
                old: false,
                unanswered: false,
            }))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    log: History,
}
impl Store {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.into(),
            log: History {
                path: dir.join(FILE),
            },
        }
    }
    pub fn read(&self) -> io::Result<Snapshot> {
        if !self.log.path.try_exists()? {
            return Ok(Snapshot::default());
        }
        let lock = self.log.lock_file()?;
        lock.lock_shared()?;
        Ok(Snapshot::decode(&fs::read(&self.log.path)?))
    }
    fn write<T>(&self, f: impl FnOnce(&mut Write) -> io::Result<T>) -> io::Result<T> {
        self.log.append_locked(false, |bytes, pending| {
            f(&mut Write {
                view: Snapshot::decode(bytes),
                pending,
            })
        })
    }
    /// Mark only this message resolved. Dismissing a Needs you item does
    /// not call this. Use in_chat when the words weren't Karl's composition.
    pub fn settle(&self, id: &str, at_ms: i64, in_chat: bool) -> io::Result<()> {
        self.write(|w| {
            w.view
                .message(id)
                .ok_or_else(|| io::Error::other("unknown message"))?;
            w.settle(id, at_ms, in_chat)
        })?;
        self.acknowledge(id);
        Ok(())
    }
    /// Start a thread addressed to a dwarf node (term:…). The original
    /// text goes to its terminal without a quote. Only Send anyway appends an id.
    pub fn send(
        &self,
        dwarf_node: &str,
        text: &str,
        attachments: Vec<PathBuf>,
        at_ms: i64,
    ) -> io::Result<Message> {
        if dwarf_node.trim().is_empty() || dwarf_node == KARL {
            return Err(io::Error::other("expected a dwarf node"));
        }
        self.outgoing(Message {
            to: dwarf_node.into(),
            kind: "message".into(),
            at_ms,
            text: text.into(),
            attachments,
            ..Default::default()
        })
    }

    /// Pass absolute paths returned by attach/attach_bytes. Saving a reply
    /// answers only its parent, even if another report is now the latest.
    pub fn reply(
        &self,
        parent: &str,
        text: &str,
        attachments: Vec<PathBuf>,
        at_ms: i64,
    ) -> io::Result<Message> {
        let message = self.outgoing(Message {
            kind: "reply".into(),
            reply_to: Some(parent.into()),
            text: text.trim().into(),
            attachments,
            at_ms,
            ..Default::default()
        })?;
        self.acknowledge(parent);
        Ok(message)
    }
    fn outgoing(&self, mut message: Message) -> io::Result<Message> {
        let text = &message.text;
        if (text.trim().is_empty() && message.attachments.is_empty())
            || text.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err(io::Error::other(
                "empty reply or terminal control characters",
            ));
        }
        for p in &message.attachments {
            self.verify_attachment(p)?;
        }
        message.from = KARL.into();
        self.write(|w| {
            if let Some(parent) = message.reply_to.as_deref() {
                let p = w
                    .view
                    .message(parent)
                    .ok_or_else(|| io::Error::other("unknown message"))?;
                message.card = p.card.clone();
                if p.kind == "comment" && p.to.is_empty() {
                    // There is no dwarf to reply to yet. Resolve both notes
                    // independently when the card becomes deliverable.
                    message.kind = "comment".into();
                    message.reply_to = None;
                } else {
                    message.to = p.dwarf().into();
                }
            }
            let id = w.add(message)?;
            Ok(w.view.message(&id).unwrap().clone())
        })
    }
}

#[cfg(test)]
mod tests;
