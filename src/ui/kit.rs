//! The component kit: panes build from these instead of styling stock widgets one-off.
//! Every component reads its colours from [`tokens::of`] and resolves its fonts, so it also
//! draws on a bare test context.

use std::ops::RangeInclusive;
use std::sync::Arc;

use eframe::egui::epaint::RectShape;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, text::LayoutJob, vec2,
};

use super::icons;
use super::tokens::{self, Font, Tone, Weight, height, mix, radius, space, ty};

// ---------------------------------------------------------------------------------------------
// Text

pub fn job(ctx: &egui::Context, text: &str, f: Font, color: Color32, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: f.resolve(ctx),
            extra_letter_spacing: f.tracking,
            line_height: f.line_height,
            color,
            ..Default::default()
        },
    );
    job.wrap.max_width = wrap;
    job
}

pub fn galley(ui: &Ui, text: &str, f: Font, color: Color32) -> Arc<egui::Galley> {
    ui.painter()
        .layout_job(job(ui.ctx(), text, f, color, f32::INFINITY))
}

/// Wrapping text in the flow.
pub fn text(ui: &mut Ui, s: &str, f: Font, color: Color32) -> Response {
    let j = job(ui.ctx(), s, f, color, ui.available_width());
    ui.add(egui::Label::new(j).wrap())
}

/// One line, truncated with … when it doesn't fit.
pub fn text_line(ui: &mut Ui, s: &str, f: Font, color: Color32) -> Response {
    let j = job(ui.ctx(), s, f, color, ui.available_width());
    ui.add(egui::Label::new(j).truncate())
}

pub fn caption(ui: &mut Ui, s: &str) -> Response {
    let t = tokens::of(ui);
    text_line(ui, &s.to_uppercase(), ty::CAPTION, t.p.text_tertiary)
}

/// A span of rich text: plain, emphasized, dimmed, code or link.
pub enum Span<'a> {
    T(&'a str),
    B(&'a str),
    Code(&'a str),
    Link(&'a str),
    Dim(&'a str),
}

pub fn rich(ui: &mut Ui, f: Font, spans: &[Span]) -> Response {
    let t = tokens::of(ui);
    let mut j = LayoutJob::default();
    let fmt = |font: Font, color: Color32| egui::TextFormat {
        font_id: font.resolve(ui.ctx()),
        line_height: f.line_height,
        color,
        ..Default::default()
    };
    for span in spans {
        match span {
            Span::T(s) => j.append(s, 0.0, fmt(f, t.p.text)),
            Span::B(s) => j.append(s, 0.0, fmt(f.weight(Weight::Semibold), t.p.text)),
            Span::Dim(s) => j.append(s, 0.0, fmt(f, t.p.text_secondary)),
            Span::Link(s) => j.append(s, 0.0, fmt(f.weight(Weight::Medium), t.p.accent_text)),
            Span::Code(s) => {
                let mut format = fmt(ty::MONO.size(f.size - 1.5), t.p.text);
                format.background = t.p.active;
                format.expand_bg = 2.0;
                j.append(&format!("\u{2009}{s}\u{2009}"), 0.0, format)
            }
        }
    }
    ui.add(egui::Label::new(j).wrap())
}

pub fn icon_text(ui: &mut Ui, glyph: char, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_icon(ui.painter(), rect.center(), glyph, size, color);
    response
}

pub fn paint_icon(painter: &egui::Painter, center: Pos2, glyph: char, size: f32, color: Color32) {
    let font = FontId::new(size, icons::regular_family(painter.ctx()));
    painter.text(center, Align2::CENTER_CENTER, glyph, font, color);
}

// ---------------------------------------------------------------------------------------------
// Buttons

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Sm,
    Md,
    Lg,
}

/// Mockups and the component sheet only: draws a state without the pointer. Panes use
/// `ui.add_enabled` and real hover and focus, which draw the same look.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Force {
    #[default]
    None,
    Hover,
    Disabled,
    Focus,
}

pub struct Button<'a> {
    kind: Kind,
    size: Size,
    icon: Option<char>,
    label: &'a str,
    trailing: Option<char>,
    kbd: Option<&'a str>,
    force: Force,
    min_width: f32,
}

pub fn button<'a>(kind: Kind, label: &'a str) -> Button<'a> {
    Button {
        kind,
        size: Size::Md,
        icon: None,
        label,
        trailing: None,
        kbd: None,
        force: Force::None,
        min_width: 0.0,
    }
}

pub fn icon_button(glyph: char) -> Button<'static> {
    button(Kind::Ghost, "").icon(glyph)
}

