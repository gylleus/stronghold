//! The app side of notifications: every source (agents through the control API's `notify`,
//! nodes entering NeedsInput, the whip, the review queue, the Settings window's tests) goes
//! through [`StrongholdApp::raise`], which runs the dispatcher and carries out its delivery:
//! a toast, and a post to the notifier thread for the macOS pop-up and the sound. It also keeps
//! the inbox saved, draws the bell, the notifications panel and the node badges, and routes clicks on notifications,
//! toasts and inbox entries (select the node, open the link, mark read).

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui;
use serde_json::Value;

use super::{StrongholdApp, now_ms};
use crate::control::ControlError;
use crate::model::NodeId;
use crate::notify::agent::{self, AgentNotice};
use crate::notify::history::{Entry, History};
use crate::notify::{
    self, Incoming, NotificationCenter, NotifySettings, Outcome, Post, Severity, Sound, Source,
};
use crate::ui::clan_view::UnreadBadge;
use crate::ui::dock::{Pane, Side};
use crate::ui::notifications::{NoticeAction, NotificationsPanel, PanelAction, Toasts};

/// How long queued notifications wait for the first clan snapshot before they are taken anyway.
const PENDING_WAIT_MS: i64 = 20_000;
/// How often the pending-notifications file is checked once the app runs.
const PENDING_EVERY_MS: i64 = 5_000;

#[derive(Debug, PartialEq, Eq)]
enum EnvoyNoticeRoute {
    Stuck,
    Draft(String),
    Inbox,
}

fn envoy_notice_route(entry: &Entry) -> Option<EnvoyNoticeRoute> {
    if entry.source != Source::Envoy {
        return None;
    }
    if entry.title == "Envoy events stuck" {
        return Some(EnvoyNoticeRoute::Stuck);
    }
    if let Some(id) = entry
        .url
        .as_deref()
        .and_then(|u| u.strip_prefix(crate::envoy::DRAFT_LINK_PREFIX))
        .or_else(|| {
            (entry.title == "Envoy draft ready")
                .then_some(entry.sender.as_deref())
                .flatten()
        })
        .filter(|id| id.starts_with("envoy-draft-"))
    {
        return Some(EnvoyNoticeRoute::Draft(id.into()));
    }
    (entry.target.as_deref() == Some(super::envoy::DRAFTS_TARGET))
        .then_some(EnvoyNoticeRoute::Inbox)
}

// These alerts resolve with the underlying work, not when the user looks at its node.
fn envoy_notice_waits_for_resolution(entry: &Entry) -> bool {
    entry.source == Source::Envoy
        && matches!(
            entry.title.as_str(),
            "Envoy draft ready" | "Envoy events stuck"
        )
}

/// The dispatcher and inbox, the toasts on screen and what the badges were built from.
pub(super) struct AppNotifications {
    center: NotificationCenter,
    /// Where the inbox is saved; `None` in tests.
    path: Option<PathBuf>,
    dirty: bool,
    toasts: Toasts,
    /// The notifications panel's expanded entries.
    panel: NotificationsPanel,
    /// The panel's collapse or side switch, applied once the dock is drawn.
    layout_request: Option<PanelAction>,
    /// The last error posting a notification or playing a sound, for the Settings window.
    last_failure: Option<String>,
    /// History generation and snapshot time the node badges were built from.
    badges_from: Option<(u64, i64)>,
    /// The node selected when last checked: selecting a node marks its notifications read.
    last_selected: Option<NodeId>,
    /// macOS alert sound names, read when the Settings window first needs them.
    system_sounds: Option<Vec<String>>,
    /// Where agents queue notifications while the app is down; `None` in tests.
    pending: Option<PathBuf>,
    /// When the app started and when the pending file was last checked.
    started_ms: i64,
    pending_checked_ms: i64,
    permission_warning: notify::permission::DeniedWarning,
    permission_focused: bool,
    dock_count: usize,
}

impl AppNotifications {
    /// Loads the saved inbox.
    pub(super) fn load() -> Self {
        let path = History::default_path();
        let history = path.as_deref().map(History::load).unwrap_or_default();
        log::info!(
            "notifications: {} in the inbox, {} unread",
            history.entries().len(),
            history.unread()
        );
        Self {
            center: NotificationCenter::new(history),
            path,
            dirty: false,
            toasts: Toasts::default(),
            panel: NotificationsPanel::default(),
            layout_request: None,
            last_failure: None,
            badges_from: None,
            last_selected: None,
            system_sounds: None,
            pending: notify::pending::default_path(),
            started_ms: now_ms(),
            pending_checked_ms: i64::MIN,
            permission_warning: Default::default(),
            permission_focused: false,
            dock_count: 0,
        }
    }

