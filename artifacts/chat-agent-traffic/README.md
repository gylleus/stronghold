# Agent chat: Orca traffic hidden

2026-11-10 · myr-cgfg · Codex /root

The shared chat path now retains orchestration traffic separately and hides it by
default. One muted count expands it on click; the user's prompt and assistant's
reply retain their existing presentation. This builds on the quiet-tool-results
merge `a27a5fc`, with no Envoy-specific changes or live terminal access.

| Before | After |
| --- | --- |
| ![Desktop before](before-900.png) | ![Desktop after](after-900.png) |
| ![Narrow before](before-390.png) | ![Narrow after](after-390.png) |

These are offscreen GPU captures of the real conversation renderer using
redacted local Claude/Codex transcript records. The before view restores the old
user-message classification. No app or browser window was opened.

Validation: `cargo fmt --check` passed; `cargo clippy --all-targets` passed with
only the existing `src/ui/theme.rs` field-reassignment warning; `cargo test`
passed (2,805 library tests, 29 integration tests; 16 ignored including doctest).
The regression test failed before the fix, then passed. Additional checks cover
expanding/collapsing, source timestamps, tool-result pairing, sender metadata,
reserved markers and quoted/prose counterexamples.

Legacy limitation: terminal injections were recorded as human/typed messages.
Where Orca sender metadata is absent, the reserved `King: ` and `Stronghold:`
prefixes stand for system traffic. A human message literally beginning with
one of those prefixes cannot be distinguished in old records and is accessible
through the toggle. Explicit human sender metadata and local user items remain
visible. See the fixture provenance in
`tests/fixtures/chat-system-traffic/README.md`.

Install from the main checkout with `just install`, then reopen Stronghold.
