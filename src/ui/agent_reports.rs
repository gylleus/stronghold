//! The Reports window: report cards, Envoy items and expired asks.

use std::cell::Cell;

use crate::{
    agent_reports::{EnvoyAsks, EnvoyItemKind, ExpiredAsk, ExpiryReason, Report},
    attention::{
        Entry,
        needs::{ArchiveReason, NeedsKind, Reporter},
        restores::Restores,
    },
    model::{ClanSnapshot, NO_REPO, Node, NodeId, node_repo},
    ui::{
        clan_view::{format_age, format_ago, preview_line},
        icons,
        kit::{self, Face, Kind},
        tokens::{self, Tone, Weight, height, radius, space, ty},
    },
};
use eframe::egui::{
    self, Align, Layout, Margin, Rect, Sense, Ui, collapsing_header::CollapsingState, pos2, vec2,
};

const AVATAR: f32 = 30.0;
/// Room kept free at a done row's right edge for its hover actions.
const DONE_ACTIONS_W: f32 = 120.0;

pub struct EnvoyReview<'a> {
    pub panel: &'a mut crate::ui::envoy::DraftsPanel,
    pub drafts: &'a [crate::envoy::drafts::Draft],
    pub inbox: &'a crate::envoy::inbox::Inbox,
    pub dry_run: bool,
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
    /// An archived report's id.
    pub restore_archived: Option<String>,
    /// An archived report's id; only that report is acknowledged.
    pub dismiss_archived: Option<String>,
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

/// The card the window was opened at; `scroll` clears once a drawn pass scrolled to it.
#[derive(Clone, Copy)]
struct Focus<'a> {
    key: &'a str,
    scroll: &'a Cell<bool>,
}

/// `report`'s scroll flag when it is the focused card.
fn focus_of<'a>(focus: Option<Focus<'a>>, report: &Report) -> Option<&'a Cell<bool>> {
    focus
        .filter(|f| f.key == item_key(report))
        .map(|f| f.scroll)
}

#[derive(Default)]
pub struct Panel {
    open: bool,
    focus: Option<String>,
    scroll_to_item: bool,
    sort: Sort,
    pub error: Option<String>,
}

enum HeaderPick {
    Close,
    AcknowledgeOld,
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

    /// Opens the window scrolled to one card: an Envoy item key or a report id.
    pub fn open_envoy_item(&mut self, key: &str) {
        self.open = true;
        self.focus = Some(key.into());
        self.scroll_to_item = true;
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        entries: &[Entry],
        asks: &EnvoyAsks,
        restores: &Restores,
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
        let (listed, archived) = split(
            sorted(entries, asks, self.sort),
            restores,
            snapshot,
            clock.now,
        );
        let any_old = entries
            .iter()
            .any(|e| crate::wrap_up::old_done(e, clock.now));
        // Folds holding the focused card open, so every report is drawn when focused.
        let focus_listed = self.focus.as_deref().is_some_and(|key| {
            entries
                .iter()
                .any(|e| e.report.as_ref().is_some_and(|r| item_key(r) == key))
        });
        let scroll = Cell::new(self.scroll_to_item);
        let focus = self.focus.as_deref().map(|key| Focus {
            key,
            scroll: &scroll,
        });
        let mut pick = None;
        // Top right, below the top bar, so it doesn't cover the top bar's controls.
        let screen = ctx.content_rect();
        let shown = egui::Window::new("Reports")
            .title_bar(false)
            .pivot(egui::Align2::RIGHT_TOP)
            .default_pos(pos2(
                screen.right() - space::XL,
                screen.top() + height::TOP_BAR + space::XL,
            ))
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(t.p.panel)
                    .inner_margin(0),
            )
            .default_width(520.0)
            .default_height(640.0)
            .min_width(420.0)
            .show(ctx, |ui| {
                pick = header(ui, &mut self.sort, listed.len(), any_old);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin::same(space::XL as i8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = space::MD;
                                if let Some(error) = &self.error {
                                    kit::callout(ui, Tone::Danger, icons::WARNING_CIRCLE, |ui| {
                                        kit::text(ui, error, ty::UI, t.p.text);
                                    });
                                }
                                if listed.is_empty() {
                                    kit::text(ui, "No pending reports.", ty::UI, t.p.text_tertiary);
                                } else {
                                    response = rows_inner(
                                        ui,
                                        &listed,
                                        snapshot,
                                        clock,
                                        Some(restores),
                                        review.as_mut(),
                                        focus,
                                    );
                                }
                                archived_section(
                                    ui,
                                    &archived,
                                    snapshot,
                                    clock,
                                    focus,
                                    &mut response,
                                );
                                let ready =
                                    review.as_ref().is_none_or(|r| r.panel.cooldown_ready(ui));
                                expired_section(ui, &asks.expired, clock.now, ready, &mut response);
                            });
                    });
            });
        match pick {
            Some(HeaderPick::Close) => {
                self.open = false;
                self.focus = None;
            }
            Some(HeaderPick::AcknowledgeOld) => response.acknowledge_old = true,
            None => {}
        }
        // A window's first pass only measures it, so the flag outlives that pass.
        if shown.is_some() {
            self.scroll_to_item = scroll.get() && focus_listed;
        }
        response
    }
}

