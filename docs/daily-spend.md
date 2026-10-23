# Daily token spend (myr-nhw5)

The gold pile beside the King, to the right of his right-hand torch shows **today's output tokens**, across every Claude
and Codex session under this user's transcript roots, including unattended sessions,
subagents, resumed sessions, and archived Codex rollouts. It starts automatically:
`just install`, then quit and reopen Stronghold. Hover for a quick breakdown; click
for the treasury dashboard. The number is not money. Cache reads dominate raw token totals,
so they are shown separately instead of driving the pile's size.

The pile has four growing sizes: under 10,000, under 100,000, under 1,000,000, and
1,000,000+ output tokens. Zero uses a dim coin. The treasury dashboard (myr-oex9)
shows Today and All time cards, each with output
and full token totals. Numbers use uppercase K/M/B with up to two decimal places
(for example `2.72M`); hover reveals exact counts. All time sums the persisted days
and says when the recorded history began. This is available history, not a claim
about usage before the first surviving transcript.

The daily chart covers the last 14 local calendar days, including empty days, with
Claude/Codex stacked bars. Switch between output and all tokens (including cache reads),
hover for exact counts, or click a bar to inspect that day. The Today / All time
selector changes the four token-kind counters, provider shares, models, and top eight
dwarves/sessions. Rankings follow the chart's selected metric. Every model is included;
hover a row for its exact four-way breakdown. Session identities remain visible when
no terminal is mapped; known dwarf names are saved for later visits. Derived all-time
aggregates are cached per worker snapshot, and opening the dashboard never reads transcripts.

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
Once caught up it checks every three seconds. Finished files only need a metadata
check; unchanged files are not opened. Subsequent launches seek directly to cached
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

`cargo run --example token_spend -- --shot /tmp/treasury.png` previews the dashboard
with synthetic history; `--light` and `--empty` cover both themes and a fresh install.
Dashboard tests cover K/M/B rounding boundaries, all-time aggregation, calendar gaps,
metric/period clicks, and updating totals when a new snapshot arrives.

Fresh increases in today's output refill a reservoir that pours pixel coins onto
the pile (myr-rv05). Each 1,000 output tokens adds one second of pouring, with a
0.4-second minimum and at most 12 seconds queued. Further increases extend the
stream without restarting airborne coins; after the reservoir drains, the last
coins finish landing. Emission and particle lifetime bound the number in flight.
Startup/backfill, returning to the hold, day changes and decreases establish a
baseline without a shower. Reduce Motion clears the reservoir and coins. The poll interval
is three seconds after a scan finishes; usage appears only after Claude/Codex writes
its usage record, so this is not a live count of streamed text. No agents or provider
APIs are queried. `cargo run --example farm -- --dwarves 2 --spend-output 300000
--gold-rain --shot /tmp/gold-rain.png` previews the effect with synthetic increments.
