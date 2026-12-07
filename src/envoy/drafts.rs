//! Durable approvals. Approved sends and Ledger writes are never retried automatically.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::channel::{OutboundMessage, SendReceipt};
use super::{inbox, secrets};

pub const DRAFTS_FILE: &str = "envoy-drafts.json";

/// The footer of a draft the user approved.
pub fn attribution() -> String {
    super::message::Attribution::Approved.footer()
}

/// The footer of a draft sent under an automatic approval policy.
pub fn auto_attribution() -> String {
    super::message::Attribution::Automatic.footer()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
    Pending,
    Approved,
    Sent,
    Failed,
    Rejected,
    DryRunSent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftKind {
    Reply,
    TaskProposal,
    Outgoing,
    LedgerProposal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyTo {
    pub conversation: String,
    pub ts: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestLink {
    pub id: String,
    pub turn_id: u64,
    pub original_ask: String,
    pub requester: String,
    pub why: String,
    pub agent: bool,
    #[serde(default)]
    pub karl_asked: Option<String>,
}
impl RequestLink {
    pub fn verbatim(&self) -> String {
        format!(
            "Request from {}:\n\n{}",
            self.requester
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>(),
            self.original_ask
        )
    }
}

pub struct DraftUpdate<'a> {
    pub text: &'a str,
    pub rationale: &'a str,
    pub question: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftRevision {
    pub text: String,
    pub rationale: String,
    pub question: Option<String>,
    pub feedback: Option<String>,
    pub revised_ms: i64,
    #[serde(default)]
    pub ledger: Option<super::ledger::Proposal>,
    #[serde(default)]
    pub slack_link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskProposer {
    pub requester: super::requests::Requester,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskOutcome {
    pub draft_id: String,
    pub requester: super::requests::Requester,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub kind: DraftKind,
    #[serde(default)]
    pub content_kind: super::content::ContentKind,
    pub status: DraftStatus,
    pub in_reply_to: Option<ReplyTo>,
    pub thread_ts: Option<String>,
    pub text: String,
    pub rationale: String,
    pub repo: Option<String>,
    pub slack_link: Option<String>,
    #[serde(default)]
    pub ledger_edit_applied: bool,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub error: Option<String>,
    #[serde(default)]
    pub conversation: Option<String>,
    #[serde(default)]
    pub request: Option<RequestLink>,
    #[serde(default)]
    pub receipt: Option<SendReceipt>,
    #[serde(default)]
    pub confirmed_send: bool,
    #[serde(default)]
    pub auto_at_ms: Option<i64>,
    #[serde(default)]
    pub automatic: bool,
    #[serde(default)]
    pub auto_reply: Option<super::auto_reply::Request>,
    #[serde(default)]
    pub manual_approval: bool,
    #[serde(default)]
    pub approved_at: Option<i64>,
    #[serde(default)]
    pub approved_by: Option<String>,
    /// Outbox marker written with new task approvals; legacy approvals never enqueue a notice.
    #[serde(default)]
    pub(crate) task_notice_pending: bool,
    /// The ruling setting at approval, preserved through outbox retries.
    #[serde(default)]
    pub(crate) task_notice_ruling: bool,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub history: Vec<DraftRevision>,
    #[serde(default)]
    pub ledger: Option<super::ledger::Proposal>,
    /// What lets the draft send automatically; set only while `automatic` or after such a send.
    #[serde(default)]
    pub rule: Option<super::settings::Rule>,
    /// An agent route to #agent-comms or a thread the request already posted in, in a channel
    /// verified internal.
    #[serde(default)]
    pub internal_route: bool,
    /// Why a pending draft is waiting for the user.
    #[serde(default)]
    pub hold: Option<String>,
    /// Inbox event id a task proposal came from.
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub proposer: Option<TaskProposer>,
}

impl Draft {
    /// Whether this draft went out (or would have, in dry-run) in `conversation`'s thread
    /// `root`: a reply in it, or the post that started it.
    pub fn posted_in(&self, conversation: &str, root: &str) -> bool {
        if !matches!(self.status, DraftStatus::Sent | DraftStatus::DryRunSent) {
            return false;
        }
        let same = |c: &str| c == conversation;
        let reply = self.in_reply_to.as_ref();
        (reply.is_some_and(|r| same(&r.conversation))
            || self.conversation.as_deref().is_some_and(same)
            || self.receipt.as_ref().is_some_and(|r| same(&r.conversation)))
            && (self.thread_ts.as_deref() == Some(root)
                || reply.is_some_and(|r| r.ts == root)
                || self.receipt.as_ref().is_some_and(|r| r.ts == root))
    }

    pub fn reply(
        in_reply_to: ReplyTo,
        thread_ts: Option<String>,
        text: String,
        rationale: String,
        now: i64,
    ) -> Self {
        Self {
            id: String::new(),
            kind: DraftKind::Reply,
            content_kind: Default::default(),
            status: DraftStatus::Pending,
            in_reply_to: Some(in_reply_to),
            thread_ts,
            text,
            rationale,
            repo: None,
            slack_link: None,
            created_ms: now,
            updated_ms: now,
            error: None,
            conversation: None,
            request: None,
            receipt: None,
            confirmed_send: false,
            auto_at_ms: None,
            automatic: false,
            auto_reply: None,
            manual_approval: false,
            approved_at: None,
            approved_by: None,
            task_notice_pending: false,
            task_notice_ruling: false,
            revision: 0,
            question: None,
            feedback: None,
            history: Vec::new(),
            ledger: None,
            ledger_edit_applied: false,
            rule: None,
            internal_route: false,
            hold: None,
            event: None,
            proposer: None,
        }
    }

    pub fn proposal(
        summary: String,
        repo: Option<String>,
        why: String,
        slack_link: String,
        now: i64,
    ) -> Self {
        Self {
            id: String::new(),
            kind: DraftKind::TaskProposal,
            content_kind: Default::default(),
            status: DraftStatus::Pending,
            in_reply_to: None,
            thread_ts: None,
            text: summary,
            rationale: why,
            repo,
            slack_link: Some(slack_link),
            created_ms: now,
            updated_ms: now,
            error: None,
            conversation: None,
            request: None,
            receipt: None,
            confirmed_send: false,
            auto_at_ms: None,
            automatic: false,
            auto_reply: None,
            manual_approval: false,
            approved_at: None,
            approved_by: None,
            task_notice_pending: false,
            task_notice_ruling: false,
            revision: 0,
            question: None,
            feedback: None,
            history: Vec::new(),
            ledger: None,
            ledger_edit_applied: false,
            rule: None,
            internal_route: false,
            hold: None,
            event: None,
            proposer: None,
        }
    }

    pub fn ledger(
        proposal: super::ledger::Proposal,
        rationale: String,
        link: String,
        now: i64,
    ) -> Self {
        let mut draft = Self::proposal(proposal.text().into(), None, rationale, link, now);
        draft.kind = DraftKind::LedgerProposal;
        draft.manual_approval = true;
        draft.ledger = Some(proposal);
        draft
    }

    pub fn destination(&self) -> Option<&str> {
        self.conversation
            .as_deref()
            .or_else(|| self.in_reply_to.as_ref().map(|r| r.conversation.as_str()))
    }

    pub fn outgoing(
        conversation: String,
        thread_ts: Option<String>,
        text: String,
        rationale: String,
        link: RequestLink,
        now: i64,
    ) -> Self {
        let mut draft = Self::proposal(text, None, rationale, String::new(), now);
        draft.kind = DraftKind::Outgoing;
        draft.conversation = Some(conversation);
        draft.thread_ts = thread_ts;
        draft.slack_link = None;
        draft.request = Some(link);
        draft
    }

    pub fn awaits_user(&self) -> bool {
        self.status == DraftStatus::Pending
            && self.auto_at_ms.is_none()
            && !self.auto_reply.as_ref().is_some_and(|r| r.verifying)
    }
    pub(crate) fn manual_hold(&self) -> Option<&'static str> {
        if self.feedback.is_some() {
            Some("feedback requires manual approval")
        } else if self.question.is_some() {
            Some("a private question is attached")
        } else if self.proposer.is_some() {
            Some("task proposals require approval")
        } else if self.manual_approval {
            Some("manual approval set by the Envoy")
        } else if self.kind == DraftKind::TaskProposal {
            Some("task proposals require approval")
        } else if self.kind == DraftKind::LedgerProposal {
            Some("Ledger proposals require approval")
        } else if self.content_kind != super::content::ContentKind::Factual {
            Some("labelled commitment by the Envoy")
        } else if self.kind == DraftKind::Reply && self.auto_reply.is_none() {
            Some("the Envoy did not request auto-send")
        } else {
            None
        }
    }

    fn explain_pending(&mut self) -> bool {
        if !self.awaits_user()
            || self.hold.is_some()
            || self.auto_reply.as_ref().is_some_and(|r| r.hold.is_some())
        {
            return false;
        }
        self.hold = Some(
            self.manual_hold()
                .unwrap_or("automatic send has not been scheduled")
                .into(),
        );
        true
    }

    fn invalidate_auto_reply(&mut self, reason: &str) {
        self.task_notice_pending = false;
        self.task_notice_ruling = false;
        if let Some(request) = &mut self.auto_reply {
            request.invalidate(reason);
        }
        self.hold = Some(reason.into());
        self.auto_at_ms = None;
        self.automatic = false;
        self.rule = None;
    }
    /// Pending and on its way to an automatic send: scheduled, automatic, or a reply verifying
    /// or verified.
    pub(crate) fn automatic_pending(&self) -> bool {
        self.status == DraftStatus::Pending
            && (self.automatic
                || self.auto_at_ms.is_some()
                || self
                    .auto_reply
                    .as_ref()
                    .is_some_and(|r| r.verifying || r.verified.is_some()))
    }
    /// Clears the verification so the reply is re-checked in full once the Envoy runs; false for
    /// drafts that aren't automatic replies.
    fn recheck_later(&mut self) -> bool {
        match &mut self.auto_reply {
            Some(request) if self.kind == DraftKind::Reply => {
                request.verified = None;
                request.verifying = true;
                self.auto_at_ms = None;
                self.automatic = false;
                self.rule = None;
                true
            }
            _ => false,
        }
    }
    pub(super) fn commitment_wording(&self) -> bool {
        let body = super::message::body(&self.text);
        if self.kind == DraftKind::Reply {
            super::content::answer_needs_approval(body)
        } else {
            // Outside the ruling, dwarf asks get no first-person or name check, so they keep
            // the strict list.
            super::content::needs_approval(body)
        }
    }

    /// The footer of an automatic send: the ruling's or the policy's.
    pub fn automatic_attribution(&self) -> Option<super::message::Attribution> {
        self.automatic
            .then_some(if self.rule == Some(super::settings::Rule::Ruling) {
                super::message::Attribution::Ruling
            } else {
                super::message::Attribution::Automatic
            })
    }

    /// The body that posts: an agent ask's original text, without preamble or signature.
    pub fn sent_body(&self) -> &str {
        super::message::body(
            self.request
                .as_ref()
                .filter(|r| r.agent)
                .map_or(self.text.as_str(), |r| r.original_ask.as_str()),
        )
    }

    /// Eligibility apart from wording and `karl_asked`.
    pub fn auto_eligible(&self) -> Result<(), &'static str> {
        if self.kind == DraftKind::Reply
            && !self
                .auto_reply
                .as_ref()
                .is_some_and(|r| r.verified_for(self))
        {
            return Err("reply is not verified");
        }
        if self.content_kind != super::content::ContentKind::Factual
            || self.question.is_some()
            || self.feedback.is_some()
            || self.manual_approval
            || matches!(
                self.kind,
                DraftKind::TaskProposal | DraftKind::LedgerProposal
            )
        {
            return Err("this draft requires manual approval");
        }
        match &self.request {
            Some(r) if !r.agent => Err("person destinations wait for the user"),
            Some(r) if self.text != r.original_ask && self.text != r.verbatim() => {
                Err("agent asks must keep their original text")
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn verified_decision(&self) -> bool {
        self.kind == DraftKind::Reply
            && self.request.is_none()
            && self.auto_reply.as_ref().is_some_and(|r| r.decided)
    }

    pub fn allows_auto(&self) -> bool {
        self.auto_eligible().is_ok()
            && if self.rule == Some(super::settings::Rule::Ruling) {
                // No user id here; scheduling and the due-time re-check ran the full rule.
                let check = if self.verified_decision() {
                    super::content::ruling_needs_approval_decided
                } else {
                    super::content::ruling_needs_approval
                };
                check(self.sent_body(), &crate::user::name(), "").is_none()
            } else {
                self.request.as_ref().is_none_or(|r| r.karl_asked.is_none())
                    && !self.commitment_wording()
            }
    }

    /// Whose name signs the post: the requesting dwarf's, else the Envoy's.
    pub(crate) fn signer(&self) -> &str {
        self.request
            .as_ref()
            .map_or("Envoy", |r| r.requester.as_str())
    }

    pub fn outbound(&self) -> Result<OutboundMessage, String> {
        self.validate()?;
        if self.kind == DraftKind::LedgerProposal {
            return Err("Ledger proposals cannot be sent to Slack".into());
        }
        let conversation = self.destination().ok_or("Draft is a task proposal")?;
        let attribution = if let Some(automatic) = self.automatic_attribution() {
            automatic
        } else if self.approved_at.is_some() && self.approved_by.is_some() {
            super::message::Attribution::Approved
        } else {
            super::message::Attribution::Unapproved
        };
        let text = super::message::render(self.sent_body(), attribution, self.signer());
        Ok(OutboundMessage {
            conversation: conversation.into(),
            thread_ts: self.thread_ts.clone(),
            text,
        })
    }

    pub fn king_request(&self) -> String {
        if let Some(proposer) = &self.proposer {
            let url = proposer
                .url
                .as_ref()
                .map(|u| format!("\nURL: {u}"))
                .unwrap_or_default();
            return format!(
                "{user} approved this task proposed by {name}:\n{summary}\nProposer: {node}\nRepository: {repo}\nWhy: {why}{url}",
                user = crate::user::name(),
                name = proposer.requester.label,
                summary = self.text,
                node = crate::model::NodeId::terminal(proposer.requester.handle()).0,
                repo = self.repo.as_deref().unwrap_or("unspecified"),
                why = self.rationale,
            );
        }
        let link = self.slack_link.as_deref().unwrap_or("");
        let source = match super::settings::Source::of_reference(link) {
            super::settings::Source::Slack => "Slack",
            super::settings::Source::Gmail => "Email",
        };
        format!(
            "{user} approved this task proposed by the Envoy:\n{}\nRepository: {}\nWhy: {}\n{source}: {link}",
            self.text,
            self.repo.as_deref().unwrap_or("unspecified"),
            self.rationale,
            user = crate::user::name()
        )
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(proposer) = &self.proposer {
            if self.kind != DraftKind::TaskProposal {
                return Err("Only task proposals may have a proposer".into());
            }
            if let Some(url) = &proposer.url {
                if !crate::notify::agent::is_web_url(url) {
                    return Err("url must be an HTTP(S) URL".into());
                }
                secrets::scan(url)?;
            }
        }
        match (&self.ledger, self.kind) {
            (Some(proposal), DraftKind::LedgerProposal) => {
                proposal.validate(
                    &self.rationale,
                    self.slack_link.as_deref().unwrap_or_default(),
                )?;
                if self.text != proposal.text() {
                    return Err("Ledger content does not match the proposal".into());
                }
            }
            (None, DraftKind::LedgerProposal) | (Some(_), _) => {
                return Err("Ledger proposal kind mismatch".into());
            }
            (None, _) => {}
        }
        if let Some(request) = &self.auto_reply {
            for source in &request.sources {
                secrets::scan(&source.reference)?;
            }
        }
        if self.automatic && !self.allows_auto() {
            return Err("This draft requires manual approval".into());
        }
        if let Some(link) = &self.request
            && link.agent
            && self.text != link.verbatim()
        {
            return Err("Agent requests must preserve the original ask verbatim".into());
        }
        if let Some(conversation) = &self.conversation {
            super::slack::validate_conversation(conversation)?;
        }
        if self
            .question
            .as_ref()
            .is_some_and(|q| q.trim().is_empty() || q.len() > 10_000)
        {
            return Err("Question must contain 1–10000 bytes".into());
        }
        if self.text.trim().is_empty() {
            return Err("Draft text is empty".into());
        }
        if self.text.len() > 40_000 {
            return Err("Draft text exceeds 40000 bytes".into());
        }
        for s in [
            Some(self.text.as_str()),
            Some(self.rationale.as_str()),
            self.question.as_deref(),
            self.feedback.as_deref(),
            self.repo.as_deref(),
            self.slack_link.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            secrets::scan(s)?;
        }
        if let Some(target) = &self.in_reply_to {
            super::slack::validate_conversation(&target.conversation)?;
            super::slack::validate_ts(&target.ts)?;
        }
        if let Some(ts) = &self.thread_ts {
            super::slack::validate_ts(ts)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Saved {
    next_id: u64,
    drafts: Vec<Draft>,
    #[serde(default)]
    task_outcomes: Vec<TaskOutcome>,
    #[serde(default)]
    ledger_reservations: Vec<super::ledger::Reservation>,
}

pub struct DraftQueue {
    path: PathBuf,
    saved: Saved,
    restarted_automatic: usize,
    resume: Vec<String>,
    resume_since_ms: Option<i64>,
}

impl DraftQueue {
    pub fn load(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let mut wire: serde_json::Value = inbox::load(&path).map_err(|e| e.to_string())?;
        let mut upgraded = false;
        if let Some(drafts) = wire
            .get_mut("drafts")
            .and_then(serde_json::Value::as_array_mut)
        {
            for draft in drafts {
                if draft.get("confirmed_send").is_none()
                    && draft["status"] == "sent"
                    && draft["receipt"]["ts"]
                        .as_str()
                        .is_some_and(|ts| super::slack::validate_ts(ts).is_ok())
                {
                    draft["confirmed_send"] = true.into();
                    upgraded = true;
                }
            }
        }
        let saved = if wire.is_null() {
            Saved::default()
        } else {
            serde_json::from_value(wire).map_err(|e| e.to_string())?
        };
        let mut queue = Self {
            path,
            saved,
            restarted_automatic: 0,
            resume: Vec::new(),
            resume_since_ms: None,
        };
        let mut interrupted = upgraded;
        for draft in &mut queue.saved.drafts {
            if !draft.automatic_pending() {
                continue;
            }
            interrupted = true;
            if draft.recheck_later() {
                queue.resume.push(draft.id.clone());
            } else {
                draft.invalidate_auto_reply("automatic reply paused after restart");
                queue.restarted_automatic += 1;
            }
        }
        for draft in &mut queue.saved.drafts {
            if draft.status == DraftStatus::Approved {
                draft.status = if draft.kind == DraftKind::LedgerProposal {
                    DraftStatus::Pending
                } else {
                    DraftStatus::Failed
                };
                draft.error = Some(if draft.kind == DraftKind::LedgerProposal {
                    "Outcome unknown: app restarted during Ledger write; check the entry before approving again".into()
                } else {
                    "Outcome unknown: app restarted mid-send; check delivery before creating another draft".into()
                });
                interrupted = true;
            }
        }
        for draft in &mut queue.saved.drafts {
            interrupted |= draft.explain_pending();
        }
        if interrupted {
            queue.save()?;
        }
        Ok(queue)
    }

    pub fn drafts(&self) -> &[Draft] {
        &self.saved.drafts
    }
    pub fn take_restarted_automatic(&mut self) -> usize {
        std::mem::take(&mut self.restarted_automatic)
    }
    /// When the replies awaiting a re-check started waiting; `None` when none wait.
    pub(crate) fn resume_since(&mut self, now: i64) -> Option<i64> {
        (!self.resume.is_empty()).then(|| *self.resume_since_ms.get_or_insert(now))
    }
    pub(crate) fn take_resume(&mut self) -> Vec<String> {
        // A new wait starts its own window.
        self.resume_since_ms = None;
        std::mem::take(&mut self.resume)
    }
    pub(crate) fn resuming(&self, id: &str) -> bool {
        self.resume.iter().any(|r| r == id)
    }
    /// Sends pending automatic replies back to a full re-check; other automatic drafts don't
    /// need the session and keep their schedule.
    /// A failed write keeps the change in memory, so send authority isn't restored.
    pub(crate) fn requeue_auto_replies(&mut self) -> Result<(), String> {
        let mut requeued = false;
        for draft in &mut self.saved.drafts {
            if draft.automatic_pending() && draft.recheck_later() {
                requeued = true;
                if !self.resume.contains(&draft.id) {
                    self.resume.push(draft.id.clone());
                }
            }
        }
        if !requeued {
            return Ok(());
        }
        // A loss starts its own wait, even while an earlier one runs.
        self.resume_since_ms = None;
        self.save()
    }

    pub fn task_outcomes(&self) -> &[TaskOutcome] {
        &self.saved.task_outcomes
    }

    pub fn task_outcome_delivered(&mut self, id: &str) -> Result<(), String> {
        let old = self.saved.clone();
        self.saved.task_outcomes.retain(|o| o.draft_id != id);
        self.commit(old)
    }

    fn record_task_outcome(&mut self, id: &str) {
        let Some(draft) = self.get(id) else { return };
        let Some(proposer) = &draft.proposer else {
            return;
        };
        let outcome = match draft.status {
            DraftStatus::Rejected => "declined your task proposal; nothing was sent to the King",
            DraftStatus::Sent => "approved your task proposal and sent it to the King",
            DraftStatus::Failed => {
                "approved your task proposal, but delivery to the King was not confirmed"
            }
            _ => return,
        };
        let outcome = TaskOutcome {
            draft_id: id.into(),
            requester: proposer.requester.clone(),
            text: format!(
                "Task proposal {id}: {} {outcome}: {}",
                crate::user::name(),
                draft.text
            ),
        };
        self.saved.task_outcomes.push(outcome);
    }

    pub fn get(&self, id: &str) -> Option<&Draft> {
        self.saved.drafts.iter().find(|d| d.id == id)
    }
    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        if self.get(id).is_some_and(|d| {
            d.kind == DraftKind::LedgerProposal && d.status == DraftStatus::Approved
        }) {
            return Err("Wait for the Ledger write to finish before deleting this proposal".into());
        }
        let old = self.saved.clone();
        self.saved.drafts.retain(|d| d.id != id);
        self.commit(old)
    }

    pub fn pending_count(&self) -> usize {
        self.saved.drafts.iter().filter(|d| d.awaits_user()).count()
    }

    pub fn create(&mut self, mut draft: Draft) -> Result<Draft, String> {
        if let Some(link) = &draft.request
            && let Some(existing) = self.saved.drafts.iter().find(|d| {
                d.request
                    .as_ref()
                    .is_some_and(|r| r.id == link.id && r.turn_id == link.turn_id)
            })
        {
            return Ok(existing.clone());
        }
        draft.validate()?;
        draft.explain_pending();
        if let Some(proposal) = &draft.ledger {
            self.check_ledger_title(&proposal.title, "", draft.created_ms)?;
            if self
                .saved
                .ledger_reservations
                .iter()
                .filter(|r| draft.created_ms.saturating_sub(r.at_ms) < 3_600_000)
                .count()
                >= 6
            {
                return Err("Global Ledger proposal limit: six per hour".into());
            }
        }
        let old = self.saved.clone();
        self.saved.next_id += 1;
        draft.id = format!("envoy-draft-{}", self.saved.next_id);
        if let Some(proposal) = &draft.ledger {
            self.saved
                .ledger_reservations
                .retain(|r| draft.created_ms.saturating_sub(r.at_ms) < 3_600_000);
            self.saved
                .ledger_reservations
                .push(super::ledger::Reservation {
                    id: draft.id.clone(),
                    title: proposal.title.trim().to_lowercase(),
                    at_ms: draft.created_ms,
                });
        }
        self.saved.drafts.push(draft.clone());
        self.commit(old)?;
        Ok(draft)
    }

    /// Feedback is durable work; it never authorizes sending the current draft.
    pub fn feedback(
        &mut self,
        id: &str,
        revision: u64,
        text: &str,
        now: i64,
    ) -> Result<(), String> {
        if text.trim().is_empty() || text.len() > 10_000 {
            return Err("Feedback must contain 1–10000 bytes".into());
        }
        secrets::scan(text)?;
        let old = self.saved.clone();
        let d = self.pending_mut(id)?;
        if d.revision != revision || d.feedback.is_some() {
            return Err("Draft changed; review the latest version first".into());
        }
        d.invalidate_auto_reply("draft received feedback");
        d.feedback = Some(text.into());
        d.revision += 1;
        d.updated_ms = now;
        d.manual_approval = true;
        d.auto_at_ms = None;
        d.automatic = false;
        self.commit(old)
    }

    pub fn revise(
        &mut self,
        id: &str,
        revision: u64,
        update: DraftUpdate<'_>,
        now: i64,
    ) -> Result<Draft, String> {
        if self
            .get(id)
            .is_some_and(|d| d.kind == DraftKind::LedgerProposal)
        {
            return Err("Use envoy_revise_ledger for Ledger proposals".into());
        }
        self.revise_content(id, revision, update, None, now)
    }

    pub fn revise_ledger(
        &mut self,
        id: &str,
        revision: u64,
        proposal: super::ledger::Proposal,
        rationale: &str,
        link: &str,
        now: i64,
    ) -> Result<Draft, String> {
        if self
            .get(id)
            .is_none_or(|d| d.kind != DraftKind::LedgerProposal)
        {
            return Err("Not a Ledger proposal".into());
        }
        if self.get(id).is_some_and(|d| d.feedback.is_none()) {
            return Err("Ledger revisions require pending feedback".into());
        }
        self.check_ledger_title(&proposal.title, id, now)?;
        let text = proposal.text().to_owned();
        self.revise_content(
            id,
            revision,
            DraftUpdate {
                text: &text,
                rationale,
                question: None,
            },
            Some((proposal, link)),
            now,
        )
    }

    fn revise_content(
        &mut self,
        id: &str,
        revision: u64,
        update: DraftUpdate<'_>,
        ledger: Option<(super::ledger::Proposal, &str)>,
        now: i64,
    ) -> Result<Draft, String> {
        let DraftUpdate {
            text,
            rationale,
            question,
        } = update;
        let old = self.saved.clone();
        let d = self.pending_mut(id)?;
        if d.revision != revision {
            return Err("Draft changed; read envoy_drafts before revising".into());
        }
        let mut revised = d.clone();
        revised.history.push(DraftRevision {
            text: d.text.clone(),
            rationale: d.rationale.clone(),
            question: d.question.clone(),
            feedback: d.feedback.clone(),
            revised_ms: now,
            ledger: d.ledger.clone(),
            slack_link: d.slack_link.clone(),
        });
        if let Some((proposal, link)) = ledger {
            revised.ledger = Some(proposal);
            revised.slack_link = Some(link.into());
        }
        revised.ledger_edit_applied = false;
        revised.approved_at = None;
        revised.approved_by = None;
        revised.text = text.into();
        revised.rationale = rationale.into();
        revised.question = question.map(str::to_owned);
        revised.feedback = None;
        revised.revision += 1;
        revised.updated_ms = now;
        revised.manual_approval = true;
        revised.auto_at_ms = None;
        revised.invalidate_auto_reply("draft was revised");
        revised.validate()?;
        *d = revised.clone();
        if let Some(proposal) = &revised.ledger
            && let Some(reservation) = self
                .saved
                .ledger_reservations
                .iter_mut()
                .find(|r| r.id == id)
        {
            reservation.title = proposal.title.trim().to_lowercase();
        }
        self.commit(old)?;
        Ok(revised)
    }

    pub fn edit(&mut self, id: &str, text: &str, now: i64) -> Result<(), String> {
        if self
            .get(id)
            .is_some_and(|d| d.kind == DraftKind::LedgerProposal)
        {
            return Err("Use feedback to revise a Ledger proposal".into());
        }
        let old = self.saved.clone();
        let d = self.pending_mut(id)?;
        if d.feedback.is_some() {
            return Err("Waiting for the Envoy to revise this draft".into());
        }
        let mut edited = d.clone();
        edited.invalidate_auto_reply("draft was edited");
        edited.text = text.into();
        edited.validate()?;
        *d = edited;
        d.updated_ms = now;
        d.revision += 1;
        self.commit(old)
    }

    pub fn reject(&mut self, id: &str, now: i64) -> Result<(), String> {
        self.reject_with_mode(id, false, now)
    }

    pub fn reject_with_mode(&mut self, id: &str, dry_run: bool, now: i64) -> Result<(), String> {
        let old = self.saved.clone();
        let d = self.pending_mut(id)?;
        d.invalidate_auto_reply("draft was declined");
        d.status = DraftStatus::Rejected;
        d.updated_ms = now;
        if !dry_run {
            self.record_task_outcome(id);
        }
        self.commit(old)
    }

    pub fn begin_approval(
        &mut self,
        id: &str,
        edited_text: Option<&str>,
        dry_run: bool,
        now: i64,
    ) -> Result<Draft, String> {
        self.begin_approval_with_ruling(id, edited_text, dry_run, false, now)
    }

    pub(crate) fn begin_approval_with_ruling(
        &mut self,
        id: &str,
        edited_text: Option<&str>,
        dry_run: bool,
        ruling: bool,
        now: i64,
    ) -> Result<Draft, String> {
        if self
            .get(id)
            .is_some_and(|d| d.kind == DraftKind::LedgerProposal)
        {
            return Err("Ledger approval requires the displayed revision".into());
        }
        self.approve(id, edited_text, dry_run, ruling, now)
    }

    pub fn approve_ledger(
        &mut self,
        id: &str,
        revision: u64,
        dry_run: bool,
        now: i64,
    ) -> Result<Draft, String> {
        let draft = self.get(id).ok_or("Unknown proposal")?;
        if draft.kind != DraftKind::LedgerProposal || draft.revision != revision {
            return Err("Proposal changed; review the latest version first".into());
        }
        if draft.ledger_edit_applied {
            return Err(
                "Edit already applied; check the Ledger and request a revised proposal".into(),
            );
        }
        self.approve(id, None, dry_run, false, now)
    }

    fn approve(
        &mut self,
        id: &str,
        edited_text: Option<&str>,
        dry_run: bool,
        ruling: bool,
        now: i64,
    ) -> Result<Draft, String> {
        let old = self.saved.clone();
        let d = self.pending_mut(id)?;
        if d.feedback.is_some() {
            return Err("Waiting for the Envoy to revise this draft".into());
        }
        let mut approved = d.clone();
        if approved.automatic && edited_text.is_some() {
            return Err("Edit cancels automatic approval".into());
        }
        if let Some(text) = edited_text {
            approved.text = text.into();
        }
        approved.validate()?;
        if approved.kind == DraftKind::LedgerProposal {
            approved.error = None;
        }
        approved.status = if dry_run {
            DraftStatus::DryRunSent
        } else {
            DraftStatus::Approved
        };
        approved.updated_ms = now;
        if !approved.automatic {
            approved.approved_at = Some(now);
            approved.approved_by = Some(crate::user::name());
            approved.task_notice_pending =
                approved.kind == DraftKind::TaskProposal && approved.proposer.is_none();
            approved.task_notice_ruling = approved.task_notice_pending && ruling;
        }
        *d = approved.clone();
        self.commit(old)?;
        Ok(approved)
    }

    pub fn finish(&mut self, id: &str, result: Result<(), String>, now: i64) -> Result<(), String> {
        self.finish_result(id, result, false, now)
    }

    pub(crate) fn task_notice_queued(&mut self, id: &str) -> Result<(), String> {
        let old = self.saved.clone();
        if let Some(draft) = self.saved.drafts.iter_mut().find(|d| d.id == id) {
            draft.task_notice_pending = false;
            draft.task_notice_ruling = false;
        }
        self.commit(old)
    }

    pub fn finish_ledger(
        &mut self,
        id: &str,
        result: Result<(), super::ledger::DeliveryError>,
        now: i64,
    ) -> Result<(), String> {
        let edit_applied = matches!(result, Err(super::ledger::DeliveryError::ProvenanceAppend));
        self.finish_result(id, result.map_err(|e| e.to_string()), edit_applied, now)
    }

    fn finish_result(
        &mut self,
        id: &str,
        result: Result<(), String>,
        edit_applied: bool,
        now: i64,
    ) -> Result<(), String> {
        let old = self.saved.clone();
        let d = self
            .saved
            .drafts
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or("Unknown draft")?;
        if d.status != DraftStatus::Approved {
            return Err("Draft is not awaiting delivery".into());
        }
        d.status = if result.is_ok() {
            DraftStatus::Sent
        } else if d.kind == DraftKind::LedgerProposal {
            DraftStatus::Pending
        } else {
            DraftStatus::Failed
        };
        d.ledger_edit_applied = edit_applied;
        d.error = result.err().map(|error| {
            if d.kind == DraftKind::LedgerProposal {
                let advice = if edit_applied {
                    "Check the entry; give feedback for a revised proposal before approving."
                } else {
                    "Check the entry before approving again; the outcome may be unknown."
                };
                if edit_applied {
                    format!("{error}. {advice}")
                } else {
                    format!("Ledger write not confirmed: {error}. {advice}")
                }
            } else {
                error
            }
        });
        d.updated_ms = now;
        self.record_task_outcome(id);
        self.commit(old)
    }

    pub fn finish_receipt(
        &mut self,
        id: &str,
        result: Result<SendReceipt, String>,
        now: i64,
    ) -> Result<(), String> {
        let old = self.saved.clone();
        let d = self
            .saved
            .drafts
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or("Unknown draft")?;
        if d.status != DraftStatus::Approved {
            return Err("Draft is not awaiting delivery".into());
        }
        match result {
            Ok(receipt) => {
                d.confirmed_send = true;
                d.receipt = Some(receipt);
                d.status = DraftStatus::Sent;
            }
            Err(e) => {
                d.error = Some(e);
                d.status = DraftStatus::Failed;
            }
        }
        d.updated_ms = now;
        self.commit(old)
    }

    pub(crate) fn auto_reply_state(
        &mut self,
        id: &str,
        request: super::auto_reply::Request,
    ) -> Result<(), String> {
        let old = self.saved.clone();
        self.pending_mut(id)?.auto_reply = Some(request);
        self.commit(old)
    }
    pub(crate) fn cancel_auto_reply(
        &mut self,
        id: &str,
        reason: &str,
        acknowledged: bool,
    ) -> Result<(), String> {
        if let Some(d) = self.saved.drafts.iter_mut().find(|d| d.id == id) {
            if d.status == DraftStatus::Approved && !acknowledged {
                return Ok(());
            }
            if acknowledged && d.status == DraftStatus::Approved {
                d.status = DraftStatus::Pending;
                // A cancelled manual send needs a new approval.
                d.approved_at = None;
                d.approved_by = None;
            }
            if d.status == DraftStatus::Pending {
                d.invalidate_auto_reply(reason);
            }
        }
        // A failed save must not restore permission to send in this process.
        self.save()
    }

    /// Schedules or pauses `id`, keeping the rule it was scheduled under.
    pub fn schedule(&mut self, id: &str, at: Option<i64>) -> Result<(), String> {
        let rule = self.get(id).and_then(|d| d.rule);
        self.schedule_rule(id, at, rule)
    }

    /// Like [`Self::schedule`], recording which `rule` lets the draft send.
    pub fn schedule_rule(
        &mut self,
        id: &str,
        at: Option<i64>,
        rule: Option<super::settings::Rule>,
    ) -> Result<(), String> {
        let old = self.saved.clone();
        let d = self.pending_mut(id)?;
        if at.is_none() {
            d.invalidate_auto_reply(if d.kind == DraftKind::Reply {
                "automatic reply paused"
            } else {
                "automatic send paused"
            });
            return self.save();
        }
        d.rule = rule;
        if !d.allows_auto() {
            self.saved = old;
            return Err("This draft requires manual approval".into());
        }
        d.auto_at_ms = at;
        d.automatic = true;
        d.hold = None;
        self.commit(old)
    }

    /// Records why the ruling doesn't send `id` automatically.
    pub(crate) fn hold(&mut self, id: &str, reason: &str) -> Result<(), String> {
        let old = self.saved.clone();
        self.pending_mut(id)?.hold = Some(reason.into());
        self.commit(old)
    }

    pub fn decline(&mut self, id: &str, reason: &str, now: i64) -> Result<(), String> {
        let old = self.saved.clone();
        let d = self
            .saved
            .drafts
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or("Unknown draft")?;
        if !matches!(d.status, DraftStatus::Pending | DraftStatus::Failed) {
            return Err("Only unsent drafts can be declined".into());
        }
        d.invalidate_auto_reply("draft was declined");
        d.status = DraftStatus::Rejected;
        d.error = Some(reason.into());
        d.updated_ms = now;
        self.commit(old)
    }
    pub fn resolve_failed(
        &mut self,
        id: &str,
        receipt: SendReceipt,
        now: i64,
    ) -> Result<(), String> {
        super::slack::validate_conversation(&receipt.conversation)?;
        super::slack::validate_ts(&receipt.ts)?;
        let old = self.saved.clone();
        let d = self
            .saved
            .drafts
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or("Unknown draft")?;
        if d.status != DraftStatus::Failed || d.destination() != Some(&receipt.conversation) {
            return Err("Receipt does not resolve failed draft".into());
        }
        d.status = DraftStatus::Sent;
        d.receipt = Some(receipt);
        d.error = None;
        d.updated_ms = now;
        self.commit(old)
    }

    fn check_ledger_title(&self, title: &str, id: &str, now: i64) -> Result<(), String> {
        let title = title.trim().to_lowercase();
        if self
            .saved
            .ledger_reservations
            .iter()
            .any(|r| r.id != id && r.title == title && now.saturating_sub(r.at_ms) < 3_600_000)
            || self.drafts().iter().any(|d| {
                d.id != id
                    && matches!(d.status, DraftStatus::Pending | DraftStatus::Approved)
                    && d.ledger
                        .as_ref()
                        .is_some_and(|p| p.title.trim().to_lowercase() == title)
            })
        {
            return Err("Duplicate Ledger proposal title".into());
        }
        Ok(())
    }

    fn pending_mut(&mut self, id: &str) -> Result<&mut Draft, String> {
        let d = self
            .saved
            .drafts
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or("Unknown draft")?;
        if d.status != DraftStatus::Pending {
            return Err("Only pending drafts can be changed or approved".into());
        }
        Ok(d)
    }
    fn save(&self) -> Result<(), String> {
        inbox::save(&self.path, &self.saved).map_err(|e| e.to_string())
    }
    fn commit(&mut self, old: Saved) -> Result<(), String> {
        if let Err(e) = self.save() {
            self.saved = old;
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_pending_replies_gain_a_reason_without_an_auto_reply_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut draft = Draft::reply(
            ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            Some("1.000001".into()),
            "The cache stores entries.".into(),
            "Read in code.".into(),
            1,
        );
        draft.content_kind = super::super::content::ContentKind::Factual;
        draft.id = "draft-1".into();
        inbox::save(
            &path,
            &Saved {
                next_id: 1,
                drafts: vec![draft],
                ..Default::default()
            },
        )
        .unwrap();
        let mut queue = DraftQueue::load(&path).unwrap();
        let held = queue.get("draft-1").unwrap();
        assert_eq!(
            held.hold.as_deref(),
            Some("the Envoy did not request auto-send")
        );
        assert!(held.auto_reply.is_none() && held.auto_at_ms.is_none());
        queue.hold("draft-1", "channel is shared").unwrap();
        let loaded = DraftQueue::load(&path).unwrap();
        assert_eq!(
            loaded.get("draft-1").unwrap().hold.as_deref(),
            Some("channel is shared")
        );
    }

    #[test]
    fn a_ruling_send_rechecks_the_hard_rule_at_send_time() {
        let link = RequestLink {
            id: "request".into(),
            turn_id: 1,
            original_ask: "Karl decided to go with option B".into(),
            requester: "Build dwarf".into(),
            why: "status".into(),
            agent: true,
            karl_asked: None,
        };
        let mut draft = Draft::outgoing(
            super::super::settings::AGENT_COMMS.into(),
            None,
            link.verbatim(),
            "routed".into(),
            link,
            1,
        );
        draft.content_kind = super::super::content::ContentKind::Factual;
        draft.automatic = true;
        draft.rule = Some(super::super::settings::Rule::Ruling);
        assert!(!draft.allows_auto());
        assert!(draft.outbound().is_err());
        draft.request.as_mut().unwrap().original_ask = "#12 merged at 09:00 UTC".into();
        draft.text = draft.request.as_ref().unwrap().verbatim();
        assert!(draft.allows_auto());
    }

    #[test]
    fn drafts_saved_before_the_ruling_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut queue = DraftQueue::load(&path).unwrap();
        let draft = queue
            .create(Draft::reply(
                ReplyTo {
                    conversation: "C123".into(),
                    ts: "1.000001".into(),
                },
                None,
                "CI passed".into(),
                "fixture".into(),
                1,
            ))
            .unwrap();
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for field in ["rule", "internal_route", "hold"] {
            saved["drafts"][0].as_object_mut().unwrap().remove(field);
        }
        std::fs::write(&path, saved.to_string()).unwrap();
        let loaded = DraftQueue::load(&path).unwrap();
        assert_eq!(loaded.get(&draft.id), Some(&draft));
    }
    #[test]
    fn approved_request_removes_dwarf_header_and_handwritten_signature() {
        let ask = crate::user::fill("Review #209.\n\n— Captain Flake, {user}'s AI agent");
        let link = RequestLink {
            id: "request".into(),
            turn_id: 1,
            original_ask: ask,
            requester: "Mr. Rollout".into(),
            why: "Review".into(),
            agent: true,
            karl_asked: Some("Send this review".into()),
        };
        let dir = tempfile::tempdir().unwrap();
        let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let draft = queue
            .create(Draft::outgoing(
                "C123".into(),
                None,
                link.verbatim(),
                "Review".into(),
                link,
                1,
            ))
            .unwrap();
        let approved = queue.begin_approval(&draft.id, None, false, 2).unwrap();
        assert_eq!(
            approved.outbound().unwrap().text,
            format!(
                "Review #209.\n\n{}",
                super::super::message::Attribution::Approved.named_footer("Mr. Rollout")
            )
        );
    }

    #[test]
    fn approval_trail_requires_a_durable_manual_click_and_stays_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut queue = DraftQueue::load(&path).unwrap();
        let ask = format!(
            "sha abc012def\n```rust\nlet n = 42;\n```\n\n{}\n  ",
            attribution()
        );
        let link = RequestLink {
            id: "request".into(),
            turn_id: 1,
            original_ask: ask.clone(),
            requester: "Build dwarf".into(),
            why: "Review".into(),
            agent: true,
            karl_asked: Some("Send the exact details".into()),
        };
        let draft = Draft::outgoing(
            "C123".into(),
            None,
            link.verbatim(),
            "Review".into(),
            link,
            1,
        );
        let draft = queue.create(draft).unwrap();
        assert!(!draft.allows_auto());
        assert!(queue.schedule(&draft.id, Some(2)).is_err());
        assert_eq!(
            draft.outbound().unwrap().text,
            format!(
                "sha abc012def\n```rust\nlet n = 42;\n```\n\n{}",
                super::super::message::Attribution::Unapproved.named_footer("Build dwarf")
            )
        );
        let mut forged = draft.clone();
        forged.automatic = true;
        assert_eq!(
            forged.outbound().unwrap_err(),
            "This draft requires manual approval"
        );
        queue.edit(&draft.id, &draft.text, 2).unwrap();
        let approved = queue.begin_approval(&draft.id, None, false, 1234).unwrap();
        assert_eq!(approved.approved_at, Some(1234));
        assert_eq!(approved.approved_by, Some(crate::user::name()));
        let outbound = approved.outbound().unwrap();
        assert_eq!(
            outbound.text,
            format!(
                "sha abc012def\n```rust\nlet n = 42;\n```\n\n{}",
                super::super::message::Attribution::Approved.named_footer("Build dwarf")
            )
        );
        let loaded = DraftQueue::load(&path).unwrap();
        let persisted = loaded.get(&draft.id).unwrap();
        assert_eq!(persisted.approved_at, Some(1234));
        assert_eq!(persisted.approved_by, approved.approved_by);

        let mut person = draft.clone();
        person.request.as_mut().unwrap().agent = false;
        person.text = "A personal message".into();
        person.approved_at = Some(1234);
        person.approved_by = approved.approved_by.clone();
        assert_eq!(
            person.outbound().unwrap().text,
            format!(
                "A personal message\n\n{}",
                super::super::message::Attribution::Approved.named_footer("Build dwarf")
            )
        );
        person.request.as_mut().unwrap().karl_asked = None;
        person.text = person.request.as_ref().unwrap().original_ask.clone();
        assert!(!person.allows_auto());

        let mut legacy = serde_json::to_value(draft).unwrap();
        legacy.as_object_mut().unwrap().remove("approved_at");
        legacy.as_object_mut().unwrap().remove("approved_by");
        legacy["request"]
            .as_object_mut()
            .unwrap()
            .remove("karl_asked");
        let legacy: Draft = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.approved_at, None);
        assert_eq!(legacy.approved_by, None);
        assert_eq!(legacy.request.unwrap().karl_asked, None);
    }

    fn reply() -> Draft {
        let mut draft = Draft::reply(
            ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            Some("1.000001".into()),
            "Ready".into(),
            "Requested status".into(),
            1,
        );
        draft.content_kind = super::super::content::ContentKind::Factual;
        draft.auto_reply = Some(super::super::auto_reply::Request {
            verified: Some(super::super::auto_reply::Verified {
                revision: draft.revision,
                thread: draft.thread_ts.clone(),
            }),
            ..Default::default()
        });
        draft
    }
    #[test]
    fn legacy_approved_tasks_do_not_acquire_a_notification_outbox() {
        let mut value = serde_json::to_value(Draft::proposal(
            "Run the check".into(),
            None,
            "Requested".into(),
            "https://example.slack.com/archives/C123/p1000001".into(),
            1,
        ))
        .unwrap();
        value["status"] = "sent".into();
        value["approved_at"] = 2.into();
        value.as_object_mut().unwrap().remove("task_notice_pending");
        value.as_object_mut().unwrap().remove("task_notice_ruling");
        let draft: Draft = serde_json::from_value(value).unwrap();
        assert!(!draft.task_notice_pending);
        assert!(!draft.task_notice_ruling);
    }

    #[test]
    fn feedback_and_revision_clear_the_app_verified_decision_flag() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let mut draft = reply();
        draft.auto_reply = Some(super::super::auto_reply::Request {
            decided: true,
            ..Default::default()
        });
        let draft = queue.create(draft).unwrap();
        assert!(draft.verified_decision());
        queue
            .feedback(&draft.id, draft.revision, "Clarify the fact", 2)
            .unwrap();
        let feedback = queue.get(&draft.id).unwrap();
        assert!(!feedback.verified_decision());
        let revised = queue
            .revise(
                &draft.id,
                feedback.revision,
                DraftUpdate {
                    text: "The cache is empty.",
                    rationale: "Checked",
                    question: None,
                },
                3,
            )
            .unwrap();
        assert!(!revised.verified_decision());
    }

    #[test]
    fn feedback_and_revisions_are_atomic_validated_and_never_auto_sent() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let d = queue.create(reply()).unwrap();
        queue.schedule(&d.id, Some(20)).unwrap();
        let before = queue.drafts().to_vec();
        for text in ["  ", "ghp_123456789012345678901234567890"] {
            assert!(queue.feedback(&d.id, 0, text, 2).is_err());
            assert_eq!(queue.drafts(), before);
        }
        assert!(queue.feedback(&d.id, 99, "Ask for a link", 2).is_err());
        queue.feedback(&d.id, 0, "Ask for a link", 2).unwrap();
        assert!(queue.schedule(&d.id, Some(3)).is_err());
        assert!(queue.begin_approval(&d.id, None, true, 3).is_err());
        assert!(queue.feedback(&d.id, 1, "Overwrite", 3).is_err());
        let pending = queue.drafts().to_vec();
        for (text, question) in [
            ("", None),
            ("A secret ghp_123456789012345678901234567890", None),
            ("Okay", Some(" ")),
        ] {
            assert!(
                queue
                    .revise(
                        &d.id,
                        1,
                        DraftUpdate {
                            text,
                            rationale: "why",
                            question
                        },
                        3
                    )
                    .is_err()
            );
            assert_eq!(queue.drafts(), pending);
        }
        let saved_path = queue.path.clone();
        queue.path = dir.path().into(); // A directory cannot be replaced by the saved file.
        assert!(
            queue
                .revise(
                    &d.id,
                    1,
                    DraftUpdate {
                        text: "Link please?",
                        rationale: "Requested",
                        question: None
                    },
                    3
                )
                .is_err()
        );
        assert_eq!(
            queue.drafts(),
            pending,
            "save failure must retain feedback and old text"
        );
        queue.path = saved_path;
        let revised = queue
            .revise(
                &d.id,
                1,
                DraftUpdate {
                    text: "Link please?",
                    rationale: "Requested",
                    question: None,
                },
                3,
            )
            .unwrap();
        assert!(revised.manual_approval && !revised.allows_auto());
        assert_eq!(
            revised.history[0].feedback.as_deref(),
            Some("Ask for a link")
        );
        queue.reject(&d.id, 4).unwrap();
        assert!(queue.feedback(&d.id, 2, "Too late", 5).is_err());
        assert!(
            queue
                .revise(
                    &d.id,
                    2,
                    DraftUpdate {
                        text: "Too late",
                        rationale: "why",
                        question: None
                    },
                    5
                )
                .is_err()
        );
    }

    #[test]
    fn old_drafts_load_and_agent_requests_stay_verbatim_through_revision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut legacy = serde_json::to_value(reply()).unwrap();
        for field in ["revision", "question", "feedback", "history"] {
            legacy.as_object_mut().unwrap().remove(field);
        }
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({"next_id":1,"drafts":[legacy]})).unwrap(),
        )
        .unwrap();
        let mut queue = DraftQueue::load(&path).unwrap();
        assert_eq!(queue.drafts()[0].revision, 0);
        assert!(queue.drafts()[0].history.is_empty());
        let link = RequestLink {
            id: "r1".into(),
            turn_id: 1,
            original_ask: "Exact ask".into(),
            karl_asked: None,
            requester: "Dwarf".into(),
            why: "Needed".into(),
            agent: true,
        };
        let d = queue
            .create(Draft::outgoing(
                "C123".into(),
                None,
                link.verbatim(),
                "why".into(),
                link,
                1,
            ))
            .unwrap();
        queue.feedback(&d.id, 0, "Rewrite it", 2).unwrap();
        assert!(
            queue
                .revise(
                    &d.id,
                    1,
                    DraftUpdate {
                        text: "Changed ask",
                        rationale: "why",
                        question: None
                    },
                    3
                )
                .is_err()
        );
        queue
            .revise(
                &d.id,
                1,
                DraftUpdate {
                    text: &d.text,
                    rationale: "Must preserve the ask",
                    question: Some("Decline and request a new ask?"),
                },
                3,
            )
            .unwrap();
        assert_eq!(queue.get(&d.id).unwrap().text, d.text);
    }

    #[test]
    fn unclassified_legacy_drafts_and_misclassified_commitments_cannot_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let mut legacy = serde_json::to_value(reply()).unwrap();
        legacy.as_object_mut().unwrap().remove("content_kind");
        let legacy: Draft = serde_json::from_value(legacy).unwrap();
        let draft = queue.create(legacy).unwrap();
        assert!(queue.schedule(&draft.id, Some(1)).is_err());
        let mut promise = reply();
        promise.text = "Karl will handle it".into();
        let draft = queue.create(promise).unwrap();
        assert!(queue.schedule(&draft.id, Some(1)).is_err());
    }

    fn dwarf_ask(text: &str) -> Draft {
        let link = RequestLink {
            id: "request".into(),
            turn_id: 1,
            original_ask: text.into(),
            requester: "Build dwarf".into(),
            why: "Status".into(),
            agent: true,
            karl_asked: None,
        };
        let mut draft = Draft::outgoing(
            "C0AGENTS".into(),
            None,
            link.verbatim(),
            "Status".into(),
            link,
            1,
        );
        draft.content_kind = super::super::content::ContentKind::Factual;
        draft
    }

    #[test]
    fn dwarf_asks_keep_the_strict_wording_check() {
        let text = "The revert in #13 ended the alert.";
        let mut answer = reply();
        answer.text = text.into();
        assert!(answer.allows_auto());
        assert!(!dwarf_ask(text).allows_auto());
        assert!(dwarf_ask("Which build is live?").allows_auto());
    }

    #[test]
    fn restart_rechecks_automatic_replies_and_pauses_dwarf_asks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut queue = DraftQueue::load(&path).unwrap();
        let answer = queue.create(reply()).unwrap();
        queue.schedule(&answer.id, Some(5)).unwrap();
        // Verified but not yet scheduled when the app stopped.
        let checked = queue.create(reply()).unwrap();
        let ask = queue.create(dwarf_ask("Which build is live?")).unwrap();
        queue.schedule(&ask.id, Some(5)).unwrap();
        let mut queue = DraftQueue::load(&path).unwrap();
        let resumed = queue.get(&answer.id).unwrap();
        assert!(resumed.auto_reply.as_ref().unwrap().verifying);
        assert!(resumed.auto_reply.as_ref().unwrap().verified.is_none());
        assert!(resumed.auto_at_ms.is_none() && !resumed.automatic);
        assert_eq!(resumed.updated_ms, answer.updated_ms);
        assert!(queue.get(&ask.id).unwrap().awaits_user());
        assert_eq!(queue.take_restarted_automatic(), 1);
        assert_eq!(queue.resume_since(7), Some(7));
        assert_eq!(queue.resume_since(9), Some(7));
        assert!(
            queue
                .get(&checked.id)
                .unwrap()
                .auto_reply
                .as_ref()
                .unwrap()
                .verifying
        );
        assert_eq!(queue.take_resume(), [answer.id, checked.id]);
        assert_eq!(queue.resume_since(10), None);
    }

    #[test]
    fn manual_decisions_stay_manual_after_edit_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut queue = DraftQueue::load(&path).unwrap();
        let mut decision = reply();
        decision.manual_approval = true;
        let draft = queue.create(decision).unwrap();
        assert!(queue.schedule(&draft.id, Some(2)).is_err());
        queue
            .edit(&draft.id, "Use settings for the alert.", 2)
            .unwrap();
        let mut queue = DraftQueue::load(&path).unwrap();
        assert!(queue.get(&draft.id).unwrap().manual_approval);
        assert!(queue.schedule(&draft.id, Some(3)).is_err());
        let approved = queue.begin_approval(&draft.id, None, false, 3).unwrap();
        assert_eq!(approved.status, DraftStatus::Approved);
        assert!(!approved.automatic);
        assert!(approved.outbound().unwrap().text.ends_with(&attribution()));

        let mut legacy = serde_json::to_value(reply()).unwrap();
        legacy.as_object_mut().unwrap().remove("manual_approval");
        let legacy: Draft = serde_json::from_value(legacy).unwrap();
        let legacy = queue.create(legacy).unwrap();
        queue.schedule(&legacy.id, Some(4)).unwrap();
    }

    #[test]
    fn posted_in_knows_sent_replies_by_thread_root() {
        let mut draft = reply();
        assert!(
            !draft.posted_in("C123", "1.000001"),
            "pending drafts posted nothing"
        );
        draft.status = DraftStatus::Sent;
        assert!(draft.posted_in("C123", "1.000001"));
        assert!(!draft.posted_in("C999", "1.000001"));
        assert!(!draft.posted_in("C123", "2.000001"));
        draft.status = DraftStatus::DryRunSent;
        assert!(draft.posted_in("C123", "1.000001"), "dry-run sends count");
        let mut started = reply();
        started.status = DraftStatus::Sent;
        started.thread_ts = None;
        started.receipt = Some(SendReceipt {
            conversation: "C123".into(),
            ts: "5.000001".into(),
        });
        assert!(
            started.posted_in("C123", "5.000001"),
            "a root post owns its thread"
        );
        assert!(
            started.posted_in("C123", "1.000001"),
            "so does a top-level reply"
        );
    }
    #[test]
    fn original_ask_is_retained_but_its_public_envelope_is_normalized() {
        for automatic in [false, true] {
            for footer in [attribution(), auto_attribution()] {
                let ask = format!("Review abc012def\n\n{footer}\n\n{footer}\n  ");
                let link = RequestLink {
                    id: "r".into(),
                    turn_id: 1,
                    original_ask: ask,
                    requester: "dwarf".into(),
                    why: "test".into(),
                    agent: true,
                    karl_asked: None,
                };
                let original = link.verbatim();
                let mut draft = Draft::outgoing(
                    "C123".into(),
                    None,
                    original.clone(),
                    "test".into(),
                    link,
                    0,
                );
                draft.content_kind = super::super::content::ContentKind::Factual;
                draft.automatic = automatic;
                if !automatic {
                    draft.approved_at = Some(1);
                    draft.approved_by = Some(crate::user::name());
                }
                let footer = if automatic {
                    super::super::message::Attribution::Automatic.named_footer("dwarf")
                } else {
                    super::super::message::Attribution::Approved.named_footer("dwarf")
                };
                assert_eq!(
                    draft.outbound().unwrap().text,
                    format!("Review abc012def\n\n{footer}")
                );
                assert_eq!(draft.text, original);
                assert_eq!(draft.request.as_ref().unwrap().verbatim(), original);
            }
        }
    }

    #[test]
    fn outbound_has_one_current_attribution_footer() {
        for automatic in [false, true] {
            for footer in [attribution(), auto_attribution()] {
                let mut draft = reply();
                draft.text = format!("Fixture body\n\n{footer}\n\n{footer}\n");
                draft.automatic = automatic;
                if !automatic {
                    draft.approved_at = Some(1);
                    draft.approved_by = Some(crate::user::name());
                }
                let expected = if automatic {
                    auto_attribution()
                } else {
                    attribution()
                };
                assert_eq!(
                    draft.outbound().unwrap().text,
                    format!("Fixture body\n\n{expected}")
                );
            }
        }
    }

    #[test]
    fn dry_run_scan_edit_reject_and_one_shot_approval() {
        let dir = tempfile::tempdir().unwrap();
        let mut q = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let d = q.create(reply()).unwrap();
        assert!(
            q.begin_approval(&d.id, Some("ghp_123456789012345678901234567890"), true, 2)
                .is_err()
        );
        assert_eq!(q.get(&d.id).unwrap().text, "Ready");
        q.edit(&d.id, "Edited", 2).unwrap();
        let approved = q.begin_approval(&d.id, None, true, 3).unwrap();
        assert_eq!(approved.status, DraftStatus::DryRunSent);
        assert!(q.begin_approval(&d.id, None, false, 4).is_err());
        let d = q.create(reply()).unwrap();
        q.reject(&d.id, 4).unwrap();
        assert!(q.begin_approval(&d.id, None, false, 5).is_err());
        let mut bad = reply();
        bad.text = "sk-ant-api03-12345678901234567890".into();
        assert!(q.create(bad).is_err());
    }
    #[test]
    fn sends_attributed_text_and_recovers_ambiguous_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut q = DraftQueue::load(&path).unwrap();
        let d = q.create(reply()).unwrap();
        let approved = q.begin_approval(&d.id, Some("New"), false, 2).unwrap();
        let outbound = approved.outbound().unwrap();
        assert!(outbound.text.ends_with(&attribution()));
        assert_eq!(outbound.thread_ts.as_deref(), Some("1.000001"));
        q.finish(&d.id, Ok(()), 2).unwrap();
        assert_eq!(q.get(&d.id).unwrap().status, DraftStatus::Sent);
        let d = q.create(reply()).unwrap();
        q.begin_approval(&d.id, None, false, 3).unwrap();
        q.finish(&d.id, Err("delivery failed".into()), 3).unwrap();
        assert_eq!(q.get(&d.id).unwrap().status, DraftStatus::Failed);
        let d = q.create(reply()).unwrap();
        q.begin_approval(&d.id, None, false, 4).unwrap();
        let loaded = DraftQueue::load(&path).unwrap();
        let recovered = loaded.get(&d.id).unwrap();
        assert_eq!(recovered.status, DraftStatus::Failed);
        assert!(
            recovered
                .error
                .as_ref()
                .unwrap()
                .contains("Outcome unknown")
        );
    }
}
