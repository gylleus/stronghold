//! Tool calls in a conversation: a row each, runs grouped, details on click.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, Galley, Id, Layout, Margin, Rect, Response, RichText, Sense, Ui,
    UiBuilder, Vec2, pos2, vec2,
};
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
    if n > 1 {
        HEADER_HEIGHT + 2.0 * GROUP_MARGIN
    } else {
        ROW_HEIGHT
    }
}

/// A run of tool calls in one hairline container whose "N tool calls" header folds it.
pub(super) fn tool_group(ui: &mut Ui, scope: Id, calls: &[&ToolCall]) {
    let t = tokens::of(ui);
    let id = scope.with(("chat_tools", &calls[0].id));
    let mut open = expanded(ui, id);
    egui::Frame::new()
        .stroke(t.hairline())
        .corner_radius(radius::MD)
        .inner_margin(Margin::same(GROUP_MARGIN as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let errors = calls
                .iter()
                .filter(|c| c.result.as_ref().is_some_and(|r| r.is_error))
                .count();
            let running = calls.iter().filter(|c| c.result.is_none()).count();
            let mut label = format!("{} tool calls", calls.len());
            if errors > 0 {
                label.push_str(&format!(" · {errors} failed"));
            }
            if running > 0 {
                label.push_str(&format!(" · {running} running"));
            }
            let width = ui.available_width();
            let response = disclosure(ui, &label, open, vec2(width - 22.0, HEADER_HEIGHT));
            let (icon, color) = if errors > 0 {
                (icons::X, t.p.danger)
            } else if running > 0 {
                (icons::HOURGLASS_HIGH, t.p.text_tertiary)
            } else {
                (icons::CHECK, t.p.success)
            };
            kit::paint_icon(
                ui.painter(),
                pos2(response.rect.right() + 11.0, response.rect.center().y),
                icon,
                14.0,
                color,
            );
            if response.on_hover_text(&label).clicked() {
                open = !open;
                ui.data_mut(|data| data.insert_temp(id, open));
            }
            if open {
                for call in calls {
                    tool_row(ui, scope, call);
                }
            }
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
    let g = elided(
        ui,
        label,
        ty::SMALL.weight(Weight::Medium),
        t.p.text_secondary,
        size.x - 24.0,
    );
    ui.painter()
        .galley(pos2(rect.left() + 20.0, cy - g.size().y / 2.0), g, t.p.text);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One tool call; a click shows its input and result below it.
pub(super) fn tool_row(ui: &mut Ui, scope: Id, call: &ToolCall) -> Response {
    let id = scope.with(("chat_tool", &call.id));
    let mut open = expanded(ui, id);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        open = !open;
        ui.data_mut(|data| data.insert_temp(id, open));
    }
    paint_row(ui, rect, call, response.hovered());
    if open {
        ui.push_id(id, |ui| details(ui, call));
    }
    response
}

/// Temporary memory deliberately ignores egui's persisted collapsing-header state.
fn expanded(ui: &Ui, id: Id) -> bool {
    ui.data(|data| data.get_temp::<bool>(id).unwrap_or(false))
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
    if let Some(summary) = title.summary
        && right - space::MD > x + name_w + space::MD
    {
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
        summary: summary(call),
        prose: false,
    }
}

/// Prefer the human subject over a tool's implementation details or long prompt.
fn summary(call: &ToolCall) -> Option<String> {
    let input = call.input.as_ref()?;
    let summary = match bare_name(&call.name) {
        "spawn_session" | "spawn_agent" | "Task" | "Agent" => ["name", "task_name", "description"]
            .iter()
            .find_map(|key| input[*key].as_str())
            .map(str::to_owned),
        "Read" | "Write" | "Edit" | "MultiEdit" => ["file_path", "path"]
            .iter()
            .find_map(|key| input[*key].as_str())
            .and_then(|path| std::path::Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned()),
        "Grep" => call
            .result
            .as_ref()
            .filter(|r| !r.is_error)
            .and_then(|r| serde_json::from_str::<Value>(&r.text).ok())
            .and_then(|v| {
                v["numMatches"]
                    .as_u64()
                    .or_else(|| v["num_matches"].as_u64())
            })
            .map(|count| format!("{count} matches")),
        "TodoWrite" | "update_plan" => input["todos"]
            .as_array()
            .or_else(|| input["plan"].as_array())
            .map(|items| format!("{} steps", items.len())),
        _ => None,
    }
    .unwrap_or_else(|| crate::claude::transcript::tool_summary(input));
    (!summary.is_empty()).then_some(summary)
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

#[cfg(test)]
mod tests;