    /// The inbox, oldest first.
    pub(super) fn entries(&self) -> &[Entry] {
        self.center.history.entries()
    }

    pub(super) fn record_envoy_question(
        &mut self,
        path: &std::path::Path,
        report: crate::agent_reports::Report,
        replaces: Option<&str>,
        deadline_ms: Option<i64>,
    ) -> std::io::Result<crate::agent_reports::Report> {
        let (report, superseded) =
            crate::agent_reports::Store::open(path)?.upsert_ask(report, replaces, deadline_ms)?;
        self.retire(&superseded);
        Ok(report)
    }

    /// Marks alerts read and drops their toasts.
    pub(super) fn retire(&mut self, alerts: &[u64]) {
        for &id in alerts {
            self.dirty |= self.center.history.mark_read(id);
            self.toasts.remove(id);
        }
    }

    /// Changes whenever the inbox does.
    /// Holds back Stronghold's own needs-input notification for `target` (see
    /// [`NotificationCenter::hold_cooldown`]).
    pub(super) fn hold_cooldown(&mut self, target: &str, now_ms: i64) {
        self.center.hold_cooldown(target, now_ms);
    }

    pub(super) fn generation(&self) -> u64 {
        self.center.history.generation()
    }

    pub(super) fn last_failure(&self) -> Option<&str> {
        self.last_failure.as_deref()
    }

    pub(super) fn system_sounds(&mut self) -> &[String] {
        self.system_sounds
            .get_or_insert_with(notify::settings::system_sounds)
    }

    fn mark_opened(&mut self, id: u64) {
        if self
            .center
            .history
            .get(id)
            .is_some_and(envoy_notice_waits_for_resolution)
        {
            return;
        }
        self.retire(&[id]);
    }

    fn read_entry_action(&mut self, action: &NoticeAction) {
        match *action {
            NoticeAction::MarkRead(id)
            | NoticeAction::Activate { id, .. }
            | NoticeAction::OpenUrl(id) => self.mark_opened(id),
            NoticeAction::Dismiss(id) => {
                self.retire(&[id]);
            }
            _ => {}
        }
    }

    fn mark_node_read(&mut self, selected: &NodeId, snapshot: &crate::model::ClanSnapshot) {
        let mut read = Vec::new();
        self.center.history.mark_read_where(|e| {
            if envoy_notice_waits_for_resolution(e) {
                return false;
            }
            let about = e
                .target
                .as_deref()
                .and_then(|t| notify::resolve_target(snapshot, t))
                .as_ref()
                == Some(selected);
            if about {
                read.push(e.id);
            }
            about
        });
        for id in &read {
            self.toasts.remove(*id);
        }
        self.dirty |= !read.is_empty();
    }

    fn save(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Some(path) = &self.path
            && let Err(e) = self.center.history.save(path)
        {
            log::warn!("notifications: saving {}: {e}", path.display());
        }
    }
}

impl StrongholdApp {
    fn activate_envoy_notice(&mut self, entry: &Entry) -> bool {
        let Some(route) = envoy_notice_route(entry) else {
            return false;
        };
        match route {
            EnvoyNoticeRoute::Draft(id) => {
                self.open_needs(crate::attention::needs::NeedsTarget::EnvoyDraft(id))
            }
            EnvoyNoticeRoute::Inbox => self.open_envoy_draft(None),
            EnvoyNoticeRoute::Stuck => self
                .reports_panel
                .open_envoy_item(crate::agent_reports::envoy::items::STUCK_KEY),
        }
        true
    }
    /// Runs `n` through the dispatcher under the saved settings and delivers it.
    pub(super) fn raise(&mut self, n: Incoming) -> Outcome {
        let settings = self.whip_window.notifications().clone();
        self.raise_with(n, &settings)
    }

    fn raise_with(&mut self, n: Incoming, settings: &NotifySettings) -> Outcome {
        let outcome = self
            .notifications
            .center
            .dispatch(n.clone(), settings, now_ms());
        log::info!(
            "notification ({} {}) {:?}: {}",
            n.source.name(),
            n.severity.name(),
            outcome,
            n.title
        );
        self.deliver(&n, &outcome, settings);
        outcome
    }

