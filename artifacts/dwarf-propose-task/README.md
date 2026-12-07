# Dwarf task proposals — native app evidence

Verified 2026-12-04 by Sir Petition for myr-bnab, on local main e293cdc2 plus this branch.

- [Manual approval card](approval-card.png): a real `propose_task` call from Sir Petition's MCP session created `envoy-draft-2`. The card shows the resolved caller, node link, summary, repo, reason and optional URL.
- [King received the approved request](king-received.png): clicking **Give to the King** used the existing application approval action. The isolated King chat received the request naming Sir Petition and acknowledged it. The QA proposal explicitly prohibited starting a dwarf or doing other work.
- A preceding real proposal (`envoy-draft-1`) was declined with **Don't**. Its persisted status became `rejected`, its durable proposer notice was recorded, and King chat remained empty. Outcome delivery waits for the caller's existing readiness checks; successful and failed delivery acknowledgements are covered by tests.

These are captures of the real `StrongholdApp` in a native debug process, using its actual MCP socket, persisted queue and Claude King chat. Data, settings and socket were isolated under `/tmp/petition-qa`; no production approval queue was changed. The Envoy was stopped throughout. No Slack/email message or real dwarf task was dispatched.

macOS kept the first window off the current Space, leaving captures stale and clicks ineffective. A temporary debug executable delegated logic and UI to the unchanged application and injected pointer events through `raw_input_hook`. Putting its window on all Spaces and raising it restored rendering. ScreenCaptureKit captured only the approval card and King pane. The input harness was removed from the worktree before the final gates; its local copy is `/tmp/petition-qa/input-harness.rs`. This was not the fixture-only Envoy panel example.

Native QA found and fixed stopped-session policy initialization: the shared queue now applies saved policy through `configure`, including worker write permissions, before live proposals. The regression test refuses a Slack reply when saved Slack write is off while still allowing a manually approved dwarf task. Existing Envoy Slack/email test cases were retained unchanged.

Validation passed: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` (3,734 unit tests and 34 integration tests passed; 23 ignored including the doctest). Eight focused proposal tests cover creation, manual approval, decline, restart persistence, card deletion, outcome acknowledgement, dry run, dispatch pause, busy King, invalid arguments and stopped-session policy. The UI test exercises proposer navigation at 390- and 1000-point widths; the MCP test rejects spoofed origin and nonexistent approval tools. Independent Opus reviews approved style, comments/docs and correctness; the stopped-session correction received a further correctness review.
