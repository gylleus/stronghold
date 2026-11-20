#![allow(dead_code)]
//! The component set: every pane builds from these instead of styling stock widgets one-off.
//! Prototype of what `src/ui/kit.rs` would hold.

use super::tokens::{Font, Tokens, Tone, Weight, height, icon_family, mix, radius, space, ty};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, text::LayoutJob, vec2,
};
use std::sync::Arc;

pub mod icon {
    //! Phosphor glyphs used by the mockups.
    pub const GEAR: char = '\u{e272}';
    pub const SEARCH: char = '\u{e30c}';
    pub const BELL: char = '\u{e0d0}';
    pub const MEGAPHONE: char = '\u{e642}';
    pub const LIGHTNING: char = '\u{e2de}';
    pub const CHAT: char = '\u{e16c}';
    pub const CARET_DOWN: char = '\u{e136}';
    pub const CARET_RIGHT: char = '\u{e13a}';
    pub const DOTS: char = '\u{e1fe}';
    pub const PLUS: char = '\u{e3d4}';
    pub const CHECK: char = '\u{e182}';
    pub const X: char = '\u{e4f6}';
    pub const SIDEBAR: char = '\u{ec24}';
    pub const TERMINAL: char = '\u{eae8}';
    pub const CROWN: char = '\u{e614}';
    pub const FOLDER: char = '\u{e25a}';
    pub const BRANCH: char = '\u{e278}';
    pub const PULL_REQUEST: char = '\u{e282}';
    pub const CLOCK: char = '\u{e19a}';
    pub const ARROW_UP: char = '\u{e08e}';
    pub const SEND: char = '\u{e398}';
    pub const MIC: char = '\u{e326}';
    pub const COPY: char = '\u{e1ca}';
    pub const REFRESH: char = '\u{e036}';
    pub const SPARKLE: char = '\u{e6a2}';
    pub const WARNING_CIRCLE: char = '\u{e4e2}';
    pub const WARNING: char = '\u{e4e0}';
    pub const QUESTION: char = '\u{e3e8}';
    pub const FUNNEL: char = '\u{e266}';
    pub const COMMAND: char = '\u{e1c4}';
    pub const KEYBOARD: char = '\u{e2d8}';
    pub const MOON: char = '\u{e330}';
    pub const PALETTE: char = '\u{e6c8}';
    pub const SPEAKER: char = '\u{e44a}';
    pub const ROBOT: char = '\u{e762}';
    pub const HARD_HAT: char = '\u{ed46}';
    pub const TREE: char = '\u{e67c}';
    pub const ENVELOPE: char = '\u{e218}';
    pub const TRAY: char = '\u{e4aa}';
    pub const ARCHIVE: char = '\u{e00c}';
    pub const GHOST: char = '\u{e62a}';
    pub const CHECK_CIRCLE: char = '\u{e184}';
    pub const X_CIRCLE: char = '\u{e4f8}';
    pub const INFO: char = '\u{e2ce}';
    pub const SPINNER: char = '\u{eb44}';
    pub const HOURGLASS: char = '\u{e2b8}';
    pub const OPEN_OUT: char = '\u{e5de}';
    pub const PLAY: char = '\u{e3d0}';
    pub const STOP: char = '\u{e46c}';
    pub const ARROW_LEFT: char = '\u{e058}';
    pub const ARROW_RIGHT: char = '\u{e06c}';
    pub const GRID: char = '\u{e464}';
    pub const HAMMER: char = '\u{e80e}';
    pub const COINS: char = '\u{e78e}';
    pub const SHIELD: char = '\u{e40c}';
    pub const KEY: char = '\u{e2d6}';
    pub const USER: char = '\u{e4c4}';
    pub const FILES: char = '\u{e710}';
    pub const FILE_TEXT: char = '\u{e23a}';
    pub const PENCIL: char = '\u{e3b4}';
    pub const TRASH: char = '\u{e4a6}';
    pub const CLIPBOARD: char = '\u{e198}';
    pub const PIN: char = '\u{e3e2}';
    pub const SLIDERS: char = '\u{e434}';
    pub const GAUGE: char = '\u{e628}';
    pub const PULSE: char = '\u{e000}';
    pub const FLAG: char = '\u{e244}';
    pub const RETURN: char = '\u{e018}';
    pub const LOCK: char = '\u{e308}';
    pub const BRAIN: char = '\u{e74e}';
    pub const PLUG: char = '\u{e946}';
    pub const USERS: char = '\u{e68e}';
    pub const SCROLL: char = '\u{eb7a}';
    pub const WAVE: char = '\u{e580}';
}

