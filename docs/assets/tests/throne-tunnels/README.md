# One throne row above dug tunnels

Follow-up **myr-ruz5**, 2026-10-29, agent `ledger-envoy-above-ground`.

The 2D hold now has one continuous Throne room beneath the surface walkway.
Audience slots, King, daily gold and Treasury/review dwarves share one horizontal
row. The court scales independently of the tunnels. Below it, workspace passages
and sleeping bunks are cut into rock, without masonry partitions or a separate
stone resting room. Short panes try finer tunnel scales instead of clipping the
lowest levels; the compact resting toggle stays above its sleepers.

| Pane | Before | After |
| --- | --- | --- |
| 480 × 360 | [Before small](before-small.png) | [After small](after-small.png) |
| 1280 × 800 | [Before large](before-large.png) | [After large](after-large.png) |

The baseline is `769850d` (the previously installed surface temple/archive
change). Both versions use the same synthetic clan and three Audience slots,
three parked dwarves, approval state and daily spend. The fixture-only
`--audience` option was applied to the baseline before capturing it. Images are
native egui/wgpu screenshots, with no image edits.

```sh
cargo build --example farm
target/debug/examples/farm --size 480x360 --lorekeeper --approval --audience 3 --parked-count 3 --spend-output 125000 --shot /tmp/hold-small.png
target/debug/examples/farm --size 1280x800 --lorekeeper --approval --audience 3 --parked-count 3 --spend-output 125000 --shot /tmp/hold-large.png
```

The example must be foregrounded for native screenshot events on macOS. It also
writes animated transition frames; the comparison retains the first settled frame.

Regression coverage includes resizing a saved plan from 1280×800 to 480×360 and
320×240 and back, with nine Audience slots, review dwarves, sleepers and the
Inspector. It checks all body/bed/tunnel bounds, a single royal baseline, aligned
court sections, the surface route and the gold display. Existing farm tests cover
Audience slot movement and selection, scroll paths, hover/tooltips, drag selection,
resting collapse/wake, Inspector visits, camera navigation and surface click targets.

## Remaining 3D work

The separate 3D room architecture is deferred as permitted in the request,
tracked as **myr-lj4g**. First-person `three_d/interior.rs` still has four court
rooms and a separate cell-based collision plan. Mirroring this design requires
one royal hall, dug lower galleries, matching walkable cells, resident positions,
ladder exits and saved-camera validation. The orbit preview inherits the updated
2D positions but `three_d/world.rs` still draws separate room walls; it also needs
the unified court and tunnel geometry. The outdoor temple/archive and the
parkour/scramble courses are unchanged by this follow-up.

## Validation

`cargo fmt --check` passed. `cargo clippy --all-targets` passed with only the
pre-existing `src/ui/theme.rs:108` warning. `cargo test` passed: 2,388 unit tests
and four packaging tests; 14 unit tests and one doctest remain ignored as before.
One intermediate full run hit the unrelated restricted-home cleanup flake at
`src/spawn/restricted_codex.rs:643`; its exact retry and the final full run passed.
That flake is recorded as **myr-i8yp**. Saved plans with an outgrown grid also
refit without requiring a resize event.
