# Mission summaries

2026-11-18 · myr-96y9

The mission describes the conversation's responsibility above the current-step status. It
remains visible when Status is collapsed. Its age uses minutes, hours or days; these captures show a four-day-old mission.
The age and rewrite button remain separate from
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

Mutation checks both failed as expected: removing the real Envoy relay-prefix filter
counted 802 automated characters as human scope, and changing the scope threshold from
400 to 401 broke the exact-boundary due assertion. Both mutations were restored before the final gates.

The opt-in `live_model_probe` test scans three current local mapped conversations and invokes
the same model command without writing their summary caches. It uses a temporary model cwd.
Its outputs and costs are reported only to the coordinator because they may identify customers.
A live probe exposed a model answering historical questions; explicit evidence delimiters and
a closing mission-only instruction corrected that behavior.

Rework regressions (REWORK-1):

1. Mission evidence uses verified transcript mappings. Same-kickoff A→B→A switches
   preserve the stored mission and retry timing. The fix-in-place changes below supersede
   the shorter-B incorporation policy and stale-mission visibility.
   Tests: `path_flips_with_same_kickoff_keep_mission_and_do_not_bill_again` and
   `mission_does_not_use_the_status_only_transcript`.
2. Mission state lives in `<handle>.mission.json` with `<handle>.mission.lock`, separate
   from status files. Test: `legacy_status_writer_cannot_touch_the_mission_file` verifies
   byte-for-byte preservation and round-trip loading.
3. Traffic filtering references the real Envoy relay and inspector prefixes and recognises
   `Coordinator (Name):` lines. Test:
   `real_relay_and_inspector_prefixes_never_count_as_human_scope` includes a human-prose control.
4. Risen evidence ignores messages before the rising timestamp. Test:
   `adopted_old_mission_does_not_rewrite_for_pre_rising_history` uses 17 long historical messages
   and an adopted mission older than an hour.
5. Dispatch detection checks the first 200 characters, including Claude's wrapper; the
   re-dispatch counter-reset block is removed. Test:
   `wrapped_claude_dispatch_is_not_scope_but_later_human_words_are`.
6. An attempt consumes only a rewrite request present in its prepared state. Test:
   `rewrite_request_between_prepare_and_attempt_is_preserved`.
7. Ages reuse the existing `format_ago` helper; `age_stamp_uses_minutes_hours_and_days`
   checks minutes, hours and days. All twelve screenshots were recaptured and inspected.
8. `sanitize` is private. The scanner calls the existing transcript parser's extracted
   `said_record` helper directly, avoiding per-line reserialization and reparsing; the
   Claude/Codex and mixed-block regressions cover this path.

The generation prompt is unchanged by rework; no additional real-model probe was run.

Rework gates: `cargo fmt --check` passed; `cargo clippy --all-targets` passed with only
its pre-existing `src/ui/theme.rs` warning; `cargo test` passed (3,156 library tests,
four packaging tests and 25 integration tests; 17 library tests and one doctest ignored).
Fresh-eyes review and own final review are APPROVED. The deletion-only simplify pass
removed the redundant dispatch-reset path, repeated trim and parser round trip.

Fix-in-place follow-up:

- `State::current` hides a mission whose written basis differs from current evidence in the
  app and MCP fallback. A new basis bypasses an earlier failure; `attempted_basis` ensures
  a failed attempt on that new basis still backs off. Test:
  `new_task_hides_previous_mission_and_bypasses_old_failure_once`, including Service/AgentView.
- A path change restores only `incorporated.min(human_chars)`, allowing a new 400-character
  redirect to count after a clear/resume. Test:
  `redirect_after_session_change_counts_from_the_new_transcript`.
- Traffic recognition accepts coordinator names with or without parentheses within 80
  characters and strips a leading pasted-content opening tag. Test:
  `bare_coordinator_and_pasted_relay_are_not_human_scope`, with a human-prose control.

Follow-up gates: `cargo fmt --check` PASS; `cargo clippy --all-targets` PASS with only
the known theme warning; `cargo test` PASS (3159 library, four packaging, 25 integration;
17 library tests and one doctest ignored). Own final diff review APPROVED.

The valid-mission renderer and fixture output are unchanged; the existing screenshots remain
representative. No model prompt change or additional model call.

— Tarn Gistforge, Karl's AI agent
