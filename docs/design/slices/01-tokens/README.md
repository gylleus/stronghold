# Slice 1: tokens, fonts, theme, palette setting

Bead `myr-u70g.2`, run `run_45aaf5c48e1e`. Brokk Hearthtone, Karl's AI agent.

`src/ui/tokens.rs` holds the approved palette (Forge, the default, and Graphite, each dark and
light), the type scale, spacing, radii, heights, shadows and focus ring, and builds the egui
style from them. `src/ui/theme.rs` bundles Inter (one variable file, weights 400/500/600),
JetBrains Mono and Phosphor Regular, and installs both theme styles for the chosen palette.
Settings → General → **Interface colours** switches Forge | Graphite: saved as
`interface_palette` in `settings.json`, applied at startup and at once when changed.

Every image below is the real pane code on synthetic data, before (`docs/design/audit/`, today's
look) and after this slice. Only stock egui widgets, `widgets.rs` and the type change here; the
views themselves are restyled by the later slices.

| View | Dark | Light |
|---|---|---|
| Hold | [before](../../audit/hold-dark.png) · [after](hold-dark.png) | [before](../../audit/hold-light.png) · [after](hold-light.png) |
| King chat | [before](../../audit/king-chat-dark.png) · [after](king-chat-dark.png) | [before](../../audit/king-chat-light.png) · [after](king-chat-light.png) |
| Reports & attention (dock) | [before](../../audit/attention-dark.png) · [after](attention-dark.png) | [before](../../audit/attention-light.png) · [after](attention-light.png) |
| Reports window | [before](../../audit/attention-window-dark.png) · [after](attention-window-dark.png) | [before](../../audit/attention-window-light.png) · [after](attention-window-light.png) |
| Dwarf pane, output | [before](../../audit/terminal-output-dark.png) · [after](terminal-output-dark.png) | [before](../../audit/terminal-output-light.png) · [after](terminal-output-light.png) |
| Dwarf pane, prompt card | [before](../../audit/terminal-prompt-dark.png) · [after](terminal-prompt-dark.png) | [before](../../audit/terminal-prompt-light.png) · [after](terminal-prompt-light.png) |
| Notifications | [before](../../audit/notifications-dark.png) · [after](notifications-dark.png) | [before](../../audit/notifications-light.png) · [after](notifications-light.png) |
| Search palette | [before](../../audit/search-dark.png) · [after](search-dark.png) | [before](../../audit/search-light.png) · [after](search-light.png) |
| Search results | [before](../../audit/search-results-dark.png) · [after](search-results-dark.png) | [before](../../audit/search-results-light.png) · [after](search-results-light.png) |
| Settings · General | [before](../../audit/settings-general-dark.png) · [after](settings-general-dark.png) | [before](../../audit/settings-general-light.png) · [after](settings-general-light.png) |
| Settings · Whip | [before](../../audit/settings-whip-dark.png) · [after](settings-whip-dark.png) | [before](../../audit/settings-whip-light.png) · [after](settings-whip-light.png) |
| Settings · Notifications | [before](../../audit/settings-notifications-dark.png) · [after](settings-notifications-dark.png) | [before](../../audit/settings-notifications-light.png) · [after](settings-notifications-light.png) |
| Graveyard | [before](../../audit/graveyard-dark.png) · [after](graveyard-dark.png) | [before](../../audit/graveyard-light.png) · [after](graveyard-light.png) |
| File viewer | [before](../../audit/file-viewer-dark.png) · [after](file-viewer-dark.png) | [before](../../audit/file-viewer-light.png) · [after](file-viewer-light.png) |
| Sidebar | [before](../../audit/sidebar-dark.png) · [after](sidebar-dark.png) | [before](../../audit/sidebar-light.png) · [after](sidebar-light.png) |

Graphite (the other palette), after:

| View | Dark | Light |
|---|---|---|
| Settings · General | [graphite](settings-general-graphite-dark.png) | [graphite](settings-general-graphite-light.png) |
| King chat | [graphite](king-chat-graphite-dark.png) | [graphite](king-chat-graphite-light.png) |

