//! The top bar's count of what needs the user, with a popover listing it.

use eframe::egui::{
    self, Color32, Id, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
    WidgetText,
};

use crate::attention::needs::{Group, NeedsItem, NeedsKind, NeedsSummary, NeedsTarget};
use crate::notify::Severity;
use crate::ui::{icons, notifications::severity_color, widgets};

const PULSE_SECONDS: f64 = 0.8;
const POPOVER_WIDTH: f32 = 420.0;

#[derive(Clone, Copy, Default)]
struct Memory {
    count: Option<usize>,
    pulse_at: Option<f64>,
    selected: usize,
    rect: Option<Rect>,
}

fn pill_id() -> Id {
    Id::new("needs-pill")
}

fn popover_id() -> Id {
    pill_id().with("popover")
}

/// Draws the pill and, with several items, its popover; returns the item the user picked.
pub fn needs_pill(ui: &mut Ui, summary: &NeedsSummary) -> Option<NeedsTarget> {
    let ctx = ui.ctx().clone();
    let now = ui.input(|i| i.time);
    let n = summary.items.len();
    let mut memory: Memory = ctx.data(|d| d.get_temp(pill_id())).unwrap_or_default();
    if let Some(at) = pulse_start(memory.count, n, now) {
        memory.pulse_at = Some(at);
    }
    memory.count = Some(n);
    let response =
        paint_pill(ui, n, summary.urgent).on_hover_text(match summary.items.as_slice() {
            [] => "Open Envoy pane".to_owned(),
            [only] => only.title.clone(),
            _ => "Show what needs you".to_owned(),
        });
    if let Some(at) = memory.pulse_at {
        let ring = colors(ui, n, summary.urgent).0;
        memory.pulse_at =
            paint_pulse(ui, response.rect, ring, (now - at) / PULSE_SECONDS).then_some(at);
    }
    memory.rect = Some(response.rect);
    let mut picked = None;
    let mut toggle = false;
    if response.clicked() {
        match summary.items.as_slice() {
            [] => picked = Some(NeedsTarget::EnvoyPane),
            [only] => picked = Some(only.target.clone()),
            _ => {
                memory.selected = 0;
                toggle = true;
            }
        }
    }
    if n == 0 {
        egui::Popup::close_id(&ctx, popover_id());
    }
    let width = POPOVER_WIDTH.min(ctx.content_rect().width() - 16.0);
    let popover = egui::Popup::from_response(&response)
        .id(popover_id())
        .open_memory(toggle.then_some(egui::SetOpenCommand::Toggle))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align(egui::RectAlign::BOTTOM_END)
        .width(width)
        .show(|ui| {
            ui.set_width(width);
            popover(ui, summary, &mut memory.selected)
        });
    if let Some(target) = popover.and_then(|p| p.inner) {
        egui::Popup::close_id(&ctx, popover_id());
        picked = Some(target);
    }
    ctx.data_mut(|d| d.insert_temp(pill_id(), memory));
    picked
}

/// Draws the pill at the right end of `row`; returns the pick and the x where the rest of the
/// row must end.
pub fn at_row_end(ui: &mut Ui, row: Rect, summary: &NeedsSummary) -> (Option<NeedsTarget>, f32) {
    let pill = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(Layout::right_to_left(egui::Align::Center)),
        |ui| needs_pill(ui, summary),
    );
    let end = pill.response.rect.left() - ui.spacing().item_spacing.x;
    (pill.inner, end)
}

/// Where the pill was last drawn, for panels that open under it.
pub fn anchor(ctx: &egui::Context) -> Option<Rect> {
    ctx.data(|d| d.get_temp::<Memory>(pill_id()))
        .and_then(|m| m.rect)
}

/// When to start a pulse: the count rose since the last frame (not on the first).
fn pulse_start(last: Option<usize>, n: usize, now: f64) -> Option<f64> {
    last.is_some_and(|last| n > last).then_some(now)
}

pub fn label(n: usize, urgent: usize) -> String {
    let need = if n == 1 { "needs" } else { "need" };
    match (n, urgent) {
        (0, _) => "Nothing needs you".to_owned(),
        (n, 0) => format!("{n} {need} you"),
        (n, u) => format!("{n} {need} you · {u} urgent"),
    }
}

/// Fill, text and border: muted at zero, solid warning while items wait, danger when urgent.
fn colors(ui: &Ui, n: usize, urgent: usize) -> (Color32, Color32, Color32) {
    let visuals = ui.visuals();
    if n == 0 {
        return (
            visuals.widgets.inactive.weak_bg_fill,
            visuals.weak_text_color(),
            visuals.widgets.inactive.bg_stroke.color,
        );
    }
    let severity = if urgent > 0 {
        Severity::Urgent
    } else {
        Severity::Warn
    };
    let fill = severity_color(severity, visuals.dark_mode);
    let text = if urgent > 0 {
        Color32::WHITE
    } else {
        fill.lerp_to_gamma(Color32::BLACK, 0.85)
    };
    (fill, text, fill.lerp_to_gamma(Color32::BLACK, 0.18))
}

