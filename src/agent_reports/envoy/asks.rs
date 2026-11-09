//! Envoy ask freshness, kept in its own file because older `stronghold mcp` processes rewrite
//! the report files and drop fields they don't know: when each ask began and last moved, its
//! deadline, and the asks that expired.

use super::{EnvoyDraftItem, EnvoyItem, EnvoyItemKind, Report, Store, items::show_drafts};
use crate::envoy::inbox::{Inbox, timestamp_us};
use crate::wrap_up::DAY_MS;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

pub const ASKS_FILE: &str = "envoy-asks.json";
/// How long an expired ask stays viewable and restorable.
pub const EXPIRED_KEPT_MS: i64 = 30 * DAY_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskMeta {
    pub created_ms: i64,
    pub last_activity_ms: i64,
    #[serde(default)]
    pub deadline_ms: Option<i64>,
    #[serde(default)]
    pub restored_ms: Option<i64>,
}

impl AskMeta {
    pub fn at(at_ms: i64) -> Self {
        Self {
            created_ms: at_ms,
            last_activity_ms: at_ms,
            deadline_ms: None,
            restored_ms: None,
        }
    }

    /// `age 3d`, `active 5h ago` when activity is over an hour newer, and `due in 4h` or
    /// `overdue`.
    pub fn describe(&self, now: i64) -> String {
        use crate::ui::clan_view::format_age;
        let mut parts = vec![format!("age {}", format_age(now - self.created_ms))];
        if self.last_activity_ms - self.created_ms > 60 * 60_000 {
            parts.push(format!(
                "active {} ago",
                format_age(now - self.last_activity_ms)
            ));
        }
        match self.deadline_ms {
            Some(due) if due > now => parts.push(format!("due in {}", format_age(due - now))),
            Some(_) => parts.push("overdue".into()),
            None => {}
        }
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpiryReason {
    Superseded,
    DeadlinePassed,
    Idle,
    KarlReplied,
    Answered,
    Moot,
    /// Written by a newer build; keeps this one able to open the store.
    #[serde(other)]
    Other,
}

impl ExpiryReason {
    pub fn name(self) -> &'static str {
        match self {
            Self::Superseded => "superseded",
            Self::DeadlinePassed => "deadline_passed",
            Self::Idle => "idle",
            Self::KarlReplied => "karl_replied",
            Self::Answered => "answered",
            Self::Moot => "moot",
            Self::Other => "other",
        }
    }
}

/// One closed ask, addressed by its report id and revision: an id alone can repeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpiredAsk {
    pub report: Report,
    pub meta: AskMeta,
    pub expired_at_ms: i64,
    pub reason: ExpiryReason,
    #[serde(default)]
    pub note: Option<String>,
    /// A newer ask took over this card and its id, so it can't come back.
    #[serde(default)]
    pub absorbed: bool,
}

impl ExpiredAsk {
    pub fn revision(&self) -> &str {
        &item(&self.report).revision
    }

    /// Still within the 30 days an expired ask stays viewable.
    pub fn kept(&self, now: i64) -> bool {
        now - self.expired_at_ms < EXPIRED_KEPT_MS
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvoyAsks {
    /// By report id.
    pub meta: BTreeMap<String, AskMeta>,
    pub expired: Vec<ExpiredAsk>,
}

impl EnvoyAsks {
    /// Plain reports, and items whose meta never existed, date from `at_ms`.
    pub fn meta(&self, report: &Report) -> AskMeta {
        self.meta
            .get(&report.id)
            .copied()
            .unwrap_or_else(|| AskMeta::at(report.at_ms))
    }

    fn bump(&mut self, report: &Report, at_ms: i64) -> bool {
        let mut meta = self.meta(report);
        if at_ms <= meta.last_activity_ms {
            return false;
        }
        meta.last_activity_ms = at_ms;
        self.meta.insert(report.id.clone(), meta);
        true
    }

    /// A crash between the two file writes can leave an ask both open and expired; open wins,
    /// keeping the expired copy's meta unless the open ask has its own.
    pub(in crate::agent_reports) fn drop_reopened(&mut self, reports: &[Report]) {
        let meta = &mut self.meta;
        self.expired.retain(|e| {
            let open = reports.iter().any(|r| {
                !r.acknowledged
                    && r.id == e.report.id
                    && r.envoy.as_ref().is_some_and(|i| i.revision == e.revision())
            });
            if open {
                meta.entry(e.report.id.clone()).or_insert(e.meta);
            }
            !open
        });
    }
}

/// Only meta of current reports is written; closed items leave nothing behind.
#[derive(Serialize)]
pub(in crate::agent_reports) struct SavedAsks<'a> {
    meta: BTreeMap<&'a str, &'a AskMeta>,
    expired: &'a [ExpiredAsk],
}

impl<'a> SavedAsks<'a> {
    pub(in crate::agent_reports) fn new(asks: &'a EnvoyAsks, reports: &'a [Report]) -> Self {
        Self {
            meta: asks
                .meta
                .iter()
                .filter(|(id, _)| reports.iter().any(|r| &r.id == *id))
                .map(|(id, meta)| (id.as_str(), meta))
                .collect(),
            expired: &asks.expired,
        }
    }
}

/// Maps a reply's ts to its thread root when known: `(conversation, ts_us) -> root_us`.
pub type Roots<'a> = &'a dyn Fn(&str, i64) -> Option<i64>;

pub fn no_roots(_: &str, _: i64) -> Option<i64> {
    None
}

/// Roots from the inbox's events (`thread_ts`).
pub fn inbox_roots(inbox: &Inbox) -> impl Fn(&str, i64) -> Option<i64> + '_ {
    move |conversation, ts| {
        inbox
            .events()
            .iter()
            .find(|e| e.conversation == conversation && timestamp_us(&e.ts) == Some(ts))
            .and_then(|e| timestamp_us(e.thread_ts.as_deref()?))
    }
}

