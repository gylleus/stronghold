# Daily token spend (myr-nhw5)

The gold pile beside the King, to the right of his right-hand torch shows **today's output tokens**, across every Claude
and Codex session under this user's transcript roots, including unattended sessions,
subagents, resumed sessions, and archived Codex rollouts. It starts automatically:
`just install`, then quit and reopen Stronghold. Hover for the breakdown; click for a
scrollable window. The number is not money. Cache reads dominate raw token totals,
so they are shown separately instead of driving the pile's size.

The pile has four growing sizes: under 10,000, under 100,000, under 1,000,000, and
1,000,000+ output tokens. Zero uses a dim coin. The popup shows exact input, output,
cache read and cache write counts, provider and model breakdowns, the top eight
dwarves/sessions ranked by output, and seven previous recorded days. Session identities
remain visible when no terminal is mapped; known dwarf names are saved for later visits.

## Accounting decisions

- Bucket each record's timestamp in the machine's local timezone, including DST.
  History keeps its assigned date if the machine later changes timezone. There is no
  midnight reset job: the view selects the current local date on every frame.
- Claude: count assistant `message.usage` once per `message.id` globally, across
  files and restarts. Ignore synthetic messages. Use the transcript's `sessionId`,
  with a distinct identity for each `agent-…` subagent file. Copied messages belong
  to their original session when the copy preserves `sessionId`; otherwise first
  observation owns attribution, but the machine total is still deduplicated.
- Codex: take differences of `info.total_token_usage`, then split inclusive input
  into uncached input, cache read and cache write. Output already includes reasoning;
  never add reasoning a second time or sum `last_token_usage`. Attribute the delta
  to that event's timestamp and the latest preceding `turn_context.model`.
- Repeated cumulative totals add nothing. A decrease of cumulative input or output
  starts a new counter epoch. A first total without earlier history is credited at
  its recorded timestamp; unavailable earlier turn timestamps cannot be reconstructed.
- A Codex fork's copied events before its `session_meta` creation timestamp establish
  its baseline but contribute no spend; the original transcript credits them. This
  works even when the fork is scanned before the parent. Across resumed, copied or
  archived files, identical timestamp/cumulative-counter records share a SHA-256
  identity independent of file/session name. This assumes independent events do not
  have both identical timestamps and all identical counters. A fork that omits its
  inherited counter prefix cannot reliably separate inherited usage from fresh usage.
- The provider split names the transcript producers (Claude / Codex), not inferred
  billing accounts or API vendors behind a configured proxy. Missing models say
  `unknown`. Terminal-to-session labels retain the existing mapper's accuracy limits.

## Storage and cost

`src/spend` owns a dedicated worker independent of the on-screen clan. It scans
`$CLAUDE_CONFIG_DIR/projects` (default `~/.claude/projects`) and `$CODEX_HOME/{sessions,archived_sessions}`
(default `~/.codex`), including nested subagent files. No transcript reads, checkpoint
loads, or directory walks happen on the UI thread. Existing per-terminal usage trackers
continue to supply the terminal details; the gold pile is the separate global ledger.

The first scan backfills all available history in chunks: approximately 4 MiB per file
and 32 MiB per batch (finishing the current line). Newest modified files come first.
A busy scanner yields between batches and publishes partial totals marked as scanning.
Once caught up it checks every ten seconds. Subsequent launches seek directly to cached
offsets and continue cumulative baselines. Partial last lines wait for completion.
Shrunk or same-size rewritten files replay from the start with global dedupe; historical
spend is never subtracted just because a transcript is deleted or truncated.

`<Stronghold data dir>/daily-spend.json` contains versioned daily aggregates, agent
labels, dedupe identities, file offsets and Codex baselines. It honors
`STRONGHOLD_DATA_DIR`. A flushed, synced temporary checkpoint is renamed atomically;
only one process can hold its OS file lock. On interruption the last complete checkpoint
is replay-safe. Read/save errors appear in the popup; a corrupt or unknown-version
checkpoint is preserved and reported rather than silently replacing saved history.

Only locally available transcript usage can be counted. Removed source history before
the first scan, sessions on other machines/accounts, and sessions using nonstandard roots
outside those configured directories are unavailable. Keep the checkpoint to retain
history after source cleanup. It stores no message bodies. This is token accounting,
not an API invoice or a dollar estimate.

## Validation

`cargo test spend:: --lib` covers local midnight and DST, Claude cross-file/restart
identity, Codex midnight/model deltas, cache splitting, reset counters, forks scanned
before parents, resumed copies, subagents, partial writes, truncation and corrupt
checkpoints. `cargo run --example farm -- --spend-output 1500000 --shot /tmp/gold.png`
previews a populated pile using synthetic usage and the existing hold screenshot harness.

The pile has its own reserved alcove beside the throne (myr-0xs4); its former
Treasury placement could be covered by review dwarves. Review dwarves
and the Ledger cannot occupy it; narrow layouts make room for the whole royal chamber.
