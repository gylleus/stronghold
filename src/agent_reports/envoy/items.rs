//! DraftQueue and delivery state own these memberships; questions keep their own lifecycle.

use super::*;
use crate::envoy::{
    EnvoyFix, EnvoyStuck,
    drafts::{Draft, DraftKind},
};
use std::collections::BTreeMap;

pub const STUCK_KEY: &str = "envoy:stuck";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvoyDraftItem {
    pub payload_ref: String,
    pub revision: u64,
    pub destination: String,
    pub first_line: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvoyStuckItem {
    pub count: usize,
    pub pending_since_ms: i64,
    pub reason: String,
    pub fixes: Vec<EnvoyFix>,
}

impl EnvoyStuckItem {
    pub fn summary(&self, now: i64) -> String {
        format!(
            "{} Slack event{} {} waited {} min because {}",
            self.count,
            if self.count == 1 { "" } else { "s" },
            if self.count == 1 { "has" } else { "have" },
            now.saturating_sub(self.pending_since_ms).max(0) / 60_000,
            self.reason
        )
    }
}

impl Report {
    pub fn summary_at(&self, now: i64) -> String {
        self.envoy
            .as_ref()
            .and_then(|item| item.stuck.as_ref())
            .map_or_else(|| self.summary.clone(), |stuck| stuck.summary(now))
    }
}

pub fn draft_thread(draft: &Draft) -> Option<String> {
    let key = draft
        .destination()
        .zip(
            draft
                .thread_ts
                .as_deref()
                .or_else(|| draft.in_reply_to.as_ref().map(|r| r.ts.as_str())),
        )
        .map(|(conversation, ts)| format!("{conversation}:{ts}"))
        .or_else(|| {
            crate::envoy::requests::Thread::from_link(draft.slack_link.as_deref()?)
                .ok()
                .map(|t| t.key())
        })?;
    // Asks key by the canonical spelling; a draft must land on the same card.
    super::asks::canonical_thread(&key, &super::asks::no_roots).or(Some(key))
}

type DraftGroups = BTreeMap<String, (Option<String>, Vec<EnvoyDraftItem>)>;

#[derive(Default)]
pub struct DerivedItems {
    drafts: Option<DraftGroups>,
    stuck: Option<EnvoyStuckItem>,
}

impl DerivedItems {
    pub fn new(drafts: Option<&[Draft]>, stuck: Option<&EnvoyStuck>, now: i64) -> Self {
        let drafts = drafts.map(|drafts| {
            let mut groups = DraftGroups::new();
            for draft in drafts.iter().filter(|d| d.awaits_user()) {
                let thread = draft_thread(draft);
                let key = thread
                    .clone()
                    .unwrap_or_else(|| format!("draft:{}", draft.id));
                let destination = match draft.kind {
                    DraftKind::LedgerProposal => "Ledger".into(),
                    DraftKind::TaskProposal => "King".into(),
                    _ => draft.destination().unwrap_or("Unknown destination").into(),
                };
                groups
                    .entry(key)
                    .or_insert_with(|| (thread, Vec::new()))
                    .1
                    .push(EnvoyDraftItem {
                        payload_ref: draft.id.clone(),
                        revision: draft.revision,
                        destination,
                        first_line: draft
                            .text
                            .lines()
                            .find(|line| !line.trim().is_empty())
                            .unwrap_or_default()
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(200)
                            .collect(),
                        created_ms: draft.created_ms,
                    });
            }
            for (_, members) in groups.values_mut() {
                members.sort_by(|a, b| {
                    a.created_ms
                        .cmp(&b.created_ms)
                        .then_with(|| a.payload_ref.cmp(&b.payload_ref))
                });
            }
            groups
        });
        Self {
            drafts,
            stuck: stuck.map(|s| EnvoyStuckItem {
                count: s.count,
                pending_since_ms: now.saturating_sub(s.waited_ms),
                reason: s.reason.label().into(),
                fixes: s.fixes.clone(),
            }),
        }
    }

    pub fn matches<'a>(&self, reports: impl Iterator<Item = &'a Report>) -> bool {
        let items: Vec<_> = reports
            .filter(|r| !r.acknowledged)
            .filter_map(|r| r.envoy.as_ref())
            .collect();
        let stuck: Vec<_> = items
            .iter()
            .filter(|i| i.kind == EnvoyItemKind::Stuck)
            .collect();
        if stuck.len() != usize::from(self.stuck.is_some())
            || stuck.first().is_some_and(|i| i.stuck != self.stuck)
        {
            return false;
        }
        let Some(groups) = &self.drafts else {
            return true;
        };
        if items
            .iter()
            .any(|i| i.kind == EnvoyItemKind::Draft && i.drafts.is_empty())
        {
            return false;
        }
        let current: BTreeMap<_, _> = items
            .iter()
            .filter(|i| !i.drafts.is_empty())
            .map(|i| (i.key.clone(), (i.thread.clone(), i.drafts.clone())))
            .collect();
        current == *groups
    }

    fn apply(&self, reports: &mut Vec<Report>) {
        let mut groups = self.drafts.clone();
        reports.retain_mut(|report| {
            let Some(item) = report.envoy.as_mut() else {
                return true;
            };
            if item.kind == EnvoyItemKind::Stuck {
                return false;
            }
            if let Some(groups) = &mut groups {
                item.drafts = groups
                    .remove(&item.key)
                    .map_or_else(Vec::new, |(_, drafts)| drafts);
                if item.kind == EnvoyItemKind::Draft {
                    if item.drafts.is_empty() {
                        return false;
                    }
                    show_drafts(report);
                }
            }
            true
        });
        if let Some(groups) = groups {
            for (key, (thread, drafts)) in groups {
                let mut report = role_report(key, thread, drafts[0].created_ms);
                report.envoy.as_mut().expect("Envoy item").drafts = drafts;
                show_drafts(&mut report);
                reports.push(report);
            }
        }
    }
}