impl<'a> Button<'a> {
    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
    pub fn small(self) -> Self {
        self.size(Size::Sm)
    }
    pub fn icon(mut self, glyph: char) -> Self {
        self.icon = Some(glyph);
        self
    }
    pub fn trailing(mut self, glyph: char) -> Self {
        self.trailing = Some(glyph);
        self
    }
    pub fn kbd(mut self, kbd: &'a str) -> Self {
        self.kbd = Some(kbd);
        self
    }
    /// Mockups and the component sheet only, see [`Force`].
    pub fn force(mut self, force: Force) -> Self {
        self.force = force;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let t = tokens::of(ui);
        let p = t.p;
        let (h, pad, font, icon_size, r) = match self.size {
            Size::Sm => (
                height::SM,
                space::MD,
                ty::SMALL.weight(Weight::Medium),
                14.0,
                radius::SM,
            ),
            Size::Md => (height::MD, space::LG - 1.0, ty::LABEL, 16.0, radius::MD),
            Size::Lg => (height::LG, space::XL - 2.0, ty::LABEL, 16.0, radius::MD),
        };
        let icon_only = self.label.is_empty() && self.icon.is_some();
        let disabled = self.force == Force::Disabled || !ui.is_enabled();
        // Painted below in the final (hover or disabled) colour.
        let label =
            (!self.label.is_empty()).then(|| galley(ui, self.label, font, Color32::PLACEHOLDER));
        let kbd = self
            .kbd
            .map(|k| galley(ui, k, ty::MONO_SMALL, Color32::PLACEHOLDER));
        let mut w = 0.0;
        if self.icon.is_some() {
            w += icon_size;
        }
        if let Some(g) = &label {
            if self.icon.is_some() {
                w += space::SM;
            }
            w += g.size().x;
        }
        if self.trailing.is_some() {
            w += space::XS + icon_size - 2.0;
        }
        if let Some(k) = &kbd {
            w += space::MD + k.size().x + 8.0;
        }
        let size = if icon_only {
            Vec2::splat(h)
        } else {
            vec2((w + pad * 2.0).max(self.min_width), h)
        };
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let hovered = match self.force {
            Force::Hover => true,
            Force::None => response.hovered(),
            _ => false,
        };
        let pressed = response.is_pointer_button_down_on();
        let hover = ui.ctx().animate_bool_with_time(response.id, hovered, 0.10);
        let (fill, stroke) = match self.kind {
            Kind::Primary => (
                if pressed {
                    mix(p.accent, Color32::BLACK, 0.12)
                } else {
                    mix(p.accent, p.accent_hover, hover)
                },
                Stroke::NONE,
            ),
            Kind::Secondary => (
                if pressed {
                    p.active
                } else {
                    mix(p.raised, p.hover, hover)
                },
                Stroke::new(1.0, mix(p.border, p.border_strong, hover)),
            ),
            Kind::Ghost => (
                if pressed {
                    p.active
                } else {
                    if hover > 0.0 {
                        mix(p.panel, p.hover, hover)
                    } else {
                        Color32::TRANSPARENT
                    }
                },
                Stroke::NONE,
            ),
            Kind::Danger => (
                if hover > 0.0 || pressed {
                    t.tone_bg(Tone::Danger)
                } else {
                    Color32::TRANSPARENT
                },
                Stroke::NONE,
            ),
        };
        // `add_enabled(false, ..)` fades the Ui's painter; the kit draws its own disabled look
        // instead. Assumes one level of disabling.
        let mut painter = ui.painter().clone();
        if !ui.is_enabled() && ui.is_visible() {
            painter.set_opacity(painter.opacity() / ui.visuals().disabled_alpha());
        }
        let (fill, fg) = match self.kind {
            Kind::Primary if disabled => {
                (mix(p.panel, p.accent, 0.35), mix(p.panel, p.on_accent, 0.6))
            }
            _ if disabled => (fill, p.text_disabled),
            Kind::Primary => (fill, p.on_accent),
            Kind::Secondary => (fill, p.text),
            Kind::Ghost => (fill, mix(p.text_secondary, p.text, hover)),
            Kind::Danger => (fill, t.tone_text(Tone::Danger)),
        };
        painter.rect(rect, r, fill, stroke, StrokeKind::Inside);
        if self.force == Force::Focus || response.has_focus() {
            focus_ring(ui, rect, r);
        }
        let mut x = if icon_only {
            rect.center().x - icon_size / 2.0
        } else {
            rect.center().x - w / 2.0
        };
        let cy = rect.center().y;
        if let Some(glyph) = self.icon {
            paint_icon(
                &painter,
                pos2(x + icon_size / 2.0, cy),
                glyph,
                icon_size,
                fg,
            );
            x += icon_size + space::SM;
        }
        if let Some(g) = label {
            let pos = pos2(x, cy - g.size().y / 2.0);
            x += g.size().x;
            painter.galley(pos, g, fg);
        }
        if let Some(glyph) = self.trailing {
            x += space::XS;
            paint_icon(
                &painter,
                pos2(x + (icon_size - 2.0) / 2.0, cy),
                glyph,
                icon_size - 4.0,
                fg,
            );
            x += icon_size - 2.0;
        }
        if let Some(k) = kbd {
            x += space::MD;
            let kr = Rect::from_min_size(pos2(x, cy - 9.0), vec2(k.size().x + 8.0, 18.0));
            if self.kind == Kind::Primary {
                // On the accent fill: a translucent chip in the label colour.
                painter.rect_filled(kr, radius::XS, p.on_accent.gamma_multiply(0.16));
                let at = kr.center() - k.size() / 2.0;
                painter.galley(at, k, p.on_accent.gamma_multiply(0.85));
            } else {
                kbd_box(&painter, &t, kr, k);
            }
        }
        response
    }
}

impl egui::Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui)
    }
}

/// The accent ring and its soft glow around `rect` (corner radius `r`).
pub fn focus_ring(ui: &Ui, rect: Rect, r: u8) {
    let t = tokens::of(ui);
    let painter = ui.painter();
    painter.rect_stroke(
        rect.expand(3.0),
        CornerRadius::same(r.saturating_add(3)),
        Stroke::new(3.0, t.p.accent.gamma_multiply(0.22)),
        StrokeKind::Inside,
    );
    painter.rect_stroke(
        rect.expand(1.0),
        CornerRadius::same(r.saturating_add(1)),
        t.focus_ring(),
        StrokeKind::Inside,
    );
}

// ---------------------------------------------------------------------------------------------
// Pills, badges, kbd, avatar, dots

pub fn pill(ui: &mut Ui, tone: Tone, dot: bool, s: &str) -> Response {
    let t = tokens::of(ui);
    paint_pill(ui, t.tone_bg(tone), t.tone_text(tone), t.tone(tone), dot, s)
}

/// [`pill`] for a colour that isn't a [`Tone`], e.g. a node state's.
pub fn tint_pill(ui: &mut Ui, color: Color32, dot: bool, s: &str) -> Response {
    let t = tokens::of(ui);
    paint_pill(ui, t.tint_bg(color), t.tint_text(color), color, dot, s)
}

fn paint_pill(
    ui: &mut Ui,
    fill: Color32,
    fg: Color32,
    dot_color: Color32,
    dot: bool,
    s: &str,
) -> Response {
    let g = galley(ui, s, ty::SMALL.weight(Weight::Medium), fg);
    let dot_w = if dot { 6.0 + space::SM } else { 0.0 };
    let size = vec2(g.size().x + dot_w + 16.0, 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, radius::PILL, fill);
    let mut x = rect.left() + 8.0;
    if dot {
        painter.circle_filled(pos2(x + 3.0, rect.center().y), 3.0, dot_color);
        x += dot_w;
    }
    painter.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, fg);
    response
}

