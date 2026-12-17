# Messages in Stronghold

The selected A inbox is rendered by the real `terminal_panel` and `ui::messages` code, with synthetic data. [Overview](overview.png) · [Compare with A](comparison-a.png) · [Measurements](performance.json).

| State | Dark | Light |
| --- | --- | --- |
| Inbox, two independent questions | [Dark](dvalin-dark.png) | [Light](dvalin-light.png) |
| Reply and picture draft | [Dark](replying-dark.png) | [Light](replying-light.png) |
| Answer saved, Next available | [Dark](answered-dark.png) | [Light](answered-light.png) |
| Earlier statuses and finished threads | [Dark](history-dark.png) | [Light](history-light.png) |
| Dead dwarf history | [Dark](tova-dark.png) | [Light](tova-light.png) |
| No messages | [Dark](orrin-dark.png) | [Light](orrin-light.png) |
| Narrow pane, 340 pt | [Dark](mobile-dark.png) | [Light](mobile-light.png) |
| Standalone pane, 560 pt | [Dark](popout-dark.png) | [Light](popout-light.png) |
| Todo and terminal command | [Dark](todo-dark.png) | [Light](todo-light.png) |
| Existing permission prompt card | [Dark](prompt-dark.png) | [Light](prompt-light.png) |
| Waits until raised | [Dark](lost-dark.png) | [Light](lost-light.png) |
| Session unconfirmed; Send anyway | [Dark](unverified-dark.png) | [Light](unverified-light.png) |
| Confirmed read | [Dark](read-dark.png) | [Light](read-light.png) |
| No receipt after one attempt | [Dark](no-receipt-dark.png) | [Light](no-receipt-light.png) |
| Multiple receipts | [Dark](multiple-receipts-dark.png) | [Light](multiple-receipts-light.png) |
| Closed before answering | [Dark](closed-dark.png) | [Light](closed-light.png) |

All pane captures are 2× and headless. The standalone capture uses a fresh egui context and the same pane function used by docked and popped-out Conversation panes. No Stronghold instance is started, restarted, or contacted.

```sh
STRONGHOLD_DATA_DIR="$(mktemp -d)" cargo run --example messages_panel -- docs/design/dwarf-messages/native
uv run --with pillow python docs/design/dwarf-messages/compose_native.py
```

The example measures 200 warmed layout frames with 2,000 messages, excluding GPU readback, and separately measures the Needs you projection. Store reading, thread indexing, picture decoding, attachment copies, and sends run on the background worker. Lists are virtualized; long threads page 100 messages at a time.

The native view follows A's status, inbox groups, in-place threads, Next, and bottom composer. Native tokens supply the palette, type, spacing, and header behaviour. Times use the app's relative wording; the original HTML uses fixture clock times. A dead dwarf's button leads to the existing Graveyard actions. Pictures are paste/drop/picker inputs; image-only Cmd-V uses an app-local macOS event observer because egui-winit consumes that shortcut before emitting an image event.

Session uncertainty stays in Messages. Only `Delivery::can_send_anyway()` offers the button, and approval runs off-thread against the exact saved reply. Normal Chat continues through `Store::chat`. The one store addition made by the pane is the read-only `Snapshot::answer_ids` helper for indexing shared closing answers.

Behaviour tests cover independent questions, shared closing answers, Chat settlements, exact-thread navigation, dismissal, unread dots, draft preservation, keyboard answers, Enter/Shift-Enter, picture drop/removal, long-answer expansion, and delivery guards. Image decoding and invalid/oversized files are tested on a worker thread. The macOS clipboard observer and native file chooser are compiled but were not exercised against Karl's running application; no real session was sent a message during this proof.

Checked 2026-12-17: `cargo fmt --check`, `cargo clippy --all-targets` (no warnings), and `RUST_TEST_THREADS=4 cargo test` passed with an isolated `STRONGHOLD_DATA_DIR`; 3,925 tests passed and 24 were ignored. The 32 pane captures, overview and A comparison were inspected. The debug build measured 0.502 ms median / 0.906 ms p95 inbox layout, 2.709 ms p95 Needs you projection, and 14.597 ms for the one-time background model projection at 2,000 messages.