// ---------------------------------------------------------------------------------------------
// Text

pub fn job(text: &str, f: Font, color: Color32, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: f.id(),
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
    ui.painter().layout_job(job(text, f, color, f32::INFINITY))
}

/// Wrapping text in the flow.
pub fn text(ui: &mut Ui, s: &str, f: Font, color: Color32) -> Response {
    let j = job(s, f, color, ui.available_width());
    ui.add(egui::Label::new(j).wrap())
}

/// Text that never wraps; truncated with … when `max` is set.
pub fn text_line(ui: &mut Ui, s: &str, f: Font, color: Color32) -> Response {
    let mut j = job(s, f, color, ui.available_width());
    j.wrap.max_rows = 1;
    j.wrap.break_anywhere = true;
    ui.add(egui::Label::new(j).truncate())
}

pub fn caption(ui: &mut Ui, s: &str, t: &Tokens) -> Response {
    text_line(ui, &s.to_uppercase(), ty::CAPTION, t.p.text_tertiary)
}

/// A span of rich text: plain, emphasized, code or link.
pub enum Span<'a> {
    T(&'a str),
    B(&'a str),
    Code(&'a str),
    Link(&'a str),
    Dim(&'a str),
}

pub fn rich(ui: &mut Ui, t: &Tokens, f: Font, spans: &[Span]) -> Response {
    let mut j = LayoutJob::default();
    let fmt = |font: Font, color: Color32| egui::TextFormat {
        font_id: font.id(),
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
                let mut format = fmt(
                    Font {
                        size: f.size - 1.5,
                        ..ty::MONO
                    },
                    t.p.text,
                );
                format.line_height = f.line_height;
                format.background = t.p.active;
                format.expand_bg = 2.0;
                j.append(&format!("\u{2009}{s}\u{2009}"), 0.0, format)
            }
        }
    }
    j.wrap.max_width = ui.available_width();
    ui.add(egui::Label::new(j).wrap())
}

pub fn icon_text(ui: &mut Ui, glyph: char, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_icon(ui, rect.center(), glyph, size, color);
    response
}

pub fn paint_icon(ui: &Ui, center: Pos2, glyph: char, size: f32, color: Color32) {
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        glyph,
        FontId::new(size, icon_family(false)),
        color,
    );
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

/// A forced interaction state, for the component sheet only.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Force {
    #[default]
    None,
    Hover,
    Pressed,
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
    pub fn force(mut self, force: Force) -> Self {
        self.force = force;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    pub fn show(self, ui: &mut Ui, t: &Tokens) -> Response {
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
        let disabled = self.force == Force::Disabled;
        let (fg, fg_hover) = match self.kind {
            Kind::Primary => (p.on_accent, p.on_accent),
            Kind::Secondary => (p.text, p.text),
            Kind::Ghost if icon_only => (p.text_secondary, p.text),
            Kind::Ghost => (p.text_secondary, p.text),
            Kind::Danger => (t.tone_text(Tone::Danger), t.tone_text(Tone::Danger)),
        };
        let label = (!self.label.is_empty()).then(|| galley(ui, self.label, font, fg));
        let kbd = self
            .kbd
            .map(|k| galley(ui, k, ty::MONO_SMALL, p.text_tertiary));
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
        let pressed = self.force == Force::Pressed || response.is_pointer_button_down_on();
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
                    mix(p.panel, p.hover, hover).gamma_multiply(if hover > 0.0 { 1.0 } else { 0.0 })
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
        let painter = ui.painter();
        let (fill, fg) = if disabled {
            match self.kind {
                Kind::Primary => (mix(p.panel, p.accent, 0.35), mix(p.panel, p.on_accent, 0.6)),
                _ => (fill, p.text_disabled),
            }
        } else {
            (fill, mix(fg, fg_hover, hover))
        };
        painter.rect(
            rect,
            CornerRadius::same(r),
            fill,
            stroke,
            StrokeKind::Inside,
        );
        if self.force == Force::Focus || response.has_focus() {
            focus_ring(ui, t, rect, r);
        }
        let mut x = if icon_only {
            rect.center().x - icon_size / 2.0
        } else {
            rect.center().x - w / 2.0
        };
        let cy = rect.center().y;
        if let Some(glyph) = self.icon {
            paint_icon(ui, pos2(x + icon_size / 2.0, cy), glyph, icon_size, fg);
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
                ui,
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
                let g = galley(
                    ui,
                    self.kbd.unwrap_or_default(),
                    ty::MONO_SMALL,
                    p.on_accent.gamma_multiply(0.85),
                );
                painter.rect_filled(
                    kr,
                    CornerRadius::same(radius::XS),
                    p.on_accent.gamma_multiply(0.16),
                );
                painter.galley(kr.center() - g.size() / 2.0, g, p.on_accent);
            } else {
                kbd_box(ui, t, kr, k);
            }
        }
        response
    }
}

pub fn focus_ring(ui: &Ui, t: &Tokens, rect: Rect, r: u8) {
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

pub fn pill(ui: &mut Ui, t: &Tokens, tone: Tone, dot: bool, s: &str) -> Response {
    let g = galley(ui, s, ty::SMALL.weight(Weight::Medium), t.tone_text(tone));
    let dot_w = if dot { 6.0 + space::SM } else { 0.0 };
    let size = vec2(g.size().x + dot_w + 16.0, 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius::PILL), t.tone_bg(tone));
    let mut x = rect.left() + 8.0;
    if dot {
        painter.circle_filled(pos2(x + 3.0, rect.center().y), 3.0, t.tone(tone));
        x += dot_w;
    }
    painter.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, t.p.text);
    response
}

