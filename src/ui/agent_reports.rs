//! Report cards for the Reports window, and the Clan sidebar's "Needs you" list.

use crate::{
    agent_reports::{EnvoyAsks, EnvoyItemKind, ExpiredAsk, ExpiryReason, Report},
    attention::Entry,
    model::{ClanSnapshot, NO_REPO, Node, NodeId, node_repo},
    ui::{
        clan_view::{format_age, format_ago, preview_line},
        icons,
        kit::{self, Face, Kind},
        tokens::{self, Tone, Weight, height, radius, space, ty},
    },
};
use eframe::egui::{self, Align, Layout, Margin, Rect, Sense, Ui, pos2, vec2};

const AVATAR: f32 = 30.0;
/// Sidebar rows before "N more in Reports"; keeps the section under the sidebar's cap.
const NEEDS_ROWS: usize = 4;
/// Room kept free at a done row's right edge for its hover actions.
const DONE_ACTIONS_W: f32 = 120.0;

pub struct EnvoyReview<'a> {
    pub panel: &'a mut crate::ui::envoy::DraftsPanel,
    pub drafts: &'a [crate::envoy::drafts::Draft],
    pub inbox: &'a crate::envoy::inbox::Inbox,
    pub dry_run: bool,
}

/// Where the Reports window opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportsTarget {
    All,
    /// Scrolled to one card: an Envoy item key or a report id.
    Item(String),
}

#[derive(Default, PartialEq, Eq)]
pub struct Response {
    pub select: Option<NodeId>,
    pub start_dwarf: Option<crate::spawn::kickoff::Kickoff>,
    pub acknowledge: Vec<NodeId>,
    pub open: Option<String>,
    pub open_node: Option<NodeId>,
    pub wrap: Vec<NodeId>,
    pub park: Option<NodeId>,
    pub acknowledge_old: bool,
    pub complete_todo: Option<String>,
    pub snooze: Option<String>,
    pub run_command: Option<(NodeId, String)>,
    pub envoy_answer: Option<(String, String, crate::agent_reports::EnvoyAnswer)>,
    pub close_envoy: Option<(String, String)>,
    pub envoy_draft_action: Option<crate::ui::envoy::DraftAction>,
    pub open_envoy_draft: Option<String>,
    pub envoy_fix: Option<crate::envoy::EnvoyFix>,
    pub restore_expired: Option<(String, String)>,
    pub dismiss_expired: Option<(String, String)>,
    pub open_reports: Option<ReportsTarget>,
}

impl Response {
    pub(crate) fn record_interaction(
        &self,
        panel: &mut crate::ui::envoy::DraftsPanel,
        ctx: &egui::Context,
    ) {
        if self != &Self::default() {
            panel.note_interaction(ctx);
        }
    }
}

/// Order of the Reports window; Newest and Oldest go by last activity.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Sort {
    #[default]
    Priority,
    Newest,
    Oldest,
}

const SORTS: [(Sort, &str); 3] = [
    (Sort::Priority, "Priority"),
    (Sort::Newest, "Newest"),
    (Sort::Oldest, "Oldest"),
];

/// Report entries in `sort` order; ties keep the queue's priority order.
fn sorted(entries: &[Entry], asks: &EnvoyAsks, sort: Sort) -> Vec<Entry> {
    let mut reports: Vec<_> = entries
        .iter()
        .filter(|e| e.report.is_some())
        .cloned()
        .collect();
    let activity = |e: &Entry| {
        asks.meta(e.report.as_ref().expect("report entry"))
            .last_activity_ms
    };
    match sort {
        Sort::Priority => {}
        Sort::Newest => reports.sort_by_cached_key(|e| std::cmp::Reverse(activity(e))),
        Sort::Oldest => reports.sort_by_cached_key(activity),
    }
    reports
}

/// Draw time and ask freshness for age lines.
#[derive(Clone, Copy)]
struct Clock<'a> {
    now: i64,
    asks: &'a EnvoyAsks,
}

impl Clock<'_> {
    fn age(self, report: &Report) -> String {
        self.asks.meta(report).describe(self.now)
    }
}

#[derive(Default)]
pub struct Panel {
    open: bool,
    focus: Option<String>,
    scroll_to_item: bool,
    sort: Sort,
    pub error: Option<String>,
}

impl Panel {
    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn open_at(&mut self, target: ReportsTarget) {
        match target {
            ReportsTarget::All => self.open(),
            ReportsTarget::Item(key) => self.open_envoy_item(&key),
        }
    }

    /// Opens the window scrolled to one card: an Envoy item key or a report id.
    pub fn open_envoy_item(&mut self, key: &str) {
        self.open = true;
        self.focus = Some(key.into());
        self.scroll_to_item = true;
    }

    pub fn button(&mut self, ui: &mut Ui, entries: &[Entry]) {
        let now = crate::control::server::now_ms();
        let todos = entries
            .iter()
            .filter(|e| {
                e.report
                    .as_ref()
                    .is_some_and(|r| r.is_todo() && !r.snoozed(now))
            })
            .count();
        if ui
            .button(format!("For Karl to do ({todos})"))
            .on_hover_text("Steps waiting for Karl; snoozed items are excluded from the count")
            .clicked()
        {
            self.open = !self.open;
        }
        let count = entries
            .iter()
            .filter(|e| e.report.as_ref().is_some_and(|r| !r.is_todo()))
            .count();
        if ui
            .button(format!("Reports ({count})"))
            .on_hover_text("Read dwarf reports, questions and blockers, including closed sessions")
            .clicked()
        {
            self.open = !self.open;
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        entries: &[Entry],
        asks: &EnvoyAsks,
        snapshot: &ClanSnapshot,
        mut review: Option<EnvoyReview<'_>>,
    ) -> Response {
        let mut response = Response::default();
        if !self.open {
            self.focus = None;
            return response;
        }
        let clock = Clock {
            now: crate::control::server::now_ms(),
            asks,
        };
        let t = tokens::of_ctx(ctx);
        let reports = sorted(entries, asks, self.sort);
        let others: Vec<&Entry> = reports
            .iter()
            .filter(|e| e.report.as_ref().is_some_and(|r| !r.is_todo()))
            .collect();
        let closed = closed_reports(&others, snapshot);
        let any_old = others
            .iter()
            .any(|e| crate::wrap_up::old_done(e, clock.now));
        let mut close = false;
        let shown = egui::Window::new("Reports")
            .title_bar(false)
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(t.p.panel)
                    .inner_margin(0),
            )
            .default_width(520.0)
            .default_height(640.0)
            .min_width(380.0)
            .show(ctx, |ui| {
                let header = Header {
                    count: reports.len(),
                    closed: closed.len(),
                    any_old,
                };
                match header.show(ui, &mut self.sort) {
                    Some(HeaderPick::Close) => close = true,
                    Some(HeaderPick::AcknowledgeOld) => response.acknowledge_old = true,
                    Some(HeaderPick::DismissClosed) => response.acknowledge = closed.clone(),
                    None => {}
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin::symmetric(space::XL as i8, space::XL as i8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = space::MD;
                                if let Some(error) = &self.error {
                                    kit::callout(ui, Tone::Danger, icons::WARNING_CIRCLE, |ui| {
                                        kit::text(ui, error, ty::UI, t.p.text);
                                    });
                                }
                                if reports.is_empty() {
                                    kit::text(ui, "No pending reports.", ty::UI, t.p.text_tertiary);
                                } else {
                                    let rows = rows_inner(
                                        ui,
                                        &reports,
                                        snapshot,
                                        clock,
                                        true,
                                        review.as_mut(),
                                        self.focus.as_deref().map(|key| (key, self.scroll_to_item)),
                                    );
                                    merge(&mut response, rows);
                                }
                                let ready =
                                    review.as_ref().is_none_or(|r| r.panel.cooldown_ready(ui));
                                expired_section(ui, &asks.expired, clock.now, ready, &mut response);
                            });
                    });
            });
        if close {
            self.open = false;
            self.focus = None;
        }
        // A window's first pass only measures it; stop once a pass has drawn the card.
        let scrolled = ctx.data_mut(|d| d.remove_temp::<bool>(scrolled_id()).is_some());
        let listed = self.focus.as_deref().is_some_and(|key| {
            entries
                .iter()
                .any(|e| e.report.as_ref().is_some_and(|r| item_key(r) == key))
        });
        if shown.is_some() && (scrolled || !listed) {
            self.scroll_to_item = false;
        }
        response
    }
}

/// Folds the body's response into the header's: the header only sets bulk fields.
fn merge(into: &mut Response, from: Response) {
    let acknowledge = std::mem::take(&mut into.acknowledge);
    let acknowledge_old = into.acknowledge_old;
    *into = from;
    if into.acknowledge.is_empty() {
        into.acknowledge = acknowledge;
    }
    into.acknowledge_old |= acknowledge_old;
}

/// Reports from closed agents, for "Dismiss all closed".
fn closed_reports(entries: &[&Entry], snapshot: &ClanSnapshot) -> Vec<NodeId> {
    entries
        .iter()
        .filter(|e| {
            e.report.is_some()
                && e.report.as_ref().is_none_or(|r| r.envoy.is_none())
                && e.failure_run().is_none()
                && snapshot
                    .node(&NodeId(e.node_id.clone()))
                    .is_none_or(|n| !n.live)
        })
        .map(|e| NodeId(e.node_id.clone()))
        .collect()
}

struct Header {
    count: usize,
    closed: usize,
    any_old: bool,
}

enum HeaderPick {
    Close,
    AcknowledgeOld,
    DismissClosed,
}

