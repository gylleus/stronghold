//! The app side of the review queue: ingests marks (control API and pending file), applies
//! GitHub reads, notifies, saves, and draws the Reviews pane,
//! the status bar's review counts and the clan's "PR" badges.

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui;
use serde_json::{Value, json};

use super::{StrongholdApp, now_ms, repaint_once};
use crate::control::{ControlError, ErrorCode};
use crate::model::NodeId;
use crate::notify::{Incoming, Severity, Source};
use crate::orca::review::{OpenRequest, OpenWhat};
use crate::review::github::GhCli;
use crate::review::mark::{self, Origin};
use crate::review::poller::{GithubPoller, POLL_INTERVAL};
use crate::review::queue::{AddOutcome, ReviewQueue};
use crate::review::view::{
    AgentRef, ReviewRow, check_ready_origin, queue_json, resolve_agent, rows,
};
use crate::review::{ReadyMark, ReviewCommand};
use crate::ui::review::ReviewAction;

/// How often merged/closed and long-resolved entries are dropped.
const PRUNE_EVERY_MS: i64 = 10_000;

pub(super) struct AppReview {
    pub(super) queue: ReviewQueue,
    link_node: Option<NodeId>,
    link_url: String,
    /// Where the queue is saved; `None` keeps it in memory.
    pub(super) path: Option<PathBuf>,
    poller: GithubPoller,
    /// The queue changed since it was last saved.
    dirty: bool,
    /// URLs last handed to the poller.
    watched: Vec<String>,
    last_prune_ms: i64,
    discovery_targets: Vec<crate::review::discovery::Target>,
    seen_reports: HashSet<String>,
}

impl AppReview {
    /// Loads the saved queue, takes the marks queued while the app was down and starts the
    /// GitHub poller.
    pub(super) fn start(ctx: &egui::Context) -> Self {
        let path = crate::review::queue::ReviewQueue::default_path();
        let mut queue = ReviewQueue::load(&path);
        let pending = crate::claude::hook::data_dir().join(mark::PENDING_FILE);
        let taken = mark::take_pending(&pending);
        if !taken.is_empty() {
            log::info!(
                "review: {} marks queued while Stronghold was down",
                taken.len()
            );
        }
        for m in &taken {
            queue.add(m);
        }
        let poller = GithubPoller::spawn(GhCli::default(), POLL_INTERVAL, Some(repaint_once(ctx)));
        let mut review = Self::with(queue, Some(path.clone()), poller, !taken.is_empty());
        // A dwarf's newest report replaces its previous report in the attention store.
        // History preserves those earlier PR links, including handovers before this build.
        match crate::history::History::new(path.parent().expect("queue parent")).read() {
            Ok(history) => {
                for report in history.events.into_iter().filter_map(|e| e.report) {
                    if review.seen_reports.insert(report.id.clone()) {
                        for mark in crate::review::discovery::report_marks(&report) {
                            review.dirty |= review.queue.add(&mark) != AddOutcome::Unchanged;
                        }
                    }
                }
            }
            Err(e) => log::warn!("review: reading historical report URLs: {e}"),
        }
        review
    }

    fn with(queue: ReviewQueue, path: Option<PathBuf>, poller: GithubPoller, dirty: bool) -> Self {
        Self {
            queue,
            link_node: None,
            link_url: String::new(),
            path,
            poller,
            dirty,
            watched: Vec::new(),
            last_prune_ms: 0,
            discovery_targets: Vec::new(),
            seen_reports: HashSet::new(),
        }
    }
}

impl AppReview {
    pub(super) fn entries(&self) -> impl Iterator<Item = &crate::review::Entry> {
        self.queue.entries()
    }
}

impl StrongholdApp {
    /// The node of the agent with identity `origin`, in the current snapshot.
    pub(super) fn review_agent(&self, origin: &Origin) -> Option<AgentRef> {
        let snapshot = self.snapshot.as_ref()?;
        let terminals = self.data.as_ref().map_or(&[][..], |d| &d.terminals[..]);
        resolve_agent(origin, snapshot, terminals)
    }

