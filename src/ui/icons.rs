//! Icons from Phosphor's bold and regular weights (MIT, see `assets/LICENSES.md`), bundled as
//! fonts: one glyph per node kind and state, drawn as text so they stay crisp at every size.

use eframe::egui::text::LayoutJob;
use eframe::egui::{self, Color32, FontFamily, FontId, TextFormat, TextStyle, Ui};

use crate::model::{NodeKind, NodeState};

const FONT: &[u8] = include_bytes!("../../assets/fonts/Phosphor-Bold.ttf");
const FONT_NAME: &str = "phosphor-bold";
const FAMILY_NAME: &str = "icons";
const REGULAR: &[u8] = include_bytes!("../../assets/fonts/Phosphor-Regular.ttf");
/// The regular face's font name; the text families fall back to it.
pub const REGULAR_FONT: &str = "phosphor-regular";
const REGULAR_FAMILY_NAME: &str = "icons-regular";

pub const ENVELOPE: char = '\u{e214}';
pub const CROWN: char = '\u{e614}';
pub const TREE_STRUCTURE: char = '\u{e67c}';
pub const HEADSET: char = '\u{e584}';
pub const HARD_HAT: char = '\u{ed46}';
pub const TERMINAL_WINDOW: char = '\u{eae8}';
pub const ROBOT: char = '\u{e762}';
pub const PLAY: char = '\u{e3d0}';
pub const MOON: char = '\u{e330}';
pub const EXCLAMATION_MARK: char = '\u{ee44}';
pub const HOURGLASS_HIGH: char = '\u{e2b4}';
pub const CHECK: char = '\u{e182}';
pub const X: char = '\u{e4f6}';
pub const ARROW_LEFT: char = '\u{e058}';
pub const ARROW_RIGHT: char = '\u{e06c}';
pub const BELL: char = '\u{e0ce}';
pub const BELL_RINGING: char = '\u{e5e8}';
pub const BELL_SLASH: char = '\u{e0d4}';
pub const INFO: char = '\u{e2ce}';
pub const WARNING: char = '\u{e4e0}';
pub const SIREN: char = '\u{e9b8}';
pub const ARROW_SQUARE_OUT: char = '\u{e5de}';
pub const SPEAKER_HIGH: char = '\u{e44a}';

// The component kit's glyphs, drawn in the regular weight.
pub const GEAR: char = '\u{e272}';
pub const SEARCH: char = '\u{e30c}';
pub const BELL_SIMPLE: char = '\u{e0d0}';
pub const MEGAPHONE: char = '\u{e642}';
pub const LIGHTNING: char = '\u{e2de}';
pub const CHAT: char = '\u{e16c}';
pub const CARET_DOWN: char = '\u{e136}';
pub const CARET_RIGHT: char = '\u{e13a}';
pub const DOTS: char = '\u{e1fe}';
pub const PLUS: char = '\u{e3d4}';
pub const SIDEBAR: char = '\u{ec24}';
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
pub const QUESTION: char = '\u{e3e8}';
pub const FUNNEL: char = '\u{e266}';
pub const COMMAND: char = '\u{e1c4}';
pub const KEYBOARD: char = '\u{e2d8}';
pub const PALETTE: char = '\u{e6c8}';
pub const ENVELOPE_SIMPLE: char = '\u{e218}';
pub const TRAY: char = '\u{e4aa}';
pub const ARCHIVE: char = '\u{e00c}';
pub const GHOST: char = '\u{e62a}';
pub const CHECK_CIRCLE: char = '\u{e184}';
pub const X_CIRCLE: char = '\u{e4f8}';
pub const SPINNER: char = '\u{eb44}';
pub const HOURGLASS: char = '\u{e2b8}';
pub const STOP: char = '\u{e46c}';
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

fn icon_family() -> FontFamily {
    FontFamily::Name(FAMILY_NAME.into())
}

fn regular_icon_family() -> FontFamily {
    FontFamily::Name(REGULAR_FAMILY_NAME.into())
}

/// The font family icons are drawn in: Phosphor Bold, then the proportional fonts.
/// Proportional alone on a context without [`add_font`]'s fonts (e.g. headless tests), where
/// icons then show as missing glyphs instead of panicking.
pub fn family(ctx: &egui::Context) -> FontFamily {
    super::tokens::family_or_proportional(ctx, icon_family())
}

/// [`family`] for Phosphor Regular, the weight of the component kit's icons.
pub fn regular_family(ctx: &egui::Context) -> FontFamily {
    super::tokens::family_or_proportional(ctx, regular_icon_family())
}

/// Adds both icon fonts and their families to `fonts`. Call after the proportional family is
/// final.
pub fn add_font(fonts: &mut egui::FontDefinitions) {
    let proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (name, bytes, family) in [
        (FONT_NAME, FONT, icon_family()),
        (REGULAR_FONT, REGULAR, regular_icon_family()),
    ] {
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_static(bytes).into());
        let mut chain = vec![name.to_owned()];
        chain.extend(proportional.iter().cloned());
        fonts.families.insert(family, chain);
    }
}

pub fn kind_icon(kind: NodeKind) -> char {
    match kind {
        NodeKind::Envoy => ENVELOPE,
        NodeKind::King => CROWN,
        NodeKind::Coordinator => TREE_STRUCTURE,
        NodeKind::Attendant => HEADSET,
        NodeKind::Worker => HARD_HAT,
        NodeKind::Terminal | NodeKind::Lorekeeper | NodeKind::Inspector => TERMINAL_WINDOW,
        NodeKind::Subagent => ROBOT,
    }
}