fn role_report(key: String, thread: Option<String>, at_ms: i64) -> Report {
    let id = crate::chat::session::new_uuid();
    Report {
        id: id.clone(),
        at_ms,
        kind: "question".into(),
        summary: String::new(),
        url: None,
        action: None,
        action_type: None,
        snoozed_until_ms: None,
        origin: Default::default(),
        node_id: "role:envoy".into(),
        label: "Envoy".into(),
        acknowledged: false,
        from_ask: false,
        agent_inputs: Vec::new(),
        envoy: Some(EnvoyItem {
            kind: EnvoyItemKind::Draft,
            key,
            thread,
            severity: Severity::Warn,
            revision: id,
            context: String::new(),
            payload_ref: None,
            notification_id: None,
            answer: None,
            answer_at_ms: None,
            superseded_answer: false,
            drafts: Vec::new(),
            stuck: None,
        }),
    }
}

pub(super) fn show_drafts(report: &mut Report) {
    let item = report.envoy.as_mut().expect("Envoy item");
    if item.kind != EnvoyItemKind::Draft {
        item.revision = crate::chat::session::new_uuid();
    }
    item.kind = EnvoyItemKind::Draft;
    item.severity = Severity::Warn;
    item.context.clear();
    item.answer = None;
    item.answer_at_ms = None;
    item.superseded_answer = false;
    item.notification_id = None;
    let first = item.drafts.first().expect("pending drafts");
    item.payload_ref = Some(first.payload_ref.clone());
    report.kind = "question".into();
    report.summary = format!(
        "{} pending draft{} · {}: {}",
        item.drafts.len(),
        if item.drafts.len() == 1 { "" } else { "s" },
        first.destination,
        first.first_line
    );
    report.acknowledged = false;
    report.from_ask = false;
    report.url = None;
}

impl Store {
    pub fn reconcile_envoy_items(&mut self, desired: &DerivedItems) -> io::Result<bool> {
        if desired.matches(self.reports.iter()) {
            return Ok(false);
        }
        let mut next = self.reports.clone();
        next.retain(|r| r.envoy.is_none() || !r.acknowledged);
        let old_stuck = next
            .iter()
            .find(|r| {
                r.envoy
                    .as_ref()
                    .is_some_and(|i| i.kind == EnvoyItemKind::Stuck)
            })
            .cloned();
        desired.apply(&mut next);
        if let Some(stuck) = &desired.stuck {
            let mut report = old_stuck
                .unwrap_or_else(|| role_report(STUCK_KEY.into(), None, stuck.pending_since_ms));
            report.kind = "blocked".into();
            report.summary = format!(
                "{} Slack event{} waiting because {}",
                stuck.count,
                if stuck.count == 1 { "" } else { "s" },
                stuck.reason
            );
            let item = report.envoy.as_mut().expect("Envoy item");
            item.kind = EnvoyItemKind::Stuck;
            item.severity = Severity::Urgent;
            item.stuck = Some(stuck.clone());
            next.push(report);
        }
        for report in &mut self.reports {
            if report.envoy.is_some() && !next.iter().any(|r| r.id == report.id) {
                report.acknowledged = true;
            }
        }
        self.archive()?;
        self.reports = next;
        self.note_drafts();
        self.save()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
