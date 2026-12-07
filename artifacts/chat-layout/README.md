# King chat: collapsed machinery and overlapping text

2026-11-25 · myr-6swe · Ragnar Rowmender, Karl's AI agent.

All captures use the real King pane and synthetic transcript data through offscreen wgpu.
No windows, browsers, live sessions or network requests are involved.

## Overlap reproduction and cause

A space-only markdown span between formatted words (minimal example: **bold** followed by
`code`) allocated its whitespace and then submitted an empty egui Label. The empty galley's
row starts at x=0, rewinding the horizontal wrapping cursor. The next span painted over the
previous one. This reproduced directly in markdown without a virtual list: the failing
geometry assertion found `end` at x=4..22.7 over `bold` at x=1..27.1 on the same y=641..659 row.

The renderer now returns after allocating whitespace when there is no text left. Actual
text galleys and their layout heights are unchanged; there is no additional spacing.

- [Before overlap fix, narrow](before-overlap/chat-390.png) · [after](after/chat-390.png)
- [Before overlap fix, desktop](before-overlap/chat-900.png) · [after](after/chat-900.png)
- [Streaming after fix](after/streaming-390.png)
- [Resized back to desktop, same context and list](after/resized-900.png)

The `before-overlap` captures were taken after the tool folding change, before the markdown
fix, with the same message as `after`. The earlier `before/chat-{390,900}.png` captures show
the original expanded tool group on a different message that did not trigger the overlap.

## Tool rows

The existing report/notify row renderer now keeps temporary state keyed by conversation and
call, rather than egui's persisted global collapsing state. Groups also start closed and show
failed/running counts plus an outcome icon. Each row still expands to Input and Result/Error;
short subjects prefer file names, agent names, task counts and structured grep match counts.
Task updates use ordinary tool rows. Questions and plan approvals retain their presentation.
Thinking is already omitted by the transcript. User and assistant prose starts visible;
long user messages still offer an explicit Show less toggle.

- [Group opened, individual tools collapsed](after/tools-390.png)
- [Failed tool expanded](after/details-390.png)

## Reproduce and verify

`cargo run --example chat_layout -- artifacts/chat-layout/after` captures a 900 px pane,
resizes it to 390 px, opens the group and a failed tool, streams a reply, then resizes to
900 px. Each capture replays those steps to its target state, preserving the egui context,
list and renderer throughout that replay.

`cargo test --lib ui::chat` covers painted-row intersections across 180–900 px, soft/hard
breaks, code, headings, links, lists, quotes and tables. A second layout test grows incomplete
markdown while resizing the same virtual list between 900, 390 and 240 px. Tool tests check
closed defaults, clicking in both directions, error markers, raw-detail hiding, session
isolation, stable call identity when row positions change, and a serialized/restored egui
Memory (expanded state must not survive). Existing question/approval tests still apply.

Final validation: `cargo fmt --check`, `cargo clippy --all-targets` (no warnings), and
`cargo test` all pass: 3,587 library tests plus 29 integration tests; 20 library tests and
one doctest remain ignored by the repository. No network push or installation was performed.