impl Header {
    /// Title and count on the left; sort, the overflow menu and close on the right.
    fn show(&self, ui: &mut Ui, sort: &mut Sort) -> Option<HeaderPick> {
        let t = tokens::of(ui);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        let inner = rect.shrink2(vec2(space::XL, 0.0));
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::left_to_right(Align::Center)),
        );
        left.spacing_mut().item_spacing.x = space::MD;
        kit::text_line(&mut left, "Reports", ty::TITLE, t.p.text);
        kit::count_badge(&mut left, Tone::Neutral, &self.count.to_string());
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::right_to_left(Align::Center)),
        );
        right.spacing_mut().item_spacing.x = space::SM;
        let mut pick = None;
        if kit::icon_button(icons::X)
            .show(&mut right)
            .on_hover_text("Close")
            .clicked()
        {
            pick = Some(HeaderPick::Close);
        }
        let more = kit::icon_button(icons::DOTS)
            .show(&mut right)
            .on_hover_text("More actions");
        let selected = SORTS.iter().position(|(s, _)| s == sort).unwrap_or(0);
        let labels = SORTS.map(|(_, label)| label);
        if let Some(i) = kit::segmented(&mut right, &labels, selected) {
            *sort = SORTS[i].0;
        }
        ui.painter()
            .hline(rect.x_range(), rect.bottom() - 0.5, t.hairline());
        overflow(ui, &more, |ui| {
            if menu_item(ui, "Acknowledge older than 24 h", self.any_old)
                .on_hover_text("Acknowledge done reports only; questions and blockers stay")
                .clicked()
            {
                pick = Some(HeaderPick::AcknowledgeOld);
            }
            if menu_item(
                ui,
                &format!("Dismiss all closed ({})", self.closed),
                self.closed > 0,
            )
            .on_hover_text(
                "Acknowledge all reports from closed agents, including questions and blockers",
            )
            .clicked()
            {
                pick = Some(HeaderPick::DismissClosed);
            }
        });
        pick
    }
}

/// A `···` menu under `button`, right-aligned to it.
fn overflow(ui: &Ui, button: &egui::Response, items: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(button)
        .align(egui::RectAlign::BOTTOM_END)
        .frame(kit::popover_frame(ui.ctx()))
        .width(220.0)
        .show(items);
}

/// One left-aligned menu entry.
fn menu_item(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let t = tokens::of(ui);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height::MD), sense);
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, radius::SM, t.p.hover);
    }
    let color = if enabled { t.p.text } else { t.p.text_disabled };
    let g = kit::galley(ui, label, ty::UI, color);
    ui.painter().galley(
        pos2(rect.left() + space::MD, rect.center().y - g.size().y / 2.0),
        g,
        color,
    );
    response
}

/// A `···` icon button; returns its response for [`overflow`].
fn more_button(ui: &mut Ui) -> egui::Response {
    kit::icon_button(icons::DOTS)
        .small()
        .show(ui)
        .on_hover_text("More actions")
}

/// The sidebar's "Needs you" section.
pub fn rows(ui: &mut Ui, entries: &[Entry], _: &EnvoyAsks, _: &ClanSnapshot) -> Response {
    needs_section(ui, entries, crate::control::server::now_ms())
}

pub fn rows_at(
    ui: &mut Ui,
    entries: &[Entry],
    asks: &EnvoyAsks,
    snapshot: &ClanSnapshot,
    now: i64,
    bulk: bool,
) -> Response {
    rows_with_envoy(ui, entries, asks, snapshot, now, bulk, None)
}

pub fn rows_with_envoy(
    ui: &mut Ui,
    entries: &[Entry],
    asks: &EnvoyAsks,
    snapshot: &ClanSnapshot,
    now: i64,
    bulk: bool,
    review: Option<&mut EnvoyReview<'_>>,
) -> Response {
    rows_inner(
        ui,
        entries,
        snapshot,
        Clock { now, asks },
        bulk,
        review,
        None,
    )
}

// ---------------------------------------------------------------------------------------------
// The sidebar's "Needs you"

/// What the sidebar's "Needs you" lists, in queue order: open questions, blockers, unsnoozed
/// todos and Envoy items still waiting on an answer or a draft. The one place to swap in the
/// shared needs rule.
fn needs_you(entries: &[Entry], now: i64) -> Vec<&Entry> {
    entries
        .iter()
        .filter(|e| {
            e.report.as_ref().is_some_and(|r| {
                r.needs_input()
                    && !(r.is_todo() && r.snoozed(now))
                    && r.envoy.as_ref().is_none_or(|i| {
                        i.kind != EnvoyItemKind::Ask || i.answer.is_none() || !i.drafts.is_empty()
                    })
            })
        })
        .collect()
}

/// A Needs-you row's title: the summary's first line; Envoy draft items have no summary.
fn needs_title(report: &Report, now: i64) -> String {
    preview_line(&report.summary_at(now))
        .or_else(|| {
            let draft = report.envoy.as_ref()?.drafts.first()?;
            preview_line(&format!("{}: {}", draft.destination, draft.first_line))
        })
        .unwrap_or_else(|| "Envoy draft awaiting approval".into())
}

fn needs_section(ui: &mut Ui, entries: &[Entry], now: i64) -> Response {
    let t = tokens::of(ui);
    let mut response = Response::default();
    let items = needs_you(entries, now);
    kit::section_header(ui, "Needs you", Some(&items.len().to_string()), |ui| {
        if kit::button(Kind::Ghost, "All reports")
            .small()
            .show(ui)
            .on_hover_text("Open the Reports window")
            .clicked()
        {
            response.open_reports = Some(ReportsTarget::All);
        }
    });
    if items.is_empty() {
        kit::text_line(ui, "Nothing needs you", ty::SMALL, t.p.text_tertiary);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    for entry in items.iter().take(NEEDS_ROWS) {
        let report = entry
            .report
            .as_ref()
            .expect("needs-you entries are reports");
        needs_row(ui, entry, report, now, &mut response);
    }
    if items.len() > NEEDS_ROWS
        && kit::button(
            Kind::Ghost,
            &format!("{} more in Reports", items.len() - NEEDS_ROWS),
        )
        .small()
        .show(ui)
        .clicked()
    {
        response.open_reports = Some(ReportsTarget::All);
    }
    response
}

fn needs_row(ui: &mut Ui, entry: &Entry, report: &Report, now: i64, response: &mut Response) {
    let (glyph, tone) = look(report);
    let title = needs_title(report, now);
    let subtitle = format!("{} · {}", entry.label, format_age(now - report.at_ms));
    let row = ui.push_id(&report.id, |ui| {
        plain_labels(ui);
        kit::row(
            ui,
            kit::Row {
                title: &title,
                subtitle: Some(&subtitle),
                selected: false,
                hovered: false,
                height: 42.0,
            },
            |ui| {
                kit::avatar(ui, Face::Icon(glyph), tone, 24.0);
            },
            |_| {},
        )
    });
    if row
        .inner
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        response.open_reports = Some(ReportsTarget::Item(item_key(report).to_owned()));
    }
}

/// Labels inside a clickable row must not take its clicks for text selection.
fn plain_labels(ui: &mut Ui) {
    ui.style_mut().interaction.selectable_labels = false;
}

/// The avatar glyph and tone of a report.
fn look(report: &Report) -> (char, Tone) {
    match (report.envoy.as_ref().map(|i| i.kind), report.kind.as_str()) {
        (Some(EnvoyItemKind::Stuck), _) => (icons::WARNING_CIRCLE, Tone::Danger),
        (Some(EnvoyItemKind::Draft), _) => (icons::ENVELOPE_SIMPLE, Tone::Warning),
        (Some(EnvoyItemKind::Ask), _) => (icons::QUESTION, Tone::Warning),
        (None, "todo") => (icons::KEY, Tone::Accent),
        (None, "blocked") => (icons::WARNING_CIRCLE, Tone::Danger),
        (None, "done") => (icons::CHECK_CIRCLE, Tone::Success),
        _ => (icons::QUESTION, Tone::Warning),
    }
}

/// The key the Reports window focuses a card by.
fn item_key(report: &Report) -> &str {
    report.envoy.as_ref().map_or(&report.id, |item| &item.key)
}

// ---------------------------------------------------------------------------------------------
// The Reports window's sections

/// Expired Envoy asks (oldest first), listed newest first.
fn expired_section(
    ui: &mut Ui,
    expired: &[ExpiredAsk],
    now: i64,
    ready: bool,
    response: &mut Response,
) {
    if expired.is_empty() {
        return;
    }
    ui.add_space(space::LG);
    // A fixed id: the count changes as rows are restored or dismissed.
    let id = ui.make_persistent_id("envoy_expired");
    if fold_header(ui, id, "Expired", expired.len()) {
        for entry in expired.iter().rev() {
            expired_row(ui, entry, now, ready, response);
        }
    }
}

fn expired_row(ui: &mut Ui, entry: &ExpiredAsk, now: i64, ready: bool, response: &mut Response) {
    let t = tokens::of(ui);
    let target = || (entry.report.id.clone(), entry.revision().to_owned());
    ui.push_id((&entry.report.id, entry.revision()), |ui| {
        card(ui, false, false, |ui| {
            card_head(
                ui,
                Tone::Neutral,
                icons::HOURGLASS_HIGH,
                &expiry_reason(entry),
                &format!(
                    "expired {} · age {}",
                    format_ago(now, entry.expired_at_ms),
                    format_age(now - entry.meta.created_ms)
                ),
                false,
            );
            indented(ui, |ui| {
                crate::ui::chat::markdown(ui, &entry.report.summary, &|_| false);
                if let Some(note) = &entry.note {
                    kit::text(ui, &format!("Note: {note}"), ty::SMALL, t.p.text_tertiary);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::SM;
                    if !entry.absorbed
                        && ui
                            .add_enabled(ready, kit::button(Kind::Secondary, "Restore").small())
                            .on_hover_text("Reopen this question in Reports")
                            .clicked()
                    {
                        response.restore_expired = Some(target());
                    }
                    if ui
                        .add_enabled(ready, kit::button(Kind::Ghost, "Dismiss").small())
                        .on_hover_text("Delete this expired question")
                        .clicked()
                    {
                        response.dismiss_expired = Some(target());
                    }
                });
            });
        });
    });
}