    /// The listed rows with their agents resolved.
    pub(super) fn review_rows(&self, now_ms: i64) -> Vec<ReviewRow> {
        rows(&self.review.queue, now_ms, |o| self.review_agent(o))
    }

    /// Per frame: applies GitHub reads, prunes, keeps the poller's
    /// watch list current, notifies about new entries, marks clan nodes and saves.
    pub(super) fn poll_review(&mut self, ctx: &egui::Context) {
        let now = now_ms();
        let mut rang = false;
        for mark in self.review.poller.discoveries() {
            self.review.dirty |= self.review.queue.add(&mark) != AddOutcome::Unchanged;
        }
        for (url, result) in self.review.poller.updates() {
            let agent = self
                .review
                .queue
                .get(&url)
                .and_then(|e| self.review_agent(&e.origin))
                .filter(|a| a.live)
                .map(|a| a.id);
            if self.review.queue.apply_status(&url, result, now) {
                let now_s = ctx.input(|i| i.time);
                self.holds()
                    .for_each(|farm| farm.celebrate_merge(agent.clone(), now_s));
                rang = true;
            }
            self.review.dirty = true;
            self.overlays_changed = true;
        }
        if now - self.review.last_prune_ms >= PRUNE_EVERY_MS {
            self.review.last_prune_ms = now;
            if let Some(data) = &self.data {
                let targets = crate::review::discovery::targets(data);
                if targets != self.review.discovery_targets {
                    self.review.poller.discover(targets.clone());
                    self.review.discovery_targets = targets;
                }
            }

            // Reports are persisted by both report_to_karl and its deprecated alias, even
            // while the window is offline. Replay each once, including historical reports.
            if let Some(path) = &self.review.path {
                for mark in mark::take_pending(&path.with_file_name(mark::PENDING_FILE)) {
                    self.review.dirty |= self.review.queue.add(&mark) != AddOutcome::Unchanged;
                }
                match crate::agent_reports::Store::open(
                    &path.with_file_name(crate::agent_reports::FILE),
                ) {
                    Ok(store) => {
                        for report in store.reports {
                            if self.review.seen_reports.insert(report.id.clone()) {
                                for mark in crate::review::discovery::report_marks(&report) {
                                    self.review.dirty |=
                                        self.review.queue.add(&mark) != AddOutcome::Unchanged;
                                }
                            }
                        }
                    }
                    Err(e) => log::warn!("review: reading report URLs: {e}"),
                }
            }
            let archived = self.review.path.as_ref().map_or(Ok(()), |path| {
                self.review.queue.archive_merges(
                    &crate::history::History::new(path.parent().expect("queue parent")),
                    now,
                )
            });
            match archived {
                Ok(()) => self.review.dirty |= self.review.queue.prune(now),
                Err(e) => log::warn!("keeping review entries: history write failed: {e}"),
            }
        }
        let urls = self.review.queue.poll_urls();
        if urls != self.review.watched {
            self.review.poller.watch(urls.clone());
            self.review.watched = urls;
        }
        let arrivals = self.review.queue.take_celebrations(now);
        if !arrivals.is_empty() {
            self.review.dirty = true;
            // Commit receipts before showing anything, including when the hold is hidden.
            if self.save_review() {
                let time = ctx.input(|i| i.time);
                for entry in &arrivals {
                    let agent = self
                        .review_agent(&entry.origin)
                        .filter(|a| {
                            a.live
                                && self
                                    .snapshot
                                    .as_ref()
                                    .and_then(|s| s.node(&a.id))
                                    .is_none_or(|n| !n.is_parked())
                        })
                        .map(|a| a.id);
                    self.holds()
                        .for_each(|farm| farm.celebrate_pr(agent.clone(), time));
                }
                ctx.request_repaint();
            } else {
                self.review.queue.retry_celebrations(&arrivals);
            }
        }
        let new = self.review.queue.take_new(now);
        if !new.is_empty() {
            self.review.dirty = true;
            self.overlays_changed = true;
            if self.whip_window.whip().notify {
                for entry in &new {
                    let notification = self.review_notification(entry);
                    self.raise(notification);
                }
            }
        }
        self.farm
            .set_weekly_shipments(self.review.queue.shipments.count(now));
        if rang {
            self.ship_bell();
            ctx.request_repaint();
        }
        let rows = self.review_rows(now);
        self.clan
            .set_pr_ready(held_review_nodes(&self.review.queue, &rows, now));
        self.save_review();
    }

