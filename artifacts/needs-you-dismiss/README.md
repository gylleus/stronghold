# Needs you dismissal and dwarf navigation

2026-12-15 · B-2 · myr-0tlc

Needs you items have Dismiss controls in the pill list, sidebar, Envoy card and Envoy
pane. Dismiss writes only `needs-dismissals.json`, keyed by source identity and a
fingerprint of its persisted content. It does not answer, send, reject, acknowledge or
resolve the source. Undo removes that marker; new source content makes the item visible
again. The app supplies the filtered summary to its count and sidebar; the Envoy pane
uses the same dismissal predicates. MCP `attention_queue.needs` retains hidden items
with `dismissed: true`, including saved drafts when the app is closed, and ordinary
report entries also carry that flag.

Dwarf links select a live node, otherwise open its newest retained Graveyard entry,
otherwise show an explicit unavailable message. Notification name clicks are separate
from opening their draft or URL. Chronicle is a legacy-only dock variant: migration
removes it from docked tabs, popped windows and their return layouts. History recording,
standup, and the away pill's counts and Dismiss remain.

The reproducible glitch was navigation disabled by the send cooldown: immediately
opening an Envoy card and clicking “Open in Envoy pane” returned no action. The regression
failed before the fix. Navigation and Dismiss are now outside the cooldown; send and ask
answers retain their cooldown tests. This establishes one concrete glitch, not that every
unspecified symptom Karl has seen is fixed.

The repository's in-memory, headless egui/wgpu harness captures desktop and narrow
views in dark and light themes:

```sh
cargo run --example needs_pill -- --headless artifacts/needs-you-dismiss
cargo run --example ui_audit -- artifacts/needs-you-dismiss/audit --only notifications
cargo run --example ui_audit -- artifacts/needs-you-dismiss/audit --only shell
```

The dismissed and undone fixtures use the production persistence and undo widget with
a temporary directory. They do not operate Karl's running Stronghold or real sources.
The away fixture intentionally includes an incomplete-history warning.

Selected captures: [desktop list](popover-1200-dark.png), [narrow list](popover-390-dark.png),
[narrow card](panel-390-light.png), [dismissed](dismissed-1200-dark.png),
[undone](undone-1200-dark.png), [notifications](audit/notifications-dark.png),
[away summary and dock without Chronicle](audit/shell-away-open-dark.png).

Validation on 2026-12-15: `cargo fmt --check` and `cargo clippy --all-targets` passed
without warnings. `RUST_TEST_THREADS=1 cargo test` passed: 3,832 unit tests and 34
integration tests, with the repository's existing ignored tests unchanged. The earlier
parallel run hit an unchanged transcript-watcher timing assertion; that test passed
in the complete serial run. The new cooldown navigation regression was observed failing
before the fix and passing afterward.

To use the change, run `just install` in the main checkout and reopen Stronghold.
This task did not install or restart Karl's running app.

— Vigdis Clearpath, Karl's AI agent