fn expiry_reason(entry: &ExpiredAsk) -> String {
    match entry.reason {
        ExpiryReason::KarlReplied => crate::user::fill("{user} replied in the thread"),
        ExpiryReason::DeadlinePassed => "Deadline passed".into(),
        ExpiryReason::Idle => {
            let days = (entry.expired_at_ms - entry.meta.last_activity_ms) / crate::wrap_up::DAY_MS;
            format!(
                "No activity for {days} day{}",
                if days == 1 { "" } else { "s" }
            )
        }
        ExpiryReason::Superseded => "Replaced by a newer question".into(),
        ExpiryReason::Answered => "Answered (Envoy recheck)".into(),
        ExpiryReason::Moot => "No longer relevant (Envoy recheck)".into(),
        ExpiryReason::Other => "Expired".into(),
    }
}

/// A collapsible section header (caret, caption, count), closed by default. Returns whether
/// it is open.
fn fold_header(ui: &mut Ui, id: egui::Id, title: &str, count: usize) -> bool {
    let t = tokens::of(ui);
    let mut open = ui.ctx().data_mut(|d| *d.get_persisted_mut_or(id, false));
    let drawn = ui
        .horizontal(|ui| {
            ui.set_height(24.0);
            ui.spacing_mut().item_spacing.x = space::SM;
            let caret = if open {
                icons::CARET_DOWN
            } else {
                icons::CARET_RIGHT
            };
            kit::icon_text(ui, caret, 12.0, t.p.text_tertiary);
            kit::caption(ui, title);
            kit::text_line(ui, &count.to_string(), ty::CAPTION, t.p.text_disabled);
        })
        .response;
    // Registered after the labels, so it takes the click over them.
    if ui
        .interact(drawn.rect, id.with("toggle"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_persisted(id, open));
    }
    open
}

fn rows_inner(
    ui: &mut Ui,
    entries: &[Entry],
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    bulk: bool,
    mut review: Option<&mut EnvoyReview<'_>>,
    focus: Option<(&str, bool)>,
) -> Response {
    let mut response = Response::default();
    let now = clock.now;
    ui.spacing_mut().item_spacing.y = space::MD;
    let todos: Vec<_> = entries
        .iter()
        .filter(|e| e.report.as_ref().is_some_and(|r| r.is_todo()))
        .collect();
    if !todos.is_empty() {
        let (snoozed, active): (Vec<_>, Vec<_>) = todos
            .iter()
            .partition(|e| e.report.as_ref().unwrap().snoozed(now));
        kit::section_header(ui, "For you to do", Some(&active.len().to_string()), |_| {});
        for entry in active {
            todo_card(ui, entry, snapshot, clock, &mut response, focus);
        }
        if !snoozed.is_empty() {
            let id = ui.make_persistent_id("snoozed_todos");
            if fold_header(ui, id, "Snoozed", snoozed.len()) {
                for entry in snoozed {
                    todo_card(ui, entry, snapshot, clock, &mut response, focus);
                }
            }
        }
        ui.add_space(space::LG);
    }
    let entries: Vec<_> = entries
        .iter()
        .filter(|e| e.report.as_ref().is_none_or(|r| !r.is_todo()))
        .collect();
    if !entries.is_empty() {
        let done: Vec<_> = entries
            .iter()
            .filter(|e| bulk && crate::wrap_up::is_done(e))
            .map(|e| NodeId(e.node_id.clone()))
            .collect();
        kit::section_header(ui, "Reports", Some(&entries.len().to_string()), |ui| {
            if bulk
                && ui
                    .add_enabled(
                        !done.is_empty(),
                        kit::button(Kind::Ghost, &format!("Wrap up all ({})", done.len())).small(),
                    )
                    .on_hover_text("Wrap up every done report")
                    .clicked()
            {
                response.wrap = done.clone();
            }
        });
    }
    let (waiting, current): (Vec<_>, Vec<_>) = entries
        .iter()
        .partition(|e| bulk && crate::wrap_up::old_done(e, now));
    for entry in current {
        row(
            ui,
            entry,
            snapshot,
            clock,
            &mut response,
            review.as_deref_mut(),
            focus,
        );
    }
    if !waiting.is_empty() {
        ui.add_space(space::XS);
        let id = ui.make_persistent_id("waiting_to_wrap");
        if fold_header(ui, id, "Waiting to wrap", waiting.len()) {
            for entry in waiting {
                row(
                    ui,
                    entry,
                    snapshot,
                    clock,
                    &mut response,
                    review.as_deref_mut(),
                    focus,
                );
            }
        }
    }
    if let Some(review) = review {
        response.record_interaction(review.panel, ui.ctx());
    }
    response
}

// ---------------------------------------------------------------------------------------------
// Cards and rows

/// Set once a visible pass scrolled the focused card into view.
fn scrolled_id() -> egui::Id {
    egui::Id::new("reports_scrolled_to_focus")
}

/// A card, outlined in the accent when it is the focused item.
fn card<R>(ui: &mut Ui, focused: bool, scroll: bool, body: impl FnOnce(&mut Ui) -> R) -> R {
    let t = tokens::of(ui);
    let mut frame = kit::card_frame(ui.ctx());
    if focused {
        frame = frame.stroke(egui::Stroke::new(1.5, t.p.accent));
    }
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::MD + 2.0;
        body(ui)
    });
    if focused && scroll && !ui.is_sizing_pass() && ui.is_visible() {
        shown.response.scroll_to_me(Some(Align::Center));
        ui.ctx().data_mut(|d| d.insert_temp(scrolled_id(), true));
    }
    shown.inner
}

/// Avatar, title and meta line; returns the title's response (clickable when `link`).
fn card_head(
    ui: &mut Ui,
    tone: Tone,
    glyph: char,
    title: &str,
    meta: &str,
    link: bool,
) -> egui::Response {
    let t = tokens::of(ui);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::LG;
        kit::avatar(ui, Face::Icon(glyph), tone, AVATAR);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let job = kit::job(
                ui.ctx(),
                title,
                ty::LABEL.weight(Weight::Semibold),
                t.p.text,
                ui.available_width(),
            );
            let sense = if link { Sense::click() } else { Sense::hover() };
            let title = ui.add(egui::Label::new(job).wrap().sense(sense));
            kit::text(ui, meta, ty::SMALL, t.p.text_tertiary);
            if link {
                title.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                title
            }
        })
        .inner
    })
    .inner
}

/// Lines a card's body up under its title.
fn indented<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_top(|ui| {
        ui.add_space(AVATAR + space::LG - ui.spacing().item_spacing.x);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::MD + 2.0;
            body(ui)
        })
        .inner
    })
    .inner
}

/// "dwarf · repo · age"; the dwarf is left out where it is the card's title.
fn meta(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn repo(node: Option<&Node>, snapshot: &ClanSnapshot) -> String {
    node.map(|n| node_repo(n, snapshot))
        .filter(|r| r != NO_REPO)
        .unwrap_or_default()
}

fn is_focused(focus: Option<(&str, bool)>, report: &Report) -> (bool, bool) {
    match focus {
        Some((key, scroll)) if key == item_key(report) => (true, scroll),
        _ => (false, false),
    }
}

fn todo_card(
    ui: &mut Ui,
    entry: &Entry,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
    focus: Option<(&str, bool)>,
) {
    let t = tokens::of(ui);
    let now = clock.now;
    let report = entry.report.as_ref().expect("todo report");
    let id = NodeId(entry.node_id.clone());
    let node = snapshot.node(&id);
    let live = node.is_some_and(|n| n.live) && !entry.handle.is_empty();
    let (focused, scroll) = is_focused(focus, report);
    ui.push_id(&report.id, |ui| {
        card(ui, focused, scroll, |ui| {
            let (glyph, tone) = look(report);
            let repo = repo(node, snapshot);
            let head = card_head(
                ui,
                tone,
                glyph,
                &entry.label,
                &meta(&[&repo, &clock.age(report)]),
                node.is_some(),
            );
            if head.clicked() {
                response.select = Some(id.clone());
            }
            response.select = crate::ui::chat::markdown_with_base(
                ui,
                &report.summary,
                &|id| snapshot.node(id).is_some(),
                node.and_then(|n| n.worktree_path.as_deref())
                    .map(std::path::Path::new),
            )
            .or(response.select.take());
            if let Some(action) = &report.action {
                if crate::notify::agent::is_web_url(action) {
                    if ui.link(action).clicked() {
                        response.open = Some(action.clone());
                        response.open_node = Some(id.clone());
                    }
                } else if command_well(ui, action, report.command().is_some()) {
                    ui.ctx().copy_text(action.clone());
                }
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                if report.action.is_some() {
                    if ui
                        .add_enabled(live, kit::button(Kind::Primary, "Done").small())
                        .on_hover_text("Tell the dwarf Karl did it, then clear this item")
                        .clicked()
                    {
                        response.complete_todo = Some(report.id.clone());
                    }
                    if let Some(command) = report.command()
                        && ui
                            .add_enabled(
                                live,
                                kit::button(Kind::Secondary, "Run in terminal")
                                    .icon(icons::TERMINAL_WINDOW)
                                    .small(),
                            )
                            .on_hover_text(
                                "Review in the chat, then run with the agent's native ! command. Done is separate.",
                            )
                            .clicked()
                    {
                        response.run_command = Some((id.clone(), command.into()));
                    }
                    if kit::button(Kind::Ghost, "Snooze 1 h")
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        response.snooze = Some(report.id.clone());
                    }
                }
                let more = ui
                    .with_layout(Layout::right_to_left(Align::Center), more_button)
                    .inner;
                overflow(ui, &more, |ui| {
                    if let Some(action) = &report.action {
                        let copy = if report.command().is_some() {
                            "Copy command"
                        } else {
                            "Copy step"
                        };
                        if menu_item(ui, copy, true).clicked() {
                            ui.ctx().copy_text(action.clone());
                        }
                    }
                    if menu_item(ui, "Start dwarf", true).clicked() {
                        response.start_dwarf =
                            Some(crate::spawn::kickoff::Kickoff::report(entry, snapshot));
                    }
                    if !live && menu_item(ui, "Dismiss", true).clicked() {
                        response.acknowledge.push(id.clone());
                    }
                });
            });
            if !live {
                kit::text(
                    ui,
                    "Dwarf unavailable; Done needs a live terminal to deliver the message.",
                    ty::SMALL,
                    t.p.text_tertiary,
                );
            }
            if report.snoozed(now) {
                kit::text(
                    ui,
                    &format!(
                        "Snoozed for {} more min",
                        (report.snoozed_until_ms.unwrap() - now + 59_999) / 60_000
                    ),
                    ty::SMALL,
                    t.p.text_tertiary,
                );
            }
            if let Some(url) = &report.url
                && ui.link(url).clicked()
            {
                response.open = Some(url.clone());
                response.open_node = Some(id.clone());
            }
        });
    });
}

