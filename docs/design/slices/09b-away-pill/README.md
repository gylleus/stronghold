# Slice 9b: "While you were away" as a top-bar pill

Bead `myr-u70g.21`, Captain Glimpse. Karl is short on vertical space. The full-width "While
you were away" card under the top bar took about 100 pt of height on every return. It is now a
pill in the top bar's left cluster, and it opens a popover with the details. It uses no
vertical space.

## Before and after

| | Dark | Light |
|---|---|---|
| Before: the card in `Panel::top("while-away")` | [before/shell-away-dark.png](before/shell-away-dark.png) | [before/shell-away-light.png](before/shell-away-light.png) |
| After: the pill in the top bar | [shell-away-dark.png](shell-away-dark.png) | [shell-away-light.png](shell-away-light.png) |
| After: its popover open | [shell-away-open-dark.png](shell-away-open-dark.png) | [shell-away-open-light.png](shell-away-open-light.png) |
| After, Graphite: popover open | [graphite](shell-away-open-graphite-dark.png) | [graphite](shell-away-open-graphite-light.png) |

The top bar alone, with the pill, at the widths it folds through:

| Width | Dark | Light |
|---|---|---|
| 1440 | [dark](top-bar-away-1440-dark.png) | [light](top-bar-away-1440-light.png) |
| 900 | [dark](top-bar-away-900-dark.png) | [light](top-bar-away-900-light.png) |
| 640 | [dark](top-bar-away-640-dark.png) | [light](top-bar-away-640-light.png) |
| 390, folded | [dark](top-bar-away-390-dark.png) | [light](top-bar-away-390-light.png) |
| 390, `···` open | [dark](top-bar-away-390-menu-dark.png) | [light](top-bar-away-390-menu-light.png) |
| 390, popover from the menu | [dark](top-bar-away-390-popover-dark.png) | [light](top-bar-away-390-popover-light.png) |

All fixtures use "3 merged · 2 new reports · 1 question", since 14:20, with a history read
error. The "before" pair came from the unchanged code: a temporary `shell-away` variant drew
the real `away_card` in `Panel::top("while-away")`, with the error line, as `app.rs` did. That
variant was not kept.

Regenerate:

```bash
cargo run --example ui_audit -- OUT --only shell     # shell-away, shell-away-open
cargo run --example ui_audit -- OUT --only top-bar   # top-bar-away-*
UI_AUDIT_PALETTE=graphite cargo run --example ui_audit -- OUT --only shell
```

## What changed

- **The pill** (`ui::chronicle::away_pill`) sits after the Hold/Files switch.
  - It is a 26 pt info-tone tinted pill with a moon icon, the same height as the needs-you
    pill: "Away · 3 merged · 1 question".
  - With nothing recorded, it is a muted neutral pill: "Away · nothing new".
  - Its tooltip shows the full `Summary::text()` and the start time.
  - It appears only while `chronicle.away.window` is set.
- **The popover** (`ui::chronicle::away_popover`, on `kit::popover_frame`, 300 pt) opens
  under the pill. From top to bottom:
  - "While you were away" with "since 14:20" (also "since yesterday 18:05" or "since Sat 14 Nov,
    08:05").
  - One compact `kit::row` per non-zero count, each with a tone icon: merged (success), new
    reports (info), questions (warning), runs failed (danger), finished (success).
  - "History may be incomplete: …" as a warning callout, when there is an error.
  - **Open Chronicle** (secondary) and **Dismiss** (ghost).

  Dismiss calls `chronicle.away.dismiss()`, as before. Open Chronicle runs the palette's
  `ActionId::OpenChronicle`, which is what "View Chronicle" did. Esc, a click outside or a
  second click on the pill closes it.
- **Folding** (`ui::top_bar`):
  - The bar measures the pill at its 120 pt minimum. It then widens the pill into the room
    left over, up to 240 pt, and truncates the label with "…" to fit.
  - Only when even 120 pt doesn't fit does the new `Fold::AwayInMenu` step, after
    `QuotaInMenu`, move it into the `···` menu. There it becomes "While you were away…", which
    opens the same popover under the `···`, and the `···` shows a small accent dot.
  - With the test fixtures, the pill folds below 580 pt beside a waiting needs pill, and
    below 630 pt beside an urgent one, which is wider.
- **App:**
  - `Panel::top("while-away")` and the `toast_top` offset it caused are gone, so toasts start
    under the top bar again.
  - `chronicle.tick` now runs before the top bar, so the pill shows this frame's window.
  - `app/chronicle.rs::away_pill` builds the pill's data. `app/shell.rs` passes it in and maps
    `OpenChronicle` and `DismissAway`.
  - `ui::chronicle::away_card` is deleted. `examples/chronicle_shot.rs` drops its card.
- **Hold/Files as icons:** with the pill, the bar reaches the icon-only Hold/Files step at
  640 pt. There, Inter's own glyph showed at FILE_TEXT's codepoint ("ḟ"). This slice used
  SCROLL as a workaround. Bead `myr-u70g.23` (`../inter-pua/`) fixed the font at the root and
  put FILE_TEXT back.

## Tests

In `src/ui/top_bar/tests.rs`:

- `the_away_pill_shows_only_with_an_away_summary` covers no pill without away data, the counts
  label, and "nothing new".
- `the_away_pill_opens_its_popover_and_reports_its_actions` checks every count row, the error
  callout and the buttons. Dismiss reports `DismissAway`, and Open Chronicle (or a count row)
  reports `OpenChronicle`.
- `the_away_popover_closes_on_escape_a_click_outside_or_the_pill` covers each way to close it.
- `the_away_pill_and_its_popover_take_no_height` checks that the central panel still starts at
  48 pt with the popover open.
- `the_away_pill_folds_into_the_overflow_menu_below_640` checks the pill at 640 with waiting
  and urgent needs, and folded at 390. It also checks the `···` dot, and that the menu item
  opens the popover and its Dismiss works.
- `no_widgets_overlap_and_the_pill_shows_at_any_width` now runs 390/640/900/1440 × {no away,
  long away, nothing new} × {waiting, urgent}. Forcing the pill never to fold turns it red at
  390.

In `src/ui/chronicle.rs`, the tests cover the "since" label (today, yesterday, older) and the
pill's label.

## Deliberate differences from the spec

- **The pill's width.** The spec says "truncate to fit". A fixed cap could not show the pill at
  640 pt beside an urgent needs pill without cutting the label at every width, so the pill
  takes the room left over (120–240 pt).
- **Clickable count rows.** They open the Chronicle, the same as the button. A kit row hovers
  like a button, so a row that did nothing would mislead.
