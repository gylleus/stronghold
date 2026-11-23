# Icons in text fall through to Phosphor (Inter's private-use codepoints unmapped)

Bead `myr-u70g.23`, Captain Glimpse. The bundled Inter maps 745 codepoints in U+E000–U+F8FF to
its own stylistic alternates. 17 of them are icon codepoints in `src/ui/icons.rs`:

ENVELOPE, ENVELOPE_SIMPLE, EXCLAMATION_MARK, HOURGLASS_HIGH, ARROW_LEFT, ARROW_RIGHT,
ARROW_UP, INFO, GEAR, CARET_DOWN, CARET_RIGHT, DOTS, FOLDER, FUNNEL, KEYBOARD, KEY and
FILE_TEXT.

Any icon char laid out in a text family drew Inter's letter, not the icon. Examples are a
`kit::segmented` label, a `RichText` or a `ui.label`. FILE_TEXT came out as "ḟ" and DOTS as "Ṃ".

## Before and after

Each row shows one icon three ways: the char in the text font (`ty::LABEL`, Inter's chain),
then in the icon font (Phosphor Regular), then its name. After the fix, the first two columns
match for every icon.

| | Dark | Light |
|---|---|---|
| Before | [before/icon-text-dark.png](before/icon-text-dark.png) | [before/icon-text-light.png](before/icon-text-light.png) |
| After | [icon-text-dark.png](icon-text-dark.png) | [icon-text-light.png](icon-text-light.png) |
| Top bar, 640 pt: the icon-only Files segment is FILE_TEXT again | [dark](top-bar-away-640-dark.png) | [light](top-bar-away-640-light.png) |

Regenerate the captures with `cargo run --example ui_audit -- OUT --only icon-text`. The view
reads the icon list from `icons.rs`, so new icons show up there automatically. For the
"before" captures I temporarily put back `main`'s `InterVariable.ttf`.

## What changed

- **`assets/fonts/InterVariable.ttf`:**
  - Removed the private-use cmap entries, 745 codepoints in each subtable.
  - Cleared the OS/2 Private Use Area range bit.
  - Left everything else alone: the glyphs (2937), the layout features (the alternates stay
    reachable through `ss*`/`cv*`), the variation tables (`fvar`, `gvar`, `avar`, `HVAR`,
    `MVAR`, `STAT`, so `wght` 400/500/600 and `opsz` still work) and the names.
  - A byte comparison of the tables shows only `cmap`, `OS/2` and `head` (checksum, date)
    differ from upstream.
  - The change was made with `assets/fonts/unmap_inter_pua.py` (fontTools 4.68.0, in a
    throwaway `uv` environment). The steps, versions and license reasoning are in
    `assets/LICENSES.md`.
- **License:** OFL 1.1 allows modified versions, and the file stays under OFL 1.1 with its
  license beside it. Inter's license declares no Reserved Font Name, so the file keeps the name
  Inter.
- **Other faces checked:** none of the other faces ahead of Phosphor in a text family maps an
  icon codepoint. That covers JetBrains Mono (7 Powerline private-use entries, none of ours),
  Apple Symbols (none) and Menlo (one, U+F8FF). Every icon char in text now resolves to
  Phosphor Regular, the face the kit draws its icons in.
- **`src/ui/top_bar.rs`:** the icon-only Files segment is FILE_TEXT again. The SCROLL
  workaround from slice 9b is gone.
- **`kit::segmented` with icon items** (optional in the brief) was not done. Segment labels now
  fall through to Phosphor Regular, the same face `kit::icon_text` uses, so it would draw
  nothing differently.

## Test

`ui::theme::tests::icons_in_text_come_from_phosphor` reads the cmaps with `skrifa`, a new
dev-dependency that is already in the tree through epaint. It checks two things:

- the bundled Inter maps no codepoint in U+E000–U+F8FF;
- for every text family, no face ahead of Phosphor maps any codepoint parsed from `icons.rs`,
  and the family draws each of them.

It reads cmaps rather than calling egui's `has_glyph`, because `has_glyph` can't see a face
that is also the family's replacement-glyph face. A one-face test family would therefore pass
even with the old font.

Mutation checks:

- with `main`'s Inter, the test fails with "Inter maps private-use codepoints, left: 745";
- with that first check disabled, it fails with "inter-400 maps U+E214".
