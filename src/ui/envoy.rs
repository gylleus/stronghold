//! The user's review surface; draft actions are returned to the app for persistence and delivery.

use std::collections::{BTreeSet, HashMap};

use eframe::egui::{self, PointerButton, Ui};

use crate::envoy::drafts::{Draft, DraftKind, DraftStatus, attribution};
use crate::envoy::inbox::Inbox;

mod timestamps;

use timestamps::{header, request_times, slack_ms};

pub const DRY_RUN_BANNER: &str = "Dry run: approvals are recorded; nothing is sent or written";

#[derive(Debug, PartialEq, Eq)]
pub enum DraftAction {
    TurnOffAutoReply,
    ApproveLedger {
        id: String,
        revision: u64,
    },
    Approve {
        id: String,
        revision: u64,
        text: String,
    },
    Feedback {
        id: String,
        revision: u64,
        text: String,
    },
    Reject {
        id: String,
        revision: u64,
    },
    DismissEvent(String),
    StartDwarf(crate::spawn::kickoff::Kickoff),
    DismissRequest(String),
    DismissDraft(String),
    ClearHandled,
    DeleteEvent(String),
    DeleteRequest(String),
    DeleteDraft(String),
    DeleteItems(PanelItems),
    Pause(String),
    Adopt,
    Keep(String),
    Settle(String),
    Binding {
        id: String,
        proposal_id: u64,
        accept: bool,
    },
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PanelItems {
    pub requests: Vec<String>,
    pub drafts: Vec<String>,
    pub events: Vec<String>,
}

impl PanelItems {
    fn len(&self) -> usize {
        self.requests.len() + self.drafts.len() + self.events.len()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Inbox,
    Outbox,
}

#[derive(Default)]
pub struct DraftsPanel {
    expansion: HashMap<String, ItemExpansion>,
    edits: HashMap<String, String>,
    revisions: HashMap<String, u64>,
    feedback: HashMap<String, String>,
    errors: HashMap<String, String>,
    last_action_at: Option<f64>,
    tab: Option<Tab>,
    dismissed_failures: BTreeSet<String>,
    dismissed_requests: BTreeSet<String>,
    recorded_task: Option<String>,
    requests: Vec<crate::envoy::requests::Request>,
    auto_replies: Vec<crate::envoy::auto_reply::Record>,
    auto_reply_enabled: bool,
    triage: Vec<crate::envoy::triage::Record>,
    triage_filter: crate::envoy::triage::Filter,
    clear_confirmation: Option<(Tab, PanelItems)>,
    highlighted_draft: Option<String>,
    scroll_to_draft: bool,
    missing_draft: bool,
}

impl DraftsPanel {
    pub fn set_auto_replies(
        &mut self,
        records: &[crate::envoy::auto_reply::Record],
        enabled: bool,
    ) {
        self.auto_replies = records.to_vec();
        self.auto_reply_enabled = enabled;
    }
    pub fn set_triage(&mut self, records: &[crate::envoy::triage::Record]) {
        self.triage = records.to_vec();
    }
    fn triage_section(&mut self, ui: &mut Ui, inbox: &Inbox) {
        use crate::envoy::triage::{Filter, Relevance};
        if self.triage.is_empty() {
            return;
        }
        egui::CollapsingHeader::new("Triage")
            .id_salt("envoy_triage")
            .default_open(false)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for filter in Filter::ALL {
                        let count = self.triage.iter().filter(|r| filter.matches(r)).count();
                        ui.selectable_value(
                            &mut self.triage_filter,
                            filter,
                            format!("{} ({count})", filter.label()),
                        );
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("envoy-triage-records")
                    .max_height(300.0)
                    .show(ui, |ui| {
                        let mut shown = 0;
                        for record in self
                            .triage
                            .iter()
                            .rev()
                            .filter(|r| self.triage_filter.matches(r))
                        {
                            shown += 1;
                            let who = inbox
                                .get(&record.event)
                                .map(|e| e.user_name.as_str())
                                .filter(|n| !n.is_empty())
                                .unwrap_or(if record.kind == "request" {
                                    "dwarf request"
                                } else {
                                    &record.user
                                });
                            ui.strong(format!(
                                "{who} · {} · {}",
                                record.conversation,
                                local_time(record.at_ms).unwrap_or_default()
                            ));
                            let relevance = match record.relevance {
                                Relevance::Addressed => "addressed",
                                Relevance::OwnedArea => "owned area",
                                Relevance::None => "not addressed",
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(format!("{relevance} · {}", record.verdict));
                                ui.weak(&record.reason);
                            });
                            slack_link(ui, record.permalink.as_deref());
                            ui.separator();
                        }
                        if shown == 0 {
                            ui.weak("None match this filter.");
                        }
                    });
            });
    }
    fn auto_replies_section(&self, ui: &mut Ui) -> Option<DraftAction> {
        let mut action = None;
        if self.auto_replies.is_empty() && !self.auto_reply_enabled {
            return None;
        }
        egui::CollapsingHeader::new("Automatic sends")
            .id_salt("auto-replies")
            .default_open(true)
            .show(ui, |ui| {
                if self.auto_reply_enabled
                    && ui
                        .button("Turn off auto-send")
                        .on_hover_text("Turns off the ruling, automatic factual answers, dwarves' automatic asks and fact-finders; running fact-finders stop.")
                        .clicked()
                {
                    action = Some(DraftAction::TurnOffAutoReply);
                }
                if !self.auto_reply_enabled {
                    ui.weak("The ruling and automatic factual answers are off.");
                }
                egui::ScrollArea::vertical()
                    .id_salt("auto-reply-records")
                    .max_height(340.0)
                    .show(ui, |ui| {
                        let mut records: Vec<_> = self.auto_replies.iter().collect();
                        records.sort_by_key(|r| std::cmp::Reverse(r.updated_ms));
                        if records.is_empty() {
                            ui.weak("No automatic sends yet.");
                        }
                        for record in records {
                            ui.group(|ui| {
                                ui.strong(format!(
                                    "To {} · {}",
                                    record.asker_name, record.conversation
                                ));
                                use crate::envoy::auto_reply::Status;
                                let status = match record.status {
                                    Status::Sent => "Sent",
                                    Status::DryRun => "Would have sent · dry run",
                                    Status::Reserved => {
                                        "Scheduled or awaiting delivery confirmation"
                                    }
                                    Status::Failed => {
                                        "Failed · delivery unconfirmed · will not retry"
                                    }
                                    Status::Cancelled => "Cancelled · not sent automatically",
                                    Status::Refused => {
                                        "Refused · secret-shaped value · no text retained"
                                    }
                                };
                                ui.label(format!("{status} · {}", record.rule.label()));
                                if let Some(requester) = &record.requester {
                                    ui.label(format!("Asked by {requester}"));
                                }
                                instruction(ui, record.karl_asked.as_deref());
                                if !record.question.is_empty() {
                                    ui.label(format!("Asked: {}", record.question));
                                }
                                ui.label(&record.text);
                                if let Some(reason) = &record.reason {
                                    ui.weak(reason);
                                }
                                for source in &record.sources {
                                    ui.monospace(format!(
                                        "{:?}: {}",
                                        source.kind, source.reference
                                    ));
                                }
                                if !record.thread_link.is_empty() {
                                    ui.hyperlink_to("Open Slack thread", &record.thread_link);
                                }
                                if let Some(time) = local_time(record.updated_ms) {
                                    ui.weak(time);
                                }
                            });
                        }
                    });
            });
        action
    }

    fn items(&self, drafts: &[Draft], inbox: &Inbox) -> PanelItems {
        let inbox_tab = self.tab == Some(Tab::Inbox);
        PanelItems {
            requests: self
                .requests
                .iter()
                .filter(|r| request_inbox(r, &self.dismissed_requests) == inbox_tab)
                .map(|r| r.id.clone())
                .collect(),
            drafts: drafts
                .iter()
                .filter(|d| {
                    if inbox_tab {
                        self.highlighted_draft.as_deref() == Some(&d.id)
                            || d.status == DraftStatus::Pending
                            || (d.status == DraftStatus::Failed
                                && !self.dismissed_failures.contains(&d.id))
                            || (d.status == DraftStatus::DryRunSent
                                && self.recorded_task.as_deref() == Some(&d.id))
                    } else {
                        d.status != DraftStatus::Pending
                    }
                })
                .map(|d| d.id.clone())
                .collect(),
            events: if inbox_tab {
                inbox.open_events().map(|e| e.id()).collect()
            } else {
                Vec::new()
            },
        }
    }

    fn clear_items(&self, drafts: &[Draft], inbox: &Inbox) -> PanelItems {
        let mut items = self.items(drafts, inbox);
        items.drafts.retain(|id| {
            !drafts.iter().any(|d| {
                d.id == *id
                    && d.kind == DraftKind::LedgerProposal
                    && d.status == DraftStatus::Approved
            })
        });
        items
    }

    pub fn confirm_clear(&mut self, drafts: &[Draft], inbox: &Inbox) {
        if self.tab.is_none() {
            self.open(drafts);
        }
        self.clear_confirmation = Some((self.tab.unwrap(), self.clear_items(drafts, inbox)));
    }

    pub fn set_dismissed_requests(&mut self, requests: BTreeSet<String>) {
        self.dismissed_requests = requests;
    }

    pub fn set_cleanup(&mut self, drafts: &BTreeSet<String>) {
        self.dismissed_failures.clone_from(drafts);
        if self
            .recorded_task
            .as_ref()
            .is_some_and(|id| drafts.contains(id))
        {
            self.recorded_task = None;
        }
    }

    pub fn set_requests(&mut self, requests: &[crate::envoy::requests::Request]) {
        self.requests = requests.to_vec();
    }

    #[cfg(test)]
    pub(crate) fn set_edit(&mut self, id: &str, text: &str) {
        self.edits.insert(id.into(), text.into());
    }

    #[cfg(test)]
    pub(crate) fn set_feedback(&mut self, id: &str, text: &str) {
        self.feedback.insert(id.into(), text.into());
    }

    pub fn open(&mut self, drafts: &[Draft]) {
        self.highlighted_draft = None;
        self.missing_draft = false;
        self.tab = Some(
            if self
                .requests
                .iter()
                .any(|r| request_inbox(r, &self.dismissed_requests))
                || drafts.iter().any(|d| {
                    d.status == DraftStatus::Pending
                        || (d.status == DraftStatus::Failed
                            && !self.dismissed_failures.contains(&d.id))
                })
            {
                Tab::Inbox
            } else {
                Tab::Outbox
            },
        );
    }

    pub fn open_draft(&mut self, id: &str) {
        self.tab = Some(Tab::Inbox);
        self.expansion.insert(
            format!("draft:{id}"),
            ItemExpansion {
                open: true,
                attention: true,
            },
        );
        self.highlighted_draft = Some(id.into());
        self.scroll_to_draft = true;
        self.missing_draft = false;
    }

