//! The user's review surface; draft actions are returned to the app for persistence and delivery.

use std::collections::{BTreeSet, HashMap, HashSet};

use eframe::egui::{self, PointerButton, Ui};

use crate::attention::needs;
use crate::envoy::auto_reply;
use crate::envoy::channel::InboundEvent;
use crate::envoy::drafts::{Draft, DraftKind, DraftStatus};
use crate::envoy::inbox::Inbox;
use crate::envoy::message::Attribution;
use crate::envoy::requests::Request;
use crate::ui::{icons, kit, widgets};

mod approval;
mod filtered_mail;
mod timestamps;

use timestamps::{header, request_times, slack_ms};

pub const DRY_RUN_BANNER: &str = "Dry run: approvals are recorded; nothing is sent or written";

// Match the 30-day automatic-send history window in envoy::auto_reply. Display only:
// retained messages still supply thread context, deduplication and the Envoy inbox API.
const MESSAGE_HISTORY_MS: i64 = 30 * 86_400_000;

#[derive(Debug, PartialEq, Eq)]
pub enum DraftAction {
    TurnOffAutoReply,
    DismissNeeds(String),
    OpenProposer(crate::model::NodeId),
    OpenDwarf(String),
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
    /// Gmail message id.
    ShowFiltered(String),
    /// An address or `@domain`.
    AllowSender(String),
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

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Tab {
    #[default]
    NeedsYou,
    Waiting,
    History,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::NeedsYou, Tab::Waiting, Tab::History];

    fn label(self) -> &'static str {
        match self {
            Tab::NeedsYou => "Needs you",
            Tab::Waiting => "Waiting",
            Tab::History => "History",
        }
    }
}

/// What every card on the shown tab reads, gathered once per frame.
struct View<'a> {
    drafts: &'a [Draft],
    inbox: &'a Inbox,
    /// The panel's requests and automatic sends, taken for the frame so cards can borrow it mutably.
    requests: &'a [Request],
    records: &'a [auto_reply::Record],
    items: &'a PanelItems,
    counts: [usize; 3],
    dry_run: bool,
    ready: bool,
    expand_all: Option<bool>,
}

impl View<'_> {
    fn events(&self) -> impl DoubleEndedIterator<Item = &InboundEvent> {
        let ids: HashSet<_> = self.items.events.iter().map(String::as_str).collect();
        self.inbox
            .events()
            .iter()
            .filter(move |event| ids.contains(event.id().as_str()))
    }

    fn drafts(&self) -> impl DoubleEndedIterator<Item = &Draft> {
        self.drafts
            .iter()
            .filter(|d| self.items.drafts.contains(&d.id))
    }

    fn requests(&self) -> impl Iterator<Item = &Request> {
        self.requests
            .iter()
            .filter(|r| self.items.requests.contains(&r.id))
    }

    fn sends(&self, tab: Tab) -> impl Iterator<Item = &auto_reply::Record> {
        self.records
            .iter()
            .filter(move |r| record_tab(r, self.drafts) == Some(tab))
    }
}

#[derive(Default)]
pub struct DraftsPanel {
    needs_dismissals: crate::attention::dismissals::Dismissals,
    expansion: HashMap<String, ItemExpansion>,
    edits: HashMap<String, String>,
    /// Drafts whose message box shows the editor.
    editing: HashSet<String>,
    revisions: HashMap<String, u64>,
    feedback: HashMap<String, String>,
    errors: HashMap<String, String>,
    last_action_at: Option<f64>,
    tab: Tab,
    dismissed_failures: BTreeSet<String>,
    dismissed_requests: BTreeSet<String>,
    recorded_task: Option<String>,
    requests: Vec<Request>,
    auto_replies: Vec<auto_reply::Record>,
    auto_reply_enabled: bool,
    triage: Vec<crate::envoy::triage::Record>,
    triage_filter: crate::envoy::triage::Filter,
    clear_confirmation: Option<(Tab, PanelItems)>,
    highlighted_draft: Option<String>,
    scroll_to_draft: bool,
    missing_draft: bool,
    /// A draft paused this frame; it may move tabs, and the pane follows it.
    follow_draft: Option<String>,
}

