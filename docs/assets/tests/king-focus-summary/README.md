# King focus and collapsible status summary

Captured 2026-10-30 for myr-zlsx with the native `chat_history` example and
repository fixtures. The before capture uses the UI at `8d60212`; the fixture's
`--summary` option was added before capture. No live chat messages were sent.

| Before | Expanded | Collapsed |
| --- | --- | --- |
| ![Before](before.png) | ![Expanded](after-expanded.png) | ![Collapsed](after-collapsed.png) |

The disclosure retains the status header, age and source when collapsed. The
choice is global across dwarves, saved with application state, and defaults to
expanded. The details and tooltip renderers are unchanged.

Reproduce the expanded capture:

```sh
cargo run --example chat_history -- \
  --screen-fixture tests/fixtures/screens/claude_recs_idle_2026_10_19.txt \
  --rollout tests/fixtures/chat/shell-commands.jsonl \
  --summary 'Checking the rebased branch and waiting on CI. Next: review the results and finish the handoff.' \
  --shot docs/assets/tests/king-focus-summary/after-expanded.png
```

For the collapsed capture add `--click 16,50` and change the output filename to
`after-collapsed.png`. Captures use isolated preview settings at 760×900 logical
points. If macOS leaves the preview in the background, foreground its native
window to let the screenshot request complete.

Cmd+L uses the selected input's existing eligibility checks, consumes the key
before text edits, and puts the cursor at the end of the draft. King and dwarf
routes share this behavior. The conversation pane receives focus in its own
viewport and its popout is raised through the existing window-focus mechanism.
Search, close dialogs, Ledger, modal dialogs and popups retain their key handling.

Tests cover King and dwarf routing in root and conversation viewports, including
another focused text field; terminal shortcut and modal behavior; window focus;
and disclosure clicks followed by save/load, both states, legacy settings and
the unchanged expanded details view.

Validation: `cargo fmt --check`, `cargo clippy --all-targets` (only the existing
`src/ui/theme.rs` warning), and `cargo test` passed: 2,389 unit tests and four
bundle integration tests; 14 unit tests and one doctest remain ignored.