    pub fn result(&mut self, id: &str, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.errors.remove(id);
                self.edits.remove(id);
                self.feedback.remove(id);
            }
            Err(error) => {
                if self.recorded_task.as_deref() == Some(id) {
                    self.recorded_task = None;
                }
                self.errors.insert(id.into(), error);
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        drafts: &[Draft],
        inbox: &Inbox,
        dry_run: bool,
        error: Option<&str>,
    ) -> Option<DraftAction> {
        if self
            .highlighted_draft
            .as_ref()
            .is_some_and(|id| !drafts.iter().any(|d| d.id == *id))
        {
            self.highlighted_draft = None;
            self.scroll_to_draft = false;
            self.missing_draft = true;
        }
        self.edits.retain(|id, _| {
            drafts
                .iter()
                .any(|d| d.id == *id && d.status == DraftStatus::Pending)
        });
        self.errors.retain(|id, _| {
            drafts.iter().any(|d| d.id == *id)
                || self.requests.iter().any(|r| r.id == *id)
                || inbox.get(id).is_some()
                || id == "cleanup"
                || id == "adopt"
        });
        let mut action = None;
        let now = ui.input(|i| i.time);
        let ready = self.cooldown_ready(ui);
        if self.tab.is_none() {
            self.open(drafts);
        }
        ui.heading("Envoy");
        if let Some(next) = self.auto_replies_section(ui) {
            action = Some(next);
        }
        self.triage_section(ui, inbox);
        if self.missing_draft {
            ui.label("This draft is no longer available.");
        }
        if let Some(error) = self.errors.get("adopt") {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if deliberate_click(&ui.button("Pick up open threads").on_hover_text(
            "Add existing Slack thread subscriptions that the Envoy is not tracking",
        )) {
            action = Some(DraftAction::Adopt);
        }
        if dry_run {
            ui.label(DRY_RUN_BANNER);
        } else {
            ui.label("Send posts replies to Slack. Give to the King hands over tasks. Approve Ledger entry saves knowledge.");
        }
        if let Some(error) = error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.horizontal(|ui| {
            let inbox = ui.selectable_value(&mut self.tab, Some(Tab::Inbox), "Inbox");
            let outbox = ui.selectable_value(&mut self.tab, Some(Tab::Outbox), "Outbox");
            if inbox.clicked() || outbox.clicked() {
                self.missing_draft = false;
                self.highlighted_draft = None;
                self.scroll_to_draft = false;
            }
        });
        let mut expand_all = None;
        if self.tab == Some(Tab::Inbox) {
            ui.horizontal(|ui| {
                if ui.button("Expand all").clicked() {
                    expand_all = Some(true);
                }
                if ui.button("Collapse all").clicked() {
                    expand_all = Some(false);
                }
            });
            if ui.button("Hide handled items").on_hover_text(
                "Hide handled items without stopping reply watches. Pending drafts stay; requests return when something changes."
            ).clicked() {
                action = Some(DraftAction::ClearHandled);
            }
            if let Some(error) = self.errors.get("cleanup") {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
        let items = self.items(drafts, inbox);
        if let Some(open) = expand_all {
            for (kind, ids) in [
                ("request", &items.requests),
                ("draft", &items.drafts),
                ("event", &items.events),
            ] {
                for id in ids {
                    self.expansion
                        .entry(format!("{kind}:{id}"))
                        .or_default()
                        .open = open;
                }
            }
        }
        if self
            .clear_confirmation
            .as_ref()
            .is_some_and(|(tab, _)| Some(*tab) != self.tab)
        {
            self.clear_confirmation = None;
        }
        ui.horizontal(|ui| {
            if let Some((_, confirmed)) = &self.clear_confirmation {
                ui.label(format!("Delete {} items?", confirmed.len()));
                if deliberate_click(
                    &ui.add_enabled(ready, egui::Button::new("Yes, clear"))
                        .on_hover_text(
                            "Permanently delete these items and cancel their unsent drafts",
                        ),
                ) {
                    action = Some(DraftAction::DeleteItems(confirmed.clone()));
                    self.clear_confirmation = None;
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Keep these items")
                    .clicked()
                {
                    self.clear_confirmation = None;
                }
            } else if deliberate_click(
                &ui.add_enabled(
                    self.clear_items(drafts, inbox).len() > 0,
                    egui::Button::new(if self.tab == Some(Tab::Inbox) {
                        "Clear inbox"
                    } else {
                        "Clear history"
                    }),
                )
                .on_hover_text("Delete every item on this tab after confirmation"),
            ) {
                self.confirm_clear(drafts, inbox);
                self.last_action_at = Some(now);
            }
        });
        if self.tab == Some(Tab::Outbox)
            && let Some(error) = self.errors.get("cleanup")
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("envoy", self.tab == Some(Tab::Inbox)))
            .show(ui, |ui| {
                if self.tab == Some(Tab::Inbox) {
                    let mut cards = 0;
                    let mut visible_drafts: Vec<_> = drafts
                        .iter()
                        .filter(|d| items.drafts.contains(&d.id))
                        .collect();
                    visible_drafts.sort_by_key(|d| {
                        !matches!(d.status, DraftStatus::Pending | DraftStatus::Failed)
                    });
                    for draft in visible_drafts {
                        cards += 1;
                        let highlighted = self.highlighted_draft.as_deref() == Some(&draft.id);
                        ui.push_id(&draft.id, |ui| {
                            let mut frame = egui::Frame::group(ui.style());
                            if highlighted {
                                frame = frame
                                    .stroke(egui::Stroke::new(
                                        2.0,
                                        ui.visuals().selection.stroke.color,
                                    ))
                                    .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.25));
                            }
                            let card = frame.show(ui, |ui| {
                                if !item_header(
                                    ui,
                                    &mut self.expansion,
                                    format!("draft:{}", draft.id),
                                    &draft_summary(draft, inbox),
                                    (Some(draft.created_ms), Some(draft.updated_ms)),
                                    matches!(
                                        draft.status,
                                        DraftStatus::Pending | DraftStatus::Failed
                                    ),
                                    expand_all,
                                ) {
                                    return;
                                }
                                if highlighted {
                                    ui.strong("Selected draft");
                                }
                                if draft.status == DraftStatus::Pending {
                                    if let Some(next) =
                                        self.pending_card(ui, draft, inbox, dry_run, ready)
                                    {
                                        action = Some(next);
                                    }
                                } else {
                                    decided_card(ui, draft, inbox, false);
                                    if let Some(error) = self.errors.get(&draft.id) {
                                        ui.colored_label(ui.visuals().error_fg_color, error);
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .button("Hide")
                                            .on_hover_text("Hide this item from the inbox")
                                            .clicked()
                                        {
                                            action =
                                                Some(DraftAction::DismissDraft(draft.id.clone()));
                                        }
                                        ui.add_space(12.0);
                                        if delete_button(ui, ready, "Permanently delete this draft")
                                        {
                                            action =
                                                Some(DraftAction::DeleteDraft(draft.id.clone()));
                                        }
                                    });
                                }
                            });
                            if highlighted && self.scroll_to_draft {
                                card.response.scroll_to_me(Some(egui::Align::Center));
                                self.scroll_to_draft = false;
                            }
                        });
                        ui.add_space(8.0);
                    }
                    if cards == 0 {
                        ui.weak("No decisions waiting for you.");
                    }
                    if let Some(next) =
                        self.request_cards(ui, drafts, &items, dry_run, ready, expand_all)
                    {
                        action = Some(next);
                    }
                    if let Some(next) = recent_messages(
                        ui,
                        inbox,
                        &self.errors,
                        ready,
                        &mut self.expansion,
                        expand_all,
                    ) {
                        action = Some(next);
                    }
                } else {
                    if let Some(next) =
                        self.request_cards(ui, drafts, &items, dry_run, ready, expand_all)
                    {
                        action = Some(next);
                    }
                    let mut history: Vec<_> = drafts
                        .iter()
                        .rev()
                        .filter(|d| items.drafts.contains(&d.id))
                        .collect();
                    history.sort_by_key(|d| std::cmp::Reverse(d.updated_ms));
                    egui::CollapsingHeader::new(format!("Decisions ({})", history.len()))
                        .id_salt("envoy_outbox_decisions")
                        .default_open(true)
                        .show(ui, |ui| {
                            if history.is_empty() {
                                ui.weak("No decisions yet.");
                            }
                            for draft in history {
                                ui.push_id(&draft.id, |ui| {
                                    decided_card(ui, draft, inbox, true);
                                    if let Some(error) = self.errors.get(&draft.id) {
                                        ui.colored_label(ui.visuals().error_fg_color, error);
                                    }
                                    if delete_button(
                                        ui,
                                        ready
                                            && !(draft.kind == DraftKind::LedgerProposal
                                                && draft.status == DraftStatus::Approved),
                                        "Permanently delete this decision from history",
                                    ) {
                                        action = Some(DraftAction::DeleteDraft(draft.id.clone()));
                                    }
                                    ui.separator();
                                });
                            }
                        });
                }
            });
        if action.is_some() {
            self.last_action_at = Some(now);
        }
        action
    }

    pub(crate) fn note_interaction(&mut self, ctx: &egui::Context) {
        self.last_action_at = Some(ctx.input(|i| i.time));
    }