/// The always-visible "needs you" indicator: a solid tone while something waits, so it never
/// gets lost among other chips; Danger when anything is urgent; muted in the same slot at zero.
pub fn needs_pill(ui: &mut Ui, n: usize, urgent: usize) -> Response {
    let t = tokens::of(ui);
    let (tone, glyph, label) = needs_look(n, urgent);
    let (fill, border, fg) = if n == 0 {
        (t.p.hover, t.p.border, t.p.text_tertiary)
    } else {
        (
            t.tone(tone),
            mix(t.tone(tone), Color32::BLACK, 0.18),
            t.on_tone(tone),
        )
    };
    let g = galley(ui, &label, ty::SMALL.weight(Weight::Semibold), fg);
    let (rect, response) = ui.allocate_exact_size(vec2(g.size().x + 34.0, 26.0), Sense::click());
    let painter = ui.painter();
    painter.rect(
        rect,
        radius::PILL,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    paint_icon(
        ui.painter(),
        pos2(rect.left() + 14.0, rect.center().y),
        glyph,
        14.0,
        fg,
    );
    painter.galley(
        pos2(rect.left() + 25.0, rect.center().y - g.size().y / 2.0),
        g,
        fg,
    );
    response
}

/// [`needs_pill`]'s tone, glyph and label for `n` waiting items, `urgent` of them urgent.
fn needs_look(n: usize, urgent: usize) -> (Tone, char, String) {
    let need = if n == 1 { "needs" } else { "need" };
    match (n, urgent) {
        (0, _) => (Tone::Neutral, icons::CHECK, "Nothing needs you".to_owned()),
        (n, 0) => (Tone::Warning, icons::WAVE, format!("{n} {need} you")),
        (n, u) => (
            Tone::Danger,
            icons::WAVE,
            format!("{n} {need} you · {u} urgent"),
        ),
    }
}

pub fn count_badge(ui: &mut Ui, tone: Tone, n: &str) -> Response {
    let t = tokens::of(ui);
    let g = galley(
        ui,
        n,
        ty::SMALL.size(11.0).weight(Weight::Semibold),
        t.tone_text(tone),
    );
    let size = vec2((g.size().x + 10.0).max(18.0), 18.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, radius::PILL, t.tone_bg(tone));
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, t.p.text);
    response
}

/// A solid notification dot/count on top of an icon button.
pub fn badge_on(ui: &Ui, anchor: Rect, tone: Tone, n: Option<&str>) {
    let t = tokens::of(ui);
    let painter = ui.painter();
    match n {
        None => {
            let c = pos2(anchor.right() - 7.0, anchor.top() + 7.0);
            painter.circle_filled(c, 4.5, t.p.panel);
            painter.circle_filled(c, 3.0, t.tone(tone));
        }
        Some(n) => {
            let g = galley(
                ui,
                n,
                ty::SMALL.size(10.0).weight(Weight::Semibold),
                t.on_tone(tone),
            );
            let w = (g.size().x + 8.0).max(16.0);
            let r = Rect::from_center_size(
                pos2(anchor.right() - 5.0, anchor.top() + 5.0),
                vec2(w, 16.0),
            );
            painter.rect(
                r,
                radius::PILL,
                t.tone(tone),
                Stroke::new(2.0, t.p.panel),
                StrokeKind::Outside,
            );
            painter.galley(r.center() - g.size() / 2.0, g, t.on_tone(tone));
        }
    }
}

fn kbd_box(painter: &egui::Painter, t: &tokens::Tokens, rect: Rect, g: Arc<egui::Galley>) {
    painter.rect(
        rect,
        radius::XS,
        if t.dark { t.p.hover } else { t.p.raised },
        t.border(),
        StrokeKind::Inside,
    );
    painter.galley(rect.center() - g.size() / 2.0, g, t.p.text_tertiary);
}

pub fn kbd(ui: &mut Ui, s: &str) -> Response {
    let t = tokens::of(ui);
    let g = galley(ui, s, ty::MONO_SMALL, t.p.text_tertiary);
    let (rect, response) = ui.allocate_exact_size(vec2(g.size().x + 10.0, 18.0), Sense::hover());
    kbd_box(ui.painter(), &t, rect, g);
    response
}

pub enum Face<'a> {
    Icon(char),
    Initials(&'a str),
}

pub fn avatar(ui: &mut Ui, face: Face, tone: Tone, d: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(d), Sense::hover());
    paint_avatar(ui, rect, face, tone);
    response
}

fn paint_avatar(ui: &Ui, rect: Rect, face: Face, tone: Tone) {
    let t = tokens::of(ui);
    let painter = ui.painter();
    let d = rect.width();
    painter.circle_filled(rect.center(), d / 2.0, t.tone_bg(tone));
    painter.circle_stroke(
        rect.center(),
        d / 2.0 - 0.5,
        Stroke::new(1.0, mix(t.tone_bg(tone), t.tone(tone), 0.25)),
    );
    match face {
        Face::Icon(g) => paint_icon(ui.painter(), rect.center(), g, d * 0.56, t.tone_text(tone)),
        Face::Initials(s) => {
            let g = galley(
                ui,
                s,
                ty::SMALL.size((d * 0.4).round()).weight(Weight::Semibold),
                t.tone_text(tone),
            );
            painter.galley(rect.center() - g.size() / 2.0, g, t.p.text);
        }
    }
}

pub fn dot(ui: &mut Ui, tone: Tone) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, t.tone(tone));
    response
}

/// A working dwarf's dot gets a soft halo.
pub fn live_dot(ui: &mut Ui, tone: Tone) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), 5.0, t.tone(tone).gamma_multiply(0.22));
    ui.painter().circle_filled(rect.center(), 3.0, t.tone(tone));
    response
}

// ---------------------------------------------------------------------------------------------
// Surfaces

/// A card: raised surface, hairline border, a whisper of shadow in light mode. Takes the
/// context so windows can build it before they have a Ui.
pub fn card_frame(ctx: &egui::Context) -> egui::Frame {
    let t = tokens::of_ctx(ctx);
    egui::Frame::new()
        .fill(t.p.raised)
        .stroke(if t.dark { t.hairline() } else { t.border() })
        .corner_radius(radius::LG)
        .inner_margin(Margin::same(14))
        .shadow(t.card_shadow())
}

/// Popovers and menus: raised, bordered, a soft drop shadow.
pub fn popover_frame(ctx: &egui::Context) -> egui::Frame {
    let t = tokens::of_ctx(ctx);
    egui::Frame::new()
        .fill(t.p.raised)
        .stroke(t.border())
        .corner_radius(radius::LG)
        .inner_margin(Margin::same(6))
        .shadow(t.popover_shadow())
}

pub fn callout(ui: &mut Ui, tone: Tone, glyph: char, body: impl FnOnce(&mut Ui)) {
    let t = tokens::of(ui);
    egui::Frame::new()
        .fill(t.tone_bg(tone))
        .corner_radius(radius::MD)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = space::MD + 2.0;
                icon_text(ui, glyph, 16.0, t.tone(tone));
                ui.vertical(body);
            });
        });
}

