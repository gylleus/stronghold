//! The open card's thread, read from the message store, and comments saved to it: both on one
//! background thread, so the UI never waits on the store's lock or its fsyncs. Delivery is the
//! message store's (`messages::delivery`): it sends a comment to the card's owner when the lane
//! and the owner allow, and puts the answer on the card.

use std::collections::HashMap;
use std::path::PathBuf;

use crossbeam_channel::{Receiver, Sender};

use crate::board::{Actor, Card, CardId, Change, Owner};
use crate::messages::{Delivery, KARL, Message, Stage, Store};
use crate::ui::board::Roster;
use crate::ui::board::thread::{Author, CardMessage, Draft, Report};

/// How often the open card's thread is read again.
const READ_EVERY_MS: i64 = 1_000;

/// The store's messages on one card, as last read.
#[derive(Debug, Clone, Default)]
pub(super) struct CardRead {
    pub messages: Vec<Message>,
    pub deliveries: HashMap<String, Delivery>,
}

enum Job {
    Read(CardId),
    Comment {
        card: CardId,
        draft: Draft,
        at_ms: i64,
    },
}

pub(super) enum Done {
    Read(CardId, CardRead),
    /// A comment that couldn't be saved, to put back in its box.
    Failed {
        card: CardId,
        draft: Draft,
        error: String,
    },
}

pub(super) struct Comments {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    /// The open card's thread, as last read.
    pub read: Option<(CardId, CardRead)>,
    next_read_ms: i64,
}

impl Comments {
    /// Reads and writes `messages.jsonl` in `dir`, the data folder.
    pub fn start(dir: PathBuf) -> Self {
        let (jobs, todo) = crossbeam_channel::unbounded::<Job>();
        let (finished, done) = crossbeam_channel::unbounded();
        std::thread::Builder::new()
            .name("board-comments".into())
            .spawn(move || {
                let store = Store::new(&dir);
                for job in todo {
                    let card = match job {
                        Job::Read(card) => card,
                        Job::Comment { card, draft, at_ms } => {
                            if let Err(error) = save(&store, card, &draft, at_ms) {
                                log::warn!("board: saving a comment on {card}: {error}");
                                let error = format!("Not saved: {error}");
                                let failed = Done::Failed { card, draft, error };
                                if finished.send(failed).is_err() {
                                    return;
                                }
                            }
                            card
                        }
                    };
                    match read(&store, card) {
                        Ok(read) => {
                            if finished.send(Done::Read(card, read)).is_err() {
                                return;
                            }
                        }
                        Err(e) => log::warn!("board: reading {card}'s thread: {e}"),
                    }
                }
            })
            .expect("spawning the board comments thread");
        Self {
            jobs,
            done,
            read: None,
            next_read_ms: 0,
        }
    }

    /// Asks for `open`'s thread again when it's due, and takes what the thread finished.
    pub fn poll(&mut self, open: Option<CardId>, now_ms: i64) -> Vec<Done> {
        let finished: Vec<Done> = self.done.try_iter().collect();
        for done in &finished {
            if let Done::Read(card, read) = done {
                self.read = Some((*card, read.clone()));
            }
        }
        if self.read.as_ref().map(|(card, _)| *card) != open {
            self.read = None;
            self.next_read_ms = 0;
        }
        if let Some(card) = open
            && now_ms >= self.next_read_ms
        {
            self.next_read_ms = now_ms + READ_EVERY_MS;
            let _ = self.jobs.send(Job::Read(card));
        }
        finished
    }

    pub fn comment(&mut self, card: CardId, draft: Draft, at_ms: i64) {
        let _ = self.jobs.send(Job::Comment { card, draft, at_ms });
    }
}

/// Copies the pictures into the store's attachments, then saves the comment.
fn save(store: &Store, card: CardId, draft: &Draft, at_ms: i64) -> std::io::Result<()> {
    let pictures = draft
        .pictures
        .iter()
        .map(|p| store.attach(p))
        .collect::<std::io::Result<Vec<_>>>()?;
    store.comment(&card.to_string(), draft.text.trim(), pictures, at_ms)?;
    Ok(())
}