impl DraftsPanel {
    pub fn set_needs_dismissals(&mut self, value: crate::attention::dismissals::Dismissals) {
        self.needs_dismissals = value;
    }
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
                            let kind = approval::conversation_kind(&record.conversation);
                            source_link(ui, kind, record.permalink.as_deref());
                            ui.separator();
                        }
                        if shown == 0 {
                            ui.weak("None match this filter.");
                        }
                    });
            });
    }
    fn draft_tab(&self, draft: &Draft) -> Tab {
        if self.needs_dismissals.contains(&needs::draft_item(draft)) {
            return Tab::Waiting;
        }
        if needs::draft_needs_karl(draft)
            || needs::failed_send_needs_karl(draft, self.dismissed_failures.contains(&draft.id))
            || (draft.status == DraftStatus::DryRunSent
                && self.recorded_task.as_deref() == Some(&draft.id))
        {
            Tab::NeedsYou
        } else if draft.status == DraftStatus::Pending {
            Tab::Waiting
        } else {
            Tab::History
        }
    }

    /// A request whose only reason is an unsent turn with a draft leaves Needs you to that draft.
    fn request_tab(&self, request: &Request, draft_ids: &HashSet<&str>) -> Tab {
        if self
            .needs_dismissals
            .contains(&needs::request_item(request))
        {
            return Tab::Waiting;
        }
        let live = request_live(request, &self.dismissed_requests);
        if (!self.dismissed_requests.contains(&request.id)
            && needs::request_needs_karl(request, draft_ids))
            || (live && self.errors.contains_key(&request.id))
        {
            Tab::NeedsYou
        } else if live {
            Tab::Waiting
        } else {
            Tab::History
        }
    }

    /// Requests, drafts and visible open events, sorted into their tabs.
    fn classify(&self, drafts: &[Draft], inbox: &Inbox) -> [PanelItems; 3] {
        self.classify_at(drafts, inbox, crate::control::server::now_ms())
    }

    fn classify_at(&self, drafts: &[Draft], inbox: &Inbox, now_ms: i64) -> [PanelItems; 3] {
        let draft_ids = drafts.iter().map(|d| d.id.as_str()).collect();
        let mut tabs = <[PanelItems; 3]>::default();
        for request in &self.requests {
            tabs[self.request_tab(request, &draft_ids) as usize]
                .requests
                .push(request.id.clone());
        }
        for draft in drafts {
            tabs[self.draft_tab(draft) as usize]
                .drafts
                .push(draft.id.clone());
        }
        for event in inbox.open_events() {
            let id = event.id();
            if !inbox.is_forwarded(&id) {
                tabs[Tab::Waiting as usize].events.push(id);
            } else if slack_ms(&event.ts)
                .is_some_and(|at| now_ms.saturating_sub(at) <= MESSAGE_HISTORY_MS)
            {
                tabs[Tab::History as usize].events.push(id);
            }
        }
        tabs
    }

    /// Each tab's items plus its automatic-send records.
    fn counts(&self, tabs: &[PanelItems; 3], drafts: &[Draft]) -> [usize; 3] {
        let mut counts = tabs.each_ref().map(PanelItems::len);
        for tab in self
            .auto_replies
            .iter()
            .filter_map(|r| record_tab(r, drafts))
        {
            counts[tab as usize] += 1;
        }
        counts
    }

    pub fn confirm_clear(&mut self, drafts: &[Draft], inbox: &Inbox) {
        let items = clearable(&self.classify(drafts, inbox)[self.tab as usize], drafts);
        self.clear_confirmation = Some((self.tab, items));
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

    pub fn open(&mut self) {
        self.tab = Tab::NeedsYou;
        self.highlighted_draft = None;
        self.missing_draft = false;
    }

    /// Arms the cooldown: the new tab's buttons appear under the pointer.
    fn switch_tab(&mut self, tab: Tab, now: f64) {
        self.tab = tab;
        self.last_action_at = Some(now);
        self.highlighted_draft = None;
        self.scroll_to_draft = false;
        self.missing_draft = false;
    }

    /// Expands and scrolls to the draft; `show` switches to the tab that holds it.
    pub fn open_draft(&mut self, id: &str) {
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
        if let Some(id) = self.follow_draft.take()
            && drafts
                .iter()
                .any(|d| d.id == id && self.draft_tab(d) != self.tab)
        {
            self.open_draft(&id);
        }
        if self
            .highlighted_draft
            .as_ref()
            .is_some_and(|id| !drafts.iter().any(|d| d.id == *id))
        {
            self.highlighted_draft = None;
            self.scroll_to_draft = false;
            self.missing_draft = true;
        }
        if self.scroll_to_draft
            && let Some(draft) = drafts
                .iter()
                .find(|d| self.highlighted_draft.as_ref() == Some(&d.id))
        {
            self.tab = self.draft_tab(draft);
        }
        self.edits.retain(|id, _| {
            drafts
                .iter()
                .any(|d| d.id == *id && d.status == DraftStatus::Pending)
        });
        self.editing.retain(|id| self.edits.contains_key(id));
        self.errors.retain(|id, _| {
            drafts.iter().any(|d| d.id == *id)
                || self.requests.iter().any(|r| r.id == *id)
                || inbox.get(id).is_some()
                || id == "cleanup"
                || id == "adopt"
                || id == "filtered"
        });
        let mut action = None;
        let now = ui.input(|i| i.time);
        let ready = self.cooldown_ready(ui);
        if dry_run {
            ui.label(DRY_RUN_BANNER);
        } else {
            ui.label("Send posts replies to Slack. Give to the King hands over tasks. Approve Ledger entry saves knowledge.");
        }
        if let Some(error) = error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        for key in ["adopt", "cleanup"] {
            if let Some(error) = self.errors.get(key) {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
        if self.missing_draft {
            ui.label("This draft is no longer available.");
        }
        let tabs = self.classify(drafts, inbox);
        let counts = self.counts(&tabs, drafts);
        let can_clear = clearable(&tabs[self.tab as usize], drafts).len() > 0;
        let (tab, pick) = tab_row(ui, self.tab, counts, can_clear, self.auto_reply_enabled);
        if let Some(tab) = tab {
            self.switch_tab(tab, now);
        }
        let mut expand_all = None;
        let picked = pick.is_some();
        match pick {
            Some(HeaderPick::Action(picked)) => action = Some(picked),
            Some(HeaderPick::Expand(open)) => expand_all = Some(open),
            Some(HeaderPick::Clear) => self.confirm_clear(drafts, inbox),
            None => {}
        }
        let items = &tabs[self.tab as usize];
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
            .is_some_and(|(tab, _)| *tab != self.tab)
        {
            self.clear_confirmation = None;
        }
        if let Some((_, confirmed)) = &mut self.clear_confirmation {
            // Acknowledgements and the history cutoff can move items while confirmation is open.
            // Keep the original selection, but never delete an item that has left this tab.
            confirmed.requests.retain(|id| items.requests.contains(id));
            confirmed.drafts.retain(|id| items.drafts.contains(id));
            confirmed.events.retain(|id| items.events.contains(id));
            *confirmed = clearable(confirmed, drafts);
        }
        if let Some((_, confirmed)) = &self.clear_confirmation {
            let count = confirmed.len();
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Delete {count} item{}?",
                    if count == 1 { "" } else { "s" }
                ));
                if deliberate_click(
                    &ui.add_enabled(ready, egui::Button::new("Yes, clear"))
                        .on_hover_text(
                            "Permanently delete these items and cancel their unsent drafts",
                        ),
                ) {
                    action = self
                        .clear_confirmation
                        .take()
                        .map(|(_, items)| DraftAction::DeleteItems(items));
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Keep these items")
                    .clicked()
                {
                    self.clear_confirmation = None;
                }
            });
        }
        ui.separator();
        let requests = std::mem::take(&mut self.requests);
        let records = std::mem::take(&mut self.auto_replies);
        let view = View {
            drafts,
            inbox,
            requests: &requests,
            records: &records,
            items,
            counts,
            dry_run,
            ready,
            expand_all,
        };
        let body = egui::ScrollArea::vertical()
            .id_salt(("envoy", self.tab))
            .show(ui, |ui| match self.tab {
                Tab::NeedsYou => self.needs_you(ui, &view),
                Tab::Waiting => self.waiting(ui, &view),
                Tab::History => self.history(ui, &view),
            })
            .inner;
        self.requests = requests;
        self.auto_replies = records;
        action = body.or(action);
        if let Some(DraftAction::Pause(id)) = &action {
            self.follow_draft = Some(id.clone());
        }
        if action.is_some() || picked {
            self.last_action_at = Some(now);
        }
        action
    }

    fn needs_you(&mut self, ui: &mut Ui, view: &View) -> Option<DraftAction> {
        let mut action = None;
        let mut drafts: Vec<_> = view.drafts().collect();
        drafts.sort_by_key(|d| !matches!(d.status, DraftStatus::Pending | DraftStatus::Failed));
        for draft in drafts {
            if self.tab == Tab::NeedsYou && ui.small_button("Dismiss").clicked() {
                action = Some(DraftAction::DismissNeeds(format!("draft:{}", draft.id)));
            }
            action = self.draft_card(ui, view, draft).or(action);
        }
        for request in view.requests() {
            if ui.small_button("Dismiss").clicked() {
                action = Some(DraftAction::DismissNeeds(format!("request:{}", request.id)));
            }
            action = self.request_card(ui, view, request).or(action);
        }
        if view.counts[Tab::NeedsYou as usize] == 0 {
            ui.strong("Nothing needs you.");
        }
        self.hidden_line(ui, view.counts);
        action
    }

    /// "Hidden: N waiting · M handled", each nonzero part a link to its tab.
    fn hidden_line(&mut self, ui: &mut Ui, counts: [usize; 3]) {
        let parts: Vec<_> = [(Tab::Waiting, "waiting"), (Tab::History, "handled")]
            .into_iter()
            .map(|(tab, word)| (tab, counts[tab as usize], word))
            .filter(|(_, n, _)| *n > 0)
            .collect();
        if parts.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak("Hidden:");
            for (i, (tab, n, word)) in parts.into_iter().enumerate() {
                if i > 0 {
                    ui.weak("·");
                }
                if ui.link(format!("{n} {word}")).clicked() {
                    self.switch_tab(tab, ui.input(|i| i.time));
                }
            }
        });
    }

    fn waiting(&mut self, ui: &mut Ui, view: &View) -> Option<DraftAction> {
        let mut action = None;
        let drafts: Vec<_> = view.drafts().collect();
        if !drafts.is_empty() {
            widgets::section_label(ui, "Drafts");
        }
        for draft in drafts {
            action = self.draft_card(ui, view, draft).or(action);
        }
        let mut sends: Vec<_> = view.sends(Tab::Waiting).collect();
        sends.sort_by_key(|r| std::cmp::Reverse(r.updated_ms));
        if !sends.is_empty() {
            widgets::section_label(ui, "Automatic sends");
        }
        for record in sends {
            auto_send_record(ui, record);
        }
        let requests: Vec<_> = view.requests().collect();
        if !requests.is_empty() {
            widgets::section_label(ui, "Requests");
            ui.weak("Sent requests stay here so the Envoy can route replies to their dwarf.");
        }
        for request in requests {
            action = self.request_card(ui, view, request).or(action);
        }
        if !view.items.events.is_empty() {
            action = recent_messages(ui, view, &self.errors, &mut self.expansion).or(action);
        }
        if view.counts[Tab::Waiting as usize] == 0 {
            ui.weak("Nothing is waiting.");
        }
        action
    }

    /// Finished work and forwarded messages, newest first under a heading per day.
    fn history(&mut self, ui: &mut Ui, view: &View) -> Option<DraftAction> {
        enum Finished<'a> {
            Draft(&'a Draft),
            Request(&'a Request),
            Send(&'a auto_reply::Record),
            Event(&'a InboundEvent),
        }
        let mut entries: Vec<(Option<i64>, Finished)> = view
            .drafts()
            .rev()
            .map(|d| (Some(d.updated_ms), Finished::Draft(d)))
            .chain(view.requests().map(|r| {
                let (created, updated) = request_times(r, view.drafts);
                (updated.or(created), Finished::Request(r))
            }))
            .chain(
                view.sends(Tab::History)
                    .map(|r| (Some(r.updated_ms), Finished::Send(r))),
            )
            .chain(view.events().map(|e| (slack_ms(&e.ts), Finished::Event(e))))
            .collect();
        entries.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        if view.counts[Tab::History as usize] == 0 && view.inbox.gmail.filtered.is_empty() {
            ui.weak("No history yet.");
        }
        let mut action = None;
        ui.weak(
            "Forwarded messages are shown for 30 days from receipt; older messages remain stored.",
        );
        let mut shown_day = None;
        for (at, entry) in entries {
            let day = timestamps::day(at);
            if shown_day.as_ref() != Some(&day) {
                widgets::section_label(ui, &day);
                shown_day = Some(day);
            }
            action = match entry {
                Finished::Draft(draft) => self.draft_card(ui, view, draft),
                Finished::Request(request) => self.request_card(ui, view, request),
                Finished::Send(record) => {
                    auto_send_record(ui, record);
                    None
                }
                Finished::Event(event) => message_card(
                    ui,
                    view,
                    event,
                    &self.errors,
                    &mut self.expansion,
                    "Passed to the Envoy",
                ),
            }
            .or(action);
        }
        self.triage_section(ui, view.inbox);
        action = self
            .filtered_mail(ui, view.inbox, view.expand_all)
            .or(action.take());
        action
    }

    /// Collapsible on Needs you and Waiting; on History, a decision with its times.
    fn draft_card(&mut self, ui: &mut Ui, view: &View, draft: &Draft) -> Option<DraftAction> {
        let mut action = None;
        let live = self.tab != Tab::History;
        let attention = self.tab == Tab::NeedsYou;
        let highlighted = self.highlighted_draft.as_deref() == Some(&draft.id);
        ui.push_id(&draft.id, |ui| {
            let frame = if highlighted {
                selected_frame(ui)
            } else if live {
                egui::Frame::group(ui.style())
            } else {
                egui::Frame::NONE
            };
            let card = frame.show(ui, |ui| {
                if live
                    && !item_header(
                        ui,
                        &mut self.expansion,
                        format!("draft:{}", draft.id),
                        &draft_summary(draft, view.inbox),
                        (Some(draft.created_ms), Some(draft.updated_ms)),
                        attention,
                        view.expand_all,
                    )
                {
                    return;
                }
                if highlighted {
                    ui.strong("Selected draft");
                }
                if draft.status == DraftStatus::Pending {
                    action = self.pending_card(ui, draft, view.inbox, view.dry_run, view.ready);
                    return;
                }
                action = decided_card(
                    ui,
                    draft,
                    view.inbox,
                    !live,
                    needs::draft_dwarf(draft, &self.requests),
                );
                if let Some(error) = self.errors.get(&draft.id) {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.horizontal_wrapped(|ui| {
                    if live
                        && ui
                            .button("Hide")
                            .on_hover_text("Move this item to History")
                            .clicked()
                    {
                        action = Some(DraftAction::DismissDraft(draft.id.clone()));
                    }
                    if live {
                        ui.add_space(12.0);
                    }
                    let writing = draft.kind == DraftKind::LedgerProposal
                        && draft.status == DraftStatus::Approved;
                    if delete_button(ui, view.ready && !writing, "Permanently delete this draft") {
                        action = Some(DraftAction::DeleteDraft(draft.id.clone()));
                    }
                });
            });
            self.scroll_to_highlight(&card.response, highlighted);
            if !live {
                ui.separator();
            }
        });
        if live {
            ui.add_space(8.0);
        }
        action
    }

    fn scroll_to_highlight(&mut self, card: &egui::Response, highlighted: bool) {
        if highlighted && self.scroll_to_draft {
            card.scroll_to_me(Some(egui::Align::Center));
            self.scroll_to_draft = false;
        }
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

    fn request_card(&mut self, ui: &mut Ui, view: &View, request: &Request) -> Option<DraftAction> {
        let mut action = None;
        let live = self.tab != Tab::History;
        let attention = self.tab == Tab::NeedsYou;
        ui.push_id(&request.id, |ui| {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                if live
                    && !item_header(
                        ui,
                        &mut self.expansion,
                        format!("request:{}", request.id),
                        &request_summary(request),
                        request_times(request, view.drafts),
                        attention,
                        view.expand_all,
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
                if live {
                    ui.strong(title);
                } else {
                    let (created, updated) = request_times(request, view.drafts);
                    header(ui, title, created, updated);
                }
                if let Some(requester) = &request.requester {
                    ui.horizontal(|ui| {
                        ui.weak("Asked by");
                        if ui.link(&requester.label).clicked() {
                            action = Some(DraftAction::OpenProposer(
                                crate::model::NodeId::terminal(requester.handle()),
                            ));
                        }
                    });
                } else {
                    ui.label("Asked by unknown");
                }
                if let Some(error) = self.errors.get(&request.id) {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                if request.close_requested {
                    ui.weak(if view.dry_run {
                        "Dry run: marked done; Slack subscription kept"
                    } else {
                        "Stopping reply watch…"
                    });
                }
                for turn in &request.turns {
                    instruction(ui, turn.karl_asked.as_deref());
                    if let Some(draft) = view
                        .drafts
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
                if live {
                    if let Some(proposal) = &request.binding_proposal {
                        let thread = &proposal.preview.thread;
                        ui.strong(format!(
                            "Route replies from {} / {} to {}?",
                            thread.conversation, thread.ts, proposal.requester.label
                        ));
                        ui.label(&proposal.preview.first_line);
                        ui.weak(format!("Terminal: {}", proposal.requester.handle()));
                        let kind = approval::conversation_kind(&thread.conversation);
                        source_link(ui, kind, Some(&proposal.preview.slack_link));
                        ui.label(format!("Envoy reason: {}", proposal.reason));
                    }
                    if request.bound_requester().is_none() && !request.orphan_kept {
                        ui.strong("No dwarf owns this thread");
                    }
                }
                action = request_actions(ui, request, live, view.ready);
            });
        });
        ui.add_space(8.0);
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
        if self
            .revisions
            .insert(draft.id.clone(), draft.revision)
            .is_some_and(|r| r != draft.revision)
        {
            self.edits.remove(&draft.id);
            self.editing.remove(&draft.id);
        }
        let anchor = approval::anchor(draft, inbox);
        let card = Card {
            draft,
            anchor,
            channel_kind: approval::channel_kind(draft, anchor),
            agent: draft.request.as_ref().is_some_and(|r| r.agent),
            automatic: draft.automatic_pending(),
            dry_run,
        };
        let can_edit =
            draft.kind != DraftKind::LedgerProposal && draft.feedback.is_none() && !card.agent;
        let editing = can_edit && self.editing.contains(&draft.id);
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(CARD_WIDTH));
            card_header(ui, &card, inbox);
            let selected = context(ui, &card, inbox, needs::draft_dwarf(draft, &self.requests));
            history(ui, &card, inbox);
            let text = self
                .edits
                .entry(draft.id.clone())
                .or_insert_with(|| draft.text.clone());
            let edited = message_box(ui, &card, inbox, text, editing);
            let mut action = selected.or_else(|| {
                (edited && card.automatic).then(|| DraftAction::Pause(draft.id.clone()))
            });
            if let Some(error) = &draft.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(error) = self.errors.get(&draft.id) {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            match action_row(ui, &card, ready, can_edit, editing) {
                Some(Pressed::Approve) => {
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
                Some(Pressed::Edit) if editing => {
                    self.editing.remove(&draft.id);
                }
                Some(Pressed::Edit) => {
                    self.editing.insert(draft.id.clone());
                    if draft.kind != DraftKind::TaskProposal {
                        // Edit the text that posts, without envelope lines Send would strip.
                        *text = crate::envoy::message::body(text).to_owned();
                    }
                    // An automatic send must not fire mid-edit.
                    if card.automatic {
                        action = Some(DraftAction::Pause(draft.id.clone()));
                    }
                }
                Some(Pressed::Reject) => {
                    action = Some(DraftAction::Reject {
                        id: draft.id.clone(),
                        revision: draft.revision,
                    });
                }
                Some(Pressed::Delete) => {
                    action = Some(DraftAction::DeleteDraft(draft.id.clone()));
                }
                None => {}
            }
            if let Some(next) = self.feedback_section(ui, draft, ready, card.automatic) {
                action = Some(next);
            }
            action
        })
        .inner
    }

    fn feedback_section(
        &mut self,
        ui: &mut Ui,
        draft: &Draft,
        ready: bool,
        automatic: bool,
    ) -> Option<DraftAction> {
        if let Some(feedback) = &draft.feedback {
            ui.strong("Waiting for the Envoy to revise");
            ui.label(format!("Your instruction: {feedback}"));
            ui.small("Saved; delivered when the Envoy is running and ready.");
            return None;
        }
        if let Some(question) = &draft.question {
            ui.strong("The Envoy asks");
            ui.label(question);
        }
        let feedback = self.feedback.entry(draft.id.clone()).or_default();
        let mut action = None;
        // Salted with the revision so a revision that asks a question opens it.
        egui::CollapsingHeader::new("Ask the Envoy to change it…")
            .id_salt(("feedback", &draft.id, draft.revision))
            .default_open(draft.question.is_some() || !feedback.is_empty())
            .show(ui, |ui| {
                let response = ui.add(
                    egui::TextEdit::multiline(feedback)
                        .id_salt(("feedback", &draft.id))
                        .hint_text("Give an instruction or answer the Envoy’s question…")
                        .desired_width(f32::INFINITY)
                        .desired_rows(2),
                );
                if response.changed() && automatic {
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
            });
        action
    }
}

enum HeaderPick {
    Action(DraftAction),
    Expand(bool),
    Clear,
}

/// The tabs, with Needs you and Waiting counts, and the ⋯ menu of pane-wide actions.
fn tab_row(
    ui: &mut Ui,
    selected: Tab,
    counts: [usize; 3],
    can_clear: bool,
    auto_send: bool,
) -> (Option<Tab>, Option<HeaderPick>) {
    let texts = counts.map(|n| n.to_string());
    let tabs: Vec<_> = Tab::ALL
        .iter()
        .zip(counts)
        .zip(&texts)
        .map(|((tab, n), text)| {
            let shown = *tab != Tab::History && n > 0;
            (tab.label(), shown.then_some(text.as_str()))
        })
        .collect();
    let mut pick = None;
    let clicked = ui
        .horizontal(|ui| {
            let clicked = kit::tabs(ui, &tabs, selected as usize);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let more = kit::icon_button(icons::DOTS)
                    .show(ui)
                    .on_hover_text("Envoy actions");
                egui::Popup::menu(&more)
                    .align(egui::RectAlign::BOTTOM_END)
                    .frame(kit::popover_frame(ui.ctx()))
                    .width(240.0)
                    .show(|ui| {
                        let live = selected != Tab::History;
                        pick = envoy_menu(ui, live, can_clear, auto_send);
                    });
            });
            clicked
        })
        .inner;
    (clicked.map(|i| Tab::ALL[i]), pick)
}

/// The ⋯ menu's rows; Pick up and Clear need a deliberate pointer click.
fn envoy_menu(ui: &mut Ui, live: bool, can_clear: bool, auto_send: bool) -> Option<HeaderPick> {
    let mut pick = None;
    if deliberate_click(
        &menu_item(ui, "Pick up open threads", true).on_hover_text(
            "Add existing Slack thread subscriptions that the Envoy is not tracking",
        ),
    ) {
        pick = Some(HeaderPick::Action(DraftAction::Adopt));
    }
    for (label, open) in [("Expand all", true), ("Collapse all", false)] {
        if menu_item(ui, label, true).clicked() {
            pick = Some(HeaderPick::Expand(open));
        }
    }
    if menu_item(ui, "Hide handled items", live)
        .on_hover_text(
            "Hide handled items without stopping reply watches. Pending drafts stay; requests return when something changes.",
        )
        .clicked()
    {
        pick = Some(HeaderPick::Action(DraftAction::ClearHandled));
    }
    if menu_item(ui, "Turn off auto-send", auto_send)
        .on_hover_text("Turns off the ruling, automatic factual answers, dwarves' automatic asks and fact-finders; running fact-finders stop.")
        .on_disabled_hover_text("Auto-send is off")
        .clicked()
    {
        pick = Some(HeaderPick::Action(DraftAction::TurnOffAutoReply));
    }
    if deliberate_click(
        &menu_item(ui, "Clear this tab…", can_clear)
            .on_hover_text("Delete the selected items on this tab after confirmation. Ledger writes in progress and requests with drafts on another tab stay. Automatic-send records are kept."),
    ) {
        pick = Some(HeaderPick::Clear);
    }
    pick
}

fn menu_item(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        kit::row(
            ui,
            kit::Row {
                title: label,
                subtitle: None,
                selected: false,
                hovered: false,
                height: crate::ui::tokens::height::MD,
            },
            |_| {},
            |_| {},
        )
    })
    .inner
}

/// Exclude Ledger writes in flight and requests whose deletion would cascade outside `items`.
fn clearable(items: &PanelItems, drafts: &[Draft]) -> PanelItems {
    let mut items = items.clone();
    items.drafts.retain(|id| {
        !drafts.iter().any(|d| {
            d.id == *id && d.kind == DraftKind::LedgerProposal && d.status == DraftStatus::Approved
        })
    });
    items.requests.retain(|id| {
        drafts
            .iter()
            .filter(|d| d.request.as_ref().is_some_and(|link| link.id == *id))
            .all(|d| items.drafts.contains(&d.id))
    });
    items
}

/// A reserved send shows as its draft while the draft exists.
fn record_tab(record: &auto_reply::Record, drafts: &[Draft]) -> Option<Tab> {
    if record.status != auto_reply::Status::Reserved {
        Some(Tab::History)
    } else if drafts.iter().any(|d| d.id == record.draft_id) {
        None
    } else {
        Some(Tab::Waiting)
    }
}

fn auto_send_record(ui: &mut Ui, record: &auto_reply::Record) {
    ui.group(|ui| {
        ui.strong(format!(
            "To {} · {}",
            record.asker_name, record.conversation
        ));
        use auto_reply::Status;
        let status = match record.status {
            Status::Sent => "Sent",
            Status::DryRun => "Would have sent · dry run",
            Status::Reserved => "Scheduled or awaiting delivery confirmation",
            Status::Failed => "Failed · delivery unconfirmed · will not retry",
            Status::Cancelled => "Cancelled · not sent automatically",
            Status::Refused => "Refused · secret-shaped value · no text retained",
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
            ui.monospace(format!("{:?}: {}", source.kind, source.reference));
        }
        if !record.thread_link.is_empty() {
            let link = &record.thread_link;
            let kind = approval::link_kind(Some(link));
            ui.hyperlink_to(approval::thread_link_text(kind), link);
        }
        if let Some(time) = local_time(record.updated_ms) {
            ui.weak(time);
        }
    });
}

/// The card frame of the draft `open_draft` picked.
fn selected_frame(ui: &Ui) -> egui::Frame {
    egui::Frame::group(ui.style())
        .stroke(egui::Stroke::new(2.0, ui.visuals().selection.stroke.color))
        .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.25))
}