    pub(crate) fn cooldown_ready(&self, ui: &Ui) -> bool {
        let ready = self
            .last_action_at
            .is_none_or(|at| ui.input(|i| i.time) - at >= 0.6);
        if !ready {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        ready
    }

    pub fn attention_card(
        &mut self,
        ui: &mut Ui,
        draft: &Draft,
        inbox: &Inbox,
        dry_run: bool,
    ) -> Option<DraftAction> {
        if dry_run {
            ui.strong(DRY_RUN_BANNER);
        }
        let now = ui.input(|i| i.time);
        let ready = self.cooldown_ready(ui);
        let action = ui
            .push_id(("attention-draft", &draft.id), |ui| {
                self.pending_card(ui, draft, inbox, dry_run, ready)
            })
            .inner;
        if action.is_some() {
            self.last_action_at = Some(now);
        }
        action
    }

    fn request_cards(
        &mut self,
        ui: &mut Ui,
        drafts: &[Draft],
        items: &PanelItems,
        dry_run: bool,
        ready: bool,
        expand_all: Option<bool>,
    ) -> Option<DraftAction> {
        let mut action = None;
        let inbox_tab = self.tab == Some(Tab::Inbox);
        let mut requests: Vec<_> = self
            .requests
            .iter()
            .filter(|r| items.requests.contains(&r.id))
            .collect();
        requests.sort_by_key(|r| !(request_needs_attention(r) || self.errors.contains_key(&r.id)));
        let mut quiet_heading = false;
        for request in requests {
            let needs_attention =
                request_needs_attention(request) || self.errors.contains_key(&request.id);
            if inbox_tab && !needs_attention && !quiet_heading {
                ui.strong("In progress · nothing to do");
                ui.weak("Sent requests stay here so the Envoy can route replies to their dwarf.");
                quiet_heading = true;
            }
            ui.push_id(&request.id, |ui| {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    if inbox_tab
                        && !item_header(
                            ui,
                            &mut self.expansion,
                            format!("request:{}", request.id),
                            &request_summary(request),
                            request_times(request, drafts),
                            needs_attention,
                            expand_all,
                        )
                    {
                        return;
                    }
                    ui.label(request_state(request));
                    let title = format!(
                        "{} · {} · {}",
                        request.id,
                        request_status_label(request.status),
                        request.to
                    );
                    if inbox_tab {
                        ui.strong(title);
                    } else {
                        let (created, updated) = request_times(request, drafts);
                        header(ui, title, created, updated);
                    }
                    ui.label(format!(
                        "Asked by {}",
                        request
                            .bound_requester()
                            .map_or("unknown", |r| r.label.as_str())
                    ));
                    if let Some(error) = self.errors.get(&request.id) {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    if request.close_requested {
                        ui.weak(if dry_run {
                            "Dry run: marked done; Slack subscription kept"
                        } else {
                            "Stopping reply watch…"
                        });
                    }
                    for turn in &request.turns {
                        instruction(ui, turn.karl_asked.as_deref());
                        if let Some(draft) = drafts
                            .iter()
                            .find(|d| Some(&d.id) == turn.draft_id.as_ref())
                        {
                            approval(ui, draft);
                        }
                        ui.label(format!("Why: {}", turn.why));
                        ui.label(&turn.ask);
                        if let Some(error) = &turn.error {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                    }
                    for reply in &request.deliveries {
                        if reply.inbox {
                            ui.strong("Reply for a finished or unknown dwarf");
                        }
                        ui.label(&reply.text);
                        if reply.dry_run {
                            ui.weak("Dry run: reply recorded without terminal delivery");
                        }
                    }
                    if inbox_tab {
                        if let Some(proposal) = &request.binding_proposal {
                            let thread = &proposal.preview.thread;
                            ui.strong(format!(
                                "Route replies from {} / {} to {}?",
                                thread.conversation, thread.ts, proposal.requester.label
                            ));
                            ui.label(&proposal.preview.first_line);
                            ui.weak(format!("Terminal: {}", proposal.requester.handle()));
                            slack_link(ui, Some(&proposal.preview.slack_link));
                            ui.label(format!("Envoy reason: {}", proposal.reason));
                        }
                        if request.bound_requester().is_none() && !request.orphan_kept {
                            ui.strong("No dwarf owns this thread");
                        }
                    }
                    if let Some(next) = request_actions(ui, request, inbox_tab, ready) {
                        action = Some(next);
                    }
                });
            });
            ui.add_space(8.0);
        }
        action
    }

    fn pending_card(
        &mut self,
        ui: &mut Ui,
        draft: &Draft,
        inbox: &Inbox,
        dry_run: bool,
        ready: bool,
    ) -> Option<DraftAction> {
        destination(ui, draft, inbox);
        ui.label(format!("Why: {}", draft.rationale));
        if let Some(reason) = draft
            .auto_reply
            .as_ref()
            .and_then(|r| r.hold.as_deref())
            .or(draft.hold.as_deref())
        {
            ui.label(format!("Held from auto-send: {reason}"));
        }
        if draft.auto_reply.as_ref().is_some_and(|r| r.verifying) {
            ui.label("Checking automatic reply eligibility…");
        }
        if let Some(link) = &draft.request {
            ui.strong(format!("Asked by {}", link.requester));
            instruction(ui, link.karl_asked.as_deref());
            ui.label(format!("Why: {}", link.why));
        }
        if let Some(at) = draft.auto_at_ms {
            let remaining = (at - crate::control::server::now_ms()).max(0);
            ui.label(format!(
                "Sending automatically in {}s",
                (remaining + 999) / 1000
            ));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        if self
            .revisions
            .insert(draft.id.clone(), draft.revision)
            .is_some_and(|r| r != draft.revision)
        {
            self.edits.remove(&draft.id);
        }
        let text = self
            .edits
            .entry(draft.id.clone())
            .or_insert_with(|| draft.text.clone());
        let edit = |ui: &mut Ui, text: &mut String| {
            ui.add_enabled(
                draft.feedback.is_none() && !draft.request.as_ref().is_some_and(|r| r.agent),
                egui::TextEdit::multiline(text)
                    .desired_width(f32::INFINITY)
                    .desired_rows(4),
            )
            .changed()
        };
        let edited = if let Some(proposal) = &draft.ledger {
            ledger_details(ui, proposal);
            ui.label(crate::envoy::ledger::provenance(draft, None));
            false
        } else if let Some(link) = &draft.request {
            ui.columns(2, |columns| {
                columns[0].strong("Original ask");
                columns[0].label(&link.original_ask);
                columns[1].strong("Draft");
                edit(&mut columns[1], text)
            })
        } else {
            edit(ui, text)
        };
        if !matches!(
            draft.kind,
            DraftKind::TaskProposal | DraftKind::LedgerProposal
        ) && !text.trim_end().ends_with(&attribution())
        {
            ui.label(
                draft
                    .automatic_attribution()
                    .map_or_else(attribution, |a| a.footer()),
            );
        }
        if draft.kind == DraftKind::TaskProposal {
            ui.label(if dry_run {
                "Dry run: this records the task without sending it to the King."
            } else {
                "The King will start the dwarf for this task."
            });
        }
        if let Some(error) = &draft.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(error) = self.errors.get(&draft.id) {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let mut action = if edited
            && (draft.auto_at_ms.is_some()
                || draft.auto_reply.as_ref().is_some_and(|r| r.verifying))
        {
            Some(DraftAction::Pause(draft.id.clone()))
        } else {
            None
        };
        ui.horizontal_wrapped(|ui| {
            let approve = match draft.kind {
                DraftKind::TaskProposal => "Give to the King",
                DraftKind::LedgerProposal => "Approve Ledger entry",
                _ => "Send",
            };
            // Keyboard activation must never authorize an outbound message.
            let response = ui
                .add_enabled(
                    ready && draft.feedback.is_none() && !draft.ledger_edit_applied,
                    egui::Button::new(approve),
                )
                .on_hover_text(if draft.kind == DraftKind::TaskProposal {
                    "Ask the King to start a dwarf for this task"
                } else if draft.kind == DraftKind::LedgerProposal {
                    "Write the displayed entry to the Ledger (record only in dry run)"
                } else {
                    "Send this message to the displayed Slack destination"
                });
            if deliberate_click(&response) {
                if draft.kind == DraftKind::TaskProposal && dry_run {
                    self.recorded_task = Some(draft.id.clone());
                }
                action = Some(if draft.kind == DraftKind::LedgerProposal {
                    DraftAction::ApproveLedger {
                        id: draft.id.clone(),
                        revision: draft.revision,
                    }
                } else {
                    DraftAction::Approve {
                        id: draft.id.clone(),
                        revision: draft.revision,
                        text: text.clone(),
                    }
                });
            }
            let response = ui
                .add_enabled(
                    ready,
                    egui::Button::new(if draft.kind == DraftKind::LedgerProposal {
                        "Reject"
                    } else if draft.kind == DraftKind::TaskProposal {
                        "Don't"
                    } else {
                        "Don't send"
                    }),
                )
                .on_hover_text(if draft.kind == DraftKind::LedgerProposal {
                    "Reject this proposal without writing to the Ledger"
                } else if draft.kind == DraftKind::TaskProposal {
                    "Keep this task from being sent to the King"
                } else {
                    "Do not send this message; cancel any scheduled send"
                });
            if deliberate_click(&response) {
                action = Some(DraftAction::Reject {
                    id: draft.id.clone(),
                    revision: draft.revision,
                });
            }
            ui.add_space(12.0);
            if delete_button(
                ui,
                ready,
                if draft.kind == DraftKind::TaskProposal {
                    "Permanently delete this task proposal"
                } else {
                    "Permanently delete this draft and cancel any scheduled send"
                },
            ) {
                action = Some(DraftAction::DeleteDraft(draft.id.clone()));
            }
        });
        if let Some(question) = &draft.question {
            ui.strong("The Envoy asks");
            ui.label(question);
        }
        if let Some(feedback) = &draft.feedback {
            ui.strong("Waiting for the Envoy to revise");
            ui.label(format!("Your instruction: {feedback}"));
            ui.small("Saved; delivered when the Envoy is running and ready.");
        } else {
            let feedback = self.feedback.entry(draft.id.clone()).or_default();
            let response = ui.add(
                egui::TextEdit::multiline(feedback)
                    .id_salt(("feedback", &draft.id))
                    .hint_text("Give an instruction or answer the Envoy’s question…")
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            );
            if response.changed()
                && (draft.auto_at_ms.is_some()
                    || draft.auto_reply.as_ref().is_some_and(|r| r.verifying))
            {
                action = Some(DraftAction::Pause(draft.id.clone()));
            }
            if ui
                .add_enabled(
                    ready && !feedback.trim().is_empty(),
                    egui::Button::new("Send feedback"),
                )
                .clicked()
            {
                action = Some(DraftAction::Feedback {
                    id: draft.id.clone(),
                    revision: draft.revision,
                    text: feedback.clone(),
                });
            }
        }
        revision_history(ui, draft);
        action
    }
}

#[derive(Default)]
struct ItemExpansion {
    open: bool,
    attention: bool,
}

fn item_header(
    ui: &mut Ui,
    expansion: &mut HashMap<String, ItemExpansion>,
    key: String,
    summary: &str,
    times: (Option<i64>, Option<i64>),
    default_open: bool,
    expand_all: Option<bool>,
) -> bool {
    let state = expansion.entry(key.clone()).or_insert(ItemExpansion {
        open: default_open,
        attention: default_open,
    });
    if default_open && !state.attention {
        state.open = true;
    }
    state.attention = default_open;
    if let Some(open) = expand_all {
        state.open = open;
    }
    let (time, tooltip) = timestamps::display_text(times.0, times.1);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(60));
    ui.push_id(key, |ui| {
        ui.horizontal(|ui| {
            let font = egui::TextStyle::Small.resolve(ui.style());
            let color = ui.visuals().weak_text_color();
            let time_width = ui
                .fonts_mut(|fonts| fonts.layout_no_wrap(time.clone(), font, color).size().x)
                .min(ui.available_width() * 0.55);
            let title_width =
                (ui.available_width() - time_width - ui.spacing().item_spacing.x).max(0.0);
            let label = format!("{} {summary}", if state.open { "▾" } else { "▸" });
            if ui
                .add_sized(
                    [title_width, 0.0],
                    egui::Button::new(egui::RichText::new(label).strong())
                        .wrap_mode(egui::TextWrapMode::Truncate),
                )
                .on_hover_text(format!(
                    "{summary}\n{tooltip}\nClick to {}",
                    if state.open { "collapse" } else { "expand" }
                ))
                .clicked()
            {
                state.open = !state.open;
            }
            ui.add_sized(
                [time_width, 0.0],
                egui::Label::new(egui::RichText::new(time).small().weak()).wrap(),
            )
            .on_hover_text(tooltip);
        });
    });
    state.open
}

fn request_needs_attention(request: &crate::envoy::requests::Request) -> bool {
    use crate::envoy::requests::Status;
    !request.settled
        && !request.close_requested
        && (request.binding_proposal.is_some()
            || (request.bound_requester().is_none() && !request.orphan_kept)
            || request.deliveries.iter().any(|d| d.inbox)
            || matches!(request.status, Status::Drafted | Status::Failed)
            || request
                .turns
                .iter()
                .any(|t| matches!(t.status, Status::Drafted | Status::Failed)))
}

fn request_state(request: &crate::envoy::requests::Request) -> String {
    use crate::envoy::requests::Status;
    if request.close_requested && !request.settled {
        return "Stop requested · see reply watch status below".into();
    }
    if request.settled {
        return "Done · no longer routing replies · nothing to do".into();
    }
    if request.binding_proposal.is_some() {
        return "Needs you · approve or decline reply routing".into();
    }
    if request.deliveries.iter().any(|d| d.inbox) {
        return "Needs you · review a reply with no active dwarf".into();
    }
    if request.status == Status::Failed || request.turns.iter().any(|t| t.status == Status::Failed)
    {
        return "Send failed · review the error below".into();
    }
    if request.status == Status::Drafted
        || request.turns.iter().any(|t| t.status == Status::Drafted)
    {
        return "Draft ready · review the draft above".into();
    }
    if request.bound_requester().is_none() && !request.orphan_kept {
        return "Needs you · choose Keep watching or Stop watching".into();
    }
    match request.status {
        Status::Queued => "Queued · waiting for the Envoy · nothing to do".into(),
        Status::Approved => "Sending · nothing to do".into(),
        Status::Sent | Status::Answered | Status::Declined => {
            let status = match request.status {
                Status::Sent if request.turns.last().is_some_and(|t| t.dry_run) => {
                    "Recorded in dry run; not sent"
                }
                Status::Sent if request.adopted_ms.is_some() && request.turns.is_empty() => {
                    "Thread adopted"
                }
                Status::Sent => "Sent",
                Status::Answered => "Reply received",
                _ => "Not sent",
            };
            if request.thread.is_some() {
                let destination = request.bound_requester().map_or_else(
                    || "keep here".to_owned(),
                    |r| format!("route to {}", r.label),
                );
                format!("{status} · watching for replies to {destination} · nothing to do")
            } else {
                format!("{status} · no reply watch · nothing to do")
            }
        }
        Status::Drafted | Status::Failed => unreachable!(),
    }
}

fn request_summary(request: &crate::envoy::requests::Request) -> String {
    let who = request
        .bound_requester()
        .map_or("No dwarf", |r| r.label.as_str());
    let channel = request
        .thread
        .as_ref()
        .map_or(request.to.as_str(), |t| t.conversation.as_str());
    format!(
        "{who} · {} / {channel} · {}",
        request.to,
        request_state(request)
    )
}

fn draft_summary(draft: &Draft, inbox: &Inbox) -> String {
    let event = draft
        .in_reply_to
        .as_ref()
        .and_then(|r| inbox.get(&format!("{}:{}", r.conversation, r.ts)));
    let who = draft
        .request
        .as_ref()
        .map(|r| r.requester.as_str())
        .or(event.map(|e| e.user_name.as_str()))
        .unwrap_or("Envoy");
    let destination = draft
        .conversation
        .as_deref()
        .or(draft.in_reply_to.as_ref().map(|r| r.conversation.as_str()))
        .unwrap_or(match draft.kind {
            DraftKind::TaskProposal => "Task for the King",
            DraftKind::LedgerProposal => "Ledger",
            _ => "Slack",
        });
    format!("{who} · {destination} · {}", status_label(draft.status))
}

fn request_actions(
    ui: &mut Ui,
    request: &crate::envoy::requests::Request,
    inbox_tab: bool,
    ready: bool,
) -> Option<DraftAction> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        if inbox_tab {
            if let Some(proposal) = &request.binding_proposal {
                ui.push_id(proposal.id, |ui| {
                    for (label, accept) in [("Yes, route here", true), ("No", false)] {
                        let hint = if accept {
                            "Send future replies to this dwarf"
                        } else {
                            "Keep replies here without routing them to this dwarf"
                        };
                        if deliberate_click(&ui.button(label).on_hover_text(hint)) {
                            action = Some(DraftAction::Binding {
                                id: request.id.clone(),
                                proposal_id: proposal.id,
                                accept,
                            });
                        }
                    }
                });
            }
            if request.bound_requester().is_none()
                && !request.orphan_kept
                && ui
                    .button("Keep watching")
                    .on_hover_text("Keep this thread in the Envoy inbox without assigning a dwarf")
                    .clicked()
            {
                action = Some(DraftAction::Keep(request.id.clone()));
            }
            if ui
                .button("Hide until update")
                .on_hover_text(
                    "Hide this request; keep routing replies. It returns when something changes.",
                )
                .clicked()
            {
                action = Some(DraftAction::DismissRequest(request.id.clone()));
            }
            if ui
                .button("Stop watching")
                .on_hover_text("Stop watching this thread for replies")
                .clicked()
            {
                action = Some(DraftAction::Settle(request.id.clone()));
            }
            ui.add_space(12.0);
        }
        if delete_button(
            ui,
            ready,
            "Permanently delete this request and its drafts, and stop its reply watch",
        ) {
            action = Some(DraftAction::DeleteRequest(request.id.clone()));
        }
    });
    action
}