/// A todo's command or step in a sunken well; returns whether its copy button was clicked.
fn command_well(ui: &mut Ui, action: &str, command: bool) -> bool {
    let t = tokens::of(ui);
    egui::Frame::new()
        .fill(t.p.sunken)
        .corner_radius(radius::MD)
        .inner_margin(Margin {
            left: 12,
            right: 6,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                let text_w = ui.available_width() - height::SM - space::SM;
                ui.vertical(|ui| {
                    ui.set_width(text_w);
                    ui.add_space(space::XS);
                    ui.horizontal_top(|ui| {
                        if command {
                            kit::text_line(ui, "$", ty::MONO, t.p.text_tertiary);
                        }
                        ui.vertical(|ui| crate::ui::file_links::text(ui, action, true));
                    });
                });
                kit::icon_button(icons::COPY)
                    .small()
                    .show(ui)
                    .on_hover_text(if command { "Copy command" } else { "Copy step" })
                    .clicked()
            })
            .inner
        })
        .inner
}

fn row(
    ui: &mut Ui,
    entry: &Entry,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
    review: Option<&mut EnvoyReview<'_>>,
    item_focus: Option<(&str, bool)>,
) {
    let Some(report) = &entry.report else {
        slot_row(ui, entry, snapshot, clock.now, response);
        return;
    };
    if report.envoy.is_some() {
        envoy_row(ui, entry, snapshot, clock, response, review, item_focus);
        return;
    }
    let id = NodeId(entry.node_id.clone());
    let focus = entry
        .failure_run()
        .and_then(|run| snapshot.run(run))
        .and_then(|r| r.coordinator.as_ref())
        .unwrap_or(&id);
    let node = snapshot.node(focus);
    let closed = entry.failure_run().is_none() && node.is_none_or(|n| !n.live);
    let target = Target {
        entry,
        report,
        id: &id,
        focus,
        node,
        closed,
    };
    ui.push_id((&entry.node_id, true), |ui| {
        if report.kind == "done" {
            done_row(ui, &target, snapshot, clock, response);
        } else {
            report_card(ui, &target, snapshot, clock, response, item_focus);
        }
    });
}

/// A plain report and the node its actions go to.
struct Target<'a> {
    entry: &'a Entry,
    report: &'a Report,
    /// The reporting node: acknowledge, wrap up, park.
    id: &'a NodeId,
    /// What clicking selects: a failed run's coordinator, else the reporter.
    focus: &'a NodeId,
    node: Option<&'a Node>,
    closed: bool,
}

impl Target<'_> {
    fn meta(&self, snapshot: &ClanSnapshot, clock: Clock<'_>) -> String {
        meta(&[
            &repo(self.node, snapshot),
            &clock.age(self.report),
            if self.closed { "closed" } else { "" },
        ])
    }

    fn summary(&self, ui: &mut Ui, snapshot: &ClanSnapshot, response: &mut Response) {
        response.select = crate::ui::chat::markdown_with_base(
            ui,
            &self.report.summary,
            &|id| snapshot.node(id).is_some(),
            self.node
                .and_then(|n| n.worktree_path.as_deref())
                .map(std::path::Path::new),
        )
        .or(response.select.take());
    }
}

/// A question or blocker.
fn report_card(
    ui: &mut Ui,
    target: &Target,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
    focus: Option<(&str, bool)>,
) {
    let report = target.report;
    let (glyph, tone) = look(report);
    let (focused, scroll) = is_focused(focus, report);
    card(ui, focused, scroll, |ui| {
        let head = card_head(
            ui,
            tone,
            glyph,
            &target.entry.label,
            &target.meta(snapshot, clock),
            target.node.is_some(),
        );
        if head.clicked() {
            response.select = Some(target.focus.clone());
        }
        indented(ui, |ui| {
            target.summary(ui, snapshot, response);
            if let Some(url) = &report.url
                && ui.link(url).clicked()
            {
                response.open = Some(url.clone());
                response.open_node = Some(target.id.clone());
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                let open = if report.kind == "blocked" {
                    "Open dwarf"
                } else {
                    "Answer"
                };
                if ui
                    .add_enabled(
                        target.node.is_some(),
                        kit::button(Kind::Secondary, open).small(),
                    )
                    .clicked()
                {
                    response.select = Some(target.focus.clone());
                }
                if kit::button(
                    Kind::Ghost,
                    if target.closed {
                        "Dismiss"
                    } else {
                        "Acknowledge"
                    },
                )
                .small()
                .show(ui)
                .on_hover_text("Acknowledge report")
                .clicked()
                {
                    response.acknowledge.push(target.id.clone());
                }
                let more = ui
                    .with_layout(Layout::right_to_left(Align::Center), more_button)
                    .inner;
                overflow(ui, &more, |ui| {
                    if menu_item(ui, "Start dwarf", true).clicked() {
                        response.start_dwarf = Some(crate::spawn::kickoff::Kickoff::report(
                            target.entry,
                            snapshot,
                        ));
                    }
                });
            });
        });
    });
}

/// A done report: a compact row whose actions show on hover or keyboard focus.
fn done_row(
    ui: &mut Ui,
    target: &Target,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
) {
    let t = tokens::of(ui);
    let full = ui.available_rect_before_wrap();
    let background = ui.painter().add(egui::Shape::Noop);
    let menu = ui.id().with("done-menu");
    let focus_memo = ui.id().with("done-focus");
    let drawn = ui
        .horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = space::MD + 2.0;
            ui.add_space(space::XS);
            ui.vertical(|ui| {
                ui.add_space(space::MD + 1.0);
                kit::icon_text(ui, icons::CHECK_CIRCLE, 18.0, t.tone(Tone::Success));
            });
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - DONE_ACTIONS_W).max(80.0));
                ui.spacing_mut().item_spacing.y = space::XXS;
                ui.add_space(space::MD);
                target.summary(ui, snapshot, response);
                done_meta(ui, target, &repo(target.node, snapshot), clock, response);
                ui.add_space(space::MD);
            });
        })
        .response;
    let rect = Rect::from_min_max(full.min, pos2(full.right(), drawn.rect.bottom()));
    let shown = ui.rect_contains_pointer(rect)
        || egui::Popup::is_id_open(ui.ctx(), menu)
        || ui
            .ctx()
            .data(|d| d.get_temp::<bool>(focus_memo))
            .unwrap_or(false);
    if shown {
        ui.painter().set(
            background,
            egui::epaint::RectShape::filled(rect, radius::MD, t.p.hover),
        );
    }
    // Always laid out, so Tab reaches them; painted only while the row is in play.
    let actions = Rect::from_min_max(
        pos2(rect.right() - DONE_ACTIONS_W, rect.top()),
        pos2(
            rect.right() - space::MD,
            rect.top() + space::MD * 2.0 + height::SM,
        ),
    );
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(actions)
            .layout(Layout::right_to_left(Align::Center)),
    );
    if !shown {
        right.set_opacity(0.0);
    }
    right.spacing_mut().item_spacing.x = space::SM;
    let more = more_button(&mut right);
    let wrap = kit::button(Kind::Secondary, "Wrap up")
        .small()
        .show(&mut right);
    if wrap.clicked() {
        response.wrap = vec![target.id.clone()];
    }
    let focused = wrap.has_focus() || more.has_focus();
    ui.ctx().data_mut(|d| d.insert_temp(focus_memo, focused));
    if focused && !shown {
        ui.ctx().request_repaint();
    }
    egui::Popup::menu(&more)
        .id(menu)
        .align(egui::RectAlign::BOTTOM_END)
        .frame(kit::popover_frame(ui.ctx()))
        .width(220.0)
        .show(|ui| {
            let acknowledge = if target.closed {
                "Dismiss"
            } else {
                "Acknowledge"
            };
            if menu_item(ui, acknowledge, true)
                .on_hover_text("Acknowledge report")
                .clicked()
            {
                response.acknowledge.push(target.id.clone());
            }
            let parkable = target
                .node
                .is_some_and(|n| crate::park::refusal(n).is_none());
            if menu_item(ui, "Park", parkable).clicked() {
                response.park = Some(target.id.clone());
            }
            if menu_item(ui, "Start dwarf", true).clicked() {
                response.start_dwarf = Some(crate::spawn::kickoff::Kickoff::report(
                    target.entry,
                    snapshot,
                ));
            }
        });
}

/// "dwarf · link · age" (the repo when there's no link): the dwarf selects, the link opens.
fn done_meta(ui: &mut Ui, target: &Target, repo: &str, clock: Clock<'_>, response: &mut Response) {
    let t = tokens::of(ui);
    let small = |ui: &Ui, s: &str, color| kit::job(ui.ctx(), s, ty::SMALL, color, f32::INFINITY);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let dwarf = small(ui, &target.entry.label, t.p.text_tertiary);
        if target.node.is_some() {
            if ui
                .add(egui::Label::new(dwarf).sense(Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                response.select = Some(target.focus.clone());
            }
        } else {
            ui.label(dwarf);
        }
        if let Some(url) = &target.report.url {
            ui.label(small(ui, " · ", t.p.text_tertiary));
            let link = small(ui, &link_label(url), t.p.accent_text);
            if ui.add(egui::Link::new(link)).on_hover_text(url).clicked() {
                response.open = Some(url.clone());
                response.open_node = Some(target.id.clone());
            }
        }
        let rest = meta(&[
            if target.report.url.is_some() {
                ""
            } else {
                repo
            },
            &clock.age(target.report),
            if target.closed { "closed" } else { "" },
        ]);
        ui.label(small(ui, &format!(" · {rest}"), t.p.text_tertiary));
    });
}

