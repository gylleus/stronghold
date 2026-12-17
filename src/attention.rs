//! Outstanding agent reports followed by the user's saved priority slots.

pub mod dismissals;
mod failures;
pub mod navigation;
pub mod needs;
pub mod restores;

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
};

use serde::{Deserialize, Serialize};

use crate::clan::ClanData;
use crate::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};

pub const FILE: &str = "attention-queue.json";
pub const ROOM: &str = "Audience";
/// Closed and run-failure reports are acknowledged this long after archiving; a closed
/// dwarf's counts from the report, since when it closed isn't stored.
pub const ARCHIVED_KEPT_MS: i64 = 30 * crate::wrap_up::DAY_MS;
/// A report reads Closed this long on fresh polls before retention may acknowledge it.
pub(crate) const CLOSED_SETTLE_MS: i64 = 10 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub node_id: String,
    pub handle: String,
    pub label: String,
    pub slot: u8,
    pub queued_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<crate::agent_reports::Report>,
}

/// Node ids of Stronghold's bots, which report without a terminal.
pub const BOT_PREFIX: &str = "bot:";

/// How a bot changes the one report it keeps.
#[derive(Debug, Clone, PartialEq)]
pub enum BotChange {
    /// Put this report up in place of the last one.
    Replace(Box<crate::agent_reports::Report>),
    /// Update the last report's text without putting it up again.
    Refresh(String),
    /// Take the last report down.
    Clear,
}

impl Entry {
    /// Synthetic run reports have no agent session to close or wrap up.
    pub fn failure_run(&self) -> Option<&str> {
        self.node_id.strip_prefix(failures::NODE_PREFIX)
    }

    /// A run failure or a bot's report: no agent session behind it.
    pub fn synthetic(&self) -> bool {
        self.failure_run().is_some() || self.node_id.starts_with(BOT_PREFIX)
    }

    /// Only a saved keybind slot grants a place in the Audience room.
    pub fn is_slot(&self) -> bool {
        (1..=9).contains(&self.slot) && self.report.is_none()
    }
}

pub fn eligible(node: &Node) -> bool {
    node.live
        && node.terminal_handle.is_some()
        && !matches!(node.kind, NodeKind::King | NodeKind::Subagent)
        && !node.is_parked()
        && !matches!(node.state, NodeState::Done | NodeState::Failed)
}

#[derive(Debug, Default)]
pub struct AttentionQueue {
    path: Option<PathBuf>,
    entries: Vec<Entry>,
    reports: Vec<Entry>,
    /// Latest acknowledgement or replacement of a transient ask per terminal.
    resolved: HashMap<String, i64>,
    replies: HashMap<crate::actions::ActionId, String>,
    asks: crate::agent_reports::EnvoyAsks,
    ordered: Vec<Entry>,
    restores: restores::Restores,
    /// Why `restores` couldn't be read; Restore and retention stay off so earlier restores
    /// aren't lost.
    restores_error: Option<String>,
    /// Report id → the first fresh poll that read it Closed; in memory only, so a relaunch
    /// restarts the settle.
    closed_since: HashMap<String, i64>,
}

impl AttentionQueue {
    pub fn dismissals(&self) -> dismissals::Dismissals {
        self.path
            .as_ref()
            .and_then(|p| dismissals::Dismissals::load(&p.with_file_name(dismissals::FILE)).ok())
            .unwrap_or_default()
    }

    pub fn default_path() -> PathBuf {
        crate::claude::hook::data_dir().join(FILE)
    }

    pub fn load(path: PathBuf) -> Self {
        let mut entries: Vec<Entry> = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        entries.retain(|e| (1..=9).contains(&e.slot));
        entries.sort_by_key(|e| (e.slot, e.queued_at_ms));
        let store =
            crate::agent_reports::Store::open(&path.with_file_name(crate::agent_reports::FILE));
        let (restores, restores_error) =
            match crate::envoy::inbox::load(&path.with_file_name(restores::FILE)) {
                Ok(restores) => (restores, None),
                Err(e) => {
                    log::warn!("loading {}: {e}", restores::FILE);
                    (restores::Restores::default(), Some(e.to_string()))
                }
            };
        let mut queue = Self {
            path: Some(path),
            entries,
            restores,
            restores_error,
            ..Self::default()
        };
        match store {
            Ok(store) => queue.set_store(store),
            Err(e) => {
                log::warn!("loading agent reports: {e}");
                queue.reorder();
            }
        }
        queue
    }

