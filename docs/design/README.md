# Stronghold design pass: proposal

Status: **shipped on 2026-11-20** (main `dd2db785`); before/after in [`final/`](final/README.md). Approved by Karl the same day. Bead `myr-u70g`, run
`run_45aaf5c48e1e`. Coordinator: Master Burnish. Audit: Rurik Glassmere (`audit/`).

The interface palette picker now also includes Mist, Dusk, Parchment and Porcelain.
See [the theme audit](themes/README.md) for brightness behaviour, verification and captures.

**Karl's decisions (2026-11-20):**
1. **Forge** is the default palette, and the palette stays **configurable**: Graphite ships
   too, switchable in Settings.
2. Bundle Inter, JetBrains Mono and Phosphor Regular: yes.
3. One-row top bar with the mapping below: yes.
4. Dwarf names instead of handles in chat and reports: yes.
5. UI text 13 pt and reading text 14 pt: yes.

Every image here is rendered by egui itself, headless, from the proposed tokens and components
(`examples/ui_mockups/`). Nothing is a Figma picture, so everything shown is something egui
can draw. The "Today" side of each board is the real pane code on the same synthetic data
(`examples/ui_audit.rs`).

## TL;DR

What makes the UI feel old today (see `audit/README.md` for the full list):

1. **No hierarchy.** Every action is the same grey stock button. The top bar is four rows of
   them, with status text in raw orange and red between them.
2. **Boxes in boxes.** Dock panes, cards and sections each draw their own border, so the
   eye reads frames, not content. Dividers separate everything from everything.
3. **One-off styling everywhere.** 363 hand-set radii, frames, strokes, colours, font sizes
   and spacings across 62 chrome files (`audit/styling-inventory.md`, pixel art excluded).
   Cards and controls size to their content, so nothing lines up: four report-card widths,
   Settings controls starting at four x positions.
4. **Stock egui tells.** Collapsing triangles, checkbox ticks, tab chips, the window title
   bar, tight 6 px rhythm, and handles (`term:w-tax`) where names should be.
5. **Type has no range, and contrast slips.** Helvetica Neue at 14.5 for nearly everything,
   no weights between regular and bold, and low-contrast text in dark user bubbles and the
   light theme's pills and disabled buttons. Severity is signalled four different ways.

The proposal: **design tokens + a bundled UI font + one shared component kit**, applied view
by view. It stays on egui and needs no framework change.

