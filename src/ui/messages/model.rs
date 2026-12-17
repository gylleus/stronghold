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
    pub old: bool,
    pub unanswered: bool,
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
    open_ids: HashSet<String>,
    notices: HashMap<String, HashMap<String, (i64, String)>>,
    pub incomplete: bool,
    pub reports: HashSet<String>,
    pub report_rules: HashMap<String, (crate::agent_reports::Report, String)>,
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
            .flat_map(|m| snapshot.answer_ids(m))
            .collect();
        let mut ancestry: HashMap<String, Vec<String>> = HashMap::new();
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
            let mut stack = vec![m];
            let mut roots = Vec::new();
            let mut visiting = HashSet::new();
            while let Some(root) = stack.pop() {
                if !visiting.insert(&root.id) {
                    continue;
                }
                if let Some(cached) = ancestry.get(&root.id) {
                    roots.extend(cached.iter().cloned());
                    continue;
                }
                let parents: Vec<_> = snapshot
                    .answer_ids(root)
                    .filter_map(|id| ids.get(id).copied())
                    .collect();
                if parents.is_empty() {
                    roots.push(root.id.clone());
                } else {
                    stack.extend(parents);
                }
            }
            if roots.is_empty() {
                roots.push(m.id.clone());
            }
            roots.sort();
            roots.dedup();
            model.roots.insert(m.id.clone(), roots[0].clone());
            ancestry.insert(m.id.clone(), roots.clone());
            let open = matches!(m.kind.as_str(), "question" | "blocked" | "todo")
                && !snapshot.settled.contains_key(&m.id)
                && !answered.contains(m.id.as_str());
            if open {
                model.open_ids.insert(m.id.clone());
                model.open.push(m.clone());
            }
            for root_id in roots {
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
                        old: false,
                        unanswered: false,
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
                thread.old |= snapshot.settled.get(&m.id).is_some_and(|s| s.old);
                thread.unanswered |= snapshot.settled.get(&m.id).is_some_and(|s| s.unanswered);
                thread.messages.push(m.clone());
            }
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
            if thread.title.is_empty() {
                thread.title = "Picture".into();
            }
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
        for message in snapshot.messages.iter().filter(|m| m.from != KARL) {
            let index = model
                .notices
                .entry(snapshot.latest(message.dwarf()))
                .or_default();
            let mut keys = vec![
                message.text.as_str(),
                message.text.lines().next().unwrap_or_default(),
            ];
            if message.kind == "notify"
                && let Some((_, body)) = message.text.split_once('\n')
            {
                keys.push(body);
            }
            for key in keys {
                let slot = index
                    .entry(key.into())
                    .or_insert_with(|| (message.at_ms, message.id.clone()));
                if message.at_ms > slot.0 {
                    *slot = (message.at_ms, message.id.clone());
                }
            }
        }
        model.delivery_lines = snapshot
            .deliveries
            .iter()
            .map(|(id, d)| (id.clone(), delivery(Some(d), "{dwarf}")))
            .collect();
        model.deliveries = snapshot.deliveries;
        model
    }

    /// Legacy presentation policy survives the move to durable messages.
    /// Call on the reader thread with history first, current reports last.
    pub fn with_reports(
        mut self,
        reports: impl IntoIterator<Item = crate::agent_reports::Report>,
    ) -> Self {
        for mut report in reports {
            if crate::model::label::display_label(&report.label).is_none()
                || report
                    .origin
                    .terminal_handle
                    .as_deref()
                    .or(report.origin.pane_key.as_deref())
                    .or(report.origin.tab_id.as_deref())
                    == Some(report.label.as_str())
            {
                report.label = "Dwarf".into();
            }
            let revision = crate::attention::needs::fingerprint(&report);
            self.report_rules
                .insert(report.id.clone(), (report, revision));
        }
        self
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open_ids.contains(id)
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
    pub fn notice_with_title(&self, target: &str, title: &str, body: &str) -> Option<(&str, &str)> {
        if target.starts_with("message:") {
            return self.notice(target, body);
        }
        self.notice(target, format!("{title}\n{body}").trim_end())
            .or_else(|| self.notice(target, body))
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
        let (_, id) = self.notices.get(self.latest(&target))?.get(body)?;
        let thread = self.thread(id)?;
        Some((&thread.dwarf, id))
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
    now_ms: i64,
) {
    use crate::attention::needs::{Group, NeedsItem, NeedsKind, NeedsTarget};
    summary.items.retain(|i| {
        i.report_id().is_none_or(|id| {
            !model.reports.contains(id)
                || model
                    .report_rules
                    .get(id)
                    .is_some_and(|(r, _)| crate::attention::needs::is_bot_report(r))
        })
    });
    for message in &model.open {
        let dwarf = model.latest(message.dwarf());
        if snapshot.is_some_and(|s| {
            !s.nodes
                .iter()
                .any(|n| n.id.as_str() == dwarf && n.live && !n.is_parked())
        }) {
            continue;
        }
        let legacy = message
            .report_id
            .as_ref()
            .and_then(|id| model.report_rules.get(id));
        if let Some((report, _)) = legacy {
            let reporter = snapshot
                .map(|s| crate::attention::needs::Reporter::of(s, dwarf))
                .unwrap_or(crate::attention::needs::Reporter {
                    live: Some(true),
                    envoy: false,
                });
            if !crate::attention::needs::report_needs_karl(report, reporter, now_ms) {
                continue;
            }
        }
        let name = snapshot
            .and_then(|s| s.nodes.iter().find(|n| n.id.as_str() == dwarf))
            .map(|n| n.label.as_str())
            .unwrap_or("Dwarf");
        let mut item = NeedsItem {
            key: legacy.map_or_else(
                || format!("message:{}", message.id),
                |(r, _)| format!("report:{}", r.id),
            ),
            revision: legacy.map_or_else(|| message.id.clone(), |(_, r)| r.clone()),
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
    summary.items.sort_by(|a, b| {
        (a.group, !a.urgent, a.since_ms.unwrap_or(i64::MAX), &a.key).cmp(&(
            b.group,
            !b.urgent,
            b.since_ms.unwrap_or(i64::MAX),
            &b.key,
        ))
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
        .unwrap_or("")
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

/// Shared delivery wording for the Messages pane and Board comments.
pub fn delivery(delivery: Option<&Delivery>, name: &str) -> String {
    use crate::messages::Stage;
    match delivery.map(|d| d.stage) {
        Some(Stage::Backlog | Stage::ToDo) => "Saved on the card until work starts.".into(),
        Some(Stage::Done) => "Saved as a note. The card is done.".into(),
        Some(Stage::NoOwner) => "Waits for someone to own the card.".into(),
        Some(Stage::CardUnavailable) => "The card is gone, so this wasn't sent.".into(),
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
        Some(Stage::Unverified) => format!("Can't confirm this is still {name}'s session."),
        Some(Stage::NoReceipt) => format!("Sent, but {name} hasn't picked it up."),
        Some(Stage::MultipleReceipts) => {
            "Two sessions show this, so check Chat for the answer.".into()
        }
        Some(Stage::ClosedBeforeAnswer) => {
            format!("{name} read this and closed before answering.")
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
