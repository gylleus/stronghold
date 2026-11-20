//! A tool call waiting for Karl's approval: a card with what it would do and the three answers;
//! once answered, one quiet line.

use eframe::egui::{self, Id, Margin, Sense, Ui, pos2, vec2};
use egui::collapsing_header::CollapsingState;

use super::tools::{MAX_DETAIL_CHARS, mono_text, pretty};
use super::{ChatAction, looks_like_node};
use crate::chat::permissions::{
    DESTRUCTIVE_TOOLS, own_tool, short_tool_name, summarize_input, truncate,
};
use crate::chat::transcript::{Decision, PermissionCard};
use crate::model::NodeId;
use crate::ui::icons;
use crate::ui::kit::{self, Kind};
use crate::ui::tokens::{self, Tone, Weight, radius, space, ty};

pub(super) fn card(
    ui: &mut Ui,
    card: &PermissionCard,
    names: &dyn Fn(&NodeId) -> Option<String>,
    actions: &mut Vec<ChatAction>,
) {
    let t = tokens::of(ui);
    let request = &card.request;
    let name = short_tool_name(&request.tool_name);
    if let Some(decision) = card.decision {
        decided(ui, &name, decision);
        return;
    }
    let reaches_agents =
        own_tool(&request.tool_name).is_some_and(|t| DESTRUCTIVE_TOOLS.contains(&t));
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::MD + 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::MD;
            kit::icon_text(ui, icons::SHIELD, 17.0, t.tone(Tone::Warning));
            kit::text(ui, &format!("Allow {name}?"), ty::LABEL, t.p.text);
        });
        if reaches_agents {
            kit::text(
                ui,
                "This acts on agents as the King; they treat it as your instruction.",
                ty::UI,
                t.p.text_secondary,
            );
        }
        if let Some(description) = &request.description {
            kit::text(ui, description, ty::UI, t.p.text_secondary);
        }
        well(ui, request, names);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            let mut decide = |decision| {
                actions.push(ChatAction::Decide {
                    request_id: request.request_id.clone(),
                    decision,
                });
            };
            if ui.add(kit::button(Kind::Primary, "Approve")).clicked() {
                decide(Decision::Allow);
            }
            if ui
                .add(kit::button(Kind::Secondary, "Always allow in this chat"))
                .on_hover_text("Approve, and don't ask again for this tool in this chat")
                .clicked()
            {
                decide(Decision::AlwaysAllow);
            }
            if ui.add(kit::button(Kind::Ghost, "Deny")).clicked() {
                decide(Decision::Deny);
            }
        });
    });
}

/// The input's fields as a key/value list, then the whole input behind a disclosure.
fn well(
    ui: &mut Ui,
    request: &crate::chat::protocol::PermissionRequest,
    names: &dyn Fn(&NodeId) -> Option<String>,
) {
    let t = tokens::of(ui);
    egui::Frame::new()
        .fill(t.p.sunken)
        .corner_radius(radius::MD)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::SM;
            let fields = summarize_input(&request.input, 240);
            let key_width = fields
                .iter()
                .map(|(key, _)| kit::galley(ui, key, ty::SMALL, t.p.text).size().x)
                .fold(32.0_f32, f32::max)
                .min(120.0)
                + space::LG;
            for (key, value) in &fields {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(key_width, ty::UI.line_height.unwrap_or(18.0)),
                        Sense::hover(),
                    );
                    let g = kit::galley(ui, key, ty::SMALL, t.p.text_tertiary);
                    ui.painter().galley(
                        pos2(rect.left(), rect.center().y - g.size().y / 2.0),
                        g,
                        t.p.text,
                    );
                    ui.vertical(|ui| field_value(ui, key, value, names));
                });
            }
            full_input(ui, request);
        });
}

/// Ids, paths and commands in mono; a node id also names its dwarf.
fn field_value(ui: &mut Ui, key: &str, value: &str, names: &dyn Fn(&NodeId) -> Option<String>) {
    let t = tokens::of(ui);
    let mono = key == "command" || !value.contains(char::is_whitespace);
    kit::text(ui, value, if mono { ty::MONO } else { ty::UI }, t.p.text);
    if looks_like_node(value)
        && let Some(name) = names(&NodeId(value.to_owned())).filter(|n| n != value)
    {
        kit::text(ui, &name, ty::SMALL, t.p.text_secondary);
    }
}

fn full_input(ui: &mut Ui, request: &crate::chat::protocol::PermissionRequest) {
    let t = tokens::of(ui);
    let mut state = CollapsingState::load_with_default_open(
        ui.ctx(),
        Id::new(("perm_input", &request.request_id)),
        false,
    );
    let label = kit::galley(
        ui,
        "Full input",
        ty::SMALL.weight(Weight::Medium),
        t.p.text_secondary,
    );
    let (rect, response) =
        ui.allocate_exact_size(vec2(label.size().x + 18.0, 20.0), Sense::click());
    let caret = if state.is_open() {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    let cy = rect.center().y;
    kit::paint_icon(
        ui.painter(),
        pos2(rect.left() + 6.0, cy),
        caret,
        12.0,
        t.p.text_tertiary,
    );
    ui.painter().galley(
        pos2(rect.left() + 18.0, cy - label.size().y / 2.0),
        label,
        t.p.text,
    );
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        state.toggle(ui);
    }
    state.show_body_unindented(ui, |ui| {
        mono_text(ui, &truncate(&pretty(&request.input), MAX_DETAIL_CHARS));
    });
}

/// An answered card: what was decided, on one quiet line.
fn decided(ui: &mut Ui, name: &str, decision: Decision) {
    let t = tokens::of(ui);
    let (glyph, color, text) = match decision {
        Decision::Allow => (icons::CHECK, t.p.success, format!("Approved {name}")),
        Decision::AlwaysAllow => (
            icons::CHECK,
            t.p.success,
            format!("Approved {name} (always, this chat)"),
        ),
        Decision::Deny => (icons::X, t.p.danger, format!("Denied {name}")),
        Decision::Cancelled => (
            icons::X,
            t.p.text_tertiary,
            format!("{name}: request cancelled"),
        ),
        Decision::Auto => (
            icons::CHECK,
            t.p.success,
            format!("Approved {name} (auto mode)"),
        ),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::icon_text(ui, glyph, 13.0, color);
        kit::text_line(ui, &text, ty::SMALL, t.p.text_tertiary);
    });
}
