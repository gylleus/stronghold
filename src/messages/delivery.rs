//! The background poller plans; the serialized action worker rechecks before
//! typing. Sending is a durable lease (also the crash/restart retry timer).
use super::turn::{Cursor, Receipt};
use super::*;
use crate::{
    claude::ClaudeData,
    orca::{AgentIdentity, Terminal},
    prompt::PromptTarget,
    voice::call::turns::TurnEvent,
};
use std::collections::HashSet;

#[derive(Default, Debug)]
pub struct Fleet {
    pub(crate) terminals: Vec<Terminal>,
    pub(crate) parked: HashSet<String>,
    pub(crate) busy_input: HashSet<String>,
    pub(crate) sessions: HashMap<String, (String, PathBuf)>,
    pub(crate) ambiguous: HashSet<String>,
    pub(crate) complete: bool,
}
impl Fleet {
    pub fn capture(data: &crate::clan::ClanData, claude: &ClaudeData, now: i64) -> Self {
        let mut fleet = Self {
            terminals: data.terminals.clone(),
            complete: data.proves_absence(now),
            ..Default::default()
        };
        for t in &fleet.terminals {
            let h = &t.handle;
            if !claude.identity_terminals.iter().any(|a| {
                a.handle == *h && a.pty_id == t.pty_id && a.incarnation_id == t.incarnation_id
            }) {
                continue;
            }
            if claude.codex.get(h).is_some_and(|c| c.rollout.ambiguous) {
                fleet.ambiguous.insert(h.clone());
                continue;
            }
            let Some(path) = claude.prompt_conversation_path(h) else {
                continue;
            };
            let id = match t.effective_identity() {
                Some(AgentIdentity::Claude) => claude
                    .session_by_handle
                    .get(h)
                    .and_then(|m| m.session())
                    .filter(|s| s.transcript_path == path)
                    .map(|s| s.session_id.clone()),
                Some(AgentIdentity::Codex) => claude
                    .codex
                    .get(h)
                    .map(|c| c.rollout.rollout.session_id.clone()),
                _ => None,
            };
            if let Some(id) = id {
                fleet.sessions.insert(h.clone(), (id, path.into()));
            }
        }
        fleet
    }
    fn target(
        &self,
        view: &Snapshot,
        m: &Message,
        lost: &[String],
        approved: Option<&anyway::Override>,
    ) -> Result<(PromptTarget, Option<Cursor>), Stage> {
        let node = view.latest(m.dwarf());
        let Some(t) = view.current_terminal(&node, &self.terminals) else {
            return Err(if lost.contains(&node) {
                Stage::Lost
            } else if self.complete {
                Stage::Dead
            } else {
                Stage::Unverified
            });
        };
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
    pub(super) delivery: Delivery,
    pub(super) text: String,
}
pub enum Plan {
    Wake(String),
    Send(Box<Envelope>),
}

impl Snapshot {
    fn payload(&self, m: &Message) -> Option<String> {
        if m.kind == "chat" {
            return Some(m.text.clone());
        }
        let mut line = if m.kind == "message" && m.reply_to.is_none() {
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

impl Delivery {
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
        }
    }
    pub(super) fn receipt(
        &self,
        text: &str,
        since: i64,
        now: i64,
        current: Option<&Path>,
    ) -> io::Result<Option<Receipt>> {
        let mut error = None;
        for cursor in &self.cursors {
            // Still look for a receipt in the former session after a
            // summon, but its queue cannot deliver to the new terminal.
            let former = current.is_some_and(|p| p != cursor.path);
            match cursor.scan(text, since, now) {
                Ok(receipt) if receipt.read_at.is_some() || (receipt.queued && !former) => {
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
}

#[derive(PartialEq)]
struct Version {
    files: [Option<(u64, std::time::SystemTime)>; 3],
    live: Vec<(String, Option<String>)>,
}
impl Poller {
    pub fn poll(&mut self, store: &Store, fleet: &Fleet, now: i64) -> io::Result<Vec<Plan>> {
        let version = Version {
            files: [FILE, "fallen.json", crate::risen::FILE].map(|name| {
                let meta = store.dir.join(name).metadata().ok()?;
                Some((meta.len(), meta.modified().ok()?))
            }),
            live: fleet
                .terminals
                .iter()
                .map(|t| {
                    (
                        format!("term:{}", t.handle),
                        fleet.sessions.get(&t.handle).map(|(id, _)| id.clone()),
                    )
                })
                .collect(),
        };
        if self.version.as_ref() != Some(&version) {
            (self.lost, self.view) = store.reconcile(&version.live, now)?;
            self.version = Some(version);
        }
        store.plan(fleet, now, &self.view, &self.lost)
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
        let node = format!("term:{handle}");
        let parent = self.write(|w| {
            let Some(parent) = w
                .view
                .messages
                .iter()
                .filter(|m| {
                    m.kind == "question"
                        && m.at_ms <= at
                        && w.view.latest(m.dwarf()) == node
                        && (w.view.is_open(m)
                            || w.view
                                .settled
                                .get(&m.id)
                                .is_some_and(|s| s.in_chat && s.at_ms >= at)
                                && !w
                                    .view
                                    .messages
                                    .iter()
                                    .any(|r| r.reply_to.as_ref() == Some(&m.id)))
                })
                .max_by_key(|m| m.at_ms)
                .map(|m| m.id.clone())
            else {
                return Ok(None);
            };
            let id = w.add(Message {
                at_ms: at,
                from: KARL.into(),
                to: node,
                kind: "chat".into(),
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
    ) -> io::Result<Vec<Plan>> {
        let mut plans = vec![];
        let mut queued = HashSet::new();
        for m in view
            .messages
            .iter()
            .filter(|m| m.from == KARL && !view.settled.contains_key(&m.id))
        {
            let Some(text) = view.payload(m) else {
                continue;
            };
            let previous = view.deliveries.get(&m.id);
            let mut d = previous
                .cloned()
                .unwrap_or_else(|| Delivery::new(&m.id, now, Stage::Unverified));
            if self.check_attempt(m, &d, &text, now)? {
                continue;
            }
            let target = fleet.target(view, m, lost, d.approved());
            let current = target
                .as_ref()
                .ok()
                .and_then(|(_, c)| c.as_ref())
                .map(|c| c.path.as_path());
            match d.receipt(&text, m.at_ms, now, current) {
                Ok(Some(r)) => {
                    self.observe(m, d, r, now)?;
                    continue;
                }
                Err(e) => {
                    log::debug!("message receipt unavailable: {e}");
                    continue;
                }
                Ok(None) => {}
            }
            if d.read_at_ms.is_some()
                || m.kind == "chat"
                || !queued.insert(view.latest(m.dwarf()))
                || now < d.retry_at_ms
            {
                continue;
            }
            d.at_ms = now;
            if d.approved().is_none() {
                d.anyway = match &target {
                    Err(Stage::Unverified) => view
                        .current_terminal(m.dwarf(), &fleet.terminals)
                        .filter(|t| fleet.ambiguous.contains(&t.handle))
                        .and_then(anyway::Override::hold),
                    _ => None,
                };
            }
            match &target {
                Err(stage) => {
                    if *stage == Stage::Waking {
                        plans.push(Plan::Wake(view.latest(m.dwarf())))
                    }
                    if previous.is_some_and(|p| p.stage == *stage && p.anyway == d.anyway) {
                        continue;
                    }
                    d.stage = *stage;
                }
                Ok((_, cursor)) => {
                    if let Some(cursor) = cursor
                        && !d
                            .cursors
                            .iter()
                            .any(|c| c.session == cursor.session && c.path == cursor.path)
                    {
                        d.cursors.push(cursor.clone());
                    }
                    d.stage = Stage::Sending;
                    d.attempts = d.attempts.saturating_add(1);
                    d.retry_at_ms = now + (15_000_i64 << (d.attempts - 1).min(5));
                }
            }
            let saved = self.write(|w| {
                if w.view.deliveries.get(&m.id) != previous || w.view.settled.contains_key(&m.id) {
                    return Ok(false);
                }
                w.push(Record::Delivery(d.clone()))?;
                Ok(true)
            })?;
            if saved && let Ok((target, cursor)) = target {
                plans.push(Plan::Send(Box::new(Envelope {
                    target,
                    cursor,
                    delivery: d,
                    text,
                })));
            }
        }
        Ok(plans)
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
                .any(|p| p.report_id.is_some() && p.reply_to.as_ref() == Some(&m.id));
            // Some rollouts record the MCP call indirectly. Only use
            // timestamps as evidence when both boundaries came from the
            // session, and only for this exact sender.
            let ids: Vec<_> = w
                .view
                .messages
                .iter()
                .filter(|p| {
                    if p.report_id.is_none()
                        || p.reply_to.is_some()
                        || p.at_ms < m.at_ms
                        || p.at_ms > at.saturating_add(1000)
                    {
                        return false;
                    }
                    let during = r
                        .started_at
                        .zip(r.ended_at)
                        .is_some_and(|(start, end)| p.at_ms >= start && p.at_ms <= end);
                    (r.reports.contains(&p.text) || during)
                        && w.view.latest(p.dwarf()) == w.view.latest(m.dwarf())
                })
                .map(|p| p.id.clone())
                .collect();
            for id in ids {
                w.push(Record::Joined {
                    id,
                    reply_to: m.id.clone(),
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
                    w.add(Message {
                        at_ms: at,
                        from: m.to.clone(),
                        to: KARL.into(),
                        kind: kind.into(),
                        text,
                        reply_to: Some(m.id.clone()),
                        card: m.card.clone(),
                        source: Some(format!("answer:{}", m.id)),
                        ..Default::default()
                    })?;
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