pub fn code_block(ui: &mut Ui, lang: Option<&str>, code: &str) {
    let t = tokens::of(ui);
    egui::Frame::new()
        .fill(t.p.sunken)
        .stroke(t.hairline())
        .corner_radius(radius::MD)
        .inner_margin(Margin {
            left: 12,
            right: 10,
            top: 8,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(lang) = lang {
                ui.horizontal(|ui| {
                    text_line(ui, lang, ty::SMALL, t.p.text_tertiary);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        icon_text(ui, icons::COPY, 14.0, t.p.text_tertiary);
                    });
                });
                ui.add_space(2.0);
            }
            text(ui, code, ty::MONO, t.p.text);
        });
}

pub fn hairline(ui: &mut Ui) {
    let t = tokens::of(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, t.hairline());
}

pub fn section_header(
    ui: &mut Ui,
    title: &str,
    count: Option<&str>,
    trailing: impl FnOnce(&mut Ui),
) {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.set_height(24.0);
        ui.spacing_mut().item_spacing.x = space::SM;
        caption(ui, title);
        if let Some(c) = count {
            text_line(ui, c, ty::CAPTION, t.p.text_disabled);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), trailing);
    });
}

/// A list row: leading slot, title + optional subtitle, trailing slot. Hover/selected fill.
pub struct Row<'a> {
    pub title: &'a str,
    pub subtitle: Option<&'a str>,
    pub selected: bool,
    /// Mockups and the component sheet only: the hover fill without the pointer.
    pub hovered: bool,
    pub height: f32,
}

pub fn row(
    ui: &mut Ui,
    spec: Row,
    leading: impl FnOnce(&mut Ui),
    trailing: impl FnOnce(&mut Ui),
) -> Response {
    let t = tokens::of(ui);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), spec.height), Sense::click());
    let hover = spec.hovered || response.hovered();
    if spec.selected || hover {
        ui.painter().rect_filled(
            rect,
            radius::SM,
            if spec.selected { t.p.active } else { t.p.hover },
        );
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(space::MD, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = space::MD + 2.0;
    // Selectable text would take the click from the row.
    child.style_mut().interaction.selectable_labels = false;
    leading(&mut child);
    let right = child.max_rect().right();
    let trailing_ui_rect = Rect::from_min_max(
        pos2(child.cursor().left(), rect.top()),
        pos2(right, rect.bottom()),
    );
    let mut tr = child.new_child(
        egui::UiBuilder::new()
            .max_rect(trailing_ui_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    tr.spacing_mut().item_spacing.x = space::SM;
    trailing(&mut tr);
    let trailing_w = tr.min_rect().width();
    let text_rect = Rect::from_min_max(
        pos2(child.cursor().left(), rect.top()),
        pos2(right - trailing_w - space::MD, rect.bottom()),
    );
    let mut tx = child.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    tx.spacing_mut().item_spacing.y = 0.0;
    let title_h = 18.0 + if spec.subtitle.is_some() { 16.0 } else { 0.0 };
    tx.add_space(((spec.height - title_h) / 2.0).max(0.0));
    text_line(&mut tx, spec.title, ty::LABEL, t.p.text);
    if let Some(s) = spec.subtitle {
        text_line(&mut tx, s, ty::SMALL, t.p.text_tertiary);
    }
    response
}

// ---------------------------------------------------------------------------------------------
// Navigation and form controls

/// Underline tabs. Returns the clicked index.
pub fn tabs(ui: &mut Ui, items: &[(&str, Option<&str>)], selected: usize) -> Option<usize> {
    let t = tokens::of(ui);
    let mut clicked = None;
    // Drawn straight into the caller's left-to-right ui, so the underline lands on its bottom.
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::XL + 2.0;
        for (i, (label, count)) in items.iter().enumerate() {
            let on = i == selected;
            let color = if on { t.p.text } else { t.p.text_tertiary };
            let g = galley(ui, label, ty::LABEL, color);
            let cg = count.map(|c| galley(ui, c, ty::SMALL, t.p.text_tertiary));
            let w = g.size().x + cg.as_ref().map_or(0.0, |c| c.size().x + 6.0);
            let (rect, response) = ui.allocate_exact_size(vec2(w, height::TAB_BAR), Sense::click());
            let y = rect.center().y - g.size().y / 2.0;
            let gw = g.size().x;
            ui.painter().galley(pos2(rect.left(), y), g, color);
            if let Some(c) = cg {
                ui.painter().galley(
                    pos2(rect.left() + gw + 6.0, rect.center().y - c.size().y / 2.0),
                    c,
                    color,
                );
            }
            if on {
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.right_bottom()),
                    1,
                    t.p.accent,
                );
            }
            if response.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

pub fn segmented(ui: &mut Ui, items: &[&str], selected: usize) -> Option<usize> {
    let t = tokens::of(ui);
    let gs: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, s)| {
            galley(
                ui,
                s,
                ty::LABEL,
                if i == selected {
                    t.p.text
                } else {
                    t.p.text_secondary
                },
            )
        })
        .collect();
    let seg_w: Vec<f32> = gs.iter().map(|g| g.size().x + 20.0).collect();
    let total = seg_w.iter().sum::<f32>() + 4.0;
    let (rect, response) = ui.allocate_exact_size(vec2(total, height::MD), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        radius::MD,
        if t.dark { t.p.sunken } else { t.p.active },
    );
    let mut x = rect.left() + 2.0;
    let mut clicked = None;
    for (i, g) in gs.into_iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(x, rect.top() + 2.0),
            vec2(seg_w[i], rect.height() - 4.0),
        );
        if i == selected {
            painter.add(t.card_shadow().as_shape(r, radius::SM));
            painter.rect(
                r,
                radius::SM,
                if t.dark { t.p.active } else { t.p.raised },
                if t.dark { t.border() } else { t.hairline() },
                StrokeKind::Inside,
            );
        }
        painter.galley(r.center() - g.size() / 2.0, g, t.p.text);
        if response.clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|p| r.contains(p))
        {
            clicked = Some(i);
        }
        x += seg_w[i];
    }
    clicked
}

pub fn toggle(ui: &mut Ui, on: bool) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::click());
    let k = ui.ctx().animate_bool(response.id, on);
    let painter = ui.painter();
    let off = t.p.border_strong;
    painter.rect_filled(rect, radius::PILL, mix(off, t.p.accent, k));
    let c = pos2(
        egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, k),
        rect.center().y,
    );
    painter.circle_filled(c + vec2(0.0, 0.5), 7.0, Color32::from_black_alpha(40));
    painter.circle_filled(c, 7.0, Color32::WHITE);
    response
}

