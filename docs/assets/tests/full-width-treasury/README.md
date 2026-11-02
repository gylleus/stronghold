# Full-width throne room and one treasury pile

Karl follow-up **myr-et20**, 2026-10-29, agent `ledger-envoy-above-ground`.

The throne row reaches both pane edges. Audience, King and Treasury receive
proportional widths based on their occupied slots, so resizing keeps their shares
and adjoining edges together. Review dwarves and their apprentices reserve slots
on either side of the Treasury's central display.

One low, faceted gem pile replaces the King's weekly shelf, daily token-gold pile,
coin rain, chest and individual review piles. Its only number is the existing
weekly merged-PR receipt count (`review::Shipments::count`, supplied by
`app/review.rs`); it is not derived from token spend or the review queue size.
Pile growth is capped inside its reserved area.

Hover shows the weekly meaning, review-ready count, daily output/all-token totals,
token-kind breakdown, provider totals, loading/error information and an interactive
**Explore token usage** button for the existing full dashboard. Clicking the pile
or Treasury still opens Reviews. Provider quota chips remain in the top bar; the
old Treasury did not own a separate quota display.

| Pane | Before | After |
| --- | --- | --- |
| 480 × 360 | [Before small](before-small.png) | [After small](after-small.png) |
| 1280 × 800 | [Before large](before-large.png) | [After large](after-large.png) |

Baseline: `39ca67a`, the installed single-row/tunnel change. Both sets use the same
native egui/wgpu fixture: three Audience slots, three sleepers, approval state,
125,000 output tokens and five weekly shipments. No image edits.

```sh
cargo build --example farm
target/debug/examples/farm --size 480x360 --lorekeeper --approval --audience 3 --parked-count 3 --spend-output 125000 --ship-it --shot /tmp/treasury-small.png
target/debug/examples/farm --size 1280x800 --lorekeeper --approval --audience 3 --parked-count 3 --spend-output 125000 --ship-it --shot /tmp/treasury-large.png
```

Foreground the example on macOS to receive native screenshot events. Retain the
first settled frame; the fixture also emits delivery/farewell transition frames.

Regression tests cover full-width seams and proportional resizing at 1280×800,
480×360 and 320×240; empty/full Audience and Treasury; review apprentices; pile
separation and body hit targets; every rendered gem/count shape at tiny and large
scales including maximum counts; and accessing the spend dashboard through hover.
Existing selection, slot, navigation, surface and animation tests remain in the gates.

Validation: `cargo fmt --check` passed; `cargo clippy --all-targets` reported only
the existing `src/ui/theme.rs` warning; `cargo test` passed (2,384 unit tests and
four packaging tests, 14 unit tests and one doc test ignored). The first full run
hit the previously tracked transcript-watcher flake; its isolated retry and the
complete rerun passed. `cargo build --example farm` passed for these captures.