/// The always-visible "needs you" indicator (Orrin Beaconhall's Envoy work owns the rule
/// behind it). Solid tone when something waits, so it never gets lost among other chips;
/// Danger when anything is urgent; a muted pill in the same slot when nothing waits.
pub fn needs_pill(ui: &mut Ui, t: &Tokens, n: usize, urgent: usize) -> Response {
    let (tone, glyph, label) = match (n, urgent) {
        (0, _) => (Tone::Neutral, icon::CHECK, "Nothing needs you".to_owned()),
        (n, 0) => (Tone::Warning, icon::WAVE, format!("{n} need you")),
        (n, u) => (
            Tone::Danger,
            icon::WAVE,
            format!("{n} need you · {u} urgent"),
        ),
    };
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
        CornerRadius::same(radius::PILL),
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    paint_icon(
        ui,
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

pub fn count_badge(ui: &mut Ui, t: &Tokens, tone: Tone, n: &str) -> Response {
    let g = galley(
        ui,
        n,
        Font {
            size: 11.0,
            ..ty::SMALL
        }
        .weight(Weight::Semibold),
        t.tone_text(tone),
    );
    let size = vec2((g.size().x + 10.0).max(18.0), 18.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius::PILL), t.tone_bg(tone));
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, t.p.text);
    response
}

/// A solid notification dot/count on top of an icon button.
pub fn badge_on(ui: &Ui, t: &Tokens, anchor: Rect, tone: Tone, n: Option<&str>) {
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
                Font {
                    size: 10.0,
                    ..ty::SMALL
                }
                .weight(Weight::Semibold),
                Color32::WHITE,
            );
            let w = (g.size().x + 8.0).max(16.0);
            let r = Rect::from_center_size(
                pos2(anchor.right() - 5.0, anchor.top() + 5.0),
                vec2(w, 16.0),
            );
            painter.rect(
                r,
                CornerRadius::same(radius::PILL),
                t.tone(tone),
                Stroke::new(2.0, t.p.panel),
                StrokeKind::Outside,
            );
            let fg = if tone == Tone::Accent {
                t.p.on_accent
            } else {
                Color32::WHITE
            };
            painter.galley(r.center() - g.size() / 2.0, g, fg);
        }
    }
}

fn kbd_box(ui: &Ui, t: &Tokens, rect: Rect, g: Arc<egui::Galley>) {
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(radius::XS),
        if t.dark { t.p.hover } else { t.p.raised },
        Stroke::new(1.0, t.p.border),
        StrokeKind::Inside,
    );
    painter.galley(rect.center() - g.size() / 2.0, g, t.p.text_tertiary);
}