/// Widest an approval card draws, so message lines stay readable.
const CARD_WIDTH: f32 = 680.0;
const FIELD_LABEL_WIDTH: f32 = 84.0;
const SHOWN_THREAD_MESSAGES: usize = 10;

/// What one pending card is about, worked out once per frame.
struct Card<'a> {
    draft: &'a Draft,
    /// The message it answers, when still in the inbox.
    anchor: Option<&'a InboundEvent>,
    channel_kind: &'a str,
    agent: bool,
    automatic: bool,
    dry_run: bool,
}

enum Pressed {
    Approve,
    Edit,
    Reject,
    Delete,
}

fn card_header(ui: &mut Ui, card: &Card, inbox: &Inbox) {
    let draft = card.draft;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            timestamps::age(ui, Some(draft.created_ms), Some(draft.updated_ms));
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let title = approval::draft_title(draft, inbox);
                ui.add(egui::Label::new(egui::RichText::new(title).strong()).truncate());
            });
        });
    });
    let place = draft
        .destination()
        .map(|c| approval::place(card.channel_kind, c));
    if place.is_some() || !card.channel_kind.is_empty() {
        ui.horizontal_wrapped(|ui| {
            let (badge, color) = approval::source_badge(card.channel_kind, ui.visuals().dark_mode);
            widgets::state_pill(ui, color, badge);
            if let Some(place) = place {
                ui.weak(place);
            }
        });
    }
}

/// A weak fixed-width label beside a value that wraps.
fn field(ui: &mut Ui, label: &str, value: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(FIELD_LABEL_WIDTH, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.set_min_width(FIELD_LABEL_WIDTH);
                ui.weak(label);
            },
        );
        ui.vertical(value);
    });
}

fn recipient_fields(ui: &mut Ui, draft: &Draft, inbox: &Inbox) {
    // The requester has a navigable link in the context above the message preview.
    for (label, value) in approval::recipient_lines(draft, inbox)
        .into_iter()
        .filter(|(label, _)| label != "Asked by")
    {
        field(ui, &label, |ui| {
            ui.add(egui::Label::new(value).wrap());
        });
    }
}

fn context(
    ui: &mut Ui,
    card: &Card,
    inbox: &Inbox,
    requester: Option<(String, String)>,
) -> Option<DraftAction> {
    let mut selected = None;
    if let Some(proposer) = &card.draft.proposer {
        field(ui, "Proposed by", |ui| {
            if ui
                .link(&proposer.requester.label)
                .on_hover_text("Open proposing dwarf")
                .clicked()
            {
                selected = Some(DraftAction::OpenProposer(crate::model::NodeId::terminal(
                    proposer.requester.handle(),
                )));
            }
        });
        if let Some(url) = &proposer.url {
            field(ui, "URL", |ui| {
                ui.hyperlink_to(url, url);
            });
        }
    }
    if card.draft.proposer.is_none()
        && card.draft.request.is_some()
        && let Some((id, label)) = requester
    {
        field(ui, "Asked by", |ui| {
            if ui.link(label).clicked() {
                selected = Some(DraftAction::OpenDwarf(id));
            }
        });
    }
    let (draft, anchor) = (card.draft, card.anchor);
    widgets::section_label(ui, "What this is about");
    if draft.kind == DraftKind::TaskProposal {
        // Outside the task box: From and Subject don't go to the King.
        recipient_fields(ui, draft, inbox);
    }
    let link = draft.request.as_ref();
    if let Some(link) = link.filter(|l| !l.agent) {
        field(ui, "Asked by", |ui| {
            ui.strong(&link.requester);
        });
    }
    let mut why: Vec<_> = [link.map(|l| l.why.as_str()), Some(draft.rationale.as_str())]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .collect();
    why.dedup();
    if !why.is_empty() {
        field(ui, "Why", |ui| {
            ui.add(egui::Label::new(why.join("\n")).wrap());
        });
    }
    match (draft.kind, anchor) {
        (DraftKind::Reply | DraftKind::Outgoing, Some(event)) => field(ui, "Thread", |ui| {
            let first_line: String = event
                .text
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            ui.add(egui::Label::new(format!("{}: {first_line}", event.user_name)).truncate())
                .on_hover_text(&event.text);
            web_link(
                ui,
                approval::link_text(card.channel_kind),
                event.permalink.as_deref().or(draft.slack_link.as_deref()),
            );
        }),
        (DraftKind::Reply, None) => field(ui, "Thread", |ui| {
            ui.weak("Original message is no longer in the inbox.");
            source_link(ui, card.channel_kind, draft.slack_link.as_deref());
        }),
        _ => {}
    }
    if let Some(quote) = link.and_then(|l| l.karl_asked.as_deref()) {
        field(ui, "Instruction", |ui| instruction(ui, Some(quote)));
    }
    if let Some(repo) = &draft.repo {
        field(ui, "Repository", |ui| {
            ui.label(repo);
        });
    }
    if matches!(
        draft.kind,
        DraftKind::TaskProposal | DraftKind::LedgerProposal
    ) && draft
        .slack_link
        .as_deref()
        .is_some_and(crate::notify::agent::is_web_url)
    {
        field(ui, "Source", |ui| {
            source_link(ui, card.channel_kind, draft.slack_link.as_deref())
        });
    }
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
    if let Some(at) = draft.auto_at_ms {
        let remaining = (at - crate::control::server::now_ms()).max(0);
        let signature = draft
            .automatic_attribution()
            .unwrap_or(Attribution::Automatic)
            .named_footer(draft.signer());
        ui.label(format!(
            "Sending automatically in {}s · signed {}",
            (remaining + 999) / 1000,
            plain_footer(&signature)
        ));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    selected
}

/// Inbox messages of the draft's thread, else the anchor's, oldest first, without the anchor.
fn thread_events(draft: &Draft, inbox: &Inbox, anchor: Option<&InboundEvent>) -> Vec<InboundEvent> {
    let root = draft
        .thread_ts
        .as_deref()
        .or(anchor.map(|e| e.thread_ts.as_deref().unwrap_or(&e.ts)));
    let (Some(conversation), Some(root)) = (draft.destination(), root) else {
        return Vec::new();
    };
    let mut events = inbox.thread_at(conversation, root);
    events.retain(|e| anchor.is_none_or(|a| a.conversation != e.conversation || a.ts != e.ts));
    events
}

fn history(ui: &mut Ui, card: &Card, inbox: &Inbox) {
    let (draft, anchor) = (card.draft, card.anchor);
    let events = thread_events(draft, inbox, anchor);
    if !events.is_empty() {
        let n = events.len();
        let s = if n == 1 { "" } else { "s" };
        egui::CollapsingHeader::new(format!("In this thread · {n} other message{s}"))
            .id_salt(("thread", &draft.id))
            .default_open(false)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Only messages the Envoy received; yours aren't listed.");
                    let link = [events.first(), anchor]
                        .into_iter()
                        .flatten()
                        .find_map(|e| e.permalink.as_deref())
                        .or(draft.slack_link.as_deref());
                    web_link(ui, approval::thread_link_text(card.channel_kind), link);
                });
                let hidden = events.len().saturating_sub(SHOWN_THREAD_MESSAGES);
                if hidden > 0 {
                    ui.weak(format!("{hidden} earlier not shown"));
                }
                for event in &events[hidden..] {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(&event.user_name);
                        if let Some(time) = slack_ms(&event.ts).and_then(local_time) {
                            ui.label(egui::RichText::new(time).small().weak());
                        }
                    });
                    ui.add(egui::Label::new(&event.text).wrap());
                    ui.add_space(4.0);
                }
            });
    }
    if let Some(link) = draft.request.as_ref().filter(|r| !r.agent) {
        egui::CollapsingHeader::new(format!("{}'s original ask", link.requester))
            .id_salt(("ask", &draft.id))
            .default_open(false)
            .show(ui, |ui| {
                ui.add(egui::Label::new(&link.original_ask).wrap());
            });
    }
    revision_history(ui, draft);
}

