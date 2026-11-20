//! Tool calls in a conversation: a row each, runs grouped, details on click.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, Galley, Id, Layout, Margin, Rect, Response, RichText, Sense, Ui,
    UiBuilder, Vec2, pos2, vec2,
};
use egui::collapsing_header::CollapsingState;
use serde_json::Value;

use crate::chat::permissions::{short_tool_name, truncate};
use crate::chat::transcript::ToolCall;
use crate::ui::icons;
use crate::ui::kit;
use crate::ui::tokens::{self, Font, Tone, Weight, height, radius, space, ty};

/// Longest tool input or result shown in full.
pub(super) const MAX_DETAIL_CHARS: usize = 4000;
const ROW_HEIGHT: f32 = height::MD;
const HEADER_HEIGHT: f32 = 26.0;
const GROUP_MARGIN: f32 = space::XS;
/// Details line up with the tool name, past the icon.
const DETAIL_INSET: i8 = 28;

/// The height of `n` tool rows, folded details, before they are drawn.
pub(super) fn estimate(n: usize) -> f32 {
    let rows = n as f32 * ROW_HEIGHT;
    if n > 1 {
        rows + HEADER_HEIGHT + 2.0 * GROUP_MARGIN
    } else {
        rows
    }
}

/// A run of tool calls in one hairline container whose "N tool calls" header folds it.
pub(super) fn tool_group(ui: &mut Ui, calls: &[&ToolCall]) {
    let t = tokens::of(ui);
    let mut state = CollapsingState::load_with_default_open(
        ui.ctx(),
        Id::new(("chat_tools", &calls[0].id)),
        true,
    );
    egui::Frame::new()
        .stroke(t.hairline())
        .corner_radius(radius::MD)
        .inner_margin(Margin::same(GROUP_MARGIN as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let label = format!("{} tool calls", calls.len());
            let width = ui.available_width();
            if disclosure(ui, &label, state.is_open(), vec2(width, HEADER_HEIGHT)).clicked() {
                state.toggle(ui);
            }
            state.show_body_unindented(ui, |ui| {
                for call in calls {
                    tool_row(ui, call);
                }
            });
        });
}

/// A caret and `label` in a `size` row; the caller folds what it opens.
pub(super) fn disclosure(ui: &mut Ui, label: &str, open: bool, size: Vec2) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let caret = if open {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    let cy = rect.center().y;
    kit::paint_icon(
        ui.painter(),
        pos2(rect.left() + 8.0, cy),
        caret,
        12.0,
        t.p.text_tertiary,
    );
    let g = kit::galley(
        ui,
        label,
        ty::SMALL.weight(Weight::Medium),
        t.p.text_secondary,
    );
    ui.painter()
        .galley(pos2(rect.left() + 20.0, cy - g.size().y / 2.0), g, t.p.text);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One tool call; a click shows its input and result below it.
pub(super) fn tool_row(ui: &mut Ui, call: &ToolCall) -> Response {
    let mut state =
        CollapsingState::load_with_default_open(ui.ctx(), Id::new(("chat_tool", &call.id)), false);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        state.toggle(ui);
    }
    paint_row(ui, rect, call, response.hovered());
    state.show_body_unindented(ui, |ui| details(ui, call));
    response
}

fn paint_row(ui: &mut Ui, rect: Rect, call: &ToolCall, hovered: bool) {
    let t = tokens::of(ui);
    if hovered {
        ui.painter().rect_filled(rect, radius::SM, t.p.hover);
    }
    let cy = rect.center().y;
    kit::paint_icon(
        ui.painter(),
        pos2(rect.left() + 14.0, cy),
        tool_icon(&call.name),
        15.0,
        t.p.text_tertiary,
    );
    let (status, status_color) = match &call.result {
        None => (icons::HOURGLASS_HIGH, t.p.text_tertiary),
        Some(r) if r.is_error => (icons::X, t.p.danger),
        Some(_) => (icons::CHECK, t.p.success),
    };
    let mut right = rect.right() - 6.0 - 14.0;
    kit::paint_icon(
        ui.painter(),
        pos2(right + 7.0, cy),
        status,
        14.0,
        status_color,
    );
    if call.auto {
        let mut pill = ui.new_child(
            UiBuilder::new()
                .max_rect(rect.with_max_x(right - space::MD))
                .layout(Layout::right_to_left(Align::Center)),
        );
        right = kit::pill(&mut pill, Tone::Accent, false, "auto")
            .rect
            .left();
    }
    let painter = ui.painter();
    let title = title(call);
    let x = rect.left() + f32::from(DETAIL_INSET);
    let max = right - space::MD - x;
    let name = elided(ui, &title.name, ty::LABEL, t.p.text, max);
    let name_w = name.size().x;
    painter.galley(pos2(x, cy - name.size().y / 2.0), name, t.p.text);
    if let Some(summary) = title.summary {
        let x = x + name_w + space::MD;
        let (font, color) = if title.prose {
            (ty::SMALL, t.p.text_secondary)
        } else {
            (ty::MONO_SMALL, t.p.text_tertiary)
        };
        let g = elided(ui, &summary, font, color, right - space::MD - x);
        painter.galley(pos2(x, cy - g.size().y / 2.0), g, color);
    }
}

