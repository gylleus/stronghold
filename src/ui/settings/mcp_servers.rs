//! The MCP servers section: each server from the user configs in a card, with its endpoints'
//! states, a Test button, its login row and the details on demand.

use crate::mcp_servers::{EndpointView, Snapshot, Status};
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, Weight, space, ty};
use eframe::egui;

use super::form;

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
    let t = tokens::of(ui);
    let mut out = Actions::default();
    let (dot, lead) = if snapshot.loading {
        (Some(Tone::Info), "Reading configs…".to_owned())
    } else if busy {
        (Some(Tone::Info), "Testing connections…".to_owned())
    } else {
        let n = snapshot.servers.len();
        (None, format!("{n} server{}", if n == 1 { "" } else { "s" }))
    };
    form::status_line(ui, dot, &lead, "", |ui| {
        out.refresh = ui
            .add_enabled(!busy, kit::button(kit::Kind::Secondary, "Refresh").small())
            .clicked();
    });
    for error in &snapshot.errors {
        form::callout(ui, Tone::Danger, error);
    }
    if snapshot.servers.is_empty() && !snapshot.loading {
        ui.add_space(space::LG);
        kit::text(
            ui,
            "No user-configured MCP servers found.",
            ty::UI,
            t.p.text_tertiary,
        );
    }
    for server in &snapshot.servers {
        ui.add_space(space::LG);
        form::card(ui, &format!("mcp_{}", server.name), |ui| {
            form::block(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::MD;
                    kit::text_line(ui, &server.name, ty::LABEL, t.p.text);
                    let presence = if server.presence.len() == 2 {
                        "Claude ✓ · Codex ✓".into()
                    } else {
                        format!("Only in {}", server.presence[0].title())
                    };
                    kit::text_line(ui, &presence, ty::SMALL, t.p.text_tertiary);
                    if server.differs {
                        kit::pill(ui, Tone::Warning, false, "Differs");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(!busy, kit::button(kit::Kind::Secondary, "Test").small())
                            .clicked()
                        {
                            out.test = Some(server.name.clone());
                        }
                    });
                });
                row_actions(ui, server);
                for endpoint in &server.endpoints {
                    endpoint_line(ui, endpoint, now_ms);
                }
                details(ui, &server.name, &server.endpoints);
            });
        });
    }
    out
}

fn endpoint_line(ui: &mut egui::Ui, endpoint: &EndpointView, now_ms: i64) {
    let t = tokens::of(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        kit::text_line(
            ui,
            &format!(
                "{} · {}",
                endpoint.source.title(),
                endpoint.transport.title()
            ),
            ty::UI,
            t.p.text_secondary,
        );
        let tone = match endpoint.status {
            Status::Connected => Tone::Success,
            Status::Failed => Tone::Danger,
            Status::OAuthRequired => Tone::Warning,
            Status::Checking => Tone::Info,
            Status::Unchecked | Status::Disabled => Tone::Neutral,
        };
        kit::pill(ui, tone, tone != Tone::Neutral, &endpoint.pill());
        if let Some(at) = endpoint.last_checked_ms {
            kit::text_line(
                ui,
                &format!("Checked {}s ago", now_ms.saturating_sub(at).max(0) / 1000),
                ty::SMALL,
                t.p.text_tertiary,
            );
        }
    });
}

/// "Details" opens the endpoints' commands, URLs and stderr under the server.
fn details(ui: &mut egui::Ui, name: &str, endpoints: &[EndpointView]) {
    let t = tokens::of(ui);
    let id = ui.make_persistent_id(("mcp_details", name));
    let mut open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let glyph = if open {
        crate::ui::icons::CARET_DOWN
    } else {
        crate::ui::icons::CARET_RIGHT
    };
    if kit::button(kit::Kind::Ghost, "Details")
        .icon(glyph)
        .small()
        .show(ui)
        .clicked()
    {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    if !open {
        return;
    }
    for endpoint in endpoints {
        kit::text_line(
            ui,
            endpoint.source.title(),
            ty::SMALL.weight(Weight::Medium),
            t.p.text_tertiary,
        );
        kit::code_block(ui, None, &endpoint.detail);
        if endpoint.resource_metadata_hint {
            kit::text(
                ui,
                "Server advertised OAuth resource metadata.",
                ty::SMALL,
                t.p.text_secondary,
            );
        }
        if !endpoint.stderr_tail.is_empty() {
            kit::code_block(ui, None, &endpoint.stderr_tail);
        }
    }
}