/// `<conversation>:<seconds>.<micros>` of the thread root, so every spelling of a Slack ts and
/// every known reply names one thread.
pub fn canonical_thread(thread: &str, roots: Roots) -> Option<String> {
    let (conversation, ts) = thread.split_once(':')?;
    let ts = timestamp_us(ts)?;
    let us = roots(conversation, ts).unwrap_or(ts);
    Some(format!(
        "{conversation}:{}.{:06}",
        us / 1_000_000,
        us % 1_000_000
    ))
}

impl EnvoyItem {
    /// Keys a thread item by its canonical thread; `true` when that changed it.
    pub fn rekey(&mut self, roots: Roots) -> bool {
        let Some(thread) = self
            .thread
            .as_deref()
            .and_then(|t| canonical_thread(t, roots))
        else {
            return false;
        };
        let changed = self.key != thread || self.thread.as_deref() != Some(&thread);
        self.key.clone_from(&thread);
        self.thread = Some(thread);
        changed
    }
}

pub fn is_open_ask(report: &Report) -> bool {
    !report.acknowledged
        && report
            .envoy
            .as_ref()
            .is_some_and(|i| i.kind == EnvoyItemKind::Ask)
}

fn item(report: &Report) -> &EnvoyItem {
    report.envoy.as_ref().expect("Envoy item")
}

/// Appends drafts `into` doesn't hold yet.
fn merge_drafts(into: &mut Vec<EnvoyDraftItem>, from: impl IntoIterator<Item = EnvoyDraftItem>) {
    for draft in from {
        if !into.iter().any(|d| d.payload_ref == draft.payload_ref) {
            into.push(draft);
        }
    }
}

fn answered(report: &Report) -> bool {
    report.envoy.as_ref().is_some_and(|i| i.answer.is_some())
}

fn expiry(meta: AskMeta, now: i64, idle_days: u32) -> Option<ExpiryReason> {
    if meta.deadline_ms.is_some_and(|deadline| now >= deadline) {
        return Some(ExpiryReason::DeadlinePassed);
    }
    (idle_days > 0 && now - meta.last_activity_ms >= i64::from(idle_days) * DAY_MS)
        .then_some(ExpiryReason::Idle)
}

impl Store {
    pub fn open_asks(&self) -> impl Iterator<Item = (&Report, AskMeta)> {
        self.reports
            .iter()
            .filter(|r| is_open_ask(r))
            .map(|r| (r, self.asks.meta(r)))
    }