pub fn state_icon(state: NodeState) -> char {
    match state {
        NodeState::Working => PLAY,
        NodeState::Idle => MOON,
        NodeState::NeedsInput => EXCLAMATION_MARK,
        NodeState::Stalled => HOURGLASS_HIGH,
        NodeState::Done => CHECK,
        NodeState::Failed => X,
    }
}

/// A small headstone with a cross, marking a dwarf risen from the graveyard. Painted, since the
/// icon font has none.
pub fn headstone(ui: &mut Ui) {
    let size = TextStyle::Body.resolve(ui.style()).size;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size * 0.7, size), egui::Sense::hover());
    let painter = ui.painter_at(rect.expand(1.0));
    let stone = ui.visuals().text_color();
    let r = rect.width() * 0.5;
    painter.circle_filled(egui::pos2(rect.center().x, rect.top() + r), r, stone);
    painter.rect_filled(
        egui::Rect::from_min_max(egui::pos2(rect.left(), rect.top() + r), rect.max),
        0.0,
        stone,
    );
    let ink = egui::Stroke::new((size * 0.1).max(1.0), ui.visuals().panel_fill);
    let mid = rect.center() - egui::vec2(0.0, size * 0.08);
    painter.line_segment(
        [mid - egui::vec2(0.0, r * 0.75), mid + egui::vec2(0.0, r)],
        ink,
    );
    painter.line_segment(
        [
            mid - egui::vec2(r * 0.55, r * 0.2),
            mid + egui::vec2(r * 0.55, -r * 0.2),
        ],
        ink,
    );
}

/// `icon`, a space and `text` as one label in `style`. `color` `None` takes the widget's text
/// color.
pub fn with_icon(
    ui: &Ui,
    icon: char,
    text: &str,
    style: TextStyle,
    color: Option<Color32>,
) -> LayoutJob {
    let size = style.resolve(ui.style()).size;
    let color = color.unwrap_or(Color32::PLACEHOLDER);
    let mut job = LayoutJob::default();
    job.append(
        &icon.to_string(),
        0.0,
        TextFormat::simple(FontId::new(size, family(ui.ctx())), color),
    );
    job.append(
        text,
        size * 0.35,
        TextFormat::simple(FontId::new(size, FontFamily::Proportional), color),
    );
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::clan_view::ALL_STATES;

    const KIT_GLYPHS: [char; 59] = [
        GEAR,
        SEARCH,
        BELL_SIMPLE,
        MEGAPHONE,
        LIGHTNING,
        CHAT,
        CARET_DOWN,
        CARET_RIGHT,
        DOTS,
        PLUS,
        SIDEBAR,
        FOLDER,
        BRANCH,
        PULL_REQUEST,
        CLOCK,
        ARROW_UP,
        SEND,
        MIC,
        COPY,
        REFRESH,
        SPARKLE,
        WARNING_CIRCLE,
        QUESTION,
        FUNNEL,
        COMMAND,
        KEYBOARD,
        PALETTE,
        ENVELOPE_SIMPLE,
        TRAY,
        ARCHIVE,
        GHOST,
        CHECK_CIRCLE,
        X_CIRCLE,
        SPINNER,
        HOURGLASS,
        STOP,
        GRID,
        HAMMER,
        COINS,
        SHIELD,
        KEY,
        USER,
        FILES,
        FILE_TEXT,
        PENCIL,
        TRASH,
        CLIPBOARD,
        PIN,
        SLIDERS,
        GAUGE,
        PULSE,
        FLAG,
        RETURN,
        LOCK,
        BRAIN,
        PLUG,
        USERS,
        SCROLL,
        WAVE,
    ];

    const ALL_KINDS: [NodeKind; 6] = [
        NodeKind::King,
        NodeKind::Coordinator,
        NodeKind::Attendant,
        NodeKind::Worker,
        NodeKind::Terminal,
        NodeKind::Subagent,
    ];

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        ctx
    }

    /// Every icon the app uses is in both bundled weights, so none falls back to a tofu box.
    #[test]
    fn icons_are_in_the_font() {
        let ctx = context();
        let icons = ALL_KINDS
            .map(kind_icon)
            .into_iter()
            .chain(ALL_STATES.map(state_icon))
            .chain([ARROW_LEFT, ARROW_RIGHT]);
        ctx.fonts_mut(|f| {
            for icon in icons {
                for family in [icon_family(), regular_icon_family()] {
                    assert!(
                        f.has_glyph(&FontId::new(14.0, family.clone()), icon),
                        "{family:?} U+{:04X}",
                        icon as u32
                    );
                }
            }
        });
        ctx.fonts_mut(|f| {
            for icon in KIT_GLYPHS {
                assert!(
                    f.has_glyph(&FontId::new(14.0, regular_icon_family()), icon),
                    "U+{:04X}",
                    icon as u32
                );
            }
        });
        assert_eq!(regular_family(&ctx), regular_icon_family());
        let bare = egui::Context::default();
        bare.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        assert_eq!(regular_family(&bare), FontFamily::Proportional);
    }

    #[test]
    fn kinds_and_states_have_distinct_icons() {
        let kinds: std::collections::HashSet<_> = ALL_KINDS.map(kind_icon).into();
        assert_eq!(kinds.len(), ALL_KINDS.len());
        let states: std::collections::HashSet<_> = ALL_STATES.map(state_icon).into();
        assert_eq!(states.len(), ALL_STATES.len());
    }

    /// Icons are one em wide, which node label extents rely on.
    #[test]
    fn icons_are_one_em_wide() {
        let ctx = context();
        let width = ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                HARD_HAT.to_string(),
                FontId::new(16.0, icon_family()),
                Color32::WHITE,
            )
            .size()
            .x
        });
        assert!((width - 16.0).abs() < 0.5, "{width}");
    }
}
