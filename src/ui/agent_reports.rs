//! Report cards shared by the Reports window and Clan sidebar.

use crate::{
    agent_reports::{EnvoyAsks, ExpiredAsk, ExpiryReason, Report},
    attention::Entry,
    model::{ClanSnapshot, NodeId},
    ui::clan_view::format_age,
};
use eframe::egui::{self, Ui};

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
    /// An expired ask's `(id, revision)`.
    pub restore_envoy: Option<(String, String)>,
    pub dismiss_expired: Option<(String, String)>,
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
pub enum Sort {
    #[default]
    Priority,
    Newest,
    Oldest,
}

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
        Sort::Newest => reports.sort_by_key(|e| std::cmp::Reverse(activity(e))),
        Sort::Oldest => reports.sort_by_key(activity),
    }
    reports
}

/// When rows are drawn, and the asks' freshness their age lines read.
#[derive(Clone, Copy)]
struct Clock<'a> {
    now: i64,
    asks: &'a EnvoyAsks,
}

impl Clock<'_> {
    /// `age 3d`, then `active 5h ago` and `due in 4h` or `overdue` when known.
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
        let clock = Clock {
            now: crate::control::server::now_ms(),
            asks,
        };
        let shown = egui::Window::new("Reports")
            .open(&mut self.open)
            .default_width(480.0)
            .default_height(420.0)
            .vscroll(true)
            .show(ctx, |ui| {
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                let reports = sorted(entries, asks, self.sort);
                if reports.is_empty() {
                    ui.weak("No pending reports.");
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Sort");
                        ui.selectable_value(&mut self.sort, Sort::Priority, "Priority")
                            .on_hover_text("Questions and blockers first");
                        ui.selectable_value(&mut self.sort, Sort::Newest, "Newest")
                            .on_hover_text("Most recent activity first");
                        ui.selectable_value(&mut self.sort, Sort::Oldest, "Oldest")
                            .on_hover_text("Least recent activity first");
                    });
                    response = rows_inner(
                        ui,
                        &reports,
                        snapshot,
                        clock,
                        true,
                        review.as_mut(),
                        self.focus.as_deref().map(|key| (key, self.scroll_to_item)),
                    );
                }
                let ready = review.as_ref().is_none_or(|r| r.panel.cooldown_ready(ui));
                expired_section(ui, &asks.expired, clock.now, ready, &mut response);
            });
        if !self.open {
            self.focus = None;
        }
        if shown.is_some() {
            self.scroll_to_item = false;
        }
        response
    }
}

pub fn rows(ui: &mut Ui, entries: &[Entry], asks: &EnvoyAsks, snapshot: &ClanSnapshot) -> Response {
    rows_at(
        ui,
        entries,
        asks,
        snapshot,
        crate::control::server::now_ms(),
        true,
    )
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

/// Envoy asks that closed unanswered, newest expiry first.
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
    ui.separator();
    // A fixed id: the count in the title changes as rows are restored or dismissed.
    egui::CollapsingHeader::new(format!("Expired ({})", expired.len()))
        .id_salt("envoy_expired")
        .show(ui, |ui| {
            for entry in expired.iter().rev() {
                expired_row(ui, entry, now, ready, response);
            }
        });
}