    /// Carries out the dispatcher's `outcome` for `n`: toasts, the macOS pop-up and the sound.
    fn deliver(&mut self, n: &Incoming, outcome: &Outcome, settings: &NotifySettings) {
        let notes = &mut self.notifications;
        match outcome {
            Outcome::Delivered { id, delivery } => {
                notes.dirty = true;
                if delivery.in_app
                    && let Some(entry) = notes.center.history.get(*id)
                {
                    notes.toasts.push(entry);
                }
                if let Some(post) = Post::new(n, *id, delivery, settings) {
                    self.notifier.post(post);
                }
            }
            Outcome::Collapsed { id, .. } | Outcome::Folded { id } => {
                notes.dirty = true;
                // A toast still up shows the new count; nothing pops up again.
                if notes.toasts.ids().contains(id)
                    && let Some(entry) = notes.center.history.get(*id)
                {
                    notes.toasts.push(entry);
                }
            }
            Outcome::RateLimited { .. } | Outcome::Cooldown => {}
        }
    }

    /// Per frame: dispatches what the whip raised, takes delivery failures and clicks, marks
    /// a newly selected node's notifications read, updates the node badges and saves.
    pub(super) fn poll_notifications(&mut self, ctx: &egui::Context) {
        for n in self.notifier.incoming() {
            self.raise(n);
        }
        if let Some(failure) = self.notifier.failures().pop() {
            self.notifications.last_failure = Some(failure);
        }
        if let Some(snapshot) = &self.snapshot {
            self.notifications.dirty |= self
                .notifications
                .center
                .history
                .resolve_report_labels(snapshot);
        }
        self.poll_notification_permission(ctx);
        self.take_pending_notifications();
        self.open_clicked_notifications(ctx);
        self.mark_selected_read();
        self.sync_unread_badges();
        self.notifications.save();
    }

    /// Takes the notifications agents queued while the app was down into the inbox: the stale
    /// ones silently, the fresh ones like any other. It waits for the first snapshot (or
    /// [`PENDING_WAIT_MS`] without one) so they are filed under their agents' nodes, then
    /// checks again every [`PENDING_EVERY_MS`] for one queued while the app was starting.
    fn take_pending_notifications(&mut self) {
        let now = now_ms();
        let notes = &mut self.notifications;
        let Some(path) = notes.pending.clone() else {
            return;
        };
        if self.snapshot.is_none() && now - notes.started_ms < PENDING_WAIT_MS {
            return;
        }
        if now.saturating_sub(notes.pending_checked_ms) < PENDING_EVERY_MS {
            return;
        }
        notes.pending_checked_ms = now;
        let queued = notify::pending::take(&path);
        if queued.is_empty() {
            return;
        }
        log::info!(
            "notifications: {} queued while Stronghold was down",
            queued.len()
        );
        let settings = self.whip_window.notifications().clone();
        for q in queued {
            let fresh = q.is_fresh(now);
            if let Some(dir) = path.parent()
                && let Err(e) = crate::messages::Store::new(dir).notice(&q.notice, q.at_ms)
            {
                log::warn!("saving queued notification: {e}");
            }
            let n = self.queued_incoming(&q.notice);
            let outcome = self.notifications.center.dispatch_queued(
                n.clone(),
                q.at_ms,
                fresh,
                &settings,
                now,
            );
            self.deliver(&n, &outcome, &settings);
        }
    }

    /// The notification a queued `notice` raises, filed under the node it names or its sender.
    fn queued_incoming(&self, notice: &AgentNotice) -> Incoming {
        let node = notice
            .agent
            .as_deref()
            .and_then(|agent| self.control_node(agent).ok())
            .map(|n| (n.id.clone(), n.label.clone()))
            .or_else(|| {
                self.review_agent(&notice.origin)
                    .map(|a| (a.id.clone(), a.label.clone()))
            });
        notice.incoming(
            node.as_ref()
                .map(|(id, label)| (id.as_str(), label.as_str())),
        )
    }

    /// Raises a notification for each node that just entered NeedsInput, unless the whip's
    /// notifications are off.
    pub(super) fn notify_needs_input(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let requests = self.needs_input_detector.update(snapshot);
        if !self.whip_window.whip().notify {
            return;
        }
        for request in requests {
            if self.attention.ordered_entries().iter().any(|entry| {
                entry.report.as_ref().is_some_and(|r| r.needs_input())
                    && request
                        .target
                        .as_deref()
                        .is_some_and(|target| target == entry.node_id || target == entry.handle)
            }) {
                continue;
            }
            self.raise(request);
        }
    }

