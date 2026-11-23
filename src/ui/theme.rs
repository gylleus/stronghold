//! The app's look: bundled fonts and both theme styles, built from [`super::tokens`].
//!
//! Panes read colours through `ui.visuals()` or `tokens::of(ui)`; the palette direction is
//! chosen in Settings → General and applied with [`set_direction`].

use std::sync::{Arc, OnceLock};

use eframe::egui::{self, FontFamily, epaint};

use super::tokens::{self, Direction, Tokens, Weight};

const INTER: &[u8] = include_bytes!("../../assets/fonts/InterVariable.ttf");

/// Every text face: weight, mono, font file. Inter is variable, so one file serves three.
const FACES: [(Weight, bool, &[u8]); 5] = [
    (Weight::Regular, false, INTER),
    (Weight::Medium, false, INTER),
    (Weight::Semibold, false, INTER),
    (
        Weight::Regular,
        true,
        include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
    ),
    (
        Weight::Medium,
        true,
        include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf"),
    ),
];

/// macOS faces with arrows (`→`, `↓`) and dingbats (`✓`, `✗`) the bundled faces lack, read at
/// runtime and skipped where missing (CI, Linux). Monospace takes them reversed: Menlo keeps
/// columns aligned.
const SYMBOL_FONT_FILES: [&str; 2] = [
    "/System/Library/Fonts/Apple Symbols.ttf",
    "/System/Library/Fonts/Menlo.ttc",
];

/// Installs the fonts and both theme styles in the default (Forge) palette.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    apply(ctx, Direction::default());
}

/// Switches both theme styles to `direction`; nothing when it is already installed. Needs
/// [`install`]'s fonts: the styles name them. Named brightness palettes install the same
/// resolved style in both slots, so stock widgets and `ui.visuals().dark_mode` agree with
/// the tokens without overwriting egui's saved system-appearance preference.
pub fn set_direction(ctx: &egui::Context, direction: Direction) {
    if tokens::direction(ctx) != direction {
        apply(ctx, direction);
    }
}

fn apply(ctx: &egui::Context, direction: Direction) {
    tokens::remember(ctx, direction);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let style = tokens::style(&Tokens::new(direction, theme == egui::Theme::Dark));
        ctx.set_style_of(theme, style);
    }
    ctx.request_repaint();
}

/// The text families, each followed by the symbol faces, the regular icons (both before
/// egui's emoji-icon-font, which shares their private-use codepoints) and egui's own fonts;
/// plus the icon families.
pub fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let symbols = symbol_fonts();
    for (path, bytes) in symbols {
        fonts
            .font_data
            .insert((*path).into(), egui::FontData::from_static(bytes).into());
    }
    let egui_sans = fonts.families[&FontFamily::Proportional].clone();
    let egui_mono = fonts.families[&FontFamily::Monospace].clone();
    for (weight, mono, bytes) in FACES {
        let name = tokens::face_name(weight, mono);
        let mut data = egui::FontData::from_static(bytes);
        if !mono {
            let wght = match weight {
                Weight::Regular => 400.0,
                Weight::Medium => 500.0,
                Weight::Semibold => 600.0,
            };
            data = data.tweak(epaint::text::FontTweak {
                coords: epaint::text::VariationCoords::new([(*b"wght", wght), (*b"opsz", 14.0)]),
                ..Default::default()
            });
        }
        fonts.font_data.insert(name.into(), Arc::new(data));
        let paths = symbols.iter().map(|(path, _)| (*path).to_owned());
        let (symbols, egui_chain): (Vec<_>, _) = if mono {
            (paths.rev().collect(), &egui_mono)
        } else {
            (paths.collect(), &egui_sans)
        };
        let chain = std::iter::once(name.to_owned())
            .chain(symbols)
            .chain([super::icons::REGULAR_FONT.to_owned()])
            .chain(egui_chain.iter().cloned())
            .collect();
        fonts.families.insert(tokens::family(weight, mono), chain);
    }
    super::icons::add_font(&mut fonts);
    fonts
}