    fn save_review(&mut self) -> bool {
        if !self.review.dirty {
            return true;
        }
        if let Some(path) = &self.review.path
            && let Err(e) = self.review.queue.save(path)
        {
            log::warn!("review: saving {}: {e}", path.display());
            return false;
        }
        self.review.dirty = false;
        true
    }

    fn review_notification(&self, entry: &crate::review::Entry) -> Incoming {
        let title = entry.title();
        let agent = self
            .review_agent(&entry.origin)
            .map(|a| a.label)
            .or_else(|| entry.origin.terminal_handle.clone())
            .unwrap_or_else(|| "unknown agent".into());
        let mut body = format!("from {agent}");
        if let Some(summary) = &entry.summary {
            body.push_str(&format!(": {summary}"));
        }
        let title = format!(
            "Stronghold: PR ready for review: {}{}",
            entry.pr.short(),
            if title.is_empty() {
                String::new()
            } else {
                format!(" {title}")
            }
        );
        let mut n =
            Incoming::new(Source::Review, Severity::Info, &title, &body).with_target(entry.url());
        n.agent_label = Some(agent);
        n
    }

    /// Whether a notification or alert is about a PR in the queue (its target is the PR URL).
    pub(super) fn is_review_alert(&self, targets: &[String]) -> bool {
        targets.iter().any(|t| self.review.queue.get(t).is_some())
    }

    /// Answers a review method of the control API.
    pub(super) fn control_review(&mut self, command: ReviewCommand) -> Result<Value, ControlError> {
        let now = now_ms();
        match command {
            ReviewCommand::Ready(mark) => self.review_mark(&mark, now),
            ReviewCommand::Queue => {
                let rows = self.review_rows(now);
                Ok(queue_json(&rows, self.review.queue.github_unavailable()))
            }
            ReviewCommand::Dismiss { url } => self.review_resolve(&url, false, now),
            ReviewCommand::Reviewed { url } => self.review_resolve(&url, true, now),
        }
    }

    fn review_mark(&mut self, mark: &ReadyMark, now: i64) -> Result<Value, ControlError> {
        let terminals = self.data.as_ref().map_or(&[][..], |d| &d.terminals[..]);
        check_ready_origin(&mark.origin, self.snapshot.as_ref(), terminals)?;
        let outcome = self.review.queue.add(mark);
        log::info!(
            "review: {} marked ready ({outcome:?}) by {:?}",
            mark.pr,
            mark.origin
        );
        self.review.dirty = true;
        self.overlays_changed = true;
        let url = mark.pr.url();
        // A new PR is read when it joins the watch list; a known one is read again now.
        if outcome != AddOutcome::New {
            self.review.poller.refresh(vec![url.clone()]);
        }
        let agent = self.review_agent(&mark.origin);
        let count = self.review_rows(now).len();
        self.save_review();
        Ok(json!({
            "url": url,
            "outcome": match outcome {
                AddOutcome::New => "new",
                AddOutcome::Updated => "updated",
                AddOutcome::Unchanged => "unchanged",
            },
            "agent": agent,
            "origin": mark.origin,
            "count": count,
        }))
    }

    fn review_resolve(
        &mut self,
        url: &str,
        reviewed: bool,
        now: i64,
    ) -> Result<Value, ControlError> {
        let found = if reviewed {
            self.review.queue.mark_reviewed(url, now)
        } else {
            self.review.queue.dismiss(url, now)
        };
        if !found {
            return Err(ControlError::new(
                ErrorCode::NotFound,
                format!("{url} is not in the review queue"),
            ));
        }
        self.review.dirty = true;
        self.overlays_changed = true;
        self.save_review();
        Ok(json!({ "url": url, "resolved": if reviewed { "reviewed" } else { "dismissed" } }))
    }

