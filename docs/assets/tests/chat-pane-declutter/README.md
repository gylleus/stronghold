# Agent pane header cleanup

Captured on 2026-10-28 for `myr-l0zy`, using the native `chat_history` example with
repository fixtures. No live agent transcript or terminal is read. Baseline UI:
`fd0b06a` (the fixture-combining harness changes were applied before capture).

The header drops only its Whip button. A compact ⋯ menu replaces Chat, Screen and
Scrollback, with the current choice checked. Open in Orca, Review in Orca, PR
buttons, status/model/name and close remain. Narrow panes retain the second row
for Orca actions. Whip remains available outside this pane.

| Before | After |
| --- | --- |
| ![Before](before.png) | ![After](after.png) |

![View menu](view-menu.png)

![Narrow pane](narrow.png)

Reproduce the after capture from the repository root:

```sh
cargo run --example chat_history -- \
  --screen-fixture tests/fixtures/screens/claude_recs_idle_2026_10_19.txt \
  --rollout tests/fixtures/chat/shell-commands.jsonl \
  --shot docs/assets/tests/chat-pane-declutter/after.png
```

For the menu capture, add `--click 705,22` and change `--shot` to `view-menu.png`.
For the narrow capture, add `--width 380` and change `--shot` to `narrow.png`.
The click coordinates are logical points in the default 760-point-wide window.

The harness now initializes its selected view once, so interactive view changes
persist. The `--screen-fixture` and `--rollout` options can be combined to exercise
all three view choices; `--width` and `--click` support repeatable layout captures.

Validation: `cargo fmt --check`, `cargo clippy --all-targets` (only the existing
`src/ui/theme.rs` warning), and `cargo test` passed: 2,344 unit tests and four
doctests; 14 unit tests and one doctest remain ignored. The dropdown test clicks
all choices with and without a transcript, checks that choosing closes the menu,
retains the draft, and preserves the prior screen flag while viewing Scrollback.
The existing pane test now opens the menu before switching to the live screen.

Captures use isolated temporary eframe settings, so previous preview window size
and zoom cannot override the requested layout. Before/after/menu are 760×900;
the narrow capture is 380×900.
