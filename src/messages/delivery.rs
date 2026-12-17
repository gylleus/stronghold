//! The background poller plans; the serialized action worker rechecks before
//! typing. Sending is a durable lease (also the crash/restart retry timer).
use super::turn::{Cursor, Receipt};
use super::*;
use crate::{
    claude::ClaudeData, orca::Terminal, prompt::PromptTarget, voice::call::turns::TurnEvent,
};
use std::{
    collections::HashSet,
    sync::{Arc, Weak},
};

pub(super) const MAX_ATTEMPTS: u32 = 2;

#[derive(Default, Debug)]
pub struct Fleet {
    pub(crate) terminals: Vec<Terminal>,
    pub(crate) owners: Vec<crate::board::Owner>,
    pub(crate) parked: HashSet<String>,
    pub(crate) busy_input: HashSet<String>,
    pub(crate) sessions: HashMap<String, (String, PathBuf)>,
    pub(crate) ambiguous: HashSet<String>,
    pub(crate) recent: Arc<Vec<crate::codex::Rollout>>,
    pub(crate) complete: bool,
    pub(crate) polled_at: Option<i64>,
}
impl Fleet {
    pub fn capture(data: &crate::clan::ClanData, claude: &ClaudeData, now: i64) -> Self {
        let mut fleet = Self {
            terminals: data.terminals.clone(),
            recent: claude.message_sessions.recent.clone(),
            complete: data.proves_absence(now),
            polled_at: data.terminals_polled_at_ms,
            ..Default::default()
        };
        for t in &fleet.terminals {
            let h = &t.handle;
            if !claude.identity_terminals.iter().any(|a| {
                a.handle == *h
                    && a.agent_started_ms == t.agent_started_ms
                    && a.pty_id == t.pty_id
                    && a.incarnation_id == t.incarnation_id
            }) {
                continue;
            }
            if claude.message_sessions.ambiguous.contains(h) {
                fleet.ambiguous.insert(h.clone());
            } else if let Some(session) = claude.message_sessions.verified.get(h) {
                fleet.sessions.insert(h.clone(), session.clone());
            }
        }
        fleet
    }
    fn target(
        &self,
        view: &Snapshot,
        m: &Message,
        lost: &[String],
        delivery: &Delivery,
    ) -> Result<(PromptTarget, Option<Cursor>), Stage> {
        let approved = delivery.approved();
        let node = view.latest(delivery.recipient(m));
        let Some(t) = view.current_terminal(&node, &self.terminals) else {
            return Err(if lost.contains(&node) {
                Stage::Lost
            } else if self.complete {
                Stage::Dead
            } else {
                Stage::Unverified
            });
        };
        if view.replaced(&node, m) {
            return Err(Stage::Dead);
        }
        let h = &t.handle;
        if approved.is_some_and(|a| !a.matches(t)) {
            return Err(Stage::Unverified);
        }
        if self.parked.contains(h) {
            return Err(Stage::Waking);
        }
        if self.busy_input.contains(h) {
            return Err(Stage::Draft);
        }
        let target = PromptTarget::from_terminal(t).ok_or(Stage::Unverified)?;
        if approved.is_some() {
            return Ok((target, None));
        }
        let (id, path) = self.sessions.get(h).ok_or(Stage::Unverified)?;
        if !t.connected
            || !t.writable
            || view.session(&node) != Some(id.as_str())
            || self.sessions.values().filter(|(s, _)| s == id).count() != 1
        {
            return Err(Stage::Unverified);
        }
        let offset = path.metadata().map_err(|_| Stage::Unverified)?.len();
        Ok((
            target,
            Some(Cursor {
                session: id.clone(),
                path: path.clone(),
                offset,
            }),
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub target: PromptTarget,
    pub(super) cursor: Option<Cursor>,
    pub(super) started_ms: Option<i64>,
    pub(super) previous: Option<Delivery>,
    pub(super) delivery: Delivery,
    pub(super) text: String,
    // Lives through the plan queue, action worker and result queue.
    pending: Arc<()>,
}
pub enum Plan {
    Wake(String),
    Send(Box<Envelope>),
}

impl Snapshot {
    pub(super) fn payload(&self, m: &Message, delivery: &Delivery) -> Option<String> {
        if m.kind == "chat" {
            return Some(m.text.clone());
        }
        let mut line = if m.kind == "comment" {
            format!(
                "Karl comments on {} \"{}\" ({}): {}",
                m.card.as_deref()?,
                delivery.route.as_ref()?.title,
                m.id,
                m.text
            )
        } else if m.kind == "message" && m.reply_to.is_none() {
            m.text.clone()
        } else {
            let p = self.message(m.reply_to.as_deref()?)?;
            let kind = if p.kind == "question" {
                "question"
            } else {
                "message"
            };
            let quote: String = p
                .text
                .chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect();
            format!(
                "Karl answers your {kind} \"{quote}\" ({}): {}",
                p.id, m.text
            )
        };
        for path in &m.attachments {
            line.push_str(&format!("\nPicture: {}", path.display()));
        }
        Some(line)
    }
}

fn mark(text: &mut String, m: &Message) {
    // The card prefix already carries this message's own unique id.
    if m.kind == "comment" {
        return;
    }
    // Leave the entire Picture line usable as a path.
    text.push(if m.attachments.is_empty() { ' ' } else { '\n' });
    text.push_str(&format!("({})", m.id));
}

impl Delivery {
    pub(super) fn exhausted(&self, now: i64) -> bool {
        self.read_at_ms.is_none() && self.attempts >= MAX_ATTEMPTS && now >= self.retry_at_ms
    }
    fn new(id: &str, now: i64, stage: Stage) -> Self {
        Self {
            id: id.into(),
            at_ms: now,
            stage,
            attempts: 0,
            retry_at_ms: 0,
            read_at_ms: None,
            cursors: vec![],
            anyway: None,
            typed_into: None,
            typed_started_ms: None,
            route: None,
        }
    }
    pub(super) fn receipt(
        &self,
        text: &str,
        since: i64,
        now: i64,
        current: Option<&Path>,
        target: Option<(&PromptTarget, Option<i64>)>,
    ) -> io::Result<Option<Receipt>> {
        let mut error = None;
        for cursor in &self.cursors {
            // Still look for a receipt in the former session after a
            // summon, but its queue cannot deliver to the new terminal.
            let former = current.is_some_and(|p| p != cursor.path);
            match cursor.scan(text, since, now) {
                Ok(receipt)
                    if receipt.read_at.is_some()
                        || (receipt.queued
                            && !former
                            && target.is_some_and(|(t, start)| {
                                self.typed_into.as_ref() == Some(t)
                                    && self.typed_started_ms == start
                            })) =>
                {
                    return Ok(Some(receipt));
                }
                Ok(_) => {}
                Err(e) if former && e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => error = Some(e),
            }
        }
        match error {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }
}

/// Reuse the decoded log between app ticks. Any process can append, so
/// the fingerprint is sampled before the locked read, never afterwards.
#[derive(Default)]
pub struct Poller {
    version: Option<Version>,
    view: Snapshot,
    lost: Vec<String>,
    absent: HashMap<String, i64>,
    checks: HashMap<String, Check>,
}

#[derive(Default)]
struct Check {
    pending: Weak<()>,
    next: i64,
    count: usize,
}

impl Check {
    fn reserve(&mut self, now: i64) -> Option<Arc<()>> {
        if self.pending.upgrade().is_some() || now < self.next {
            return None;
        }
        let pending = Arc::new(());
        self.pending = Arc::downgrade(&pending);
        self.next = now + [2_000, 5_000, 15_000, 30_000][self.count.min(3)];
        self.count += 1;
        Some(pending)
    }
}

#[derive(PartialEq)]
struct Version {
    files: [Option<(u64, std::time::SystemTime)>; 4],
    owners: Option<Vec<crate::board::Owner>>,
    live: Vec<identity::Live>,
}
impl Poller {
    pub fn poll(&mut self, store: &Store, fleet: &Fleet, now: i64) -> io::Result<Vec<Plan>> {
        let version = Version {
            owners: fleet.complete.then(|| fleet.owners.clone()),
            files: [
                FILE,
                "fallen.json",
                crate::risen::FILE,
                crate::board::BOARD_FILE,
            ]
            .map(|name| {
                let meta = store.dir.join(name).metadata().ok()?;
                Some((meta.len(), meta.modified().ok()?))
            }),
            live: fleet
                .terminals
                .iter()
                .map(|t| {
                    identity::Live::from_terminal(
                        t,
                        fleet.sessions.get(&t.handle).map(|(id, _)| id.clone()),
                    )
                })
                .collect(),
        };
        if self.version.as_ref() != Some(&version) {
            (self.lost, self.view) = store.reconcile(&version.live, now)?;
            if fleet.complete
                && let Some(board) = store.board()
            {
                let matches = self.view.named_matches(&board, fleet, &self.lost);
                if matches != self.view.named_owners {
                    store.write(|w| w.push(Record::NamedOwners { matches }))?;
                }
            }
            self.version = Some(version);
        }
        let view = &self.view;
        self.checks.retain(|id, _| !view.settled.contains_key(id));
        let polled = fleet.polled_at.unwrap_or(now);
        self.absent.retain(|node, _| {
            fleet.complete
                && !self.lost.contains(node)
                && view.latest(node) == *node
                && view.current_terminal(node, &fleet.terminals).is_none()
        });
        for m in view.messages.iter().filter(|m| {
            (m.from == KARL || m.kind == "question") && !view.settled.contains_key(&m.id)
        }) {
            let node = view.latest(m.dwarf());
            if fleet.complete
                && node.starts_with("term:")
                && !self.lost.contains(&node)
                && view.current_terminal(&node, &fleet.terminals).is_none()
            {
                self.absent.entry(node).or_insert(polled);
            }
        }
        let closed = |node: &str| {
            self.absent
                .get(&view.latest(node))
                .is_some_and(|since| polled - since >= crate::attention::CLOSED_SETTLE_MS)
        };
        for m in view.messages.iter().filter(|m| {
            m.kind == "question"
                && !view.settled.contains_key(&m.id)
                && closed(m.dwarf())
                && view.is_open(m)
        }) {
            store.write(|w| w.unanswered(&m.id, now))?;
        }
        store.plan(fleet, now, view, &self.lost, closed, &mut self.checks)
    }
}

impl Store {
    /// Copy only successful Stronghold composer submissions, never raw keys,
    /// voice, mail or another agent's terminal send. Target the newest open
    /// question at submission time, even if a report arrived during the send.
    pub(crate) fn chat(
        &self,
        handle: &str,
        text: &str,
        at: i64,
        session: Option<(String, PathBuf)>,
    ) -> io::Result<()> {
        if text.trim_start().starts_with(['/', '!']) {
            return Ok(());
        }
        let node = format!("term:{handle}");
        let parent = self.write(|w| {
            let Some((parent, card)) = w
                .view
                .messages
                .iter()
                .filter(|m| {
                    m.kind == "question"
                        && m.at_ms <= at
                        && w.view.latest(m.dwarf()) == node
                        // finish_reply can acknowledge before Chat records the send.
                        && w.view.settled.get(&m.id).is_none_or(|s| s.at_ms >= at)
                        && !w.view.messages.iter().any(|r| r.reply_to.as_ref() == Some(&m.id))
                })
                .max_by_key(|m| m.at_ms)
                .map(|m| (m.id.clone(), m.card.clone()))
            else {
                return Ok(None);
            };
            let id = w.add(Message {
                at_ms: at,
                from: KARL.into(),
                to: node,
                kind: "chat".into(),
                card,
                text: text.into(),
                reply_to: Some(parent.clone()),
                ..Default::default()
            })?;
            let mut d = Delivery::new(&id, at, Stage::Sent);
            if let Some((session, path)) = session {
                d.cursors.push(Cursor {
                    session,
                    path,
                    offset: 0,
                })
            }
            w.push(Record::Delivery(d))?;
            Ok(Some(parent))
        })?;
        if let Some(id) = parent {
            self.acknowledge(&id)
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn poll(&self, fleet: &Fleet, now: i64) -> io::Result<Vec<Plan>> {
        Poller::default().poll(self, fleet, now)
    }

    fn plan(
        &self,
        fleet: &Fleet,
        now: i64,
        view: &Snapshot,
        lost: &[String],
        is_closed: impl Fn(&str) -> bool,
        checks: &mut HashMap<String, Check>,
    ) -> io::Result<Vec<Plan>> {
        let mut plans = vec![];
        let mut queued = HashSet::new();
        let board = std::cell::OnceCell::new();
        for m in view
            .messages
            .iter()
            .filter(|m| m.from == KARL && !view.settled.contains_key(&m.id))
        {
            let mut previous = view.deliveries.get(&m.id).cloned();
            let mut d = previous
                .clone()
                .unwrap_or_else(|| Delivery::new(&m.id, now, Stage::Unverified));
            if m.kind == "comment" && d.attempts == 0 {
                let route = cards::Route::resolve(
                    board.get_or_init(|| self.board()).as_ref(),
                    m,
                    view,
                    fleet,
                    lost,
                );
                // An incomplete list isn't evidence of an owner change. Hold
                // without invalidating the last route, approval or backoff.
                if !fleet.complete
                    && matches!(route, Err(Stage::Unverified))
                    && (d.route.is_some() || d.stage == Stage::Dead)
                {
                    continue;
                }
                if d.route.as_deref() != route.as_ref().ok() {
                    d.anyway = None;
                    d.retry_at_ms = 0;
                    if let Some(check) = checks.get_mut(&m.id) {
                        check.next = 0;
                        check.count = 0;
                    }
                }
                match route {
                    Ok(route) => d.route = Some(Box::new(route)),
                    Err(stage) => {
                        d.route = None;
                        d.stage = stage;
                        d.at_ms = now;
                        self.hold(previous.as_ref(), d)?;
                        continue;
                    }
                }
            }
            let Some(mut text) = view.payload(m, &d) else {
                continue;
            };
            let node = view.latest(d.recipient(m));
            let closed = is_closed(&node);
            let live = view.current_terminal(&node, &fleet.terminals);
            let started_ms = live.and_then(|t| t.agent_started_ms);
            if let Some(a) = d.approved() {
                if a.attempted_at.is_none()
                    && (node != format!("term:{}", a.target.handle)
                        || (fleet.complete && live.is_none())
                        || live.is_some_and(|t| a.replaced(t)))
                {
                    d.anyway = None;
                    d.stage = Stage::Retry;
                    d.retry_at_ms = now;
                    self.hold(previous.as_ref(), d.clone())?;
                    previous = Some(d.clone());
                } else if a.attempted_at.is_some() {
                    mark(&mut text, m);
                    self.check_attempt(m, &d, &text, now, closed, &fleet.recent)?;
                    continue;
                }
            }
            let target = fleet.target(view, m, lost, &d);
            let current = target
                .as_ref()
                .ok()
                .and_then(|(_, c)| c.as_ref())
                .map(|c| c.path.as_path());
            match d.receipt(
                &text,
                m.at_ms,
                now,
                current,
                target.as_ref().ok().map(|(t, _)| (t, started_ms)),
            ) {
                Ok(Some(r)) if !r.queued || !d.exhausted(now) => {
                    if closed && r.read_at.is_some() && r.end.is_none() {
                        self.closed_before_answer(&d, r.read_at, now)?;
                    } else {
                        self.observe(m, d, r, now)?;
                    }
                    continue;
                }
                Err(e) => {
                    log::debug!("message receipt unavailable: {e}");
                    if !(d.exhausted(now) || closed && d.read_at_ms.is_some()) {
                        continue;
                    }
                }
                Ok(_) => {}
            }
            if closed && d.read_at_ms.is_some() {
                self.closed_before_answer(&d, d.read_at_ms, now)?;
                continue;
            }
            if d.exhausted(now) {
                d.stage = Stage::NoReceipt;
                self.hold(previous.as_ref(), d)?;
                continue;
            }
            if d.read_at_ms.is_some() || m.kind == "chat" || now < d.retry_at_ms {
                continue;
            }
            d.at_ms = now;
            if d.attempts > 0
                && let Some(route) = &mut d.route
            {
                if d.stage == Stage::NoReceipt {
                    continue;
                }
                if let Err(stage) =
                    route.retry(board.get_or_init(|| self.board()).as_ref(), m, view)
                {
                    d.stage = stage;
                    d.anyway = None;
                    self.hold(previous.as_ref(), d)?;
                    continue;
                }
            }
            if d.approved().is_none() {
                d.anyway = match &target {
                    Err(Stage::Unverified) => live
                        .filter(|t| fleet.ambiguous.contains(&t.handle))
                        .and_then(anyway::Override::hold),
                    _ => None,
                };
            }
            match target {
                Err(stage) => {
                    if stage == Stage::Waking {
                        plans.push(Plan::Wake(node))
                    }
                    d.stage = stage;
                    self.hold(previous.as_ref(), d)?;
                }
                Ok((target, cursor)) => {
                    if !queued.insert(target.handle.clone()) {
                        // A prior message has this terminal's next screen check.
                        // Don't keep showing a lane or an owner that changed.
                        if m.kind == "comment" {
                            d.stage = Stage::Retry;
                            self.hold(previous.as_ref(), d)?;
                        }
                        continue;
                    }
                    // Plans carry no lease. Only a clear composer can reserve a send.
                    let Some(pending) = checks.entry(m.id.clone()).or_default().reserve(now) else {
                        continue;
                    };
                    if d.approved().is_some() {
                        mark(&mut text, m);
                    }
                    plans.push(Plan::Send(Box::new(Envelope {
                        pending,
                        target,
                        cursor,
                        started_ms,
                        previous,
                        delivery: d,
                        text,
                    })));
                }
            }
        }
        Ok(plans)
    }

    pub(super) fn hold(&self, previous: Option<&Delivery>, d: Delivery) -> io::Result<()> {
        if previous
            .is_some_and(|p| p.stage == d.stage && p.anyway == d.anyway && p.route == d.route)
        {
            return Ok(());
        }
        self.write(|w| {
            if w.view.deliveries.get(&d.id) == previous && !w.view.settled.contains_key(&d.id) {
                w.push(Record::Delivery(d))?;
            }
            Ok(())
        })
    }

    pub(super) fn closed_before_answer(
        &self,
        d: &Delivery,
        read: Option<i64>,
        now: i64,
    ) -> io::Result<()> {
        self.write(|w| {
            if w.view.deliveries.get(&d.id) == Some(d) && !w.view.settled.contains_key(&d.id) {
                let mut end = d.clone();
                end.read_at_ms = end.read_at_ms.or(read);
                end.stage = Stage::ClosedBeforeAnswer;
                end.at_ms = now;
                w.push(Record::Delivery(end))?;
                w.settle(&d.id, now, false)?;
            }
            Ok(())
        })
    }

    pub(super) fn observe(
        &self,
        m: &Message,
        mut d: Delivery,
        r: Receipt,
        now: i64,
    ) -> io::Result<()> {
        let already_read = d.stage == Stage::Read && d.read_at_ms.is_some();
        if (already_read && r.end.is_none() && r.reports.is_empty())
            || (r.queued && d.stage == Stage::Sent)
        {
            return Ok(());
        }
        self.write(|w| {
            if w.view.settled.contains_key(&m.id) || w.view.deliveries.get(&m.id) != Some(&d) {
                return Ok(());
            }
            if r.queued {
                // Claude logged an enqueue. Don't resend or consume the
                // previous turn while waiting for the actual user record.
                d.stage = Stage::Sent;
                return w.push(Record::Delivery(d));
            }
            d.read_at_ms = d.read_at_ms.or(r.read_at);
            d.stage = Stage::Read;
            d.at_ms = now;
            let at = r.ended_at.unwrap_or(now).max(m.at_ms);
            // Join immediately: an ask may itself be waiting for input.
            // Replaying after a crash between Joined and Settled is safe.
            let mut joined = w
                .view
                .messages
                .iter()
                .any(|p| p.report_id.is_some() && w.view.answers(p, &m.id));
            // Some rollouts record the MCP call indirectly. Only use
            // timestamps as evidence when both boundaries came from the
            // session, and only for this exact sender.
            let parent_card = w.view.message(&m.id).and_then(|p| p.card.as_ref());
            let ids: Vec<_> = w
                .view
                .messages
                .iter()
                .filter(|p| {
                    if p.report_id.is_none()
                        || w.view.answers(p, &m.id)
                        || p.at_ms < m.at_ms
                        || p.at_ms > at.saturating_add(1000)
                    {
                        return false;
                    }
                    let during = r
                        .started_at
                        .zip(r.ended_at)
                        .is_some_and(|(start, end)| p.at_ms >= start && p.at_ms <= end);
                    (during || (r.reports.contains(&p.text) && p.reply_to.is_none()))
                        && w.view.latest(p.dwarf()) == w.view.latest(m.dwarf())
                })
                .map(|p| {
                    let recheck = parent_card.is_some() && p.card.as_ref() != parent_card;
                    (p.id.clone(), p.at_ms, recheck)
                })
                .collect();
            let board = std::cell::OnceCell::new();
            let answer_card = |view: &Snapshot, at| {
                let parent = view.message(&m.id)?;
                let b = board.get_or_init(|| self.board()).as_ref()?;
                view.card_for(b, parent.dwarf(), None, at, parent.card.as_deref())
            };
            for (id, reported_at, recheck) in ids {
                // The card may already be Done. None preserves the saved attribution.
                let card = if recheck {
                    answer_card(&w.view, reported_at)
                } else {
                    None
                };
                w.push(Record::Joined {
                    id,
                    reply_to: m.id.clone(),
                    card,
                })?;
                joined = true;
            }
            if let Some(end) = r.end {
                d.stage = Stage::Interrupted;
                if joined {
                    d.stage = Stage::Answered;
                } else if let TurnEvent::Ended { text } = end
                    && !text.trim().is_empty()
                {
                    // A legacy MCP writer may have just appended history.
                    let closed = r.ended_at.or(d.read_at_ms).unwrap_or(now);
                    if !r.reports.is_empty() && now.saturating_sub(closed) < 10_000 {
                        d.stage = Stage::Read;
                        if !already_read {
                            w.push(Record::Delivery(d))?
                        }
                        return Ok(());
                    }
                    let kind = if crate::claude::turns::question_in(&text).is_some() {
                        "question"
                    } else {
                        "answer"
                    };
                    let answer = w.add(Message {
                        at_ms: at,
                        from: m.to.clone(),
                        to: KARL.into(),
                        kind: kind.into(),
                        text,
                        reply_to: Some(m.id.clone()),
                        // Only a card conversation can move to another card.
                        card: m.card.as_ref().and_then(|_| answer_card(&w.view, at)),
                        source: r.answer_key.or_else(|| Some(format!("answer:{}", m.id))),
                        ..Default::default()
                    })?;
                    if w.view.message(&answer).and_then(|a| a.reply_to.as_ref()) != Some(&m.id) {
                        w.push(Record::Joined {
                            id: answer,
                            reply_to: m.id.clone(),
                            card: None,
                        })?;
                    }
                    d.stage = Stage::Answered;
                }
                w.push(Record::Delivery(d))?;
                w.settle(&m.id, at, false)?;
            } else if !already_read {
                w.push(Record::Delivery(d))?;
            }
            Ok(())
        })
    }
}