fn expired_row(ui: &mut Ui, entry: &ExpiredAsk, now: i64, ready: bool, response: &mut Response) {
    let target = || (entry.report.id.clone(), entry.revision().to_owned());
    ui.push_id(target(), |ui| {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(expiry_reason(entry));
                ui.weak(format!(
                    "expired {} ago · age {}",
                    format_age(now - entry.expired_at_ms),
                    format_age(now - entry.meta.created_ms)
                ));
            });
            ui.label(&entry.report.summary);
            if let Some(note) = &entry.note {
                ui.weak(format!("Note: {note}"));
            }
            ui.horizontal_wrapped(|ui| {
                // An absorbed ask's id lives on in the card that replaced it.
                if !entry.absorbed
                    && ui
                        .add_enabled(ready, egui::Button::new("Restore").small())
                        .on_hover_text("Reopen this question in Reports")
                        .clicked()
                {
                    response.restore_envoy = Some(target());
                }
                if ui
                    .add_enabled(ready, egui::Button::new("Dismiss").small())
                    .on_hover_text("Delete this expired question")
                    .clicked()
                {
                    response.dismiss_expired = Some(target());
                }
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
    let todos: Vec<_> = entries
        .iter()
        .filter(|e| e.report.as_ref().is_some_and(|r| r.is_todo()))
        .collect();
    if !todos.is_empty() {
        ui.strong("For Karl to do");
        for entry in todos
            .iter()
            .filter(|e| !e.report.as_ref().unwrap().snoozed(now))
        {
            todo_row(ui, entry, snapshot, clock, &mut response);
        }
        let snoozed: Vec<_> = todos
            .iter()
            .filter(|e| e.report.as_ref().unwrap().snoozed(now))
            .collect();
        if !snoozed.is_empty() {
            egui::CollapsingHeader::new(format!("Snoozed ({})", snoozed.len())).show(ui, |ui| {
                for entry in snoozed {
                    todo_row(ui, entry, snapshot, clock, &mut response);
                }
            });
        }
        ui.separator();
        ui.strong("Reports");
    }
    let entries: Vec<_> = entries
        .iter()
        .filter(|e| e.report.as_ref().is_none_or(|r| !r.is_todo()))
        .collect();
    if bulk {
        let closed_reports: Vec<_> = entries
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
            .collect();
        if !closed_reports.is_empty()
            && ui
                .button(format!("Dismiss all closed ({})", closed_reports.len()))
                .on_hover_text(
                    "Acknowledge all reports from closed agents, including questions and blockers",
                )
                .clicked()
        {
            response.acknowledge = closed_reports;
        }

        let done: Vec<_> = entries
            .iter()
            .filter(|e| crate::wrap_up::is_done(e))
            .map(|e| NodeId(e.node_id.clone()))
            .collect();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !done.is_empty(),
                    egui::Button::new(format!("Wrap up all done ({})", done.len())),
                )
                .clicked()
            {
                response.wrap = done;
            }
            if ui
                .add_enabled(
                    entries.iter().any(|e| crate::wrap_up::old_done(e, now)),
                    egui::Button::new("Acknowledge older than 24 h"),
                )
                .on_hover_text("Acknowledge done reports only; questions and blockers stay")
                .clicked()
            {
                response.acknowledge_old = true;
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
        egui::CollapsingHeader::new(format!("Waiting to wrap ({})", waiting.len()))
            .default_open(false)
            .show(ui, |ui| {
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
            });
    }
    if let Some(review) = review {
        response.record_interaction(review.panel, ui.ctx());
    }
    response
}

fn todo_row(
    ui: &mut Ui,
    entry: &Entry,
    snapshot: &ClanSnapshot,
    clock: Clock<'_>,
    response: &mut Response,
) {
    let now = clock.now;
    let report = entry.report.as_ref().expect("todo report");
    let id = NodeId(entry.node_id.clone());
    let node = snapshot.node(&id);
    let live = node.is_some_and(|n| n.live) && !entry.handle.is_empty();
    ui.push_id(&report.id, |ui| {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(node.is_some(), egui::Button::selectable(false, &entry.label)).clicked() {
                    response.select = Some(id.clone());
                }
                if ui.small_button("Start dwarf").clicked() {
                    response.start_dwarf = Some(crate::spawn::kickoff::Kickoff::report(entry, snapshot));
                }
            });
            ui.weak(clock.age(report));
            response.select = crate::ui::chat::markdown_with_base(ui, &report.summary, &|id| snapshot.node(id).is_some(), node.and_then(|n| n.worktree_path.as_deref()).map(std::path::Path::new)).or(response.select.take());
            if let Some(action) = &report.action {
                if crate::notify::agent::is_web_url(action) {
                    if ui.link(action).clicked() {
                        response.open = Some(action.clone());
                        response.open_node = Some(id.clone());
                    }
                } else {
                    ui.add(egui::Label::new(egui::RichText::new(action).monospace()).wrap());
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(live, egui::Button::new("Done")).on_hover_text("Tell the dwarf Karl did it, then clear this item").clicked() {
                        response.complete_todo = Some(report.id.clone());
                    }
                    if ui.small_button("Snooze 1 h").clicked() {
                        response.snooze = Some(report.id.clone());
                    }
                    if ui.small_button(if report.command().is_some() { "Copy command" } else { "Copy step" }).clicked() {
                        ui.ctx().copy_text(action.clone());
                    }
                    if let Some(command) = report.command()
                        && ui.add_enabled(live, egui::Button::new("Run in terminal").small())
                            .on_hover_text("Review in the chat, then run with the agent's native ! command. Done is separate.").clicked() {
                        response.run_command = Some((id.clone(), command.into()));
                    }
                });
            }
            if !live {
                ui.weak("Dwarf unavailable; Done needs a live terminal to deliver the message.");
                if ui.small_button("Dismiss").clicked() {
                    response.acknowledge.push(id.clone());
                }
            }
            if report.snoozed(now) {
                ui.weak(format!("Snoozed for {} more min", (report.snoozed_until_ms.unwrap() - now + 59_999) / 60_000));
            }
            if let Some(url) = &report.url
                && ui.link(url).clicked() {
                response.open = Some(url.clone());
                response.open_node = Some(id.clone());
            }
        });
    });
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
    if entry.report.as_ref().is_some_and(|r| r.envoy.is_some()) {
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
    ui.push_id((&entry.node_id, entry.report.is_some()), |ui| {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                let badge = entry
                    .report
                    .as_ref()
                    .map_or_else(|| entry.slot.to_string(), |r| r.badge().into());
                let title = format!(
                    "{badge} {}{}",
                    entry.label,
                    if closed { " · closed" } else { "" }
                );
                let text = egui::RichText::new(title).color(if closed {
                    ui.visuals().weak_text_color()
                } else {
                    ui.visuals().text_color()
                });
                if ui
                    .add_enabled(node.is_some(), egui::Button::selectable(false, text))
                    .clicked()
                {
                    response.select = Some(focus.clone());
                }
                if entry.report.as_ref().is_some_and(|r| r.kind != "done")
                    && ui
                        .small_button(if closed { "Dismiss" } else { "Acknowledge" })
                        .on_hover_text("Acknowledge report")
                        .clicked()
                {
                    response.acknowledge.push(id.clone());
                }
            });
            if entry.report.is_none() {
                ui.weak(format!(
                    "queued {} ago",
                    format_age(clock.now - entry.queued_at_ms)
                ));
            }
            if let Some(report) = &entry.report {
                if ui.small_button("Start dwarf").clicked() {
                    response.start_dwarf =
                        Some(crate::spawn::kickoff::Kickoff::report(entry, snapshot));
                }
                ui.weak(clock.age(report));
                response.select = crate::ui::chat::markdown_with_base(
                    ui,
                    &report.summary,
                    &|id| snapshot.node(id).is_some(),
                    node.and_then(|n| n.worktree_path.as_deref())
                        .map(std::path::Path::new),
                )
                .or(response.select.take());
                if report.kind == "done" {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .small_button(if closed { "Dismiss" } else { "Acknowledge" })
                            .on_hover_text("Acknowledge report")
                            .clicked()
                        {
                            response.acknowledge.push(id.clone());
                        }
                        if ui.small_button("Wrap up").clicked() {
                            response.wrap = vec![id.clone()];
                        }
                        if ui
                            .add_enabled(
                                node.is_some_and(|n| crate::park::refusal(n).is_none()),
                                egui::Button::new("Park").small(),
                            )
                            .clicked()
                        {
                            response.park = Some(id.clone());
                        }
                    });
                }
                if let Some(url) = &report.url
                    && ui.link(url).clicked()
                {
                    response.open = Some(url.clone());
                    response.open_node = Some(id.clone());
                }
            }
        });
    });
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
    let report = entry.report.as_ref().expect("report");
    let item = report.envoy.as_ref().expect("Envoy item");
    let node = snapshot
        .nodes
        .iter()
        .find(|n| n.kind == crate::model::NodeKind::Envoy && n.live);
    ui.push_id(&report.id, |ui| {
        let focused = focus.is_some_and(|(key, _)| key == item.key);
        let mut frame = egui::Frame::group(ui.style());
        if focused {
            frame = frame.stroke(ui.visuals().selection.stroke);
        }
        let card = frame.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(node.is_some(), egui::Button::new("? Envoy"))
                    .clicked()
                {
                    response.select = node.map(|n| n.id.clone());
                }
                ui.weak(item.severity.title());
                if item.kind == crate::agent_reports::EnvoyItemKind::Ask
                    && ui
                        .small_button(if item.drafts.is_empty() {
                            "Acknowledge"
                        } else {
                            "Dismiss question"
                        })
                        .on_hover_text(if item.drafts.is_empty() {
                            "Close silently without answering the Envoy"
                        } else {
                            "Close the question silently; pending drafts stay"
                        })
                        .clicked()
                {
                    response.close_envoy = Some((report.id.clone(), item.revision.clone()));
                }
            });
            ui.weak(clock.age(report));
            ui.label(report.summary_at(clock.now));
            if !item.context.is_empty() {
                ui.label(&item.context);
            }
            if let Some(thread) = &item.thread {
                ui.weak(thread);
            }
            if let Some(url) = &report.url
                && ui.link(url).clicked()
            {
                response.open = Some(url.clone());
                response.open_node = node.map(|n| n.id.clone());
            }
            if item.superseded_answer {
                ui.label("Your earlier answer wasn't sent: the question changed");
            }
            if let Some(answer) = &item.answer {
                ui.label(format!(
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
                ));
                ui.weak(if node.is_some() {
                    "Waiting for the Envoy's empty prompt."
                } else {
                    "Waiting for an Envoy session to start."
                });
            } else if item.kind == crate::agent_reports::EnvoyItemKind::Ask {
                let edit_id = ui.make_persistent_id(("envoy-reply", &report.id));
                let mut text = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<String>(edit_id).unwrap_or_default());
                ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .id(edit_id)
                        .hint_text("Reply to Envoy…")
                        .desired_rows(2)
                        .char_limit(4000),
                );
                ui.horizontal_wrapped(|ui| {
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
                                egui::Button::new(label),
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
                    ui.weak("Your answer will wait for an Envoy session to start.");
                }
            }
            for member in &item.drafts {
                ui.separator();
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
                        ui.weak("Draft unavailable; reopen the Inbox to check its status.");
                    }
                } else {
                    ui.label(format!("{}: {}", member.destination, member.first_line));
                }
                if ui.button("Open in Envoy Inbox").clicked() {
                    response.open_envoy_draft = Some(member.payload_ref.clone());
                }
            }
            if let Some(stuck) = &item.stuck {
                ui.horizontal_wrapped(|ui| {
                    for fix in &stuck.fixes {
                        let label = match fix {
                            crate::envoy::EnvoyFix::DeliverNow => "Deliver now",
                            crate::envoy::EnvoyFix::OpenEnvoy => "Open the Envoy",
                        };
                        if ui.button(label).clicked() {
                            response.envoy_fix = Some(*fix);
                        }
                    }
                });
            }
        });
        if focused && focus.is_some_and(|(_, scroll)| scroll) {
            card.response.scroll_to_me(Some(egui::Align::Center));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_reports::AskMeta;
    use crate::ui::test_util::{after_clicks, click_label, click_labels, text_center};
    use crate::wrap_up::DAY_MS;

    const HOUR: i64 = 3_600_000;
    const NOW: i64 = 10 * DAY_MS;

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
        let kickoff = click_label("Start dwarf", |ui| {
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
        let step = click_label("Copy step", |ui| {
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
            let started = click_label("Start dwarf", |ui| {
                panel.show(ui.ctx(), &entries, &EnvoyAsks::default(), &snapshot, None)
            });
            let kickoff = started.start_dwarf.unwrap();
            assert!(kickoff.context.contains("Please read this report"));
            assert_eq!(kickoff.link, "https://example.com/report");
            assert!(started.acknowledge.is_empty());
            let dismissed = click_label("Dismiss", |ui| {
                panel.show(ui.ctx(), &entries, &EnvoyAsks::default(), &snapshot, None)
            });
            assert_eq!(dismissed.acknowledge, [NodeId::terminal("gone")]);
        }
    }

    #[test]
    fn sidebar_offers_individual_and_bulk_closed_report_dismissal() {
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
        let single = click_label("Dismiss", |ui| {
            rows(ui, &entries, &EnvoyAsks::default(), &snapshot)
        });
        assert_eq!(single.acknowledge, vec![NodeId::terminal("closed-a")]);
        let bulk = click_label("Dismiss all closed (2)", |ui| {
            rows(ui, &entries, &EnvoyAsks::default(), &snapshot)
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

    fn expired(reason: ExpiryReason, question: &str, absorbed: bool, now: i64) -> ExpiredAsk {
        let mut report = envoy_entry().report.unwrap();
        report.summary = question.into();
        ExpiredAsk {
            report,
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

    /// The last of a few headless frames of `draw`.
    fn drawn(mut draw: impl FnMut(&mut Ui)) -> egui::FullOutput {
        let ctx = egui::Context::default();
        let frame = |i: u8| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    time: Some(f64::from(i) / 60.0),
                    ..Default::default()
                },
                &mut draw,
            );
            output.textures_delta.clear();
            output
        };
        (0..3).map(frame).last().unwrap()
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
        let output = drawn(|ui| {
            rows_at(ui, &entries, &asks, &ClanSnapshot::default(), NOW, false);
        });
        for text in [
            "age 3d",
            "age 2h",
            "age 3d · active 5h ago · due in 4h",
            "queued 20m ago",
        ] {
            assert!(
                text_center(&output, text).is_some(),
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
        asks.meta
            .insert(report.id.clone(), AskMeta::at(report.at_ms));
        asks.meta.get_mut(&report.id).unwrap().last_activity_ms = now - 1;
        let entries = vec![
            report_entry(
                serde_json::json!({"kind":"done", "summary":"Recent done"}),
                now - HOUR,
            ),
            report_entry(
                serde_json::json!({"kind":"question", "summary":"Old question"}),
                now - 2 * HOUR,
            ),
            ask,
        ];
        let order = |sort| {
            sorted(&entries, &asks, sort)
                .into_iter()
                .map(|e| e.report.unwrap().summary)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            order(Sort::Priority),
            ["Recent done", "Old question", "Busy ask?"]
        );
        assert_eq!(
            order(Sort::Newest),
            ["Busy ask?", "Recent done", "Old question"]
        );
        assert_eq!(
            order(Sort::Oldest),
            ["Old question", "Recent done", "Busy ask?"]
        );

        let entries = &entries[..2];
        let snapshot = ClanSnapshot::default();
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        for (label, sort, first, second) in [
            ("Oldest", Sort::Oldest, "Old question", "Recent done"),
            ("Newest", Sort::Newest, "Recent done", "Old question"),
            ("Priority", Sort::Priority, "Recent done", "Old question"),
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
        let now = NOW;
        for (reason, text) in [
            (ExpiryReason::KarlReplied, "Karl replied in the thread"),
            (ExpiryReason::DeadlinePassed, "Deadline passed"),
            (ExpiryReason::Idle, "No activity for 3 days"),
            (ExpiryReason::Superseded, "Replaced by a newer question"),
            (ExpiryReason::Answered, "Answered (Envoy recheck)"),
            (ExpiryReason::Moot, "No longer relevant (Envoy recheck)"),
            (ExpiryReason::Other, "Expired"),
        ] {
            assert_eq!(expiry_reason(&expired(reason, "Q?", false, now)), text);
        }
        let mut one_day = expired(ExpiryReason::Idle, "Q?", false, now);
        one_day.meta.last_activity_ms = one_day.expired_at_ms - DAY_MS - HOUR;
        assert_eq!(expiry_reason(&one_day), "No activity for 1 day");
    }

    #[test]
    fn expired_section_routes_restore_and_dismiss_and_never_restores_an_absorbed_ask() {
        let now = crate::control::server::now_ms();
        let snapshot = ClanSnapshot::default();
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let mut idle = expired(ExpiryReason::Idle, "Ship the fix today?", false, now);
        idle.note = Some("Thread went quiet".into());
        let target = (idle.report.id.clone(), idle.revision().to_owned());
        let mut asks = EnvoyAsks::default();
        asks.expired.push(idle);
        let mut show =
            |ui: &mut Ui, asks: &EnvoyAsks| panel.show(ui.ctx(), &[], asks, &snapshot, None);
        let restored = click_labels(&["Expired (1)", "Restore"], |ui| show(ui, &asks));
        assert_eq!(restored.restore_envoy, Some(target.clone()));
        assert!(restored.dismiss_expired.is_none());
        let dismissed = click_labels(&["Expired (1)", "Dismiss"], |ui| show(ui, &asks));
        assert_eq!(dismissed.dismiss_expired, Some(target));
        assert!(dismissed.restore_envoy.is_none());
        let output = after_clicks(&["Expired (1)"], |ui| {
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

        // Replaced by a newer ask in its thread (absorbed) vs closed as superseded by the Envoy.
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
            let output = after_clicks(&["Expired (1)"], |ui| {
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
        let mut older = expired(ExpiryReason::DeadlinePassed, "Older?", false, now);
        older.expired_at_ms = now - 5 * HOUR;
        let mut asks = EnvoyAsks {
            expired: vec![
                older,
                expired(ExpiryReason::DeadlinePassed, "Newer?", false, now),
            ],
            ..EnvoyAsks::default()
        };
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let snapshot = ClanSnapshot::default();
        let output = after_clicks(&["Expired (2)"], |ui| {
            panel.show(ui.ctx(), &[], &asks, &snapshot, None);
        });
        let y = |text| text_center(&output, text).unwrap().y;
        assert!(y("Newer?") < y("Older?"));
        // The first Dismiss is the newer row's; the app drops it, as here.
        let output = after_clicks(&["Expired (2)", "Dismiss"], |ui| {
            let response = panel.show(ui.ctx(), &[], &asks, &snapshot, None);
            if let Some((id, revision)) = response.dismiss_expired {
                asks.expired
                    .retain(|e| e.report.id != id || e.revision() != revision);
            }
        });
        assert!(text_center(&output, "Expired (1)").is_some());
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
        for (cooldown, dismissals) in [(false, 2), (true, 1)] {
            let mut drafts = crate::ui::envoy::DraftsPanel::default();
            let mut panel = Panel {
                open: true,
                ..Panel::default()
            };
            let mut dismissed = 0;
            click_labels(&["Expired (1)", "Dismiss", "Dismiss"], |ui| {
                let review = cooldown.then_some(EnvoyReview {
                    panel: &mut drafts,
                    drafts: &[],
                    inbox: &inbox,
                    dry_run: true,
                });
                let response = panel.show(ui.ctx(), &[], &asks, &ClanSnapshot::default(), review);
                dismissed += usize::from(response.dismiss_expired.is_some());
                response.record_interaction(&mut drafts, ui.ctx());
            });
            assert_eq!(dismissed, dismissals, "cooldown {cooldown}");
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
        let output = after_clicks(&["Expired (1)"], |ui| {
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

        queue.restore_envoy(&id, &revision, 3).unwrap();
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
}