/// A posted footer as the reader sees it: no mrkdwn italics, entities decoded.
fn plain_footer(footer: &str) -> String {
    footer
        .trim_matches('_')
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The accent-framed draft as approving it delivers it; returns whether the editor changed it.
fn message_box(ui: &mut Ui, card: &Card, inbox: &Inbox, text: &mut String, editing: bool) -> bool {
    let draft = card.draft;
    let caption = match draft.kind {
        DraftKind::TaskProposal => "Task for the King",
        DraftKind::LedgerProposal => "Entry to be saved",
        _ => "Message to be sent",
    };
    let mode = match draft.kind {
        // The footer says what happens to a task, dry run included.
        DraftKind::TaskProposal => None,
        _ if card.agent && card.dry_run => Some("Agent request · verbatim · dry run".to_owned()),
        _ if card.agent => Some("Agent request · verbatim".into()),
        _ if card.dry_run => Some("Dry run · record only".into()),
        DraftKind::LedgerProposal => Some("Saves to the Ledger".into()),
        _ => approval::send_mode(card.channel_kind),
    };
    let mut edited = false;
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(egui::Stroke::new(1.5, crate::ui::tokens::of(ui).p.accent))
        .corner_radius(6.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::section_label(ui, caption);
                if let Some(mode) = mode {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(mode).small().weak());
                    });
                }
            });
            if draft.kind != DraftKind::TaskProposal {
                recipient_fields(ui, draft, inbox);
            }
            ui.add_space(4.0);
            if let Some(proposal) = &draft.ledger {
                ledger_details(ui, proposal);
                footer(ui, crate::envoy::ledger::provenance(draft, None));
                return;
            }
            if editing {
                // Text boxes default to extreme_bg_color, this box's own fill.
                let response = ui.add(
                    egui::TextEdit::multiline(text)
                        .id_salt(("body", &draft.id))
                        .background_color(ui.visuals().window_fill)
                        .desired_width(f32::INFINITY)
                        .desired_rows(4),
                );
                widgets::focus_ring(ui, &response);
                edited = response.changed();
            } else {
                let body = match draft.kind {
                    DraftKind::TaskProposal => text.as_str(),
                    _ if card.agent => draft.sent_body(),
                    _ => crate::envoy::message::body(text),
                };
                ui.add(egui::Label::new(body).selectable(true).wrap());
            }
            ui.add_space(4.0);
            footer(
                ui,
                match (draft.kind, card.dry_run) {
                    (DraftKind::TaskProposal, true) => {
                        "Dry run: this records the task without sending it to the King.".into()
                    }
                    (DraftKind::TaskProposal, false) => {
                        "The King will start the dwarf for this task.".into()
                    }
                    // Send edits first, clearing automatic approval, so the Approved footer posts.
                    _ => plain_footer(&Attribution::Approved.named_footer(draft.signer())),
                },
            );
        });
    edited
}

fn footer(ui: &mut Ui, text: String) {
    ui.add(egui::Label::new(egui::RichText::new(text).small().italics().weak()).wrap());
}

fn action_row(
    ui: &mut Ui,
    card: &Card,
    ready: bool,
    can_edit: bool,
    editing: bool,
) -> Option<Pressed> {
    let draft = card.draft;
    let approve = match (draft.kind, approval::send_to(draft, card.anchor)) {
        (DraftKind::TaskProposal, _) => "Give to the King".to_owned(),
        (DraftKind::LedgerProposal, _) => "Approve Ledger entry".into(),
        (_, Some(name)) => format!("Send to {name}"),
        (_, None) => "Send".into(),
    };
    let mut pressed = None;
    ui.horizontal_wrapped(|ui| {
        let enabled = ready && draft.feedback.is_none() && !draft.ledger_edit_applied;
        // Keyboard activation must never authorize an outbound message.
        let response = ui
            .add_enabled(enabled, widgets::primary_button(ui, enabled, &approve))
            .on_hover_text(match draft.kind {
                DraftKind::TaskProposal => "Ask the King to start a dwarf for this task",
                DraftKind::LedgerProposal => {
                    "Write the displayed entry to the Ledger (record only in dry run)"
                }
                _ => "Send this message to the displayed destination",
            });
        if deliberate_click(&response) {
            pressed = Some(Pressed::Approve);
        }
        if draft.kind != DraftKind::LedgerProposal {
            let response = ui
                .add_enabled(
                    can_edit,
                    egui::Button::new(if editing { "Done" } else { "Edit" }),
                )
                .on_hover_text(if card.automatic {
                    "Editing cancels the automatic send"
                } else if editing {
                    "Show the message as it will be sent"
                } else {
                    "Change the message before sending"
                })
                .on_disabled_hover_text(if card.agent {
                    "Agent requests are sent verbatim"
                } else {
                    "Waiting for the Envoy to revise"
                });
            if response.clicked() {
                pressed = Some(Pressed::Edit);
            }
        }
        let response = ui
            .add_enabled(
                ready,
                egui::Button::new(match draft.kind {
                    DraftKind::LedgerProposal => "Reject",
                    DraftKind::TaskProposal => "Don't",
                    _ => "Don't send",
                }),
            )
            .on_hover_text(match draft.kind {
                DraftKind::LedgerProposal => "Reject this proposal without writing to the Ledger",
                DraftKind::TaskProposal => "Keep this task from being sent to the King",
                _ => "Do not send this message; cancel any scheduled send",
            });
        if deliberate_click(&response) {
            pressed = Some(Pressed::Reject);
        }
        let hint = if draft.kind == DraftKind::TaskProposal {
            "Permanently delete this task proposal"
        } else {
            "Permanently delete this draft and cancel any scheduled send"
        };
        if delete_at_right(ui, ready, hint) {
            pressed = Some(Pressed::Delete);
        }
    });
    pressed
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
        return "Draft ready · see its draft card".into();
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
    format!("{who} · {destination} · {}", draft_state(draft))
}

fn draft_state(draft: &Draft) -> &'static str {
    match draft.status {
        DraftStatus::Pending if draft.feedback.is_some() => "Revising",
        DraftStatus::Pending if draft.auto_at_ms.is_some() => "Sending automatically",
        DraftStatus::Pending if !draft.awaits_user() => "Checking auto-send",
        status => status_label(status),
    }
}

fn request_actions(
    ui: &mut Ui,
    request: &crate::envoy::requests::Request,
    live: bool,
    ready: bool,
) -> Option<DraftAction> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        if live {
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
                    .on_hover_text("Keep this thread on Waiting without assigning a dwarf")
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
                        let link = previous.slack_link.as_deref();
                        source_link(ui, approval::link_kind(link), link);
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

fn decided_card(
    ui: &mut Ui,
    draft: &Draft,
    inbox: &Inbox,
    show_time: bool,
    requester: Option<(String, String)>,
) -> Option<DraftAction> {
    let mut selected = None;
    let title = format!("{} · {}", status_label(draft.status), draft.id);
    if show_time {
        header(ui, title, Some(draft.created_ms), Some(draft.updated_ms));
    } else {
        ui.strong(title);
    }
    if let Some((id, label)) = requester {
        ui.horizontal(|ui| {
            ui.weak("Asked by");
            if ui.link(label).clicked() {
                selected = Some(DraftAction::OpenDwarf(id));
            }
        });
    } else if let Some(link) = &draft.request {
        ui.strong(format!("Asked by {}", link.requester));
    }
    if let Some(link) = &draft.request {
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
    selected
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

fn request_live(request: &crate::envoy::requests::Request, dismissed: &BTreeSet<String>) -> bool {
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
    view: &View,
    errors: &HashMap<String, String>,
    expansion: &mut HashMap<String, ItemExpansion>,
) -> Option<DraftAction> {
    let mut action = None;
    egui::CollapsingHeader::new("Waiting for the Envoy")
        .id_salt("envoy_recent_messages")
        .open(view.expand_all)
        .default_open(false)
        .show(ui, |ui| {
            for event in view.events().rev() {
                action = message_card(
                    ui,
                    view,
                    event,
                    errors,
                    expansion,
                    "Not yet passed to the Envoy",
                )
                .or(action.take());
            }
        });
    action
}

fn message_card(
    ui: &mut Ui,
    view: &View,
    event: &InboundEvent,
    errors: &HashMap<String, String>,
    expansion: &mut HashMap<String, ItemExpansion>,
    status: &str,
) -> Option<DraftAction> {
    let summary = format!("{} · {} · {status}", event.user_name, event.conversation);
    if !item_header(
        ui,
        expansion,
        format!("event:{}", event.id()),
        &summary,
        (slack_ms(&event.ts), None),
        false,
        view.expand_all,
    ) {
        return None;
    }
    let mut action = None;
    let first_line: String = event
        .text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    ui.label(first_line);
    source_link(ui, &event.channel_kind, event.permalink.as_deref());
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
                .on_hover_text("Hide this message")
                .clicked()
            {
                action = Some(DraftAction::DismissEvent(event.id()));
            }
            ui.add_space(12.0);
            if delete_button(ui, view.ready, "Permanently delete this message") {
                action = Some(DraftAction::DeleteEvent(event.id()));
            }
        });
    });
    ui.separator();
    action
}

const DELETE: &str = "Delete";

fn delete_button(ui: &mut Ui, ready: bool, hint: &str) -> bool {
    deliberate_click(
        &ui.add_enabled(ready, egui::Button::new(DELETE))
            .on_hover_text(hint),
    )
}

/// `delete_button` at the right end of a wrapping row while it fits there, else on the next row.
fn delete_at_right(ui: &mut Ui, ready: bool, hint: &str) -> bool {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let width = ui.fonts_mut(|f| {
        f.layout_no_wrap(DELETE.into(), font, egui::Color32::PLACEHOLDER)
            .size()
            .x
    }) + 2.0 * ui.spacing().button_padding.x;
    if ui.available_size_before_wrap().x >= width {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            delete_button(ui, ready, hint)
        })
        .inner
    } else {
        delete_button(ui, ready, hint)
    }
}

