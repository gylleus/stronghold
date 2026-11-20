#![allow(dead_code)]
//! Design tokens for the proposed look: palette per direction and theme, type scale, spacing,
//! radii, shadows and motion. Prototype of what `src/ui/tokens.rs` would hold.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, epaint, vec2,
};
use std::sync::Arc;

/// The two palettes offered to Karl. Everything else (type, spacing, shape) is shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Cool neutral greys with an indigo accent (Linear/Zed-like).
    Graphite,
    /// Warm stone neutrals with the King's gold as accent.
    Forge,
}

impl Direction {
    pub fn slug(self) -> &'static str {
        match self {
            Direction::Graphite => "graphite",
            Direction::Forge => "forge",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Direction::Graphite => "Graphite",
            Direction::Forge => "Forge",
        }
    }
}

/// Semantic colours. Panes never name a hex value; they name one of these.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Behind panes: the gaps of the dock, the window background.
    pub canvas: Color32,
    /// Pane surface.
    pub panel: Color32,
    /// Cards, inputs, popovers: one step up from the panel.
    pub raised: Color32,
    /// Code blocks and wells: one step down.
    pub sunken: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub border_subtle: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub text_disabled: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    /// Accent used as text or icon on a panel (links, selected nav).
    pub accent_text: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub info: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Palette {
    pub fn of(direction: Direction, dark: bool) -> Self {
        match (direction, dark) {
            (Direction::Graphite, true) => Palette {
                canvas: hex(0x0b0c0e),
                panel: hex(0x111214),
                raised: hex(0x18191c),
                sunken: hex(0x0c0d0f),
                hover: hex(0x1e1f23),
                active: hex(0x25262b),
                border_subtle: hex(0x1f2024),
                border: hex(0x2a2b30),
                border_strong: hex(0x3a3b41),
                text: hex(0xededef),
                text_secondary: hex(0xa1a1aa),
                text_tertiary: hex(0x71717a),
                text_disabled: hex(0x4b4b53),
                accent: hex(0x7b72f5),
                accent_hover: hex(0x8c84f7),
                on_accent: hex(0xffffff),
                accent_text: hex(0xa9a2ff),
                success: hex(0x3db37e),
                warning: hex(0xe2a03f),
                danger: hex(0xeb5757),
                info: hex(0x4c9ae8),
            },
            (Direction::Graphite, false) => Palette {
                canvas: hex(0xececef),
                panel: hex(0xfcfcfd),
                raised: hex(0xffffff),
                sunken: hex(0xf4f4f6),
                hover: hex(0xf1f1f4),
                active: hex(0xe8e8ec),
                border_subtle: hex(0xebebef),
                border: hex(0xdfdfe5),
                border_strong: hex(0xcbcbd3),
                text: hex(0x17171a),
                text_secondary: hex(0x55555f),
                text_tertiary: hex(0x8b8b95),
                text_disabled: hex(0xb9b9c1),
                accent: hex(0x5a4fe0),
                accent_hover: hex(0x4b40d4),
                on_accent: hex(0xffffff),
                accent_text: hex(0x4a3fd0),
                success: hex(0x15935f),
                warning: hex(0xb8720b),
                danger: hex(0xd93b3b),
                info: hex(0x2672d0),
            },
            (Direction::Forge, true) => Palette {
                canvas: hex(0x0d0c0a),
                panel: hex(0x141310),
                raised: hex(0x1b1a16),
                sunken: hex(0x0f0e0c),
                hover: hex(0x211f1b),
                active: hex(0x292721),
                border_subtle: hex(0x22201c),
                border: hex(0x2e2b26),
                border_strong: hex(0x3e3a33),
                text: hex(0xf2eee6),
                text_secondary: hex(0xaea89a),
                text_tertiary: hex(0x7a7568),
                text_disabled: hex(0x4f4b43),
                accent: hex(0xe3a53c),
                accent_hover: hex(0xedb456),
                on_accent: hex(0x1a1308),
                accent_text: hex(0xf0bd5e),
                success: hex(0x5fb57f),
                warning: hex(0xee8a3c),
                danger: hex(0xe5574b),
                info: hex(0x5b9bd5),
            },
            (Direction::Forge, false) => Palette {
                canvas: hex(0xeeebe4),
                panel: hex(0xfcfbf8),
                raised: hex(0xffffff),
                sunken: hex(0xf5f2ec),
                hover: hex(0xf3f0e9),
                active: hex(0xeae6dd),
                border_subtle: hex(0xece8e0),
                border: hex(0xe0dbd0),
                border_strong: hex(0xccc5b7),
                text: hex(0x1d1a15),
                text_secondary: hex(0x5c574d),
                text_tertiary: hex(0x8e887b),
                text_disabled: hex(0xbdb7aa),
                accent: hex(0xa66a12),
                accent_hover: hex(0x925c0e),
                on_accent: hex(0xffffff),
                accent_text: hex(0x8f5a0c),
                success: hex(0x2e8b57),
                warning: hex(0xc2581a),
                danger: hex(0xc93a32),
                info: hex(0x2f6fb3),
            },
        }
    }
}