/// The symbol faces this machine has, read once per process; static so egui doesn't copy them.
fn symbol_fonts() -> &'static [(&'static str, &'static [u8])] {
    static FONTS: OnceLock<Vec<(&str, &[u8])>> = OnceLock::new();
    FONTS.get_or_init(|| {
        SYMBOL_FONT_FILES
            .into_iter()
            .filter_map(|path| {
                let bytes = std::fs::read(path).ok()?;
                Some((path, &*Box::leak(bytes.into_boxed_slice())))
            })
            .collect()
    })
}

/// The font family for bold text (Inter 600); proportional on a context without [`fonts`]
/// (e.g. headless tests).
pub fn bold_family(ctx: &egui::Context) -> FontFamily {
    tokens::family_or_proportional(ctx, tokens::family(Weight::Semibold, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tokens::Palette;

    fn installed() -> egui::Context {
        let ctx = egui::Context::default();
        install(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        ctx
    }

    fn accent(ctx: &egui::Context, theme: egui::Theme) -> egui::Color32 {
        ctx.style_of(theme).visuals.selection.stroke.color
    }

    /// Both theme styles come from the Forge tokens, at 13 pt Inter for UI text.
    #[test]
    fn install_styles_both_themes_in_forge() {
        let ctx = installed();
        assert_eq!(tokens::direction(&ctx), Direction::Forge);
        for (theme, dark) in [(egui::Theme::Dark, true), (egui::Theme::Light, false)] {
            let p = Palette::of(Direction::Forge, dark);
            let style = ctx.style_of(theme);
            assert_eq!(style.visuals.panel_fill, p.panel);
            assert_eq!(accent(&ctx, theme), p.accent_text);
            // Checkbox boxes and slider rails would vanish on windows and panes.
            let strong = style.visuals.widgets.inactive.bg_fill;
            assert_ne!(strong, style.visuals.window_fill);
            assert_ne!(strong, style.visuals.panel_fill);
            assert_eq!(
                style.text_styles[&egui::TextStyle::Body],
                egui::FontId::new(13.0, tokens::family(Weight::Regular, false))
            );
        }
    }

    #[test]
    fn set_direction_switches_both_styles() {
        let ctx = installed();
        set_direction(&ctx, Direction::Graphite);
        assert_eq!(tokens::direction(&ctx), Direction::Graphite);
        for (theme, dark) in [(egui::Theme::Dark, true), (egui::Theme::Light, false)] {
            let graphite = Palette::of(Direction::Graphite, dark);
            assert_eq!(accent(&ctx, theme), graphite.accent_text);
            assert_eq!(ctx.style_of(theme).visuals.panel_fill, graphite.panel);
        }
        // Installing again resets the palette (an example swaps egui's stock style in and out).
        install(&ctx);
        let forge = Palette::of(Direction::Forge, true);
        assert_eq!(accent(&ctx, egui::Theme::Dark), forge.accent_text);
    }

    /// Every family the styles and icons name exists, and Inter's weights really differ
    /// (the `wght` coordinates apply to the one variable file).
    #[test]
    fn fonts_define_every_family_and_weight() {
        let ctx = installed();
        let width = |weight| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    "Stronghold design".into(),
                    egui::FontId::new(13.0, tokens::family(weight, false)),
                    egui::Color32::WHITE,
                )
                .size()
                .x
            })
        };
        let families = ctx.fonts(|f| f.definitions().families.clone());
        for weight in [Weight::Regular, Weight::Medium, Weight::Semibold] {
            for mono in [false, true] {
                assert!(families.contains_key(&tokens::family(weight, mono)));
            }
        }
        for (base, face) in [
            (FontFamily::Proportional, "inter-400"),
            (FontFamily::Monospace, "mono-400"),
        ] {
            assert_eq!(
                families[&base][0], face,
                "{base:?} leads with the bundled face"
            );
        }
        assert_eq!(bold_family(&ctx), tokens::family(Weight::Semibold, false));
        assert!(width(Weight::Regular) < width(Weight::Medium));
        assert!(width(Weight::Medium) < width(Weight::Semibold));
        // A context that ran without `install` (fonts exist only after a first frame).
        let bare = egui::Context::default();
        bare.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        assert_eq!(bold_family(&bare), FontFamily::Proportional);
        assert_eq!(tokens::ty::LABEL.resolve(&ctx), tokens::ty::LABEL.id());
        assert_eq!(
            tokens::ty::LABEL.resolve(&bare),
            egui::FontId::proportional(13.0)
        );
        assert_eq!(
            tokens::ty::MONO.resolve(&bare),
            egui::FontId::monospace(12.5)
        );
    }

    /// Every codepoint `icons.rs` names, read from its source so new icons are covered.
    fn icon_codepoints() -> Vec<char> {
        let icons: Vec<char> = include_str!("icons.rs")
            .split("char = '\\u{")
            .skip(1)
            .filter_map(|rest| u32::from_str_radix(rest.split('}').next()?, 16).ok())
            .filter_map(char::from_u32)
            .collect();
        assert!(icons.len() > 50, "parsed {} icons", icons.len());
        icons
    }

    /// The codepoints a face maps.
    fn mapped(data: &egui::FontData) -> std::collections::HashSet<u32> {
        use skrifa::MetadataProvider;
        let face = skrifa::FontRef::from_index(&data.font, data.index).expect("a font");
        face.charmap().mappings().map(|(c, _)| c).collect()
    }

    /// An icon char in text falls through to Phosphor: the bundled Inter maps no private-use
    /// codepoint (see `assets/LICENSES.md`), and no face ahead of Phosphor in a text family
    /// maps an icon's. Read from the cmaps: egui's `has_glyph` can't see a face that is also
    /// its replacement-glyph face.
    #[test]
    fn icons_in_text_come_from_phosphor() {
        let defs = fonts();
        let inter = mapped(&defs.font_data[tokens::face_name(Weight::Regular, false)]);
        let pua = inter
            .iter()
            .filter(|c| (0xE000..=0xF8FF).contains(*c))
            .count();
        assert_eq!(pua, 0, "Inter maps private-use codepoints");
        let icons = icon_codepoints();
        let ctx = installed();
        for (weight, mono, _) in FACES {
            let family = tokens::family(weight, mono);
            let chain = &defs.families[&family];
            let phosphor = chain
                .iter()
                .position(|face| face == crate::ui::icons::REGULAR_FONT)
                .expect("Phosphor is in every text family");
            for face in &chain[..phosphor] {
                let covered = mapped(&defs.font_data[face]);
                for &c in &icons {
                    assert!(
                        !covered.contains(&(c as u32)),
                        "{face} maps U+{:04X}",
                        c as u32
                    );
                }
            }
            ctx.fonts_mut(|f| {
                for &c in &icons {
                    let id = egui::FontId::new(13.0, family.clone());
                    assert!(f.has_glyph(&id, c), "{family:?} lacks U+{:04X}", c as u32);
                }
            });
        }
    }

    /// The symbol faces stay behind the text faces, whether or not they exist on this machine.
    #[test]
    fn symbols_draw_where_the_system_has_them() {
        let ctx = installed();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label("themed");
            // On macOS; elsewhere none of the files exist.
            if SYMBOL_FONT_FILES
                .iter()
                .any(|f| std::path::Path::new(f).exists())
            {
                for symbol in ["→", "↓", "✓", "✗"] {
                    assert!(crate::ui::chat::can_draw(ui, symbol), "{symbol}");
                }
            }
        });
        output.textures_delta.clear();
    }
}