/// `s` on one line, cut with … to `max` points.
fn elided(ui: &Ui, s: &str, f: Font, color: Color32, max: f32) -> Arc<Galley> {
    let one_line = s.replace(['\n', '\r'], " ");
    let mut job = kit::job(ui.ctx(), &one_line, f, color, max.max(0.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    ui.painter().layout_job(job)
}

fn details(ui: &mut Ui, call: &ToolCall) {
    let t = tokens::of(ui);
    egui::Frame::new()
        .inner_margin(Margin {
            left: DETAIL_INSET,
            right: 6,
            top: 2,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::XS;
            if let Some(input) = &call.input {
                kit::caption(ui, "Input");
                detail_block(ui, &truncate(&pretty(input), MAX_DETAIL_CHARS));
            }
            match &call.result {
                Some(result) => {
                    kit::caption(ui, if result.is_error { "Error" } else { "Result" });
                    detail_block(ui, &truncate(&pretty_text(&result.text), MAX_DETAIL_CHARS));
                }
                None => {
                    kit::text_line(ui, "running…", ty::SMALL, t.p.text_tertiary);
                }
            }
        });
}

/// A sunken mono block with a copy button on hover.
fn detail_block(ui: &mut Ui, text: &str) {
    let t = tokens::of(ui);
    let frame = egui::Frame::new()
        .fill(t.p.sunken)
        .corner_radius(radius::SM)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            mono_text(ui, text, ty::MONO_SMALL, t.p.text_secondary);
        });
    // contains_pointer, so the button survives its own hover.
    if frame.response.contains_pointer() {
        let rect = frame.response.rect;
        let at = Rect::from_min_size(
            pos2(rect.right() - height::SM - 4.0, rect.top() + 4.0),
            vec2(height::SM, height::SM),
        );
        ui.scope_builder(UiBuilder::new().max_rect(at), |ui| copy_button(ui, text));
    }
}

/// Mono text, its file paths clickable.
pub(super) fn mono_text(ui: &mut Ui, text: &str, font: Font, color: Color32) {
    crate::ui::file_links::label(
        ui,
        RichText::new(text)
            .font(font.resolve(ui.ctx()))
            .line_height(font.line_height)
            .color(color),
        true,
    );
}

pub(super) fn copy_button(ui: &mut Ui, text: &str) {
    if ui
        .add(kit::icon_button(icons::COPY).small())
        .on_hover_text("Copy")
        .clicked()
    {
        ui.ctx().copy_text(text.to_owned());
    }
}

pub(super) fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// Pretty-prints `text` when it is JSON.
fn pretty_text(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => pretty(&v),
        _ => text.to_owned(),
    }
}

/// A tool's name without its MCP server or namespace prefix.
pub(super) fn bare_name(name: &str) -> &str {
    let name = name.rsplit(['.', ':']).next().unwrap_or(name);
    name.rsplit("__").next().unwrap_or(name)
}

fn tool_icon(name: &str) -> char {
    match bare_name(name) {
        "Bash" | "BashOutput" | "KillShell" | "shell" | "exec_command" | "local_shell" => {
            icons::TERMINAL_WINDOW
        }
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" | "apply_patch" => {
            icons::FILE_TEXT
        }
        "Grep" | "Glob" | "LS" | "search" => icons::SEARCH,
        "WebFetch" | "WebSearch" | "web_search" => icons::ARROW_SQUARE_OUT,
        "Task" | "Agent" => icons::ROBOT,
        "report_to_karl" | "notify" | "reach_out" => icons::ENVELOPE_SIMPLE,
        "clan_status" => icons::TREE_STRUCTURE,
        n if n.contains("agent") => icons::USER,
        _ if name.starts_with("mcp__") => icons::PLUG,
        _ => icons::GEAR,
    }
}

/// What a tool row shows: the name and what it ran on (the command, file, …).
struct Title {
    name: String,
    summary: Option<String>,
    /// The summary is prose (a report), not code.
    prose: bool,
}

fn title(call: &ToolCall) -> Title {
    if let Some((name, summary)) = receipt(call) {
        return Title {
            name,
            summary: (!summary.is_empty()).then_some(summary),
            prose: true,
        };
    }
    Title {
        name: short_tool_name(&call.name),
        summary: call
            .input
            .as_ref()
            .map(crate::claude::transcript::tool_summary)
            .filter(|s| !s.is_empty()),
        prose: false,
    }
}

/// Reports and notifications read as a receipt; only a completed call claims success.
fn receipt(call: &ToolCall) -> Option<(String, String)> {
    let success = call.result.as_ref().is_some_and(|r| !r.is_error);
    let (label, field) = match bare_name(&call.name) {
        "report_to_karl" => (
            if success {
                "Reported to {user}"
            } else {
                "Report to {user}"
            },
            "summary",
        ),
        "notify" => ("Notification", "title"),
        "set_status" => (
            if success {
                "Status updated"
            } else {
                "Update status"
            },
            "summary",
        ),
        "mark_pr_ready" => (
            if success {
                "PR marked ready"
            } else {
                "Mark PR ready"
            },
            "pr_url",
        ),
        _ => return None,
    };
    let summary = call
        .input
        .as_ref()
        .and_then(|input| input[field].as_str())
        .unwrap_or("");
    let summary = truncate(
        &summary.split_whitespace().collect::<Vec<_>>().join(" "),
        160,
    );
    Some((crate::user::fill(label), summary))
}
