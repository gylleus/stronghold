# Slice 2: component kit

Bead `myr-u70g.3`, run `run_45aaf5c48e1e`. Brokk Hearthtone, Karl's AI agent.

`src/ui/kit.rs` is the component set every view slice builds from: `Button` (primary,
secondary, ghost, danger; small, medium, large; icon, trailing glyph, kbd hint), `icon_button`,
`badge_on`, `pill` and `tint_pill`, `needs_pill`, `count_badge`, `kbd`, `avatar`, `dot`,
`live_dot`, `card_frame`, `popover_frame`, `callout`, `code_block`, `hairline`, `section_header`,
`row`, `tabs`, `segmented`, `toggle`, `checkbox`, `radio`, `field`, `select`, `slider`, the text
helpers (`text`, `text_line`, `caption`, `rich`) and `align_right`.

Each component reads the active tokens with `tokens::of(ui)`; the two frames take the context
(`kit::card_frame(ctx)`), so windows can build them before they have a Ui. Fonts resolve with a
fallback, so components also draw in headless pane tests that skip `theme::install`.
`Button` implements `egui::Widget`: `ui.add(kit::button(Kind::Primary, "Send"))` and
`ui.add_enabled(false, ..)` work, and the disabled look is drawn once (egui's own fade is
undone for the button). Badge counts take `on_tone` text, so they stay legible on light tones.

| Palette | Dark | Light |
|---|---|---|
| Forge | [components-forge-dark.png](components-forge-dark.png) | [components-forge-light.png](components-forge-light.png) |
| Graphite | [components-graphite-dark.png](components-graphite-dark.png) | [components-graphite-light.png](components-graphite-light.png) |

## The mockups now run on the real modules

`examples/ui_mockups` uses `stronghold::ui::{theme, tokens, kit, icons}`; its prototype
`tokens.rs` and `kit.rs` are gone. Rendered at full depth before and after the port and
compared pixel by pixel: 20 of the 24 mockups are identical. The four component sheets differ
in two buttons only, both fixes to the prototype's `Button`, which laid its label out in the
resting colour:

- the **Ghost "Hover"** label now brightens to `text` on hover, like the icon beside it;
- the **disabled Primary** label is dimmed (`mix(panel, on_accent, 0.6)`), as the prototype
  meant; most visible in Graphite dark, where it was full white.

## Other changes

- **Icons:** the Phosphor codepoints the kit and the mockups use are in `src/ui/icons.rs`: 35
  new ones beside the 15 it already had. Two clashed with existing names and are `BELL_SIMPLE`
  (U+E0D0) and `ENVELOPE_SIMPLE` (U+E218).
- **`widgets.rs`** keeps its signatures: `focus_ring`, `state_pill` and `section_label` wrap
  `kit::focus_ring`, `kit::tint_pill` and `kit::caption`. `needs_pill`'s label says "1 needs
  you", matching the Envoy pill that will restyle onto it.
- **`Force` and `Row::hovered`** are for the mockups and the component sheet: they draw a state
  without the pointer. Panes use `add_enabled` and real hover, which draw the same look.

## Left for the view slices

- `widgets::primary_button` and `widgets::orca_button` stay stock `egui::Button`s styled from
  the tokens: callers chain `.corner_radius` and pass them to `add_enabled`. Moving those callers
  to `kit::button` is bead `myr-u70g.10`.
- Inputs (bead `myr-u70g.11`): `kit::field` and `kit::text_area` edit a `&mut String` (builder:
  `.width`, `.id`, `.mono`, `.password`; add with `ui.add` or `ui.add_enabled`), `kit::select`
  picks from `&[(T, &str)]` in a popover, `kit::slider` drags or steps a number with ←/→. They
  draw their own focus glow, so callers drop `widgets::focus_ring` for them. The mockups and the
  sheet keep the drawn-only `field_display`, `select_display` and `slider_display`.

## Regenerate

```bash
cargo run --example ui_mockups -- /tmp/mockups --only components
cp /tmp/mockups/components-*.png docs/design/slices/02-kit/
python3 -I docs/design/quantize.py docs/design/slices/02-kit   # needs Pillow, see its docstring
```