    /// Acts on each clicked native notification, as clicking its inbox entry would, and brings
    /// the window forward. Clicks wait for the first snapshot (a click can launch the app).
    fn open_clicked_notifications(&mut self, ctx: &egui::Context) {
        if self.snapshot.is_none() {
            return;
        }
        for clicked in self.notifier.clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if let [first, rest @ ..] = &clicked.ids[..] {
                for id in rest {
                    self.notifications.mark_opened(*id);
                }
                // A summary's link is not opened: it is one of several.
                let message = self
                    .notifications
                    .center
                    .history
                    .get(*first)
                    .is_some_and(|entry| {
                        entry.target.as_deref().is_some_and(|target| {
                            self.input.messages.as_ref().is_some_and(|p| {
                                p.model
                                    .notice_with_title(target, &entry.title, &entry.message)
                                    .is_some()
                            })
                        })
                    });
                self.activate_notice(*first, rest.is_empty() && !message);
                continue;
            }
            let select = self
                .snapshot
                .as_ref()
                .and_then(|s| notify::click_target(s, &clicked.targets));
            match select {
                Some(id) => self.select_and_focus(id),
                None if clicked
                    .targets
                    .iter()
                    .any(|t| t.starts_with(crate::mcp_auth::ui::TARGET)) =>
                {
                    self.open_mcp_settings()
                }
                None if self.is_review_alert(&clicked.targets) => self.open_review_queue(),
                None if clicked
                    .targets
                    .iter()
                    .any(|t| t == super::envoy::DRAFTS_TARGET) =>
                {
                    self.envoy_core.open_request = true;
                }
                None if clicked
                    .targets
                    .iter()
                    .any(|t| t.starts_with(super::lorekeeper::TARGET)) =>
                {
                    self.ledger_panel.open_requested = true
                }
                None => {}
            }
        }
    }

    /// Opens an inbox entry. Envoy drafts and stalls stay unread until resolved.
    fn activate_notice(&mut self, id: u64, open_url: bool) {
        let notes = &mut self.notifications;
        notes.read_entry_action(&NoticeAction::Activate { id, open_url });
        let Some(entry) = notes.center.history.get(id).cloned() else {
            return;
        };
        if self.activate_envoy_notice(&entry) {
            return;
        }
        if open_url && let Some(url) = &entry.url {
            let node = self.report_link_node(entry.target.as_deref());
            self.open_agent_link(node.as_ref(), url);
            return;
        }
        if let Some((dwarf, message)) = entry.target.as_deref().and_then(|target| {
            self.input
                .messages
                .as_ref()?
                .model
                .notice_with_title(target, &entry.title, &entry.message)
                .map(|(dwarf, id)| (dwarf.to_owned(), id.to_owned()))
        }) {
            self.open_message(&dwarf, &message);
            return;
        }
        let target = entry.target.as_deref();
        let node = self.report_link_node(target);
        if open_url && let Some(url) = &entry.url {
            self.open_agent_link(node.as_ref(), url);
        }
        match node {
            None if target.is_some_and(|t| t.starts_with(crate::mcp_auth::ui::TARGET)) => {
                self.open_mcp_settings()
            }
            None if target.is_some_and(|t| t.starts_with(super::lorekeeper::TARGET)) => {
                self.ledger_panel.open_requested = true;
            }
            None if target == Some(super::envoy::DRAFTS_TARGET) => {
                self.envoy_core.open_request = true;
            }
            Some(node) => self.open_attention_dwarf(node.as_str()),
            None if target.is_some_and(|t| self.is_review_alert(&[t.to_owned()])) => {
                self.open_review_queue();
            }
            None => {}
        }
    }

    pub(super) fn clear_message_notices(
        &mut self,
        old: &crate::ui::messages::Model,
        model: &crate::ui::messages::Model,
    ) {
        let changed = self.notifications.center.history.mark_read_where(|entry| {
            entry
                .target
                .as_deref()
                .and_then(|target| model.notice_with_title(target, &entry.title, &entry.message))
                .is_some_and(|(_, id)| old.is_open(id) && !model.is_open(id))
        });
        self.notifications.dirty |= changed > 0;
    }

    fn apply_notice_action(&mut self, action: NoticeAction) {
        let notes = &mut self.notifications;
        match action {
            NoticeAction::SelectAgent(id) => {
                if let Some(entry) = self.notifications.center.history.get(id).cloned() {
                    let target = entry
                        .target
                        .as_deref()
                        .and_then(|t| self.report_link_node(Some(t)))
                        .map(|n| n.0)
                        .or(entry.target)
                        .unwrap_or_default();
                    let target = if crate::attention::navigation::destination(
                        self.snapshot.as_ref(),
                        self.graveyard.poll(),
                        &target,
                    ) == crate::attention::navigation::Destination::Missing
                    {
                        entry.agent_label.unwrap_or(target)
                    } else {
                        target
                    };
                    self.open_attention_dwarf(&target);
                }
            }
            NoticeAction::Activate { id, open_url } => self.activate_notice(id, open_url),
            NoticeAction::Dismiss(_) | NoticeAction::MarkRead(_) => {
                notes.read_entry_action(&action);
            }
            NoticeAction::OpenUrl(id) => {
                notes.read_entry_action(&action);
                if let Some(entry) = notes.center.history.get(id).cloned()
                    && let Some(url) = &entry.url
                {
                    if self.activate_envoy_notice(&entry) {
                        return;
                    }
                    let node = self.report_link_node(entry.target.as_deref());
                    self.open_agent_link(node.as_ref(), url);
                }
            }
            NoticeAction::MarkAllRead => {
                notes.dirty |= notes.center.history.mark_all_read() > 0;
                notes.toasts.clear();
            }
            NoticeAction::Remove(id) => {
                notes.dirty |= notes.center.history.remove(id);
                notes.toasts.remove(id);
            }
            NoticeAction::Clear => {
                notes.center.history.clear();
                notes.toasts.clear();
                notes.dirty = true;
            }
            NoticeAction::SetQuiet(on) => {
                self.whip_window.set_quiet(on);
            }
        }
    }

    pub(super) fn resolve_envoy_notifications(&mut self) {
        let notes = &mut self.notifications;
        let ids: Vec<_> = notes
            .entries()
            .iter()
            .filter(|e| !e.read && self.envoy_core.notice_resolved(e))
            .map(|e| e.id)
            .collect();
        notes.retire(&ids);
        notes.save();
    }

    /// Selecting a node reads ordinary notifications; Envoy work resolves separately.
    fn mark_selected_read(&mut self) {
        if self.selected == self.notifications.last_selected {
            return;
        }
        self.notifications.last_selected.clone_from(&self.selected);
        let (Some(selected), Some(snapshot)) = (&self.selected, &self.snapshot) else {
            return;
        };
        self.notifications.mark_node_read(selected, snapshot);
    }

    /// The dock badge shows the needs count, independently of notification read state.
    fn sync_unread_badges(&mut self) {
        let count = self.needs.summary.items.len();
        if count != self.notifications.dock_count {
            self.notifications.dock_count = count;
            #[cfg(target_os = "macos")]
            notify::native::set_dock_count(count);
        }
        // The existing node badges still count unread notification history.
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let key = (self.notifications.generation(), snapshot.built_at_ms);
        if self.notifications.badges_from == Some(key) {
            return;
        }
        self.notifications.badges_from = Some(key);
        let mut badges: HashMap<NodeId, UnreadBadge> = HashMap::new();
        for entry in self.notifications.entries().iter().filter(|e| !e.read) {
            let Some(node) = entry
                .target
                .as_deref()
                .and_then(|t| notify::resolve_target(snapshot, t))
            else {
                continue;
            };
            let badge = badges.entry(node).or_insert(UnreadBadge {
                count: 0,
                severity: entry.severity,
            });
            badge.count += 1;
            badge.severity = badge.severity.max(entry.severity);
        }
        self.clan.set_unread(badges);
    }

    fn poll_notification_permission(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        #[cfg(target_os = "macos")]
        if native_notifications() {
            if focused && !self.notifications.permission_focused {
                notify::native::refresh_authorization(Some(super::repaint_once(ctx)));
            }
            self.notifications
                .permission_warning
                .observe(notify::native::cached_authorization());
        }
        self.notifications.permission_focused = focused;
    }

    pub(super) fn notification_permission_banner(&mut self, ui: &mut egui::Ui) -> Option<f32> {
        use crate::ui::notifications::{PermissionAction, denied_banner};
        if !self.notifications.permission_warning.visible() {
            return None;
        }
        let panel = egui::Panel::top("notification_permission")
            .frame(egui::Frame::NONE)
            .show(ui, denied_banner);
        match panel.inner {
            Some(PermissionAction::Dismiss) => self.notifications.permission_warning.dismiss(),
            Some(PermissionAction::OpenSettings) => {
                // A user click opens the pane; it never changes notification settings itself.
                std::thread::spawn(|| {
                    if let Err(error) = std::process::Command::new("/usr/bin/open")
                        .arg("x-apple.systempreferences:com.apple.preference.notifications")
                        .status()
                    {
                        log::warn!("opening notification settings: {error}");
                    }
                });
            }
            None => {}
        }
        Some(panel.response.rect.bottom())
    }

    /// Opens the notifications panel, or collapses it when it is in front.
    pub(super) fn toggle_notifications(&mut self) {
        if self.panes.is_visible(Pane::Notifications) {
            self.panes.collapse_notifications();
        } else {
            self.panes.open_notifications();
        }
    }

    /// Carries out the panel's collapse or side switch, which wait until the dock is drawn.
    pub(super) fn apply_panel_layout(&mut self) {
        match self.notifications.layout_request.take() {
            Some(PanelAction::Collapse) if self.panes.is_popped(Pane::Notifications) => {
                self.panes.dock_back(Pane::Notifications);
            }
            Some(PanelAction::Collapse) => self.panes.collapse_notifications(),
            Some(PanelAction::SwitchSide) if self.panes.is_popped(Pane::Notifications) => {
                self.panes.notifications.side = self.panes.notifications.side.other();
                self.panes
                    .window_mut(Pane::Notifications)
                    .unwrap()
                    .return_layout = None;
                self.panes.dock_back(Pane::Notifications);
            }
            Some(PanelAction::SwitchSide) => self.panes.switch_notifications_side(),
            Some(PanelAction::Notice(_)) | None => {}
        }
    }

    /// The collapsed notifications panel's strip at its side of the window, if collapsed.
    pub(super) fn notifications_strip(&mut self, ui: &mut egui::Ui) {
        let dock = self.panes.notifications;
        if dock.open {
            return;
        }
        let quiet = self.whip_window.notifications().quiet;
        let panel = match dock.side {
            Side::Left => egui::Panel::left("notifications_strip"),
            Side::Right => egui::Panel::right("notifications_strip"),
        };
        let entries = self.notifications.entries();
        let clicked = panel
            .resizable(false)
            .exact_size(crate::ui::notifications::STRIP_WIDTH)
            .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(0))
            .show(ui, |ui| {
                crate::ui::notifications::collapsed_strip(ui, entries, quiet)
            })
            .inner;
        if clicked {
            self.panes.open_notifications();
        }
    }

    /// The notifications pane: the history, newest first.
    pub(super) fn notifications_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let quiet = self.whip_window.notifications().quiet;
        let popped = ui.ctx().viewport_id() == Pane::Notifications.viewport_id();
        let right = if popped {
            self.panes.notifications.side == Side::Right
        } else {
            ui.max_rect().center().x > ui.ctx().content_rect().center().x
        };
        let action = self.notifications.panel.show(
            ui,
            self.notifications.center.history.entries(),
            quiet,
            right,
            popped,
            now_ms,
        );
        match action {
            Some(PanelAction::Notice(action)) => self.apply_notice_action(action),
            // The dock is out of `self.panes` while it draws.
            layout @ Some(_) => self.notifications.layout_request = layout,
            None => {}
        }
    }

    /// The pop-ups at the top right, below `top`.
    pub(super) fn notification_toasts(&mut self, ctx: &egui::Context, top: f32) {
        if let Some(action) = self.notifications.toasts.show(ctx, top) {
            self.apply_notice_action(action);
        }
    }

    /// The Settings window's "Test" (a sound) and "Send a test notification".
    pub(super) fn notification_tests(
        &mut self,
        sound: Option<(Sound, u8)>,
        notification: Option<(Severity, NotifySettings)>,
    ) {
        if let Some((sound, volume)) = sound {
            let played = sound
                .path()
                .ok_or_else(|| anyhow::anyhow!("no sound chosen"))
                .and_then(|path| notify::play_sound(&path, f32::from(volume.min(100)) / 100.0));
            self.notifications.last_failure = played.err().map(|e| format!("sound: {e:#}"));
        }
        if let Some((severity, settings)) = notification {
            let n = Incoming::new(
                Source::Test,
                severity,
                &format!("Test notification ({})", severity.name()),
                "This is how agents' notifications of this severity reach you.",
            );
            self.raise_with(n, &settings);
        }
    }

    /// The control API's `notify`: an agent's notification to the user. The node is the one the
    /// agent named, else the caller's own terminal.
    pub(super) fn control_notify(&mut self, notice: AgentNotice) -> Result<Value, ControlError> {
        // An unknown `agent` is not worth losing the notification over.
        let named = notice.agent.as_deref().and_then(|agent| {
            self.control_node(agent)
                .map(|n| (n.id.clone(), n.label.clone()))
                .inspect_err(|e| log::info!("notify: {}", e.message))
                .ok()
        });
        let unknown_agent = notice.agent.clone().filter(|_| named.is_none());
        let node = named.or_else(|| {
            self.review_agent(&notice.origin)
                .map(|a| (a.id.clone(), a.label.clone()))
        });
        let node = node
            .as_ref()
            .map(|(id, label)| (id.as_str(), label.as_str()));
        let outcome = self.raise(notice.incoming(node));
        if outcome.id().is_some()
            && let Some(path) = crate::agent_reports::default_path()
            && let Err(e) =
                crate::messages::Store::new(path.parent().unwrap()).notice(&notice, now_ms())
        {
            log::warn!("saving notification: {e}");
        }
        let quiet = self.whip_window.notifications().quiets(notice.severity);
        // An `alerts` call right after this reply sees the new entry.
        self.publish_control_status();
        Ok(agent::reply(
            &outcome,
            &notice,
            node,
            unknown_agent.as_deref(),
            quiet,
        ))
    }

    /// What the Settings window's Notifications section shows.
    pub(super) fn notify_status(&mut self) -> (bool, Option<String>, Vec<String>) {
        (
            native_notifications(),
            self.notifications.last_failure().map(str::to_owned),
            self.notifications.system_sounds().to_vec(),
        )
    }
}