fn read(store: &Store, card: CardId) -> std::io::Result<CardRead> {
    let snapshot = store.read()?;
    let messages: Vec<Message> = snapshot
        .card_thread(&card.to_string())
        .into_iter()
        .cloned()
        .collect();
    let deliveries = messages
        .iter()
        .filter_map(|m| snapshot.deliveries.get(&m.id))
        .map(|d| (d.id.clone(), d.clone()))
        .collect();
    Ok(CardRead {
        messages,
        deliveries,
    })
}

/// The card's thread as the card shows it: the store's messages, and the notes agents left
/// when they moved the card, oldest first.
pub(super) fn thread(read: &CardRead, card: &Card, roster: &Roster<'_>) -> Vec<CardMessage> {
    let first_lines: HashMap<&str, &str> = read
        .messages
        .iter()
        .map(|m| (m.id.as_str(), m.text.lines().next().unwrap_or_default()))
        .collect();
    let mut thread: Vec<CardMessage> = read
        .messages
        .iter()
        .map(|m| {
            let mine = m.from == KARL;
            CardMessage {
                id: m.id.clone(),
                at_ms: m.at_ms,
                author: if mine {
                    Author::You
                } else {
                    author(&m.from, roster)
                },
                text: m.text.clone(),
                pictures: m.attachments.clone(),
                report: report(&m.kind),
                answers: m.reply_to.as_ref().and_then(|id| {
                    let line = first_lines.get(id.as_str())?;
                    Some((id.clone(), (*line).to_owned()))
                }),
                receipt: mine.then(|| receipt(read.deliveries.get(&m.id), m, card, roster)),
            }
        })
        .collect();
    thread.extend(move_notes(card));
    thread.sort_by_key(|m| m.at_ms);
    thread
}

/// The notes agents gave when they moved the card.
fn move_notes(card: &Card) -> impl Iterator<Item = CardMessage> + '_ {
    card.history.iter().enumerate().filter_map(|(i, event)| {
        let Change::Moved {
            to,
            note: Some(note),
            ..
        } = &event.what
        else {
            return None;
        };
        let author = match &event.by {
            Actor::User => return None,
            Actor::King => Author::King,
            Actor::Agent { name, terminal } => Author::Dwarf(Owner {
                name: name.clone().unwrap_or_else(|| "A dwarf".to_owned()),
                terminal: terminal.clone(),
            }),
        };
        Some(CardMessage {
            id: format!("move-{i}"),
            at_ms: event.at_ms,
            author,
            text: format!("Moved it to {}: {note}", lane_name(to)),
            pictures: Vec::new(),
            report: None,
            answers: None,
            receipt: None,
        })
    })
}

fn lane_name(id: &str) -> String {
    let board = crate::board::Board::default();
    board
        .lane(id)
        .map_or_else(|| id.to_owned(), |l| l.name.clone())
}

/// Who wrote a message the store names by node (`term:<handle>`): the live dwarf, else its
/// grave, else the node itself.
fn author(from: &str, roster: &Roster<'_>) -> Author {
    if from.eq_ignore_ascii_case("king") {
        return Author::King;
    }
    Author::Dwarf(roster.owner_of_node(from).unwrap_or_else(|| Owner {
        name: from.trim_start_matches("term:").to_owned(),
        terminal: from.strip_prefix("term:").map(str::to_owned),
    }))
}

fn report(kind: &str) -> Option<Report> {
    match kind {
        "question" => Some(Report::Question),
        "blocked" => Some(Report::Blocked),
        "todo" => Some(Report::NeedsYou),
        "done" | "finish" => Some(Report::Done),
        _ => None,
    }
}

