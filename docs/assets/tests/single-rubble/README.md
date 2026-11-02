# Shared worktree rubble

Bead `myr-m7op`, 2026-10-30. Native egui captures using the `farm` example with
synthetic planner-approved stale worktrees; no real cleanup was run. Before uses
local main `9575730` with the same screenshot fixture changes as after.

| Pane (logical points) | Worktrees × size each | Before | After |
| --- | --- | --- | --- |
| 600 × 600 | 0 | [empty](before-small-empty.png) | [empty](after-small-empty.png) |
| 600 × 600 | 1 × 256 MiB | [small](before-small-small.png) | [small](after-small-small.png) |
| 600 × 600 | 8 × 2 GiB | [medium](before-small-medium.png) | [medium](after-small-medium.png) |
| 600 × 600 | 80 × 8 GiB | [large](before-small-large.png) | [large](after-small-large.png) |
| 1280 × 800 | 0 | [empty](before-large-empty.png) | [empty](after-large-empty.png) |
| 1280 × 800 | 1 × 256 MiB | [small](before-large-small.png) | [small](after-large-small.png) |
| 1280 × 800 | 8 × 2 GiB | [medium](before-large-medium.png) | [medium](after-large-medium.png) |
| 1280 × 800 | 80 × 8 GiB | [large](before-large-large.png) | [large](after-large-large.png) |
| 1280 × 800, cleanup | 4 of 8 removed, 8 GiB remaining | [before](before-mid-cleanup.png) | [after](after-mid-cleanup.png) |

Additional captures: [small pane during cleanup](after-small-cleanup.png),
[reduced-motion cleanup](after-reduced-motion.png).

The pile's scale is `min(2, 0.65 + 0.15√count + 0.11 log₂(1 + GiB))`, with no
pile at zero worktrees. Detail thresholds add boulders, darker stone and broken
shoring. The amber pennant still indicates archive requirements. Measured bytes
come directly from the existing planner; unknown sizes remain explicit in the
tooltip. The tooltip includes the largest three worktrees. Clicking retains the
existing pin/unpin behavior, now for the aggregate summary.

The heap is anchored to the right of the portal with a gap for the cleanup
worker. Available width and sky height further cap its size. No room, tunnel,
portal or waiting-slot layout is moved. The 3D preview does not render worktree
rubble, so its renderer is unchanged. Sweep planning and stale-marker handling
are unchanged.

Cleanup immediately subtracts reported cleared IDs, including their bytes. Its
worker has one stable target across the batch. His stroke is 370 ms instead of
650 ms (1.76× faster), with no travel, swing, shake or debris under reduced motion.

Reproduce a capture after `cargo build --example farm`:

```sh
target/debug/examples/farm --rubble-shot --heaps 8 --heap-mib 2048 \
  --size 600x600 --shot docs/assets/tests/single-rubble/after-small-medium.png
```

Use `--heaps 0`, `--heaps 1 --heap-mib 256`, or `--heaps 80 --heap-mib 8192`
for the other sizes; `--size 1280x800` for the larger pane. `--cleanup-shot`
reports half the fixture removed after 600 ms; capture occurs after 1200 ms while
the worker is still clearing the remainder. Add `--reduced-motion` for the static
pose. All fixtures use unique worktree IDs and the production filtering/layout.

Tests cover monotonic and bounded size/detail mapping, zero and unknown sizes,
overflow-safe totals, largest-worktree tooltip order, placement at 320–2400 point
widths with up to 80 waiting dwarves, worker clearance and swing speed, immediate
mid-cleanup shrinkage without restarting travel, pin toggling, reduced motion,
bounded bursts, and protected-worktree suppression.

Validation: `cargo fmt --check`, `cargo clippy --all-targets` (only the existing
`src/ui/theme.rs` warning), and `cargo test` passed: 2,390 unit tests and four
integration tests; 14 unit tests and one doctest intentionally ignored. The farm
subset passed all 256 tests, including the 3D renderer's existing tests.