fn ledger_details(ui: &mut Ui, proposal: &crate::envoy::ledger::Proposal) {
    if proposal.action == crate::envoy::ledger::LedgerAction::Write {
        ui.strong(&proposal.title);
        ui.label(format!(
            "Folder: {} · Type: {}",
            proposal.directory, proposal.note_type
        ));
        ui.label(proposal.text());
    } else {
        ui.label(format!(
            "Folder: {} · Title: {}",
            proposal.directory, proposal.title
        ));
        ui.strong(format!(
            "Edit existing entry: {}",
            proposal.identifier.as_deref().unwrap_or_default()
        ));
        let operation = match proposal.operation {
            Some(crate::envoy::ledger::EditOperation::Append) => "Append",
            Some(crate::envoy::ledger::EditOperation::Prepend) => "Prepend",
            Some(crate::envoy::ledger::EditOperation::FindReplace) => {
                "Find and replace (one match)"
            }
            Some(crate::envoy::ledger::EditOperation::ReplaceSection) => {
                "Replace section (including subsections)"
            }
            None => "Edit",
        };
        ui.strong(operation);
        if let Some(find) = &proposal.find_text {
            ui.label(format!("Find:\n{find}"));
        }
        if let Some(section) = &proposal.section {
            ui.label(format!("Section: {section}"));
        }
        ui.label(format!("New content:\n{}", proposal.text()));
    }
}

fn revision_history(ui: &mut Ui, draft: &Draft) {
    if !draft.history.is_empty() {
        ui.collapsing(
            format!("Previous versions ({})", draft.history.len()),
            |ui| {
                for (i, previous) in draft.history.iter().enumerate().rev() {
                    ui.strong(format!("Version {}", i + 1));
                    if let Some(proposal) = &previous.ledger {
                        ledger_details(ui, proposal);
                        slack_link(ui, previous.slack_link.as_deref());
                    } else {
                        ui.label(&previous.text);
                    }
                    ui.label(format!("Why: {}", previous.rationale));
                    if let Some(question) = &previous.question {
                        ui.label(format!("The Envoy asked: {question}"));
                    }
                    if let Some(feedback) = &previous.feedback {
                        ui.label(format!("Your instruction: {feedback}"));
                    }
                    ui.separator();
                }
            },
        );
    }
}

fn decided_card(ui: &mut Ui, draft: &Draft, inbox: &Inbox, show_time: bool) {
    let title = format!("{} · {}", status_label(draft.status), draft.id);
    if show_time {
        header(ui, title, Some(draft.created_ms), Some(draft.updated_ms));
    } else {
        ui.strong(title);
    }
    if let Some(link) = &draft.request {
        ui.strong(format!("Asked by {}", link.requester));
        instruction(ui, link.karl_asked.as_deref());
    }
    approval(ui, draft);
    destination(ui, draft, inbox);
    if let Some(proposal) = &draft.ledger {
        ledger_details(ui, proposal);
        ui.label(format!("Why: {}", draft.rationale));
        ui.label(crate::envoy::ledger::provenance(draft, draft.approved_at));
        if draft.status == DraftStatus::DryRunSent {
            ui.label("Ledger entry recorded in dry run; nothing was written.");
        }
    } else {
        ui.label(&draft.text);
    }
    revision_history(ui, draft);
    if let Some(feedback) = &draft.feedback {
        ui.label(format!("Your instruction: {feedback}"));
    }
    if draft.kind == DraftKind::TaskProposal && draft.status == DraftStatus::DryRunSent {
        ui.label("Task recorded in dry run; not sent to the King.");
    }
    if let Some(error) = &draft.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
}

fn instruction(ui: &mut Ui, quote: Option<&str>) {
    if let Some(quote) = quote {
        ui.label(format!("says {} asked: {quote:?}", crate::user::name()));
    }
}

fn approval(ui: &mut Ui, draft: &Draft) {
    if let Some((at, by)) = draft.approved_at.zip(draft.approved_by.as_deref()) {
        let time = jiff::Timestamp::from_millisecond(at)
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%Y-%m-%d %H:%M:%S %:z")
                    .to_string()
            })
            .unwrap_or_else(|_| at.to_string());
        ui.weak(format!("Approved by {by} in Stronghold at {time}"));
    }
}

fn request_inbox(request: &crate::envoy::requests::Request, dismissed: &BTreeSet<String>) -> bool {
    use crate::envoy::requests::Status;
    !request.settled
        && !dismissed.contains(&request.id)
        && (request.binding_proposal.is_some()
            || request.status != Status::Declined
            || request.turns.iter().any(|t| {
                matches!(
                    t.status,
                    Status::Queued | Status::Drafted | Status::Approved | Status::Failed
                )
            }))
}

fn recent_messages(
    ui: &mut Ui,
    inbox: &Inbox,
    errors: &HashMap<String, String>,
    ready: bool,
    expansion: &mut HashMap<String, ItemExpansion>,
    expand_all: Option<bool>,
) -> Option<DraftAction> {
    let mut action = None;
    egui::CollapsingHeader::new("Recent messages")
        .id_salt("envoy_recent_messages")
        .open(expand_all)
        .default_open(false)
        .show(ui, |ui| {
            if inbox.open_events().next().is_none() {
                ui.weak("No incoming messages yet.");
            }
            for event in inbox.open_events().rev() {
                let summary = format!("{} · {} · Received", event.user_name, event.conversation);
                if !item_header(
                    ui,
                    expansion,
                    format!("event:{}", event.id()),
                    &summary,
                    (slack_ms(&event.ts), None),
                    false,
                    expand_all,
                ) {
                    continue;
                }
                let first_line: String = event
                    .text
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(200)
                    .collect();
                ui.label(first_line);
                slack_link(ui, event.permalink.as_deref());
                if let Some(error) = errors.get(&event.id()) {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.push_id(event.id(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Start dwarf").clicked() {
                            action = Some(DraftAction::StartDwarf(
                                crate::spawn::kickoff::Kickoff::envoy(event),
                            ));
                        }
                        if ui
                            .button("Hide")
                            .on_hover_text("Hide this item from the inbox")
                            .clicked()
                        {
                            action = Some(DraftAction::DismissEvent(event.id()));
                        }
                        ui.add_space(12.0);
                        if delete_button(
                            ui,
                            ready,
                            "Permanently delete this message from the Envoy inbox",
                        ) {
                            action = Some(DraftAction::DeleteEvent(event.id()));
                        }
                    })
                });
                ui.separator();
            }
        });
    action
}

