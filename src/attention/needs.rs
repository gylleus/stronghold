//! What waits on the user, Envoy items before dwarves; pure, no IO.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    agent_reports::{EnvoyAsks, EnvoyItemKind, Report},
    attention::Entry,
    envoy::{
        drafts::{Draft, DraftKind, DraftStatus},
        requests::{Request, Status, attention as request_attention},
    },
    model::{ClanSnapshot, Node, NodeId, NodeKind},
    notify::Severity,
    orca::gates::Gate,
    ui::clan_view::{format_age, preview_line},
    wrap_up::DAY_MS,
};

/// A run-failure summary stops needing the user after this long.
pub const RUN_FAILURE_MAX_AGE_MS: i64 = 3 * DAY_MS;
/// The Envoy's own report stops needing the user after this long.
pub const ENVOY_REPORT_MAX_AGE_MS: i64 = 3 * DAY_MS;
/// A done report this old is archived.
pub const DONE_MAX_AGE_MS: i64 = 3 * DAY_MS;
/// An Envoy ask this close to its deadline is urgent.
const URGENT_DEADLINE_MS: i64 = 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Group {
    Envoy,
    Dwarf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NeedsKind {
    Draft,
    FailedSend,
    Ask,
    Blocked,
    Stuck,
    Request,
    Question,
    Todo,
    Gate,
}

impl NeedsKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::FailedSend => "Send failed",
            Self::Ask => "Ask",
            Self::Blocked => "Blocked",
            Self::Stuck => "Stuck",
            Self::Request => "Request",
            Self::Question => "Question",
            Self::Todo => "Todo",
            Self::Gate => "Decision",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NeedsTarget {
    Message {
        dwarf: String,
        id: String,
    },
    EnvoyDraft(String),
    /// An Envoy ask or stuck delivery, by item key.
    EnvoyItem(String),
    Node(NodeId),
    /// A pending gate, shown in this node's details.
    Gate(NodeId),
    EnvoyPane,
    Dismiss(String),
    Dwarf(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeedsItem {
    /// `draft:`, `report:`, `request:` or `gate:` and the source's id; stable across frames.
    pub key: String,
    pub revision: String,
    pub dismissed: bool,
    pub dwarf: Option<(String, String)>,
    pub group: Group,
    pub kind: NeedsKind,
    pub title: String,
    pub subtitle: String,
    /// `None` for gates, which carry no time; sorts last in its group.
    pub since_ms: Option<i64>,
    pub urgent: bool,
    pub target: NeedsTarget,
}

impl NeedsItem {
    pub fn draft_id(&self) -> Option<&str> {
        self.key.strip_prefix("draft:")
    }

    pub fn report_id(&self) -> Option<&str> {
        self.key.strip_prefix("report:")
    }

    pub fn age(&self, now_ms: i64) -> Option<String> {
        self.since_ms.map(|since| format_age(now_ms - since))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NeedsSummary {
    pub items: Vec<NeedsItem>,
    pub urgent: usize,
}

impl NeedsSummary {
    pub fn visible(mut self) -> Self {
        self.items.retain(|i| !i.dismissed);
        self.urgent = self.items.iter().filter(|i| i.urgent).count();
        self
    }

    pub fn envoy(&self) -> impl Iterator<Item = &NeedsItem> {
        self.items.iter().filter(|i| i.group == Group::Envoy)
    }

    pub fn find(&self, target: &NeedsTarget) -> Option<&NeedsItem> {
        self.items.iter().find(|i| &i.target == target)
    }
}

pub struct NeedsInputs<'a> {
    pub dismissals: &'a super::dismissals::Dismissals,
    pub drafts: &'a [Draft],
    /// Drafts the user hid from the Envoy pane.
    pub hidden_drafts: &'a BTreeSet<String>,
    pub requests: &'a [Request],
    /// Requests the user cleared from the Envoy pane.
    pub dismissed_requests: &'a BTreeSet<String>,
    pub reports: &'a [Entry],
    pub asks: &'a EnvoyAsks,
    pub snapshot: &'a ClanSnapshot,
    pub gates: Vec<&'a Gate>,
}

fn requester_link(r: &crate::envoy::requests::Requester) -> (String, String) {
    (NodeId::terminal(r.handle()).0, r.label.clone())
}

/// Request identity is authoritative; legacy drafts retain a label fallback.
pub fn draft_dwarf(draft: &Draft, requests: &[Request]) -> Option<(String, String)> {
    draft
        .proposer
        .as_ref()
        .map(|p| requester_link(&p.requester))
        .or_else(|| {
            draft.request.as_ref().and_then(|link| {
                requests
                    .iter()
                    .find(|r| r.id == link.id)
                    .and_then(|r| r.requester.as_ref())
                    .map(requester_link)
                    .or_else(|| {
                        link.agent
                            .then(|| (link.requester.clone(), link.requester.clone()))
                    })
            })
        })
        .or_else(|| {
            draft
                .request
                .is_none()
                .then(|| ("role:envoy".into(), "Envoy".into()))
        })
}

pub fn fingerprint(value: &impl Serialize) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("attention source serializes"))
    )
}

pub fn collect(inputs: &NeedsInputs, now_ms: i64) -> NeedsSummary {
    let mut items = Vec::new();
    for draft in inputs.drafts {
        if draft_needs_karl(draft) {
            items.push(draft_item(draft));
        } else if failed_send_needs_karl(draft, inputs.hidden_drafts.contains(&draft.id)) {
            items.push(failed_item(draft));
        }
    }
    let draft_ids: HashSet<&str> = inputs.drafts.iter().map(|d| d.id.as_str()).collect();
    items.extend(
        inputs
            .requests
            .iter()
            .filter(|r| !inputs.dismissed_requests.contains(&r.id))
            .filter(|r| request_needs_karl(r, &draft_ids))
            .map(request_item),
    );
    for report in inputs.reports.iter().filter_map(|e| e.report.as_ref()) {
        if let Some(item) = report_item(report, inputs, now_ms) {
            items.push(item);
        }
    }
    items.extend(inputs.gates.iter().filter(|g| g.pending()).map(|gate| {
        NeedsItem {
            key: format!("gate:{}:{}", gate.run_id, gate.id),
            revision: fingerprint(gate),
            dismissed: false,
            dwarf: Some({
                let id = run_owner(inputs.snapshot, &gate.run_id);
                let label = inputs
                    .snapshot
                    .node(&id)
                    .map_or_else(|| "King".into(), |n| n.label.clone());
                (id.0, label)
            }),
            group: Group::Dwarf,
            kind: NeedsKind::Gate,
            title: title(&gate.question),
            subtitle: inputs
                .snapshot
                .run(&gate.run_id)
                .and_then(|r| r.objective.clone())
                .unwrap_or_else(|| gate.run_id.clone()),
            since_ms: None,
            urgent: false,
            target: NeedsTarget::Gate(run_owner(inputs.snapshot, &gate.run_id)),
        }
    }));
    for item in &mut items {
        item.dismissed = inputs.dismissals.contains(item);
        if let Some(id) = item.draft_id() {
            let draft = inputs.drafts.iter().find(|d| d.id == id).unwrap();
            item.dwarf = draft_dwarf(draft, inputs.requests);
            if item.dwarf.is_some() && item.kind == NeedsKind::Draft {
                item.subtitle = item.subtitle.split(" · ").next().unwrap_or_default().into();
            }
        }
        if item.dwarf.is_some()
            && matches!(
                item.kind,
                NeedsKind::Question | NeedsKind::Blocked | NeedsKind::Todo
            )
        {
            item.subtitle = item.kind.label().into();
        }
    }
    items.sort_by(|a, b| {
        (a.group, !a.urgent, a.since_ms.unwrap_or(i64::MAX), &a.key).cmp(&(
            b.group,
            !b.urgent,
            b.since_ms.unwrap_or(i64::MAX),
            &b.key,
        ))
    });
    NeedsSummary {
        urgent: items.iter().filter(|i| i.urgent).count(),
        items,
    }
}

/// Pending and the user's to decide: not being revised, scheduled or verified for auto-send.
pub fn draft_needs_karl(draft: &Draft) -> bool {
    draft.awaits_user() && draft.feedback.is_none()
}

pub fn failed_send_needs_karl(draft: &Draft, hidden: bool) -> bool {
    draft.status == DraftStatus::Failed && !hidden
}

pub fn request_needs_karl(request: &Request, draft_ids: &HashSet<&str>) -> bool {
    request_attention::needs_attention_except(request, |id| draft_ids.contains(id))
}

pub fn is_run_failure(report: &Report) -> bool {
    report.node_id.starts_with(super::failures::NODE_PREFIX)
}

/// A report from a Stronghold bot such as Pylon watch: no terminal, and the bot replaces or
/// clears it itself.
pub fn is_bot_report(report: &Report) -> bool {
    report.node_id.starts_with(super::BOT_PREFIX)
}

/// What a report's node tells the rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reporter {
    /// `None` when the poll proves nothing about liveness.
    pub live: Option<bool>,
    /// The node is the Envoy's session.
    pub envoy: bool,
}

