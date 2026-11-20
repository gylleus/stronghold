//! Pieces several views share: pane header, tool rows, message blocks, composer.

use super::super::kit::{self, Face, Kind, Span, icon};
use super::super::tokens::{Font, Tokens, Tone, Weight, radius, space, ty};
use eframe::egui::{
    self, Align, CornerRadius, Layout, Margin, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

/// A child ui over `rect` with a layout.
pub fn area(ui: &mut Ui, rect: Rect, layout: Layout) -> Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
}

/// Splits `rect` into a top slice of height `h` and the rest.
pub fn split_top(rect: Rect, h: f32) -> (Rect, Rect) {
    (
        Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + h)),
        Rect::from_min_max(pos2(rect.left(), rect.top() + h), rect.max),
    )
}

pub fn split_bottom(rect: Rect, h: f32) -> (Rect, Rect) {
    (
        Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - h)),
        Rect::from_min_max(pos2(rect.left(), rect.bottom() - h), rect.max),
    )
}

pub fn split_left(rect: Rect, w: f32) -> (Rect, Rect) {
    (
        Rect::from_min_max(rect.min, pos2(rect.left() + w, rect.bottom())),
        Rect::from_min_max(pos2(rect.left() + w, rect.top()), rect.max),
    )
}

pub fn hline(ui: &Ui, t: &Tokens, rect: Rect, y: f32) {
    ui.painter().hline(rect.x_range(), y - 0.5, t.hairline());
}

/// Pane header: leading identity, trailing actions, hairline under it.
pub fn header(
    ui: &mut Ui,
    t: &Tokens,
    rect: Rect,
    leading: impl FnOnce(&mut Ui),
    trailing: impl FnOnce(&mut Ui),
) {
    let inner = rect.shrink2(vec2(space::XL, 0.0));
    let mut l = area(ui, inner, Layout::left_to_right(Align::Center));
    l.spacing_mut().item_spacing.x = space::MD + 2.0;
    leading(&mut l);
    let mut r = area(ui, inner, Layout::right_to_left(Align::Center));
    r.spacing_mut().item_spacing.x = space::SM;
    trailing(&mut r);
    hline(ui, t, rect, rect.bottom());
}

/// Two-line identity: title over a small subtitle.
pub fn title_block(ui: &mut Ui, t: &Tokens, title: &str, subtitle: Option<&str>) {
    let tg = kit::galley(ui, title, ty::TITLE, t.p.text);
    let sg = subtitle.map(|s| kit::galley(ui, s, ty::SMALL, t.p.text_tertiary));
    let w = tg.size().x.max(sg.as_ref().map_or(0.0, |g| g.size().x));
    let h = tg.size().y + sg.as_ref().map_or(0.0, |g| g.size().y);
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let th = tg.size().y;
    ui.painter().galley(rect.min, tg, t.p.text);
    if let Some(g) = sg {
        ui.painter().galley(rect.min + vec2(0.0, th), g, t.p.text);
    }
}

/// Lays `f` out left to right, flush against the right edge of `rect` (a sizing pass first),
/// so trailing clusters keep their reading order.
pub fn align_right(ui: &mut Ui, rect: Rect, f: impl Fn(&mut Ui)) {
    let ltr = Layout::left_to_right(Align::Center);
    let mut probe = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(ltr)
            .sizing_pass()
            .invisible(),
    );
    f(&mut probe);
    let w = probe.min_rect().width();
    let placed = Rect::from_min_max(pos2(rect.right() - w, rect.top()), rect.max);
    let mut c = area(ui, placed, ltr);
    f(&mut c);
}

pub struct Tool<'a> {
    pub glyph: char,
    pub name: &'a str,
    pub summary: &'a str,
    pub ok: bool,
    pub expanded: Option<&'a str>,
}

/// A run of tool calls, grouped in one quiet container.
pub fn tool_group(ui: &mut Ui, t: &Tokens, title: &str, tools: &[Tool]) {
    egui::Frame::new()
        .stroke(Stroke::new(1.0, t.p.border_subtle))
        .corner_radius(CornerRadius::same(radius::MD))
        .inner_margin(Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                ui.set_height(26.0);
                ui.add_space(6.0);
                kit::icon_text(ui, icon::CARET_DOWN, 12.0, t.p.text_tertiary);
                kit::text_line(
                    ui,
                    title,
                    ty::SMALL.weight(Weight::Medium),
                    t.p.text_secondary,
                );
            });
            for tool in tools {
                tool_row(ui, t, tool);
            }
        });
}

pub fn tool_row(ui: &mut Ui, t: &Tokens, tool: &Tool) {
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.spacing_mut().item_spacing.x = space::MD;
        ui.add_space(6.0);
        kit::icon_text(ui, tool.glyph, 15.0, t.p.text_tertiary);
        kit::text_line(ui, tool.name, ty::LABEL, t.p.text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.0);
            if tool.ok {
                kit::icon_text(ui, icon::CHECK, 14.0, t.p.success);
            } else {
                kit::icon_text(ui, icon::X, 14.0, t.p.danger);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                kit::text_line(ui, tool.summary, ty::MONO_SMALL, t.p.text_tertiary);
            });
        });
    });
    if let Some(detail) = tool.expanded {
        ui.add_space(2.0);
        egui::Frame::new()
            .fill(t.p.sunken)
            .corner_radius(CornerRadius::same(radius::SM))
            .inner_margin(Margin::symmetric(10, 8))
            .outer_margin(Margin {
                left: 28,
                right: 6,
                top: 0,
                bottom: 6,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                kit::text(ui, detail, ty::MONO_SMALL, t.p.text_secondary);
            });
    }
}

