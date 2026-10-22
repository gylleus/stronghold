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
}

pub fn rows(ui: &mut Ui, entries: &[Entry], snapshot: &ClanSnapshot) -> Response {
    let mut response = Response::default();
    for entry in entries {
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
                    if entry.report.is_some()
                        && ui
                            .small_button("✕")
                            .on_hover_text("Acknowledge report")
                            .clicked()
                    {
                        response.acknowledge = Some(id.clone());
                    }
                });
                if let Some(report) = &entry.report {
                    ui.add(egui::Label::new(&report.summary).wrap());
                    if let Some(url) = &report.url
                        && ui.link(url).clicked()
                    {
                        response.open = Some(url.clone());
                    }
                }
            });
        });
    }
    response
}