fn paint_pill(ui: &mut Ui, n: usize, urgent: usize) -> egui::Response {
    let (fill, text, border) = colors(ui, n, urgent);
    let style = egui::TextStyle::Button;
    let content = if n == 0 {
        WidgetText::from(icons::with_icon(
            ui,
            icons::CHECK,
            &label(n, urgent),
            style.clone(),
            Some(text),
        ))
    } else {
        WidgetText::from(RichText::new(label(n, urgent)).strong().color(text))
    };
    let galley = content.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style);
    let dot = if n == 0 { 0.0 } else { 14.0 };
    let size = egui::vec2(
        galley.size().x + dot + 22.0,
        ui.spacing().interact_size.y.max(galley.size().y + 6.0),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let response = ui.interact(rect, pill_id(), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if response.hovered() {
            fill.gamma_multiply(0.9)
        } else {
            fill
        };
        painter.rect(
            rect,
            rect.height() / 2.0,
            fill,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        if n > 0 {
            painter.circle_filled(egui::pos2(rect.left() + 15.0, rect.center().y), 4.0, text);
        }
        let at = egui::pos2(
            rect.left() + 11.0 + dot,
            rect.center().y - galley.size().y / 2.0,
        );
        painter.galley(at, galley, text);
    }
    widgets::focus_ring(ui, &response);
    response
}

/// One ring that grows and fades; false once it is done.
fn paint_pulse(ui: &Ui, rect: Rect, color: Color32, progress: f64) -> bool {
    if !(0.0..1.0).contains(&progress) {
        return false;
    }
    let p = progress as f32;
    let color = color.gamma_multiply(1.0 - p);
    ui.painter().rect_stroke(
        rect.expand(1.0 + 6.0 * p),
        rect.height() / 2.0 + 6.0 * p,
        Stroke::new(2.0, color),
        StrokeKind::Outside,
    );
    ui.ctx().request_repaint();
    true
}

fn popover(ui: &mut Ui, summary: &NeedsSummary, selected: &mut usize) -> Option<NeedsTarget> {
    let last = summary.items.len().saturating_sub(1);
    let (up, down, enter) = ui.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::Enter),
        )
    });
    *selected = if up {
        selected.saturating_sub(1)
    } else if down {
        (*selected + 1).min(last)
    } else {
        (*selected).min(last)
    };
    let mut picked = enter
        .then(|| summary.items.get(*selected).map(|i| i.target.clone()))
        .flatten();
    let now_ms = crate::control::server::now_ms();
    ui.horizontal(|ui| {
        ui.strong("Needs you");
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.weak(RichText::new("oldest first · click to open").small());
        });
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .max_height(ui.ctx().content_rect().height() * 0.6)
        .show(ui, |ui| {
            for (group, caption) in [(Group::Envoy, "Messages"), (Group::Dwarf, "Dwarves")] {
                let mut rows = summary
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.group == group)
                    .peekable();
                if rows.peek().is_none() {
                    continue;
                }
                widgets::section_label(ui, caption);
                for (index, item) in rows {
                    let row = row(ui, item, index == *selected, now_ms);
                    if row.hovered() {
                        *selected = index;
                    }
                    if row.clicked() {
                        picked = Some(item.target.clone());
                    }
                }
            }
        });
    ui.separator();
    ui.horizontal(|ui| {
        ui.weak(RichText::new("Esc closes · ↑↓ and Enter work too").small());
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.link("Open Envoy pane").clicked() {
                picked = Some(NeedsTarget::EnvoyPane);
            }
        });
    });
    picked
}

fn row(ui: &mut Ui, item: &NeedsItem, selected: bool, now_ms: i64) -> egui::Response {
    let fill = if selected {
        ui.visuals().selection.bg_fill.gamma_multiply(0.35)
    } else {
        Color32::TRANSPARENT
    };
    let frame = egui::Frame::new()
        .fill(fill)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::state_pill(ui, kind_color(ui, item), item.kind.label());
                ui.with_layout(Layout::right_to_left(egui::Align::Min), |ui| {
                    if let Some(age) = item.age(now_ms) {
                        ui.weak(RichText::new(age).small());
                    }
                    ui.with_layout(Layout::top_down(egui::Align::Min), |ui| {
                        ui.add(egui::Label::new(RichText::new(&item.title).strong()).truncate());
                        ui.add(
                            egui::Label::new(RichText::new(&item.subtitle).small().weak())
                                .truncate(),
                        );
                    });
                });
            });
        });
    ui.interact(
        frame.response.rect,
        ui.id().with(("needs-row", &item.key)),
        Sense::click(),
    )
}

pub(crate) fn kind_color(ui: &Ui, item: &NeedsItem) -> Color32 {
    let severity = if item.urgent
        || matches!(
            item.kind,
            NeedsKind::Blocked | NeedsKind::Stuck | NeedsKind::FailedSend
        ) {
        Severity::Urgent
    } else {
        Severity::Warn
    };
    severity_color(severity, ui.visuals().dark_mode)
}

#[cfg(test)]
mod tests;