/// Speaker line above an assistant message.
pub fn speaker(ui: &mut Ui, t: &Tokens, face: Face, tone: Tone, name: &str, when: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        kit::avatar(ui, t, face, tone, 22.0);
        kit::text_line(ui, name, ty::LABEL, t.p.text);
        kit::text_line(ui, when, ty::SMALL, t.p.text_tertiary);
    });
}

/// Indented body under a speaker line.
pub fn indented(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.add_space(30.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::MD;
            body(ui)
        });
    });
}

pub fn bullet(ui: &mut Ui, t: &Tokens, spans: &[Span]) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 21.0), Sense::hover());
        ui.painter()
            .circle_filled(pos2(r.left() + 5.0, r.center().y), 2.0, t.p.text_tertiary);
        ui.vertical(|ui| kit::rich(ui, t, ty::BODY, spans));
    });
}

/// The user's own message: a right-aligned neutral bubble.
pub fn user_bubble(ui: &mut Ui, t: &Tokens, s: &str) {
    let max = ui.available_width() * 0.82;
    let g = ui
        .painter()
        .layout_job(kit::job(s, ty::BODY, t.p.text, max - 28.0));
    let size = g.size() + vec2(28.0, 20.0);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(
            rect,
            CornerRadius {
                nw: 14,
                ne: 14,
                sw: 14,
                se: 4,
            },
            t.p.active,
        );
        ui.painter()
            .galley(rect.min + vec2(14.0, 10.0), g, t.p.text);
    });
}

/// A chat composer: multi-line field with tools and a send button inside it.
pub fn composer(
    ui: &mut Ui,
    t: &Tokens,
    rect: Rect,
    placeholder: &str,
    value: &str,
    focused: bool,
    footer: Option<(&str, &str)>,
) {
    let (field_rect, foot) = match footer {
        Some(_) => split_bottom(rect, 22.0),
        None => (rect, Rect::NOTHING),
    };
    let painter = ui.painter();
    painter.add(
        t.card_shadow()
            .as_shape(field_rect, CornerRadius::same(radius::LG)),
    );
    painter.rect(
        field_rect,
        CornerRadius::same(radius::LG),
        t.p.raised,
        Stroke::new(1.0, if focused { t.p.accent } else { t.p.border }),
        StrokeKind::Inside,
    );
    if focused {
        painter.rect_stroke(
            field_rect.expand(2.0),
            CornerRadius::same(radius::LG + 2),
            Stroke::new(3.0, t.p.accent.gamma_multiply(0.18)),
            StrokeKind::Inside,
        );
    }
    let inner = field_rect.shrink2(vec2(14.0, 12.0));
    let mut top = area(ui, inner, Layout::top_down(Align::Min));
    if value.is_empty() {
        kit::text_line(&mut top, placeholder, ty::BODY, t.p.text_tertiary);
    } else {
        kit::text(&mut top, value, ty::BODY, t.p.text);
    }
    let bar = Rect::from_min_max(
        pos2(inner.left() - 6.0, inner.bottom() - 28.0),
        pos2(inner.right() + 4.0, inner.bottom() + 4.0),
    );
    let mut l = area(ui, bar, Layout::left_to_right(Align::Center));
    l.spacing_mut().item_spacing.x = 2.0;
    kit::icon_button(icon::MIC).show(&mut l, t);
    kit::icon_button(icon::COMMAND).show(&mut l, t);
    let mut r = area(ui, bar, Layout::right_to_left(Align::Center));
    r.spacing_mut().item_spacing.x = space::MD;
    kit::button(Kind::Primary, "")
        .icon(icon::ARROW_UP)
        .force(if value.is_empty() {
            kit::Force::Disabled
        } else {
            kit::Force::None
        })
        .show(&mut r, t);
    kit::text_line(
        &mut r,
        "⏎ send  ·  ⇧⏎ new line",
        ty::SMALL,
        t.p.text_tertiary,
    );
    if let Some((left, right)) = footer {
        let f = foot.shrink2(vec2(4.0, 0.0));
        let mut fl = area(ui, f, Layout::left_to_right(Align::Max));
        kit::text_line(&mut fl, left, ty::SMALL, t.p.text_tertiary);
        let mut fr = area(ui, f, Layout::right_to_left(Align::Max));
        kit::text_line(&mut fr, right, ty::SMALL, t.p.text_tertiary);
    }
}

/// A quota meter: label, a short bar, the percentage. Painted as one widget.
pub fn meter(ui: &mut Ui, t: &Tokens, label: &str, k: f32, tone: Tone) {
    let lg = kit::galley(
        ui,
        label,
        ty::SMALL.weight(Weight::Medium),
        t.p.text_secondary,
    );
    let pg = kit::galley(
        ui,
        &format!("{}%", (k * 100.0).round()),
        Font {
            size: 11.5,
            ..ty::SMALL
        }
        .weight(Weight::Medium),
        if tone == Tone::Warning {
            t.tone_text(Tone::Warning)
        } else {
            t.p.text_tertiary
        },
    );
    let bar = 32.0;
    let w = lg.size().x + 6.0 + bar + 6.0 + pg.size().x;
    let (rect, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let painter = ui.painter();
    let cy = rect.center().y;
    let lw = lg.size().x;
    painter.galley(pos2(rect.left(), cy - lg.size().y / 2.0), lg, t.p.text);
    let r = Rect::from_min_size(pos2(rect.left() + lw + 6.0, cy - 2.0), vec2(bar, 4.0));
    painter.rect_filled(r, CornerRadius::same(2), t.p.active);
    painter.rect_filled(
        Rect::from_min_size(r.min, vec2(r.width() * k, r.height())),
        CornerRadius::same(2),
        t.tone(tone),
    );
    painter.galley(pos2(r.right() + 6.0, cy - pg.size().y / 2.0), pg, t.p.text);
}