    /// PRs ready for review and PRs that need a look.
    pub(super) fn review_counts(&self, now_ms: i64) -> (usize, usize) {
        let rows = self.review_rows(now_ms);
        let count = |section| rows.iter().filter(|r| r.section == section).count();
        (
            count(crate::review::view::ReviewSection::Ready),
            count(crate::review::view::ReviewSection::NeedsLook),
        )
    }

    pub(super) fn open_review_queue(&mut self) {
        self.review_open_requested = true;
    }

    pub(super) fn reviews_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let rows = self.review_rows(now_ms);
        let action =
            crate::ui::reviews::reviews(ui, &rows, self.review.queue.github_unavailable(), now_ms);
        if let Some(id) = action.and_then(|a| self.apply_review_action(a)) {
            self.select_and_focus(id);
        }
    }

    pub(super) fn open_node_review(&mut self, id: &NodeId, what: OpenWhat) {
        let handle = self
            .snapshot
            .as_ref()
            .and_then(|s| s.node(id))
            .and_then(|n| n.terminal_handle.clone());
        let mut pr = None;
        if what == OpenWhat::Pr {
            let rows = self.review_rows(now_ms());
            let matches: Vec<_> = rows
                .iter()
                .filter(|r| r.agent.as_ref().is_some_and(|a| &a.id == id))
                .collect();
            if matches.len() > 1 {
                self.orca_review_feedback(Err(
                    "Multiple PRs for this dwarf; choose one in the review queue".into(),
                ));
                return;
            }
            pr = matches
                .first()
                .and_then(|r| crate::review::PrRef::parse(&r.url));
        }
        self.submit_orca_review(handle, OpenRequest { what, pr });
    }

    fn submit_orca_review(&mut self, handle: Option<String>, request: OpenRequest) {
        let handle = handle.or_else(|| request.pr.as_ref().map(|_| String::new()));
        let Some(handle) = handle else {
            self.orca_review_feedback(Err(
                "No terminal for this review; select a live dwarf".into()
            ));
            return;
        };
        let request = crate::ui::terminal::ActionRequest {
            action: crate::actions::Action::Review { handle, request },
            kind: crate::ui::terminal::InputKind::Open,
        };
        let id = self.actions.submit(request.action.clone());
        self.input.submitted(id, &request);
    }

    pub(super) fn orca_review_done(&mut self, result: &crate::actions::ActionResult) {
        if matches!(result.action, crate::actions::Action::Review { .. }) {
            self.orca_review_feedback(result.outcome.clone().map(|()| {
                result
                    .note
                    .clone()
                    .unwrap_or_else(|| "Opened in Orca".into())
            }));
        }
    }

    fn orca_review_feedback(&mut self, result: Result<String, String>) {
        let (severity, message) = match result {
            Ok(message) => (Severity::Info, message),
            Err(message) => (Severity::Warn, message),
        };
        self.raise(Incoming::new(
            Source::Review,
            severity,
            "Review in Orca",
            &message,
        ));
    }

    pub(super) fn orca_link_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.review.link_node.clone() else {
            return;
        };
        let mut open = true;
        let mut submit = false;
        egui::Window::new("Link in Orca")
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Open a link beside this dwarf’s terminal");
                ui.text_edit_singleline(&mut self.review.link_url);
                let valid = crate::orca::review::validate_url(&self.review.link_url);
                submit = ui
                    .add_enabled(valid.is_ok(), egui::Button::new("Open in Orca"))
                    .clicked();
                if !self.review.link_url.is_empty()
                    && let Err(error) = valid
                {
                    ui.label(error);
                }
            });
        if submit {
            self.open_node_review(&id, OpenWhat::Url(self.review.link_url.clone()));
            self.review.link_url.clear();
        }
        if !open || submit {
            self.review.link_node = None;
        }
    }

    /// Applies a click in the review section; returns a node to select.
    pub(super) fn apply_review_action(&mut self, action: ReviewAction) -> Option<NodeId> {
        let now = now_ms();
        match action {
            ReviewAction::StartDwarf(kickoff) => self.spawn.dialog.open_kickoff(kickoff),
            ReviewAction::Open(url) => super::open_in_browser(&url),
            ReviewAction::InOrca { url, diff } => {
                let handle = self.review.queue.get(&url).and_then(|entry| {
                    self.review_agent(&entry.origin)
                        .and_then(|a| self.snapshot.as_ref()?.node(&a.id)?.terminal_handle.clone())
                        .or_else(|| entry.origin.terminal_handle.clone())
                });
                self.submit_orca_review(
                    handle,
                    OpenRequest {
                        what: if diff { OpenWhat::Diff } else { OpenWhat::Pr },
                        pr: crate::review::PrRef::parse(&url),
                    },
                );
            }
            ReviewAction::NodeInOrca { id, what } => self.open_node_review(&id, what),
            ReviewAction::LinkInOrca(id) => self.review.link_node = Some(id),
            ReviewAction::Dismiss(url) => {
                let _ = self.review_resolve(&url, false, now);
            }
            ReviewAction::Reviewed(url) => {
                let _ = self.review_resolve(&url, true, now);
            }
            ReviewAction::Select(id) => return Some(id),
        }
        None
    }
}