/// Report entries the list shows, and those that left it by themselves with why.
fn split(
    entries: Vec<Entry>,
    restores: &Restores,
    snapshot: &ClanSnapshot,
    now: i64,
) -> (Vec<Entry>, Vec<(Entry, ArchiveReason)>) {
    let mut listed = Vec::new();
    let mut archived = Vec::new();
    for entry in entries {
        let reason = entry
            .report
            .as_ref()
            .and_then(|r| restores.archive_reason(r, Reporter::of(snapshot, &entry.node_id), now));
        match reason {
            Some(reason) => archived.push((entry, reason)),
            None => listed.push(entry),
        }
    }
    (listed, archived)
}

/// Title and count on the left; sort, the overflow menu and close on the right.
fn header(ui: &mut Ui, sort: &mut Sort, count: usize, any_old: bool) -> Option<HeaderPick> {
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
    kit::count_badge(&mut left, Tone::Neutral, &count.to_string());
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
    if let Some(i) = kit::segmented(&mut right, &SORTS.map(|(_, label)| label), selected) {
        *sort = SORTS[i].0;
    }
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, t.hairline());
    overflow(ui, &more, None, |ui| {
        if menu_item(ui, "Acknowledge older than 24 h", any_old)
            .on_hover_text("Acknowledge done reports only; questions and blockers stay")
            .clicked()
        {
            pick = Some(HeaderPick::AcknowledgeOld);
        }
    });
    pick
}

/// A `···` menu under `button`, right-aligned to it; `id` when the caller checks it's open.
fn overflow(ui: &Ui, button: &egui::Response, id: Option<egui::Id>, items: impl FnOnce(&mut Ui)) {
    let mut popup = egui::Popup::menu(button)
        .align(egui::RectAlign::BOTTOM_END)
        .frame(kit::popover_frame(ui.ctx()))
        .width(220.0);
    if let Some(id) = id {
        popup = popup.id(id);
    }
    popup.show(items);
}

/// One menu entry.
fn menu_item(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        kit::row(
            ui,
            kit::Row {
                title: label,
                subtitle: None,
                selected: false,
                hovered: false,
                height: height::MD,
            },
            |_| {},
            |_| {},
        )
    })
    .inner
}

/// A `···` icon button; returns its response for [`overflow`].
fn more_button(ui: &mut Ui) -> egui::Response {
    kit::icon_button(icons::DOTS)
        .small()
        .show(ui)
        .on_hover_text("More actions")
}

fn start_dwarf_item(ui: &mut Ui, entry: &Entry, snapshot: &ClanSnapshot, response: &mut Response) {
    if menu_item(ui, "Start dwarf", true).clicked() {
        response.start_dwarf = Some(crate::spawn::kickoff::Kickoff::report(entry, snapshot));
    }
}

fn acknowledge_label(closed: bool) -> &'static str {
    if closed { "Dismiss" } else { "Acknowledge" }
}

/// Hover actions that show while the pointer is over their row, their menu is open, or one of
/// them has keyboard focus. Callers lay them out every frame so Tab can reach them.
pub(crate) struct Reveal {
    memo: egui::Id,
    pub shown: bool,
}

impl Reveal {
    pub(crate) fn new(ui: &Ui, row: Rect, id: egui::Id, menu: Option<egui::Id>) -> Self {
        let memo = id.with("reveal_focus");
        let shown = ui.rect_contains_pointer(row)
            || menu.is_some_and(|menu| egui::Popup::is_id_open(ui.ctx(), menu))
            || ui.ctx().data(|d| d.get_temp(memo)).unwrap_or(false);
        Self { memo, shown }
    }

    /// Hides what `ui` paints while not shown; its widgets stay interactive.
    pub(crate) fn apply(&self, ui: &mut Ui) {
        if !self.shown {
            ui.set_opacity(0.0);
        }
    }

    /// Shows the actions from the next frame while one of them has focus.
    pub(crate) fn note_focus(&self, ui: &Ui, focused: bool) {
        if ui.ctx().data(|d| d.get_temp(self.memo)).unwrap_or(false) != focused {
            ui.ctx().data_mut(|d| d.insert_temp(self.memo, focused));
            ui.ctx().request_repaint();
        }
    }
}

/// A needs kind's avatar glyph and tone; the sidebar's "Needs you" rows use it too.
pub(crate) fn kind_look(kind: NeedsKind) -> (char, Tone) {
    match kind {
        NeedsKind::Todo => (icons::KEY, Tone::Accent),
        NeedsKind::Question | NeedsKind::Ask => (icons::QUESTION, Tone::Warning),
        NeedsKind::Blocked | NeedsKind::Stuck | NeedsKind::FailedSend => {
            (icons::WARNING_CIRCLE, Tone::Danger)
        }
        NeedsKind::Draft => (icons::ENVELOPE_SIMPLE, Tone::Warning),
        NeedsKind::Request => (icons::CHAT, Tone::Info),
        NeedsKind::Gate => (icons::SHIELD, Tone::Warning),
    }
}

