# Messages in Stronghold

The selected A inbox is rendered by the real `terminal_panel` and `ui::messages` code, with synthetic data. [Overview](overview.png) · [Compare with A](comparison-a.png) · [Measurements](performance.json).

| State | Dark | Light |
| --- | --- | --- |
| Inbox, two independent questions | [Dark](dvalin-dark.png) | [Light](dvalin-light.png) |
| Reply and picture draft | [Dark](replying-dark.png) | [Light](replying-light.png) |
| Answer saved, Next available | [Dark](answered-dark.png) | [Light](answered-light.png) |
| Earlier statuses and finished threads | [Dark](history-dark.png) | [Light](history-light.png) |
| Dead dwarf history | [Dark](tova-dark.png) | [Light](tova-light.png) |
| Raised dwarf, waiting for Open | [Dark](tova-back-dark.png) | [Light](tova-back-light.png) |
| No messages | [Dark](orrin-dark.png) | [Light](orrin-light.png) |
| Narrow pane, 340 pt | [Dark](mobile-dark.png) | [Light](mobile-light.png) |
| Standalone pane, 560 pt | [Dark](popout-dark.png) | [Light](popout-light.png) |
| Todo and terminal command | [Dark](todo-dark.png) | [Light](todo-light.png) |
| Synthetic Chat transcript | [Dark](chat-dark.png) | [Light](chat-light.png) |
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

The native view follows A's status, inbox groups, in-place threads, Next, and bottom composer. Native tokens supply the palette, type, spacing, and header behaviour. Times use the app's relative wording; the original HTML uses fixture clock times. A dead dwarf's two buttons open the existing ghost consultation and resurrection plan. Pictures are paste/drop/picker inputs; image-only Cmd-V uses an app-local macOS event observer because egui-winit consumes that shortcut before emitting an image event.

Session uncertainty stays in Messages. Only `Delivery::can_send_anyway()` offers the button, and approval runs off-thread against the exact saved reply. Normal Chat continues through `Store::chat`. The one store addition made by the pane is the read-only `Snapshot::answer_ids` helper for indexing shared closing answers.

Behaviour tests cover independent questions, shared closing answers, Chat settlements, exact-thread navigation, dismissal, unread dots, draft preservation, keyboard answers, Enter/Shift-Enter, picture drop/removal, long-answer expansion, and delivery guards. Image decoding and invalid/oversized files are tested on a worker thread. The macOS clipboard observer and native file chooser are compiled but were not exercised against Karl's running application; no real session was sent a message during this proof.

Karl's reusable bubble is `ui::messages::karl_bubble` in [bubble.rs](../../../../src/ui/messages/bubble.rs). It takes a UI, a time label, and a content closure; it owns no pane, selection, draft, or delivery state, so Board cards can use the same surface.

Chat was disabled in the original captures because the example passed no conversation. It now supplies a synthetic, loaded `TranscriptView`, so the tab opens and renders the real Chat code. Sending stays disabled because the proof deliberately has no live Orca terminal.

Full-size comparisons: [Inbox](comparison-a-dvalin.png), [before answering](comparison-a-replying.png), [after answering](comparison-a-answered.png), [todo](comparison-a-todo.png), [Tova](comparison-a-tova.png). The combined comparison contains all five, with A, native dark, and native light beside one another.

Checked 2026-12-17: `cargo fmt --check`, `cargo clippy --all-targets` (no warnings), and `RUST_TEST_THREADS=1 cargo test` passed with an isolated `STRONGHOLD_DATA_DIR`; 3,956 tests passed and 24 were ignored. The 34 pane captures were refreshed; all five full-size A comparisons, narrow pane, status history, and Chat were inspected. The debug build measured 0.620 ms median / 0.977 ms p95 inbox layout, 3.800 ms p95 Needs you projection, and 21.601 ms for the one-time background model projection at 2,000 messages.

The review regressions pin each view to its dwarf and each draft to the exact message it answers. Multiple open questions show separate options and a “Reply to:” line; “Reply to this” changes that target without discarding the other draft. Root changes and raises preserve draft keys, focus, pictures, and pending work. Send stays held until the saved reply appears in the model, and while pictures are attaching. Option and Done replies leave typed drafts intact.

Headless checks also cover popped-out paste routing, drops without a pointer position, releasing unused textures, prompt-to-Screen navigation, and notification/thread links. A reader-thread test proves an unchanged store produces neither updates nor repaint requests. The last chosen tab stays selected across dwarves; explicit message navigation opens Messages.

The counts-only migration check uses `examples/messages_needs_audit.rs`. It requires an isolated copy of `history.jsonl`, `agent-reports.json`, `envoy-items.json`, `needs-dismissals.json`, `roster.json`, and `messages.jsonl` if present, plus an empty `.messages-audit-copy` marker. It uses copied roster membership for liveness, never calls Orca, and only prints counts and categorical mismatch reasons:

```sh
STRONGHOLD_DATA_DIR="$(mktemp -d)" cargo run --example messages_needs_audit -- COPY_DIRECTORY
```

The copied-data comparison on 2026-12-17 found **5 before, 5 after, 5 unchanged, 0 additions, 0 removals**. Synthetic cases separately check a second live question, closed and parked dwarves, snoozed todos, old report dismissals and undo, and preserving bot report rows.

Draft targets are captured at the first character or picture and survive new questions, reopening, failed saves, and raises. A different open question makes the composer name its saved target. A raised dwarf leaves the history window open with “Tova is back.” and an explicit Open button; incoming snapshots never select it. Decoder failures stay attached to their picture across navigation and reader recovery.