/// A link's label: `repo#N` for a GitHub pull request, else the link itself.
fn link_label(url: &str) -> String {
    crate::review::pr::PrRef::parse(url).map_or_else(|| url.to_owned(), |pr| pr.short())
}

/// A saved slot without a report: who and since when.
fn slot_row(
    ui: &mut Ui,
    entry: &Entry,
    snapshot: &ClanSnapshot,
    now: i64,
    response: &mut Response,
) {
    let t = tokens::of(ui);
    let id = NodeId(entry.node_id.clone());
    let node = snapshot.node(&id);
    ui.push_id((&entry.node_id, false), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::MD + 2.0;
            ui.add_space(space::XS);
            kit::avatar(
                ui,
                Face::Initials(&entry.slot.to_string()),
                Tone::Neutral,
                24.0,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let job = kit::job(ui.ctx(), &entry.label, ty::LABEL, t.p.text, f32::INFINITY);
                let sense = if node.is_some() {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                if ui
                    .add(egui::Label::new(job).truncate().sense(sense))
                    .clicked()
                {
                    response.select = Some(id.clone());
                }
                kit::text_line(
                    ui,
                    &format!("queued {}", format_ago(now, entry.queued_at_ms)),
                    ty::SMALL,
                    t.p.text_tertiary,
                );
            });
        });
    });
}

/// One Envoy item's card, with its answer and fix buttons, outside the Reports window.
pub fn envoy_item_card(
    ui: &mut Ui,
    entry: &Entry,
    snapshot: &ClanSnapshot,
    asks: &EnvoyAsks,
    now: i64,
) -> Response {
    let mut response = Response::default();
    envoy_row(
        ui,
        entry,
        snapshot,
        Clock { now, asks },
        &mut response,
        None,
        None,
    );
    response
}

