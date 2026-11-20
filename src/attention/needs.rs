//! What waits on the user, Envoy items before dwarves; pure, no IO.

use std::collections::{BTreeSet, HashSet};

use crate::{
    agent_reports::{EnvoyAsks, EnvoyItemKind, Report, envoy::items::STUCK_KEY},
    attention::Entry,
    envoy::{
        drafts::{Draft, DraftKind, DraftStatus},
        requests::{Request, Status, attention as request_attention},
    },
    model::{ClanSnapshot, NodeId, NodeKind},
    notify::Severity,
    orca::gates::Gate,
    ui::clan_view::{format_age, preview_line},
};

/// A run-failure summary stops needing the user after this long.
pub const RUN_FAILURE_MAX_AGE_MS: i64 = 3 * 24 * 3_600_000;
/// An Envoy ask this close to its deadline is urgent.
const URGENT_DEADLINE_MS: i64 = 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Envoy,
    Dwarf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NeedsTarget {
    EnvoyDraft(String),
    /// An Envoy ask or stuck delivery, by item key.
    EnvoyItem(String),
    Node(NodeId),
    Gate {
        run: String,
        id: String,
    },
    EnvoyPane,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsItem {
    /// `draft:`, `report:`, `request:` or `gate:` and the source's id; stable across frames.
    pub key: String,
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
    pub fn envoy(&self) -> impl Iterator<Item = &NeedsItem> {
        self.items.iter().filter(|i| i.group == Group::Envoy)
    }

    pub fn find(&self, target: &NeedsTarget) -> Option<&NeedsItem> {
        self.items.iter().find(|i| &i.target == target)
    }
}

pub struct NeedsInputs<'a> {
    pub drafts: &'a [Draft],
    /// Failed drafts the user hid from the Envoy pane.
    pub hidden_drafts: &'a BTreeSet<String>,
    pub requests: &'a [Request],
    /// Requests the user cleared from the Envoy pane.
    pub dismissed_requests: &'a BTreeSet<String>,
    pub reports: &'a [Entry],
    pub asks: &'a EnvoyAsks,
    pub snapshot: &'a ClanSnapshot,
    pub gates: Vec<&'a Gate>,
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
            target: NeedsTarget::Gate {
                run: gate.run_id.clone(),
                id: gate.id.clone(),
            },
        }
    }));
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

/// A request whose only reason is an unsent turn counts through that turn's draft.
pub fn request_needs_karl(request: &Request, draft_ids: &HashSet<&str>) -> bool {
    request_attention::needs_attention(request)
        && (request_attention::needs_decision(request)
            || request.turns.iter().any(|t| {
                request_attention::unsent(t.status)
                    && t.draft_id
                        .as_deref()
                        .is_none_or(|id| !draft_ids.contains(id))
            }))
}

pub fn is_run_failure(report: &Report) -> bool {
    report.node_id.starts_with(super::failures::NODE_PREFIX)
}

/// Envoy items follow their own lifecycle; plain reports need a live node, or are a recent
/// run failure, and never a done report or a snoozed todo.
pub fn report_needs_karl(report: &Report, node_live: bool, now_ms: i64) -> bool {
    if report.acknowledged {
        return false;
    }
    if let Some(item) = &report.envoy {
        return item.kind != EnvoyItemKind::Ask || item.answer.is_none();
    }
    matches!(report.kind.as_str(), "question" | "blocked" | "todo")
        && !(report.is_todo() && report.snoozed(now_ms))
        && if is_run_failure(report) {
            now_ms - report.at_ms < RUN_FAILURE_MAX_AGE_MS
        } else {
            node_live
        }
}

/// Envoy items are never archivable: an answered ask waits unacknowledged for delivery.
pub fn report_archivable(report: &Report, node_live: bool, now_ms: i64) -> bool {
    report.envoy.is_none() && !report_needs_karl(report, node_live, now_ms)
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

fn draft_item(draft: &Draft) -> NeedsItem {
    let what = match draft.kind {
        DraftKind::Reply => "Reply",
        DraftKind::Outgoing => "Message",
        DraftKind::TaskProposal => "Task for the King",
        DraftKind::LedgerProposal => "Ledger entry",
    };
    NeedsItem {
        key: format!("draft:{}", draft.id),
        group: Group::Envoy,
        kind: NeedsKind::Draft,
        title: draft_title(draft),
        subtitle: match &draft.request {
            Some(link) => format!("{what} · asked by {}", link.requester),
            None => format!("{what} · from the Envoy"),
        },
        since_ms: Some(draft.created_ms),
        urgent: false,
        target: NeedsTarget::EnvoyDraft(draft.id.clone()),
    }
}

fn failed_item(draft: &Draft) -> NeedsItem {
    NeedsItem {
        key: format!("draft:{}", draft.id),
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

fn request_item(request: &Request) -> NeedsItem {
    // The Envoy pane's order and wording for the same request.
    let reason = if request.binding_proposal.is_some() {
        "approve or decline reply routing"
    } else if request.deliveries.iter().any(|d| d.inbox) {
        "review a reply with no active dwarf"
    } else if request.status == Status::Failed
        || request.turns.iter().any(|t| t.status == Status::Failed)
    {
        "review the failed send"
    } else {
        "choose Keep watching or Stop watching"
    };
    NeedsItem {
        key: format!("request:{}", request.id),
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
    let key = format!("report:{}", report.id);
    if let Some(item) = &report.envoy {
        if item.kind == EnvoyItemKind::Draft || !report_needs_karl(report, false, now_ms) {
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
            key,
            group: Group::Envoy,
            kind,
            title: title(&report.summary_at(now_ms)),
            subtitle,
            since_ms: Some(report.at_ms),
            urgent: urgent || item.severity == Severity::Urgent,
            target: NeedsTarget::EnvoyItem(if kind == NeedsKind::Stuck {
                STUCK_KEY.into()
            } else {
                item.key.clone()
            }),
        });
    }
    let id = NodeId(report.node_id.clone());
    let node = inputs.snapshot.node(&id);
    if !report_needs_karl(report, node.is_some_and(|n| n.live), now_ms) {
        return None;
    }
    let kind = match report.kind.as_str() {
        "todo" => NeedsKind::Todo,
        "blocked" => NeedsKind::Blocked,
        _ => NeedsKind::Question,
    };
    let envoy = node.is_some_and(|n| n.kind == NodeKind::Envoy);
    let target = if let Some(run) = report.node_id.strip_prefix(super::failures::NODE_PREFIX) {
        inputs
            .snapshot
            .run(run)
            .and_then(|r| r.coordinator.clone())
            .unwrap_or_else(NodeId::king)
    } else {
        id
    };
    Some(NeedsItem {
        key,
        group: if envoy { Group::Envoy } else { Group::Dwarf },
        kind,
        title: title(&report.summary),
        subtitle: if is_run_failure(report) {
            format!("Run failures · {}", report.label)
        } else {
            report.label.clone()
        },
        since_ms: Some(report.at_ms),
        urgent: false,
        target: NeedsTarget::Node(target),
    })
}

fn title(text: &str) -> String {
    preview_line(text).unwrap_or_default()
}

#[cfg(test)]
mod tests;