/// A semantic tone for pills, callouts, icons and status dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
    Info,
}

/// Font weight. Inter is variable, so each weight is one family over the same file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
}

/// One step of the type scale.
#[derive(Clone, Copy, Debug)]
pub struct Font {
    pub size: f32,
    pub weight: Weight,
    pub mono: bool,
    pub line_height: Option<f32>,
    /// Extra letter spacing in points (captions only).
    pub tracking: f32,
}

impl Font {
    const fn sans(size: f32, weight: Weight, line_height: f32) -> Self {
        Font {
            size,
            weight,
            mono: false,
            line_height: Some(line_height),
            tracking: 0.0,
        }
    }
    pub fn id(self) -> FontId {
        FontId::new(self.size, family(self.weight, self.mono))
    }
    pub const fn weight(self, weight: Weight) -> Self {
        Font { weight, ..self }
    }
}

/// The type scale. Sizes are points; the app renders at 2× on Retina.
pub mod ty {
    use super::{Font, Weight};
    /// Window titles and empty-state headlines.
    pub const DISPLAY: Font = Font::sans(20.0, Weight::Semibold, 26.0);
    /// Pane titles, card titles.
    pub const TITLE: Font = Font::sans(15.0, Weight::Semibold, 20.0);
    /// Reading text: chat, descriptions, the file viewer.
    pub const BODY: Font = Font::sans(14.0, Weight::Regular, 21.0);
    /// Default UI text: list rows, form values.
    pub const UI: Font = Font::sans(13.0, Weight::Regular, 18.0);
    /// Buttons, tabs, row titles, form labels.
    pub const LABEL: Font = Font::sans(13.0, Weight::Medium, 18.0);
    /// Meta: timestamps, helper text, counts.
    pub const SMALL: Font = Font::sans(12.0, Weight::Regular, 16.0);
    /// Uppercase section headers.
    pub const CAPTION: Font = Font {
        size: 11.0,
        weight: Weight::Semibold,
        mono: false,
        line_height: Some(14.0),
        tracking: 0.6,
    };
    pub const MONO: Font = Font {
        size: 12.5,
        weight: Weight::Regular,
        mono: true,
        line_height: Some(19.0),
        tracking: 0.0,
    };
    pub const MONO_SMALL: Font = Font {
        size: 11.5,
        weight: Weight::Regular,
        mono: true,
        line_height: Some(16.0),
        tracking: 0.0,
    };
}

/// 4-point spacing scale.
pub mod space {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 12.0;
    pub const XL: f32 = 16.0;
    pub const XXL: f32 = 20.0;
    pub const XXXL: f32 = 24.0;
    pub const HUGE: f32 = 32.0;
}

/// Corner radii.
pub mod radius {
    /// Kbd chips, inline code, tiny badges.
    pub const XS: u8 = 4;
    /// Small buttons, list-row hover, chips.
    pub const SM: u8 = 6;
    /// Buttons, inputs, menu items.
    pub const MD: u8 = 8;
    /// Cards, prompt cards, popovers.
    pub const LG: u8 = 12;
    /// Windows and modals.
    pub const XL: u8 = 14;
    pub const PILL: u8 = 255;
}

/// Control heights.
pub mod height {
    pub const SM: f32 = 24.0;
    pub const MD: f32 = 28.0;
    pub const LG: f32 = 32.0;
    pub const ROW: f32 = 32.0;
    pub const TOP_BAR: f32 = 48.0;
    pub const TAB_BAR: f32 = 36.0;
}

/// Everything a component needs for one direction and theme.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub direction: Direction,
    pub dark: bool,
    pub p: Palette,
}