/// Whether notifications go through `UNUserNotificationCenter`.
fn native_notifications() -> bool {
    #[cfg(target_os = "macos")]
    {
        notify::native::is_bundled()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(test)]
mod envoy_item_tests {
    use super::*;

    #[test]
    fn replacing_an_envoy_question_retires_only_its_previous_alert() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::agent_reports::FILE);
        let mut notifications = AppNotifications::load();
        let mut old_alerts = Vec::new();
        for thread in [
            "C123:1791300000.000001",
            "C123:1791300000.000002",
            "C123:1791300000.000001",
        ] {
            let now = old_alerts.len() as i64 + 1;
            let ask = crate::ask::AskRequest::from_params(&serde_json::json!({"question":format!("Question {now}?"), "thread":thread, "origin":{"terminal_handle":"envoy"}})).unwrap();
            let mut report = crate::agent_reports::Report::new(
                &serde_json::json!({"kind":"question", "summary":ask.question}),
                ask.origin.clone(),
                now,
            )
            .unwrap();
            report.envoy = Some(crate::agent_reports::EnvoyItem::ask(
                &ask,
                report.id.clone(),
            ));
            let report = notifications
                .record_envoy_question(&path, report, None, None)
                .unwrap();
            let (notice, _) =
                crate::app::lifecycle::prepare_ask(&mut Default::default(), None, &ask, now);
            let id = notifications
                .center
                .dispatch(notice, &NotifySettings::default(), now)
                .id()
                .unwrap();
            let mut store = crate::agent_reports::Store::open(&path).unwrap();
            store
                .reports
                .iter_mut()
                .find(|r| r.id == report.id)
                .unwrap()
                .envoy
                .as_mut()
                .unwrap()
                .notification_id = Some(id);
            store.save().unwrap();
            old_alerts.push(id);
        }
        assert!(
            notifications
                .center
                .history
                .get(old_alerts[0])
                .unwrap()
                .read
        );
        assert!(
            !notifications
                .center
                .history
                .get(old_alerts[1])
                .unwrap()
                .read
        );
        assert!(
            !notifications
                .center
                .history
                .get(old_alerts[2])
                .unwrap()
                .read
        );
        let store = crate::agent_reports::Store::open(&path).unwrap();
        assert_eq!(store.reports.len(), 2);
        assert!(store.reports.iter().any(|r| r.summary == "Question 3?"));
    }
}