fn held_review_nodes(queue: &ReviewQueue, rows: &[ReviewRow], now: i64) -> HashSet<NodeId> {
    crate::waiting::review_nodes(queue, rows, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::github::{GhError, GhSource, PrStatus};
    use crate::review::mark::MarkSource;

    struct NoGh;

    impl GhSource for NoGh {
        fn view(&self, _: &str, _: i64) -> Result<PrStatus, GhError> {
            Err(GhError::Unavailable("test".into()))
        }
    }

    #[test]
    fn pending_marks_are_taken_into_a_fresh_queue() {
        let dir = tempfile::tempdir().unwrap();
        let pending = dir.path().join(mark::PENDING_FILE);
        let m = ReadyMark::new(
            "https://github.com/o/r/pull/1",
            None,
            None,
            Origin::default(),
            MarkSource::Cli,
            1,
        )
        .unwrap();
        mark::append_pending(&pending, &m).unwrap();
        let mut queue = ReviewQueue::default();
        for m in mark::take_pending(&pending) {
            queue.add(&m);
        }
        let review = AppReview::with(
            queue,
            None,
            GithubPoller::spawn(NoGh, POLL_INTERVAL, None),
            true,
        );
        assert_eq!(review.queue.visible(2).len(), 1);
        assert!(!pending.exists());
    }
    #[test]
    fn released_review_rows_stay_listed_without_marking_their_node_ready() {
        let url = "https://github.com/o/r/pull/1";
        let id = NodeId::terminal("reviewer");
        let mut queue = ReviewQueue::default();
        queue
            .add(&ReadyMark::new(url, None, None, Origin::default(), MarkSource::Tool, 1).unwrap());
        let rows_for = |queue: &ReviewQueue| {
            rows(queue, 2, |_| {
                Some(AgentRef {
                    id: id.clone(),
                    label: "Reviewer".into(),
                    live: true,
                })
            })
        };
        assert_eq!(
            held_review_nodes(&queue, &rows_for(&queue), 2),
            HashSet::from([id.clone()])
        );
        queue.set_review_hold(url, true);
        let listed = rows_for(&queue);
        assert_eq!(listed.len(), 1);
        assert!(held_review_nodes(&queue, &listed, 2).is_empty());
        queue.set_review_hold(url, false);
        assert_eq!(
            held_review_nodes(&queue, &rows_for(&queue), 2),
            HashSet::from([id])
        );
        queue.dismiss(url, 2);
        assert!(held_review_nodes(&queue, &listed, 2).is_empty());
    }
}