    /// `report` takes over the open card `previous`: its id, its drafts (merged) and an ask's
    /// creation time; the deadline is `report`'s own. A replaced ask is kept as an absorbed
    /// expired entry.
    fn absorb(&mut self, previous: Report, mut report: Report) -> (Report, Option<u64>) {
        let before = item(&previous);
        let old = (before.kind == EnvoyItemKind::Ask).then(|| self.asks.meta(&previous));
        let new = self.asks.meta.remove(&report.id);
        let next = report.envoy.as_mut().expect("Envoy item");
        let mut drafts = before.drafts.clone();
        merge_drafts(&mut drafts, std::mem::take(&mut next.drafts));
        next.drafts = drafts;
        next.superseded_answer = before.answer.is_some() || before.superseded_answer;
        let alert = before.notification_id;
        report.id.clone_from(&previous.id);
        let created = old.or(new).map_or(report.at_ms, |m| m.created_ms);
        let last = [old, new]
            .iter()
            .flatten()
            .map(|m| m.last_activity_ms)
            .fold(report.at_ms, i64::max);
        self.asks.meta.insert(
            report.id.clone(),
            AskMeta {
                created_ms: created,
                last_activity_ms: last,
                deadline_ms: new.and_then(|m| m.deadline_ms),
                restored_ms: old
                    .and_then(|m| m.restored_ms)
                    .max(new.and_then(|m| m.restored_ms)),
            },
        );
        if let Some(meta) = old {
            self.asks.expired.push(ExpiredAsk {
                report: previous,
                meta,
                expired_at_ms: report.at_ms,
                reason: ExpiryReason::Superseded,
                note: None,
                absorbed: true,
            });
        }
        (report, alert)
    }

    /// Each card takes over the one before it, as successive asks would. Returns the survivor
    /// and the alerts of the cards it replaced.
    pub(super) fn fold(&mut self, cards: Vec<Report>) -> (Report, Vec<u64>) {
        let mut cards = cards.into_iter();
        let mut card = cards.next().expect("a card to fold into");
        let mut alerts = Vec::new();
        for next in cards {
            let (merged, alert) = self.absorb(card, next);
            card = merged;
            alerts.extend(alert);
        }
        (card, alerts)
    }