/// A card's avatar glyph and tone.
fn look(report: &Report) -> (char, Tone) {
    kind_look(
        match (report.envoy.as_ref().map(|i| i.kind), report.kind.as_str()) {
            (Some(EnvoyItemKind::Stuck), _) => NeedsKind::Stuck,
            (Some(EnvoyItemKind::Draft), _) => NeedsKind::Draft,
            (Some(EnvoyItemKind::Ask), _) => NeedsKind::Ask,
            (None, "todo") => NeedsKind::Todo,
            (None, "blocked") => NeedsKind::Blocked,
            _ => NeedsKind::Question,
        },
    )
}

/// The key the Reports window focuses a card by.
fn item_key(report: &Report) -> &str {
    report.envoy.as_ref().map_or(&report.id, |item| &item.key)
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
    let none = Restores::default();
    rows_inner(
        ui,
        entries,
        snapshot,
        Clock { now, asks },
        bulk.then_some(&none),
        review,
        None,
    )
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
    if fold_header(ui, id, "Expired", expired.len(), false, |_| {}) {
        for entry in expired.iter().rev() {
            expired_row(ui, entry, now, ready, response);
        }
    }
}

fn expired_row(ui: &mut Ui, entry: &ExpiredAsk, now: i64, ready: bool, response: &mut Response) {
    let t = tokens::of(ui);
    let target = || (entry.report.id.clone(), entry.revision().to_owned());
    ui.push_id((&entry.report.id, entry.revision()), |ui| {
        card(ui, None, |ui| {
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

/// A collapsible section header (caret, caption, count, `trailing` controls), closed by
/// default and opened by `reveal`. Returns whether it is open.
fn fold_header(
    ui: &mut Ui,
    id: egui::Id,
    title: &str,
    count: usize,
    reveal: bool,
    trailing: impl FnOnce(&mut Ui),
) -> bool {
    let t = tokens::of(ui);
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    if reveal {
        state.set_open(true);
    }
    let caret = if state.is_open() {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    let mut trailing_left = f32::INFINITY;
    let drawn = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::icon_text(ui, caret, 12.0, t.p.text_tertiary);
            kit::section_header(ui, title, Some(&count.to_string()), |ui| {
                trailing(ui);
                trailing_left = ui.min_rect().left();
            });
        })
        .response;
    let mut toggle = drawn.rect;
    toggle.max.x = toggle.max.x.min(trailing_left - space::SM);
    // Registered after the labels, so it takes their clicks; it stops short of the trailing
    // buttons.
    if ui
        .interact(toggle, id.with("toggle"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        state.toggle(ui);
    }
    state.store(ui.ctx());
    state.is_open()
}

/// Whether the focused card is one of `entries`.
fn holds_focus(focus: Option<Focus<'_>>, entries: &[&Entry]) -> bool {
    focus.is_some_and(|f| {
        entries
            .iter()
            .any(|e| e.report.as_ref().is_some_and(|r| item_key(r) == f.key))
    })
}

/// `fyi` folds done reports the user hasn't restored under FYI, with "Wrap up all".
fn rows_inner(
    ui: &mut Ui,
    entries: &[Entry],
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    fyi: Option<&Restores>,
    mut review: Option<&mut EnvoyReview<'_>>,
    focus: Option<Focus<'_>>,
) -> Response {
    let mut response = Response::default();
    let now = clock.now;
    ui.scope(|ui| {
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
                let reveal = holds_focus(focus, &snoozed);
                if fold_header(ui, id, "Snoozed", snoozed.len(), reveal, |_| {}) {
                    for entry in snoozed {
                        todo_card(ui, entry, snapshot, clock, &mut response, focus);
                    }
                }
            }
            ui.add_space(space::LG);
        }
        let (done, current): (Vec<_>, Vec<_>) = entries
            .iter()
            .filter(|e| e.report.as_ref().is_none_or(|r| !r.is_todo()))
            .partition(|e| {
                fyi.is_some_and(|restores| {
                    crate::wrap_up::is_done(e)
                        && e.report
                            .as_ref()
                            .is_some_and(|r| !restores.is_restored(&r.id))
                })
            });
        if !current.is_empty() {
            kit::section_header(ui, "Reports", Some(&current.len().to_string()), |_| {});
        }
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
        if !done.is_empty() {
            ui.add_space(space::XS);
            let id = ui.make_persistent_id("fyi");
            let wrap: Vec<_> = done.iter().map(|e| NodeId(e.node_id.clone())).collect();
            let open = fold_header(ui, id, "FYI", done.len(), holds_focus(focus, &done), |ui| {
                if kit::button(Kind::Ghost, &format!("Wrap up all ({})", wrap.len()))
                    .small()
                    .show(ui)
                    .on_hover_text("Wrap up every done report in FYI")
                    .clicked()
                {
                    response.wrap = wrap.clone();
                }
            });
            if open {
                for entry in done {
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
    });
    if let Some(review) = review {
        response.record_interaction(review.panel, ui.ctx());
    }
    response
}

/// Reports that left the list by themselves, with why and Restore / Dismiss.
fn archived_section(
    ui: &mut Ui,
    archived: &[(Entry, ArchiveReason)],
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    focus: Option<Focus<'_>>,
    response: &mut Response,
) {
    if archived.is_empty() {
        return;
    }
    ui.add_space(space::LG);
    // A fixed id: the count changes as rows are restored or dismissed.
    let id = ui.make_persistent_id("archived");
    let entries: Vec<_> = archived.iter().map(|(e, _)| e).collect();
    if fold_header(
        ui,
        id,
        "Archived",
        archived.len(),
        holds_focus(focus, &entries),
        |_| {},
    ) {
        for (entry, reason) in archived {
            archived_row(ui, entry, *reason, snapshot, clock, focus, response);
        }
    }
}

fn archived_row(
    ui: &mut Ui,
    entry: &Entry,
    reason: ArchiveReason,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    focus: Option<Focus<'_>>,
    response: &mut Response,
) {
    let Some(report) = &entry.report else {
        return;
    };
    let id = NodeId(entry.node_id.clone());
    let lead = lead(entry, &id, snapshot).clone();
    let title = preview_line(&report.summary).unwrap_or_default();
    let subtitle = meta(&[&entry.label, reason.label(), &clock.age(report)]);
    let glyph = if report.kind == "done" {
        icons::CHECK_CIRCLE
    } else {
        look(report).0
    };
    ui.push_id(&report.id, |ui| {
        let row = kit::row(
            ui,
            kit::Row {
                title: &title,
                subtitle: Some(&subtitle),
                selected: false,
                hovered: false,
                height: 42.0,
            },
            |ui| {
                kit::avatar(ui, Face::Icon(glyph), Tone::Neutral, 24.0);
            },
            |ui| {
                if kit::button(Kind::Ghost, "Dismiss")
                    .small()
                    .show(ui)
                    .on_hover_text("Acknowledge report")
                    .clicked()
                {
                    response.dismiss_archived = Some(report.id.clone());
                }
                if kit::button(Kind::Ghost, "Restore")
                    .small()
                    .show(ui)
                    .on_hover_text("Show this report in the list again")
                    .clicked()
                {
                    response.restore_archived = Some(report.id.clone());
                }
                // A live dwarf's old done report: wrapping up needs no Restore first.
                if reason == ArchiveReason::Done
                    && kit::button(Kind::Ghost, "Wrap up")
                        .small()
                        .show(ui)
                        .clicked()
                {
                    response.wrap = vec![id.clone()];
                }
            },
        );
        if row.clicked() && snapshot.node(&lead).is_some() {
            response.select = Some(lead);
        }
        if let Some(scroll) = focus_of(focus, report)
            && scroll.get()
            && !ui.is_sizing_pass()
            && ui.is_visible()
        {
            row.scroll_to_me(Some(Align::Center));
            scroll.set(false);
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Cards and rows

/// A card; the focused one is outlined in the accent and scrolled to once drawn.
fn card<R>(ui: &mut Ui, focus: Option<&Cell<bool>>, body: impl FnOnce(&mut Ui) -> R) -> R {
    let t = tokens::of(ui);
    let mut frame = kit::card_frame(ui.ctx());
    if focus.is_some() {
        frame = frame.stroke(egui::Stroke::new(1.5, t.p.accent));
    }
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::MD + 2.0;
        body(ui)
    });
    if let Some(scroll) = focus
        && scroll.get()
        && !ui.is_sizing_pass()
        && ui.is_visible()
    {
        shown.response.scroll_to_me(Some(Align::Center));
        scroll.set(false);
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
            let title = kit::text(ui, title, ty::LABEL.weight(Weight::Semibold), t.p.text);
            kit::text(ui, meta, ty::SMALL, t.p.text_tertiary);
            if link {
                title
                    .interact(Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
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

/// A report's summary as Markdown; a clicked dwarf link selects that dwarf.
fn summary(
    ui: &mut Ui,
    report: &Report,
    node: Option<&Node>,
    snapshot: &ClanSnapshot,
    response: &mut Response,
) {
    response.select = crate::ui::chat::markdown_with_base(
        ui,
        &report.summary,
        &|id| snapshot.node(id).is_some(),
        node.and_then(|n| n.worktree_path.as_deref())
            .map(std::path::Path::new),
    )
    .or(response.select.take());
}

/// A report's link; opening it records the node it came from.
fn url_link(ui: &mut Ui, url: &str, from: Option<&NodeId>, response: &mut Response) {
    if ui.link(url).clicked() {
        response.open = Some(url.to_owned());
        response.open_node = from.cloned();
    }
}

/// Joins a meta line's non-empty parts.
fn meta(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The node's repo, or empty. `node_repo` names a gone node without one "closed", which the
/// meta line already says.
fn repo(node: Option<&Node>, snapshot: &ClanSnapshot) -> String {
    node.map(|n| node_repo(n, snapshot))
        .filter(|r| r != NO_REPO && r != "closed")
        .unwrap_or_default()
}

fn todo_card(
    ui: &mut Ui,
    entry: &Entry,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
    focus: Option<Focus<'_>>,
) {
    let t = tokens::of(ui);
    let now = clock.now;
    let report = entry.report.as_ref().expect("todo report");
    let id = NodeId(entry.node_id.clone());
    let node = snapshot.node(&id);
    let live = node.is_some_and(|n| n.live) && !entry.handle.is_empty();
    ui.push_id(&report.id, |ui| {
        card(ui, focus_of(focus, report), |ui| {
            let (glyph, tone) = look(report);
            let head = card_head(
                ui,
                tone,
                glyph,
                &entry.label,
                &meta(&[&repo(node, snapshot), &clock.age(report), presence(false, node)]),
                node.is_some(),
            );
            if head.clicked() {
                response.select = Some(id.clone());
            }
            summary(ui, report, node, snapshot, response);
            if let Some(action) = &report.action {
                if crate::notify::agent::is_web_url(action) {
                    url_link(ui, action, Some(&id), response);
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
                overflow(ui, &more, None, |ui| {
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
                    start_dwarf_item(ui, entry, snapshot, response);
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
            if let Some(url) = &report.url {
                url_link(ui, url, Some(&id), response);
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
    focus: Option<Focus<'_>>,
) {
    let Some(report) = &entry.report else {
        slot_row(ui, entry, snapshot, clock.now, response);
        return;
    };
    if report.envoy.is_some() {
        envoy_row(ui, entry, snapshot, clock, response, review, focus);
        return;
    }
    let id = NodeId(entry.node_id.clone());
    let lead = lead(entry, &id, snapshot);
    let node = snapshot.node(lead);
    let target = Target {
        entry,
        report,
        id: &id,
        lead,
        node,
        closed: entry.failure_run().is_none() && node.is_none_or(|n| !n.live),
    };
    ui.push_id((&entry.node_id, true), |ui| {
        if report.kind == "done" {
            done_row(ui, &target, snapshot, clock, response);
        } else {
            report_card(ui, &target, snapshot, clock, response, focus);
        }
    });
}

/// What clicking a report selects: a failed run's coordinator, else the reporter `id`.
fn lead<'a>(entry: &Entry, id: &'a NodeId, snapshot: &'a ClanSnapshot) -> &'a NodeId {
    entry
        .failure_run()
        .and_then(|run| snapshot.run(run))
        .and_then(|r| r.coordinator.as_ref())
        .unwrap_or(id)
}

/// A plain report and the node its actions go to.
struct Target<'a> {
    entry: &'a Entry,
    report: &'a Report,
    /// The reporting node: acknowledge, wrap up, park.
    id: &'a NodeId,
    /// What clicking selects: a failed run's coordinator, else the reporter.
    lead: &'a NodeId,
    node: Option<&'a Node>,
    closed: bool,
}

impl Target<'_> {
    /// "closed" or "parked" for the meta line.
    fn presence(&self) -> &'static str {
        presence(self.closed, self.node)
    }
}

fn presence(closed: bool, node: Option<&Node>) -> &'static str {
    if closed {
        "closed"
    } else if node.is_some_and(Node::is_parked) {
        "parked"
    } else {
        ""
    }
}

/// A question or blocker.
fn report_card(
    ui: &mut Ui,
    target: &Target,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
    focus: Option<Focus<'_>>,
) {
    let report = target.report;
    let (glyph, tone) = look(report);
    card(ui, focus_of(focus, report), |ui| {
        let meta = meta(&[
            &repo(target.node, snapshot),
            &clock.age(report),
            target.presence(),
        ]);
        let head = card_head(
            ui,
            tone,
            glyph,
            &target.entry.label,
            &meta,
            target.node.is_some(),
        );
        if head.clicked() {
            response.select = Some(target.lead.clone());
        }
        indented(ui, |ui| {
            summary(ui, report, target.node, snapshot, response);
            if let Some(url) = &report.url {
                url_link(ui, url, Some(target.id), response);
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
                    response.select = Some(target.lead.clone());
                }
                if kit::button(Kind::Ghost, acknowledge_label(target.closed))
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
                overflow(ui, &more, None, |ui| {
                    start_dwarf_item(ui, target.entry, snapshot, response);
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
                summary(ui, target.report, target.node, snapshot, response);
                done_meta(ui, target, &repo(target.node, snapshot), clock, response);
                ui.add_space(space::MD);
            });
        })
        .response;
    let rect = Rect::from_min_max(full.min, pos2(full.right(), drawn.rect.bottom()));
    let menu = ui.id().with("done_menu");
    let reveal = Reveal::new(ui, rect, ui.id(), Some(menu));
    if reveal.shown {
        ui.painter().set(
            background,
            egui::epaint::RectShape::filled(rect, radius::MD, t.p.hover),
        );
    }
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
    reveal.apply(&mut right);
    right.spacing_mut().item_spacing.x = space::SM;
    let more = more_button(&mut right);
    let wrap = kit::button(Kind::Secondary, "Wrap up")
        .small()
        .show(&mut right);
    if wrap.clicked() {
        response.wrap = vec![target.id.clone()];
    }
    reveal.note_focus(ui, wrap.has_focus() || more.has_focus());
    overflow(ui, &more, Some(menu), |ui| {
        if menu_item(ui, acknowledge_label(target.closed), true)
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
        start_dwarf_item(ui, target.entry, snapshot, response);
    });
}

/// "dwarf · age · link" on one line (the repo when there's no link): the dwarf selects, the
/// link opens and is cut short last.
fn done_meta(ui: &mut Ui, target: &Target, repo: &str, clock: Clock<'_>, response: &mut Response) {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let dwarf = kit::text_line(ui, &target.entry.label, ty::SMALL, t.p.text_tertiary);
        if target.node.is_some()
            && dwarf
                .interact(Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            response.select = Some(target.lead.clone());
        }
        let rest = meta(&[
            if target.report.url.is_some() {
                ""
            } else {
                repo
            },
            &clock.age(target.report),
            target.presence(),
        ]);
        kit::text_line(ui, &format!(" · {rest}"), ty::SMALL, t.p.text_tertiary);
        if let Some(url) = &target.report.url {
            kit::text_line(ui, " · ", ty::SMALL, t.p.text_tertiary);
            if kit::text_line(ui, &link_label(url), ty::SMALL, t.p.accent_text)
                .interact(Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(url)
                .clicked()
            {
                response.open = Some(url.clone());
                response.open_node = Some(target.id.clone());
            }
        }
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
    let id = NodeId(entry.node_id.clone());
    let queued = format!("queued {}", format_ago(now, entry.queued_at_ms));
    let slot = entry.slot.to_string();
    let row = ui.push_id((&entry.node_id, false), |ui| {
        kit::row(
            ui,
            kit::Row {
                title: &entry.label,
                subtitle: Some(&queued),
                selected: false,
                hovered: false,
                height: 42.0,
            },
            |ui| {
                kit::avatar(ui, Face::Initials(&slot), Tone::Neutral, 24.0);
            },
            |_| {},
        )
    });
    if row.inner.clicked() && snapshot.node(&id).is_some() {
        response.select = Some(id);
    }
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
    focus: Option<Focus<'_>>,
) {
    let t = tokens::of(ui);
    let report = entry.report.as_ref().expect("report");
    let item = report.envoy.as_ref().expect("Envoy item");
    let node = snapshot
        .nodes
        .iter()
        .find(|n| n.kind == crate::model::NodeKind::Envoy && n.live);
    ui.push_id(&report.id, |ui| {
        card(ui, focus_of(focus, report), |ui| {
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
                if let Some(url) = &report.url {
                    url_link(ui, url, node.map(|n| &n.id), response);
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
    fn the_window_shows_readable_reports_with_links_and_dismissal() {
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
            // No agent is live, so liveness is unknown and nothing archives as closed.
            let snapshot = ClanSnapshot::default();
            let mut panel = open_panel();
            // Done reports fold under FYI.
            let fyi: &[&str] = if kind == "done" { &["FYI"] } else { &[] };
            let opened = click_labels(&[fyi, &["https://example.com/report"]].concat(), |ui| {
                panel.show(
                    ui.ctx(),
                    &entries,
                    &EnvoyAsks::default(),
                    &Restores::default(),
                    &snapshot,
                    None,
                )
            });
            assert_eq!(opened.open.as_deref(), Some("https://example.com/report"));
            assert_eq!(opened.open_node, Some(NodeId::terminal("gone")));
            // A done row shows its actions on hover; the card's `···` is the only one in rows.
            let (start, dismiss): (&[&str], &[&str]) = if kind == "done" {
                (
                    &["FYI", "Please read this report", &more(), "Start dwarf"],
                    &["FYI", "Please read this report", &more(), "Dismiss"],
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

    /// A clan where only `live` handles have a live terminal.
    fn clan(live: &[&str]) -> ClanSnapshot {
        ClanSnapshot::build(
            &crate::clan::ClanData {
                terminals: live
                    .iter()
                    .map(|handle| crate::orca::Terminal {
                        handle: (*handle).into(),
                        connected: true,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
            10,
        )
    }

    fn reports(specs: &[(&str, &str, i64)]) -> Vec<Entry> {
        specs
            .iter()
            .map(|(handle, kind, at_ms)| {
                let mut args =
                    serde_json::json!({"kind": kind, "summary": format!("{kind} from {handle}")});
                if *kind == "todo" {
                    args["action"] = "gcloud auth login".into();
                }
                let report = crate::agent_reports::Report::new(
                    &args,
                    crate::review::mark::Origin {
                        terminal_handle: Some((*handle).into()),
                        ..Default::default()
                    },
                    *at_ms,
                )
                .unwrap();
                Entry {
                    node_id: report.node_id.clone(),
                    handle: (*handle).into(),
                    label: format!("Dwarf {handle}"),
                    slot: 0,
                    queued_at_ms: *at_ms,
                    report: Some(report),
                }
            })
            .collect()
    }

    #[test]
    fn closed_dwarves_and_old_done_reports_archive_with_restore_dismiss_and_wrap_up() {
        let now = crate::control::server::now_ms();
        let entries = reports(&[
            ("live", "question", now - HOUR),
            ("closed", "question", now - 2 * DAY_MS),
            ("recent", "done", now - HOUR),
            ("old", "done", now - 5 * DAY_MS),
        ]);
        let snapshot = clan(&["live", "recent", "old"]);
        let id = |i: usize| entries[i].report.as_ref().unwrap().id.clone();
        let mut panel = open_panel();
        let mut show = |ui: &mut Ui| {
            panel.show(
                ui.ctx(),
                &entries,
                &EnvoyAsks::default(),
                &Restores::default(),
                &snapshot,
                None,
            )
        };
        let output = after_clicks(&["FYI", "ARCHIVED"], |ui| {
            show(ui);
        });
        let drawn = texts(&output);
        for text in [
            "Dwarf closed · dwarf closed · age 2d",
            "Dwarf old · done · age 5d",
            "Wrap up all (1)",
        ] {
            assert!(drawn.iter().any(|t| t == text), "{text:?} is not drawn");
        }
        let y = |text| text_center(&output, text).unwrap().y;
        assert!(y("question from live") < y("FYI"));
        assert!(y("done from recent") < y("ARCHIVED"));
        assert!(y("ARCHIVED") < y("question from closed"));
        assert!(
            !drawn
                .iter()
                .any(|t| t.starts_with("Wrap up all (") && t != "Wrap up all (1)"),
            "Wrap up all counts FYI only"
        );

        let restored = click_labels(&["ARCHIVED", "Restore"], &mut show);
        assert_eq!(restored.restore_archived, Some(id(1)));
        let dismissed = click_labels(&["ARCHIVED", "Dismiss"], &mut show);
        assert_eq!(dismissed.dismiss_archived, Some(id(1)));
        assert!(dismissed.acknowledge.is_empty(), "never by node");
        let wrapped = click_labels(&["ARCHIVED", "Wrap up"], &mut show);
        assert_eq!(
            wrapped.wrap,
            [NodeId::terminal("old")],
            "a Done row wraps up"
        );
        let all = click_labels(&["Wrap up all (1)"], &mut show);
        assert_eq!(all.wrap, [NodeId::terminal("recent")]);
        // Closed sessions archive themselves; the bulk dismissal is gone.
        let menu = after_clicks(&[&more()], |ui| {
            show(ui);
        });
        assert!(text_center(&menu, "Acknowledge older than 24 h").is_some());
        assert!(!texts(&menu).iter().any(|t| t.starts_with("Dismiss all")));
    }

    /// The header's count badge: the digits drawn level with the "Reports" title.
    fn header_count(output: &egui::FullOutput) -> String {
        let title = text_center(output, "Reports").unwrap();
        crate::ui::test_util::shapes(output)
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t)
                    if t.galley.text().chars().all(|c| c.is_ascii_digit())
                        && (t.pos.y + t.galley.size().y / 2.0 - title.y).abs() < 4.0
                        && t.pos.x > title.x =>
                {
                    Some(t.galley.text().to_owned())
                }
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn archived_reports_leave_the_header_count_and_a_restore_survives_a_frame() {
        let now = crate::control::server::now_ms();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::attention::FILE);
        let mut store =
            crate::agent_reports::Store::open(&path.with_file_name(crate::agent_reports::FILE))
                .unwrap();
        for entry in reports(&[
            ("live", "question", now - HOUR),
            ("closed", "blocked", now - DAY_MS),
        ]) {
            store.accept(entry.report.unwrap()).unwrap();
        }
        drop(store);
        let mut queue = crate::attention::AttentionQueue::load(path.clone());
        let snapshot = clan(&["live"]);
        let mut panel = open_panel();
        let mut panel_for_click = open_panel();
        let mut frame = |queue: &crate::attention::AttentionQueue, clicks: &[&str]| {
            after_clicks(clicks, |ui| {
                panel.show(
                    ui.ctx(),
                    queue.ordered_entries(),
                    queue.asks(),
                    queue.restores(),
                    &snapshot,
                    None,
                );
            })
        };
        let output = frame(&queue, &[]);
        assert_eq!(header_count(&output), "1");
        let response = click_labels(&["ARCHIVED", "Restore"], |ui| {
            panel_for_click.show(
                ui.ctx(),
                queue.ordered_entries(),
                queue.asks(),
                queue.restores(),
                &snapshot,
                None,
            )
        });
        let id = response.restore_archived.unwrap();
        queue.restore_archived(&id, now).unwrap();
        let output = frame(&queue, &[]);
        assert_eq!(header_count(&output), "2");
        assert!(text_center(&output, "ARCHIVED").is_none());
        assert!(text_center(&output, "blocked from closed").is_some());
        let reloaded = crate::attention::AttentionQueue::load(path);
        let output = frame(&reloaded, &[]);
        assert_eq!(header_count(&output), "2", "the restore survives a reload");
    }

    #[test]
    fn parked_dwarves_read_parked_on_cards_and_todos() {
        let now = crate::control::server::now_ms();
        let mut entries = reports(&[("napping", "question", now - HOUR)]);
        entries.append(&mut reports(&[("dozing", "todo", now - HOUR)]));
        let mut snapshot = clan(&["napping", "dozing"]);
        for node in &mut snapshot.nodes {
            node.parked_at_ms = Some(now - DAY_MS);
        }
        let output = after_clicks(&[], |ui| {
            rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, now, true);
        });
        let parked = texts(&output)
            .into_iter()
            .filter(|t| t.ends_with("· parked"))
            .count();
        assert_eq!(parked, 2, "{:?}", texts(&output));
    }

    #[test]
    fn focusing_an_archived_report_opens_its_fold() {
        let now = crate::control::server::now_ms();
        let entries = reports(&[("closed", "question", now - HOUR)]);
        let snapshot = clan(&["live"]);
        let mut panel = Panel::default();
        panel.open_envoy_item(&entries[0].report.as_ref().unwrap().id);
        let output = after_clicks(&[], |ui| {
            panel.show(
                ui.ctx(),
                &entries,
                &EnvoyAsks::default(),
                &Restores::default(),
                &snapshot,
                None,
            );
        });
        assert!(text_center(&output, "question from closed").is_some());
        assert!(!panel.scroll_to_item, "the scroll landed");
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
        // The window draws at the real time.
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

        // Done reports fold under FYI, so the window's order shows between two questions.
        let entries = &[
            entries[0].clone(),
            report_entry(
                serde_json::json!({"kind":"question", "summary":"New question"}),
                now - HOUR,
            ),
        ];
        let snapshot = ClanSnapshot::default();
        let mut panel = open_panel();
        for (label, sort, first, second) in [
            ("Oldest", Sort::Oldest, "Old question", "New question"),
            ("Newest", Sort::Newest, "New question", "Old question"),
            ("Priority", Sort::Priority, "Old question", "New question"),
        ] {
            let output = after_clicks(&[label], |ui| {
                panel.show(
                    ui.ctx(),
                    entries,
                    &asks,
                    &Restores::default(),
                    &snapshot,
                    None,
                );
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
        let mut show = |ui: &mut Ui, asks: &EnvoyAsks| {
            panel.show(ui.ctx(), &[], asks, &Restores::default(), &snapshot, None)
        };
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
            panel.show(ui.ctx(), &[], &asks, &Restores::default(), &snapshot, None);
        });
        let y = |text| text_center(&output, text).unwrap().y;
        assert!(y("Newer?") < y("Older?"));
        // The first Dismiss is the newer row's; drop it as the store would.
        let output = after_clicks(&["EXPIRED", "Dismiss"], |ui| {
            let response = panel.show(ui.ctx(), &[], &asks, &Restores::default(), &snapshot, None);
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
                    let response = panel.show(
                        ui.ctx(),
                        &[],
                        &asks,
                        &Restores::default(),
                        &ClanSnapshot::default(),
                        review,
                    );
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
        let mut panel = open_panel();
        let output = after_clicks(&["EXPIRED"], |ui| {
            panel.show(
                ui.ctx(),
                queue.ordered_entries(),
                queue.asks(),
                &Restores::default(),
                &snapshot,
                None,
            );
        });
        assert!(text_center(&output, "No pending reports.").is_some());
        assert!(text_center(&output, "Ship it?").is_some());
        assert_eq!(header_count(&output), "0");

        queue.restore_expired(&id, &revision, 3).unwrap();
        assert!(queue.expired().is_empty());
        let output = after_clicks(&[], |ui| {
            panel.show(
                ui.ctx(),
                queue.ordered_entries(),
                queue.asks(),
                &Restores::default(),
                &snapshot,
                None,
            );
        });
        assert_eq!(header_count(&output), "1");
        assert_eq!(queue.ordered_entries()[0].report.as_ref().unwrap().id, id);

        expire();
        queue.reload_reports().unwrap();
        queue.dismiss_expired(&id, &revision).unwrap();
        assert!(queue.expired().is_empty());
        assert!(queue.ordered_entries().is_empty());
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
        panel.open_envoy_item("report-1");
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
                &Restores::default(),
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
        let draw =
            |ui: &mut Ui| rows_at(ui, &entries, &EnvoyAsks::default(), &snapshot, NOW, false);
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
            std::slice::from_ref(&id)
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
                        false,
                    );
                },
            );
            output.textures_delta.clear();
            text_center(&output, "Wrap up").is_some()
        });
        assert!(revealed);
    }

    /// egui draws ID clashes into debug builds; the window must not have any.
    #[test]
    fn the_reports_window_has_no_id_clashes() {
        let report = |kind: &str, summary: &str| {
            let mut args = serde_json::json!({"kind": kind, "summary": summary});
            if kind == "todo" {
                args["action"] = "gcloud auth login".into();
                args["action_type"] = "command".into();
            }
            report_entry(args, NOW)
        };
        let entries = vec![
            report("done", "D1"),
            report("done", "D2"),
            report("question", "Q"),
            report("blocked", "B"),
            report("todo", "T"),
            envoy_entry(),
        ];
        let clashes = |output: &egui::FullOutput| {
            texts(output)
                .into_iter()
                .filter(|t| t.contains("widget ID"))
                .collect::<Vec<_>>()
        };
        let cards = after_clicks(&["FYI", "D1"], |ui| {
            rows_at(
                ui,
                &entries,
                &EnvoyAsks::default(),
                &ClanSnapshot::default(),
                NOW,
                true,
            );
        });
        assert!(text_center(&cards, "Wrap up").is_some());
        assert_eq!(clashes(&cards), Vec::<String>::new());
        let mut panel = open_panel();
        // The window draws at the real time, so every report but the live question archives.
        let snapshot = clan(&["Q", "D2"]);
        let window = after_clicks(&["ARCHIVED"], |ui| {
            panel.show(
                ui.ctx(),
                &entries,
                &EnvoyAsks::default(),
                &Restores::default(),
                &snapshot,
                None,
            );
        });
        assert!(text_center(&window, "D2").is_some());
        assert!(text_center(&window, "D1").is_some());
        assert_eq!(clashes(&window), Vec::<String>::new());
    }
}