pub fn kbd(ui: &mut Ui, t: &Tokens, s: &str) -> Response {
    let g = galley(ui, s, ty::MONO_SMALL, t.p.text_tertiary);
    let (rect, response) = ui.allocate_exact_size(vec2(g.size().x + 10.0, 18.0), Sense::hover());
    kbd_box(ui, t, rect, g);
    response
}

pub enum Face<'a> {
    Icon(char),
    Initials(&'a str),
}

pub fn avatar(ui: &mut Ui, t: &Tokens, face: Face, tone: Tone, d: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(d), Sense::hover());
    paint_avatar(ui, t, rect, face, tone);
    response
}

pub fn paint_avatar(ui: &Ui, t: &Tokens, rect: Rect, face: Face, tone: Tone) {
    let painter = ui.painter();
    let d = rect.width();
    painter.circle_filled(rect.center(), d / 2.0, t.tone_bg(tone));
    painter.circle_stroke(
        rect.center(),
        d / 2.0 - 0.5,
        Stroke::new(1.0, mix(t.tone_bg(tone), t.tone(tone), 0.25)),
    );
    match face {
        Face::Icon(g) => paint_icon(ui, rect.center(), g, d * 0.56, t.tone_text(tone)),
        Face::Initials(s) => {
            let g = galley(
                ui,
                s,
                Font {
                    size: (d * 0.4).round(),
                    ..ty::SMALL
                }
                .weight(Weight::Semibold),
                t.tone_text(tone),
            );
            painter.galley(rect.center() - g.size() / 2.0, g, t.p.text);
        }
    }
}

pub fn dot(ui: &mut Ui, t: &Tokens, tone: Tone) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, t.tone(tone));
    response
}

/// A working dwarf's dot gets a soft halo.
pub fn live_dot(ui: &mut Ui, t: &Tokens, tone: Tone) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), 5.0, t.tone(tone).gamma_multiply(0.22));
    ui.painter().circle_filled(rect.center(), 3.0, t.tone(tone));
    response
}

// ---------------------------------------------------------------------------------------------
// Surfaces

pub fn card_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::new()
        .fill(t.p.raised)
        .stroke(Stroke::new(
            1.0,
            if t.dark {
                t.p.border_subtle
            } else {
                t.p.border
            },
        ))
        .corner_radius(CornerRadius::same(radius::LG))
        .inner_margin(Margin::same(14))
        .shadow(t.card_shadow())
}

pub fn popover_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::new()
        .fill(t.p.raised)
        .stroke(Stroke::new(1.0, t.p.border))
        .corner_radius(CornerRadius::same(radius::LG))
        .inner_margin(Margin::same(6))
        .shadow(t.popover_shadow())
}

pub fn callout(ui: &mut Ui, t: &Tokens, tone: Tone, glyph: char, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(t.tone_bg(tone))
        .corner_radius(CornerRadius::same(radius::MD))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = space::MD + 2.0;
                icon_text(ui, glyph, 16.0, t.tone(tone));
                ui.vertical(|ui| body(ui));
            });
        });
}

pub fn code_block(ui: &mut Ui, t: &Tokens, lang: Option<&str>, code: &str) {
    egui::Frame::new()
        .fill(t.p.sunken)
        .stroke(Stroke::new(1.0, t.p.border_subtle))
        .corner_radius(CornerRadius::same(radius::MD))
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
                        icon_text(ui, icon::COPY, 14.0, t.p.text_tertiary);
                    });
                });
                ui.add_space(2.0);
            }
            text(ui, code, ty::MONO, t.p.text);
        });
}

pub fn hairline(ui: &mut Ui, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, t.hairline());
}

pub fn section_header(
    ui: &mut Ui,
    t: &Tokens,
    title: &str,
    count: Option<&str>,
    trailing: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.set_height(24.0);
        ui.spacing_mut().item_spacing.x = space::SM;
        caption(ui, title, t);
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
    pub hovered: bool,
    pub height: f32,
}

