# Treasury piles at the right end

User refinement, myr-yi58, 2026-10-29, agent `ledger-envoy-above-ground`.

The compact vertical stack sits at the far right of the Treasury: gold above
weekly shipment gems, with the same numbers, hover details and separate click
targets. Review dwarves and apprentices occupy the space to its left. The
partition and full-width throne-room proportions remain unchanged.

| Pane | Before | After |
| --- | --- | --- |
| 480 × 360 | [Before small](before-small.png) | [After small](after-small.png) |
| 1280 × 800 | [Before large](before-large.png) | [After large](after-large.png) |

Before frames are native captures from 54738c4. After frames use the same farm
example fixture: `--lorekeeper --approval --audience 3 --parked-count 3
--spend-output 125000 --ship-it`, with `--size 480x360` or `--size 1280x800`
and `--shot` pointing to the desired PNG. No image edits.

Layout tests check the right-edge inset, vertical order, shared centerline and
separation from review dwarves/apprentices at small and large sizes. Existing
render-bounds and click tests cover tiny scales, maximum counts and zoom.

Validation: formatting and Clippy gates passed (only the existing theme warning).
The full test run passed 2,385 unit tests and four packaging tests, with 14 unit
tests and one doc test ignored. Both native after captures were visually checked.
