use crate::mcp_servers::{Snapshot, Status};
use eframe::egui::{self, RichText};

#[derive(Default)]
pub struct Actions {
    pub refresh: bool,
    pub test: Option<String>,
}

pub fn section(ui: &mut egui::Ui, snapshot: &Snapshot, busy: bool, now_ms: i64) -> Actions {
    section_with_actions(ui, snapshot, busy, now_ms, |_, _| {})
}

pub fn section_with_actions(
    ui: &mut egui::Ui,
    snapshot: &Snapshot,
    busy: bool,
    now_ms: i64,
    mut row_actions: impl FnMut(&mut egui::Ui, &crate::mcp_servers::ServerView),
) -> Actions {
    let mut out = Actions::default();
    ui.label("Servers from your Claude and Codex user configs.");
    ui.horizontal(|ui| {
        out.refresh = ui
            .add_enabled(!busy, egui::Button::new("Refresh"))
            .clicked();
        if snapshot.loading {
            ui.spinner();
            ui.weak("Reading configs…");
        } else if busy {
            ui.spinner();
            ui.weak("Testing connections…");
        }
    });
    for error in &snapshot.errors {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    if snapshot.servers.is_empty() && !snapshot.loading {
        ui.weak("No user-configured MCP servers found.");
    }
    ui.add_space(8.0);
    for server in &snapshot.servers {
        ui.push_id(&server.name, |ui| {
            egui::Frame::group(ui.style())
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.strong(&server.name);
                        row_actions(ui, server);
                        let presence = if server.presence.len() == 2 {
                            "Claude ✓ · Codex ✓".into()
                        } else {
                            format!("Only in {}", server.presence[0].title())
                        };
                        ui.weak(presence);
                        if server.differs {
                            ui.colored_label(ui.visuals().warn_fg_color, "Differs");
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!busy, egui::Button::new("Test")).clicked() {
                                out.test = Some(server.name.clone());
                            }
                        });
                    });
                    for endpoint in &server.endpoints {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!(
                                "{} · {}",
                                endpoint.source.title(),
                                endpoint.transport.title()
                            ));
                            let color = match endpoint.status {
                                Status::Connected => {
                                    if ui.visuals().dark_mode {
                                        egui::Color32::from_rgb(120, 210, 160)
                                    } else {
                                        egui::Color32::from_rgb(20, 110, 60)
                                    }
                                }
                                Status::Failed => {
                                    if ui.visuals().dark_mode {
                                        egui::Color32::from_rgb(255, 155, 155)
                                    } else {
                                        egui::Color32::from_rgb(168, 36, 36)
                                    }
                                }
                                Status::OAuthRequired => {
                                    if ui.visuals().dark_mode {
                                        egui::Color32::from_rgb(245, 191, 104)
                                    } else {
                                        egui::Color32::from_rgb(138, 76, 0)
                                    }
                                }
                                _ => ui.visuals().weak_text_color(),
                            };
                            egui::Frame::new()
                                .fill(color.gamma_multiply(0.12))
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(7, 3))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(endpoint.pill()).color(color));
                                });
                            if let Some(at) = endpoint.last_checked_ms {
                                ui.weak(format!(
                                    "Checked {}s ago",
                                    now_ms.saturating_sub(at).max(0) / 1000
                                ));
                            }
                        });
                    }
                    egui::CollapsingHeader::new("Details")
                        .id_salt("details")
                        .show(ui, |ui| {
                            for endpoint in &server.endpoints {
                                ui.weak(endpoint.source.title());
                                ui.label(RichText::new(&endpoint.detail).monospace());
                                if endpoint.resource_metadata_hint {
                                    ui.label("Server advertised OAuth resource metadata.");
                                }
                                if !endpoint.stderr_tail.is_empty() {
                                    ui.label(RichText::new(&endpoint.stderr_tail).monospace());
                                }
                            }
                        });
                });
        });
        ui.add_space(6.0);
    }
    out
}