impl Reporter {
    /// With no agent live, the clan predates a successful poll or Orca is unreachable, so
    /// liveness is unknown.
    pub fn new(any_live: bool, live: bool, envoy: bool) -> Self {
        Self {
            live: any_live.then_some(live),
            envoy,
        }
    }

    /// The node `id` as `snapshot` shows it.
    pub fn of(snapshot: &ClanSnapshot, id: &str) -> Self {
        let node = snapshot.node(&NodeId(id.to_owned()));
        Self::new(
            snapshot.agent_nodes().any(|n| n.live),
            node.is_some_and(|n| n.live),
            node.is_some_and(|n| n.kind == NodeKind::Envoy),
        )
    }
}

/// Envoy items until acknowledged, asks until answered; run failures, bot reports, and other
/// reports while their node is live, until archived; never a done report or a snoozed todo.
pub fn report_needs_karl(report: &Report, reporter: Reporter, now_ms: i64) -> bool {
    if report.acknowledged {
        return false;
    }
    if let Some(item) = &report.envoy {
        return item.kind != EnvoyItemKind::Ask || item.answer.is_none();
    }
    report.needs_input()
        && !(report.is_todo() && report.snoozed(now_ms))
        && (is_run_failure(report) || is_bot_report(report) || reporter.live == Some(true))
        && archive_reason(report, reporter, now_ms).is_none()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveReason {
    Closed,
    RunFailure,
    EnvoyReport,
    Done,
    /// Sent by a newer build; keeps the report readable here.
    #[serde(other)]
    Other,
}

impl ArchiveReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Closed => "dwarf closed",
            Self::RunFailure => "run failure",
            Self::EnvoyReport => "old Envoy report",
            Self::Done => "done",
            Self::Other => "archived",
        }
    }
}

