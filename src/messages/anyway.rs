//! A one-message exception to the Codex session check. Approval is durable,
//! but isn't consumed until the action worker has passed every other guard.
//! Persisting the attempt *before* terminal I/O favors a missed send over
//! a duplicate after a crash. Never turn a match into a fleet-wide identity.
use super::{turn::Cursor, *};
use crate::{
    claude::sessions::RECENT_WINDOW_MS,
    codex::{RolloutLocator, rollouts::in_worktree},
    orca::{AgentIdentity, OrcaClient, Terminal, processes::AgentProcess},
    prompt::{PromptIo, PromptTarget, guard::OrcaPromptIo},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Override {
    pub target: PromptTarget,
    worktree: String,
    approved_at: Option<i64>,
    attempted_at: Option<i64>,
}

impl Override {
    pub fn hold(t: &Terminal) -> Option<Self> {
        let binding = Self {
            target: PromptTarget::from_terminal(t)?,
            worktree: t.worktree_path.clone().filter(|s| !s.is_empty())?,
            approved_at: None,
            attempted_at: None,
        };
        binding.matches(t).then_some(binding)
    }

    pub fn matches(&self, t: &Terminal) -> bool {
        t.connected
            && t.writable
            && self.target.agent == AgentIdentity::Codex
            && t.worktree_path.as_ref() == Some(&self.worktree)
            && PromptTarget::from_terminal(t).as_ref() == Some(&self.target)
            && matches!(
                t.agent_process,
                AgentProcess::Running {
                    agent: AgentIdentity::Codex,
                    foreground: true
                }
            )
    }

    pub fn candidates(&self, root: PathBuf, now: i64) -> io::Result<Vec<Cursor>> {
        let mut cursors = vec![];
        for rollout in RolloutLocator::new(root).recent(now.saturating_sub(RECENT_WINDOW_MS)) {
            if in_worktree(&rollout.cwd, &self.worktree) {
                cursors.push(Cursor {
                    offset: fs::File::open(&rollout.path)?.metadata()?.len(),
                    path: rollout.path,
                    session: rollout.session_id,
                });
            }
        }
        if cursors.is_empty() {
            return Err(io::Error::other("no Codex sessions available"));
        }
        Ok(cursors)
    }
}

impl Delivery {
    /// Only a positive Codex ambiguity offers the button. Missing evidence,
    /// startup, read failures and previous approvals are not actionable.
    pub fn can_send_anyway(&self) -> bool {
        self.stage == Stage::Unverified
            && self.read_at_ms.is_none()
            && self
                .anyway
                .as_ref()
                .is_some_and(|a| a.approved_at.is_none())
    }

    pub(super) fn approved(&self) -> Option<&Override> {
        self.anyway.as_ref().filter(|a| a.approved_at.is_some())
    }
}

impl Store {
    /// Approve exactly one held message. Calls Orca, so run off the UI thread.
    /// No permission follows a replacement terminal, even after resurrection.
    pub fn send_anyway(&self, reply_id: &str, at_ms: i64) -> io::Result<()> {
        self.approve(reply_id, at_ms, |handle| {
            let client = OrcaClient::new().without_sender_identity();
            OrcaPromptIo { client: &client }
                .identity(handle)
                .map_err(io::Error::other)
        })
    }

    fn approve(
        &self,
        id: &str,
        now: i64,
        live: impl FnOnce(&str) -> io::Result<Terminal>,
    ) -> io::Result<()> {
        let snapshot = self.read()?;
        let held = snapshot
            .deliveries
            .get(id)
            .filter(|d| d.can_send_anyway())
            .ok_or_else(|| io::Error::other("message is not held for an ambiguous session"))?;
        let mut binding = held.anyway.clone().unwrap();
        if !binding.matches(&live(&binding.target.handle)?) {
            return Err(io::Error::other(
                "the original Codex terminal is gone or unavailable",
            ));
        }
        self.write(|w| {
            let m = w
                .view
                .message(id)
                .ok_or_else(|| io::Error::other("unknown message"))?;
            if w.view.settled.contains_key(id)
                || w.view.deliveries.get(id) != Some(held)
                || m.from != KARL
                || m.kind == "chat"
                || w.view.latest(m.dwarf()) != format!("term:{}", binding.target.handle)
            {
                return Err(io::Error::other("message or terminal changed"));
            }
            binding.approved_at = Some(now);
            let mut d = held.clone();
            d.anyway = Some(binding);
            d.stage = Stage::Retry;
            d.at_ms = now;
            d.retry_at_ms = now;
            w.push(Record::Delivery(d))
        })
    }

    /// Compare and consume under the same fsynced log lock. Two workers
    /// racing on an envelope can never both reach terminal send.
    pub(super) fn consume(
        &self,
        expected: &Delivery,
        cursors: Vec<Cursor>,
        now: i64,
    ) -> io::Result<Option<Delivery>> {
        self.write(|w| {
            let Some(binding) = expected.approved() else {
                return Ok(None);
            };
            let id = &expected.id;
            let Some(m) = w.view.message(id) else {
                return Ok(None);
            };
            if w.view.settled.contains_key(id)
                || w.view.deliveries.get(id) != Some(expected)
                || binding.attempted_at.is_some()
                || expected.stage != Stage::Sending
                || w.view.latest(m.dwarf()) != format!("term:{}", binding.target.handle)
                || cursors.is_empty()
                || now >= expected.retry_at_ms
            {
                return Ok(None);
            }
            let mut d = expected.clone();
            d.anyway.as_mut().unwrap().attempted_at = Some(now);
            d.cursors = cursors;
            d.at_ms = now;
            d.retry_at_ms = now + 15_000;
            w.push(Record::Delivery(d.clone()))?;
            Ok(Some(d))
        })
    }

    /// Scan *all* candidates even after Read. A second hit before the turn
    /// closes invalidates attribution. A missing file proves neither outcome.
    pub(super) fn check_attempt(
        &self,
        m: &Message,
        d: &Delivery,
        text: &str,
        now: i64,
    ) -> io::Result<bool> {
        let Some(since) = d.approved().and_then(|a| a.attempted_at) else {
            return Ok(false);
        };
        if d.stage == Stage::MultipleReceipts {
            return Ok(true);
        }
        let mut hit = None;
        let mut unreadable = false;
        let mut multiple = false;
        for cursor in &d.cursors {
            match cursor.scan(text, since, now) {
                Ok(r) if r.read_at.is_some() => {
                    if hit.replace(r).is_some() {
                        multiple = true;
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => unreadable = true,
            }
        }
        let stage = if multiple {
            Stage::MultipleReceipts
        } else if unreadable {
            Stage::Unverified
        } else if let Some(receipt) = hit {
            self.observe(m, d.clone(), receipt, now)?;
            return Ok(true);
        } else if now >= d.retry_at_ms {
            Stage::NoReceipt
        } else {
            return Ok(true);
        };
        if stage != d.stage {
            self.write(|w| {
                if w.view.deliveries.get(&d.id) == Some(d) && !w.view.settled.contains_key(&d.id) {
                    let mut updated = d.clone();
                    updated.at_ms = now;
                    updated.stage = stage;
                    if multiple {
                        updated.read_at_ms = None;
                    }
                    w.push(Record::Delivery(updated))?;
                }
                Ok(())
            })?;
        }
        Ok(true)
    }
}
