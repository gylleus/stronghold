//! Tool calls in a conversation: one compact row each (icon, name, mono summary, outcome),
//! runs of them grouped in a quiet container, details in a sunken block on click.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, Galley, Id, Margin, Rect, Response, RichText, Sense, Ui, pos2, vec2,
};
use egui::collapsing_header::CollapsingState;
use serde_json::Value;

use crate::chat::permissions::{short_tool_name, truncate};
use crate::chat::transcript::ToolCall;
use crate::ui::icons;
use crate::ui::kit;
use crate::ui::tokens::{self, Font, Tone, Weight, height, radius, space, ty};

/// Longest tool input/result shown in an expanded row.
pub(super) const MAX_DETAIL_CHARS: usize = 4000;
const ROW_HEIGHT: f32 = 28.0;
const HEADER_HEIGHT: f32 = 26.0;
/// Details line up with the tool name, past the icon.
const DETAIL_INSET: i8 = 28;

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
        .inner_margin(Margin::same(space::XS as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if group_header(ui, calls.len(), state.is_open()).clicked() {
                state.toggle(ui);
            }
            state.show_body_unindented(ui, |ui| {
                for call in calls {
                    tool_row(ui, call);
                }
            });
        });
}

fn group_header(ui: &mut Ui, n: usize, open: bool) -> Response {
    let t = tokens::of(ui);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEADER_HEIGHT), Sense::click());
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, radius::SM, t.p.hover);
    }
    let cy = rect.center().y;
    let caret = if open {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    kit::paint_icon(
        painter,
        pos2(rect.left() + 12.0, cy),
        caret,
        12.0,
        t.p.text_tertiary,
    );
    let g = kit::galley(
        ui,
        &format!("{n} tool calls"),
        ty::SMALL.weight(Weight::Medium),
        t.p.text_secondary,
    );
    painter.galley(pos2(rect.left() + 24.0, cy - g.size().y / 2.0), g, t.p.text);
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

fn paint_row(ui: &Ui, rect: Rect, call: &ToolCall, hovered: bool) {
    let t = tokens::of(ui);
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, radius::SM, t.p.hover);
    }
    let cy = rect.center().y;
    kit::paint_icon(
        painter,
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
    kit::paint_icon(painter, pos2(right + 7.0, cy), status, 14.0, status_color);
    if call.auto {
        let g = kit::galley(
            ui,
            "auto",
            ty::SMALL.weight(Weight::Medium),
            t.tone_text(Tone::Accent),
        );
        let pill = Rect::from_min_size(
            pos2(right - space::MD - g.size().x - 12.0, cy - 9.0),
            vec2(g.size().x + 12.0, 18.0),
        );
        painter.rect_filled(pill, radius::PILL, t.tone_bg(Tone::Accent));
        painter.galley(pill.center() - g.size() / 2.0, g, t.p.text);
        right = pill.left();
    }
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

/// A sunken mono block (tool details, a permission's full input) with a copy button on hover.
pub(super) fn detail_block(ui: &mut Ui, text: &str) {
    let t = tokens::of(ui);
    let frame = egui::Frame::new()
        .fill(t.p.sunken)
        .corner_radius(radius::SM)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            mono_text(ui, text);
        });
    // contains_pointer, so the button survives its own hover.
    if frame.response.contains_pointer() {
        let rect = frame.response.rect;
        let at = Rect::from_min_size(
            pos2(rect.right() - height::SM - 4.0, rect.top() + 4.0),
            vec2(height::SM, height::SM),
        );
        copy_button(ui, at, text);
    }
}

/// Small mono text, its file paths clickable.
pub(super) fn mono_text(ui: &mut Ui, text: &str) {
    let t = tokens::of(ui);
    let font = ty::MONO_SMALL;
    crate::ui::file_links::label(
        ui,
        RichText::new(text)
            .font(font.resolve(ui.ctx()))
            .line_height(font.line_height)
            .color(t.p.text_secondary),
        true,
    );
}

/// A small copy icon button at `at`.
pub(super) fn copy_button(ui: &mut Ui, at: Rect, text: &str) {
    if ui
        .put(at, kit::icon_button(icons::COPY).small())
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
pub(super) struct Title {
    pub name: String,
    pub summary: Option<String>,
    /// The summary is prose (a report), not code.
    pub prose: bool,
}

pub(super) fn title(call: &ToolCall) -> Title {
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