/// Why a plain report is archived, if it is; unknown liveness applies only the age rules.
/// Never an Envoy item, whose answered ask waits unacknowledged for delivery.
pub fn archive_reason(report: &Report, reporter: Reporter, now_ms: i64) -> Option<ArchiveReason> {
    if report.acknowledged || report.envoy.is_some() || is_bot_report(report) {
        return None;
    }
    let age = now_ms - report.at_ms;
    if is_run_failure(report) {
        return (age >= RUN_FAILURE_MAX_AGE_MS).then_some(ArchiveReason::RunFailure);
    }
    if reporter.live == Some(false) {
        return Some(ArchiveReason::Closed);
    }
    if reporter.envoy && age >= ENVOY_REPORT_MAX_AGE_MS {
        return Some(ArchiveReason::EnvoyReport);
    }
    (report.kind == "done" && age >= DONE_MAX_AGE_MS).then_some(ArchiveReason::Done)
}

/// The row title for a draft, from its own text; no channel fields.
pub fn draft_title(draft: &Draft) -> String {
    draft
        .ledger
        .as_ref()
        .map(|proposal| title(&proposal.title))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| title(&draft.text))
}

pub fn draft_item(draft: &Draft) -> NeedsItem {
    let what = match draft.kind {
        DraftKind::Reply => "Reply",
        DraftKind::Outgoing => "Message",
        DraftKind::TaskProposal => "Task for the King",
        DraftKind::LedgerProposal => "Ledger entry",
    };
    NeedsItem {
        key: format!("draft:{}", draft.id),
        revision: fingerprint(draft),
        dismissed: false,
        dwarf: None,
        group: Group::Envoy,
        kind: NeedsKind::Draft,
        title: draft_title(draft),
        subtitle: if let Some(proposer) = &draft.proposer {
            format!("{what} · proposed by {}", proposer.requester.label)
        } else {
            match &draft.request {
                Some(link) => format!("{what} · asked by {}", link.requester),
                None => format!("{what} · from the Envoy"),
            }
        },
        since_ms: Some(draft.created_ms),
        urgent: false,
        target: NeedsTarget::EnvoyDraft(draft.id.clone()),
    }
}

fn failed_item(draft: &Draft) -> NeedsItem {
    NeedsItem {
        key: format!("draft:{}", draft.id),
        revision: fingerprint(draft),
        dismissed: false,
        dwarf: None,
        group: Group::Envoy,
        kind: NeedsKind::FailedSend,
        title: draft_title(draft),
        subtitle: draft
            .error
            .as_deref()
            .map(title)
            .unwrap_or_else(|| "Not delivered".into()),
        since_ms: Some(draft.updated_ms),
        urgent: false,
        target: NeedsTarget::EnvoyDraft(draft.id.clone()),
    }
}