    pub(crate) fn set_store(&mut self, store: crate::agent_reports::Store) {
        self.resolved = store
            .reports
            .iter()
            .filter(|r| r.envoy.is_none() && (r.acknowledged || !r.from_ask))
            .filter_map(|r| Some((crate::ask::replies::handle(r)?.to_owned(), r.at_ms)))
            .collect();
        self.reports = Self::report_entries(store.reports);
        self.asks = store.asks;
        // A replaced ask expires when its replacement was asked, which can predate others.
        self.asks.expired.sort_by_key(|e| e.expired_at_ms);
        self.reorder();
    }

    pub(crate) fn settled(&self, handle: &str, at: i64) -> bool {
        self.resolved.get(handle).is_some_and(|time| *time >= at)
    }

    /// Record negative evidence before dispatch. Neither Claude nor Codex can
    /// reliably distinguish raw terminal injection from a human typing.
    pub(crate) fn agent_input(&mut self, handle: &str, text: &str) -> io::Result<()> {
        self.change_store(|store| {
            let mut changed = false;
            for r in &mut store.reports {
                if r.kind == "question"
                    && !r.acknowledged
                    && r.envoy.is_none()
                    && crate::ask::replies::handle(r) == Some(handle)
                    && crate::ask::replies::decision(&r.summary, text)
                {
                    let hash = crate::ask::replies::fingerprint(text);
                    if !r.agent_inputs.contains(&hash) {
                        r.agent_inputs.push(hash);
                        changed = true;
                    }
                }
            }
            if changed {
                store.save()?;
            }
            Ok(())
        })
    }

    /// Bind a submitted composer or King reply to the question visible at dispatch.
    /// Key presses, permission responses and failed sends never settle a report.
    pub(crate) fn track_reply(
        &mut self,
        id: crate::actions::ActionId,
        action: &crate::actions::Action,
    ) {
        use crate::actions::Action;
        let input = match action {
            Action::Send { input, .. } => input,
            Action::CheckedSend { inputs, .. } if inputs.len() == 1 => &inputs[0],
            _ => return,
        };
        let Some(text) = input
            .text
            .as_deref()
            .filter(|_| input.enter && !input.interrupt)
        else {
            return;
        };
        let mut questions = self
            .reports
            .iter()
            .filter(|e| e.handle == action.handle())
            .filter_map(|e| e.report.as_ref())
            .filter(|r| r.kind == "question" && r.envoy.is_none());
        if let Some(report) = questions.next()
            && questions.next().is_none()
            && crate::ask::replies::decision(&report.summary, crate::ask::replies::relay(text))
        {
            self.replies.insert(id, report.id.clone());
        }
    }

    pub(crate) fn finish_reply(
        &mut self,
        result: &crate::actions::ActionResult,
    ) -> io::Result<bool> {
        let Some(id) = self.replies.remove(&result.id) else {
            return Ok(false);
        };
        if result.outcome.is_err() {
            return Ok(false);
        }
        self.change_store(|store| store.acknowledge(&id))?;
        Ok(true)
    }

    /// Creation, activity and deadline of a report's item; plain reports date from `at_ms`.
    pub fn meta(&self, report: &crate::agent_reports::Report) -> crate::agent_reports::AskMeta {
        self.asks.meta(report)
    }

    /// Envoy asks that closed without an answer, oldest first.
    pub fn expired(&self) -> &[crate::agent_reports::ExpiredAsk] {
        &self.asks.expired
    }

    pub fn asks(&self) -> &crate::agent_reports::EnvoyAsks {
        &self.asks
    }

    pub fn restores(&self) -> &restores::Restores {
        &self.restores
    }

    /// Brings an archived report back into the list until it is acknowledged.
    pub fn restore_archived(&mut self, id: &str, now: i64) -> io::Result<()> {
        if let Some(error) = &self.restores_error {
            return Err(io::Error::other(format!(
                "{} is unreadable ({error}); not overwriting it",
                restores::FILE
            )));
        }
        let path = self
            .sibling(restores::FILE)
            .ok_or_else(|| io::Error::other("No report store"))?;
        let pending: HashSet<&str> = self
            .reports
            .iter()
            .filter_map(|e| e.report.as_ref().map(|r| r.id.as_str()))
            .collect();
        self.restores
            .restore(&path, id, now, |id| pending.contains(id))
    }

