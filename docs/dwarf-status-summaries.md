# Dwarf progress summaries

Investigation and implementation, 2026-10-29, myr-j460, Codex /root.

## Findings

- **Claude Code 2.1.312:** AI-generated session titles exist (`ai-title` / `aiTitle`
  records observed in local JSONL). They name a session rather than explain its
  current step. Older `summary` records are not a reliable continuously maintained
  progress feed; none appeared in the 15 recent transcripts sampled. The genuine
  [away recap](https://code.claude.com/docs/en/interactive-mode#session-recap)
  is capped at 400 characters and generated after an unfocused session has been
  quiet for three minutes, with additional turn-count restrictions. There is no
  documented exported recap field. The
  [statusline](https://code.claude.com/docs/en/statusline) provides session/model,
  usage and cost metadata; its progress `label` belongs to subagent task rows.
  [Hooks](https://code.claude.com/docs/en/hooks) provide events, transcript paths,
  Stop's last assistant message, Notification text, and PostToolUse inputs/results,
  rather than a top-level current/waiting/next summary.
- **Codex CLI 0.162.1:** local `state_5.sqlite` has title, name and preview fields;
  rollout JSONL contains messages and compaction records. The
  [App Server](https://learn.chatgpt.com/docs/app-server) exposes thread metadata and
  activity status. Neither the inspected local schema nor the documented protocol
  supplies a dependable ongoing progress summary. Compaction is context management,
  not an externally consumable progress feed; hidden reasoning is not an input.
- **Orca:** `orca --help`, `worktree current --json`, and `terminal list --json`
  show display names, manually set comments, workspace status, terminal titles and
  raw terminal previews. `worktree set` changes these metadata fields; it does not
  generate a current-step summary. Live previews can contain redraw noise.
- **Stronghold:** `Node.preview` starts as Orca's raw preview and is overlaid with
  waiting/report/finish text. Inspector dossiers already collect bounded screen,
  recent public transcript turns and reports, but are evidence packets, not stored
  summaries. The new worker reuses the Inspector's public-turn reader, without
  starting an Inspector pass or doing PR lookups.

## Behavior

The default is a small Haiku call for working, live, unparked dwarves. Each call
gets at most 4,000 screen characters, 6,000 recent public-conversation characters,
and the dwarf's last report. Inputs are untrusted evidence; the model has no tools,
MCP servers or hooks and cannot act. It runs in its own directory with Orca identity
removed, no persisted Claude session, one turn, a 35-second deadline, and a $0.02
budget ceiling. Claude login is reused. If it fails, the previous summary remains.

The service launches at most four candidates per minute, one at a time, with a
five-minute cooldown per dwarf (including failures). A persistent hash over the
normalized screen, conversation and report prevents repeated model calls. Spinner
and status chrome are filtered before hashing. Idle, parked and dead dwarves never
trigger model summarisation. Existing reports and clearly labeled last-message
excerpts provide free bootstrap content for resting dwarves. If neither is available,
an activity placeholder names the dwarf and its state and explicitly says that no
progress update is available yet. It does not invent a current task or next step.

`set_status {"summary":"Current step; waiting on …\nNext: …"}` quietly overrides
automatic text for 15 minutes. An empty string clears the override immediately.
Only the caller's Orca identity is used; there is no target-agent parameter. The
per-terminal cache is locked and atomically replaced, so an in-flight model result
cannot overwrite a newer override. The playbook asks dwarves to call it at milestones.

The tooltip, details and chat pane display the summary, its source and
“updated N min ago”. In the chat pane, ▾/▸ collapses or expands the summary;
the collapsed header keeps its age and source visible. The choice is global across
dwarves and saved between launches, defaulting to expanded. Tooltip and details
remain fully expanded. `get_agent` and `list_agents` expose `status_summary` with
`text`, `updated_at_ms` (Unix milliseconds) and `source`. Offline MCP reads cached
summaries too. Cache files live under Stronghold's data directory in
`status-summaries/`. The timestamp stays fixed when an unchanged summary is read.

## Validation

Unit coverage exercises chrome/hash behavior, persisted cooldown, override
precedence/expiry/clearing, identity and input validation, tool isolation, idle
eligibility, Unicode bounds, and MCP exposure. The isolated Haiku smoke probe
reported $0.0002165 and correctly summarized the rebase/CI/Ankra example.