/// Where your comment stands, in the card's words.
fn receipt(delivery: Option<&Delivery>, m: &Message, card: &Card, roster: &Roster<'_>) -> String {
    let owner = card.owner.as_ref().map(|o| o.name.as_str());
    // Who it went to, once it was typed; else who it's for.
    let sent_to = (!m.to.is_empty()).then(|| match author(&m.to, roster) {
        Author::Dwarf(dwarf) => dwarf.name,
        _ => m.to.clone(),
    });
    let name = sent_to
        .clone()
        .or(owner.map(str::to_owned))
        .unwrap_or_else(|| "the owner".to_owned());
    let Some(delivery) = delivery else {
        return "Saved. Waiting to deliver".to_owned();
    };
    match delivery.stage {
        Stage::Read | Stage::Answered => {
            let at = delivery.read_at_ms.unwrap_or(delivery.at_ms);
            format!("Read {}", clock(at))
        }
        Stage::Backlog | Stage::ToDo => "Saved for whoever starts the card".to_owned(),
        Stage::Done => "Saved as a note. The card is done".to_owned(),
        Stage::NoOwner => "Waits for the card to have an owner".to_owned(),
        Stage::CardUnavailable => "Not sent: the card can't be read".to_owned(),
        Stage::NoReceipt => match (&sent_to, owner) {
            (Some(to), Some(owner)) if to != owner => {
                format!("Sent to {to}, who didn't confirm it. It isn't sent to {owner}")
            }
            _ => format!("Sent, but {name} hasn't picked it up"),
        },
        Stage::Prompt => "Waits for the prompt above".to_owned(),
        Stage::Draft => "Saved. Waiting to deliver".to_owned(),
        Stage::Waking => format!("Wakes {name}"),
        Stage::Lost => format!("Waits until {name} is raised"),
        Stage::Dead => format!("{name} is gone"),
        Stage::Unverified => format!("Can't confirm this is still {name}'s session"),
        Stage::MultipleReceipts => "Two sessions show this, so check Chat for the answer".into(),
        Stage::ClosedBeforeAnswer => format!("{name} read this and closed before answering"),
        Stage::Retry => "Couldn't deliver yet. Will try again".to_owned(),
        Stage::Interrupted => "Interrupted before an answer. Reads it at the next step".into(),
        Stage::Sent => "Reads it at the next step".to_owned(),
        Stage::Sending => format!("Sending to {name}"),
    }
}