#[cfg(test)]
mod envoy_link_tests {
    use super::*;

    #[test]
    fn entry_actions_keep_envoy_work_unread_until_explicit_dismissal() {
        for title in ["Envoy draft ready", "Envoy events stuck", "Ordinary alert"] {
            for make_action in [
                NoticeAction::MarkRead,
                |id| NoticeAction::Activate {
                    id,
                    open_url: false,
                },
                NoticeAction::OpenUrl,
            ] {
                let mut notes = AppNotifications::load();
                let notice = Incoming::new(Source::Envoy, Severity::Urgent, title, "Preview")
                    .with_target("term:envoy");
                let outcome = notes.center.dispatch(notice, &NotifySettings::default(), 1);
                let Outcome::Delivered { id, .. } = outcome else {
                    panic!("notice delivered")
                };
                notes.toasts.push(notes.center.history.get(id).unwrap());
                notes.read_entry_action(&make_action(id));
                let protected = title != "Ordinary alert";
                assert_eq!(
                    !notes.center.history.get(id).unwrap().read,
                    protected,
                    "{title}"
                );
                assert_eq!(notes.toasts.ids().contains(&id), protected, "{title}");
                notes.read_entry_action(&NoticeAction::Dismiss(id));
                assert!(notes.center.history.get(id).unwrap().read);
                assert!(notes.toasts.ids().is_empty());
            }
        }
    }