pub fn checkbox(ui: &mut Ui, on: bool, label: &str) -> Response {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
        let painter = ui.painter();
        if on {
            painter.rect_filled(rect, radius::XS, t.p.accent);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                icons::CHECK,
                FontId::new(11.0, icons::family(ui.ctx())),
                t.p.on_accent,
            );
        } else {
            painter.rect(
                rect,
                radius::XS,
                t.p.raised,
                Stroke::new(1.0, t.p.border_strong),
                StrokeKind::Inside,
            );
        }
        text_line(ui, label, ty::UI, t.p.text);
        response
    })
    .inner
}

pub fn radio(ui: &mut Ui, on: bool) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
    let painter = ui.painter();
    if on {
        painter.circle_filled(rect.center(), 8.0, t.p.accent);
        painter.circle_filled(rect.center(), 3.0, t.p.on_accent);
    } else {
        painter.circle(
            rect.center(),
            7.5,
            t.p.raised,
            Stroke::new(1.0, t.p.border_strong),
        );
    }
    response
}

/// A text input in the kit's frame: [`field`] (one line) or [`text_area`] (grows from its
/// minimum to its maximum rows, then scrolls). Callers handle Enter themselves.
pub struct Input<'a> {
    text: &'a mut String,
    placeholder: &'a str,
    rows: Option<RangeInclusive<usize>>,
    width: Option<f32>,
    id: Option<egui::Id>,
    mono: bool,
    password: bool,
    bare: bool,
    body: bool,
}

/// A single-line text input, [`height::LG`] tall.
pub fn field<'a>(text: &'a mut String, placeholder: &'a str) -> Input<'a> {
    Input {
        text,
        placeholder,
        rows: None,
        width: None,
        id: None,
        mono: false,
        password: false,
        bare: false,
        body: false,
    }
}

/// A multi-line text input showing `rows.start()` to `rows.end()` lines.
pub fn text_area<'a>(
    text: &'a mut String,
    placeholder: &'a str,
    rows: RangeInclusive<usize>,
) -> Input<'a> {
    Input {
        rows: Some(rows),
        ..field(text, placeholder)
    }
}

impl Input<'_> {
    /// Defaults to the available width.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The text edit's id, for focusing it from a shortcut.
    pub fn id(mut self, id: egui::Id) -> Self {
        self.id = Some(id);
        self
    }

    /// JetBrains Mono, for commands.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Shows dots instead of the text.
    pub fn password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    /// No frame, padding or glow: for an input inside a container that draws them, with
    /// controls beside the text (the chat composer).
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// The 14 pt reading font, for messages.
    pub fn body(mut self) -> Self {
        self.body = true;
        self
    }

    /// Returns the text edit's response (`changed`, `has_focus`, `lost_focus`), its rect the
    /// whole frame.
    pub fn show(self, ui: &mut Ui) -> Response {
        let t = tokens::of(ui);
        let font = if self.mono {
            ty::MONO
        } else if self.body {
            ty::BODY
        } else {
            ty::UI
        }
        .resolve(ui.ctx());
        let pad = if self.bare { Vec2::ZERO } else { FIELD_PAD };
        let width = self.width.unwrap_or_else(|| ui.available_width());
        let id = self.id.unwrap_or_else(|| {
            let id = ui.next_auto_id();
            ui.skip_ahead_auto_ids(1);
            id
        });
        let line = ui.fonts_mut(|f| f.row_height(&font)) + ui.spacing().extra_text_line_spacing;
        let (edit, pad_y, max_height) = match &self.rows {
            None => (
                egui::TextEdit::singleline(self.text)
                    .min_size(vec2(width, height::LG))
                    .vertical_align(egui::Align::Center),
                0.0,
                None,
            ),
            Some(rows) => (
                egui::TextEdit::multiline(self.text).desired_rows(*rows.start()),
                pad.y,
                Some(line * *rows.end() as f32 + 2.0 * pad.y),
            ),
        };
        let edit = edit
            .id(id)
            // The padding is the edit's own, so a click anywhere in the frame focuses it.
            .frame(egui::Frame::NONE.inner_margin(Margin::symmetric(pad.x as i8, pad_y as i8)))
            .font(font.clone())
            .text_color(t.p.text)
            .hint_text(egui::RichText::new(self.placeholder).font(font))
            .password(self.password)
            // A disabled Ui doesn't stop a focused edit from taking keystrokes.
            .interactive(ui.is_enabled())
            .desired_width(width);
        // Painted under the edit once focus is known.
        let frame = [(); 2].map(|_| ui.painter().add(egui::Shape::Noop));
        let scope = ui.scope(|ui| {
            ui.visuals_mut().text_cursor.stroke = Stroke::new(1.5, t.p.accent);
            // The fade would blend into the panel behind, not the field's fill.
            ui.spacing_mut().scroll.fade.strength = 0.0;
            match max_height {
                None => ui.add(edit),
                Some(max_height) => {
                    egui::ScrollArea::vertical()
                        .id_salt(id.with("scroll"))
                        .max_height(max_height)
                        .show(ui, |ui| ui.add(edit))
                        .inner
                }
            }
        });
        let mut response = scope.inner;
        response.rect = scope.response.rect;
        if !self.bare {
            let shapes = field_frame(&t, response.rect, response.has_focus());
            for (slot, shape) in frame.into_iter().zip(shapes) {
                ui.painter().set(slot, shape);
            }
        }
        response
    }
}

impl egui::Widget for Input<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui)
    }
}

/// Text inset inside a field's frame.
const FIELD_PAD: Vec2 = vec2(10.0, 7.0);

/// A field's frame: sunken (raised in light mode), its border turning accent with a soft glow
/// while focused.
fn field_frame(t: &tokens::Tokens, rect: Rect, focused: bool) -> [egui::Shape; 2] {
    let fill = if t.dark { t.p.sunken } else { t.p.raised };
    let stroke = Stroke::new(1.0, if focused { t.p.accent } else { t.p.border });
    let frame = RectShape::new(rect, radius::MD, fill, stroke, StrokeKind::Inside);
    let glow = if focused {
        let glow = Stroke::new(3.0, t.p.accent.gamma_multiply(0.20));
        egui::Shape::Rect(RectShape::stroke(
            rect.expand(2.0),
            radius::MD + 2,
            glow,
            StrokeKind::Inside,
        ))
    } else {
        egui::Shape::Noop
    };
    [egui::Shape::Rect(frame), glow]
}

