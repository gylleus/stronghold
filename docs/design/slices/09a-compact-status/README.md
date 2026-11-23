# Slice 9a: compact one-line status

Bead `myr-u70g.20`, run `run_45aaf5c48e1e`. Sir Terseline, Karl's AI agent.

Karl is short on vertical space. Each dwarf's status box is now one 28 pt row by default: a
sparkle, the status's first sentence cut with … to the width, its age ("2m") and a caret.
Clicking the row (or Enter/Space on it) expands it. The row's text then becomes the title
"Status", and the mission and the full status show under it in the same box, so there is no
separate mission block any more. This applies to the dwarf
pane under the header (`status_summary::show_chat`) and to the Details column
(`status_summary::show_pane`), which share one component. The hold's hover tooltip
(`status_summary::show`) still shows everything, as before.

Captures come from the real pane code, headless, at 2×, using `examples/ui_audit.rs`. This
slice adds the `details` view and `-expanded` variants of the two `terminal` captures. Before =
this branch's harness drawing `main`'s status code (on `main` the box was always open).

| View | Dark | Light |
|---|---|---|
| Dwarf pane, status + mission | [before](before/terminal-output-dark.png) · [collapsed](terminal-output-dark.png) · [expanded](terminal-output-expanded-dark.png) | [before](before/terminal-output-light.png) · [collapsed](terminal-output-light.png) · [expanded](terminal-output-expanded-light.png) |
| Dwarf pane at a prompt, status only | [before](before/terminal-prompt-dark.png) · [collapsed](terminal-prompt-dark.png) · [expanded](terminal-prompt-expanded-dark.png) | [before](before/terminal-prompt-light.png) · [collapsed](terminal-prompt-light.png) · [expanded](terminal-prompt-expanded-light.png) |
| Details column (340 pt) | [before](before/details-dark.png) · [collapsed](details-dark.png) · [expanded](details-expanded-dark.png) | [before](before/details-light.png) · [collapsed](details-light.png) · [expanded](details-expanded-light.png) |

Graphite, dwarf pane: [collapsed](graphite/terminal-output-dark.png) ·
[expanded](graphite/terminal-output-expanded-dark.png) (`UI_AUDIT_PALETTE=graphite`).

## Vertical space saved (collapsed vs before)

Measured as how far the content below the box moves up. In each capture it moves by a whole
number of pixels and matches pixel for pixel.

| View | Before | Collapsed | Saved |
|---|---|---|---|
| Dwarf pane, status + mission | 119.5 pt box | 28 pt | **91.5 pt** |
| Dwarf pane, status only | 66 pt box | 28 pt | **38 pt** |
| Details column, status + mission | 131.5 pt block | 28 pt box | **103.5 pt** |

Expanded, the dwarf pane's box is about 16 pt taller than before, because the 28 pt title row
stays on top.

## What changed

- **One component, `status_box`:** the existing quiet `hover`-tinted box, radius MD, with a
  28 pt (`height::MD`) header row painted by hand:
  - The sparkle in `accent_text`, then the headline in UI 13 / `text`, on one row cut with ….
    Expanded, the headline gives way to "Status" (or "Mission") in Small semibold
    `text_secondary`, so the first sentence isn't shown twice.
  - On the right, the compact age in Small `text_tertiary` and a Phosphor caret (▸ collapsed,
    ▾ expanded). The caret turns `text_secondary` on hover.
  - The whole row is one click target with a pointer cursor, a focus ring and an accessibility
    label.
  - Its tooltip holds the full text while collapsed, and "Collapse" while expanded.
- **Headline:** the first sentence of the first non-blank line. A sentence ends at `.`, `!` or
  `?` before whitespace and an uppercase letter or digit, so "e.g. the" and "v1.2" don't cut.
  `**` and backticks are dropped, because a report's summary can carry markdown.
- **No status:** the row shows the mission and the mission's age, titled "Mission" once
  expanded. With neither, nothing is drawn, including the gap above.
- **Age:** "now" under a minute, then `format_age` (2m, 3h, 4d). A seconds count wouldn't
  update between repaints.
- **Expanded:** under the row, in the same box:
  - The mission (Label weight, wraps, file links), then "Mission · written 40m ago" and the ↻
    rewrite button.
  - Then the full status markdown and "Status · updated 2 min ago · auto".
- **State:**
  - The dwarf pane's flag keeps its Rust name, `summary_collapsed`. It is saved under a new key,
    `status_collapsed`, which defaults to true, so the old `summary_collapsed:false` in saved
    state is ignored and everyone starts collapsed.
  - `InputPanelState` has a hand-written `Default`, so a first launch with no saved state is
    collapsed too.
  - `src/app.rs` is untouched: it is slice 9b's file, as agreed with Master Burnish.
  - The Details column has its own flag per dwarf in egui's temporary memory. It is collapsed
    by default and isn't saved.
- **Tests:**
  - In `src/status_summary/tests.rs` (`status_box`):
    - Collapsed is one row at most 30 pt tall in 300 pt, with the headline elided to fit and
      the age to its right.
    - Expanded shows the "Status" title, the mission, its meta, the status and its meta in
      that order, inside a single box, and the first sentence only once.
    - Without a status, the row shows the mission. With neither, nothing is drawn.
    - Each dwarf keeps its own Details flag.
    - Headline cases.
  - In `src/persist.rs`:
    - The disclosure survives a save/load, and the tooltip `show()` still has everything.
    - Old saves (`summary_collapsed:false`, or no key at all) load collapsed, and the new key
      round-trips.
  - The terminal pane test now checks the collapsed default.

## Deliberate differences

- **The mockup's status box** (`mockups/terminal-forge-dark.png`) is the open two-line box.
  This slice replaces it with the one-row default that Karl asked for on 2026-11-23.
- **The expanded row is titled, not a repeat of the headline.** Master Burnish changed the spec
  after the first captures, so the first sentence isn't shown twice. The row keeps its height,
  so the click target doesn't move.
- **The expanded body is flush with the sparkle, not indented to the headline**, so the narrow
  Details column keeps its width.
