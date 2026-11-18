# Mission summaries

2026-11-18 · myr-96y9

The mission describes the conversation's responsibility above the current-step status. It
remains visible when Status is collapsed. Its age and rewrite button remain separate from
status disclosure and age. No mission means no extra row.

These fixture-only captures render the actual chat and terminal-details pane entry points
through `examples/support/headless.rs` (wgpu offscreen; no window, browser, live terminal or
conversation). The disconnected input and waiting screen label belong to the inert fixture.
All twelve final images were opened and inspected: mission text wraps without clipping,
stands above status, and remains visible with status collapsed in both themes and widths.

| Pane | Desktop dark | Desktop light | Narrow dark | Narrow light |
|---|---|---|---|---|
| Chat | [900](chat-900-dark.png) | [900](chat-900-light.png) | [390](chat-390-dark.png) | [390](chat-390-light.png) |
| Collapsed status | [900](collapsed-900-dark.png) | [900](collapsed-900-light.png) | [390](collapsed-390-dark.png) | [390](collapsed-390-light.png) |
| Terminal details | [900](terminal-900-dark.png) | [900](terminal-900-light.png) | [390](terminal-390-dark.png) | [390](terminal-390-light.png) |

Reproduce:

```sh
cargo run --example mission_summary -- artifacts/mission-summary
cargo test --lib status_summary
cargo test --lib summary_disclosure_survives_restart
cargo test --lib progress_summary_is_exposed
```

Regression coverage includes generation timing, failure backoff, explicit rewrites, task
replacement, old-cache adoption, ghost-manifest fallback, transcript fallback, complete-line
incremental scanning, session changes, human-versus-automated evidence, mixed text blocks,
legacy cache loading, output bounds, parked eligibility, UI placement and MCP exposure.

Mutation checks both failed as expected: disabling the automated-traffic filter broke the
kickoff assertion, and changing the scope threshold from 400 to 401 broke the exact-boundary
due assertion. Both mutations were restored before the final gates.

The opt-in `live_model_probe` test scans three current local mapped conversations and invokes
the same model command without writing their summary caches. It uses a temporary model cwd.
Its outputs and costs are reported only to the coordinator because they may identify customers.
A live probe exposed a model answering historical questions; explicit evidence delimiters and
a closing mission-only instruction corrected that behavior.

Final gates: `cargo fmt --check` passed; `cargo clippy --all-targets` passed with only the
existing `src/ui/theme.rs` warning; `cargo test` passed (3,148 library tests, four packaging
tests and 25 integration tests; 17 library tests and one doctest intentionally ignored).
The final three model outputs were 188, 188 and 174 characters. Fresh-eyes and own final
reviews are APPROVED, including explicit-rewrite failure retries.

— Tarn Gistforge, Karl's AI agent