impl Tokens {
    pub fn new(direction: Direction, dark: bool) -> Self {
        Tokens {
            direction,
            dark,
            p: Palette::of(direction, dark),
        }
    }

    pub fn tone(&self, tone: Tone) -> Color32 {
        match tone {
            Tone::Neutral => self.p.text_tertiary,
            Tone::Accent => self.p.accent,
            Tone::Success => self.p.success,
            Tone::Warning => self.p.warning,
            Tone::Danger => self.p.danger,
            Tone::Info => self.p.info,
        }
    }

    /// A tone's tinted background over the panel (pills, callouts, selected rows).
    pub fn tone_bg(&self, tone: Tone) -> Color32 {
        if tone == Tone::Neutral {
            return self.p.hover;
        }
        mix(
            self.p.panel,
            self.tone(tone),
            if self.dark { 0.14 } else { 0.10 },
        )
    }

    /// A tone's text on its tinted background.
    pub fn tone_text(&self, tone: Tone) -> Color32 {
        match tone {
            Tone::Neutral => self.p.text_secondary,
            Tone::Accent => self.p.accent_text,
            _ if self.dark => mix(self.tone(tone), Color32::WHITE, 0.18),
            _ => mix(self.tone(tone), Color32::BLACK, 0.12),
        }
    }

    /// Text on a solid tone fill: near-black on light tones, white on dark ones.
    pub fn on_tone(&self, tone: Tone) -> Color32 {
        let c = self.tone(tone);
        let luma = 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
        if luma > 150.0 {
            mix(c, Color32::BLACK, 0.85)
        } else {
            Color32::WHITE
        }
    }

    pub fn hairline(&self) -> Stroke {
        Stroke::new(1.0, self.p.border_subtle)
    }

    pub fn border(&self) -> Stroke {
        Stroke::new(1.0, self.p.border)
    }

    /// Cards: none in dark (surface steps carry it), a whisper in light.
    pub fn card_shadow(&self) -> Shadow {
        if self.dark {
            Shadow::NONE
        } else {
            Shadow {
                offset: [0, 1],
                blur: 3,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(16, 24, 40, 14),
            }
        }
    }

    /// Popovers, menus and windows.
    pub fn popover_shadow(&self) -> Shadow {
        Shadow {
            offset: [0, 10],
            blur: 30,
            spread: 0,
            color: if self.dark {
                Color32::from_black_alpha(140)
            } else {
                Color32::from_rgba_unmultiplied(16, 24, 40, 34)
            },
        }
    }

    pub fn focus_ring(&self) -> Stroke {
        Stroke::new(1.5, self.p.accent)
    }
}

/// `a` blended towards `b` by `t`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

pub fn family(weight: Weight, mono: bool) -> FontFamily {
    FontFamily::Name(
        match (mono, weight) {
            (false, Weight::Regular) => "inter-400",
            (false, Weight::Medium) => "inter-500",
            (false, Weight::Semibold) => "inter-600",
            (true, Weight::Regular) => "mono-400",
            (true, _) => "mono-500",
        }
        .into(),
    )
}

pub fn icon_family(bold: bool) -> FontFamily {
    FontFamily::Name(if bold { "ph-bold" } else { "ph" }.into())
}

const FONT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts");