/// Mockups and the component sheet: a field drawn with `value` (or the placeholder) and,
/// when `focused`, the glow and a caret. Panes use [`field`].
pub fn field_display(
    ui: &mut Ui,
    width: f32,
    value: &str,
    placeholder: &str,
    focused: bool,
) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height::LG), Sense::click());
    let painter = ui.painter();
    for shape in field_frame(&t, rect, focused) {
        painter.add(shape);
    }
    let (s, c) = if value.is_empty() {
        (placeholder, t.p.text_tertiary)
    } else {
        (value, t.p.text)
    };
    let g = galley(ui, s, ty::UI, c);
    let x = rect.left() + FIELD_PAD.x;
    let gw = g.size().x;
    painter.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, c);
    if focused && !value.is_empty() {
        let cx = x + gw + 1.0;
        painter.vline(
            cx,
            rect.center().y - 8.0..=rect.center().y + 8.0,
            Stroke::new(1.5, t.p.accent),
        );
    }
    response
}

/// A dropdown: the current option's label (blank when `value` isn't among `options`) and a
/// caret; a click opens the options in a popover. Returns true when the user picked a
/// different option.
pub fn select<T: PartialEq + Clone>(
    ui: &mut Ui,
    id_salt: impl egui::AsIdSalt,
    width: f32,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let label = options
        .iter()
        .find(|(option, _)| option == value)
        .map_or("", |(_, label)| *label);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height::MD), Sense::click());
    paint_select(ui, rect, label);
    let mut changed = false;
    // Keyed by the caller's salt, so the open state survives layout changes around it.
    egui::Popup::menu(&response)
        .id(ui.make_persistent_id(id_salt))
        .frame(popover_frame(ui.ctx()))
        .width(width)
        .show(|ui| {
            for (option, label) in options {
                let on = option == value;
                let spec = Row {
                    title: label,
                    subtitle: None,
                    selected: on,
                    hovered: false,
                    height: height::ROW,
                };
                // The menu closes on any click.
                if row(ui, spec, |_| {}, |_| {}).clicked() && !on {
                    *value = option.clone();
                    changed = true;
                }
            }
        });
    changed
}

fn paint_select(ui: &Ui, rect: Rect, label: &str) {
    let t = tokens::of(ui);
    let painter = ui.painter();
    painter.rect(rect, radius::MD, t.p.raised, t.border(), StrokeKind::Inside);
    let g = galley(ui, label, ty::UI, t.p.text);
    painter.galley(
        pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0),
        g,
        t.p.text,
    );
    paint_icon(
        painter,
        pos2(rect.right() - 14.0, rect.center().y),
        icons::CARET_DOWN,
        13.0,
        t.p.text_tertiary,
    );
}

/// Mockups and the component sheet: a dropdown drawn with `value`. Panes use [`select`].
pub fn select_display(ui: &mut Ui, width: f32, value: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, height::MD), Sense::click());
    paint_select(ui, rect, value);
    response
}

/// A slider over `range`, dragged or stepped with ←/→ once focused, with `label(value)` on
/// its right. Integer values snap to whole steps; others step by 1 % of the range.
pub fn slider<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: RangeInclusive<N>,
    width: f32,
    label: impl Fn(N) -> String,
) -> Response {
    ui.horizontal(|ui| {
        let (rect, mut response) =
            ui.allocate_exact_size(vec2(width, 20.0), Sense::click_and_drag());
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        let track = slider_track(rect);
        let (lo, hi) = (range.start().to_f64(), range.end().to_f64());
        let mut x = value.to_f64();
        if let Some(pointer) = response.interact_pointer_pos() {
            let k = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
            x = egui::lerp(lo..=hi, f64::from(k));
        }
        if response.has_focus() {
            ui.memory_mut(|m| {
                let arrows = egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                };
                m.set_focus_lock_filter(response.id, arrows);
            });
            let step = if N::INTEGRAL { 1.0 } else { (hi - lo) / 100.0 };
            let (down, up) = ui.input(|i| {
                (
                    i.num_presses(egui::Key::ArrowLeft),
                    i.num_presses(egui::Key::ArrowRight),
                )
            });
            x += step * (up as f64 - down as f64);
        }
        let x = x.clamp(lo.min(hi), hi.max(lo));
        let next = N::from_f64(if N::INTEGRAL { x.round() } else { x });
        if next != *value {
            *value = next;
            response.mark_changed();
        }
        let k = egui::emath::remap_clamp(value.to_f64(), lo..=hi, 0.0..=1.0) as f32;
        paint_slider(ui, rect, k, response.has_focus());
        slider_label(ui, &label(*value));
        response
    })
    .inner
}

fn slider_track(rect: Rect) -> Rect {
    Rect::from_center_size(rect.center(), vec2(rect.width() - 14.0, 4.0))
}

fn paint_slider(ui: &Ui, rect: Rect, k: f32, focused: bool) {
    let t = tokens::of(ui);
    let painter = ui.painter();
    let track = slider_track(rect);
    painter.rect_filled(track, 2, t.p.active);
    let x = egui::lerp(track.left()..=track.right(), k);
    painter.rect_filled(
        Rect::from_min_max(track.left_top(), pos2(x, track.bottom())),
        2,
        t.p.accent,
    );
    let knob = pos2(x, rect.center().y);
    painter.circle_filled(knob + vec2(0.0, 0.5), 8.0, Color32::from_black_alpha(36));
    painter.circle(knob, 7.5, Color32::WHITE, t.border());
    if focused {
        focus_ring(
            ui,
            Rect::from_center_size(knob, Vec2::splat(15.0)),
            radius::PILL,
        );
    }
}

fn slider_label(ui: &mut Ui, value: &str) {
    ui.add_space(space::XS);
    let color = tokens::of(ui).p.text_secondary;
    text_line(ui, value, ty::UI.weight(Weight::Medium), color);
}

/// Mockups and the component sheet: a slider drawn at `k` (0–1) with `value` beside it.
/// Panes use [`slider`].
pub fn slider_display(ui: &mut Ui, width: f32, k: f32, value: &str) -> Response {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
        paint_slider(ui, rect, k, false);
        slider_label(ui, value);
        response
    })
    .inner
}

// ---------------------------------------------------------------------------------------------
// Layout

