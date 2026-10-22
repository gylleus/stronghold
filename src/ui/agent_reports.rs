//! Report cards in the Clan sidebar's attention list.

use crate::{
    attention::Entry,
    model::{ClanSnapshot, NodeId},
};
use eframe::egui::{self, Ui};

#[derive(Default)]
pub struct Response {
    pub select: Option<NodeId>,
    pub acknowledge: Vec<NodeId>,
    pub open: Option<String>,
    pub wrap: Vec<NodeId>,
    pub park: Option<NodeId>,
    pub acknowledge_old: bool,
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
                    "Acknowledge reports from closed agents and remove them from the hold",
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
    let node = snapshot.node(&id);
    let closed = node.is_none_or(|n| !n.live);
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
                if ui.selectable_label(false, text).clicked() {
                    response.select = Some(id.clone());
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
        let mut snapshot = ClanSnapshot::default();
        snapshot.apply_reports(&entries);
        snapshot
            .nodes
            .iter_mut()
            .find(|n| n.id.as_str() == "term:live")
            .unwrap()
            .live = true;
        let single = click_label("Dismiss", |ui| rows(ui, &entries, &snapshot));
        assert_eq!(single.acknowledge, vec![NodeId::terminal("closed-a")]);
        let bulk = click_label("Dismiss all closed (2)", |ui| rows(ui, &entries, &snapshot));
        assert_eq!(
            bulk.acknowledge,
            vec![NodeId::terminal("closed-a"), NodeId::terminal("closed-b")]
        );
    }
}
