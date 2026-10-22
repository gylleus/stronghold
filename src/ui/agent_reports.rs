//! Report cards shared by the attention list and selected dwarf.

use crate::{
    attention::Entry,
    model::{ClanSnapshot, NodeId},
};
use eframe::egui::{self, Ui};

#[derive(Default)]
pub struct Response {
    pub select: Option<NodeId>,
    pub acknowledge: Option<NodeId>,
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
        false,
    )
}

pub fn list(ui: &mut Ui, entries: &[Entry], snapshot: &ClanSnapshot) -> Response {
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
                        .small_button("✕")
                        .on_hover_text("Acknowledge report")
                        .clicked()
                {
                    response.acknowledge = Some(id.clone());
                }
            });
            if let Some(report) = &entry.report {
                ui.weak(crate::wrap_up::age(report.at_ms, now));
                ui.add(egui::Label::new(&report.summary).wrap());
                if report.kind == "done" {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Acknowledge").clicked() {
                            response.acknowledge = Some(id.clone());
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