/// Lays `f` out left to right, flush with `rect`'s right edge. A right-to-left layout would
/// reverse the items, so a sizing pass measures them first.
pub fn align_right(ui: &mut Ui, rect: Rect, mut f: impl FnMut(&mut Ui)) {
    let ltr = egui::Layout::left_to_right(egui::Align::Center);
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
    f(&mut ui.new_child(egui::UiBuilder::new().max_rect(placed).layout(ltr)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::shapes;

    /// One frame of `draw` on a context with the theme installed.
    fn frame(dark: bool, draw: impl FnMut(&mut Ui)) -> egui::FullOutput {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), draw);
        output.textures_delta.clear();
        output
    }

    fn rects(output: &egui::FullOutput) -> Vec<RectShape> {
        shapes(output)
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(r) => Some(r.clone()),
                _ => None,
            })
            .collect()
    }

    /// The button's own background: the rect shape covering its response.
    fn button_shape(dark: bool, button: Button<'static>) -> (Rect, RectShape, tokens::Tokens) {
        let mut button = Some(button);
        let mut drawn = None;
        let output = frame(dark, |ui| {
            let rect = button.take().expect("one frame").show(ui).rect;
            drawn = Some((rect, tokens::of(ui)));
        });
        let (rect, t) = drawn.unwrap();
        let shape = rects(&output)
            .into_iter()
            .find(|r| r.rect == rect)
            .expect("background");
        (rect, shape, t)
    }

    #[test]
    fn button_sizes() {
        for (size, h) in [
            (Size::Sm, height::SM),
            (Size::Md, height::MD),
            (Size::Lg, height::LG),
        ] {
            let (rect, ..) = button_shape(true, button(Kind::Secondary, "Save").size(size));
            assert_eq!(rect.height(), h, "{h}");
        }
        let (rect, ..) = button_shape(true, icon_button(icons::GEAR));
        assert_eq!(rect.size(), Vec2::splat(height::MD));
    }

    #[test]
    fn button_kinds_take_their_tokens() {
        for dark in [true, false] {
            let (_, primary, t) = button_shape(dark, button(Kind::Primary, "Send"));
            assert_eq!(primary.fill, t.p.accent);
            let (_, secondary, t) = button_shape(dark, button(Kind::Secondary, "Cancel"));
            assert_eq!(secondary.fill, t.p.raised);
            assert_eq!(secondary.stroke, t.border());
            let (_, danger, _) = button_shape(dark, button(Kind::Danger, "Forget"));
            assert_eq!(
                danger.fill,
                Color32::TRANSPARENT,
                "danger shows its fill on hover only"
            );
        }
    }

    /// `add_enabled(false, ..)` draws the kit's disabled look once, not faded again by egui.
    #[test]
    fn disabled_buttons_draw_their_own_look_once() {
        let mut drawn = None;
        let output = frame(true, |ui| {
            let primary = ui.add_enabled(false, button(Kind::Primary, "Send")).rect;
            let secondary = ui
                .add_enabled(false, button(Kind::Secondary, "Cancel"))
                .rect;
            drawn = Some((primary, secondary, tokens::of(ui)));
        });
        let (primary, _, t) = drawn.unwrap();
        let fill = rects(&output)
            .into_iter()
            .find(|r| r.rect == primary)
            .unwrap()
            .fill;
        assert_eq!(fill, mix(t.p.panel, t.p.accent, 0.35));
        let label = shapes(&output)
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == "Cancel" => Some(text),
                _ => None,
            })
            .expect("label");
        let color = label.galley.job.sections[0].format.color;
        let drawn = if color == Color32::PLACEHOLDER {
            label.fallback_color
        } else {
            color
        };
        assert_eq!(drawn, t.p.text_disabled);
        assert_eq!(label.opacity_factor, 1.0);
    }

    #[test]
    fn pills_and_badges() {
        let mut drawn = None;
        let output = frame(true, |ui| {
            let pill = pill(ui, Tone::Warning, true, "needs input").rect;
            let badge = count_badge(ui, Tone::Accent, "3").rect;
            drawn = Some((pill, badge, tokens::of(ui)));
        });
        let (pill, badge, t) = drawn.unwrap();
        assert_eq!(pill.height(), 20.0);
        assert!(badge.width() >= 18.0 && badge.height() == 18.0);
        let fill = rects(&output)
            .into_iter()
            .find(|r| r.rect == pill)
            .unwrap()
            .fill;
        assert_eq!(fill, t.tone_bg(Tone::Warning));
    }

    #[test]
    fn needs_pill_tones() {
        assert_eq!(needs_look(0, 0).0, Tone::Neutral);
        assert_eq!(needs_look(3, 0).0, Tone::Warning);
        assert_eq!(needs_look(3, 1).0, Tone::Danger);
        assert_eq!(needs_look(3, 1).2, "3 need you · 1 urgent");
    }

    /// The trailing cluster ends at the rect's right edge with its items in reading order.
    #[test]
    fn align_right_keeps_reading_order() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 28.0));
        let mut placed = None;
        frame(true, |ui| {
            align_right(ui, area, |ui| {
                let first = text_line(ui, "first", ty::UI, Color32::WHITE).rect;
                let second = text_line(ui, "second", ty::UI, Color32::WHITE).rect;
                // The sizing pass runs first; the last call is the placed one.
                placed = Some((first, second));
            });
        });
        let (first, second) = placed.unwrap();
        assert!(first.right() <= second.left(), "{first:?} {second:?}");
        assert!((second.right() - area.right()).abs() < 0.5, "{second:?}");
    }

    #[test]
    fn tab_underline_sits_on_the_strip_bottom() {
        let mut strip = Rect::NOTHING;
        let mut accent = Color32::PLACEHOLDER;
        let output = frame(true, |ui| {
            accent = tokens::of(ui).p.accent;
            // Taller than the tab bar, bottom-aligned, as pane headers lay it out.
            let (rect, _) = ui.allocate_exact_size(vec2(300.0, 40.0), Sense::hover());
            strip = rect;
            let layout = egui::Layout::left_to_right(egui::Align::Max);
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
            tabs(&mut row, &[("Chat", None), ("Screen", Some("2"))], 1);
        });
        let underline = rects(&output)
            .into_iter()
            .find(|r| r.fill == accent)
            .expect("underline");
        assert_eq!(underline.rect.bottom(), strip.bottom());
    }

    /// Several frames on one themed context, with input events.
    struct Harness {
        ctx: egui::Context,
        time: f64,
    }

    impl Harness {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::ui::theme::install(&ctx);
            Harness { ctx, time: 0.0 }
        }

        fn frame(
            &mut self,
            events: Vec<egui::Event>,
            draw: impl FnMut(&mut Ui),
        ) -> egui::FullOutput {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(input, draw);
            output.textures_delta.clear();
            output
        }

        fn focus(&mut self, id: egui::Id) {
            self.ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    fn pointer(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn typing_into_a_field_edits_its_string() {
        let id = egui::Id::new("search");
        let mut h = Harness::new();
        let mut text = String::new();
        let mut response_id = None;
        let mut draw =
            |ui: &mut Ui| response_id = Some(ui.add(field(&mut text, "Search").id(id)).id);
        h.frame(vec![], &mut draw);
        h.focus(id);
        h.frame(vec![], &mut draw);
        h.frame(vec![egui::Event::Text("demo".into())], &mut draw);
        assert_eq!(text, "demo");
        assert_eq!(response_id, Some(id), "callers focus it by this id");
    }

    #[test]
    fn a_disabled_field_ignores_typing() {
        let id = egui::Id::new("name");
        let mut h = Harness::new();
        let mut text = "Karl".to_owned();
        for events in [vec![], vec![], vec![egui::Event::Text("x".into())]] {
            h.focus(id);
            h.frame(events, |ui| {
                ui.add_enabled(false, field(&mut text, "").id(id));
            });
        }
        assert_eq!(text, "Karl");
    }

    #[test]
    fn a_focused_field_draws_the_glow() {
        let id = egui::Id::new("glow");
        let mut h = Harness::new();
        let glows = |h: &mut Harness| {
            let mut rect = Rect::NOTHING;
            let output = h.frame(vec![], |ui| {
                rect = ui.add(field(&mut String::new(), "Ask").id(id)).rect;
            });
            rects(&output).iter().any(|r| r.rect == rect.expand(2.0))
        };
        assert!(!glows(&mut h), "no glow without focus");
        h.focus(id);
        assert!(glows(&mut h));
    }

    #[test]
    fn text_area_grows_between_its_rows() {
        let mut h = Harness::new();
        let mut height = |lines: usize| {
            let mut text = vec!["line"; lines].join("\n");
            let mut height = 0.0;
            h.frame(vec![], |ui| {
                height = ui
                    .add(text_area(&mut text, "Reply", 2..=4).width(300.0))
                    .rect
                    .height();
            });
            height
        };
        let (one, two, three, four, ten) = (height(1), height(2), height(3), height(4), height(10));
        assert!(
            (one - two).abs() < 1.0,
            "never below the minimum: {one} {two}"
        );
        assert!(two < three && three < four, "{two} {three} {four}");
        assert_eq!(four, ten, "scrolls past the maximum");
    }

    /// A bare input draws no frame or glow of its own, even focused; `body` sets 14 pt.
    #[test]
    fn a_bare_input_leaves_the_frame_to_its_container() {
        let id = egui::Id::new("composer");
        let mut h = Harness::new();
        h.frame(vec![], |ui| {
            ui.add(text_area(&mut String::new(), "Ask", 2..=8).id(id));
        });
        h.focus(id);
        let mut rect = Rect::NOTHING;
        let output = h.frame(vec![], |ui| {
            rect = ui
                .add(
                    text_area(&mut String::new(), "Ask", 2..=8)
                        .id(id)
                        .bare()
                        .body(),
                )
                .rect;
        });
        assert!(
            !rects(&output).iter().any(|r| {
                let visible = r.stroke.width > 0.0 || r.fill != Color32::TRANSPARENT;
                visible && (r.rect == rect || r.rect == rect.expand(2.0))
            }),
            "no frame, no glow"
        );
        let hint = crate::ui::test_util::shapes(&output)
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t) if t.galley.text() == "Ask" => Some(t.galley.clone()),
                _ => None,
            })
            .expect("placeholder");
        assert_eq!(hint.job.sections[0].format.font_id.size, ty::BODY.size);
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Model {
        Opus,
        Sonnet,
    }

    #[test]
    fn select_picks_an_option() {
        let mut model = Model::Opus;
        let mut changed = false;
        let options = [(Model::Opus, "Opus"), (Model::Sonnet, "Sonnet")];
        crate::ui::test_util::click_labels(&["Opus", "Sonnet"], |ui| {
            changed |= select(ui, "model", 160.0, &mut model, &options);
        });
        assert_eq!(model, Model::Sonnet);
        assert!(changed);
    }

    #[test]
    fn slider_follows_a_drag_and_the_arrow_keys() {
        let mut h = Harness::new();
        let mut minutes = 15u32;
        let mut step = |h: &mut Harness, events: Vec<egui::Event>| {
            let mut out = (Rect::NOTHING, false);
            h.frame(events, |ui| {
                let response = slider(ui, &mut minutes, 0..=60, 240.0, |m| format!("{m} min"));
                out = (response.rect, response.has_focus());
            });
            out
        };
        let (rect, _) = step(&mut h, vec![]);
        let track = slider_track(rect);
        let from = pos2(egui::lerp(track.x_range(), 0.25), rect.center().y);
        let to = pos2(egui::lerp(track.x_range(), 0.75), rect.center().y);
        step(&mut h, vec![egui::Event::PointerMoved(from)]);
        step(&mut h, vec![pointer(from, true)]);
        step(&mut h, vec![egui::Event::PointerMoved(to)]);
        let (_, focused) = step(&mut h, vec![pointer(to, false)]);
        assert!(focused, "a drag focuses the slider");
        step(&mut h, vec![key(egui::Key::ArrowRight)]);
        let (_, focused) = step(&mut h, vec![]);
        assert!(focused, "the arrow kept focus on the slider");
        assert_eq!(minutes, 46, "dragged to 45, then one step right");
    }

    /// Panes' headless tests skip the theme; the kit must still draw there.
    #[test]
    fn components_draw_on_a_bare_context() {
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                button(Kind::Primary, "Send")
                    .icon(icons::SEND)
                    .kbd("⌘↵")
                    .show(ui);
                icon_button(icons::GEAR).show(ui);
                pill(ui, Tone::Info, true, "working");
                needs_pill(ui, 2, 1);
                count_badge(ui, Tone::Accent, "3");
                kbd(ui, "⌘K");
                avatar(ui, Face::Initials("DC"), Tone::Info, 28.0);
                caption(ui, "Repos");
                rich(
                    ui,
                    ty::BODY,
                    &[Span::T("a "), Span::Code("b"), Span::Link("c")],
                );
                card_frame(ui.ctx()).show(ui, |ui| code_block(ui, Some("rust"), "let x = 1;"));
                section_header(ui, "Dwarves", Some("4"), |_| {});
                tabs(ui, &[("Chat", None)], 0);
                segmented(ui, &["Forge", "Graphite"], 0);
                checkbox(ui, true, "Enabled");
                toggle(ui, true);
                field_display(ui, 160.0, "", "Search", true);
                slider_display(ui, 120.0, 0.5, "50%");
            });
            output.textures_delta.clear();
        }
    }
}