    #[test]
    fn opening_a_draft_or_selecting_envoy_keeps_unresolved_alerts_unread() {
        let data = crate::clan::ClanData {
            terminals: vec![crate::orca::Terminal {
                handle: "envoy".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let snapshot = crate::model::ClanSnapshot::build(&data, 1);
        let node = NodeId::terminal("envoy");
        let mut notes = AppNotifications::load();
        for (i, title) in [
            "Envoy draft ready",
            "Envoy draft ready",
            "Envoy events stuck",
            "Ordinary notice",
        ]
        .iter()
        .enumerate()
        {
            let mut notice = Incoming::new(Source::Envoy, Severity::Urgent, title, title)
                .with_target(node.0.clone());
            notice.sender = Some(format!("envoy-draft-{i}"));
            let outcome =
                notes
                    .center
                    .dispatch(notice, &NotifySettings::default(), i as i64 * 60_000);
            let Outcome::Delivered { id, .. } = outcome else {
                panic!("notice delivered: {outcome:?}")
            };
            notes.toasts.push(notes.center.history.get(id).unwrap());
        }
        let ids: Vec<_> = notes.entries().iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(
            envoy_notice_route(notes.center.history.get(ids[0]).unwrap()),
            Some(EnvoyNoticeRoute::Draft("envoy-draft-0".into()))
        );
        let retained_toasts = ids[..3].to_vec();
        notes.mark_opened(ids[0]);
        assert_eq!(notes.toasts.ids(), ids);
        assert!(
            notes.entries()[..3].iter().all(|e| !e.read),
            "opening a draft does not resolve it or its peers"
        );
        // A native summary opens its first entry and marks each remaining entry opened.
        for id in &ids[1..3] {
            notes.mark_opened(*id);
        }
        assert!(
            notes.entries()[..3].iter().all(|e| !e.read),
            "summary clicks do not resolve Envoy work"
        );
        notes.mark_node_read(&node, &snapshot);
        assert_eq!(notes.toasts.ids(), retained_toasts);
        assert!(
            notes.entries()[..3].iter().all(|e| !e.read),
            "selecting the terminal does not resolve drafts or a stall"
        );
        assert!(
            notes.entries()[3].read,
            "ordinary node notices still auto-read"
        );
    }

    #[test]
    fn envoy_draft_routing_survives_node_target_and_legacy_notices() {
        let mut history = NotificationCenter::default();
        let mut notice = Incoming::new(
            Source::Envoy,
            Severity::Info,
            "Envoy draft ready",
            "Preview",
        )
        .with_target("term:envoy");
        notice.sender = Some("envoy-draft-42".into());
        notice.url = Some("envoy:draft:envoy-draft-42".into());
        history.dispatch(notice, &NotifySettings::default(), 1);
        let mut entry = history.history.entries()[0].clone();
        assert_eq!(
            envoy_notice_route(&entry),
            Some(EnvoyNoticeRoute::Draft("envoy-draft-42".into()))
        );
        entry.target = None;
        assert_eq!(
            envoy_notice_route(&entry),
            Some(EnvoyNoticeRoute::Draft("envoy-draft-42".into()))
        );
        entry.url = None;
        entry.target = Some(super::super::envoy::DRAFTS_TARGET.into());
        assert_eq!(
            envoy_notice_route(&entry),
            Some(EnvoyNoticeRoute::Draft("envoy-draft-42".into()))
        );
        entry.sender = None;
        assert_eq!(envoy_notice_route(&entry), Some(EnvoyNoticeRoute::Inbox));
        entry.title = "Envoy events stuck".into();
        assert_eq!(envoy_notice_route(&entry), Some(EnvoyNoticeRoute::Stuck));
        entry.source = Source::Agent;
        assert_eq!(
            envoy_notice_route(&entry),
            None,
            "other agents cannot claim an Envoy route"
        );
    }
}