The Graphite General capture shows **Forge** selected: the harness's Settings pane loads default
settings, and only the style is switched (`UI_AUDIT_PALETTE=graphite`).

## What changed everywhere

- **Type:** Inter 13 pt for UI text (Body), 13/500 for buttons, 15/600 for headings, 12 for small
  text; JetBrains Mono 12.5 for code. Emoji still fall back to egui's fonts; arrows and
  dingbats to Apple Symbols and Menlo (Menlo first for monospace).
- **Colour:** warm stone surfaces (canvas, panel, raised, sunken), hairline borders, the King's
  gold as accent. Links use `accent_text`. Light mode renders text slightly heavier (gamma 0.85).
- **Controls:** 28 pt tall, 8 pt radius, outlined secondary look. Windows: 14 pt radius, soft
  shadow. Selected rows and selectable labels: accent tint with `accent_text`. Floating
  scrollbars.
- **`widgets.rs`** (same functions and signatures): `primary_button` is solid accent with
  `on_accent` text, `focus_ring` is a 1.5 pt accent ring with a soft glow, `state_pill` is a
  tinted pill (12/500), `section_label` is the 11/600 tracked uppercase caption.
- **Accent reads:** the chat's auto-mode hint, system lines and AUTO badge, the hold's selection
  ring, the dictation level bars and shell-suggestion chips read `tokens::of(ui).p.accent` or
  `accent_text`, and the chat's "Jump to latest" button is a `primary_button`. They used
  `selection.bg_fill`, which was the accent and is now a tint. Uses that mean *selection*
  (selected issue, highlighted search result, box-select, user bubble) keep the tint.

## Token values changed from the prototype

- **Stock checkbox boxes, radios and slider rails** fill with `border_strong` (`text_disabled`
  when hovered or pressed). The prototype gave egui's strong widget fill the `raised` colour,
  which equals the window fill, so slider rails vanished and unchecked boxes were nearly
  invisible on windows (Settings · Notifications). Buttons keep the prototype's fills.
- No palette colour changed. All four palettes pass the contrast test: text and secondary text
  ≥ 4.5:1 on panel and raised, tertiary ≥ 3:1 on panel, `on_accent` on `accent` ≥ 3:1.

## Still looks off (for the view slices)

- **No hierarchy yet:** every stock button is the same outlined secondary button; primary,
  ghost and danger arrive with the kit (slice 2) and the views that adopt it.
- **Contrast on the edge:** primary-button labels (13/500) are 3.77:1 in Graphite dark and
  4.48:1 in Forge light, under the 4.5:1 normal-text bar (they pass 3:1 for UI components).
  `accent_text` on the selection tint is 4.24:1 in Forge light (≈5.1 elsewhere).
- **Settings:** the section list keeps its own 15 pt titles and now grows to the longest one
  instead of breaking "Notifications" mid-word; the palette choice is stock selectable labels,
  not the kit's segmented control. Stock checkboxes are still round (8 pt radius on a small box).
- **King chat and dwarf pane:** the user bubble is now a quiet accent tint (light mode is
  subtle); tool rows and the prompt card are unchanged apart from type and colour.
- **Search palette:** taller rows show fewer results before scrolling.
- **Hold:** the "Resting area" caret is Inter's small `▾`, smaller and higher than before.
- **Window chrome** (title bar, collapse triangle) and the dock's tab strip are still egui's
  (slice 3).
- **Envoy-owned files** (Orrin Beaconhall's track): `src/ui/notifications.rs:562` still reads
  `selection.bg_fill` as its accent, so the expanded notification card now has a faint tinted
  fill and border. `src/ui/envoy.rs` chips are fill-plus-text pairs and read as tinted chips.

## Regenerate

```bash
cargo run --example ui_audit -- docs/design/slices/01-tokens
UI_AUDIT_PALETTE=graphite cargo run --example ui_audit -- /tmp/graphite --only settings
UI_AUDIT_PALETTE=graphite cargo run --example ui_audit -- /tmp/graphite --only king-chat
# copy settings-general-* and king-chat-* in as *-graphite-<theme>.png, then:
python3 -I docs/design/quantize.py docs/design/slices/01-tokens   # needs Pillow, see its docstring
```
