//! Owned projection, built by the reader thread, never during a frame.
use crate::messages::{Delivery, KARL, Message, Snapshot, State, Status};
use std::collections::{HashMap, HashSet};

#[derive(Debug)]
pub struct Thread {
    pub id: String,
    pub dwarf: String,
    pub messages: Vec<Message>,
    pub state: State,
    pub title: String,
    pub preview: String,
    pub waiting: Option<String>,
    pub settled_in_chat: bool,
}

#[derive(Debug, Default)]
pub struct Dwarf {
    pub waiting: Vec<String>,
    pub with: Vec<String>,
    pub finished: Vec<String>,
    pub statuses: Vec<Status>,
    pub incoming: usize,
}

#[derive(Debug, Default)]
pub struct Model {
    pub dwarves: HashMap<String, Dwarf>,
    pub threads: HashMap<String, Thread>,
    pub roots: HashMap<String, String>,
    pub deliveries: HashMap<String, Delivery>,
    pub aliases: HashMap<String, String>,
    pub open: Vec<Message>,
    pub incomplete: bool,
    pub reports: HashSet<String>,
    pub delivery_lines: HashMap<String, String>,
    pub(super) choices: HashMap<String, super::choices::Choices>,
}

impl Model {
    pub fn from_snapshot(snapshot: Snapshot) -> Self {
        let mut model = Self {
            incomplete: snapshot.incomplete,
            ..Self::default()
        };
        let ids: HashMap<_, _> = snapshot
            .messages
            .iter()
            .map(|m| (m.id.as_str(), m))
            .collect();
        let answered: HashSet<_> = snapshot
            .messages
            .iter()
            .filter_map(|m| m.reply_to.as_deref())
            .collect();
        // Memoize ancestry. A malformed cycle is isolated instead of hanging the reader.
        for m in &snapshot.messages {
            if let Some(id) = &m.report_id {
                model.reports.insert(id.clone());
            }
            if m.kind == "question"
                && let Some(choices) = super::choices::parse(&m.text)
            {
                model.choices.insert(m.id.clone(), choices);
            }
            let dwarf = snapshot.latest(m.dwarf());
            model.aliases.insert(m.dwarf().into(), dwarf.clone());
            let mut chain = Vec::new();
            let mut root = m;
            let mut visiting = HashSet::new();
            let root_id = loop {
                if let Some(id) = model.roots.get(&root.id) {
                    break id.clone();
                }
                if !visiting.insert(&root.id) {
                    break m.id.clone();
                }
                chain.push(root.id.clone());
                match root.reply_to.as_deref().and_then(|id| ids.get(id)) {
                    Some(parent) => root = parent,
                    None => break root.id.clone(),
                }
            };
            for id in chain {
                model.roots.insert(id, root_id.clone());
            }
            let open = matches!(m.kind.as_str(), "question" | "blocked" | "todo")
                && !snapshot.settled.contains_key(&m.id)
                && !answered.contains(m.id.as_str());
            if open {
                model.open.push(m.clone());
            }
            let thread = model
                .threads
                .entry(root_id.clone())
                .or_insert_with(|| Thread {
                    id: root_id,
                    dwarf: dwarf.clone(),
                    messages: Vec::new(),
                    state: State::Settled,
                    title: String::new(),
                    preview: String::new(),
                    waiting: None,
                    settled_in_chat: false,
                });
            if open {
                thread.waiting = Some(m.id.clone());
                thread.state = State::WaitsOnKarl;
            } else if thread.state != State::WaitsOnKarl
                && m.from == KARL
                && !snapshot.settled.contains_key(&m.id)
                && !answered.contains(m.id.as_str())
            {
                thread.state = State::WaitsOnDwarf;
            }
            thread.settled_in_chat |= snapshot.settled.get(&m.id).is_some_and(|s| s.in_chat);
            thread.messages.push(m.clone());
            if m.from != KARL {
                model.dwarves.entry(dwarf).or_default().incoming += 1;
            }
        }
        for status in &snapshot.statuses {
            let dwarf = snapshot.latest(&status.dwarf);
            model.aliases.insert(status.dwarf.clone(), dwarf.clone());
            model
                .dwarves
                .entry(dwarf)
                .or_default()
                .statuses
                .push(status.clone());
        }
        let mut ordered: Vec<_> = model.threads.values_mut().collect();
        ordered.sort_by_key(|t| t.messages.iter().map(|m| m.at_ms).max().unwrap_or(0));
        for thread in ordered.into_iter().rev() {
            thread.messages.sort_by_key(|m| m.at_ms);
            thread.title = line(&thread.messages[0].text);
            let last = &thread.messages.last().unwrap().text;
            thread.preview = if thread.messages.len() == 1 {
                line(last.split_once('\n').map_or("", |(_, rest)| rest))
            } else {
                line(last)
            };
            let dwarf = model.dwarves.entry(thread.dwarf.clone()).or_default();
            match thread.state {
                State::WaitsOnKarl => &mut dwarf.waiting,
                State::WaitsOnDwarf => &mut dwarf.with,
                State::Settled => &mut dwarf.finished,
            }
            .push(thread.id.clone());
        }
        for dwarf in model.dwarves.values_mut() {
            dwarf.statuses.sort_by_key(|s| s.at_ms);
        }
        model.delivery_lines = snapshot
            .deliveries
            .iter()
            .map(|(id, d)| (id.clone(), delivery(Some(d), "{dwarf}")))
            .collect();
        model.deliveries = snapshot.deliveries;
        model
    }

