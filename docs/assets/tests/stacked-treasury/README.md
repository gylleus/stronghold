# Small vertically stacked treasury piles

User refinement, myr-mbuw, 2026-10-29, agent `ledger-envoy-above-ground`.

Both piles are half their previous width and height. Gold sits above the shipment
gems on the same centerline inside the existing walled Treasury. Each retains its
own number, hover details and click target: upper gold opens token usage, lower
gems open Reviews. Their hit areas remain larger than the art.

| Pane | Before | After |
| --- | --- | --- |
| 480 × 360 | [Before small](before-small.png) | [After small](after-small.png) |
| 1280 × 800 | [Before large](before-large.png) | [After large](after-large.png) |

Before frames are native captures from 4b95f33. After frames use the same farm
example fixture: `--lorekeeper --approval --audience 3 --parked-count 3
--spend-output 125000 --ship-it`, with `--size 480x360` or `--size 1280x800`
and `--shot` pointing to the desired PNG. No image edits.

Layout tests check vertical order, shared centerline and nonoverlap at small and
large sizes. Render-bounds and separate gold/gem click tests cover tiny scales,
maximum counts and zoom.

Validation: formatting and Clippy gates passed (only the existing theme warning).
The full test run passed 2,385 unit tests and four packaging tests, with 14 unit
tests and one doc test ignored. Both native after captures were visually checked.