fn request_status_label(status: crate::envoy::requests::Status) -> &'static str {
    use crate::envoy::requests::Status;
    match status {
        Status::Queued => "Waiting for the Envoy",
        Status::Drafted => "Draft ready",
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
    // Decided cards redraw every frame; only a reply looks up its event.
    let kind = approval::channel_kind(draft, None);
    if draft.kind == DraftKind::LedgerProposal {
        ui.strong("Ledger proposal");
        source_link(ui, kind, draft.slack_link.as_deref());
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
        source_link(ui, kind, draft.slack_link.as_deref());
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
        if let Some(event) = approval::anchor(draft, inbox) {
            ui.label(format!(
                "{} ({}): {}",
                event.user_name, event.user, event.text
            ));
            source_link(
                ui,
                &event.channel_kind,
                event.permalink.as_deref().or(draft.slack_link.as_deref()),
            );
        } else {
            ui.weak("Original message is no longer in the inbox.");
            ui.label(format!("In reply to {}", target.ts));
            source_link(ui, kind, draft.slack_link.as_deref());
        }
    } else {
        ui.strong("Task for the King");
        if let Some(repo) = &draft.repo {
            ui.label(format!("Repository: {repo}"));
        }
        source_link(ui, kind, draft.slack_link.as_deref());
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

fn source_link(ui: &mut Ui, channel_kind: &str, link: Option<&str>) {
    web_link(ui, approval::link_text(channel_kind), link);
}

/// A hyperlink to `link`, drawn only for a web URL.
fn web_link(ui: &mut Ui, text: &str, link: Option<&str>) -> Option<egui::Response> {
    let link = link.filter(|s| crate::notify::agent::is_web_url(s))?;
    Some(ui.hyperlink_to(text, link))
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
    use crate::envoy::drafts::{ReplyTo, RequestLink};
    use crate::envoy::requests::attention::needs_attention as request_needs_attention;
    use crate::ui::test_util::{click_label, text_center};

    #[test]
    fn dismissed_drafts_and_requests_leave_needs_you_without_resolving() {
        let dir = tempfile::tempdir().unwrap();
        let mut hidden = crate::attention::dismissals::Dismissals::default();
        let mut draft = Draft::reply(
            ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            None,
            "Reply".into(),
            "Why".into(),
            1,
        );
        let request = crate::envoy::requests::attention::fixture("request");
        let file = dir.path().join(crate::attention::dismissals::FILE);
        hidden.dismiss(&file, &needs::draft_item(&draft)).unwrap();
        hidden
            .dismiss(&file, &needs::request_item(&request))
            .unwrap();
        let mut panel = DraftsPanel::default();
        panel.set_needs_dismissals(hidden);
        assert_eq!(panel.draft_tab(&draft), Tab::Waiting);
        assert_eq!(panel.request_tab(&request, &HashSet::new()), Tab::Waiting);
        assert_eq!(draft.status, DraftStatus::Pending);
        draft.revision += 1;
        assert_eq!(panel.draft_tab(&draft), Tab::NeedsYou);
    }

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
        assert!(h.visible("Ledger entry"));
        assert!(h.visible("Folder: stronghold · Title: Release ownership"));
        assert!(h.visible("Edit existing entry: stronghold/release-ownership.md"));
        assert!(!h.visible("Folder: stronghold · Type: finding"));
        assert!(h.visible("Find:\nCasey owns reviews."));
        assert!(
            h.visible("New content:\nAvery owns reviews.\nContact Avery in the release channel.")
        );
        assert!(h.visible("Confirmed by Avery."));
        assert!(h.visible("Open in Slack"));
        assert!(!h.has_send_button());
        assert!(
            !h.visible("Edit"),
            "Ledger proposals change only through feedback"
        );
        assert_eq!(
            h.click("Approve Ledger entry"),
            Some(DraftAction::ApproveLedger {
                id: "ledger-fixture".into(),
                revision: 4
            })
        );
        h.drafts[0].feedback = Some("Check the owner".into());
        h.click("Waiting");
        assert!(h.click("Approve Ledger entry").is_none());
        h.drafts[0].feedback = None;
        h.click("Needs you");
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
        h.click("History");
        assert!(h.visible("Sending · ledger-fixture"));
        let tabs = h.panel.classify(&h.drafts, &h.inbox);
        assert!(
            clearable(&tabs[Tab::History as usize], &h.drafts)
                .drafts
                .is_empty()
        );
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
    fn quiet_requests_wait_collapsed_and_remember_individual_choices() {
        let mut h = Harness::new(vec![reply()]);
        let requests: Vec<_> = (0..10)
            .map(|i| watching_request(&format!("request-{i}")))
            .collect();
        h.panel.set_requests(&requests);
        assert!(h.visible("Send"));
        assert!(!h.visible("Stop watching"));
        assert!(h.visible("10 waiting"));
        h.click("Waiting");
        assert!(
            h.visible("Sent requests stay here so the Envoy can route replies to their dwarf.")
        );
        assert_eq!(h.panel.expansion.values().filter(|s| !s.open).count(), 10);
        let header = format!("▸ {}", request_summary(&requests[0]));
        assert!(h.click(&header).is_none());
        assert!(h.visible("Stop watching"));
        h.click("History");
        h.panel.open();
        h.click("Waiting");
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
        h.click("Waiting");
        h.menu("Expand all");
        assert!(h.visible("Incoming fixture"));
        assert!(h.visible("Stop watching"));
        h.menu("Collapse all");
        assert!(!h.visible("Stop watching"));
        h.click("Waiting for the Envoy");
        assert!(!h.visible("Incoming fixture"));
        h.click("Needs you");
        h.menu("Collapse all");
        assert!(!h.has_send_button());
        assert!(h.panel.expansion.values().all(|s| !s.open));
        h.menu("Expand all");
        assert_eq!(
            h.click("Send"),
            Some(DraftAction::Approve {
                id: "envoy-draft-1".into(),
                revision: 0,
                text: "Edited reply".into()
            })
        );
        h.menu("Collapse all");
        h.panel.open_draft("envoy-draft-1");
        assert!(h.visible("Selected draft"));
        assert!(h.visible("Send"));
    }

    #[test]
    fn new_attention_opens_a_previously_quiet_request() {
        let mut h = Harness::new(vec![]);
        let mut request = watching_request("request-1");
        h.panel.set_requests(&[request.clone()]);
        h.click("Waiting");
        assert!(!h.visible("Stop watching"));
        request.requester = None;
        h.panel.set_requests(&[request]);
        h.click("Needs you");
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
        h.menu("Collapse all");
        assert!(h.visible(label));
        h.drafts[0].status = DraftStatus::Failed;
        assert!(h.visible(label));
        h.drafts[0].status = DraftStatus::Sent;
        h.click("History");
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
        h.click("Waiting");
        h.click("Waiting for the Envoy");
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
            (Status::Drafted, "Draft ready"),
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
            if !matches!(status, DraftStatus::Pending | DraftStatus::Failed) {
                h.click("History");
            }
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
        assert!(h.menu("Clear this tab…").is_none());
        assert!(h.visible("Delete 1 item?"));
        assert!(h.click("Cancel").is_none());
        assert!(!h.visible("Yes, clear"));
        h.menu("Clear this tab…");
        let mut later = reply();
        later.id = "later".into();
        h.drafts.push(later);
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems {
                requests: vec![],
                drafts: vec!["envoy-draft-1".into()],
                events: vec![]
            }))
        );
        h.click("Waiting");
        h.menu("Clear this tab…");
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems {
                requests: vec![],
                drafts: vec![],
                events: vec![event.id()]
            }))
        );
        h.click("History");
        h.menu("Clear this tab…");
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
    fn dwarf_task_card_shows_provenance_and_links_to_its_node() {
        let mut draft = Draft::proposal(
            "Repair fixture".into(),
            Some("myrstack".into()),
            "Outside my lane".into(),
            String::new(),
            0,
        );
        draft.id = "envoy-draft-proposal".into();
        draft.slack_link = None;
        let mut who = crate::envoy::requests::Requester::from_origin(crate::review::mark::Origin {
            terminal_handle: Some("term_petition".into()),
            ..Default::default()
        })
        .unwrap();
        who.label = "Sir Petition".into();
        draft.proposer = Some(crate::envoy::drafts::TaskProposer {
            requester: who,
            url: Some("https://example.org/issue/1".into()),
        });
        for width in [390.0, 1000.0] {
            let mut h = Harness::card(draft.clone(), Inbox::default(), width);
            for label in [
                "Sir Petition",
                "Repair fixture",
                "myrstack",
                "Outside my lane",
                "https://example.org/issue/1",
            ] {
                assert!(h.visible(label), "{width}: {label}");
            }
            assert_eq!(
                h.click("Sir Petition"),
                Some(DraftAction::OpenProposer(crate::model::NodeId::terminal(
                    "term_petition"
                )))
            );
        }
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

    fn binding_request(id: &str) -> crate::envoy::requests::Request {
        use crate::envoy::requests::{BindingPreview, BindingProposal, Thread};
        let mut request = watching_request(id);
        request.binding_proposal = Some(BindingProposal {
            id: 1,
            requester: request.requester.clone().unwrap(),
            reason: "Review belongs here".into(),
            preview: BindingPreview {
                thread: Thread {
                    conversation: "C123".into(),
                    ts: "1.000001".into(),
                },
                first_line: "Root context".into(),
                slack_link: String::new(),
            },
        });
        request
    }

    #[test]
    fn forwarding_moves_a_message_out_of_waiting_without_changing_inbox_reads() {
        let now = crate::control::server::now_ms();
        let event = thread_event("C1", &format!("{}.000000", now / 1000), None);
        let mut inbox = Inbox::default();
        inbox.insert(event.clone());
        let panel = DraftsPanel::default();
        assert_eq!(panel.counts(&panel.classify(&[], &inbox), &[]), [0, 1, 0]);
        let before = inbox.since(None, 2000);
        inbox.mark_forwarded(&[event.id()]);
        let tabs = panel.classify(&[], &inbox);
        assert_eq!(panel.counts(&tabs, &[]), [0, 0, 1]);
        assert_eq!(tabs[Tab::History as usize].events, [event.id()]);
        assert_eq!(inbox.since(None, 2000), before);
        assert_eq!(inbox.thread(&event), [event]);
        assert!(inbox.unforwarded().is_empty());
    }

    #[test]
    fn message_history_cutoff_is_display_only_and_survives_restart() {
        let now = 100 * 86_400_000;
        let cutoff = now - MESSAGE_HISTORY_MS;
        let mut inbox = Inbox::default();
        let mut events = Vec::new();
        for (conversation, at, forwarded) in [
            ("old-waiting", cutoff - 1, false),
            ("new-waiting", now, false),
            ("old-forwarded", cutoff - 1, true),
            ("edge-forwarded", cutoff, true),
            ("recent-forwarded", now, true),
            ("future-forwarded", now + 1, true),
        ] {
            let event = thread_event(
                conversation,
                &format!("{}.{:06}", at / 1000, at % 1000 * 1000),
                None,
            );
            inbox.insert(event.clone());
            if forwarded {
                inbox.mark_forwarded(&[event.id()]);
            }
            events.push(event);
        }
        let panel = DraftsPanel::default();
        let saved = serde_json::to_value(&inbox).unwrap();
        let tabs = panel.classify_at(&[], &inbox, now);
        assert_eq!(
            tabs[Tab::Waiting as usize].events,
            [events[0].id(), events[1].id()]
        );
        assert_eq!(
            tabs[Tab::History as usize].events,
            [events[3].id(), events[4].id(), events[5].id()]
        );
        assert_eq!(panel.counts(&tabs, &[]), [0, 2, 3]);
        assert_eq!(serde_json::to_value(&inbox).unwrap(), saved);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("inbox.json");
        inbox.save(&path).unwrap();
        let mut restarted = Inbox::load(&path).unwrap();
        assert_eq!(panel.classify_at(&[], &restarted, now), tabs);
        assert_eq!(restarted.unforwarded(), inbox.unforwarded());
        assert_eq!(restarted.since(None, 2000), inbox.since(None, 2000));
        for event in &events {
            assert_eq!(restarted.thread(event), inbox.thread(event));
            assert!(
                !restarted.insert(event.clone()),
                "even aged-out messages stay deduplicated"
            );
        }
        let later = panel.classify_at(&[], &restarted, now + 1);
        assert_eq!(panel.counts(&later, &[]), [0, 2, 2]);
        restarted.resolve([events[0].id(), events[4].id()]);
        assert_eq!(
            panel.counts(&panel.classify_at(&[], &restarted, now), &[]),
            [0, 1, 2]
        );
    }

    #[test]
    fn two_thousand_forwarded_messages_leave_only_two_open_requests_waiting() {
        let now = crate::control::server::now_ms();
        let mut inbox = Inbox::default();
        for n in 0..2000 {
            let event = thread_event("C1", &format!("{}.000000", now / 1000 - 2000 + n), None);
            inbox.insert(event.clone());
            inbox.mark_forwarded(&[event.id()]);
        }
        let mut panel = DraftsPanel::default();
        panel.set_requests(&[watching_request("one"), watching_request("two")]);
        assert_eq!(
            panel.counts(&panel.classify(&[], &inbox), &[]),
            [0, 2, 2000]
        );
    }

    #[test]
    fn message_tabs_render_and_clear_only_their_classified_events() {
        let now = crate::control::server::now_ms() / 1000;
        let pending = thread_event("C1", "1.000001", None);
        let forwarded = thread_event("C1", &format!("{now}.000000"), None);
        let expired = thread_event("C1", "2.000001", None);
        let mut h = Harness::new(vec![]);
        for event in [&pending, &forwarded, &expired] {
            h.inbox.insert(event.clone());
        }
        h.inbox.mark_forwarded(&[forwarded.id(), expired.id()]);
        h.click("Waiting");
        h.menu("Expand all");
        assert!(h.visible(&pending.text));
        assert!(!h.visible(&forwarded.text));
        assert!(!h.visible(&expired.text));
        h.menu("Clear this tab…");
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems {
                events: vec![pending.id()],
                ..Default::default()
            }))
        );
        h.click("History");
        h.menu("Expand all");
        assert!(h.visible(&forwarded.text));
        assert!(!h.visible(&pending.text));
        assert!(!h.visible(&expired.text));
        h.menu("Clear this tab…");
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems {
                events: vec![forwarded.id()],
                ..Default::default()
            }))
        );
    }

    #[test]
    fn clear_confirmation_drops_messages_forwarded_while_it_was_open() {
        let now = crate::control::server::now_ms() / 1000;
        let event = thread_event("C1", &format!("{now}.000000"), None);
        let mut h = Harness::new(vec![]);
        h.inbox.insert(event.clone());
        h.click("Waiting");
        h.menu("Clear this tab…");
        h.inbox.mark_forwarded(&[event.id()]);
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems::default()))
        );
    }

    #[test]
    fn clear_tab_keeps_requests_with_drafts_outside_the_confirmed_selection() {
        use crate::envoy::drafts::RequestLink;
        let mut draft = reply();
        draft.request = Some(RequestLink {
            id: "watching".into(),
            turn_id: 1,
            original_ask: "Review".into(),
            requester: "Build dwarf".into(),
            why: "Release".into(),
            agent: true,
            karl_asked: None,
        });
        let mut panel = DraftsPanel::default();
        panel.set_requests(&[watching_request("watching")]);
        let drafts = [draft];
        let tabs = panel.classify(&drafts, &Inbox::default());
        assert_eq!(tabs[Tab::Waiting as usize].requests, ["watching"]);
        assert!(
            clearable(&tabs[Tab::Waiting as usize], &drafts)
                .requests
                .is_empty()
        );
        let selected = PanelItems {
            requests: vec!["watching".into()],
            drafts: vec![drafts[0].id.clone()],
            events: vec![],
        };
        assert_eq!(clearable(&selected, &drafts), selected);

        // A linked draft can arrive after the clear preview was opened.
        let mut h = Harness::new(vec![]);
        h.panel = panel;
        h.click("Waiting");
        h.menu("Clear this tab…");
        h.drafts = drafts.to_vec();
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems::default()))
        );
    }

    #[test]
    fn each_item_lands_in_exactly_one_tab() {
        use crate::envoy::auto_reply::{Record, Status};
        let draft = |id: &str, change: fn(&mut Draft)| {
            let mut draft = reply();
            draft.id = id.into();
            change(&mut draft);
            draft
        };
        let mut h = Harness::new(vec![
            draft("pending", |_| {}),
            draft("revising", |d| d.feedback = Some("Shorter".into())),
            draft("scheduled", |d| {
                d.automatic = true;
                d.auto_at_ms = Some(i64::MAX);
            }),
            draft("failed", |d| d.status = DraftStatus::Failed),
            draft("hidden-failed", |d| d.status = DraftStatus::Failed),
            draft("decided", |d| d.status = DraftStatus::Sent),
        ]);
        h.panel
            .set_cleanup(&BTreeSet::from(["hidden-failed".into()]));
        h.panel
            .set_requests(&[watching_request("watching"), binding_request("binding")]);
        let event: InboundEvent = serde_json::from_value(serde_json::json!({
            "channel_kind":"slack", "conversation":"C123", "ts":"10.000001",
            "user":"U1", "user_name":"Avery", "text":"Incoming fixture", "kind":"agent_comms"
        }))
        .unwrap();
        h.inbox.insert(event.clone());
        let record = |draft_id: &str, status| Record {
            draft_id: draft_id.into(),
            status,
            ..Default::default()
        };
        let records = [
            record("scheduled", Status::Reserved),
            record("delivering", Status::Reserved),
            record("done", Status::Sent),
        ];
        h.panel.set_auto_replies(&records, true);
        let mut seen: HashMap<String, Vec<Tab>> = HashMap::new();
        let tabs = h.panel.classify(&h.drafts, &h.inbox);
        for (tab, items) in Tab::ALL.into_iter().zip(&tabs) {
            for id in items
                .requests
                .iter()
                .chain(&items.drafts)
                .chain(&items.events)
            {
                seen.entry(id.clone()).or_default().push(tab);
            }
        }
        let event_id = event.id();
        let expected = [
            ("pending", Tab::NeedsYou),
            ("failed", Tab::NeedsYou),
            ("binding", Tab::NeedsYou),
            ("revising", Tab::Waiting),
            ("scheduled", Tab::Waiting),
            ("watching", Tab::Waiting),
            (event_id.as_str(), Tab::Waiting),
            ("hidden-failed", Tab::History),
            ("decided", Tab::History),
        ];
        for (id, tab) in expected {
            assert_eq!(seen.get(id), Some(&vec![tab]), "{id}");
        }
        assert_eq!(seen.len(), expected.len());
        let record_tabs: Vec<_> = records.iter().map(|r| record_tab(r, &h.drafts)).collect();
        assert_eq!(record_tabs, [None, Some(Tab::Waiting), Some(Tab::History)]);
        assert_eq!(h.panel.counts(&tabs, &h.drafts), [3, 5, 3]);
        let pill = needs::collect(
            &needs::NeedsInputs {
                dismissals: &Default::default(),
                drafts: &h.drafts,
                hidden_drafts: &BTreeSet::from(["hidden-failed".into()]),
                requests: &h.panel.requests,
                dismissed_requests: &BTreeSet::new(),
                reports: &[],
                asks: &Default::default(),
                snapshot: &Default::default(),
                gates: Vec::new(),
            },
            0,
        );
        assert_eq!(pill.items.len(), 3, "the pill counts what Needs you lists");
        for (tab, shown, hidden) in [
            ("Needs you", "Failed to send · failed", "Sent · decided"),
            ("History", "Sent · decided", "Failed to send · failed"),
            (
                "History",
                "Failed to send · hidden-failed",
                "Waiting for the Envoy",
            ),
            (
                "Waiting",
                "Waiting for the Envoy",
                "Failed to send · hidden-failed",
            ),
        ] {
            h.click(tab);
            assert!(h.visible(shown), "{tab} shows {shown}");
            assert!(!h.visible(hidden), "{tab} hides {hidden}");
        }
    }

    #[test]
    fn the_pane_opens_on_needs_you_even_when_empty() {
        let mut decided = reply();
        decided.status = DraftStatus::Sent;
        let mut h = Harness::new(vec![decided]);
        h.panel.set_requests(&[watching_request("request-1")]);
        assert!(h.visible("Nothing needs you."));
        assert!(h.visible("Hidden:"));
        assert_eq!(h.panel.tab, Tab::NeedsYou);
        h.click("1 waiting");
        assert_eq!(h.panel.tab, Tab::Waiting);
        h.panel.open();
        assert_eq!(h.panel.tab, Tab::NeedsYou);
        h.click("1 handled");
        assert_eq!(h.panel.tab, Tab::History);
        h.panel.set_requests(&[]);
        h.panel.open();
        assert!(h.visible("1 handled"));
        assert!(!h.visible("0 waiting"));
    }

    #[test]
    fn open_draft_switches_to_the_tab_holding_the_draft() {
        let mut revising = reply();
        revising.feedback = Some("Shorter".into());
        let mut sent = reply();
        sent.status = DraftStatus::Sent;
        for (draft, tab) in [
            (reply(), Tab::NeedsYou),
            (revising, Tab::Waiting),
            (sent, Tab::History),
        ] {
            let mut h = Harness::new(vec![draft]);
            h.panel.open();
            h.panel.open_draft("envoy-draft-1");
            assert!(h.visible("Selected draft"), "{tab:?}");
            assert_eq!(h.panel.tab, tab);
            assert!(!h.panel.scroll_to_draft);
        }
    }

    #[test]
    fn a_draft_paused_on_waiting_is_followed_to_needs_you() {
        let mut draft = reply();
        draft.automatic = true;
        draft.auto_at_ms = Some(i64::MAX);
        let mut h = Harness::new(vec![draft]);
        h.click("Waiting");
        h.menu("Expand all");
        assert_eq!(
            h.click("Edit"),
            Some(DraftAction::Pause("envoy-draft-1".into()))
        );
        h.drafts[0].automatic = false;
        h.drafts[0].auto_at_ms = None;
        h.frame(vec![]);
        assert_eq!(h.panel.tab, Tab::NeedsYou);
        assert!(h.panel.editing.contains("envoy-draft-1"));
        assert!(h.visible("Selected draft"));
    }

    #[test]
    fn tab_changes_arm_the_cooldown() {
        let mut h = Harness::new(vec![reply()]);
        h.click("Waiting");
        h.click("Needs you");
        assert!(h.quick_click("Send").is_none(), "the tab bar arms it");
        let mut decided = reply();
        decided.status = DraftStatus::Sent;
        let mut h = Harness::new(vec![decided]);
        h.click("1 handled");
        assert!(h.quick_click("Delete").is_none(), "the Hidden links arm it");
        assert_eq!(
            h.click("Delete"),
            Some(DraftAction::DeleteDraft("envoy-draft-1".into()))
        );
    }

    #[test]
    fn expand_all_on_history_opens_filtered_email() {
        let mut h = Harness::new(vec![]);
        h.inbox.gmail.filtered = vec![crate::envoy::gmail::FilteredMail {
            message_id: "m1".into(),
            thread_id: "t1".into(),
            from: "news@example.org".into(),
            from_name: "Example News".into(),
            subject: "Digest".into(),
            reason: "mailing list".into(),
            at_ms: 1,
        }];
        h.click("History");
        assert!(!h.visible("No history yet."));
        assert!(!h.visible("Digest"));
        h.menu("Expand all");
        assert!(h.visible("Digest"));
    }

    #[test]
    fn keyboard_activation_of_pick_up_and_clear_menu_rows_does_nothing() {
        for label in ["Pick up open threads", "Clear this tab…"] {
            let mut h = Harness::new(vec![reply()]);
            h.click(&icons::DOTS.to_string());
            let mut reached = false;
            for _ in 0..20 {
                let output = h
                    .frame(vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)])
                    .0;
                let focused = h
                    .ctx
                    .memory(|m| m.focused())
                    .and_then(|id| h.ctx.read_response(id));
                // The popup takes focus too; only a row is at most `height::MD` tall.
                if focused
                    .zip(text_center(&output, label))
                    .is_some_and(|(row, at)| {
                        row.rect.contains(at) && row.rect.height() <= crate::ui::tokens::height::MD
                    })
                {
                    reached = true;
                    break;
                }
            }
            assert!(reached, "Tab reaches {label}");
            for pressed in [egui::Key::Enter, egui::Key::Space] {
                let action = h.frame(vec![key(pressed, true), key(pressed, false)]).1;
                assert_eq!(action, None, "{label} by {pressed:?}");
                assert!(
                    h.panel.clear_confirmation.is_none(),
                    "{label} by {pressed:?}"
                );
            }
        }
    }

    #[test]
    fn menu_actions_emit_draft_actions_and_arm_the_cooldown() {
        let mut h = Harness::new(vec![reply()]);
        h.panel.set_auto_replies(&[], true);
        assert_eq!(h.menu("Pick up open threads"), Some(DraftAction::Adopt));
        assert_eq!(
            h.menu("Hide handled items"),
            Some(DraftAction::ClearHandled)
        );
        assert_eq!(
            h.menu("Turn off auto-send"),
            Some(DraftAction::TurnOffAutoReply)
        );
        h.menu("Collapse all");
        assert!(!h.has_send_button());
        h.menu("Expand all");
        assert!(
            h.quick_click("Send").is_none(),
            "a menu pick arms the cooldown"
        );
        h.panel.set_auto_replies(&[], false);
        assert!(h.menu("Turn off auto-send").is_none());
        h.frame(vec![key(egui::Key::Escape, true)]);
        assert!(h.menu("Clear this tab…").is_none());
        assert!(h.visible("Delete 1 item?"));
        assert!(
            h.quick_click("Yes, clear").is_none(),
            "Yes, clear waits out the cooldown"
        );
        assert_eq!(
            h.click("Yes, clear"),
            Some(DraftAction::DeleteItems(PanelItems {
                requests: vec![],
                drafts: vec!["envoy-draft-1".into()],
                events: vec![]
            }))
        );
    }

    struct Harness {
        ctx: egui::Context,
        panel: DraftsPanel,
        drafts: Vec<Draft>,
        inbox: Inbox,
        time: f64,
        size: egui::Vec2,
        /// Draws `drafts[0]` alone through `attention_card` instead of the whole pane.
        card: bool,
    }

    impl Harness {
        fn new(drafts: Vec<Draft>) -> Self {
            Self {
                ctx: egui::Context::default(),
                panel: DraftsPanel::default(),
                drafts,
                inbox: Inbox::default(),
                time: 0.0,
                size: egui::vec2(1000.0, 1000.0),
                card: false,
            }
        }

        fn card(draft: Draft, inbox: Inbox, width: f32) -> Self {
            Self {
                inbox,
                size: egui::vec2(width, 1400.0),
                card: true,
                ..Self::new(vec![draft])
            }
        }

        /// Frames 0.35 s apart, so `click`'s second frame is past the 600 ms cooldown the
        /// previous click armed.
        fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<DraftAction>) {
            self.frame_at(self.time + 0.35, events)
        }

        fn frame_at(
            &mut self,
            time: f64,
            events: Vec<egui::Event>,
        ) -> (egui::FullOutput, Option<DraftAction>) {
            self.time = time;
            let mut action = None;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    action = if self.card {
                        self.panel
                            .attention_card(ui, &self.drafts[0], &self.inbox, true)
                    } else {
                        self.panel.show(ui, &self.drafts, &self.inbox, true, None)
                    }
                },
            );
            output.textures_delta.clear();
            (output, action)
        }

        fn click(&mut self, label: &str) -> Option<DraftAction> {
            self.frame(vec![]);
            let at = text_center(&self.frame(vec![]).0, label)
                .unwrap_or_else(|| panic!("missing {label}"));
            self.frame(vec![egui::Event::PointerMoved(at), press(at, true)]);
            self.frame(vec![press(at, false)]).1
        }

        /// Clicks `label` 0.3 s after the last frame, inside a cooldown that frame armed.
        fn quick_click(&mut self, label: &str) -> Option<DraftAction> {
            let t = self.time;
            let at = text_center(&self.frame_at(t + 0.1, vec![]).0, label)
                .unwrap_or_else(|| panic!("missing {label}"));
            self.frame_at(
                t + 0.2,
                vec![egui::Event::PointerMoved(at), press(at, true)],
            );
            self.frame_at(t + 0.3, vec![press(at, false)]).1
        }

        /// Picks `item` from the ⋯ menu.
        fn menu(&mut self, item: &str) -> Option<DraftAction> {
            self.click(&icons::DOTS.to_string());
            self.click(item)
        }

        fn visible(&mut self, label: &str) -> bool {
            text_center(&self.frame(vec![]).0, label).is_some()
        }

        fn has_send_button(&mut self) -> bool {
            has_send_button(&self.frame(vec![]).0)
        }
    }

    /// Whether a pending card's Send button is drawn, whatever recipient it names.
    fn has_send_button(output: &egui::FullOutput) -> bool {
        crate::ui::test_util::texts(output)
            .iter()
            .any(|t| t == "Send" || t.starts_with("Send to "))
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
        h.click("History");
        h.click("Triage");
        let output = h.frame(vec![]).0;
        let y = |label| text_center(&output, label).unwrap().y;
        assert!(y("event addresses someone else") < y("asks what an alert means"));
        assert!(h.visible("Open in Slack"));
        h.click("Refused (1)");
        assert!(!h.visible("asks what an alert means"));
        assert!(h.visible("event addresses someone else"));
        h.click("Untriaged (0)");
        assert!(h.visible("None match this filter."));
    }

    #[test]
    fn editing_while_auto_reply_verifies_cancels_authority() {
        let pause = Some(DraftAction::Pause("envoy-draft-1".into()));
        for (open, target) in [
            ("Edit", "Visible reply"),
            (
                "Ask the Envoy to change it…",
                "Give an instruction or answer the Envoy’s question…",
            ),
        ] {
            let mut draft = reply();
            draft.auto_reply = Some(crate::envoy::auto_reply::Request {
                verifying: true,
                ..Default::default()
            });
            let mut h = Harness::new(vec![draft]);
            h.click("Waiting");
            h.menu("Expand all");
            let opened = h.click(open);
            assert_eq!(opened.is_some(), open == "Edit", "{open}");
            h.click(target);
            let action = h.frame(vec![egui::Event::Text(" edited".into())]).1;
            assert_eq!(action, pause, "{target}");
        }
        let mut automatic = reply();
        automatic.automatic = true;
        let mut h = Harness::new(vec![automatic]);
        assert_eq!(h.click("Edit"), pause, "automatic but not yet scheduled");
        let mut verified = reply();
        verified.auto_reply = Some(crate::envoy::auto_reply::Request {
            verified: Some(crate::envoy::auto_reply::Verified {
                revision: 0,
                thread: None,
            }),
            ..Default::default()
        });
        let mut h = Harness::new(vec![verified]);
        assert_eq!(h.click("Edit"), pause, "verified but not yet scheduled");
        let mut manual = Harness::new(vec![reply()]);
        assert_eq!(manual.click("Edit"), None);
        assert!(manual.visible("Done"));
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
        h.click("Waiting");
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
        h.click("Needs you");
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
    fn draft_link_scrolls_to_highlight_and_decided_or_missing_targets_are_safe() {
        let drafts: Vec<_> = (0..8)
            .map(|i| {
                let mut draft = reply();
                draft.id = format!("envoy-draft-{i}");
                draft
            })
            .collect();
        let mut h = Harness::new(drafts);
        h.panel.open();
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
        assert_eq!(h.panel.tab, Tab::NeedsYou);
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
        assert!(!h.has_send_button());
        assert!(!h.visible("Give to the King"));
        h.panel.open_draft("envoy-draft-missing");
        assert!(h.visible("This draft is no longer available."));
        assert!(h.panel.highlighted_draft.is_none());
        assert!(!h.panel.scroll_to_draft);
        h.click("Needs you");
        assert!(!h.visible("This draft is no longer available."));
    }

    #[test]
    fn instruction_and_approval_trail_render_on_request_and_history_cards() {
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
        h.click("Waiting");
        h.menu("Expand all");
        assert!(h.visible(&trail));
        h.click("History");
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
        h.click("Waiting");
        h.menu("Expand all");
        assert!(h.visible("Asked by") && h.visible("Build dwarf"));
        assert!(h.visible("C123 · reply in thread"));
        assert!(h.visible("Review abc012def at 12:34"));
        assert!(
            !h.visible("Build dwarf's original ask"),
            "the box already shows it"
        );
        assert!(h.visible("Unblock review\nAvery owns review"));
        assert!(h.visible(&format!(
            "— Build dwarf, {}'s AI agent · approved by {}",
            crate::user::name(),
            crate::user::name()
        )));
        assert_eq!(
            h.click("Don't send"),
            Some(DraftAction::Reject {
                id: "draft-1".into(),
                revision: h.drafts[0].revision
            })
        );
    }

    #[test]
    fn adopted_orphan_needs_you_and_offers_keep_and_close() {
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
        h.click("History");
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
        h.click("Needs you");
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
    fn failed_delivery_needs_you_until_hidden_then_history() {
        let mut h = Harness::new(vec![reply()]);
        assert!(matches!(h.click("Send"), Some(DraftAction::Approve { .. })));
        h.drafts[0].status = DraftStatus::Failed;
        h.drafts[0].error = Some("Network unavailable".into());
        h.panel.result(&h.drafts[0].id, Ok(()));
        assert!(h.visible("Network unavailable"));
        assert!(!h.has_send_button());
        h.panel.open();
        assert!(h.visible("Network unavailable"));
        assert_eq!(
            h.click("Hide"),
            Some(DraftAction::DismissDraft(h.drafts[0].id.clone()))
        );
        h.panel
            .set_cleanup(&BTreeSet::from([h.drafts[0].id.clone()]));
        assert!(!h.visible("Network unavailable"));
        assert!(h.visible("Nothing needs you."));
        h.click("1 handled");
        assert!(h.visible("Network unavailable"));
        h.click("Needs you");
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
        h.click("History");
        assert!(h.visible("Task recorded in dry run; not sent to the King."));
    }

    #[test]
    fn history_lists_newest_first_under_a_heading_per_day() {
        let mut older = reply();
        older.status = DraftStatus::Rejected;
        older.updated_ms = 10;
        let mut h = Harness::new(vec![older.clone()]);
        h.click("History");
        assert!(h.visible("Visible reply"));
        let mut newer = older.clone();
        newer.id = "second".into();
        newer.text = "New decision".into();
        newer.updated_ms = 20;
        h.drafts.push(newer);
        let mut latest = older;
        latest.id = "third".into();
        latest.text = "Latest decision".into();
        latest.updated_ms = crate::control::server::now_ms();
        h.drafts.insert(0, latest);
        let output = h.frame(vec![]).0;
        let y = |label: &str| text_center(&output, label).unwrap().y;
        let older_day = timestamps::day(Some(10)).to_uppercase();
        assert!(y("TODAY") < y("Latest decision"));
        assert!(y("Latest decision") < y(&older_day));
        assert!(y(&older_day) < y("New decision"));
        assert!(y("New decision") < y("Visible reply"));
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
        h.click("Waiting");
        assert!(h.visible("Waiting for the Envoy"));
        assert!(!h.visible("Latest message"));
        assert!(h.menu("Expand all").is_none());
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
        assert!(h.visible("Open in Slack"));
        assert!(!h.has_send_button());
        assert!(!h.visible("Give to the King"));
    }

    #[test]
    fn menu_cleanup_actions_are_persistable() {
        let mut h = Harness::new(vec![]);
        let event: crate::envoy::channel::InboundEvent =
            serde_json::from_value(serde_json::json!({
                "channel_kind":"slack", "conversation":"C123", "ts":"1.000001",
                "user":"U123", "user_name":"Avery", "text":"Queued event", "kind":"agent_comms"
            }))
            .unwrap();
        h.inbox.insert(event.clone());
        h.click("Waiting");
        assert_eq!(
            h.menu("Hide handled items"),
            Some(DraftAction::ClearHandled)
        );
        h.menu("Expand all");
        assert!(h.visible("Queued event"));
        assert_eq!(h.click("Hide"), Some(DraftAction::DismissEvent(event.id())));
        h.inbox.resolve([event.id()]);
        assert!(!h.visible("Queued event"));
    }

    fn thread_event(conversation: &str, ts: &str, thread_ts: Option<&str>) -> InboundEvent {
        InboundEvent {
            channel_kind: "slack".into(),
            conversation: conversation.into(),
            ts: ts.into(),
            thread_ts: thread_ts.map(Into::into),
            user: "U123".into(),
            user_name: "Jo".into(),
            text: format!("Message {ts}"),
            kind: crate::envoy::channel::EventKind::Mention,
            permalink: None,
            email: None,
        }
    }

    fn thread_inbox() -> Inbox {
        let mut inbox = Inbox::default();
        for (conversation, ts, thread) in [
            ("C1", "1.000001", None),
            ("C1", "3.000001", Some("1.000001")),
            ("C1", "2.000001", Some("1.000001")),
            ("C1", "4.000001", Some("9.000001")),
            ("C2", "2.500001", Some("1.000001")),
        ] {
            inbox.insert(thread_event(conversation, ts, thread));
        }
        inbox
    }

    #[test]
    fn an_email_task_card_names_its_mail_outside_the_kings_box() {
        let event = InboundEvent {
            channel_kind: "gmail".into(),
            conversation: "gmail_18c0ffee".into(),
            ts: "1790000000.000001".into(),
            thread_ts: None,
            user: "avery@example.org".into(),
            user_name: "Avery Lane".into(),
            text: "The Q4 export fails on row 12.".into(),
            kind: crate::envoy::channel::EventKind::Email,
            permalink: Some(crate::envoy::gmail::link("18c0ffee", "owner@example.com")),
            email: Some(Box::new(crate::envoy::channel::EmailMeta {
                from: "avery@example.org".into(),
                subject: "Q4 export fails".into(),
                ..Default::default()
            })),
        };
        let mut inbox = Inbox::default();
        inbox.insert(event.clone());
        let mut task = Draft::proposal(
            "Fix the Q4 export".into(),
            None,
            "Asked in a card answer".into(),
            event.permalink.clone().unwrap(),
            0,
        );
        task.id = "envoy-draft-1".into();
        task.event = Some(event.id());
        let mut h = Harness::card(task, inbox, 700.0);
        let (output, _) = h.frame(vec![]);
        let texts = crate::ui::test_util::texts(&output);
        let at = |text: &str| texts.iter().position(|t| t == text);
        for text in [
            "Task for the King: Q4 export fails",
            "Email",
            "Avery Lane <avery@example.org>",
            "Open in Gmail",
        ] {
            assert!(at(text).is_some(), "{text} missing from {texts:?}");
        }
        let caption = texts
            .iter()
            .position(|t| t.eq_ignore_ascii_case("Task for the King"));
        assert!(
            caption.is_some() && at("Avery Lane <avery@example.org>") < caption,
            "From is drawn above the King's box: {texts:?}"
        );
    }

    #[test]
    fn thread_history_is_the_drafts_thread_without_the_message_it_answers() {
        let inbox = thread_inbox();
        let ts = |draft: &Draft| -> Vec<String> {
            thread_events(draft, &inbox, approval::anchor(draft, &inbox))
                .into_iter()
                .map(|e| e.ts)
                .collect()
        };
        let reply = |thread_ts: Option<&str>| {
            Draft::reply(
                ReplyTo {
                    conversation: "C1".into(),
                    ts: "2.000001".into(),
                },
                thread_ts.map(Into::into),
                "Sure".into(),
                "Asked".into(),
                0,
            )
        };
        assert_eq!(ts(&reply(Some("1.000001"))), ["1.000001", "3.000001"]);
        assert_eq!(
            ts(&reply(None)),
            ["1.000001", "3.000001"],
            "a top-level reply shows the answered message's thread"
        );
        assert_eq!(
            ts(&reply(Some("9.000001"))),
            ["4.000001"],
            "the thread the draft posts in wins"
        );
        let link = request_link("Tarn", "Ask", false);
        let outgoing = |thread_ts: Option<&str>| {
            Draft::outgoing(
                "C1".into(),
                thread_ts.map(Into::into),
                "Hello".into(),
                "Why".into(),
                link.clone(),
                0,
            )
        };
        assert_eq!(
            ts(&outgoing(Some("1.000001"))),
            ["2.000001", "3.000001"],
            "the root it answers is shown as Thread, not repeated"
        );
        assert!(
            ts(&outgoing(None)).is_empty(),
            "a new message has no thread"
        );
    }

    /// The screen rectangle of the text `label` in a frame's shapes.
    fn text_rect(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        fn walk(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, label)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|c| walk(&c.shape, label))
    }

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn press(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    const LONG_BODY: &str = "Hi Robin! The family tags on Acme Outfitters are stored as a \
        product metafield, not as tags, which is why the tag filter did nothing. I'll switch \
        the block to filter on that metafield and exclude sale items, and send you a preview \
        link once it is live on the staging theme.";

    fn request_link(requester: &str, original_ask: &str, agent: bool) -> RequestLink {
        RequestLink {
            id: "request-1".into(),
            turn_id: 1,
            original_ask: original_ask.into(),
            requester: requester.into(),
            why: "Recs go live after Black Friday".into(),
            agent,
            karl_asked: None,
        }
    }

    /// A dwarf's request the Envoy reworded, posting in thread C1/1.000001.
    fn gateway_draft() -> Draft {
        let link = request_link(
            "Tarn",
            "Could you confirm which field the store uses?",
            false,
        );
        let mut draft = Draft::outgoing(
            "C1".into(),
            Some("1.000001".into()),
            LONG_BODY.into(),
            "Robin owns the catalogue".into(),
            link,
            0,
        );
        draft.id = "draft-1".into();
        draft
    }

    #[test]
    fn card_is_one_column_with_send_edit_dont_send_in_order() {
        let mut card = Harness::card(gateway_draft(), thread_inbox(), 740.0);
        card.click("Tarn's original ask");
        let output = card.frame(vec![]).0;
        let rect =
            |label: &str| text_rect(&output, label).unwrap_or_else(|| panic!("missing {label}"));
        let asked = rect("Asked by");
        let history = rect("In this thread · 2 other messages");
        let ask = rect("Could you confirm which field the store uses?");
        let caption = rect("MESSAGE TO BE SENT");
        let body = rect(LONG_BODY);
        let age = rect(&timestamps::display_text(Some(0), Some(0)).0);
        let (send, edit, dont) = (rect("Send"), rect("Edit"), rect("Don't send"));
        assert!(
            (body.left() - asked.left()).abs() < 30.0,
            "the message starts under the context, not in a side column: {body:?} vs {asked:?}"
        );
        assert!(
            body.width() >= 0.8 * (age.right() - asked.left()),
            "the message spans the card: {body:?}, column right {}",
            age.right()
        );
        assert!((ask.left() - asked.left()).abs() < 30.0);
        for (upper, lower) in [
            (asked, history),
            (history, ask),
            (ask, caption),
            (caption, body),
            (body, send),
        ] {
            assert!(upper.bottom() <= lower.top(), "{upper:?} above {lower:?}");
        }
        assert!((send.center().y - edit.center().y).abs() < 2.0);
        assert!((send.center().y - dont.center().y).abs() < 2.0);
        assert!(send.right() < edit.left() && edit.right() < dont.left());
    }

    #[test]
    fn edit_toggles_editability_and_send_carries_the_edit() {
        let mut h = Harness::new(vec![reply()]);
        h.click("Visible reply");
        h.frame(vec![egui::Event::Text(" edited".into())]);
        assert!(
            h.visible("Visible reply"),
            "the read-only body ignores typing"
        );
        assert!(!h.visible("Done"));
        assert_eq!(h.click("Edit"), None);
        assert!(h.visible("Done"));
        h.click("Visible reply");
        h.frame(vec![egui::Event::Text(" edited".into())]);
        h.click("Done");
        assert!(h.visible("Edit"));
        let Some(DraftAction::Approve { text, .. }) = h.click("Send") else {
            panic!("Send approves");
        };
        assert!(text != "Visible reply" && text.contains("edited"), "{text}");
        assert!(h.visible(&text), "the read-only body shows the edit");
    }

    #[test]
    fn agent_requests_cannot_be_edited_and_sign_with_the_dwarf() {
        let link = request_link("Build dwarf", "Review abc012def", true);
        let mut draft = Draft::outgoing(
            crate::envoy::settings::AGENT_COMMS.into(),
            None,
            link.verbatim(),
            "Review".into(),
            link.clone(),
            0,
        );
        draft.id = "draft-1".into();
        let mut h = Harness::new(vec![draft]);
        assert!(h.visible("Agent request · verbatim · dry run"));
        assert!(h.visible("Review abc012def"));
        assert!(h.visible(&format!(
            "— Build dwarf, {}'s AI agent · approved by {}",
            crate::user::name(),
            crate::user::name()
        )));
        assert_eq!(h.click("Edit"), None);
        assert!(!h.visible("Done"), "Edit is disabled");
        assert_eq!(
            h.click("Send to #agent-comms"),
            Some(DraftAction::Approve {
                id: "draft-1".into(),
                revision: 0,
                text: link.verbatim()
            })
        );
    }

    #[test]
    fn send_needs_a_deliberate_click_on_the_card() {
        let mut card = Harness::card(gateway_draft(), thread_inbox(), 520.0);
        for step in 0..12 {
            let key = [egui::Key::Tab, egui::Key::Enter, egui::Key::Space][step % 3];
            let events = [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec();
            assert!(
                !matches!(card.frame(events).1, Some(DraftAction::Approve { .. })),
                "keyboard step {step}"
            );
        }
        let at = text_center(&card.frame_at(10.0, vec![]).0, "Send").unwrap();
        card.frame_at(10.05, vec![egui::Event::PointerMoved(at), press(at, true)]);
        assert!(matches!(
            card.frame_at(10.06, vec![press(at, false)]).1,
            Some(DraftAction::Approve { .. })
        ));
        // Clear the cooldown so only deliberate_click can refuse the second click.
        card.panel.last_action_at = None;
        card.frame_at(10.1, vec![press(at, true)]);
        assert_eq!(
            card.frame_at(10.11, vec![press(at, false)]).1,
            None,
            "the second click of a double click"
        );
    }

    #[test]
    fn box_footer_matches_what_send_posts() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue =
            crate::envoy::drafts::DraftQueue::load(dir.path().join("drafts.json")).unwrap();
        let mut footers = Vec::new();
        for draft in [reply(), gateway_draft()] {
            let shown = queue.create(draft).unwrap();
            // Send's path: the app edits in the displayed text, then approves.
            queue.edit(&shown.id, &shown.text, 1).unwrap();
            let sent = queue.begin_approval(&shown.id, None, false, 2).unwrap();
            let posted = sent.outbound().unwrap().text;
            let footer = plain_footer(posted.lines().last().unwrap());
            assert!(footer.contains("approved by"), "{footer}");
            assert!(Harness::new(vec![shown]).visible(&footer), "{footer}");
            footers.push(footer);
        }
        let mut automatic = reply();
        automatic.automatic = true;
        automatic.auto_at_ms = Some(crate::control::server::now_ms() + 120_000);
        let mut h = Harness::new(vec![automatic]);
        h.click("Waiting");
        h.menu("Expand all");
        assert!(
            h.visible(&footers[0]),
            "Send ends automatic approval, so the box shows the approved footer"
        );
    }

    #[test]
    fn a_question_on_a_new_revision_is_visible_and_opens_feedback() {
        let mut h = Harness::new(vec![reply()]);
        let hint = "Give an instruction or answer the Envoy’s question…";
        assert!(!h.visible(hint), "feedback starts collapsed");
        h.drafts[0].revision = 1;
        h.drafts[0].question = Some("Should I add the link?".into());
        assert!(h.visible("Should I add the link?"));
        assert!(h.visible(hint));
    }

    #[test]
    fn the_same_draft_renders_in_the_pane_and_a_panel_without_id_clashes() {
        let (draft, inbox) = (gateway_draft(), thread_inbox());
        let drafts = vec![draft.clone()];
        let mut panel = DraftsPanel::default();
        let ctx = egui::Context::default();
        let mut output = None;
        for (i, open) in ["", "Edit", "In this thread · 2 other messages"]
            .into_iter()
            .enumerate()
        {
            let (mut down, mut up) = (vec![], vec![]);
            if let Some(at) = output
                .as_ref()
                .and_then(|o: &egui::FullOutput| text_center(o, open))
            {
                down = vec![egui::Event::PointerMoved(at), press(at, true)];
                up = vec![press(at, false)];
            }
            for (t, events) in [(0.0, down), (0.02, up), (0.4, vec![])] {
                let mut frame = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1100.0, 1400.0),
                        )),
                        time: Some(i as f64 + t),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.columns(2, |columns| {
                            panel.show(&mut columns[0], &drafts, &inbox, true, None);
                            panel.attention_card(&mut columns[1], &draft, &inbox, true);
                        });
                    },
                );
                frame.textures_delta.clear();
                output = Some(frame);
            }
        }
        let texts = crate::ui::test_util::texts(output.as_ref().unwrap());
        assert!(
            texts.iter().filter(|t| *t == "Done").count() == 2,
            "{texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains(" use of ")),
            "egui reported an id clash: {texts:?}"
        );
    }
}