    pub fn latest<'a>(&'a self, dwarf: &'a str) -> &'a str {
        self.aliases.get(dwarf).map_or(dwarf, String::as_str)
    }
    pub fn dwarf(&self, id: &str) -> Option<&Dwarf> {
        self.dwarves.get(self.latest(id))
    }
    pub fn thread(&self, id: &str) -> Option<&Thread> {
        self.threads
            .get(self.roots.get(id).map_or(id, String::as_str))
    }
    pub fn notice(&self, target: &str, body: &str) -> Option<(&str, &str)> {
        if let Some(id) = target.strip_prefix("message:") {
            let thread = self.thread(id)?;
            return Some((&thread.dwarf, id_from_thread(thread, id)));
        }
        let target = if target.starts_with("term:") {
            target.to_owned()
        } else {
            format!("term:{target}")
        };
        self.threads
            .values()
            .filter(|t| t.dwarf == self.latest(&target))
            .flat_map(|t| &t.messages)
            .filter(|m| {
                m.from != KARL
                    && (m.text == body
                        || m.text
                            .strip_prefix(body)
                            .is_some_and(|tail| tail.starts_with('\n')))
            })
            .max_by_key(|m| m.at_ms)
            .map(|m| (self.latest(m.dwarf()), m.id.as_str()))
    }
}

fn id_from_thread<'a>(thread: &'a Thread, id: &str) -> &'a str {
    thread
        .messages
        .iter()
        .find(|m| m.id == id)
        .map_or(&thread.id, |m| &m.id)
}

/// Replace the legacy last-report projection with every still-open stored message.
/// Dismissal is a view filter and never settles a thread.
pub fn merge_needs(
    summary: &mut crate::attention::needs::NeedsSummary,
    model: &Model,
    snapshot: Option<&crate::model::ClanSnapshot>,
    dismissals: &crate::attention::dismissals::Dismissals,
) {
    use crate::attention::needs::{Group, NeedsItem, NeedsKind, NeedsTarget};
    summary
        .items
        .retain(|i| i.report_id().is_none_or(|id| !model.reports.contains(id)));
    for message in &model.open {
        let dwarf = model.latest(message.dwarf());
        let name = snapshot
            .and_then(|s| s.nodes.iter().find(|n| n.id.as_str() == dwarf))
            .map(|n| n.label.as_str())
            .unwrap_or("Dwarf");
        let mut item = NeedsItem {
            key: format!("message:{}", message.id),
            revision: message.id.clone(),
            dismissed: false,
            dwarf: Some((dwarf.into(), name.into())),
            group: Group::Dwarf,
            kind: match message.kind.as_str() {
                "todo" => NeedsKind::Todo,
                "blocked" => NeedsKind::Blocked,
                _ => NeedsKind::Question,
            },
            title: line(&message.text),
            subtitle: name.into(),
            since_ms: Some(message.at_ms),
            urgent: false,
            target: NeedsTarget::Message {
                dwarf: dwarf.into(),
                id: message.id.clone(),
            },
        };
        item.dismissed = dismissals.contains(&item);
        summary.items.push(item);
    }
    summary.items.sort_by_key(|i| {
        (
            i.group,
            !i.urgent,
            i.since_ms.unwrap_or(i64::MAX),
            i.key.clone(),
        )
    });
    summary.urgent = summary
        .items
        .iter()
        .filter(|i| i.urgent && !i.dismissed)
        .count();
}

fn line(text: &str) -> String {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Picture")
        .chars()
        .take(180)
        .collect()
}

pub fn age(now: i64, at: i64) -> String {
    if now.saturating_sub(at) < 60_000 {
        "just now".into()
    } else {
        crate::ui::clan_view::format_age(now - at)
    }
}

pub fn delivery(delivery: Option<&Delivery>, name: &str) -> String {
    use crate::messages::Stage;
    match delivery.map(|d| d.stage) {
        Some(Stage::Read | Stage::Answered) => {
            let at = delivery
                .and_then(|d| d.read_at_ms)
                .unwrap_or_else(|| delivery.unwrap().at_ms);
            let time = jiff::Timestamp::from_millisecond(at)
                .ok()
                .map(|t| {
                    t.to_zoned(jiff::tz::TimeZone::system())
                        .strftime("%H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            format!("Read {time}")
        }
        Some(Stage::Prompt) => "Waits for the prompt above".into(),
        Some(Stage::Lost) => format!("Waits until {name} is raised"),
        Some(Stage::Dead) => format!("{name} is gone"),
        Some(Stage::Waking) => format!("Wakes {name}"),
        Some(Stage::Unverified) => {
            "Stronghold cannot confirm this session. Answer in Chat instead.".into()
        }
        Some(Stage::Retry) => "Could not deliver yet. Will try again.".into(),
        Some(Stage::Interrupted) => {
            "Interrupted before an answer. Reads it at the next step.".into()
        }
        Some(Stage::Sent) => "Reads it at the next step".into(),
        Some(Stage::Sending) => "Sending to the dwarf…".into(),
        Some(Stage::Draft) | None => "Saved. Waiting to deliver.".into(),
    }
}