pub fn request_item(request: &Request) -> NeedsItem {
    // The Envoy pane's order, without its positional words.
    let has = |status| request.status == status || request.turns.iter().any(|t| t.status == status);
    let reason = if request.binding_proposal.is_some() {
        "approve or decline reply routing"
    } else if request.deliveries.iter().any(|d| d.inbox) {
        "review a reply with no active dwarf"
    } else if has(Status::Failed) {
        "review the failed send"
    } else if has(Status::Drafted) {
        "review its draft"
    } else {
        "choose Keep watching or Stop watching"
    };
    NeedsItem {
        key: format!("request:{}", request.id),
        revision: fingerprint(request),
        dismissed: false,
        dwarf: request.requester.as_ref().map(requester_link),
        group: Group::Envoy,
        kind: NeedsKind::Request,
        title: title(&format!("Request to {}", request.to)),
        subtitle: reason.into(),
        since_ms: request
            .turns
            .first()
            .map(|t| t.created_ms)
            .or(request.adopted_ms),
        urgent: false,
        target: NeedsTarget::EnvoyPane,
    }
}

fn report_item(report: &Report, inputs: &NeedsInputs, now_ms: i64) -> Option<NeedsItem> {
    if let Some(item) = &report.envoy {
        if item.kind == EnvoyItemKind::Draft
            || !report_needs_karl(report, Reporter::default(), now_ms)
        {
            return None;
        }
        let deadline = inputs.asks.meta(report).deadline_ms;
        let (kind, subtitle, urgent) = if item.kind == EnvoyItemKind::Stuck {
            (NeedsKind::Stuck, "Envoy delivery".to_owned(), true)
        } else {
            let due = match deadline {
                Some(due) if due > now_ms => format!(" · due in {}", format_age(due - now_ms)),
                Some(_) => " · overdue".into(),
                None => String::new(),
            };
            (
                NeedsKind::Ask,
                format!("Envoy question{due}"),
                deadline.is_some_and(|due| due - now_ms < URGENT_DEADLINE_MS),
            )
        };
        return Some(NeedsItem {
            key: format!("report:{}", report.id),
            revision: fingerprint(report),
            dismissed: false,
            dwarf: Some((report.node_id.clone(), report.label.clone())),
            group: Group::Envoy,
            kind,
            title: title(&report.summary_at(now_ms)),
            subtitle,
            since_ms: Some(report.at_ms),
            urgent: urgent || item.severity == Severity::Urgent,
            target: NeedsTarget::EnvoyItem(item.key.clone()),
        });
    }
    let id = NodeId(report.node_id.clone());
    // A parked dwarf is out of the live clan by the user's choice; its reports stay listed.
    let reporter = Reporter::of(inputs.snapshot, &report.node_id);
    if inputs.snapshot.node(&id).is_some_and(Node::is_parked)
        || !report_needs_karl(report, reporter, now_ms)
    {
        return None;
    }
    let kind = match report.kind.as_str() {
        "todo" => NeedsKind::Todo,
        "blocked" => NeedsKind::Blocked,
        _ => NeedsKind::Question,
    };
    let run = report.node_id.strip_prefix(super::failures::NODE_PREFIX);
    Some(NeedsItem {
        key: format!("report:{}", report.id),
        revision: fingerprint(report),
        dismissed: false,
        dwarf: run
            .is_none()
            .then(|| (report.node_id.clone(), report.label.clone())),
        group: if reporter.envoy {
            Group::Envoy
        } else {
            Group::Dwarf
        },
        kind,
        title: title(&report.summary),
        subtitle: match run {
            Some(_) => format!("Run failures · {}", report.label),
            None => report.label.clone(),
        },
        since_ms: Some(report.at_ms),
        urgent: false,
        target: NeedsTarget::Node(run.map_or(id, |run| run_owner(inputs.snapshot, run))),
    })
}

/// The node whose details show a run: its coordinator, or the King when it has none.
fn run_owner(snapshot: &ClanSnapshot, run: &str) -> NodeId {
    snapshot
        .run(run)
        .and_then(|r| r.coordinator.clone())
        .unwrap_or_else(NodeId::king)
}

fn title(text: &str) -> String {
    preview_line(text).unwrap_or_default()
}

#[cfg(test)]
mod tests;