/// Inter (variable, one file, three weights), JetBrains Mono, Phosphor icons, and the macOS
/// symbol faces for arrows and dingbats the text faces lack.
pub fn fonts() -> egui::FontDefinitions {
    let read = |name: &str| std::fs::read(format!("{FONT_DIR}/{name}")).expect(name);
    let inter = read("InterVariable.ttf");
    let mut defs = egui::FontDefinitions::default();
    let add = |defs: &mut egui::FontDefinitions,
               key: &str,
               bytes: Vec<u8>,
               coords: &[(&[u8; 4], f32)]| {
        let tweak = epaint::text::FontTweak {
            coords: epaint::text::VariationCoords::new(coords.iter().map(|(t, v)| (**t, *v))),
            ..Default::default()
        };
        defs.font_data.insert(
            key.into(),
            Arc::new(egui::FontData::from_owned(bytes).tweak(tweak)),
        );
    };
    for (key, w) in [
        ("inter-400", 400.0),
        ("inter-500", 500.0),
        ("inter-600", 600.0),
    ] {
        add(
            &mut defs,
            key,
            inter.clone(),
            &[(b"wght", w), (b"opsz", 14.0)],
        );
    }
    add(
        &mut defs,
        "mono-400",
        read("JetBrainsMono-Regular.ttf"),
        &[],
    );
    add(&mut defs, "mono-500", read("JetBrainsMono-Medium.ttf"), &[]);
    add(&mut defs, "ph", read("Phosphor-Regular.ttf"), &[]);
    add(&mut defs, "ph-bold", read("Phosphor-Bold.ttf"), &[]);
    let mut fallbacks = Vec::new();
    for path in [
        "/System/Library/Fonts/Apple Symbols.ttf",
        "/System/Library/Fonts/Menlo.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            add(&mut defs, path, bytes, &[]);
            fallbacks.push(path.to_owned());
        }
    }
    let chain = |first: &str| {
        let mut c = vec![first.to_owned()];
        c.extend(fallbacks.iter().cloned());
        c.push("ph".into());
        c
    };
    for key in [
        "inter-400",
        "inter-500",
        "inter-600",
        "mono-400",
        "mono-500",
    ] {
        defs.families
            .insert(FontFamily::Name(key.into()), chain(key));
    }
    defs.families
        .insert(FontFamily::Proportional, chain("inter-400"));
    defs.families
        .insert(FontFamily::Monospace, chain("mono-400"));
    defs.families
        .insert(FontFamily::Name("ph".into()), vec!["ph".into()]);
    defs.families
        .insert(FontFamily::Name("ph-bold".into()), vec!["ph-bold".into()]);
    defs
}

/// The egui style for these tokens, so stock widgets left in panes match the components.
pub fn style(t: &Tokens) -> egui::Style {
    let p = t.p;
    let mut style = egui::Style::default();
    let mut v = if t.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.panel;
    v.window_fill = p.raised;
    v.extreme_bg_color = p.sunken;
    v.faint_bg_color = p.hover;
    v.code_bg_color = p.sunken;
    v.window_stroke = t.border();
    v.window_shadow = t.popover_shadow();
    v.popup_shadow = t.popover_shadow();
    v.window_corner_radius = CornerRadius::same(radius::XL);
    v.menu_corner_radius = CornerRadius::same(radius::LG);
    v.hyperlink_color = p.accent_text;
    v.selection.bg_fill = mix(p.panel, p.accent, if t.dark { 0.35 } else { 0.22 });
    v.selection.stroke = Stroke::new(1.0, p.accent_text);
    v.override_text_color = None;
    v.weak_text_color = Some(p.text_tertiary);
    for (w, fill, stroke, fg) in [
        (
            &mut v.widgets.noninteractive,
            p.panel,
            p.border_subtle,
            p.text_secondary,
        ),
        (&mut v.widgets.inactive, p.raised, p.border, p.text),
        (&mut v.widgets.hovered, p.hover, p.border_strong, p.text),
        (&mut v.widgets.active, p.active, p.border_strong, p.text),
        (&mut v.widgets.open, p.active, p.border_strong, p.text),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
        w.fg_stroke = Stroke::new(1.0, fg);
        w.corner_radius = CornerRadius::same(radius::MD);
        w.expansion = 0.0;
    }
    v.text_options.color_transfer_function = if t.dark {
        epaint::FontColorTransferFunction::DARK_MODE_DEFAULT
    } else {
        // Slightly heavier than raw coverage, closer to macOS text on white.
        epaint::FontColorTransferFunction::Gamma(0.85)
    };
    style.visuals = v;
    style.spacing.item_spacing = vec2(space::MD, space::SM);
    style.spacing.button_padding = vec2(space::LG, space::XS);
    style.spacing.interact_size.y = height::MD;
    style.spacing.window_margin = egui::Margin::same(space::XL as i8);
    style.spacing.menu_margin = egui::Margin::same(space::SM as i8);
    style.spacing.indent = space::XL;
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.animation_time = 0.12;
    style.text_styles = [
        (TextStyle::Heading, ty::TITLE.id()),
        (TextStyle::Body, ty::UI.id()),
        (TextStyle::Button, ty::LABEL.id()),
        (TextStyle::Small, ty::SMALL.id()),
        (TextStyle::Monospace, ty::MONO.id()),
    ]
    .into();
    style
}

pub fn install(ctx: &egui::Context, t: &Tokens) {
    ctx.set_fonts(fonts());
    let theme = if t.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme);
    ctx.set_style_of(theme, style(t));
}