    /// Acknowledges one archived report by id, never its node's other reports.
    pub fn dismiss_archived(&mut self, id: &str) -> io::Result<()> {
        self.change_store(|s| s.acknowledge(id))
    }

    fn report_entries(reports: Vec<crate::agent_reports::Report>) -> Vec<Entry> {
        reports
            .into_iter()
            .filter(|r| !r.acknowledged)
            .map(|r| Entry {
                node_id: r.node_id.clone(),
                handle: r
                    .origin
                    .terminal_handle
                    .clone()
                    .or_else(|| r.node_id.strip_prefix("term:").map(str::to_owned))
                    .unwrap_or_default(),
                label: r.label.clone(),
                slot: 0,
                queued_at_ms: r.at_ms,
                report: Some(r),
            })
            .collect()
    }

    /// Questions and blockers first, then done reports, then manual priority slots.
    pub fn ordered_entries(&self) -> &[Entry] {
        &self.ordered
    }

    pub fn get(&self, id: &NodeId) -> Option<&Entry> {
        self.entries.iter().find(|e| e.node_id == id.as_str())
    }

    /// A slot shortcut toggles membership; zero is the explicit leave command.
    pub fn toggle_slot(&mut self, node: &Node, slot: u8, now_ms: i64) -> bool {
        if slot == 0 {
            let acknowledged = self.acknowledge(&node.id);
            return self.remove(&node.id) || acknowledged;
        }
        if self.get(&node.id).is_some_and(|e| e.slot == slot) {
            self.remove(&node.id)
        } else {
            self.enqueue(node, slot, now_ms)
        }
    }

    pub fn enqueue(&mut self, node: &Node, slot: u8, now_ms: i64) -> bool {
        if !(1..=9).contains(&slot)
            || !eligible(node)
            || self.get(&node.id).is_some_and(|e| e.slot == slot)
        {
            return false;
        }
        // A clock rollback or two presses in one millisecond must still append.
        let queued_at_ms = self
            .entries
            .iter()
            .map(|e| e.queued_at_ms)
            .max()
            .map_or(now_ms, |last| now_ms.max(last.saturating_add(1)));
        self.entries.retain(|e| e.node_id != node.id.as_str());
        self.entries.push(Entry {
            node_id: node.id.to_string(),
            handle: node.terminal_handle.clone().unwrap_or_default(),
            label: node.label.clone(),
            slot,
            queued_at_ms,
            report: None,
        });
        self.entries.sort_by_key(|e| (e.slot, e.queued_at_ms));
        self.reorder();
        self.save();
        true
    }