pub fn row(
    ui: &mut Ui,
    t: &Tokens,
    spec: Row,
    leading: impl FnOnce(&mut Ui),
    trailing: impl FnOnce(&mut Ui),
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), spec.height), Sense::click());
    let hover = spec.hovered || response.hovered();
    if spec.selected || hover {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(radius::SM),
            if spec.selected { t.p.active } else { t.p.hover },
        );
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(space::MD, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = space::MD + 2.0;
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
pub fn tabs(
    ui: &mut Ui,
    t: &Tokens,
    items: &[(&str, Option<&str>)],
    selected: usize,
) -> Option<usize> {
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
                    CornerRadius::same(1),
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

pub fn segmented(ui: &mut Ui, t: &Tokens, items: &[&str], selected: usize) -> Option<usize> {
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
        CornerRadius::same(radius::MD),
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
            painter.add(t.card_shadow().as_shape(r, CornerRadius::same(radius::SM)));
            painter.rect(
                r,
                CornerRadius::same(radius::SM),
                if t.dark { t.p.active } else { t.p.raised },
                Stroke::new(
                    1.0,
                    if t.dark {
                        t.p.border
                    } else {
                        t.p.border_subtle
                    },
                ),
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

pub fn toggle(ui: &mut Ui, t: &Tokens, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::click());
    let k = ui.ctx().animate_bool_with_time(response.id, on, 0.12);
    let painter = ui.painter();
    let off = t.p.border_strong;
    painter.rect_filled(
        rect,
        CornerRadius::same(radius::PILL),
        mix(off, t.p.accent, k),
    );
    let c = pos2(
        egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, k),
        rect.center().y,
    );
    painter.circle_filled(c + vec2(0.0, 0.5), 7.0, Color32::from_black_alpha(40));
    painter.circle_filled(c, 7.0, Color32::WHITE);
    response
}

pub fn checkbox(ui: &mut Ui, t: &Tokens, on: bool, label: &str) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
        let painter = ui.painter();
        if on {
            painter.rect_filled(rect, CornerRadius::same(radius::XS), t.p.accent);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon::CHECK,
                FontId::new(11.0, icon_family(true)),
                t.p.on_accent,
            );
        } else {
            painter.rect(
                rect,
                CornerRadius::same(radius::XS),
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

pub fn radio(ui: &mut Ui, t: &Tokens, on: bool) -> Response {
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

/// A single-line input as drawn (value or placeholder), optionally focused.
pub fn field(
    ui: &mut Ui,
    t: &Tokens,
    width: f32,
    value: &str,
    placeholder: &str,
    focused: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, height::LG), Sense::click());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(radius::MD),
        if t.dark { t.p.sunken } else { t.p.raised },
        Stroke::new(1.0, if focused { t.p.accent } else { t.p.border }),
        StrokeKind::Inside,
    );
    if focused {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(radius::MD + 2),
            Stroke::new(3.0, t.p.accent.gamma_multiply(0.20)),
            StrokeKind::Inside,
        );
    }
    let (s, c) = if value.is_empty() {
        (placeholder, t.p.text_tertiary)
    } else {
        (value, t.p.text)
    };
    let g = galley(ui, s, ty::UI, c);
    let x = rect.left() + 10.0;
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

pub fn select(ui: &mut Ui, t: &Tokens, width: f32, value: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, height::MD), Sense::click());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(radius::MD),
        t.p.raised,
        Stroke::new(1.0, t.p.border),
        StrokeKind::Inside,
    );
    let g = galley(ui, value, ty::UI, t.p.text);
    painter.galley(
        pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0),
        g,
        t.p.text,
    );
    paint_icon(
        ui,
        pos2(rect.right() - 14.0, rect.center().y),
        icon::CARET_DOWN,
        13.0,
        t.p.text_tertiary,
    );
    response
}

pub fn slider(ui: &mut Ui, t: &Tokens, width: f32, k: f32, value: &str) -> Response {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
        let painter = ui.painter();
        let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 14.0, 4.0));
        painter.rect_filled(track, CornerRadius::same(2), t.p.active);
        let x = egui::lerp(track.left()..=track.right(), k);
        painter.rect_filled(
            Rect::from_min_max(track.left_top(), pos2(x, track.bottom())),
            CornerRadius::same(2),
            t.p.accent,
        );
        painter.circle_filled(
            pos2(x, rect.center().y + 0.5),
            8.0,
            Color32::from_black_alpha(36),
        );
        painter.circle(
            pos2(x, rect.center().y),
            7.5,
            Color32::WHITE,
            Stroke::new(1.0, t.p.border),
        );
        ui.add_space(space::XS);
        text_line(ui, value, ty::UI.weight(Weight::Medium), t.p.text_secondary);
        response
    })
    .inner
}