fn delete_button(ui: &mut Ui, ready: bool, hint: &str) -> bool {
    deliberate_click(
        &ui.add_enabled(ready, egui::Button::new("Delete"))
            .on_hover_text(hint),
    )
}

fn request_status_label(status: crate::envoy::requests::Status) -> &'static str {
    use crate::envoy::requests::Status;
    match status {
        Status::Queued => "Waiting for the Envoy",
        Status::Drafted => "Draft ready for you",
        Status::Approved => "Sending",
        Status::Sent => "Sent",
        Status::Answered => "Answered",
        Status::Declined => "Declined by the Envoy",
        Status::Failed => "Failed to send",
    }
}

fn deliberate_click(response: &egui::Response) -> bool {
    response.clicked_by(PointerButton::Primary)
        && !response.double_clicked_by(PointerButton::Primary)
        && !response.triple_clicked_by(PointerButton::Primary)
}

fn destination(ui: &mut Ui, draft: &Draft, inbox: &Inbox) {
    if draft.kind == DraftKind::LedgerProposal {
        ui.strong("Ledger proposal");
        slack_link(ui, draft.slack_link.as_deref());
        return;
    }
    if let Some(conversation) = &draft.conversation {
        ui.strong(format!("To {conversation}"));
        ui.label(
            draft
                .thread_ts
                .as_ref()
                .map_or_else(|| "New message".into(), |ts| format!("Thread {ts}")),
        );
        slack_link(ui, draft.slack_link.as_deref());
        return;
    }

    if let Some(target) = &draft.in_reply_to {
        ui.strong(format!("Slack · {}", target.conversation));
        ui.label(
            draft
                .thread_ts
                .as_ref()
                .map_or_else(|| "Channel message".into(), |ts| format!("Thread {ts}")),
        );
        if let Some(event) = inbox.get(&format!("{}:{}", target.conversation, target.ts)) {
            ui.label(format!(
                "{} ({}): {}",
                event.user_name, event.user, event.text
            ));
            slack_link(
                ui,
                event.permalink.as_deref().or(draft.slack_link.as_deref()),
            );
        } else {
            ui.weak("Original message is no longer in the inbox.");
            ui.label(format!("In reply to {}", target.ts));
            slack_link(ui, draft.slack_link.as_deref());
        }
    } else {
        ui.strong("Task for the King");
        if let Some(repo) = &draft.repo {
            ui.label(format!("Repository: {repo}"));
        }
        slack_link(ui, draft.slack_link.as_deref());
    }
}

fn local_time(ms: i64) -> Option<String> {
    let time = jiff::Timestamp::from_millisecond(ms).ok()?;
    Some(
        time.to_zoned(jiff::tz::TimeZone::system())
            .strftime("%b %d %H:%M")
            .to_string(),
    )
}

fn slack_link(ui: &mut Ui, link: Option<&str>) {
    if let Some(link) = link.filter(|s| crate::notify::agent::is_web_url(s)) {
        ui.hyperlink_to("Open Slack message", link)
            .on_hover_text("Open this thread in Slack");
    }
}

