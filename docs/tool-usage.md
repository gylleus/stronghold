# Tool usage in the Ledger

Open **Ledger → Tool usage**. Select **24h**, **7d**, or **30d**, search by tool
name, or select **No calls only**. Expand a tool for calls/errors by dwarf,
repository totals, and the known dwarves with no recorded calls in that window.
Counts refresh every ten seconds while the view is open. The read-only
`tool_usage {"days":7}` MCP tool returns the same counts, with stable caller IDs.
The query itself is recorded after its snapshot is returned.

Run `just install` from the main checkout and reopen Stronghold. Existing MCP
processes still run the old binary: restart/reconnect the dwarves' Stronghold MCP
sessions to begin recording. There is no historical backfill and no hook setup.

## Coverage and interpretation

| Source | Coverage |
| --- | --- |
| Stronghold MCP | Every dispatched `tools/call` that returns, including tool errors, unknown names, invalid arguments, aliases and restricted helper calls |
| Ledger/basic-memory MCP | Not counted by this feature |
| `slackmsg`, `slack-sub`, other CLI commands | Not counted |
| Skills | Not counted |

Names come from the server's full registered catalog, so unused tools are visible.
Legacy aliases count under their canonical names. Invalid/unknown names use fixed
labels rather than storing arbitrary request text. Restricted-role tools may show
zero because most dwarves cannot use them. A zero means **no recorded calls**, not
proof that a dwarf has never used the tool. The UI explicitly flags a window that
predates recording or includes trimmed history.

Caller identity comes from the MCP process's Orca terminal handle, falling back
to pane/task identity, then an explicit unattributed bucket. The UI resolves
terminal handles against the current clan; departed callers retain their IDs.
Subagents sharing one terminal are attributed to that terminal together.
The no-call roster combines current dwarves with callers in retained history;
it cannot enumerate departed dwarves that never made a recorded call. Repository
metadata is the Git common checkout path (shared by linked worktrees), falling
back to the MCP process's working directory. Counts are for all repositories.
Calls from older binaries, a process killed during dispatch, or failed journal
writes are not captured. Write failures are logged on stderr and do not change
the tool's result. Corrupt/unreadable journals show an error instead of zero.

## Storage

`<Stronghold data directory>/tool-usage/` contains UTC-day JSONL shards with just
`tool`, `dwarf`, `repo`, `at_ms` (request start), and `ok`. No arguments, results,
error messages, prompts, or transcript text are stored. Files are created with
0600 permissions. A separate OS file lock serializes independent MCP processes
and readers. Size rotation uses atomic replacement under that lock.

On writes, shards older than the current UTC day minus 30 are removed. A shard
is capped at 2 MiB and retains its newest half when full. Thus at most 31 daily
shards / 62 MiB plus small markers remain, enough for an exact rolling 30-day
window at normal volumes. Rotation leaves a marker so clipped counts cannot
appear complete. Expired shards are excluded from reads even before the next
write removes them. UI reads and aggregation run on refresh, not on every frame;
disk reads run off the UI thread.

## Broader capture investigation

The existing `src/traffic/ledger.rs` watcher parses Claude `tool_use` blocks and
Codex `item_completed/McpToolCall` records. It deliberately starts at the end of
mapped transcripts and only emits fresh animations; its offsets/deduplication
state are not durable and it does not pair all results. Reusing these animations
as counts would silently miss calls while Stronghold is closed and on restart.
`src/codex/history.rs` also parses `function_call`/`custom_tool_call` and their
outputs. A future importer could use those readers with persistent file offsets,
call-ID deduplication, result pairing and explicit unknown outcomes. Stronghold
calls must be excluded from that importer to avoid double counting this journal.

Claude PostToolUse/PostToolUseFailure hooks could collect execution outcomes;
Codex hook compatibility would need verification for the installed version.
Hooks also miss disabled-hook/restricted sessions (the repo explicitly disables
Codex hooks in `src/codex/mod.rs`). No global hooks were installed or modified.
The cheapest reliable initial scope is the Stronghold server boundary. Broad
coverage is a separate follow-up, not a reason to report unobserved Ledger/CLI
or skill usage as zero. CLI detection would require parsing shell invocations
(and handle scripts, wrappers and subprocesses); reading a skill file is not a
reliable skill execution signal.

## Validation and headless captures

`cargo test tool_usage --lib` exercises time boundaries, counts/errors, zero-call
catalog entries, concurrent writers, rotation, retention, privacy, MCP dispatch
(including restricted helpers) and UI window/filter interaction.

`cargo run --example tool_usage -- docs/assets/tests/tool-usage` renders the real
Ledger modal with synthetic metadata through `examples/support/headless.rs`.
It uses an offscreen wgpu device with no window or browser. Outputs: `desktop.png`,
`narrow.png`, `empty.png`. No live tool data is used in the screenshots.

A scratch-directory smoke test against the compiled `stronghold mcp` binary ran
four concurrent processes with ten queries each: all 40 calls were retained,
including 20 invalid-window errors, with four caller identities and the canonical
main-checkout repository path. The JSONL contained only the five metadata fields,
excluded a sentinel argument, and had 0600 permissions.

Implemented for myr-kuwd, 2026-12-07 — Ragna Tallyhorn, Karl's AI agent.
