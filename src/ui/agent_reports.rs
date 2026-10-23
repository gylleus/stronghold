//! Report cards shared by the Reports window and Clan sidebar.

use crate::{
    attention::Entry,
    model::{ClanSnapshot, NodeId},
};
use eframe::egui::{self, Ui};

#[derive(Default)]
pub struct Response {
    pub select: Option<NodeId>,
    pub start_dwarf: Option<crate::spawn::kickoff::Kickoff>,
    pub acknowledge: Vec<NodeId>,
    pub open: Option<String>,
    pub open_node: Option<NodeId>,
    pub wrap: Vec<NodeId>,
    pub park: Option<NodeId>,
    pub acknowledge_old: bool,
}

#[derive(Default)]
pub struct Panel {
    open: bool,
}

impl Panel {
    pub fn button(&mut self, ui: &mut Ui, entries: &[Entry]) {
        let count = entries.iter().filter(|e| e.report.is_some()).count();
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
        snapshot: &ClanSnapshot,
    ) -> Response {
        let mut response = Response::default();
        egui::Window::new("Reports")
            .open(&mut self.open)
            .default_width(480.0)
            .default_height(420.0)
            .vscroll(true)
            .show(ctx, |ui| {
                let reports: Vec<_> = entries
                    .iter()
                    .filter(|e| e.report.is_some())
                    .cloned()
                    .collect();
                if reports.is_empty() {
                    ui.weak("No pending reports.");
                } else {
                    response = rows(ui, &reports, snapshot);
                }
            });
        response
    }
}

pub fn rows(ui: &mut Ui, entries: &[Entry], snapshot: &ClanSnapshot) -> Response {
    rows_at(
        ui,
        entries,
        snapshot,
        crate::control::server::now_ms(),
        true,
    )
}

pub fn rows_at(
    ui: &mut Ui,
    entries: &[Entry],
    snapshot: &ClanSnapshot,
    now: i64,
    bulk: bool,
) -> Response {
    let mut response = Response::default();
    if bulk {
        let closed_reports: Vec<_> = entries
            .iter()
            .filter(|e| {
                e.report.is_some()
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
        row(ui, entry, snapshot, now, &mut response);
    }
    if !waiting.is_empty() {
        egui::CollapsingHeader::new(format!("Waiting to wrap ({})", waiting.len()))
            .default_open(false)
            .show(ui, |ui| {
                for entry in waiting {
                    row(ui, entry, snapshot, now, &mut response);
                }
            });
    }
    response
}

fn row(ui: &mut Ui, entry: &Entry, snapshot: &ClanSnapshot, now: i64, response: &mut Response) {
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
            if let Some(report) = &entry.report {
                if ui.small_button("Start dwarf").clicked() {
                    response.start_dwarf =
                        Some(crate::spawn::kickoff::Kickoff::report(entry, snapshot));
                }
                ui.weak(crate::wrap_up::age(report.at_ms, now));
                ui.add(egui::Label::new(&report.summary).wrap());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::click_label;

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
                panel.show(ui.ctx(), &entries, &snapshot)
            });
            let opened = click_label("https://example.com/report", |ui| {
                panel.show(ui.ctx(), &entries, &snapshot)
            });
            assert_eq!(opened.open.as_deref(), Some("https://example.com/report"));
            assert_eq!(opened.open_node, Some(NodeId::terminal("gone")));
            let started = click_label("Start dwarf", |ui| {
                panel.show(ui.ctx(), &entries, &snapshot)
            });
            let kickoff = started.start_dwarf.unwrap();
            assert!(kickoff.context.contains("Please read this report"));
            assert_eq!(kickoff.link, "https://example.com/report");
            assert!(started.acknowledge.is_empty());
            let dismissed = click_label("Dismiss", |ui| panel.show(ui.ctx(), &entries, &snapshot));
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
        let single = click_label("Dismiss", |ui| rows(ui, &entries, &snapshot));
        assert_eq!(single.acknowledge, vec![NodeId::terminal("closed-a")]);
        let bulk = click_label("Dismiss all closed (2)", |ui| rows(ui, &entries, &snapshot));
        assert_eq!(
            bulk.acknowledge,
            vec![NodeId::terminal("closed-a"), NodeId::terminal("closed-b")]
        );
    }
}