- **Two palette directions**, otherwise identical: **Graphite** (cool neutral greys,
  indigo accent) and **Forge** (warm stone neutrals, the King's gold as accent).
- **Inter** (variable, bundled) for UI text, **JetBrains Mono** for code, **Phosphor
  Regular** icons alongside the Bold ones we ship.
- **A one-row top bar** with the search/command field in the middle. Secondary actions move
  to the palette, menus and a status bar.

## Boards: today vs proposal

| View | Dark | Light |
|---|---|---|
| Main window | [boards/shell-dark.png](boards/shell-dark.png) | (today has no light capture) |
| King chat | [boards/king-chat-dark.png](boards/king-chat-dark.png) | [boards/king-chat-light.png](boards/king-chat-light.png) |
| Reports & attention | [boards/attention-dark.png](boards/attention-dark.png) | [boards/attention-light.png](boards/attention-light.png) |
| Dwarf pane + prompt card | [boards/terminal-dark.png](boards/terminal-dark.png) | [boards/terminal-light.png](boards/terminal-light.png) |
| Settings · Whip | [boards/settings-dark.png](boards/settings-dark.png) | [boards/settings-light.png](boards/settings-light.png) |

Full-size mockups (2×, Retina): `mockups/<view>-<graphite|forge>-<dark|light>.png`, and the
component sheets `mockups/components-*.png`.

## Decisions put to Karl (answered above)

1. **Direction: Graphite or Forge?** *Recommendation: Forge.* Its warm stone and gold sit
   naturally with the hold's pixel art (torches, timber, the crown), so the chrome and the
   world read as one app, and the accent is Stronghold's own rather than every dev tool's
   indigo. Risk: the gold accent and the orange `needs input` tone are related hues. The
   mockups keep them apart (gold vs orange, filled button vs dot pill), but Graphite is the
   safer, more neutral choice if you'd rather the hold be the only warm thing on screen.
2. **Bundle Inter, JetBrains Mono and Phosphor Regular?** *Recommendation: yes.* About
   1.6 MB in the binary. Inter is a variable font, so one file gives 400/500/600 weights
   (egui 0.36 supports variation axes), and it renders identically in CI screenshots and on
   your Mac. Alternative: keep loading the system Helvetica/SF faces, which can't be
   bundled and give only regular and bold.
3. **Consolidate the top bar?** *Recommendation: yes,* as mapped in [the top bar
   section](#the-top-bar). It is the most visible change, and the only one that moves
   controls rather than restyling them.
4. **Show dwarf names instead of handles** in chat and reports (`Dvalin Copperkey`, not
   `term:w-tax`), as links? *Recommendation: yes,* in the chat slice.
5. **Density:** UI text 13 pt and reading text 14 pt (today: 14.5 pt for both). Inter at
   13 pt has a larger x-height than Helvetica, so it reads about the same size. OK?

## Design system

### Palette tokens

Panes name a token, never a hex value. Tones (success, warning, danger, info, accent) get a
tinted background (`tone_bg`: 14% over the panel in dark, 10% in light) and a matching
foreground (`tone_text`).

| Token | Graphite dark | Graphite light | Forge dark | Forge light | Use |
|---|---|---|---|---|---|
| `canvas` | `#0b0c0e` | `#ececef` | `#0d0c0a` | `#eeebe4` | behind panes, dock gaps |
| `panel` | `#111214` | `#fcfcfd` | `#141310` | `#fcfbf8` | pane surface |
| `raised` | `#18191c` | `#ffffff` | `#1b1a16` | `#ffffff` | cards, inputs, popovers |
| `sunken` | `#0c0d0f` | `#f4f4f6` | `#0f0e0c` | `#f5f2ec` | code, wells |
| `hover` | `#1e1f23` | `#f1f1f4` | `#211f1b` | `#f3f0e9` | row hover, ghost hover |
| `active` | `#25262b` | `#e8e8ec` | `#292721` | `#eae6dd` | pressed, selected row |
| `border_subtle` | `#1f2024` | `#ebebef` | `#22201c` | `#ece8e0` | hairlines |
| `border` | `#2a2b30` | `#dfdfe5` | `#2e2b26` | `#e0dbd0` | inputs, secondary buttons |
| `border_strong` | `#3a3b41` | `#cbcbd3` | `#3e3a33` | `#ccc5b7` | hover borders, toggles off |
| `text` | `#ededef` | `#17171a` | `#f2eee6` | `#1d1a15` | primary text |
| `text_secondary` | `#a1a1aa` | `#55555f` | `#aea89a` | `#5c574d` | body copy in cards |
| `text_tertiary` | `#71717a` | `#8b8b95` | `#7a7568` | `#8e887b` | meta, captions |
| `accent` | `#7b72f5` | `#5a4fe0` | `#e3a53c` | `#a66a12` | primary buttons, focus |
| `accent_text` | `#a9a2ff` | `#4a3fd0` | `#f0bd5e` | `#8f5a0c` | links, selected icons |
| `on_accent` | `#ffffff` | `#ffffff` | `#1a1308` | `#ffffff` | text on accent |
| `success` | `#3db37e` | `#15935f` | `#5fb57f` | `#2e8b57` | done |
| `warning` | `#e2a03f` | `#b8720b` | `#ee8a3c` | `#c2581a` | needs input |
| `danger` | `#eb5757` | `#d93b3b` | `#e5574b` | `#c93a32` | stalled, failed, blockers |
| `info` | `#4c9ae8` | `#2672d0` | `#5b9bd5` | `#2f6fb3` | working |

Node states map to tones once: working → info (with a soft halo), needs input → warning,
stalled/failed → danger, done → success, idle → neutral.

### Type

Inter (variable: `wght` 400/500/600, `opsz` 14) and JetBrains Mono. Sizes in points.

| Style | Size / weight / line | Use |
|---|---|---|
| Display | 20 / 600 / 26 | window titles, empty states |
| Title | 15 / 600 / 20 | pane headers, card titles |
| Body | 14 / 400 / 21 | chat and other reading text |
| UI | 13 / 400 / 18 | default text, list content (egui `Body`) |
| Label | 13 / 500 / 18 | buttons, tabs, row titles (egui `Button`) |
| Small | 12 / 400 / 16 | meta, timestamps, help text |
| Caption | 11 / 600 / 14, +0.6 tracking, uppercase | section headers only |
| Mono | 12.5 / 400 / 19 | code, commands, tool output |

Light mode uses a text gamma of 0.85 (`text_options.color_transfer_function`), which is
slightly heavier than egui's default and closer to macOS text on white.

### Spacing, radii, sizes

- **Spacing** on a 4 pt grid: 2, 4, 6, 8, 12, 16, 20, 24, 32. Panes pad 16 pt; cards 14 pt;
  related rows 2–6 pt apart; sections 24 pt apart.
- **Radii:** 4 (kbd, inline code), 6 (small buttons, rows), 8 (buttons, inputs), 12
  (cards, popovers), 14 (windows), full (pills, toggles).
- **Heights:** controls 24 / 28 / 32; list rows 30–48; top bar 48; tab strips 36.

### Borders, shadows, focus, motion

- **Surfaces over lines.** Panes are separated by one hairline (`border_subtle`), never a
  boxed frame. Cards carry a 1 px border; in dark mode that's all. In light mode they add a
  whisper of shadow (0/1/3, 5%). Separators appear only between rows of a settings group.
- **Popovers, menus and windows:** `border` + shadow 0/10/30 (55% black in dark, 13% in
  light), radius 12–14.
- **Focus:** a 1.5 pt accent ring plus a 3 pt glow at 20%, on every focusable control.
- **Motion:** 100–120 ms hover fades (`animate_bool_with_time`), 120 ms toggles, 160 ms
  collapses. No motion carries meaning on its own.

### Components (`src/ui/kit.rs`)

| Component | Replaces |
|---|---|
| `Button` (primary / secondary / ghost / danger; sm 24, md 28, lg 32; icon, kbd hint) | `ui.button`, `small_button`, `widgets::primary_button`, `orca_button` |
| `icon_button` + `badge_on` (dot or count) | glyph buttons (`⚙`, `···`, `×`), the bell's count |
| `pill` (tone, optional dot) and `count_badge` | `widgets::state_pill`, coloured `RichText` statuses, `(3)` in labels |
| `card_frame`, `popover_frame` | 51 hand-rolled `Frame`s |
| `section_header` (caption + count + trailing action) | `widgets::section_label`, `ui.strong` headings |
| `row` (leading, title, subtitle, trailing; hover/selected) | selectable labels, report cards' header lines, sidebar rows |
| `tabs` (underline) and `segmented` | accent-filled selectable values, `egui_dock`'s stock tabs |
| `toggle`, `checkbox`, `radio`, `field`, `select`, `slider` | stock checkboxes, `DragValue`s, combo boxes |
| `needs_pill` (solid Warning, Danger when anything is urgent, muted "Nothing needs you" at zero; the slot never moves) | the top bar's Reports / For Karl to do counts. Agreed with Orrin Beaconhall, whose `src/ui/needs_pill.rs` restyles onto it |
| `kbd`, `avatar`, `dot`/`live_dot`, `callout`, `code_block`, `rich` (inline code, links) | assorted |

The component sheets (`mockups/components-*.png`) show every one in each state.

### Layout rules

1. One pane header: identity on the left (avatar, title, subtitle), state pill and at most
   one secondary button and an overflow menu on the right. Everything else goes in the
   overflow menu.
2. Collapse rarely used actions into `···` (e.g. *Start dwarf*, *Park*, *Review in Orca*).
   Primary actions sit where the eye ends: the bottom-left of a card.
3. No frame inside a frame inside a pane. Group with space first, then a card, then a
   hairline.
4. Status text is never raw coloured text: it's a pill, a dot plus label, or a callout.

## The top bar

Today: four wrapping rows of buttons. Proposed: one 48 pt row, plus a 26 pt status bar.

| Today | Proposed home |
|---|---|
| Stronghold title, ← → | left of the top bar (unchanged) |
| Fit, 18 terminals, 55 worktrees · 101 GB, updated 5s ago, Refresh | status bar (Refresh and Fit also in the palette) |
| Start Envoy / stopped · dry run | the sidebar's **Envoy** tab and the palette (agreed with Orrin Beaconhall, who owns the Envoy UX) |
| King | top-right toggle button |
| Status report, Automations, Chronicle | palette (⌘K) and the King pane's tab strip |
| Claude/Codex quota labels | two compact meters in the top bar; warning tone over 80% |
| Broadcast…, ⚙, Whip… OFF, alarm count | icon buttons (megaphone, lightning, bell with badge, gear) |
| For Karl to do (0), Reports (1), Envoy inbox (0) | the always-visible **needs you** pill (Orrin's indicator; its popover lists the items and ends with *Open Envoy pane*) and the sidebar's *Needs you* section. Both read one rule, Orrin's `src/attention/needs.rs`, so they always agree |
| 2 issues, 1 merge not installed | status bar, right |

## What egui can't do (and what we do instead)

- No backdrop blur or CSS gradients: we use solid surface steps and soft shadows
  (`Shadow::as_shape`).
- Text is grayscale-antialiased, not subpixel: Inter's hinting, the light-mode gamma tweak
  and 2× rendering get it close to native. Small mono text is the softest part.
- No letter-spacing per widget, only per text run: captions build a `LayoutJob`.
- No colour emoji: icons come from Phosphor instead.
- Immediate mode means right-aligned clusters are laid out right to left. `kit` provides a
  sizing pass (`align_right`) so trailing controls keep their reading order.

## Phase 2: how it lands (after approval)

Small slices, each merged into local `main` with the AGENTS.md gates and fresh before/after
captures from `ui_audit`. They are ordered to avoid conflicts with the Envoy UX work (Orrin
Beaconhall), which owns `src/ui/envoy*`, `src/ui/farm/attention.rs`, `src/ui/notifications.rs`
and `src/app/envoy*`, and adopts the tokens and kit.

1. **Tokens and fonts:** `src/ui/tokens.rs`, `theme.rs` builds the style from it, fonts
   bundled. `widgets.rs` keeps compiling; `ACCENT` had no users and is gone. Every stock widget picks up
   the new look here.
2. **Component kit:** `src/ui/kit.rs` with tests; `widgets.rs` becomes thin wrappers.
3. **Shell:** top bar, status bar, dock tab style (`egui_dock::Style`). Timed with Orrin's
   needs-you pill.
4. **King chat** (`ui/chat*`, `message_list`).
5. **Dwarf pane and prompt card** (`ui/terminal*`, `styled_view`).
6. **Reports and sidebar** (`agent_reports`, `sidebar`).
7. **Settings** (`ui/settings*`).
8. **The rest**, driven by the styling inventory: search palette, graveyard, file viewer,
   ledger, reviews, worktrees, whip log, token spend.

Slices 4–7 touch disjoint files and can run in parallel once 2 lands.

## Regenerate

```bash
cargo run --example ui_audit -- docs/design/audit            # today
cargo run --example ui_mockups -- /tmp/mockups --boards docs/design/audit
```

Committed PNGs are 256-colour quantized to keep the repo small (`quantize.py`); the examples
write full depth. Phase 2 slices put their after-shots in `slices/<nn>-<name>/`.