    pub fn remove(&mut self, id: &NodeId) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.node_id != id.as_str());
        self.save_if_changed(before)
    }

    /// An absent, failed or empty poll proves nothing about saved terminals.
    pub fn reconcile(&mut self, data: Option<&ClanData>, snapshot: &ClanSnapshot) -> bool {
        let Some(data) = data.filter(|d| d.errors.is_empty() && !d.terminals.is_empty()) else {
            return false;
        };
        let before = self.entries.len();
        self.entries.retain(|e| {
            !snapshot.objects.iter().any(|n| n.id.as_str() == e.node_id)
                && data.terminals.iter().any(|t| t.handle == e.handle)
                && snapshot
                    .node(&NodeId(e.node_id.clone()))
                    .is_none_or(eligible)
        });
        self.save_if_changed(before)
    }

    fn reorder(&mut self) {
        self.reports.sort_by_key(|e| {
            let r = e.report.as_ref().expect("report entry");
            (
                !r.needs_input(),
                std::cmp::Reverse(
                    r.envoy
                        .as_ref()
                        .map_or(crate::notify::Severity::Warn, |e| e.severity),
                ),
                std::cmp::Reverse(r.at_ms),
                r.id.clone(),
            )
        });
        self.ordered = self.reports.clone();
        self.ordered.extend(self.entries.iter().cloned());
    }

    /// `file` in the queue's data dir.
    fn sibling(&self, file: &str) -> Option<PathBuf> {
        self.path.as_ref().map(|p| p.with_file_name(file))
    }

    fn reports_path(&self) -> Option<PathBuf> {
        self.sibling(crate::agent_reports::FILE)
    }

    pub fn snooze_todo(&mut self, id: &str, now: i64) -> io::Result<()> {
        if let Some(path) = self.reports_path() {
            let mut store = crate::agent_reports::Store::open(&path)?;
            store.snooze(id, now)?;
            self.set_store(store);
        }
        Ok(())
    }

    pub fn acknowledge(&mut self, node: &NodeId) -> bool {
        let Some(report) = self
            .reports
            .iter()
            .find(|e| {
                e.node_id == node.as_str() && e.report.as_ref().is_some_and(|r| r.envoy.is_none())
            })
            .and_then(|e| e.report.as_ref())
        else {
            return false;
        };
        let Some(path) = self.reports_path() else {
            return false;
        };
        if let Err(e) = crate::agent_reports::Store::open(&path)
            .and_then(|mut s| s.acknowledge_agent(node.as_str(), &report.origin))
        {
            log::warn!("acknowledging agent report: {e}");
            return false;
        }
        self.reports.retain(|e| {
            e.node_id != node.as_str() || e.report.as_ref().is_some_and(|r| r.envoy.is_some())
        });
        self.reorder();
        true
    }

    pub fn refresh_reports(
        &mut self,
        data: &ClanData,
        snapshot: &ClanSnapshot,
        claude: Option<&crate::claude::ClaudeData>,
    ) -> std::io::Result<()> {
        let Some(path) = self.reports_path() else {
            return Ok(());
        };
        let mut store = crate::agent_reports::Store::open(&path)?;
        let mut changed = failures::refresh(
            &mut store,
            path.parent().expect("reports directory"),
            data,
            snapshot.built_at_ms,
        )?;
        for report in store.reports.iter_mut().filter(|r| !r.acknowledged) {
            if report.envoy.is_some() {
                let node = snapshot
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Envoy && n.live);
                let node_id = node.map_or("role:envoy", |n| n.id.as_str());
                let handle = node.and_then(|n| n.terminal_handle.clone());
                if report.node_id != node_id
                    || report.origin.terminal_handle != handle
                    || report.label != "Envoy"
                {
                    report.node_id = node_id.into();
                    report.origin.terminal_handle = handle;
                    report.label = "Envoy".into();
                    changed = true;
                }
                continue;
            }
            if let Some(agent) =
                crate::review::view::resolve_agent(&report.origin, snapshot, &data.terminals)
                && (report.node_id != agent.id.as_str() || report.label != agent.label)
            {
                report.node_id = agent.id.to_string();
                report.label = agent.label;
                changed = true;
            }
            let handle = crate::ask::replies::handle(report);
            if report.kind == "question"
                && handle.is_some_and(|h| {
                    data.terminal(h).is_some_and(|terminal| {
                        claude.is_some_and(|c| crate::ask::replies::confirmed(c, terminal, report))
                    })
                })
                && !crate::messages::Store::new(path.parent().expect("report directory"))
                    .addressed_elsewhere(
                        report,
                        handle.and_then(|h| claude?.turn(h)?.last_prompt_ms),
                    )
                    .unwrap_or_else(|e| {
                        log::warn!("checking message recipient: {e}");
                        false
                    })
            {
                report.acknowledged = true;
                changed = true;
            }
        }
        changed |= self.retire(&mut store.reports, data, snapshot);
        if changed {
            store.save()?;
        }
        self.set_store(store);
        Ok(())
    }

    /// Acknowledges closed dwarves' and run failures' archived reports past retention.
    /// Irreversible, so a dwarf counts as closed only on a list that proves absence.
    fn retire(
        &mut self,
        reports: &mut [crate::agent_reports::Report],
        data: &ClanData,
        snapshot: &ClanSnapshot,
    ) -> bool {
        use needs::{ArchiveReason, RUN_FAILURE_MAX_AGE_MS, Reporter};
        if self.restores_error.is_some() {
            return false;
        }
        let now = snapshot.built_at_ms;
        let polled = data
            .terminals_polled_at_ms
            .filter(|_| data.proves_absence(now));
        let mut closed = HashSet::new();
        let mut changed = false;
        for report in reports.iter_mut().filter(|r| !r.acknowledged) {
            let reporter = Reporter::of(snapshot, &report.node_id);
            // Check the terminal list too: a listed plain terminal joins the snapshot's nodes
            // only later.
            let listed = report
                .origin
                .terminal_handle
                .as_deref()
                .or_else(|| report.node_id.strip_prefix("term:"))
                .is_some_and(|h| data.terminals.iter().any(|t| t.handle == h));
            let age = now - report.at_ms;
            let due = match (self.restores.archive_reason(report, reporter, now), polled) {
                (Some(ArchiveReason::RunFailure), _) => {
                    age >= RUN_FAILURE_MAX_AGE_MS + ARCHIVED_KEPT_MS
                }
                (Some(ArchiveReason::Closed), Some(polled)) if !listed => {
                    // One fresh poll can be partial while Orca restores tabs after a relaunch.
                    let since = *self.closed_since.entry(report.id.clone()).or_insert(polled);
                    closed.insert(report.id.clone());
                    age >= ARCHIVED_KEPT_MS && polled - since >= CLOSED_SETTLE_MS
                }
                // A live dwarf's done report keeps the whip off it and keeps it wrappable.
                (Some(ArchiveReason::Done), _) => false,
                _ => false,
            };
            if due {
                report.acknowledged = true;
                changed = true;
            }
        }
        if polled.is_some() {
            self.closed_since.retain(|id, _| closed.contains(id));
        } else {
            // An outage then a partial list must not count as a settled absence.
            self.closed_since.clear();
        }
        changed
    }

    fn save_if_changed(&mut self, before: usize) -> bool {
        let changed = self.entries.len() != before;
        if changed {
            self.reorder();
            self.save();
        }
        changed
    }

    pub fn answer_envoy(
        &mut self,
        id: &str,
        revision: &str,
        answer: crate::agent_reports::EnvoyAnswer,
        now: i64,
    ) -> io::Result<()> {
        self.change_store(|s| s.queue_envoy_answer(id, revision, answer, now))
    }

    pub fn close_envoy(&mut self, id: &str, revision: &str) -> io::Result<()> {
        self.change_store(|s| s.close_envoy_item(id, revision))
    }

    pub fn restore_expired(&mut self, id: &str, revision: &str, now: i64) -> io::Result<()> {
        self.change_store(|s| s.restore(id, revision, now))
    }

    /// An entry already gone counts as dismissed.
    pub fn dismiss_expired(&mut self, id: &str, revision: &str) -> io::Result<()> {
        self.change_store(|s| s.dismiss(id, revision).map(drop))
    }

    fn change_store(
        &mut self,
        change: impl FnOnce(&mut crate::agent_reports::Store) -> io::Result<()>,
    ) -> io::Result<()> {
        let path = self
            .reports_path()
            .ok_or_else(|| io::Error::other("No report store"))?;
        let mut store = crate::agent_reports::Store::open(&path)?;
        change(&mut store)?;
        self.set_store(store);
        Ok(())
    }

    /// Changes the one report bot `node_id` keeps. Returns whether a new report went up (an
    /// unchanged one isn't put up again).
    pub fn change_bot_report(&mut self, node_id: &str, change: BotChange) -> io::Result<bool> {
        let mut posted = false;
        self.change_store(|store| {
            let current = || {
                store
                    .reports
                    .iter()
                    .filter(|r| r.node_id == node_id && !r.acknowledged)
            };
            match change {
                BotChange::Replace(report) => {
                    if current().any(|r| r.kind == report.kind && r.summary == report.summary) {
                        return Ok(());
                    }
                    // By node id: bot and run-failure reports share an empty origin, so
                    // `Store::accept` would take them for one sender.
                    store.reports.retain(|r| r.node_id != node_id);
                    store.reports.push(*report);
                    posted = true;
                }
                BotChange::Refresh(summary) => {
                    if !current().any(|r| r.summary != summary) {
                        return Ok(());
                    }
                    for r in store
                        .reports
                        .iter_mut()
                        .filter(|r| r.node_id == node_id && !r.acknowledged)
                    {
                        r.summary.clone_from(&summary);
                    }
                }
                BotChange::Clear => {
                    if current().next().is_none() {
                        return Ok(());
                    }
                    for r in store.reports.iter_mut().filter(|r| r.node_id == node_id) {
                        r.acknowledged = true;
                    }
                }
            }
            store.save()
        })?;
        Ok(posted)
    }

    pub fn reload_reports(&mut self) -> io::Result<()> {
        if let Some(path) = self.reports_path() {
            self.set_store(crate::agent_reports::Store::open(&path)?);
        }
        Ok(())
    }

    fn save(&self) {
        if let Some(path) = &self.path
            && let Err(error) = self.write(path)
        {
            log::warn!("{}: {error}", path.display());
        }
    }

    fn write(&self, path: &std::path::Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(&self.entries).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests;