fn status_label(status: DraftStatus) -> &'static str {
    match status {
        DraftStatus::Pending => "Ready for you",
        DraftStatus::Approved => "Sending",
        DraftStatus::Sent => "Sent",
        DraftStatus::Failed => "Failed to send",
        DraftStatus::Rejected => "Not sent",
        DraftStatus::DryRunSent => "Recorded only; not sent",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envoy::drafts::ReplyTo;
    use crate::ui::test_util::{click_label, text_center};

    #[test]
    fn ledger_card_displays_full_entry_and_revision_bound_approval() {
        let args = serde_json::json!({"action":"edit","title":"Release ownership","directory":"stronghold","note_type":"finding",
            "identifier":"stronghold/release-ownership.md","operation":"find_replace","find_text":"Casey owns reviews.",
            "content":"Avery owns reviews.\nContact Avery in the release channel.","rationale":"Confirmed by Avery.",
            "slack_link":"https://example.slack.com/archives/C123/p1790000000000001"});
        let (proposal, why, link) = crate::envoy::ledger::Proposal::parse(&args).unwrap();
        let mut draft = Draft::ledger(proposal, why, link, 0);
        draft.id = "ledger-fixture".into();
        draft.revision = 4;
        let mut h = Harness::new(vec![draft]);
        assert!(h.visible("Ledger proposal"));
        assert!(h.visible("Folder: stronghold · Title: Release ownership"));
        assert!(h.visible("Edit existing entry: stronghold/release-ownership.md"));
        assert!(!h.visible("Folder: stronghold · Type: finding"));
        assert!(h.visible("Find:\nCasey owns reviews."));
        assert!(
            h.visible("New content:\nAvery owns reviews.\nContact Avery in the release channel.")
        );
        assert!(h.visible("Why: Confirmed by Avery."));
        assert!(h.visible("Open Slack message"));
        assert!(!h.visible("Send"));
        assert_eq!(
            h.click("Approve Ledger entry"),
            Some(DraftAction::ApproveLedger {
                id: "ledger-fixture".into(),
                revision: 4
            })
        );
        h.drafts[0].feedback = Some("Check the owner".into());
        assert!(h.click("Approve Ledger entry").is_none());
        h.drafts[0].feedback = None;
        h.drafts[0].ledger_edit_applied = true;
        assert!(h.click("Approve Ledger entry").is_none());
        h.drafts[0].ledger_edit_applied = false;
        h.drafts[0].error = Some("Outcome unknown; check the Ledger".into());
        assert!(h.visible("Outcome unknown; check the Ledger"));
        assert_eq!(
            h.click("Reject"),
            Some(DraftAction::Reject {
                id: "ledger-fixture".into(),
                revision: h.drafts[0].revision
            })
        );
        h.drafts[0].status = DraftStatus::Approved;
        h.click("Outbox");
        assert!(h.visible("Sending · ledger-fixture"));
        assert!(h.panel.clear_items(&h.drafts, &h.inbox).drafts.is_empty());
        assert!(h.click("Delete").is_none());
    }

    fn watching_request(id: &str) -> crate::envoy::requests::Request {
        use crate::envoy::requests::{Request, Requester, Status, Thread};
        Request {
            id: id.into(),
            to: "Release review".into(),
            requester: Some(
                Requester::from_origin(crate::review::mark::Origin {
                    terminal_handle: Some("Build dwarf".into()),
                    ..Default::default()
                })
                .unwrap(),
            ),
            binding_approved: true,
            binding_sequence: 0,
            binding_proposal: None,
            turns: vec![],
            thread: Some(Thread {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            }),
            status: Status::Sent,
            settled: false,
            adopted_ms: None,
            reply_after_us: Some(1_000_001),
            orphan_kept: false,
            close_requested: false,
            deliveries: vec![],
        }
    }

    #[test]
    fn quiet_requests_start_collapsed_below_drafts_and_remember_individual_choices() {
        let mut h = Harness::new(vec![reply()]);
        let requests: Vec<_> = (0..10)
            .map(|i| watching_request(&format!("request-{i}")))
            .collect();
        h.panel.set_requests(&requests);
        assert!(h.visible("Send"));
        assert!(!h.visible("Stop watching"));
        let output = h.frame(vec![]).0;
        assert!(
            text_center(&output, "Send").unwrap().y
                < text_center(&output, "In progress · nothing to do")
                    .unwrap()
                    .y
        );
        assert_eq!(h.panel.expansion.values().filter(|s| !s.open).count(), 10);
        let header = format!("▸ {}", request_summary(&requests[0]));
        assert!(h.click(&header).is_none());
        assert!(h.visible("Stop watching"));
        h.click("Outbox");
        h.click("Inbox");
        h.panel.open(&h.drafts);
        assert!(h.visible("Stop watching"));
        assert_eq!(h.panel.expansion.values().filter(|s| !s.open).count(), 9);
        assert_eq!(
            h.click("Hide until update"),
            Some(DraftAction::DismissRequest("request-0".into()))
        );
        assert_eq!(
            h.click("Stop watching"),
            Some(DraftAction::Settle("request-0".into()))
        );
    }

    #[test]
    fn bulk_collapse_covers_drafts_requests_events_and_keeps_edits() {
        let mut h = Harness::new(vec![reply()]);
        h.panel.set_requests(&[watching_request("request-1")]);
        let event: crate::envoy::channel::InboundEvent =
            serde_json::from_value(serde_json::json!({
                "channel_kind":"slack", "conversation":"C123", "ts":"10.000001",
                "user":"U1", "user_name":"Avery", "text":"Incoming fixture", "kind":"agent_comms"
            }))
            .unwrap();
        h.inbox.insert(event);
        h.panel.set_edit("envoy-draft-1", "Edited reply");
        h.click("Expand all");
        assert!(h.visible("Incoming fixture"));
        assert!(h.visible("Stop watching"));
        h.click("Collapse all");
        assert!(!h.visible("Send"));
        assert!(!h.visible("Stop watching"));
        h.click("Recent messages");
        assert!(!h.visible("Incoming fixture"));
        assert!(h.panel.expansion.values().all(|s| !s.open));
        h.click("Expand all");
        assert_eq!(
            h.click("Send"),
            Some(DraftAction::Approve {
                id: "envoy-draft-1".into(),
                revision: 0,
                text: "Edited reply".into()
            })
        );
        h.click("Collapse all");
        h.panel.open_draft("envoy-draft-1");
        assert!(h.visible("Selected draft"));
        assert!(h.visible("Send"));
    }

    #[test]
    fn new_attention_opens_a_previously_quiet_request() {
        let mut h = Harness::new(vec![]);
        let mut request = watching_request("request-1");
        h.panel.set_requests(&[request.clone()]);
        assert!(!h.visible("Stop watching"));
        request.requester = None;
        h.panel.set_requests(&[request]);
        assert!(h.visible("No dwarf owns this thread"));
        assert!(h.visible("Keep watching"));
    }

    #[test]
    fn request_explanations_distinguish_watching_settled_and_unowned_threads() {
        let mut request = watching_request("request-1");
        assert_eq!(
            request_state(&request),
            "Sent · watching for replies to route to Build dwarf · nothing to do"
        );
        assert!(!request_needs_attention(&request));
        request.settled = true;
        assert_eq!(
            request_state(&request),
            "Done · no longer routing replies · nothing to do"
        );
        request.settled = false;
        request.requester = None;
        assert!(request_needs_attention(&request));
        assert!(request_state(&request).contains("Needs you"));
        request.orphan_kept = true;
        assert!(!request_needs_attention(&request));
        assert!(request_state(&request).contains("keep here"));
        request.status = crate::envoy::requests::Status::Failed;
        assert!(request_needs_attention(&request));
        assert_eq!(
            request_state(&request),
            "Send failed · review the error below"
        );
    }

    #[test]
    fn draft_headers_show_creation_activity_and_absolute_hover_time() {
        let now = crate::control::server::now_ms();
        let mut draft = reply();
        draft.created_ms = now - 7_200_000;
        draft.updated_ms = now - 300_000;
        let mut h = Harness::new(vec![draft]);
        let label = "2 h ago · updated 5 min ago";
        assert!(h.visible(label));
        let position = text_center(&h.frame(vec![]).0, label).unwrap();
        h.frame(vec![egui::Event::PointerMoved(position)]);
        for _ in 0..5 {
            h.frame(vec![]);
        }
        let absolute = |ms| {
            jiff::Timestamp::from_millisecond(ms)
                .unwrap()
                .to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        };
        assert!(h.visible(&format!(
            "Created: {}\nLast activity: {}",
            absolute(h.drafts[0].created_ms),
            absolute(h.drafts[0].updated_ms)
        )));
        h.click("Collapse all");
        assert!(h.visible(label));
        h.drafts[0].status = DraftStatus::Failed;
        assert!(h.visible(label));
        h.click("Outbox");
        assert!(h.visible(label));
    }

    #[test]
    fn request_header_uses_thread_creation_and_latest_reply_not_adoption_time() {
        use crate::envoy::requests::{Requests, Thread};
        let now = crate::control::server::now_ms();
        let created = now - 7_200_000;
        let dir = tempfile::tempdir().unwrap();
        let mut requests = Requests::load(dir.path().join("requests.json")).unwrap();
        requests
            .adopt(
                Thread {
                    conversation: "C123".into(),
                    ts: format!("{}.{:06}", created / 1000, created % 1000 * 1000),
                },
                "Review".into(),
                now - 600_000,
            )
            .unwrap();
        let mut event: crate::envoy::channel::InboundEvent =
            serde_json::from_value(serde_json::json!({
                "channel_kind":"slack", "conversation":"C123", "ts":"1.000001",
                "user":"U123", "user_name":"Avery", "text":"Queued event", "kind":"agent_comms"
            }))
            .unwrap();
        event.ts = format!("{}.000000", (now - 300_000) / 1000);
        event.thread_ts = Some(requests.all()[0].thread.as_ref().unwrap().ts.clone());
        let id = requests.all()[0].id.clone();
        requests.reply(&id, &event).unwrap();
        assert_eq!(
            request_times(&requests.all()[0], &[]),
            (Some(created), slack_ms(&event.ts))
        );
        let mut h = Harness::new(vec![]);
        h.panel.set_requests(requests.all());
        assert!(h.visible("2 h ago · updated 5 min ago"));
    }

    #[test]
    fn incoming_message_header_shows_message_time_not_ingestion_time() {
        let now = crate::control::server::now_ms();
        let mut event: crate::envoy::channel::InboundEvent =
            serde_json::from_value(serde_json::json!({
                "channel_kind":"slack", "conversation":"C123", "ts":"1.000001",
                "user":"U123", "user_name":"Avery", "text":"Queued event", "kind":"agent_comms"
            }))
            .unwrap();
        event.ts = format!("{}.000000", (now - 300_000) / 1000);
        let mut h = Harness::new(vec![]);
        h.inbox.insert(event);
        h.click("Inbox");
        h.click("Recent messages");
        assert!(h.visible("5 min ago"));
    }

    #[test]
    fn request_activity_tracks_followups_and_only_its_own_drafts() {
        use crate::envoy::{
            drafts::RequestLink,
            requests::{Status, Turn},
        };
        let mut request = watching_request("request-1");
        let turn = Turn {
            id: 1,
            ask: "Review".into(),
            karl_asked: None,
            why: "Release".into(),
            urgency: "normal".into(),
            expect_reply: true,
            created_ms: 10_000,
            status: Status::Sent,
            draft_id: None,
            forwarded: true,
            dry_run: false,
            error: None,
        };
        let mut followup = turn.clone();
        followup.id = 2;
        followup.created_ms = 20_000;
        request.turns = vec![followup, turn];
        assert_eq!(request_times(&request, &[]), (Some(10_000), Some(20_000)));
        let mut draft = reply();
        draft.updated_ms = 30_000;
        draft.request = Some(RequestLink {
            id: request.id.clone(),
            turn_id: 2,
            original_ask: "Review".into(),
            requester: "Build dwarf".into(),
            why: "Release".into(),
            agent: true,
            karl_asked: None,
        });
        assert_eq!(
            request_times(&request, &[draft.clone()]),
            (Some(10_000), Some(30_000))
        );
        draft.request.as_mut().unwrap().id = "unrelated-request".into();
        assert_eq!(
            request_times(&request, &[draft]),
            (Some(10_000), Some(20_000))
        );
    }

    #[test]
    fn status_labels_explain_every_request_and_draft_state() {
        use crate::envoy::requests::Status;
        for (status, label) in [
            (Status::Queued, "Waiting for the Envoy"),
            (Status::Drafted, "Draft ready for you"),
            (Status::Approved, "Sending"),
            (Status::Sent, "Sent"),
            (Status::Answered, "Answered"),
            (Status::Declined, "Declined by the Envoy"),
            (Status::Failed, "Failed to send"),
        ] {
            assert_eq!(request_status_label(status), label);
        }
        for (status, label) in [
            (DraftStatus::Pending, "Ready for you"),
            (DraftStatus::Approved, "Sending"),
            (DraftStatus::Sent, "Sent"),
            (DraftStatus::Failed, "Failed to send"),
            (DraftStatus::Rejected, "Not sent"),
            (DraftStatus::DryRunSent, "Recorded only; not sent"),
        ] {
            assert_eq!(status_label(status), label);
        }
    }

    #[test]
    fn every_draft_state_can_be_deleted() {
        for status in [
            DraftStatus::Pending,
            DraftStatus::Approved,
            DraftStatus::Sent,
            DraftStatus::Failed,
            DraftStatus::Rejected,
            DraftStatus::DryRunSent,
        ] {
            let mut draft = reply();
            draft.status = status;
            let id = draft.id.clone();
            let mut h = Harness::new(vec![draft]);
            assert_eq!(h.click("Delete"), Some(DraftAction::DeleteDraft(id)));
        }
    }

    #[test]
    fn every_request_state_can_be_deleted() {
        use crate::envoy::requests::{Requests, Status, Thread};
        let dir = tempfile::tempdir().unwrap();
        let mut requests = Requests::load(dir.path().join("requests.json")).unwrap();
        requests
            .adopt(
                Thread {
                    conversation: "C123".into(),
                    ts: "1.000001".into(),
                },
                "Fixture".into(),
                0,
            )
            .unwrap();
        for status in [
            Status::Queued,
            Status::Drafted,
            Status::Approved,
            Status::Sent,
            Status::Answered,
            Status::Declined,
            Status::Failed,
        ] {
            let mut request = requests.all()[0].clone();
            request.status = status;
            let id = request.id.clone();
            let mut h = Harness::new(vec![]);
            h.panel.set_requests(&[request]);
            assert_eq!(h.click("Delete"), Some(DraftAction::DeleteRequest(id)));
        }
    }

    #[test]
    fn clear_confirmation_uses_visible_items_and_keeps_later_arrivals() {
        let mut h = Harness::new(vec![reply()]);
        let mut hidden = reply();
        hidden.id = "hidden".into();
        hidden.status = DraftStatus::Failed;
        h.drafts.push(hidden);
        h.panel.set_cleanup(&BTreeSet::from(["hidden".into()]));
        let event: crate::envoy::channel::InboundEvent = serde_json::from_value(serde_json::json!({"channel_kind":"slack","conversation":"C1","ts":"10.000001","user":"U1","user_name":"Avery","text":"Review?","kind":"agent_comms"})).unwrap();
        h.inbox.insert(event.clone());
        assert!(h.click("Clear inbox").is_none());
        assert!(h.visible("Delete 2 items?"));
        assert!(h.click("Cancel").is_none());
        assert!(!h.visible("Yes, clear"));
        h.click("Clear inbox");
        let mut later = reply();
        later.id = "later".into();
        h.drafts.push(later);
        h.frame(vec![]);
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems {
                requests: vec![],
                drafts: vec!["envoy-draft-1".into()],
                events: vec![event.id()]
            }))
        );
        h.click("Outbox");
        h.click("Clear history");
        h.frame(vec![]);
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems {
                requests: vec![],
                drafts: vec!["hidden".into()],
                events: vec![]
            }))
        );
    }

    fn reply() -> Draft {
        let mut draft = Draft::reply(
            ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            None,
            "Visible reply".into(),
            "Requested update".into(),
            0,
        );
        draft.id = "envoy-draft-1".into();
        draft
    }

    #[test]
    fn pointer_click_approves_visible_edit_and_rejects() {
        let drafts = [reply()];
        let mut panel = DraftsPanel::default();
        panel.set_edit(&drafts[0].id, "Edited final text");
        let action = click_label("Send", |ui| {
            panel.show(ui, &drafts, &Inbox::default(), true, None)
        });
        assert_eq!(
            action,
            Some(DraftAction::Approve {
                id: drafts[0].id.clone(),
                revision: drafts[0].revision,
                text: "Edited final text".into()
            })
        );
        panel.last_action_at = None;
        assert_eq!(
            click_label("Don't send", |ui| panel.show(
                ui,
                &drafts,
                &Inbox::default(),
                true,
                None
            )),
            Some(DraftAction::Reject {
                id: drafts[0].id.clone(),
                revision: drafts[0].revision
            })
        );
    }

    #[test]
    fn double_click_cannot_approve_the_card_that_moves_under_the_pointer() {
        let ctx = egui::Context::default();
        let mut drafts = vec![reply(), reply()];
        drafts[1].id = "envoy-draft-2".into();
        let mut panel = DraftsPanel::default();
        let mut frame = |time, events: Vec<egui::Event>| {
            let mut action = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| action = panel.show(ui, &drafts, &Inbox::default(), true, None),
            );
            if let Some(DraftAction::Approve { id, .. }) = &action {
                drafts.iter_mut().find(|d| d.id == *id).unwrap().status = DraftStatus::DryRunSent;
            }
            output.textures_delta.clear();
            (output, action)
        };
        frame(0.0, vec![]);
        let at = text_center(&frame(0.01, vec![]).0, "Send").unwrap();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(0.05, vec![egui::Event::PointerMoved(at), button(true)]);
        assert!(frame(0.06, vec![button(false)]).1.is_some());
        frame(0.1, vec![]);
        frame(0.15, vec![button(true)]);
        assert!(frame(0.16, vec![button(false)]).1.is_none());
        frame(0.9, vec![]);
        frame(0.95, vec![button(true)]);
        assert!(
            matches!(frame(0.96, vec![button(false)]).1, Some(DraftAction::Approve { id, .. }) if id == "envoy-draft-2")
        );
    }

    #[test]
    fn proposals_have_explicit_accept_task_action() {
        let drafts = [Draft::proposal(
            "Do the task".into(),
            Some("repo".into()),
            "Requested".into(),
            "https://example.slack.com/message".into(),
            0,
        )];
        click_label("The King will start the dwarf for this task.", |ui| {
            DraftsPanel::default().show(ui, &drafts, &Inbox::default(), false, None)
        });
        let action = click_label("Give to the King", |ui| {
            DraftsPanel::default().show(ui, &drafts, &Inbox::default(), true, None)
        });
        assert!(matches!(action, Some(DraftAction::Approve { text, .. }) if text == "Do the task"));
    }

    #[test]
    fn keyboard_activation_never_approves_and_banner_tracks_effective_mode() {
        let ctx = egui::Context::default();
        let drafts = [reply()];
        let mut panel = DraftsPanel::default();
        for dry_run in [true, false] {
            for step in 0..12 {
                let keys = [egui::Key::Tab, egui::Key::Enter, egui::Key::Space];
                let key = keys[step % keys.len()];
                let mut action = None;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(900.0, 900.0),
                        )),
                        events: vec![
                            egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                            egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed: false,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| action = panel.show(ui, &drafts, &Inbox::default(), dry_run, None),
                );
                assert!(action.is_none());
                assert_eq!(text_center(&output, DRY_RUN_BANNER).is_some(), dry_run);
                output.textures_delta.clear();
            }
        }
    }

    #[test]
    fn errors_stay_inline_after_delivery_failure() {
        let mut draft = reply();
        let mut panel = DraftsPanel::default();
        panel.result(&draft.id, Err("Blocked: token detected".into()));
        click_label("Blocked: token detected", |ui| {
            panel.show(ui, &[draft.clone()], &Inbox::default(), true, None)
        });
        draft.status = DraftStatus::Failed;
        draft.error = Some("delivery failed".into());
        click_label("delivery failed", |ui| {
            panel.show(ui, &[draft.clone()], &Inbox::default(), true, None)
        });
        assert_eq!(
            status_label(DraftStatus::DryRunSent),
            "Recorded only; not sent"
        );
    }

    struct Harness {
        ctx: egui::Context,
        panel: DraftsPanel,
        drafts: Vec<Draft>,
        inbox: Inbox,
        time: f64,
    }

    impl Harness {
        fn new(drafts: Vec<Draft>) -> Self {
            Self {
                ctx: egui::Context::default(),
                panel: DraftsPanel::default(),
                drafts,
                inbox: Inbox::default(),
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<DraftAction>) {
            self.time += 0.2;
            let mut action = None;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 1000.0),
                    )),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| action = self.panel.show(ui, &self.drafts, &self.inbox, true, None),
            );
            output.textures_delta.clear();
            (output, action)
        }

        fn click(&mut self, label: &str) -> Option<DraftAction> {
            self.frame(vec![]);
            let at = text_center(&self.frame(vec![]).0, label)
                .unwrap_or_else(|| panic!("missing {label}"));
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(at), button(true)]);
            self.frame(vec![button(false)]).1
        }

        fn visible(&mut self, label: &str) -> bool {
            text_center(&self.frame(vec![]).0, label).is_some()
        }
    }

    #[test]
    fn triage_section_lists_newest_first_and_switches_filters() {
        use crate::envoy::triage::{AppAddressee, Record, Relevance};
        let record = |at_ms, user: &str, verdict: &str, reason: &str| Record {
            at_ms,
            event: format!("C123:{at_ms}.000001"),
            conversation: "C123".into(),
            thread_ts: None,
            kind: "mention".into(),
            user: user.into(),
            permalink: Some("https://example.slack.com/archives/C123/p1".into()),
            app_addressee: AppAddressee {
                value: "karl".into(),
                why: "mentions Karl".into(),
            },
            relevance: Relevance::Addressed,
            verdict: verdict.into(),
            reason: reason.into(),
        };
        let mut h = Harness::new(vec![]);
        h.panel.set_triage(&[
            record(1, "U1", "find_facts", "asks what an alert means"),
            record(
                2,
                "U2",
                "find_facts_refused",
                "event addresses someone else",
            ),
        ]);
        assert!(
            !h.visible("asks what an alert means"),
            "collapsed by default"
        );
        h.click("Triage");
        let output = h.frame(vec![]).0;
        let y = |label| text_center(&output, label).unwrap().y;
        assert!(y("event addresses someone else") < y("asks what an alert means"));
        assert!(h.visible("Open Slack message"));
        h.click("Refused (1)");
        assert!(!h.visible("asks what an alert means"));
        assert!(h.visible("event addresses someone else"));
        h.click("Untriaged (0)");
        assert!(h.visible("None match this filter."));
    }

    #[test]
    fn typing_while_auto_reply_verifies_cancels_authority() {
        for target in [
            "Visible reply",
            "Give an instruction or answer the Envoy’s question…",
        ] {
            let mut draft = reply();
            draft.auto_reply = Some(crate::envoy::auto_reply::Request {
                verifying: true,
                ..Default::default()
            });
            let mut h = Harness::new(vec![draft]);
            h.click(target);
            let action = h.frame(vec![egui::Event::Text(" edited".into())]).1;
            assert_eq!(action, Some(DraftAction::Pause(h.drafts[0].id.clone())));
        }
    }

    #[test]
    fn typed_feedback_answers_inline_and_new_version_replaces_cached_editor() {
        let mut draft = reply();
        draft.question = Some("Should we ask for a link?".into());
        let mut h = Harness::new(vec![draft]);
        assert!(h.visible("Should we ask for a link?"));
        assert_eq!(
            h.click("Send feedback"),
            None,
            "empty instruction is disabled"
        );
        h.click("Give an instruction or answer the Envoy’s question…");
        h.frame(vec![egui::Event::Text("Ask them for a link".into())]);
        let action = h.click("Send feedback");
        assert_eq!(
            action,
            Some(DraftAction::Feedback {
                id: h.drafts[0].id.clone(),
                revision: 0,
                text: "Ask them for a link".into()
            })
        );
        let original = h.drafts[0].text.clone();
        h.drafts[0].feedback = Some("Ask them for a link".into());
        h.drafts[0].revision = 1;
        assert!(h.visible("Waiting for the Envoy to revise"));
        assert_eq!(h.click("Send"), None);
        let question = h.drafts[0].question.clone();
        let feedback = h.drafts[0].feedback.clone();
        h.drafts[0]
            .history
            .push(crate::envoy::drafts::DraftRevision {
                text: original.clone(),
                rationale: "why".into(),
                question,
                feedback,
                revised_ms: 2,
                ledger: None,
                slack_link: None,
            });
        h.drafts[0].feedback = None;
        h.drafts[0].question = None;
        h.drafts[0].text = "Could you send a link?".into();
        h.drafts[0].revision = 2;
        assert!(h.visible("Could you send a link?"));
        assert!(!h.visible("Should we ask for a link?"));
        assert!(!h.visible(&original));
        h.click("Previous versions (1)");
        assert!(h.visible(&original));
        assert!(h.visible("Your instruction: Ask them for a link"));
        assert_eq!(
            h.click("Send"),
            Some(DraftAction::Approve {
                id: h.drafts[0].id.clone(),
                revision: h.drafts[0].revision,
                text: "Could you send a link?".into()
            })
        );
    }

    #[test]
    fn opening_selects_inbox_for_decisions_and_outbox_otherwise() {
        let mut h = Harness::new(vec![reply()]);
        assert!(h.visible("Send"));
        h.click("Outbox");
        assert!(!h.visible("Send"));
        h.panel.open(&h.drafts);
        assert!(h.visible("Send"));
        h.drafts[0].status = DraftStatus::Sent;
        h.panel.open(&h.drafts);
        assert!(h.visible("Decisions (1)"));
        assert!(!h.visible("Send"));
        let mut empty = Harness::new(vec![]);
        assert!(empty.visible("Decisions (0)"));
    }

    #[test]
    fn draft_link_scrolls_to_highlight_and_decided_or_missing_targets_are_safe() {
        let drafts: Vec<_> = (0..8)
            .map(|i| {
                let mut draft = reply();
                draft.id = format!("envoy-draft-{i}");
                draft
            })
            .collect();
        let mut h = Harness::new(drafts);
        h.panel.open(&[]);
        h.panel.open_draft("envoy-draft-7");
        let mut visible_highlight = false;
        for _ in 0..10 {
            let output = h.frame(vec![]).0;
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text() == "Selected draft"
                    && shape.clip_rect.contains(text.pos)
                {
                    visible_highlight = true;
                }
            }
        }
        assert!(h.panel.tab == Some(Tab::Inbox));
        assert!(
            visible_highlight,
            "the selected card must scroll into the visible clip"
        );
        assert!(!h.panel.scroll_to_draft);

        let mut decided = reply();
        decided.status = DraftStatus::Sent;
        let mut h = Harness::new(vec![decided]);
        h.panel.open_draft("envoy-draft-1");
        assert!(h.visible("Selected draft"));
        assert!(!h.visible("Send"));
        assert!(!h.visible("Give to the King"));
        h.panel.open_draft("envoy-draft-missing");
        assert!(h.visible("This draft is no longer available."));
        assert!(h.panel.highlighted_draft.is_none());
        assert!(!h.panel.scroll_to_draft);
        h.click("Outbox");
        assert!(!h.visible("This draft is no longer available."));
    }

    #[test]
    fn instruction_and_approval_trail_render_on_request_and_outbox_cards() {
        use crate::envoy::{
            drafts::RequestLink,
            requests::{ReachOut, Requester, Requests},
        };
        let dir = tempfile::tempdir().unwrap();
        let mut requests = Requests::load(dir.path().join("requests.json")).unwrap();
        let who = Requester::from_origin(crate::review::mark::Origin {
            terminal_handle: Some("Build dwarf".into()),
            ..Default::default()
        })
        .unwrap();
        let args: ReachOut = serde_json::from_value(serde_json::json!({
            "to":"Avery", "ask":"Review abc012def", "why":"Review",
            "karl_asked":"Send the review"
        }))
        .unwrap();
        let request = requests.submit(who, args, "UKARL", 0).unwrap();
        let link = RequestLink {
            id: request.request_id,
            turn_id: 1,
            original_ask: "Review abc012def".into(),
            requester: "Build dwarf".into(),
            why: "Review".into(),
            agent: true,
            karl_asked: Some("Send the review".into()),
        };
        let mut draft = Draft::outgoing(
            "C123".into(),
            None,
            link.verbatim(),
            "Review".into(),
            link,
            0,
        );
        draft.id = "draft-1".into();
        requests.reconcile(&[draft.clone()]).unwrap();
        let mut h = Harness::new(vec![draft]);
        h.panel.set_requests(requests.all());
        let claim = format!("says {} asked: \"Send the review\"", crate::user::name());
        assert!(h.visible(&claim));
        assert!(matches!(h.click("Send"), Some(DraftAction::Approve { .. })));
        h.drafts[0].status = DraftStatus::Sent;
        h.drafts[0].approved_at = Some(1_000);
        h.drafts[0].approved_by = Some(crate::user::name());
        requests.reconcile(&h.drafts).unwrap();
        h.panel.set_requests(requests.all());
        let time = jiff::Timestamp::from_millisecond(1_000)
            .unwrap()
            .to_zoned(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%d %H:%M:%S %:z");
        let trail = format!(
            "Approved by {} in Stronghold at {time}",
            crate::user::name()
        );
        assert!(h.visible(&trail));
        h.click("Outbox");
        assert!(h.visible(&trail));
        assert!(h.visible(&claim));
    }

    #[test]
    fn gateway_card_keeps_original_ask_and_auto_cancel_visible() {
        use crate::envoy::drafts::RequestLink;
        let link = RequestLink {
            id: "request-1".into(),
            turn_id: 1,
            original_ask: "Review abc012def at 12:34".into(),
            requester: "Build dwarf".into(),
            why: "Unblock review".into(),
            agent: true,
            karl_asked: None,
        };
        let mut draft = Draft::outgoing(
            "C123".into(),
            Some("1.000001".into()),
            link.verbatim(),
            "Avery owns review".into(),
            link,
            0,
        );
        draft.id = "draft-1".into();
        draft.automatic = true;
        draft.auto_at_ms = Some(crate::control::server::now_ms() + 120_000);
        let mut h = Harness::new(vec![draft]);
        assert!(h.visible("Asked by Build dwarf"));
        assert!(h.visible("Thread 1.000001"));
        assert!(h.visible("Original ask"));
        assert!(h.visible("Review abc012def at 12:34"));
        assert!(h.visible("Why: Unblock review"));
        assert_eq!(
            h.click("Don't send"),
            Some(DraftAction::Reject {
                id: "draft-1".into(),
                revision: h.drafts[0].revision
            })
        );
    }

    #[test]
    fn adopted_orphan_opens_inbox_and_offers_keep_and_close() {
        use crate::envoy::requests::{Requests, Thread};
        let dir = tempfile::tempdir().unwrap();
        let mut requests = Requests::load(dir.path().join("requests.json")).unwrap();
        requests
            .adopt(
                Thread {
                    conversation: "D123".into(),
                    ts: "1.000001".into(),
                },
                "Fixture".into(),
                0,
            )
            .unwrap();
        let id = requests.all()[0].id.clone();
        let mut h = Harness::new(vec![]);
        h.panel.set_requests(requests.all());
        assert!(h.visible("No dwarf owns this thread"));
        assert_eq!(
            h.click("Keep watching"),
            Some(DraftAction::Keep(id.clone()))
        );
        assert_eq!(
            h.click("Stop watching"),
            Some(DraftAction::Settle(id.clone()))
        );
        requests
            .change(&id, |r| {
                r.settled = true;
                Ok(())
            })
            .unwrap();
        h.panel.set_requests(requests.all());
        assert!(!h.visible("Asked by unknown"));
        h.click("Outbox");
        assert!(h.visible("Asked by unknown"));
    }

    #[test]
    fn binding_requires_deliberate_click_on_the_displayed_proposal() {
        use crate::envoy::requests::{
            BindingPreview, BindingProposal, Requester, Requests, Thread,
        };
        use crate::review::mark::Origin;
        let dir = tempfile::tempdir().unwrap();
        let mut requests = Requests::load(dir.path().join("requests.json")).unwrap();
        let thread = Thread {
            conversation: "D123".into(),
            ts: "1.000001".into(),
        };
        requests.adopt(thread.clone(), "Fixture".into(), 0).unwrap();
        let id = requests.all()[0].id.clone();
        let requester = Requester::from_origin(Origin {
            terminal_handle: Some("term:fixture".into()),
            ..Default::default()
        })
        .unwrap();
        requests
            .change(&id, |r| {
                r.binding_proposal = Some(BindingProposal {
                    id: 1,
                    requester,
                    reason: "Review belongs here".into(),
                    preview: BindingPreview {
                        thread,
                        first_line: "Root context".into(),
                        slack_link: "https://example.slack.com/archives/D123/p1000001".into(),
                    },
                });
                Ok(())
            })
            .unwrap();
        let mut h = Harness::new(vec![]);
        h.panel.set_requests(requests.all());
        assert!(h.visible("Route replies from D123 / 1.000001 to term:fixture?"));
        assert!(h.visible("Root context"));
        assert!(h.visible("Envoy reason: Review belongs here"));
        for key in [egui::Key::Tab, egui::Key::Enter, egui::Key::Space]
            .into_iter()
            .cycle()
            .take(18)
        {
            let events = [true, false].map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            assert!(h.frame(events.into()).1.is_none());
        }
        let at = text_center(&h.frame(vec![]).0, "Yes, route here").unwrap();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![egui::Event::PointerMoved(at), button(true)]);
        requests
            .change(&id, |r| {
                r.binding_proposal.as_mut().unwrap().id = 2;
                Ok(())
            })
            .unwrap();
        h.panel.set_requests(requests.all());
        assert!(
            h.frame(vec![button(false)]).1.is_none(),
            "a replacement proposal must not inherit the previous pointer press"
        );
        assert_eq!(
            h.click("Yes, route here"),
            Some(DraftAction::Binding {
                id: id.clone(),
                proposal_id: 2,
                accept: true
            })
        );
        assert_eq!(
            h.click("No"),
            Some(DraftAction::Binding {
                id,
                proposal_id: 2,
                accept: false
            })
        );
    }

    #[test]
    fn failed_delivery_stays_in_inbox_until_dismissed_and_remains_in_outbox() {
        let mut h = Harness::new(vec![reply()]);
        assert!(matches!(h.click("Send"), Some(DraftAction::Approve { .. })));
        h.drafts[0].status = DraftStatus::Failed;
        h.drafts[0].error = Some("Network unavailable".into());
        h.panel.result(&h.drafts[0].id, Ok(()));
        assert!(h.visible("Network unavailable"));
        assert!(!h.visible("Send"));
        h.panel.open(&h.drafts);
        assert!(h.visible("Network unavailable"));
        assert_eq!(
            h.click("Hide"),
            Some(DraftAction::DismissDraft(h.drafts[0].id.clone()))
        );
        h.panel
            .set_cleanup(&BTreeSet::from([h.drafts[0].id.clone()]));
        assert!(!h.visible("Network unavailable"));
        assert!(h.visible("No decisions waiting for you."));
        h.panel.open(&h.drafts);
        assert!(h.visible("Decisions (1)"));
        assert!(h.visible("Network unavailable"));
        h.click("Inbox");
        assert!(!h.visible("Network unavailable"));
    }

    #[test]
    fn accepting_a_dry_run_task_shows_confirmation_on_the_card() {
        let mut task = Draft::proposal(
            "Start a fixture dwarf".into(),
            None,
            "Requested".into(),
            String::new(),
            0,
        );
        task.id = "task-1".into();
        let mut h = Harness::new(vec![task]);
        assert!(h.visible("Dry run: this records the task without sending it to the King."));
        assert!(matches!(
            h.click("Give to the King"),
            Some(DraftAction::Approve { .. })
        ));
        h.drafts[0].status = DraftStatus::DryRunSent;
        h.panel.result("task-1", Ok(()));
        assert!(h.visible("Task recorded in dry run; not sent to the King."));
        assert_eq!(
            h.click("Hide"),
            Some(DraftAction::DismissDraft("task-1".into()))
        );
        h.panel.set_cleanup(&BTreeSet::from(["task-1".into()]));
        assert!(!h.visible("Task recorded in dry run; not sent to the King."));
        h.click("Outbox");
        assert!(h.visible("Task recorded in dry run; not sent to the King."));
    }

    #[test]
    fn outbox_keeps_expansion_when_items_arrive_and_orders_by_decision_time() {
        let mut older = reply();
        older.status = DraftStatus::Rejected;
        older.updated_ms = 10;
        let mut h = Harness::new(vec![older.clone()]);
        assert!(h.visible("Visible reply"));
        h.click("Decisions (1)");
        assert!(!h.visible("Visible reply"));
        let mut newer = older.clone();
        newer.id = "second".into();
        newer.text = "New decision".into();
        newer.updated_ms = 20;
        h.drafts.push(newer);
        assert!(h.visible("Decisions (2)"));
        assert!(!h.visible("New decision"));
        h.click("Decisions (2)");
        assert!(h.visible("New decision"));
        let mut latest = older;
        latest.id = "third".into();
        latest.text = "Latest decision".into();
        latest.updated_ms = 30;
        h.drafts.insert(0, latest);
        let output = h.frame(vec![]).0;
        assert!(
            text_center(&output, "Latest decision").unwrap().y
                < text_center(&output, "New decision").unwrap().y
        );
        assert!(
            text_center(&output, "New decision").unwrap().y
                < text_center(&output, "Visible reply").unwrap().y
        );
    }

    #[test]
    fn recent_messages_show_events_without_drafts_and_only_the_first_line() {
        use crate::envoy::channel::{EventKind, InboundEvent};
        let mut h = Harness::new(vec![]);
        for (ts, text) in [
            ("1.0", "Older message"),
            ("2.0", "Latest message\nPrivate second line"),
        ] {
            h.inbox.insert(InboundEvent {
                channel_kind: "slack".into(),
                conversation: "C123".into(),
                ts: ts.into(),
                thread_ts: None,
                user: "U123".into(),
                user_name: "Avery".into(),
                text: text.into(),
                kind: EventKind::Mention,
                permalink: Some("https://example.slack.com/archives/C123/p2".into()),
                email: None,
            });
        }
        h.click("Inbox");
        assert!(h.visible("Recent messages"));
        assert!(!h.visible("Latest message"));
        assert!(h.click("Expand all").is_none());
        let output = h.frame(vec![]).0;
        assert!(
            text_center(&output, "Latest message").unwrap().y
                < text_center(&output, "Older message").unwrap().y
        );
        let Some(DraftAction::StartDwarf(kickoff)) = h.click("Start dwarf") else {
            panic!("expected a launch draft");
        };
        assert!(kickoff.context.contains("Private second line"));
        assert_eq!(kickoff.link, "https://example.slack.com/archives/C123/p2");
        assert!(!h.visible("Private second line"));
        assert!(h.visible("Open Slack message"));
        assert!(!h.visible("Send"));
        assert!(!h.visible("Give to the King"));
    }

    #[test]
    fn inbox_cleanup_buttons_return_persistable_actions() {
        let mut h = Harness::new(vec![]);
        let event: crate::envoy::channel::InboundEvent =
            serde_json::from_value(serde_json::json!({
                "channel_kind":"slack", "conversation":"C123", "ts":"1.000001",
                "user":"U123", "user_name":"Avery", "text":"Queued event", "kind":"agent_comms"
            }))
            .unwrap();
        h.inbox.insert(event.clone());
        h.click("Inbox");
        assert_eq!(
            h.click("Hide handled items"),
            Some(DraftAction::ClearHandled)
        );
        h.click("Expand all");
        assert!(h.visible("Queued event"));
        assert_eq!(h.click("Hide"), Some(DraftAction::DismissEvent(event.id())));
        h.inbox.resolve([event.id()]);
        assert!(!h.visible("Queued event"));
    }
}