fn clock(at_ms: i64) -> String {
    jiff::Timestamp::from_millisecond(at_ms)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Board, CardDraft};
    use serde_json::json;

    fn delivery(id: &str, stage: &str, read_at_ms: Option<i64>) -> Delivery {
        serde_json::from_value(json!({
            "id": id, "at_ms": 10, "stage": stage, "attempts": 1, "retry_at_ms": 0,
            "read_at_ms": read_at_ms,
        }))
        .unwrap()
    }

    fn message(id: &str, from: &str, kind: &str, text: &str) -> Message {
        Message {
            id: id.into(),
            at_ms: 100,
            from: from.into(),
            kind: kind.into(),
            text: text.into(),
            card: Some("B-1".into()),
            ..Default::default()
        }
    }

    /// A card whose owner is `owner`, which Ulf moved from In progress to `lane` with a note.
    fn card(lane: &str, owner: Option<&str>) -> Card {
        let mut board = Board::default();
        let draft = CardDraft {
            title: "Fix login".into(),
            lane: "in_progress".into(),
            ..Default::default()
        };
        let id = board.create(draft, Actor::User, 1).unwrap();
        let owner = owner.map(|name| Owner {
            name: name.into(),
            terminal: Some(format!("t_{name}")),
        });
        board.assign(id, owner, Actor::King, 2).unwrap();
        board
            .move_with_note(id, lane, Some("PR #9 is open"), agent("Ulf"), 50)
            .unwrap();
        board.card(id).unwrap().clone()
    }

    fn agent(name: &str) -> Actor {
        Actor::Agent {
            name: Some(name.into()),
            terminal: Some(format!("t_{name}")),
        }
    }

    /// Ulf, live in `t_Ulf`.
    fn clan() -> crate::model::ClanSnapshot {
        let mut clan = crate::model::ClanSnapshot::default();
        clan.nodes.push(crate::model::Node {
            id: crate::model::NodeId::terminal("t_Ulf"),
            kind: crate::model::NodeKind::Terminal,
            label: "Ulf".into(),
            terminal_handle: Some("t_Ulf".into()),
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
        clan
    }

    #[test]
    fn your_comments_say_where_their_delivery_stands_in_the_card_s_words() {
        let (clan, plot) = (clan(), crate::graveyard::watch::Plot::default());
        let roster = Roster::new(Some(&clan), &plot);
        let comment = message("M-1", KARL, "comment", "Make it quieter");
        let mut sent = comment.clone();
        sent.to = "term:t_Ulf".into();
        let receipt = |m: &Message, stage: Option<&str>, owner: Option<&str>| {
            let d = stage.map(|s| delivery("M-1", s, Some(1_764_606_060_000)));
            receipt(d.as_ref(), m, &card("in_review", owner), &roster)
        };
        assert_eq!(
            receipt(&comment, None, Some("Ulf")),
            "Saved. Waiting to deliver"
        );
        assert_eq!(
            receipt(&comment, Some("to_do"), Some("Ulf")),
            "Saved for whoever starts the card"
        );
        assert_eq!(
            receipt(&comment, Some("no_owner"), None),
            "Waits for the card to have an owner"
        );
        assert_eq!(receipt(&comment, Some("waking"), Some("Ulf")), "Wakes Ulf");
        assert!(receipt(&sent, Some("read"), Some("Ulf")).starts_with("Read "));
        // Typed to Ulf, who never confirmed; Solveig owns the card now and won't get it.
        assert_eq!(
            receipt(&sent, Some("no_receipt"), Some("Solveig")),
            "Sent to Ulf, who didn't confirm it. It isn't sent to Solveig"
        );
        assert_eq!(
            receipt(&sent, Some("no_receipt"), Some("Ulf")),
            "Sent, but Ulf hasn't picked it up"
        );
    }

    #[test]
    fn the_thread_has_answers_reports_and_move_notes_in_time_order() {
        let roster = Roster::default();
        let mut comment = message("M-1", KARL, "comment", "Make it quieter\nand smaller");
        comment.at_ms = 60;
        let mut answer = message("M-2", "term:t_Ulf", "answer", "Done.");
        answer.reply_to = Some("M-1".into());
        answer.at_ms = 70;
        let mut question = message("M-3", "term:t_Ulf", "question", "Hide the icon too?");
        question.at_ms = 80;
        let read = CardRead {
            messages: vec![comment, answer, question],
            deliveries: HashMap::from([("M-1".into(), delivery("M-1", "answered", None))]),
        };
        let thread = thread(&read, &card("in_review", Some("Ulf")), &roster);
        let ids: Vec<_> = thread.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["move-2", "M-1", "M-2", "M-3"]);
        assert_eq!(thread[0].text, "Moved it to In review: PR #9 is open");
        assert_eq!(thread[1].author, Author::You);
        assert!(thread[1].receipt.as_deref().unwrap().starts_with("Read "));
        assert_eq!(
            thread[2].answers,
            Some(("M-1".into(), "Make it quieter".into()))
        );
        assert_eq!(thread[3].report, Some(Report::Question));
        // Not live and not buried: named from its node.
        let Author::Dwarf(ulf) = &thread[2].author else {
            panic!("{:?}", thread[2].author)
        };
        assert_eq!(ulf.terminal.as_deref(), Some("t_Ulf"));
    }

    #[test]
    fn a_comment_is_saved_with_its_pictures_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let picture = dir.path().join("shot.png");
        std::fs::write(&picture, b"not really a png").unwrap();
        let mut comments = Comments::start(dir.path().to_path_buf());
        let draft = Draft {
            text: " Look at this ".into(),
            pictures: vec![picture.clone()],
            error: None,
        };
        comments.comment(CardId(1), draft, 5);
        let read = (0..200)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                comments.poll(Some(CardId(1)), 0);
                comments.read.clone()
            })
            .expect("the thread is read back");
        let (card, read) = read;
        assert_eq!(card, CardId(1));
        let [saved] = &read.messages[..] else {
            panic!("{:?}", read.messages)
        };
        assert_eq!(
            (saved.kind.as_str(), saved.text.as_str()),
            ("comment", "Look at this")
        );
        let [copy] = &saved.attachments[..] else {
            panic!("{:?}", saved.attachments)
        };
        assert_ne!(copy, &picture, "the store keeps its own copy");
        assert_eq!(std::fs::read(copy).unwrap(), b"not really a png");
    }

    #[test]
    fn a_comment_that_cant_be_saved_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut comments = Comments::start(dir.path().to_path_buf());
        let draft = Draft {
            text: "With a lost picture".into(),
            pictures: vec![dir.path().join("gone.png")],
            error: None,
        };
        comments.comment(CardId(1), draft.clone(), 5);
        let failed = (0..200).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            comments
                .poll(None, 0)
                .into_iter()
                .find_map(|done| match done {
                    Done::Failed { card, draft, error } => Some((card, draft, error)),
                    Done::Read(..) => None,
                })
        });
        let (card, back, error) = failed.expect("the failure comes back");
        assert_eq!((card, back), (CardId(1), draft));
        assert!(error.starts_with("Not saved"), "{error}");
    }
}