fn envoy_row(
    ui: &mut Ui,
    entry: &Entry,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
    mut review: Option<&mut EnvoyReview<'_>>,
    focus: Option<(&str, bool)>,
) {
    let t = tokens::of(ui);
    let report = entry.report.as_ref().expect("report");
    let item = report.envoy.as_ref().expect("Envoy item");
    let node = snapshot
        .nodes
        .iter()
        .find(|n| n.kind == crate::model::NodeKind::Envoy && n.live);
    let (focused, scroll) = is_focused(focus, report);
    ui.push_id(&report.id, |ui| {
        card(ui, focused, scroll, |ui| {
            let (glyph, tone) = look(report);
            let head = card_head(
                ui,
                tone,
                glyph,
                "Envoy",
                &meta(&[item.severity.title(), &clock.age(report)]),
                node.is_some(),
            );
            if head.clicked() {
                response.select = node.map(|n| n.id.clone());
            }
            indented(ui, |ui| {
                crate::ui::chat::markdown(ui, &report.summary_at(clock.now), &|_| false);
                if !item.context.is_empty() {
                    crate::ui::chat::markdown(ui, &item.context, &|_| false);
                }
                if let Some(thread) = &item.thread {
                    kit::text(ui, thread, ty::SMALL, t.p.text_tertiary);
                }
                if let Some(url) = &report.url
                    && ui.link(url).clicked()
                {
                    response.open = Some(url.clone());
                    response.open_node = node.map(|n| n.id.clone());
                }
                if item.superseded_answer {
                    kit::text(
                        ui,
                        "Your earlier answer wasn't sent: the question changed",
                        ty::UI,
                        t.p.text,
                    );
                }
                if let Some(answer) = &item.answer {
                    kit::text(
                        ui,
                        &format!(
                            "Answer queued: {}{}",
                            match answer.answer.as_str() {
                                "yes" => "Yes",
                                "no" => "No",
                                "draft_reply" => "Draft reply",
                                "ignore" => "Ignore",
                                _ => "Reply",
                            },
                            if answer.text.is_empty() {
                                String::new()
                            } else {
                                format!(" — {}", answer.text)
                            }
                        ),
                        ty::UI,
                        t.p.text,
                    );
                    kit::text(
                        ui,
                        if node.is_some() {
                            "Waiting for the Envoy's empty prompt."
                        } else {
                            "Waiting for an Envoy session to start."
                        },
                        ty::SMALL,
                        t.p.text_tertiary,
                    );
                } else if item.kind == EnvoyItemKind::Ask {
                    let edit_id = ui.make_persistent_id(("envoy-reply", &report.id));
                    let mut text = ui
                        .ctx()
                        .data_mut(|d| d.get_temp::<String>(edit_id).unwrap_or_default());
                    ui.add(
                        egui::TextEdit::multiline(&mut text)
                            .id(edit_id)
                            .hint_text("Reply to Envoy…")
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .char_limit(4000),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        for (label, answer) in [
                            ("Yes", "yes"),
                            ("No", "no"),
                            ("Draft reply", "draft_reply"),
                            ("Ignore", "ignore"),
                            ("Reply", "text"),
                        ] {
                            if ui
                                .add_enabled(
                                    answer != "text" || !text.trim().is_empty(),
                                    kit::button(Kind::Secondary, label).small(),
                                )
                                .clicked()
                            {
                                response.envoy_answer = Some((
                                    report.id.clone(),
                                    item.revision.clone(),
                                    crate::agent_reports::EnvoyAnswer {
                                        answer: answer.into(),
                                        text: text.clone(),
                                    },
                                ));
                            }
                        }
                    });
                    ui.ctx().data_mut(|d| d.insert_temp(edit_id, text));
                    if node.is_none() {
                        kit::text(
                            ui,
                            "Your answer will wait for an Envoy session to start.",
                            ty::SMALL,
                            t.p.text_tertiary,
                        );
                    }
                }
                if item.kind == EnvoyItemKind::Ask {
                    let (label, hover) = if item.drafts.is_empty() {
                        ("Acknowledge", "Close silently without answering the Envoy")
                    } else {
                        (
                            "Dismiss question",
                            "Close the question silently; pending drafts stay",
                        )
                    };
                    if kit::button(Kind::Ghost, label)
                        .small()
                        .show(ui)
                        .on_hover_text(hover)
                        .clicked()
                    {
                        response.close_envoy = Some((report.id.clone(), item.revision.clone()));
                    }
                }
                for member in &item.drafts {
                    kit::hairline(ui);
                    if let Some(review) = review.as_deref_mut() {
                        if let Some(draft) = review.drafts.iter().find(|d| {
                            d.id == member.payload_ref
                                && d.status == crate::envoy::drafts::DraftStatus::Pending
                        }) {
                            if let Some(action) =
                                review
                                    .panel
                                    .attention_card(ui, draft, review.inbox, review.dry_run)
                            {
                                response.envoy_draft_action = Some(action);
                            }
                        } else {
                            kit::text(
                                ui,
                                "Draft unavailable; reopen the Inbox to check its status.",
                                ty::SMALL,
                                t.p.text_tertiary,
                            );
                        }
                    } else {
                        kit::text(
                            ui,
                            &format!("{}: {}", member.destination, member.first_line),
                            ty::UI,
                            t.p.text,
                        );
                    }
                    if kit::button(Kind::Ghost, "Open in Envoy Inbox")
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        response.open_envoy_draft = Some(member.payload_ref.clone());
                    }
                }
                if let Some(stuck) = &item.stuck {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        for fix in &stuck.fixes {
                            let label = match fix {
                                crate::envoy::EnvoyFix::DeliverNow => "Deliver now",
                                crate::envoy::EnvoyFix::OpenEnvoy => "Open the Envoy",
                            };
                            if kit::button(Kind::Secondary, label)
                                .small()
                                .show(ui)
                                .clicked()
                            {
                                response.envoy_fix = Some(*fix);
                            }
                        }
                    });
                }
            });
        });
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_reports::AskMeta;
    use crate::ui::test_util::{after_clicks, click_label, click_labels, text_center, texts};
    use crate::wrap_up::DAY_MS;

    const HOUR: i64 = 3_600_000;
    const NOW: i64 = 10 * DAY_MS;

    /// The `···` glyph, as a clickable label.
    fn more() -> String {
        icons::DOTS.to_string()
    }

    fn envoy_entry() -> Entry {
        let ask = crate::ask::AskRequest::from_params(&serde_json::json!({"question":"Prepare a reply?", "thread":"C123:1791300000.000001", "origin":{"terminal_handle":"envoy"}})).unwrap();
        let mut report = crate::agent_reports::Report::new(
            &serde_json::json!({"kind":"question", "summary":ask.question}),
            ask.origin.clone(),
            1,
        )
        .unwrap();
        report.envoy = Some(crate::agent_reports::EnvoyItem::ask(
            &ask,
            report.id.clone(),
        ));
        Entry {
            node_id: report.node_id.clone(),
            handle: "envoy".into(),
            label: "Envoy".into(),
            slot: 0,
            queued_at_ms: 1,
            report: Some(report),
        }
    }

    #[test]
    fn envoy_card_quick_actions_and_silent_close_target_one_item() {
        let entries = vec![envoy_entry(), envoy_entry()];
        let snapshot = ClanSnapshot::default();
        for (button, expected) in [
            ("Yes", "yes"),
            ("No", "no"),
            ("Draft reply", "draft_reply"),
            ("Ignore", "ignore"),
        ] {
            let response = click_label(button, |ui| {
                rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 10, true)
            });
            let (id, _, answer) = response.envoy_answer.unwrap();
            assert_eq!(id, entries[0].report.as_ref().unwrap().id);
            assert_eq!(answer.answer, expected);
            assert!(response.acknowledge.is_empty());
        }
        let response = click_label("Acknowledge", |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 10, true)
        });
        assert_eq!(
            response.close_envoy.unwrap().0,
            entries[0].report.as_ref().unwrap().id
        );
        assert!(response.envoy_answer.is_none());
    }

    #[test]
    fn reply_editors_are_independent_when_both_surfaces_show_the_same_card() {
        let entries = vec![envoy_entry()];
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut frame = |events| {
            time += 0.02;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 600.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.columns(2, |columns| {
                        for (surface, column) in columns.iter_mut().enumerate() {
                            column.push_id(surface, |ui| {
                                rows_at(
                                    ui,
                                    &entries,
                                    &EnvoyAsks::default(),
                                    &ClanSnapshot::default(),
                                    10,
                                    false,
                                )
                            });
                        }
                    });
                },
            );
            output.textures_delta.clear();
            output
        };
        let output = frame(vec![]);
        let at = crate::ui::test_util::text_center(&output, "Reply to Envoy…").unwrap();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(at), button(true)]);
        frame(vec![button(false)]);
        frame(vec![egui::Event::Text("Only this surface".into())]);
        let output = frame(vec![]);
        fn occurrences(shape: &egui::Shape) -> usize {
            match shape {
                egui::Shape::Text(t) => usize::from(t.galley.text() == "Only this surface"),
                egui::Shape::Vec(shapes) => shapes.iter().map(occurrences).sum(),
                _ => 0,
            }
        }
        assert_eq!(
            output
                .shapes
                .iter()
                .map(|s| occurrences(&s.shape))
                .sum::<usize>(),
            1
        );
        assert!(crate::ui::test_util::text_center(&output, "Reply to Envoy…").is_some());
    }

    #[test]
    fn envoy_reply_box_keeps_typed_text_when_question_changes() {
        use egui::{Event, PointerButton, Pos2, Rect};
        let mut entries = vec![envoy_entry()];
        let snapshot = ClanSnapshot::default();
        let ctx = egui::Context::default();
        let mut response = Response::default();
        let mut time = 0.0;
        let mut draw = |events, entries: &[Entry]| {
            time += 0.02;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    response = rows_at(ui, entries, &EnvoyAsks::default(), &snapshot, 10, false);
                },
            );
            output.textures_delta.clear();
            output
        };
        draw(vec![], &entries);
        let output = draw(vec![], &entries);
        let at = crate::ui::test_util::text_center(&output, "Reply to Envoy…").unwrap();
        let click = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![Event::PointerMoved(at), click(at, true)], &entries);
        draw(vec![click(at, false)], &entries);
        draw(vec![Event::Text("Please ask for a date".into())], &entries);
        let report = entries[0].report.as_mut().unwrap();
        report.summary = "Changed question?".into();
        report.envoy.as_mut().unwrap().revision = "new-revision".into();
        report.envoy.as_mut().unwrap().superseded_answer = true;
        let mut other = envoy_entry();
        other
            .report
            .as_mut()
            .unwrap()
            .envoy
            .as_mut()
            .unwrap()
            .answer = Some(crate::agent_reports::EnvoyAnswer {
            answer: "yes".into(),
            text: String::new(),
        });
        entries.insert(0, other);
        let output = draw(vec![], &entries);
        assert!(
            crate::ui::test_util::text_center(
                &output,
                "Your earlier answer wasn't sent: the question changed"
            )
            .is_some()
        );
        let at = crate::ui::test_util::text_center(&output, "Reply").unwrap();
        draw(vec![Event::PointerMoved(at), click(at, true)], &entries);
        draw(vec![click(at, false)], &entries);
        let (_, revision, answer) = response.envoy_answer.unwrap();
        assert_eq!(revision, "new-revision");
        assert_eq!(answer.answer, "text");
        assert_eq!(answer.text, "Please ask for a date");
    }

    #[test]
    fn report_summaries_render_markdown_and_keep_local_url_actions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.html").display().to_string();
        let report = crate::agent_reports::Report::new(
            &serde_json::json!({"kind":"done", "summary":format!("Read [mockup]({path})"), "url":path}),
            crate::review::mark::Origin { terminal_handle: Some("worker".into()), ..Default::default() }, 10
        ).unwrap();
        let entries = vec![Entry {
            node_id: report.node_id.clone(),
            handle: "worker".into(),
            label: "Worker".into(),
            slot: 0,
            queued_at_ms: 10,
            report: Some(report),
        }];
        let snapshot = ClanSnapshot::default();
        click_label("mockup", |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 10, false)
        });
        let opened = click_label(&path, |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 10, false)
        });
        assert_eq!(opened.open.as_deref(), Some(path.as_str()));
        assert_eq!(opened.open_node, Some(NodeId::terminal("worker")));
    }

    #[test]
    fn todo_controls_target_exact_report_and_keep_steps_out_of_shell() {
        let snapshot = ClanSnapshot::build(
            &crate::clan::ClanData {
                terminals: vec![crate::orca::Terminal {
                    handle: "worker".into(),
                    connected: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            100,
        );
        let report = crate::agent_reports::Report::new(
            &serde_json::json!({"kind":"todo", "summary":"Login", "action":"gcloud auth login", "action_type":"command"}),
            crate::review::mark::Origin { terminal_handle: Some("worker".into()), ..Default::default() }, 10
        ).unwrap();
        let id = report.id.clone();
        let mut entries = vec![Entry {
            node_id: report.node_id.clone(),
            handle: "worker".into(),
            label: "Worker".into(),
            slot: 0,
            queued_at_ms: 10,
            report: Some(report),
        }];
        let done = click_label("Done", |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 100, true)
        });
        assert_eq!(done.complete_todo, Some(id.clone()));
        assert!(done.acknowledge.is_empty());
        let kickoff = click_labels(&[&more(), "Start dwarf"], |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 100, true)
        });
        assert!(
            kickoff
                .start_dwarf
                .unwrap()
                .context
                .contains("gcloud auth login")
        );
        let snooze = click_label("Snooze 1 h", |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 100, true)
        });
        assert_eq!(snooze.snooze, Some(id));
        let run = click_label("Run in terminal", |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 100, true)
        });
        assert_eq!(
            run.run_command,
            Some((NodeId::terminal("worker"), "gcloud auth login".into()))
        );
        assert!(run.complete_todo.is_none());
        let closed = click_label("Done", |ui| {
            rows_at(
                ui,
                &entries,
                &EnvoyAsks::default(),
                &ClanSnapshot::default(),
                100,
                true,
            )
        });
        assert!(closed.complete_todo.is_none());
        entries[0].report.as_mut().unwrap().action_type = Some("step".into());
        let step = click_labels(&[&more(), "Copy step"], |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 100, true)
        });
        assert!(step.run_command.is_none());
        entries[0].report.as_mut().unwrap().action = Some("https://example.com/setup".into());
        let link = click_label("https://example.com/setup", |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, 100, true)
        });
        assert_eq!(link.open_node, Some(NodeId::terminal("worker")));
        assert_eq!(link.open.as_deref(), Some("https://example.com/setup"));
    }

    #[test]
    fn todo_top_bar_count_excludes_snoozed_items_and_reports_count_excludes_todos() {
        let now = crate::control::server::now_ms();
        let entries: Vec<_> = [false, true].into_iter().map(|snoozed| {
            let mut report = crate::agent_reports::Report::new(
                &serde_json::json!({"kind":"todo", "summary":"Login", "action":"gcloud auth login"}),
                crate::review::mark::Origin { terminal_handle: Some(format!("worker-{snoozed}")), ..Default::default() }, now
            ).unwrap();
            report.snoozed_until_ms = snoozed.then_some(now + 3_600_000);
            Entry { node_id: report.node_id.clone(), handle: format!("worker-{snoozed}"), label: "Worker".into(), slot: 0, queued_at_ms: now, report: Some(report) }
        }).collect();
        let mut panel = Panel::default();
        click_label("For Karl to do (1)", |ui| panel.button(ui, &entries));
        assert!(panel.open);
        click_label("Reports (0)", |ui| panel.button(ui, &entries));
        assert!(!panel.open);
    }

    #[test]
    fn reports_button_opens_readable_closed_reports_with_links_and_dismissal() {
        use crate::control::server::now_ms;
        for kind in ["done", "question", "blocked"] {
            let report = crate::agent_reports::Report::new(
                &serde_json::json!({"kind":kind,"summary":"Please read this report", "url":"https://example.com/report"}),
                crate::review::mark::Origin { terminal_handle: Some("gone".into()), ..Default::default() },
                crate::control::server::now_ms(),
            ).unwrap();
            let entries = vec![Entry {
                node_id: report.node_id.clone(),
                handle: "gone".into(),
                label: "Gone dwarf".into(),
                slot: 0,
                queued_at_ms: report.at_ms,
                report: Some(report),
            }];
            let snapshot = ClanSnapshot::default();
            let mut panel = Panel::default();
            click_label("Reports (1)", |ui| panel.button(ui, &entries));
            assert!(panel.open);
            click_label("Please read this report", |ui| {
                panel.show(ui.ctx(), &entries, &EnvoyAsks::default(), &snapshot, None)
            });
            let opened = click_label("https://example.com/report", |ui| {
                panel.show(ui.ctx(), &entries, &EnvoyAsks::default(), &snapshot, None)
            });
            assert_eq!(opened.open.as_deref(), Some("https://example.com/report"));
            assert_eq!(opened.open_node, Some(NodeId::terminal("gone")));
            // A done row shows its actions on hover; the card's `···` is the only one in rows.
            let (start, dismiss): (&[&str], &[&str]) = if kind == "done" {
                (
                    &["Please read this report", &more(), "Start dwarf"],
                    &["Please read this report", &more(), "Dismiss"],
                )
            } else {
                (&[&more(), "Start dwarf"], &["Dismiss"])
            };
            let cards = |ui: &mut Ui| {
                rows_at(
                    ui,
                    &entries,
                    &EnvoyAsks::default(),
                    &snapshot,
                    now_ms(),
                    true,
                )
            };
            let started = click_labels(start, cards);
            let kickoff = started.start_dwarf.unwrap();
            assert!(kickoff.context.contains("Please read this report"));
            assert_eq!(kickoff.link, "https://example.com/report");
            assert!(started.acknowledge.is_empty());
            let dismissed = click_labels(dismiss, cards);
            assert_eq!(dismissed.acknowledge, [NodeId::terminal("gone")]);
        }
    }

    #[test]
    fn reports_window_offers_individual_and_bulk_closed_report_dismissal() {
        let entries: Vec<_> = ["closed-a", "closed-b", "live"]
            .into_iter()
            .map(|handle| {
                let report = crate::agent_reports::Report::new(
                    &serde_json::json!({"kind":"done", "summary":"Finished"}),
                    crate::review::mark::Origin {
                        terminal_handle: Some(handle.into()),
                        ..Default::default()
                    },
                    crate::control::server::now_ms(),
                )
                .unwrap();
                Entry {
                    node_id: report.node_id.clone(),
                    handle: handle.into(),
                    label: report.label.clone(),
                    slot: 0,
                    queued_at_ms: 1,
                    report: Some(report),
                }
            })
            .collect();
        let snapshot = ClanSnapshot::build(
            &crate::clan::ClanData {
                terminals: vec![crate::orca::Terminal {
                    handle: "live".into(),
                    connected: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            10,
        );
        let now = crate::control::server::now_ms();
        let single = click_labels(&["Finished", &more(), "Dismiss"], |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, now, true)
        });
        assert_eq!(single.acknowledge, vec![NodeId::terminal("closed-a")]);
        let mut panel = open_panel();
        // The header's `···` is drawn first.
        let bulk = click_labels(&[&more(), "Dismiss all closed (2)"], |ui| {
            panel.show(ui.ctx(), &entries, &EnvoyAsks::default(), &snapshot, None)
        });
        assert_eq!(
            bulk.acknowledge,
            vec![NodeId::terminal("closed-a"), NodeId::terminal("closed-b")]
        );
    }

    fn report_entry(params: serde_json::Value, at_ms: i64) -> Entry {
        let report = crate::agent_reports::Report::new(
            &params,
            crate::review::mark::Origin {
                terminal_handle: Some(params["summary"].as_str().unwrap().into()),
                ..Default::default()
            },
            at_ms,
        )
        .unwrap();
        Entry {
            node_id: report.node_id.clone(),
            handle: report.label.clone(),
            label: report.label.clone(),
            slot: 0,
            queued_at_ms: at_ms,
            report: Some(report),
        }
    }

    fn open_panel() -> Panel {
        Panel {
            open: true,
            ..Panel::default()
        }
    }

    fn expired(reason: ExpiryReason, question: &str, absorbed: bool, now: i64) -> ExpiredAsk {
        ExpiredAsk {
            report: crate::agent_reports::envoy::ask_report(
                question,
                serde_json::json!({"thread": "C123:1791300000.000001"}),
                1,
            ),
            meta: AskMeta {
                created_ms: now - 4 * DAY_MS,
                last_activity_ms: now - 3 * DAY_MS - 2 * HOUR,
                deadline_ms: None,
                restored_ms: None,
            },
            expired_at_ms: now - 2 * HOUR,
            reason,
            note: None,
            absorbed,
        }
    }

    #[test]
    fn every_row_shows_its_age_and_an_ask_its_activity_and_deadline() {
        let mut ask = envoy_entry();
        let mut asks = EnvoyAsks::default();
        asks.meta.insert(
            ask.report.as_ref().unwrap().id.clone(),
            AskMeta {
                created_ms: NOW - 3 * DAY_MS,
                last_activity_ms: NOW - 5 * HOUR,
                deadline_ms: Some(NOW + 4 * HOUR),
                restored_ms: None,
            },
        );
        ask.report.as_mut().unwrap().at_ms = NOW - HOUR;
        let mut slot = report_entry(serde_json::json!({"kind":"done", "summary":"Slot"}), 0);
        slot.report = None;
        slot.slot = 1;
        slot.queued_at_ms = NOW - 20 * 60_000;
        let entries = vec![
            report_entry(
                serde_json::json!({"kind":"done", "summary":"Plain"}),
                NOW - 3 * DAY_MS,
            ),
            report_entry(
                serde_json::json!({"kind":"todo", "summary":"Log in", "action":"gcloud auth login"}),
                NOW - 2 * HOUR,
            ),
            ask,
            slot,
        ];
        let output = after_clicks(&[], |ui| {
            rows_at(ui, &entries, &asks, &ClanSnapshot::default(), NOW, false);
        });
        let drawn = texts(&output);
        for text in [
            "age 3d",
            "age 2h",
            "age 3d · active 5h ago · due in 4h",
            "queued 20m ago",
        ] {
            assert!(
                drawn.iter().any(|t| t.contains(text)),
                "{text:?} is not drawn"
            );
        }
    }

    #[test]
    fn sort_orders_reports_by_priority_or_last_activity() {
        // The window draws at the real time: a done report over a day old waits to wrap.
        let now = crate::control::server::now_ms();
        let mut ask = envoy_entry();
        let report = ask.report.as_mut().unwrap();
        report.summary = "Busy ask?".into();
        let mut asks = EnvoyAsks::default();
        asks.meta.insert(
            report.id.clone(),
            AskMeta {
                last_activity_ms: now - 1,
                ..AskMeta::at(report.at_ms)
            },
        );
        // As the queue orders them: questions first.
        let entries = vec![
            report_entry(
                serde_json::json!({"kind":"question", "summary":"Old question"}),
                now - 2 * HOUR,
            ),
            ask,
            report_entry(
                serde_json::json!({"kind":"done", "summary":"Recent done"}),
                now - HOUR,
            ),
        ];
        let order = |sort| {
            sorted(&entries, &asks, sort)
                .into_iter()
                .map(|e| e.report.unwrap().summary)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            order(Sort::Priority),
            ["Old question", "Busy ask?", "Recent done"]
        );
        assert_eq!(
            order(Sort::Newest),
            ["Busy ask?", "Recent done", "Old question"]
        );
        assert_eq!(
            order(Sort::Oldest),
            ["Old question", "Recent done", "Busy ask?"]
        );

        let entries = &[entries[0].clone(), entries[2].clone()];
        let snapshot = ClanSnapshot::default();
        let mut panel = open_panel();
        for (label, sort, first, second) in [
            ("Oldest", Sort::Oldest, "Old question", "Recent done"),
            ("Newest", Sort::Newest, "Recent done", "Old question"),
            ("Priority", Sort::Priority, "Old question", "Recent done"),
        ] {
            let output = after_clicks(&[label], |ui| {
                panel.show(ui.ctx(), entries, &asks, &snapshot, None);
            });
            assert_eq!(panel.sort, sort);
            let y = |text| text_center(&output, text).unwrap().y;
            assert!(y(first) < y(second), "{label}: {first} above {second}");
        }
    }

    #[test]
    fn expiry_reasons_read_in_plain_words() {
        for (reason, text) in [
            (ExpiryReason::KarlReplied, "Karl replied in the thread"),
            (ExpiryReason::DeadlinePassed, "Deadline passed"),
            (ExpiryReason::Idle, "No activity for 3 days"),
            (ExpiryReason::Superseded, "Replaced by a newer question"),
            (ExpiryReason::Answered, "Answered (Envoy recheck)"),
            (ExpiryReason::Moot, "No longer relevant (Envoy recheck)"),
            (ExpiryReason::Other, "Expired"),
        ] {
            assert_eq!(expiry_reason(&expired(reason, "Q?", false, NOW)), text);
        }
        let mut one_day = expired(ExpiryReason::Idle, "Q?", false, NOW);
        one_day.meta.last_activity_ms = one_day.expired_at_ms - DAY_MS - HOUR;
        assert_eq!(expiry_reason(&one_day), "No activity for 1 day");
    }

    #[test]
    fn expired_section_routes_restore_and_dismiss_and_never_restores_an_absorbed_ask() {
        let now = crate::control::server::now_ms();
        let snapshot = ClanSnapshot::default();
        let mut panel = open_panel();
        let mut idle = expired(ExpiryReason::Idle, "Ship the fix today?", false, now);
        idle.note = Some("Thread went quiet".into());
        let target = (idle.report.id.clone(), idle.revision().to_owned());
        let mut asks = EnvoyAsks::default();
        asks.expired.push(idle);
        let mut show =
            |ui: &mut Ui, asks: &EnvoyAsks| panel.show(ui.ctx(), &[], asks, &snapshot, None);
        let restored = click_labels(&["EXPIRED", "Restore"], |ui| show(ui, &asks));
        assert_eq!(restored.restore_expired, Some(target.clone()));
        assert!(restored.dismiss_expired.is_none());
        let dismissed = click_labels(&["EXPIRED", "Dismiss"], |ui| show(ui, &asks));
        assert_eq!(dismissed.dismiss_expired, Some(target));
        assert!(dismissed.restore_expired.is_none());
        let output = after_clicks(&["EXPIRED"], |ui| {
            show(ui, &asks);
        });
        for text in [
            "No pending reports.",
            "No activity for 3 days",
            "expired 2h ago · age 4d",
            "Ship the fix today?",
            "Note: Thread went quiet",
        ] {
            assert!(
                text_center(&output, text).is_some(),
                "{text:?} is not drawn"
            );
        }

        for absorbed in [true, false] {
            let asks = EnvoyAsks {
                expired: vec![expired(
                    ExpiryReason::Superseded,
                    "Old wording?",
                    absorbed,
                    now,
                )],
                ..EnvoyAsks::default()
            };
            let output = after_clicks(&["EXPIRED"], |ui| {
                show(ui, &asks);
            });
            assert!(text_center(&output, "Replaced by a newer question").is_some());
            assert_eq!(text_center(&output, "Restore").is_none(), absorbed);
            assert!(text_center(&output, "Dismiss").is_some());
        }
    }

    #[test]
    fn expired_section_lists_newest_first_and_stays_open_as_rows_leave() {
        let now = crate::control::server::now_ms();
        let mut older = expired(ExpiryReason::Superseded, "Older?", true, now);
        older.expired_at_ms = now - 5 * HOUR;
        let mut asks = EnvoyAsks {
            expired: vec![
                older,
                expired(ExpiryReason::DeadlinePassed, "Newer?", false, now),
            ],
            ..EnvoyAsks::default()
        };
        let mut panel = open_panel();
        let snapshot = ClanSnapshot::default();
        let output = after_clicks(&["EXPIRED"], |ui| {
            panel.show(ui.ctx(), &[], &asks, &snapshot, None);
        });
        let y = |text| text_center(&output, text).unwrap().y;
        assert!(y("Newer?") < y("Older?"));
        // The first Dismiss is the newer row's; drop it as the store would.
        let output = after_clicks(&["EXPIRED", "Dismiss"], |ui| {
            let response = panel.show(ui.ctx(), &[], &asks, &snapshot, None);
            if let Some((id, revision)) = response.dismiss_expired {
                asks.expired
                    .retain(|e| e.report.id != id || e.revision() != revision);
            }
        });
        assert!(text_center(&output, "EXPIRED").is_some());
        assert!(text_center(&output, "Older?").is_some());
        assert!(text_center(&output, "Newer?").is_none());
    }

    #[test]
    fn expired_buttons_wait_out_the_shared_cooldown() {
        let now = crate::control::server::now_ms();
        let asks = EnvoyAsks {
            expired: vec![expired(
                ExpiryReason::DeadlinePassed,
                "Join the call?",
                false,
                now,
            )],
            ..EnvoyAsks::default()
        };
        let inbox = crate::envoy::inbox::Inbox::default();
        for button in ["Dismiss", "Restore"] {
            for (cooldown, clicks) in [(false, 2), (true, 1)] {
                let mut drafts = crate::ui::envoy::DraftsPanel::default();
                let mut panel = open_panel();
                let mut clicked = 0;
                click_labels(&["EXPIRED", button, button], |ui| {
                    let review = cooldown.then_some(EnvoyReview {
                        panel: &mut drafts,
                        drafts: &[],
                        inbox: &inbox,
                        dry_run: true,
                    });
                    let response =
                        panel.show(ui.ctx(), &[], &asks, &ClanSnapshot::default(), review);
                    clicked += usize::from(
                        response.dismiss_expired.is_some() || response.restore_expired.is_some(),
                    );
                    response.record_interaction(&mut drafts, ui.ctx());
                });
                assert_eq!(clicked, clicks, "{button}, cooldown {cooldown}");
            }
        }
    }

    #[test]
    fn an_expired_ask_leaves_the_reports_count_and_restore_and_dismiss_round_trip() {
        use crate::agent_reports::Store;
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join(crate::agent_reports::FILE);
        let report = crate::agent_reports::envoy::ask_report(
            "Ship it?",
            serde_json::json!({"thread": "C123:1791300000.000001"}),
            1,
        );
        let (id, revision) = (
            report.id.clone(),
            report.envoy.as_ref().unwrap().revision.clone(),
        );
        Store::open(&store).unwrap().accept(report).unwrap();
        let expire = || {
            Store::open(&store)
                .unwrap()
                .expire(&id, ExpiryReason::Idle, None, 2)
                .unwrap();
        };
        expire();
        let mut queue =
            crate::attention::AttentionQueue::load(dir.path().join(crate::attention::FILE));
        let snapshot = ClanSnapshot::default();
        let mut panel = Panel::default();
        click_label("Reports (0)", |ui| {
            panel.button(ui, queue.ordered_entries())
        });
        let output = after_clicks(&["EXPIRED"], |ui| {
            panel.show(
                ui.ctx(),
                queue.ordered_entries(),
                queue.asks(),
                &snapshot,
                None,
            );
        });
        assert!(text_center(&output, "No pending reports.").is_some());
        assert!(text_center(&output, "Ship it?").is_some());

        queue.restore_expired(&id, &revision, 3).unwrap();
        assert!(queue.expired().is_empty());
        click_label("Reports (1)", |ui| {
            panel.button(ui, queue.ordered_entries())
        });
        assert_eq!(queue.ordered_entries()[0].report.as_ref().unwrap().id, id);

        expire();
        queue.reload_reports().unwrap();
        queue.dismiss_expired(&id, &revision).unwrap();
        assert!(queue.expired().is_empty());
        assert!(queue.ordered_entries().is_empty());
    }

    #[test]
    fn needs_you_lists_open_reports_in_queue_order() {
        let now = NOW;
        let mut snoozed = report_entry(
            serde_json::json!({"kind":"todo", "summary":"Snoozed", "action":"gcloud auth login"}),
            now,
        );
        snoozed.report.as_mut().unwrap().snoozed_until_ms = Some(now + HOUR);
        let mut answered = envoy_entry();
        answered
            .report
            .as_mut()
            .unwrap()
            .envoy
            .as_mut()
            .unwrap()
            .answer = Some(crate::agent_reports::EnvoyAnswer {
            answer: "yes".into(),
            text: String::new(),
        });
        let mut slot = report_entry(serde_json::json!({"kind":"done", "summary":"Slot"}), now);
        slot.report = None;
        slot.slot = 2;
        let entries = vec![
            report_entry(serde_json::json!({"kind":"question", "summary":"Q"}), now),
            report_entry(serde_json::json!({"kind":"blocked", "summary":"B"}), now),
            report_entry(serde_json::json!({"kind":"done", "summary":"D"}), now),
            snoozed,
            report_entry(
                serde_json::json!({"kind":"todo", "summary":"T", "action":"gcloud auth login"}),
                now,
            ),
            answered,
            envoy_entry(),
            slot,
        ];
        let listed: Vec<_> = needs_you(&entries, now)
            .into_iter()
            .map(|e| {
                e.report
                    .as_ref()
                    .map_or_else(|| format!("slot {}", e.slot), |r| r.summary.clone())
            })
            .collect();
        assert_eq!(listed, ["Q", "B", "T", "Prepare a reply?"]);
    }

    #[test]
    fn needs_you_rows_open_the_reports_window_at_their_card() {
        let question = report_entry(
            serde_json::json!({"kind":"question", "summary":"Round per line?"}),
            1,
        );
        let ask = envoy_entry();
        let entries = vec![question.clone(), ask.clone()];
        let snapshot = ClanSnapshot::default();
        let draw = |ui: &mut Ui| rows(ui, &entries, &EnvoyAsks::default(), &snapshot);
        assert_eq!(
            click_label("All reports", draw).open_reports,
            Some(ReportsTarget::All)
        );
        assert_eq!(
            click_label("Round per line?", draw).open_reports,
            Some(ReportsTarget::Item(question.report.unwrap().id))
        );
        let key = ask.report.unwrap().envoy.unwrap().key;
        assert_eq!(
            click_label("Prepare a reply?", draw).open_reports,
            Some(ReportsTarget::Item(key))
        );
        let none: Vec<Entry> = Vec::new();
        let output = after_clicks(&[], |ui| {
            rows(ui, &none, &EnvoyAsks::default(), &snapshot);
        });
        assert!(text_center(&output, "Nothing needs you").is_some());
    }

    #[test]
    fn needs_you_caps_its_rows_and_points_to_the_rest() {
        let entries: Vec<_> = (0..6)
            .map(|i| {
                report_entry(
                    serde_json::json!({"kind":"question", "summary":format!("Q{i}")}),
                    1,
                )
            })
            .collect();
        let snapshot = ClanSnapshot::default();
        let output = after_clicks(&[], |ui| {
            rows(ui, &entries, &EnvoyAsks::default(), &snapshot);
        });
        assert!(text_center(&output, "Q3").is_some());
        assert!(text_center(&output, "Q4").is_none());
        let more = click_label("2 more in Reports", |ui| {
            rows(ui, &entries, &EnvoyAsks::default(), &snapshot)
        });
        assert_eq!(more.open_reports, Some(ReportsTarget::All));
    }

    #[test]
    fn panel_opens_toggles_and_focuses_an_item() {
        let mut panel = Panel::default();
        panel.toggle();
        assert!(panel.open);
        panel.toggle();
        assert!(!panel.open);
        panel.open();
        assert!(panel.open && panel.focus.is_none());
        panel.close();
        panel.open_at(ReportsTarget::Item("report-1".into()));
        assert!(panel.open && panel.scroll_to_item);
        assert_eq!(panel.focus.as_deref(), Some("report-1"));
    }

    #[test]
    fn the_window_closes_from_its_header() {
        let mut panel = open_panel();
        click_label(&icons::X.to_string(), |ui| {
            panel.show(
                ui.ctx(),
                &[],
                &EnvoyAsks::default(),
                &ClanSnapshot::default(),
                None,
            )
        });
        assert!(!panel.open);
    }

    #[test]
    fn done_rows_wrap_up_and_park_from_their_hover_actions() {
        let snapshot = ClanSnapshot::build(
            &crate::clan::ClanData {
                terminals: vec![crate::orca::Terminal {
                    handle: "Shipped".into(),
                    connected: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            10,
        );
        let entries = vec![report_entry(
            serde_json::json!({"kind":"done", "summary":"Shipped"}),
            NOW,
        )];
        let draw = |ui: &mut Ui| rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, NOW, true);
        let output = after_clicks(&[], |ui| {
            draw(ui);
        });
        assert!(
            text_center(&output, "Wrap up").is_none(),
            "hidden until hover"
        );
        let id = NodeId::terminal("Shipped");
        assert_eq!(
            click_labels(&["Shipped", "Wrap up"], draw).wrap,
            [id.clone()]
        );
        let acknowledged = click_labels(&["Shipped", &more(), "Acknowledge"], draw);
        assert_eq!(acknowledged.acknowledge, [id]);
    }

    #[test]
    fn pull_request_links_read_as_repo_and_number() {
        assert_eq!(
            link_label("https://github.com/acme/demo-app/pull/42"),
            "demo-app#42"
        );
        for other in [
            "https://github.com/acme/demo-app/issues/42",
            "https://example.com/report",
            "/tmp/report.html",
        ] {
            assert_eq!(link_label(other), other);
        }
    }

    /// Hover-only actions stay reachable from the keyboard.
    #[test]
    fn tab_reveals_a_done_rows_actions() {
        let entries = vec![report_entry(
            serde_json::json!({"kind":"done", "summary":"Shipped"}),
            NOW,
        )];
        let ctx = egui::Context::default();
        let tab = || {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec()
        };
        let revealed = (0..8).any(|_| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: tab(),
                    ..Default::default()
                },
                |ui| {
                    rows_at(
                        ui,
                        &entries,
                        &EnvoyAsks::default(),
                        &ClanSnapshot::default(),
                        NOW,
                        true,
                    );
                },
            );
            output.textures_delta.clear();
            text_center(&output, "Wrap up").is_some()
        });
        assert!(revealed);
    }
}
