# Separate gold and gems in the Treasury

User correction, myr-oyib, 2026-10-29, agent `ledger-envoy-above-ground`.

Gold and shipment gems are distinct objects inside the Treasury, which has a
stone dividing wall separating it from the King's section of the same full-width
throne-room row. The gold pile uses the existing treasure art and today's output
token total; the gem pile keeps the existing weekly merged-PR receipt count.
Both scale within reserved bounds, with review dwarves on either side.

Click gold to open the token-usage dashboard; click gems or the Treasury's open
floor to open Reviews. Hover retains weekly meaning, daily token breakdowns,
provider totals and scanning/error information. The row still resizes
proportionally from edge to edge.

| Pane | Before | After |
| --- | --- | --- |
| 480 × 360 | [Before small](before-small.png) | [After small](after-small.png) |
| 1280 × 800 | [Before large](before-large.png) | [After large](after-large.png) |

Before frames are the native captures from db442b6. After frames use the same
fixture, with no image edits:

```sh
cargo build --example farm
target/debug/examples/farm --size 480x360 --lorekeeper --approval --audience 3 --parked-count 3 --spend-output 125000 --ship-it --shot /tmp/treasury-small.png
target/debug/examples/farm --size 1280x800 --lorekeeper --approval --audience 3 --parked-count 3 --spend-output 125000 --ship-it --shot /tmp/treasury-large.png
```

Tests cover full-width seams, proportional resizing down to 320×240, separate
pile bounds, a wall clear of dwarves and displays, rendered pile/count bounds at
tiny scales and maximum counts, both click targets at fit and zoom, and the
interactive detail tooltip.

Validation: `cargo fmt --check`, `cargo clippy --all-targets` (only the existing
theme warning), and `cargo test` passed: 2,385 unit tests and four packaging tests;
14 unit tests and one doc test ignored. The native farm example built and both
after frames were visually checked.