    /// Re-keys open asks canonically, then folds same-thread asks oldest first as successive
    /// asks would; the oldest ask's id survives and same-key draft cards give it their drafts.
    /// A thread with a queued answer waits until it is delivered.
    fn collapse(&mut self, roots: Roots, alerts: &mut Vec<u64>) -> bool {
        let mut changed = false;
        for report in self.reports.iter_mut().filter(|r| is_open_ask(r)) {
            changed |= report.envoy.as_mut().expect("Envoy item").rekey(roots);
        }
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, report) in self.reports.iter().enumerate() {
            if !report.acknowledged
                && report
                    .envoy
                    .as_ref()
                    .is_some_and(|e| e.kind != EnvoyItemKind::Stuck)
            {
                groups.entry(item(report).key.clone()).or_default().push(i);
            }
        }
        let mut gone = Vec::new();
        for slots in groups.into_values() {
            let (mut asks, cards): (Vec<usize>, Vec<usize>) = slots
                .iter()
                .partition(|&&i| item(&self.reports[i]).kind == EnvoyItemKind::Ask);
            if asks.is_empty()
                || slots.len() < 2
                || asks.iter().any(|&i| answered(&self.reports[i]))
            {
                continue;
            }
            asks.sort_by_key(|&i| self.reports[i].at_ms);
            let (mut card, retired) =
                self.fold(asks.iter().map(|&i| self.reports[i].clone()).collect());
            alerts.extend(retired);
            let drafts = &mut card.envoy.as_mut().expect("Envoy item").drafts;
            for &i in &cards {
                merge_drafts(drafts, item(&self.reports[i]).drafts.iter().cloned());
            }
            self.reports[asks[0]] = card;
            gone.extend(slots.into_iter().filter(|&i| i != asks[0]));
            changed = true;
        }
        let mut i = 0;
        self.reports.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        changed
    }

    fn expire_at(
        &mut self,
        i: usize,
        reason: ExpiryReason,
        note: Option<String>,
        now: i64,
    ) -> Option<u64> {
        let report = if item(&self.reports[i]).drafts.is_empty() {
            self.reports.remove(i)
        } else {
            let report = self.reports[i].clone();
            show_drafts(&mut self.reports[i]);
            report
        };
        let alert = item(&report).notification_id;
        let meta = self
            .asks
            .meta
            .remove(&report.id)
            .unwrap_or_else(|| AskMeta::at(report.at_ms));
        self.asks.expired.push(ExpiredAsk {
            report,
            meta,
            expired_at_ms: now,
            reason,
            note,
            absorbed: false,
        });
        alert
    }

    /// Moves an open ask to the expired list; pending drafts stay as a draft card, as on
    /// Acknowledge. Refuses an ask whose answer waits for delivery. Returns the alert to retire.
    pub fn expire(
        &mut self,
        id: &str,
        reason: ExpiryReason,
        note: Option<String>,
        now: i64,
    ) -> io::Result<Option<u64>> {
        let i = self
            .reports
            .iter()
            .position(|r| r.id == id && is_open_ask(r))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No open Envoy ask"))?;
        if answered(&self.reports[i]) {
            return Err(io::Error::other(
                "An answer to this ask is waiting for delivery",
            ));
        }
        let alert = self.expire_at(i, reason, note, now);
        self.save()?;
        Ok(alert)
    }

    /// Reopens an expired ask under its id, taking over the draft card its thread left.
    pub fn restore(&mut self, id: &str, revision: &str, now: i64) -> io::Result<()> {
        let i = self
            .asks
            .expired
            .iter()
            .position(|e| e.report.id == id && e.revision() == revision && !e.absorbed)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No restorable expired ask"))?;
        let entry = self.asks.expired[i].clone();
        let mut report = entry.report;
        report.envoy.as_mut().expect("Envoy item").rekey(&no_roots);
        let key = item(&report).key.clone();
        if self
            .reports
            .iter()
            .any(|r| is_open_ask(r) && (r.id == id || item(r).key == key))
        {
            return Err(io::Error::other("A newer ask in this thread is open"));
        }
        let mut drafts = Vec::new();
        self.reports.retain(|r| {
            let card = r.id == id
                || (!r.acknowledged
                    && r.envoy
                        .as_ref()
                        .is_some_and(|e| e.kind == EnvoyItemKind::Draft && e.key == key));
            if card {
                merge_drafts(&mut drafts, item(r).drafts.iter().cloned());
            }
            !card
        });
        report.envoy.as_mut().expect("Envoy item").drafts = drafts;
        self.asks.meta.insert(
            report.id.clone(),
            AskMeta {
                created_ms: entry.meta.created_ms,
                last_activity_ms: now,
                deadline_ms: None,
                restored_ms: Some(now),
            },
        );
        self.reports.push(report);
        // Reopen before dropping the entry: a crash in between leaves a duplicate, not a loss.
        self.save()?;
        self.asks.expired.remove(i);
        self.save()
    }

    /// Deletes an expired entry.
    pub fn dismiss(&mut self, id: &str, revision: &str) -> io::Result<bool> {
        let before = self.asks.expired.len();
        self.asks
            .expired
            .retain(|e| e.report.id != id || e.revision() != revision);
        let changed = self.asks.expired.len() != before;
        if changed {
            self.save()?;
        }
        Ok(changed)
    }

    /// Activity `(thread key, at_ms)` moves open asks in that thread forward, never back.
    fn note_activity(&mut self, activity: &[(String, i64)]) -> bool {
        let mut changed = false;
        for report in self.reports.iter().filter(|r| is_open_ask(r)) {
            if let Some(at) = activity
                .iter()
                .filter(|(key, _)| *key == item(report).key)
                .map(|(_, at)| *at)
                .max()
            {
                changed |= self.asks.bump(report, at);
            }
        }
        changed
    }

    /// Asks whose card gained a draft move to that draft's time.
    pub(super) fn note_drafts(&mut self) {
        for report in self.reports.iter().filter(|r| is_open_ask(r)) {
            if let Some(newest) = item(report).drafts.iter().map(|d| d.created_ms).max() {
                self.asks.bump(report, newest);
            }
        }
    }

    pub(super) fn note_answer(&mut self, id: &str, now: i64) {
        if let Some(report) = self.reports.iter().find(|r| r.id == id) {
            self.asks.bump(report, now);
        }
    }

    /// Collapses duplicate asks, applies thread `activity` (`(thread key, at_ms)`), drops
    /// expired entries past 30 days, and expires open asks without a queued answer whose
    /// deadline passed or that sat idle `idle_days` (0 is off). `None` when nothing changed;
    /// otherwise the alerts to retire.
    pub fn sweep(
        &mut self,
        now: i64,
        idle_days: u32,
        roots: Roots,
        activity: &[(String, i64)],
    ) -> io::Result<Option<Vec<u64>>> {
        let mut alerts = Vec::new();
        let mut changed = self.collapse(roots, &mut alerts);
        changed |= self.note_activity(activity);
        let kept = self.asks.expired.len();
        self.asks.expired.retain(|e| e.kept(now));
        changed |= self.asks.expired.len() != kept;
        let due: Vec<_> = self
            .reports
            .iter()
            .filter(|r| is_open_ask(r) && !answered(r))
            .filter_map(|r| {
                expiry(self.asks.meta(r), now, idle_days).map(|why| (r.id.clone(), why))
            })
            .collect();
        for (id, reason) in due {
            let i = self
                .reports
                .iter()
                .position(|r| r.id == id)
                .expect("due ask");
            alerts.extend(self.expire_at(i, reason, None, now));
            changed = true;
        }
        if !changed {
            return Ok(None);
        }
        self.save()?;
        Ok(Some(alerts))
    }
}

#[cfg(test)]
mod tests;
