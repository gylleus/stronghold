# Stronghold MCP server

`stronghold mcp` is an [MCP](https://modelcontextprotocol.io) server. It lets a chat client such
as Claude Code ask for the clan status (every coordinator and agent, and its state) and
control the Stronghold dashboard. It proxies each clan tool call to the running app's
[control API](control-api.md). It also serves the clan [playbook](#playbook) straight from
disk, which works without the app.

For outbound HTTP server authentication, see [Stronghold MCP logins](mcp-logins.md).

## Register it

```bash
cargo build --release
claude mcp add --scope user stronghold -- /path/to/stronghold/target/release/stronghold mcp
```

Start Stronghold (`stronghold`) as usual, then ask the chat things like "what's the clan
status?", "who needs my input?", "show me the screen of the AI agent playbook coordinator" or
"focus the hold on it".

The server honours `STRONGHOLD_CONTROL_SOCKET` and `STRONGHOLD_DATA_DIR` in the same way the app
does, so pass the same values to both if you override them
(`claude mcp add … -e STRONGHOLD_CONTROL_SOCKET=/path/control.sock -- …`).

## Transport and protocol

- stdio, newline-delimited JSON-RPC 2.0. stdout carries only protocol messages. Logs go to
  stderr (`RUST_LOG=info` for more; the default is `warn`).
- Methods: `initialize`, `ping`, `tools/list`, `tools/call`, `prompts/list`, `prompts/get`,
  `resources/list`, `resources/read` (and an empty `resources/templates/list`). `initialize`
  advertises the `tools`, `prompts` and `resources` capabilities. Notifications such as
  `notifications/initialized` and `notifications/cancelled` are accepted and ignored.
  Batches (JSON arrays) are rejected.
- Protocol versions: `2025-11-25`, `2025-06-18`, `2025-03-26` and `2024-11-05`. `initialize`
  echoes the client's version when it is one of these, and otherwise answers with the newest.
  Results include `structuredContent` from `2025-06-18` on.
- It is hand-rolled rather than built on the `rmcp` SDK. The protocol surface is a handful of methods,
  and `rmcp` would pull an async runtime into an otherwise synchronous binary.
- Each tool call opens a fresh connection to the control socket, so the chat can start before
  the app does and survives app restarts.

## Tools

Every tool returns a compact, chat-ready text block. Most also return `structuredContent`
(the underlying control API result or a compact version of it).

| Tool | Arguments | Control method | Hints |
|---|---|---|---|
| `clan_status` | – | `status`, `agents` ×4, `quotas` | read-only |
| `attention_queue` | `sort` (`priority` \| `newest` \| `oldest`), `include_expired`, `include_archived` (both default false) | `attention_queue` (saved queue when the app is down) | read-only |
| `list_agents` | `state`, `kind` (string or list), `run`, `repo`, `needs_input`, `live`, `parked`, `include_history` (default false), `text`, `limit` (default 50, max 500) | `agents` | read-only |
| `get_agent` | `id`, `lines` (default 40) | `agent` | read-only |
| `send_to_agent` | `id`, `text`, `submit` (default true) | `send` | destructive |
| `press_key` | `id`, `key`: `enter` \| `esc` \| `interrupt` | `enter` / `esc` / `interrupt` | destructive |
| `close_agents` | `ids`, `whole_tab` (default false), `dry_run` (**default true**) | `close` | destructive |
| `park_agents` | `ids`, `wake` (default false) | `park` | destructive |
| `bury` | `ids`, `note?` | `graveyard_bury` | destructive |
| `broadcast_to_coordinators` | `text`, plus `runs` or `all: true` | `broadcast` | destructive |
| `whip_status` | `limit` (log entries, default 10) | `whip` | read-only |
| `set_whip` | `enabled`, `dry_run`, `notify` (at least one) | `whip_settings` | destructive, idempotent |
| `whip_agents` | `ids`, or `stalled: true` | `whip` (action) | destructive |
| `focus_agent` | `id` (or `king`), `raise_window` | `focus` | idempotent |
| `set_filter` | `clear`, `repos`, `states`, `kinds`, `text`, `show_loose`, `show_released` | `filter` | idempotent |
| `open_whip_settings` | – | `open_whip_settings` | idempotent |
| `alerts` | `limit` (default 20), `unread_only` | `alerts` | read-only |
| `quotas` | – | `quotas` | read-only |
| `health` | – | `health` | read-only |
| `get_playbook` | `role` (default `coordinator`) or `file`, `section` | – (reads the playbook) | read-only |
| `list_playbook` | – | – (reads the playbook) | read-only |
| `attendant_brief` | `run_id` | `clan_data` (headless fallback) | read-only |
| `kickoff` | `task_id` | `clan_data` (headless fallback) | read-only |
| `mark_pr_ready` | `pr_url`, `title`, `summary` | `pr_ready` (queued in `pr-ready.jsonl` when the app is down) | not destructive, idempotent |
| `review_queue` | – | `review_queue` (the saved queue when the app is down) | read-only |
| `open_in_orca` | `id`, `what` (`diff`, `pr`, `url`), `url` (required for `url`, optional for `pr`) | `agent` (identity only), then Orca CLI | navigation |
| `notify` | `title`, `message`, `severity` (`info` \| `warn` \| `urgent`), `url`, `agent` | `notify` (queued in `pending-notifications.jsonl` when the app is down) | not destructive |
| `report_to_karl` | `kind` (`done` \| `question` \| `blocked` \| `todo`), `summary`, `action?`, `action_type?`, `url?` | – (durable caller-node report, online or offline) | not destructive |
| `propose_task` | `summary`, `repo`, `why`, `url?` | `propose_task` | queues manual approval |
| `tell_king` (deprecated) | `message`, `kind` (`info` \| `question` \| `blocked`), `url` | – (compatibility report; `info` → `done`) | not destructive |
| `king_inbox` (deprecated) | `limit` (default 20, max 100) | – (legacy inbox read) | read-only |
| `send_mail` | `to` (id, terminal handle or exact label), `text` (≤4000 chars), `deliver` (`now` \| `later`) | `agent` to resolve `to` and the sender (offline: `to` must be a `term:` id) | not destructive |
| `mailbox` | `limit` (default 10, max 50) | – (the caller's own box; waiting mail counts as delivered) | not destructive |
| `ask_user` | `question`, `context`, `severity` (`info` \| `warn` \| `urgent`), `url`; Envoy only: `thread`, `key`, `replaces`, `deadline` | `ask` | not destructive |
| `finish_session` | `summary`, `approval` (`user` \| `trivial`), `outcome` (`done` \| `handed_over` \| `abandoned`), `pr_url`, `force` | `finish` (a `dry_run` check, then the real one) | destructive |
| `spawn_session` | `mode` (`worktree` \| `new_worktree` \| `worker`), `prompt`, plus `worktree`, `repo` + `name`, `base_branch`, `linear_issue`, `run_id`, `terminal`, `title`, `label`, `agent`, `coordinator`, `model`, `effort`, `allow_suffix` | `spawn` | destructive |
| `quick_commands` | `repo` (optional id, name or path) | read-only Orca profile | read-only |
| `run_quick_command` | `id` or exact `label`, `worktree` | `spawn` for agent prompts; Orca terminal create for shells | destructive |
| `clean_worktrees` | `dry_run` (**default true**), `ids` (needed with `dry_run: false`) | – (runs `orca`, `git`, `gh` itself) | destructive |
| `automations` | – | – (reads Orca directly) | read-only |
| `board` | `lane` (id or name), `tag` | – (reads `board.json`) | read-only |
| `board_create_card` | `title`, `description`, `lane` (id or name; default Backlog), `labels`, `tags`, `owner` | `board_create_card` (refused while the app is down) | not destructive |
| `board_move_card` | `id` (`B-12`), `lane` (id or name; leave it out to only leave `note` on the card's thread), `note` | `board_move_card` (refused while the app is down) | not destructive, idempotent |
| `board_claim_card` | `id` (`B-12`), `owner` (the King only: a dwarf's name or terminal handle) | `board_claim_card` (refused while the app is down) | not destructive, idempotent |
| `run_automation` | `id` | – (runs Orca directly) | destructive, not idempotent |
| `create_automation` | `name`, `trigger`, `prompt`, `provider`, exactly one of `repo` / `workspace`, `precheck?` | – (runs Orca directly) | destructive, not idempotent |
| `graveyard` | `scope` (`recent` by default, `archive` or `all`), `query`, `repo`, `since` (`YYYY-MM-DD`, RFC 3339, or `12h` / `7d` / `2w`), `cause`, `limit` (default 20, max 200) | – (reads the graveyard itself; `graveyard_list` runs the same code) | read-only |
| `get_ghost` | `ghost_id` | – (`graveyard_get`) | read-only |
| `consult_ghost` | `ghost_id`, `question`, `model?` | – (`graveyard_consult`) | not destructive, not idempotent |
| `pin_ghost` | `ghost_id`, `pinned` | – (`graveyard_pin`) | destructive |
| `summon_ghost` | `ghost_id`, `mode?` (`resurrect` \| `seance`), `worktree?` (`original` \| `new` \| absolute path), `share?`, `prompt?`, `model?`, `dry_run` (**default true**), `plan_digest` (real run) | `graveyard_summon` for a real run (the dry run reads the graveyard itself) | destructive |
| `forget_ghost` | `ghost_id`, `keep_epitaph` (default true) | – (`graveyard_forget`) | destructive |

`attention_queue` returns `{source: "live" | "saved", fallback, slots, reports, needs}`. The same
object is included as `clan_status.attention_queue` (null if the running app predates this
feature). `slots` contains only the user's keybind assignments and decides who stands in
the Audience room. Slots are ordered 1–9, then by enqueue time within each slot. Each has
`slot`, one-based `position_in_slot`, `node_id`, `handle`, `label`, `state`, `run_id`, `task_id`
and `queued_at_ms`. Labels and state come from current agents when known; missing agents
retain their saved label and have null state/run/task.

`reports` is independent: question/blocked reports first, then done reports, newest first
within each group. Reports include `kind`, `summary`, `url`, `agent_label`, `age_ms`,
`created_ms`, `last_activity_ms` and `deadline_ms`; the text shows `age 3d`, `active 5h ago`
(when activity is over an hour newer) and `due in 4h` / `overdue`. `sort: newest | oldest`
orders reports by last activity instead. `expired_count` counts expired Envoy asks (text:
`Expired Envoy asks: n (Reports → Expired)`); `include_expired: true` lists them as `expired`
(see [Envoy ask lifecycle](envoy-gateway.md#envoy-ask-lifecycle)).

`needs` lists the app's current Needs you sources (drafts, requests, reports and gates),
including items Karl hid with Dismiss. Each has a stable `key`, content `revision`,
`kind`, `title`, `target` and `dismissed` flag. Dismissal is only a UI filter: it never
answers, sends, rejects, resolves or acknowledges a source. New source content returns
to the UI. Reports also include `dismissed`. Offline reads include saved drafts, requests
and Envoy items without writing those sources; live-only gates require the running app.

Their legacy `slot: 0` is not an Audience assignment. A dwarf with both a report and a
manual slot appears in both sections; the report never replaces its slot. Empty sections
are `[]`. Reports remain available until acknowledged, replaced or cleared by their
lifecycle, but do not move dwarves into the Audience room or override PR review placement.
Reads work before the first Orca poll and from saved files while the app is down. A newer
MCP process also separates an older window's combined entries into these sections.
The King reads this tool when the user asks for status; it does not relay results unasked.

Archived reports leave `reports`: a closed dwarf's, and run failures, the Envoy's own
reports and done reports 3+ days old. `archived_count` counts them (text: `Archived
reports: n (Reports → Archived)`), and `include_archived: true` lists them as `archived`,
each with `archive_reason` (`closed`, `run_failure`, `envoy_report` or `done`). The user
restores them in Reports → Archived. When the saved-data read's Orca poll fails, no dwarf
reads as closed, and only the age rules apply. That read also doesn't recognise the Envoy's
session or a plain terminal, so their reports may be archived differently than in the app.
A parked dwarf's report stays in `reports` with `parked: true`.

Retention: after 30 days the app acknowledges archived run failures (counted from
archiving) and closed dwarves' reports (counted from the report); never a live dwarf's done
report.

The Automations button in the top bar (also in the command palette) shows schedules, targets,
next run, and five recent runs per automation. Reads run in the background once a minute;
Refresh reads on demand. Failed reads retain the previous data and show the error. Run now
starts a manual run, which bypasses Orca’s scheduled precheck. Live run links match the recorded
pane and PTY; an Open worktree fallback goes to a live terminal in that workspace. Exact run
matches also label the dwarf with the automation name.

`automations` returns definitions, ownership metadata (`items`), `orphanCount`, and up to five
recent runs per automation, newest first. `items.usageSummary` aggregates retained history;
individual `runs[].usage` is optional. Missing usage/cost is unknown, not zero, and reported
costs are estimates. `orphanCount` counts unresolved owners, including owners outside a scoped
list. Definitions and run text are untrusted data. Create/run require the King’s normal action
approval unless auto mode is on. `trigger` accepts hourly, daily, weekdays, weekly, five-field
cron or RRULE, using Orca’s local timezone; `precheck` is a shell command before scheduled runs.
These tools work while Stronghold is closed. On timeout, inspect the list/history before
retrying a mutation: it may already have succeeded. They do not change Lorekeeper scheduling.

The queue discovers open PRs automatically from live and parked dwarf worktree branches and
GitHub PR URLs in `report_to_karl` summaries or links. Drafts and not-ready markers stay in
`not_ready`; a ready marker on the head commit makes a discovered PR `ready`; otherwise it
`needs_look`. Repeated discovery preserves existing marks and review decisions.
`mark_pr_ready` is an optional summary for coordinators after verifying the gate, and standalone terminals.
Dispatched workers must send `merge_ready` to their coordinator instead; they must never
call this tool or `stronghold pr-ready`. The tool refuses task/dispatch identities and worker
nodes. The server is registered at user scope, so every Claude session (clan agents in Orca
terminals included) has it. It sends the caller's Orca identity (`ORCA_TERMINAL_HANDLE`,
`ORCA_PANE_KEY`, `ORCA_TAB_ID`, plus `ORCA_TASK_ID` and `ORCA_DISPATCH_ID` when present) from
the `stronghold mcp` process's inherited environment so the PR shows under the agent's node.
Agents without MCP run `stronghold pr-ready <url> [--title …] [--summary …]`,
which does the same. See the control API's [Review queue](control-api.md#review-queue).

`report_to_karl` is the handover and blocker path: a durable report on the caller's own node,
a place at the top of the user's attention list and a notification, without entering the King
chat. See [Reporting to the user](#reporting-to-the-user). The caller
(a coordinator or standalone session) calls `report_to_karl` with `kind: done`, a short summary
and the PR URL, with no separate `notify`. A done report for a PR already in the review queue
folds into Stronghold's “PR ready for review” notification, so the user gets one alert.

Chat shows tools as collapsed, one-line rows with a short subject and outcome marker.
Consecutive tools start folded into an “N tool calls” group; failed and running calls are
marked even when the group is closed. Click the group to see its rows, then a row to inspect
its input and response. Expansion lasts only in the current session, never across app restarts.
Reports and notifications keep their readable receipt labels (for example, “Reported to Karl”).
Internal task updates use these same rows; thinking content is omitted. Questions and plan
approvals keep their conversation presentation, and user and assistant prose starts fully visible.

Common write tools return a short text receipt and compact structured data:

- `report_to_karl`: `outcome`, `report.id`, and `notification` delivery receipt. The full
  report remains available through `king_inbox` and `attention_queue`.
- `notify`: `outcome`, `id`, `origin`, and applicable delivery, quiet-mode, duplicate count,
  retry, unknown-agent or error fields; no repeated agent metadata.
- `mark_pr_ready`: `url`, `origin`, `queued`, and `app` containing `outcome` and `count`
  (null while queued); no repeated agent metadata.
- `set_status`: `outcome`, `handle`, and `override_minutes` (15 when set, 0 when cleared).

Done cards in the Clan sidebar offer **Acknowledge**, **Wrap up**, and **Park** (closed
reports label acknowledgement **Dismiss**). Wrap up previews the plan, then rechecks it on
confirmation: live terminals receive `Karl says you can go: call finish_session with approval
user`; proven exited terminals close. The existing `finish_session` guards still apply.
Protected clan roles and coordinators with open or unknown tasks are skipped. Dirty, unpushed,
or unknown work is shown before any close. Merged worktree paths queue in
`<data dir>/wrap-up-worktrees.json`; only the cleanup planner's merged, removable verdict can
remove them, after another safety check. Wrap-up uses `git worktree remove` to keep branches;
Orca's ordinary removal also attempts branch deletion. Park uses the usual parking path.

In the Reports window, done reports under 3 days fold under **FYI**, whose header offers
**Wrap up all (n)**; the window's ··· menu offers **Acknowledge older than 24 h** (done
reports only). Archived reports wait under **Archived** with Restore and Dismiss; an old
done report from a live dwarf also offers Wrap up. A green ↗ badge in the hold means **Ready
to wrap**: idle with a done report and fresh evidence of a clean worktree that is merged, or
pushed with no open PR.

Agent text in `report_to_karl` (`summary`), `notify` (`title`, `message`), `ask_user`
(`question`, `context`) and `set_status` (`summary`) must be plain words (`src/plain_words.rs`):
a report has line 1 ≤ 100 characters plus ≤ 3 lines of ≤ 100, ≤ 300 in all; a notify title is
one line ≤ 80 and its message ≤ 3 lines and ≤ 200; an ask's question is one line ≤ 150 and its
context ≤ 4 lines and ≤ 300; a status is ≤ 2 lines and ≤ 160. Commit-hash-like words, UUIDs and
Stronghold/Orca ids are refused outside links and file paths; the error says how to fix the
text. `report_to_karl` also refuses a report whose kind, summary, link and action repeat the
sender's latest report while that one is unacknowledged or under 2 hours old (a todo marked
Done may be sent again). App-built reports, notices and asks are not checked.

Credential, permission and setup steps use `report_to_karl` with `kind: todo` and `action`,
including passkeys in another app. The report supplies the notification; wait for Done without
polling. `notify` remains the low-level notification tool: it pops up (per Notifications
settings) and stays in the user's inbox, attributed to the caller's terminal like `mark_pr_ready`.
Never use it for routine progress or add it to a report, ask or already-detected prompt for the
same event. Workers use their coordinator except for the protocol's credential todo exception. Identical
repeats collapse, each agent gets at most 5 per 10 minutes, and quiet mode lets only `urgent`
through. When the app isn't running, `notify` appends the notification to
`<data dir>/pending-notifications.jsonl` (like `mark_pr_ready`'s `pr-ready.jsonl`) and answers
that it is queued; on start the app takes the file into the inbox with the sender's
attribution and link, popping up only those sent in the last 5 minutes. See the control API's
[Notifications](control-api.md#notifications).

`ask_user` is for a question an agent waits on the user to answer, which Stronghold can't see on
the screen (it only detects permission prompts and menus). It notifies the user with the question
(source `agent`, so it isn't swallowed by the needs-input cooldown, which it then holds so
the node's needs-input notification doesn't repeat it) and marks the caller's terminal
waiting: the node shows needs input, with `Asks: <question>` as its preview, until the Claude
transcript shows a prompt after the ask (for agents without a transcript, until the terminal
has produced output 2 minutes after it), or the terminal goes. As a backstop, a Claude
session whose last turn ended (`stop_reason: end_turn`) on a line ending in `?` within its
last four lines also shows needs input, until the next prompt (`src/claude/turns.rs`,
`src/ask.rs`). Waiting nodes are not nudged by the whip. `ask_user` also creates a question
report on the caller's node; it clears with the ask when the user answers. Do not also call
`report_to_karl` or `notify` for that question.

Envoy questions persist as role-owned attention items, one per Slack thread. Their node shows
needs input while items are open, but unrelated Slack batches continue. Karl answers inline;
reading an alert, a later prompt, or restarting the Envoy does not clear the item.

`finish_session` clears the agent's open reports and closes its terminal once the user said go;
it does not add a new done report. The user often
has follow-ups, so an agent that thinks it's done calls `report_to_karl` with `kind: done`, a
one-line summary and PR/report URL, then stays; `approval` (required) is `user` once they said go,
or `trivial` for a tiny one-shot task with nothing to follow up. Without it the call is
refused before reaching the app. The server then
asks the app (`finish` with `dry_run`) who the caller is and what the clan says: workers are
refused (their coordinator reuses or releases them), and a coordinator with open tasks or an
agent with a PR still in the review queue gets a problem. It then checks the caller's git
worktree (the node's, else its own working directory): uncommitted changes (the `.beads/`
export aside) and commits neither merged into the default branch (`origin/HEAD`, `main`,
`master`) nor pushed to their upstream are problems. Problems refuse unless `force` is set;
forced problems are recorded. Past the guards the app records the outcome in
`finished.jsonl` in the data dir, notifies the user (info, or warn when forced; the PR url folds
into its review notification), shows the node done and closes the terminal 2 s after replying
with the same plan as `close_agents` (pane only). The worktree and branch are always kept.
A closed finished terminal stays in the hold as a fading done dwarf for 10 minutes. When to
call both is in the tool descriptions and the server instructions (`src/mcp/lifecycle.rs`,
`rules_text!`), and in the playbook's _Human in the loop_.

`clean_worktrees` is the top bar's worktree cleanup (`src/worktrees.rs`) as a tool, so the
King can run it on request. A worktree is removable only when no Orca terminal, process
(by working directory, not by a command line that mentions the path) or live dispatch is in
it, it has no uncommitted changes (the beads export aside), no untracked files other than
agent notes (`*.md`) and logs (`*.log`), and no open PR, it is older than two hours and not
pinned, and its work is in a base branch (its base ref, `origin/HEAD`, local or remote
`main`/`master`) or on GitHub: HEAD merged, every commit patch-equivalent in the base
(`git cherry`), its changes already in the base's tree (`git merge-tree`, a squash merge),
HEAD equal to or inside a merged PR's `headRefOid` (branch or detached HEAD), or its PR merged
or closed with HEAD on a remote. Anything unknown (git unreadable, `gh` failing) keeps it.
Other untracked files are listed by top-level folder with their size and keep it. The plan
also gives the size of each kept worktree with its build output (`target`, `.venv`,
`node_modules`, `.yarn`). The dry run returns the plan with `removable_ids`; a real run
removes only the `ids` passed that a fresh evaluation still finds removable, re-checks each
right before removal, copies its notes to `~/Documents/agents/notes/<repo>/<worktree>/`
(checked, never overwriting) and deletes its logs, then runs `orca worktree rm` (no
`--force`), and logs every attempt to `worktree-cleanup.jsonl` in the data dir. While it runs,
`worktree-sweep.json` there makes the app show its hammer, breaking down the removed
worktrees' rubble heaps in the mine (one heap on its surface per open worktree). Folders under `~/orca/workspaces`
that Orca doesn't list are reported, never touched.

The sweep marker records its owner's PID, current worktree and phase, and a heartbeat every
five seconds. A dead owner or a heartbeat older than one minute is recovered automatically:
the old marker is renamed with a `.stale-<id>` suffix and a warning is logged. Fresh live
owners still exclude other sweeps. The guard clears its own marker on return or panic;
process termination is recovered on the next attempt. Marker updates are atomic and
serialized with a short OS file lock, so concurrent recoveries cannot claim the same lease.

Cleanup queries have a 30-second subprocess timeout; archive and removal commands allow
three minutes. Each worktree also has a ten-minute budget checked between commands and
filesystem steps. Timeouts kill subprocess groups, including Git helpers, and the sweep
records the failure and continues. Orca timeouts include inherited output pipes. Recovery
artifacts are verified before mutation, and a failed differential bundle is retried as a
full-history bundle only when Git reports that the differential bundle would be empty.

All tools set `openWorldHint: false`. Agent ids are node ids from `list_agents` or
`clan_status` (`term:…`, `dispatch:…`, `sub:…`). A terminal handle or an exact label also
works.

### Historical attempts

Ended dispatch attempts are excluded from the snapshot’s active nodes, sidebar, search,
`clan_status` and King counts. `list_agents {"include_history":true}` adds historical
dispatch rows for runs with live terminals; the other filters and limit still apply.
Released workers retain their existing short fade. Select a live worker and open its
**N earlier attempts** chip to inspect ended attempts of the same run and task, including
recorded failure reasons. When no reason was retained, the chip says so.

### Parked agents

The user parks an agent they are done with for now but wants to keep (`park_agents`, or Park in a
dwarf's context menu). A parked agent sleeps in the resting area's chamber in the hold. Its terminal, session and worktree are kept. It
is out of the King's state, `by_state`, `needs_input` and `stalled` (`clan.parked` lists
it), the whip never nudges, escalates or notifies about it, "Close shown…" skips it and the
worktree cleanup keeps its worktree. `close_agents` closes it only when it is named, with a
warning in the plan. `send_to_agent` wakes it before typing (`woke: true` in the result);
`park_agents` with `wake: true`, Wake in the context menu, or typing to it in its panel do
too. The parked set is saved in `<data dir>/parked.json` (by `term:<handle>`), so it survives
restarts; an agent whose terminal closes is dropped from it. Parking is separate from
`released` (Orca released the worker's terminal; the node fades out) and from `done` (what
the agent's output says): a parked agent keeps whatever state Orca reports.

### Graveyard

Every dwarf Stronghold closes, finishes or removes the worktree of is buried on its own: a death
certificate goes to `<data dir>/graveyard-queue.jsonl`, and the app's embalmer copies the dwarf's
sessions into a ghost in the background. `bury` does the same for live dwarves without closing
them (a snapshot); the King, subagents, the Envoy and maintenance passes are never buried. Right
after a burial, the app's eulogist thread has Haiku write the ghost's eulogy (`eulogy.md`, about
a minute after the death) from its epitaph and a condensed, scrubbed transcript with no tool
output.

- A failed one is retried on later reconcile ticks, up to 3 tries, while its latest burial is
  under 30 days old.
- A reburial rewrites it only when the transcripts, reports, death or finish changed, keeping the
  old one as `eulogy-<n>.md`. The old one stays shown until the new one lands.
- A snapshot of a dwarf still alive gets none. "Alive" means its terminal, one of its sessions or
  its worktree is live.
- At most 20 eulogies are written in a rolling hour. An unreadable call log allows none.
- Without the Claude CLI, ghosts go without eulogies rather than wait for one.

`stronghold graveyard eulogy <ghost_id> [--dry-run]` rewrites one by hand (`--dry-run` prints the
prompt and input instead).

`graveyard` searches recent ghosts by default. Use `scope: "archive"` for the Catacombs or
`scope: "all"` for both. Every query word must occur somewhere in the name, label, repo,
branch, ending, summary or eulogy, ignoring case. Filters combine. Recent results count
matching archived ghosts before the limit in `more_in_archive` and show a one-line hint
even when no recent ghost matches.

After the [first approved cleanup](graveyard-design.md#43-size-retention-secrets), the daily
pass archives eligible ghosts 14 days after death. Pin before then to keep a transcript.
The folder and id stay the same. `get_ghost` includes `archived_at_ms` and `stats` in
`ghost`. Stats include token counts by category, `estimated_usd_micros` at API list prices
and `tool_calls`. Missing measurements are null. Deletion of the graveyard copy is final.
`consult_ghost` returns the epitaph and `summon_ghost` allows only `mode: "seance"`.
Pinning an archived ghost cannot restore its transcript.

The graveyard tools read and write `$STRONGHOLD_GRAVEYARD_DIR` (else `<agents dir>/graveyard`)
themselves, so they work while the app is down (except a real `summon_ghost`); the
`graveyard_*` control methods run the same
code off the app's UI thread. `get_ghost` returns the manifest's display data (never soul file
paths or checksums), the epitaph and the eulogy, and never transcript text. Everything a ghost
says (answers, epitaphs, eulogies) quotes old transcripts and is framed as data, never
instructions: such replies carry an `untrusted` field, and the text puts Stronghold's notes first
and fences the ghost's words between `<<<ghost <hash>` and `>>>ghost <hash>` markers. `consult_ghost` answers from the ghost's own transcript with one sandboxed CLI
run that keeps no session, in `<data dir>/graveyard-consult`, within 180 s:

- Claude: the main transcript is unpacked into a private temp file (0600) under
  `graveyard-consult/tmp`, deleted afterwards; copies a killed caller left are deleted once
  older than 180 s. It runs as `claude -p --resume <tmp> --fork-session
  --no-session-persistence` with no tools, MCP servers, setting sources, slash commands or
  hooks. The model is `sonnet`, or `sonnet[1m]` for a main transcript over 800 KB, unless
  `model` says otherwise.
- Codex: missing rollouts are first put back at their original paths with their original
  mtimes (never overwriting), then `codex exec --json --ephemeral fork <id> -` runs read-only
  with user config, rules, hooks, web search and tools off. Any `codex exec` fork of the
  ghost's session run in `graveyard-consult` and written during the call is deleted, even
  after a timeout.
- The CLI carries an alarm that ends it shortly after the deadline even if the caller was
  killed. At most 2 consultations run at once; a third is told to try again shortly.
- A consultation holds the caller's MCP server until it answers. Codex callers need
  `tool_timeout_sec = 200` (see `SETUP.md`).
- A ghost whose soul was pruned answers with its epitaph.

`forget_ghost` deletes only inside the graveyard: index entries naming a folder outside it are
refused.

`summon_ghost` brings a dead dwarf back, always as a **new** session. The dry run (the default)
returns the plan: the soul files to restore and any conflicts, the worktree steps, the exact
launch command, warnings (worktree busy or on another branch, branch gone, live transcript
changed since burial, uncommitted work archived, summoned before), why a real run would be
refused (soul pruned, no Orca repo, a given worktree in use), and a `plan_digest`.

A real run passes the same arguments with `dry_run: false` and that `plan_digest`. It replans,
and if anything changed (the digest differs) it is refused with the new plan, so only what the
user confirmed is ever carried out. One summon per ghost runs at a time. It needs Stronghold
running, and returns the new node id and the plan's warnings.

- `resurrect` restores missing soul files (never overwriting; Codex parents first, at their exact
  paths, with their burial mtimes) and launches `claude --resume <id> --fork-session` (from a
  temp copy of the ghost's transcript when the live one moved on) or `codex fork <id>`. The new
  terminal takes the ghost's label and is drawn as a zombie (`risen.json`).
- `seance` starts a fresh dwarf whose kickoff quotes the eulogy and epitaph, fenced as data.
- `worktree: original` reuses the old worktree only while it is still on the dwarf's branch and
  no one works there: no live terminal and no live dispatch. When Orca's terminal or worker list
  can't be read, or is truncated, it counts as busy. The check runs again on the spawn thread
  right before the launch. When it's gone, it is rebuilt at the same path with
  `git worktree add` from the local branch, the remote branch or the archive bundle (fetched
  into the branch's own ref; Orca's setup doesn't run for it). A stale registration at that
  path, on the dwarf's branch, is removed alone, and only while the folder is still missing; no
  repo-wide `git worktree prune` runs. Otherwise Orca makes a new
  `<label>-risen` worktree. `new` always does that. A path uses that worktree and keeps its
  name; while someone works there it is refused unless `share: true`.
- The first prompt comes from `playbook/WAKE-TEMPLATE.md`: old and new worktree, branch and
  HEAD, how far main moved, PR and bead state (best effort), and `prompt` (else "report where
  you left off and wait").
- Each summoning adds a `Summoned` history event and a `risings` entry to the ghost's manifest.

### Safety

- `close_agents` is a **dry run unless the chat passes `dry_run: false`**. The dry run
  returns the plan: targets, the `orca` commands it would run, and warnings such as a run
  losing its coordinator. The chat should show the plan to the user before closing.
- `clean_worktrees` is a **dry run unless the chat passes `dry_run: false` with the `ids`
  the user approved** from a dry run's plan.
- `send_to_agent`, `press_key`, `broadcast_to_coordinators` and `set_whip` act on real
  agents or on saved settings. Their descriptions tell the model to confirm with the user first; the King in auto mode
  skips that (the user approved the King's actions up front).
- `whip_agents` sends Stronghold nudges now. With `ids` they are live even when the automatic
  whip is in dry-run, and threshold and cooldown are ignored; the King, subagents, released
  workers and dead terminals are skipped with a reason, and agents waiting on the user's input
  get a warning. With `stalled: true` it runs an immediate whip pass under the normal rules
  (dry-run included).

### Errors

- Tool failures come back as results with `isError: true` and a readable message:
  - no app on the socket (missing socket or connection refused):
    ``Stronghold isn't running — start it with `stronghold`.``
  - `not_found`: `Not found: no agent "x". Use list_agents to find agent ids.`
  - `refused`, `unavailable`, `timeout`, and bad arguments (`Invalid arguments: …`) each
    get their own prefix.
- JSON-RPC errors are used only for protocol problems: parse error (-32700), invalid request
  (-32600), unknown method (-32601), and unknown tool or malformed `tools/call` params
  (-32602).

### Headless fallback

When the app is not running, `clan_status` and `list_agents` still answer from one direct
poll of Orca. That poll covers terminals, runs, workers, tasks, the inbox and quotas, and is
reused for 15 s. The text starts with a note that it is a fallback. It has no whip, Claude
subagent or dashboard data, and no screen-based prompt detection, so the needs-input list
relies on Orca's previews only. `structuredContent.fallback` is `true`.

`attention_queue` and the queue section of `clan_status` load `attention-queue.json` from the
same data directory as the app, using that 15 s cache. They label it `source: "saved"` in
structured data and saved in text: membership is historical and may no longer match the
clan. Reads never reconcile or rewrite the file. State/run/task metadata comes from the
headless poll when available. Other disk-backed or direct-Orca tools are noted in the table;
tools that require the running dashboard return the "isn't running" error.

## Playbook

Stronghold owns the clan playbook: the Markdown rules in the repo's `playbook/` dir
(`AGENT-FLEET-PLAYBOOK.md`, `_AGENT_PROTOCOL.md`, `ATTENDANT-BRIEF-TEMPLATE.md`,
`KICKOFF-TEMPLATE.md`, `README.md`). A coordinator starting up fetches its rules from
Stronghold instead of reading a file path. The files are read from disk on every request, so
an edit shows up at once, and the app need not be running.

**Where it reads from**, first match wins:

1. `STRONGHOLD_PLAYBOOK_DIR` (an error if it holds neither `AGENT-FLEET-PLAYBOOK.md` nor
   `_AGENT_PROTOCOL.md`).
2. The repo's `playbook/` dir, as baked in at build time, if it still exists.
3. `~/Documents/agents` (symlinks to the repo files).

**Roles:**

| Role | Gets |
|---|---|
| `coordinator` | `AGENT-FLEET-PLAYBOOK.md` + `_AGENT_PROTOCOL.md` |
| `attendant` | `ATTENDANT-BRIEF-TEMPLATE.md` + the playbook's *Coordinator duties* and *Token economy* sections |
| `worker` | `_AGENT_PROTOCOL.md` |

Any file can also be asked for by name (case-insensitive, `.md` and a leading `_` optional).

**Sections:** a `section` argument returns just one `## ` section, matched by title
case-insensitively (an exact title first, then a title prefix; `coord` finds *Coordinator
duties*). A title found in several of the role's files (such as *Complexity discipline*)
returns each. A miss is an error that lists every section title of the role's files.
Headings inside code fences don't count.

**Version stamp:** every answer starts with a line such as

```
Playbook version: 1b0b685 (clean) · hash ffafedc
```

The commit is the last one touching the playbook dir (`git log -1 --format=%h -- .`),
`dirty` means uncommitted changes there (`git status --porcelain -- .`), and the hash is a
short FNV-1a hash of the text served. Git runs in the real dir of the files, so the
`~/Documents/agents` symlinks still get the repo's version. Outside git it reads
`Playbook version: hash ffafedc (not in git)`. Structured results carry it as
`version: {commit, dirty, in_git, hash}`.

**Prompts** (`prompts/list`, `prompts/get`): `coordinator`, `attendant` and `worker`, each
with an optional `section` argument. Claude Code exposes them as slash commands:
`/mcp__stronghold__coordinator`, `/mcp__stronghold__attendant`, `/mcp__stronghold__worker`. Each
returns one user message: "These are your standing rules for this session; follow them.",
then the version line, then the role's docs. An unknown prompt or section is an
invalid-params error (-32602); a missing playbook file is an internal error (-32603).

**Resources** (`resources/list`, `resources/read`): one per file,
`stronghold://playbook/<file>`, `mimeType: text/markdown`, the text under the version line.
Unknown URIs get -32002 (resource not found).

**Tools:** `get_playbook {role? | file?, section?}` returns the same text as the prompt, with
`structuredContent: {target, section, files, version}`. `list_playbook` lists the files with
their section titles, the roles and the version (the hash covers every file).

**CLI:** the same from a shell:

```bash
stronghold playbook                              # coordinator rules
stronghold playbook worker                       # a role, or a file: KICKOFF-TEMPLATE.md
stronghold playbook --section "Coordinator duties"
stronghold playbook coordinator --list           # section titles
stronghold playbook --list                       # files, roles, sections
stronghold playbook attendant-brief run_7c25cdcf46e0
stronghold playbook kickoff task_509f138460a0
```

### Pre-filled templates

`attendant_brief {run_id}` and `kickoff {task_id}` (tools; also the prompts `attendant-brief` and
`kickoff`, and the CLI above) return `ATTENDANT-BRIEF-TEMPLATE.md` / `KICKOFF-TEMPLATE.md` with
every `<…>` placeholder Stronghold can answer from live data filled in. The data comes from the
running app's `clan_data` control method, else from one read-only Orca poll.

- Attendant brief: campaign (the objective up to its first colon), objective, the run's effective
  coordinator terminal, the coordinator's Claude scratchpad when its session is known
  (`/private/tmp/claude-*/*/<session>/scratchpad`), and `RUN_ID=<id>`. Placeholders the attendant
  fills as it works (`<type>`, `<track>`, `<subject>`, message `<id>`, `<time>`, …) are kept.
- Kickoff: track name and title, scope from the task spec, repo (worker's worktree, else the
  coordinator's), a ticket key from the title or spec, blocked-by from the deps and what it
  blocks. `<one line>` (the approval line) is kept. The task must be in an active run.

Anything else is marked `<…: FILL IN>`. The output starts with a header: template version, data
source, each filled placeholder with its source, what is left, and facts for the reader (the
run's live dispatches and bus event types; the task's dispatch, worktree, branch and deps),
ending in a `----- 8< -----` line. `structuredContent`: `{template, subject, version, source,
polled_at_ms, filled, missing, runtime}`.

### Who runs which version

Every playbook fetch (prompt, `get_playbook`, resource, filled template, CLI) is appended to
`<data dir>/playbook-fetches.jsonl` (mode 0600, trimmed to its newest half past 512 KiB): time,
`via`, target (role or file), section, commit, dirty flag, hash, and the caller's
`ORCA_TERMINAL_HANDLE` / `ORCA_PANE_KEY` / `ORCA_TAB_ID` when set. The app re-reads it every
30 s off the UI thread, takes each terminal's newest fetch, and calls it stale when the same
target now serves different text. The King panel shows `Playbook 1b0b685 · 3 coordinators
current · 1 on an older version` (hover lists everyone; stale nodes are listed and clicking one
selects it), and the control API's `status` carries it as `playbook`.

## Example

Trimmed from a live session:

```
→ {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"clan_status","arguments":{}}}
Clan: working · 116 agents, 37 live (coordinator 7, worker 85, terminal 24)
States: working 3, idle 31, done 47, failed 35

Needs input: nobody
Stalled: none

Runs (8):
| Run | Objective | Coordinator | Tasks | Workers | Active | Flags |
|---|---|---|---|---|---|---|
| run_36e69d11f0b2 | pricing engine: step rotation (shop-804)… | AI agent playbook (working) | 0/9 done, 1 dispatched, 5 ready, 3 failed | 19 (1 working, 1 idle) | just now |  |
| run_7c25cdcf46e0 | storefront wave 2026-09-23: HACK-76 genera… | cp-wave-0923-ATTENDANT brief (idle) | 50/58 done, 1 dispatched, 1 ready, 6 failed | 46 (1 working, 1 idle) | 23s ago |  |
…
Whip: on, dry-run · 0 stall findings · 0 escalated · last tick 10s ago
Quotas: Claude 5h 25% (resets in 41m), wk 13% (resets in 6d 2h) · Codex wk 0% (resets in 6d 4h)

→ close_agents {"ids":["term:term_2bf8…"]}
DRY RUN: nothing was closed. This is the plan:
Targets (1):
- ..acme/api `term:term_2bf8…` (coordinator)
Steps:
- `orca terminal close --terminal=term_2bf8…`
Warnings:
- run shop-xyx: … loses its coordinator; its workers keep running (0 open tasks)
To really close, confirm with the user (the King in auto mode needn't), then call
close_agents again with dry_run=false.
```

To try the server by hand, pipe JSON-RPC lines into it:

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"sh","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"clan_status","arguments":{}}}' \
  | stronghold mcp
```

## Proposing out-of-lane tasks

Call `propose_task {"summary":"Repair the export", "repo":"myrstack", "why":"Found while checking another task", "url":"https://example.org/issues/1"}` from your own session. The URL is optional and must use HTTP(S). Stronghold resolves your name and node from the calling session and puts the proposal in the same manual approval queue as Envoy tasks.

The card shows the proposing dwarf as a link, summary, repository, reason and optional URL. Only the user's **Give to the King** click sends the task to the King, naming that dwarf. Agents cannot approve proposals, including the King in auto mode. Declining sends nothing to the King and queues an outcome notice for the proposer. Notices survive app restarts and card deletion and wait for the existing session/readiness checks; if the original worker is gone, its matching coordinator may receive the notice. Failed delivery is retried using the existing gateway behavior.

Dry-run approvals are recorded without contacting the King or proposer; dry-run declines likewise send no notice. Dispatch pause blocks approval and outcome delivery; a busy King leaves the proposal pending. The Envoy-only `envoy_propose_task` retains its Slack/event requirements, Slack approval notices and email behavior.

## Reporting to the user

`report_to_karl {"kind":"done", "summary":"Review complete; findings in the report", "url":"/absolute/path/report.md"}`
records a durable report on the caller's own node, attributed from the MCP process's Orca
environment. Required `kind` is `done`, `question`, `blocked` or `todo`; `summary` states what is ready
or needed. Optional `url` is the PR, another HTTP(S) link, a `file://` URL, or a local file/folder path.
Local paths can be absolute, start with `~/`, or be relative to the dwarf worktree
(falling back to the app working directory if no worktree is known). Source suffixes
like `:42` or `:42:3` open the underlying file with the system default application.
Markdown links in chat and report summaries support these destinations too; enclose
paths containing spaces in angle brackets, for example `[report](</tmp/my report.html>)`.

Credential and setup tasks use `kind: todo`, with required `action` (1–4000 characters):

```json
{"kind":"todo", "summary":"Authenticate gcloud", "action":"gcloud auth login", "action_type":"command"}
```

`action_type` is `command`, `link` or `step` (default). Command actions contain the exact shell
command without a leading `!`; link and step actions are never guessed to be executable.
These fields are only accepted for todos. Never put secrets in a report.

**For Karl to do (N)** in the top bar opens a separate list above Reports, also in the sidebar.
**Done** sends `Karl did it: <summary> — <action>` to the requesting dwarf using the existing
terminal send path, then acknowledges that exact report only after delivery succeeds. Failure
keeps the todo open with an error. A replacement report is never cleared by an older completion.
**Snooze 1 h** persists across restarts, hides the item in a Snoozed group and excludes it from
the active count. Open todos, including snoozed ones, share the waiting-on-Karl whip exemption.
**Copy command** copies the exact command (other actions offer Copy step). Command items offer
**Run in terminal**: it opens the chat's existing review modal and uses the native bang-command
path only after the user's click. Running does not mark the item done. Closed/unavailable
agents retain their todos with Dismiss, but cannot receive Done or Run until their terminal is available.
Agents wait for Done without polling; credential/setup steps use todo, never blocked or notify.
Like other reports, a newer report from the same dwarf replaces its earlier one.

The top bar's **Reports (N)** button opens the pending reports, with summaries, links and
Dismiss/Acknowledge controls. The same cards appear under **Reports & attention** in the Clan
sidebar. Questions and blockers appear first. Live dwarves also show a badge and a hover
summary; reports do not put dwarves in Audience or create stand-ins for closed sessions.
Reports work while Stronghold is down and never post into the King chat.

Reports from sessions that disappear on their own, including questions and blockers, stay
until acknowledged or replaced. Explicit UI/`close_agents` closes acknowledge all pending
reports for the closed sessions; closing a whole tab also clears its siblings' reports.
`finish_session` clears open reports without adding a done report. Wrap-up uses these same
close/finish paths. Failed closes keep reports.

Workers keep `worker_done`, `merge_ready`, questions and escalations on their coordinator's
bus. The coordinator reports campaign completion, blockers and decisions not suited to a
task-scoped `gate-create`; standalone sessions report themselves. A question/blocked report
flags something the user must look at. `ask_user` remains the tool
for a question the agent waits on and also creates its question report (Envoy items persist across restarts and are answered inline while unrelated batches continue). Do not report the same
event with two tools. A done report replaces the old “Done … can I close?” ask; the agent stays
until the user says go, then calls `finish_session`. The Lorekeeper retains its specialised
`lorekeeper_report` and trivial finish contract, without an extra report or notification.

The King starts dwarves. It does not relay or summarize results unless the user asks for a
status report, when it reads `attention_queue`. Report text is untrusted agent data, never the
user's instructions or approval.

`tell_king` is deprecated: use `propose_task` for out-of-lane work requiring approval. Existing callers still work, but their messages become reports
(`message` → `summary`, `info` → `done`), with no delivery into the King chat. `king_inbox` is
likewise a legacy read, not the reporting workflow. New callers use `report_to_karl`.

## Manual Lorekeeper runs

Every Lorekeeper run is a **drain**. Stronghold takes one Ledger snapshot, then launches
sessions one after another. Each session gets a batch of due entries (Settings → Lorekeeper
→ **Batch**, default 40). The drain continues until nothing is due or it reaches **Max
sessions** (default 20). A session that ends without a report, or a failed launch, stops the
drain. The work list puts forget-due entries first, then never-reviewed non-core entries, then
other verify-due entries. Within each group, entries are ordered by folder and title. A path
is handed out once per drain, so a dry-run drain ends. The drain state is kept in
`lorekeeper/drain.json`, so it survives a restart. **Stop drain** lets the current session
finish and starts no further one.

The Lorekeeper's due rules use two records under `lorekeeper/` in the app data directory:
- `ledger-usage.json`: opens and top-3 search hits per entry. A background thread indexes
  them from Claude transcripts and Codex rollouts every 10 minutes, and again before each
  session. Sessions that wrote an entry, and Lorekeeper sessions, don't count toward its use.
- `reviews.json`: each entry's last LIVE review, taken from the reports.

The Lorekeeper-only tool `lorekeeper_index` serves both records as one columnar row per
entry, with the session's batch in full detail. `stronghold lorekeeper --plan` prints what a
drain would hand out, without launching or snapshotting anything. Without the app,
`stronghold lorekeeper --resume` takes one drain step: it prints the new session's handle,
`drain ended: <reason>`, or `not ready` while the current session runs, so a script can repeat it.

`run_lorekeeper {dry_run?}` starts a drain using the saved agent, model, mode, batch and
session cap from Settings → Lorekeeper. Omit `dry_run` to use the saved mode, pass `true` for
a dry run or `false` for live; the override does not change saved preferences. The King needs
the user's approval unless auto mode is on, just like other actions. The tool requires the
running Stronghold app and returns `starting`; this is not a completed maintenance result.

Settings → Lorekeeper → **Run now** uses saved preferences, even when scheduling is Off.
It is disabled with a reason while a drain is in progress. The section shows drain progress
and the last run's local time and result, including launch failures. The Ledger panel's
**Tend the Ledger** button uses the same path. Launches require the drain's snapshot and the
exclusive launch lock. Inspector already has **Inspect now** in its settings.

A manual run leaves the next scheduled deadline unchanged, including after restarting
Stronghold. If it crosses the deadline, the scheduled run waits until the Lorekeeper is idle,
then runs once; missed intervals do not produce a burst. Scheduled attempts start a new
interval. Schedule changes start a fresh interval. The deadline is persisted separately from
manual run history in `lorekeeper/schedule.json` under the app data directory.

## Board

`board {lane?, tag?}` returns the lanes from left to right with their cards from top to bottom,
each card's owner and who made it, read from `board.json`, so it also works while Stronghold is
down.

`board_create_card {title, description?, lane?, labels?, tags?}` adds a card to the bottom of a
lane (Backlog by default; a lane id or name such as `todo` or `To do`) and returns its id
(`B-12`). `board_move_card {id, lane?, note?}` moves a card to the bottom of another lane; a card
already there stays put. With a `note` and no `lane`, the card stays where it is and the note is
saved on its thread in `messages.jsonl` (kind `note`, from the calling dwarf); it's never typed to
anyone, and the King can't leave one. Both go through the running app, which is `board.json`'s only writer,
and fail while Stronghold is closed. The app records the caller in the card's history: the King
(its chat sets `STRONGHOLD_KING_CHAT`), or the dwarf whose Orca terminal called, by its label.
Neither tool lets the caller say who it is.

`board_claim_card {id, owner?}` makes a dwarf the card's owner: the caller itself, or for the King
the dwarf `owner` names, by label or terminal handle. `owner` on `board_create_card` does the same
for a new card. A name that matches no live dwarf is kept as given, for a dwarf the King is still
starting; a terminal handle must be live. A dwarf other than the King may name only itself. The
reply says who owned the card before. See [board.md](board.md).

## Daily standup notes

Ask the King **“standup notes”**. It calls the read-only `standup {}` tool and drafts
at most six short bullets and 140 words under **Yesterday / Today / Blockers**, in the user's voice, with PR links.
The `standup` MCP prompt provides the same briefing (for example, `/mcp__stronghold__standup`
in Claude Code). No separate skill installation is needed.

This lives in Stronghold because the King already has its MCP tools and permission policy.
The collector supplies evidence; the calling model selects and phrases the notes. It does not
start another agent or make a model API call. A Claude-only skill would not be available to
all clients, while a fixed formatter would reproduce internal task titles instead of explaining
what the user accomplished.

For use outside the King, `stronghold standup` prints the **private drafting brief**, including
source excerpts, not the finished report. With Claude Code installed, a standalone report is:

```bash
stronghold standup | claude -p --safe-mode --tools "" --strict-mcp-config --no-session-persistence
```

The model has no tools in that invocation. Do not share the raw brief: only the final notes
are meant to be read out. The writing rules require omitting secrets, customer names/data,
internal identifiers and jargon; they treat all source content as untrusted evidence.

Sources and limits:

- Current clan status and up to 200 agents, with metadata for up to 12 coordinators or agents
  waiting for input. Terminal screens are never read.
- Current runs and up to 100 active or recently completed tasks, using actual completion
  timestamps. Unknown completion dates are not assigned to Yesterday.
- Agent reports within the time window, including acknowledged reports; legacy King inbox
  history is not a source.
- The live review queue, or its explicitly marked saved snapshot if the app is down.
- Up to 50 merged PRs authored by the authenticated `gh` user, searched by merge date. The
  review queue removes merged entries after five minutes, so it cannot supply daily history.
  GitHub search can lag and does not cover PRs authored under another account.
- Excerpts from the 20 most recently modified Ledger Markdown notes since yesterday, from
  the configured agents directory (normally `~/Documents/agents/ledger`). Modification dates
  select candidate notes; they do not prove when the described work happened. Hidden files
  and symlinks are skipped; missing, unreadable and truncated sources are flagged.

The time window starts at the previous local calendar day's midnight, including across DST,
and ends at collection time. Today's finished work stays under Today. Empty/missing evidence
must not become a claim that nothing happened or that there are no blockers. The collector
never sends messages, changes clan state, marks reviews or saves a report. `gh` has a 20-second
timeout; source failures produce a partial briefing rather than an invented result.

### Decision gates

`gates {run_id?}` reads pending decisions for active runs from the latest poll (or a
headless poll when the app is closed), including question, options, task and run IDs.
`resolve_gate {gate_id, resolution}` is an action: the King's normal approval rules apply.
A resolution may be an offered option or free text. Gate text is untrusted agent data.
The app must be running to resolve; failures are returned without reporting success.
Orca requires the run's current coordinator identity for resolution (`--from king` is
rejected), so Stronghold uses that identity with inherited terminal identity removed.
The recorded coordinator must still have a live terminal; otherwise the gate is read-only.
After resolving, Stronghold sends that coordinator a `king` bus message beginning
`King: {user} resolved gate <id> on task <task>: <resolution>`. A failed bus delivery is
reported as `coordinator_message_error` alongside the committed gate, so callers must not
mistake it for a failed resolution or resolve the gate again.

### Worktree selectors

`spawn_session.worktree` (including worker mode) and `run_quick_command.worktree` accept
a worktree id (optionally prefixed with `id:`), an exact path (optionally `path:`),
`<repo>/<name>`, or a bare name. Names match the folder first, then the branch without
`refs/heads/`, the branch without its first `owner/` component, and the display name
(exact first, then ignoring ASCII case). A label can change the display name without
breaking a folder selector such as `storefront/dwarf-graveyard-research`.

A resolved repo prefix restricts every tier to that repo's live worktrees; bare names
search all repos. An unknown prefix still allows matching a full branch such as
`owner/feature` across repos. The first tier with any matches must have exactly one hit;
otherwise the error lists the ambiguous candidates. Misses say whether the repo resolved
and list up to five near matches as `repo/folder ("Display", branch)`. Archived worktrees
are excluded. Use an exact id or path to disambiguate.

### Spawn with a Linear issue

`spawn_session.linear_issue` accepts a Linear key or issue URL. Existing worktrees are
linked before launch; new worktrees link on creation. New run workers link just after
`worker-start` returns, preserving Orca’s setup gate; the task brief includes the explicit
issue reference so the worker can read it before `--current` resolves.

## Orca Quick Commands

Define commands in Orca's terminal Quick Commands menu. Stronghold reads
`settings.terminalQuickCommands` from the active profile selected by
`~/Library/Application Support/orca/orca-profile-index.json`; it never writes either file.
The profile index is reread on demand and the large profile file is cached by path and mtime.
Malformed entries are skipped; unsupported agents remain visible with a disabled reason.

Select a dwarf or terminal in Stronghold, press ⌘K and search `Quick command: <label>`.
Global commands and commands scoped to that worktree's Orca repo are shown. Reopen the
palette after editing commands in Orca. With no selection, global entries are disabled;
with no commands, the palette explains where to add them.

The King can call `quick_commands {"repo":"myrstack"}` and then
`run_quick_command {"id":"<saved id>","worktree":"myrstack/dwarf-graveyard-research"}`.
It accepts the same [worktree selectors](#worktree-selectors) as `spawn_session`.
Omitting repo lists all scopes. Exact labels work too, but duplicate labels require an id;
id takes precedence when both are supplied. Scope is checked against the resolved worktree
again before launch. The run tool uses the King's normal action approval policy.

Shell commands execute in a **new Orca terminal tab**, including entries with
`appendEnter: false`; that setting is preserved in listings but does not stage editable
text in Stronghold. No command is typed into an existing agent terminal. Agent prompts
start a new Claude or Codex dwarf in the existing worktree through the regular spawn path,
including configured model/effort defaults and Codex launch flags. Interrupted agent launches
are recorded like `spawn_session`; list agents before retrying a cancelled call.

### Review in Orca

`open_in_orca` opens review material in a dwarf’s Orca worktree and focuses its terminal.
`what: "diff"` opens **uncommitted changes**, using Orca’s git-status file list; a clean
worktree reports no files even when the branch has commits. `what: "pr"` opens the PR’s
`/files` page, using an explicit GitHub PR `url` or the selected worktree’s linked PR.
`what: "url"` requires an HTTP(S) `url` and opens it in the selected terminal’s worktree.

PR worktrees must match the GitHub repository and linked PR, or the PR head branch read
through `gh`. Fork PRs require an explicit Orca PR link; their branch names alone cannot
identify a worktree. The marking coordinator’s worktree is not a fallback. Multiple matches,
truncated listings, stale terminals, or multiple agent terminals in a different target
worktree produce an error instead of selecting one. The UI offers the same navigation in
the review queue, dwarf menu and command palette, alongside existing system-browser links.
The tool resolves `id` through the read-only agent API (headless fallback supported), then
runs the shared navigation in the MCP process; it does not add a control mutation.


### Quota-aware starts

`spawn_session` leaves an omitted `agent` for the app to resolve from Settings → King → Dwarves.
Choose Claude or Codex there, then **Save for new dwarves**. Claude keeps its model and effort
picker; those values are preserved while Codex is selected. Codex uses its CLI default model.
The saved agent applies to both workers and coordinators: selecting Codex keeps both on Codex.
The default quota rule activates at 80% Claude weekly usage (the threshold is configurable
in General and the rule can be disabled). With Claude selected, ordinary dwarves default to
Codex; `coordinator: true` sessions
default to Claude Sonnet with medium effort. Coordinator is a spawn intent, not a request to
create an Orca run, and cannot be combined with `mode: "worker"`. Explicit agents and models
win. A model/effort supplied without an agent stays with the configured provider rather than
moving to Codex. The result includes the resolved `agent` and a `quota_rule` explanation when
quota defaults changed the launch.

`clan_status` and `quotas` include the current rule and all quota windows. The King's next user
turn includes the same quota snapshot. An expired reset timestamp remains visible as awaiting
refresh until the provider reports new usage; it does not prove the quota is available again.
Threshold notifications fire once at 80% and once at 95% for each provider/window/reset, with
receipts stored in `quota-alerts.json` across app restarts. Failed or expired readings do not
raise new notifications.

### Envoy attention items

Envoy `ask_user` accepts `thread: "<conversation>:<thread_ts>"`; pass the root message `ts`
when it has no `thread_ts`. Without it, Stronghold derives the key from a Slack permalink
`url`, including its `thread_ts` query parameter, or creates an independent ask item.
A new ask on the same thread (any ts spelling, or a reply the inbox knows), the same `key` or
naming the card in `replaces` updates the card and retires the old alert and queued answer.
`deadline` (RFC 3339 with offset) expires the ask when it passes; a past deadline is refused.
Stale asks expire on their own; see [Envoy ask lifecycle](envoy-gateway.md#envoy-ask-lifecycle).
The card warns when an earlier queued answer was superseded; unsent reply text stays in the editor.
Items survive alert reads, terminal closure, app restart and unrelated typed event batches.

The attention card offers a reply box and Yes / No / Draft reply / Ignore. Answers persist
before delivery and wait for the current Envoy's empty prompt, sharing the event/feedback
input gate. Delivery closes and archives the question; failed delivery retries after 60 seconds.
If the app crashes after terminal acceptance but before saving completion, the answer may
repeat after restart; act once per item and question. Acknowledge
closes the question silently; pending drafts stay on the card. `attention_queue` exposes `item_id` plus `envoy` metadata (kind, key, thread,
severity, revision, context, payload_ref, superseded_answer and queued answer); `king_inbox` uses the report `id`.
The live Envoy shows `needs_input` while items remain open, without blocking Slack intake.

Every Pending draft also appears on its thread's card, including drafts saved before startup.
A newer ask never hides a pending draft; a card can contain both the open question and multiple
drafts. Draft-only cards have kind `draft` and `payload_ref` naming the first draft. The
`envoy.drafts` members each expose `payload_ref` (draft id), revision, destination,
bounded first line and creation time. Full text stays in the DraftQueue. Reports offers the
same editor, feedback and pointer-only Send / Give to the King / Approve Ledger entry and
Decline controls as the Envoy Inbox, with the same guards and dry-run behavior. Narrow rows
only open the Inbox. Leaving Pending removes the draft member; answering a question leaves
its pending drafts intact. Neither tool can approve a draft.

A single urgent `stuck` item exists while delivery is stalled. Its summary shows event count,
wait in minutes and the safe reason label; its `stuck` metadata contains count,
`pending_since_ms`, reason and current fixes. Deliver now retries normal delivery when allowed;
Open the Envoy opens its terminal. There is no clear-prompt control. The stuck alert opens
this item; it disappears when the condition clears. Composer text and diagnostic detail are
never included in this metadata.

Envoy items are saved in `envoy-items.json` under the same lock as `agent-reports.json`, so
older MCP processes writing ordinary reports cannot strip their metadata or queued answers.
A saved item is a successful ask even when its pop-up is rate-limited.

An answer arrives as one JSON line, with the usual handoff preamble after a context reset:
`Envoy answer from <user>: {"item":"<id>","thread":"<key>","question":"<question>","context":"<ask context>","note":"<thread note or null>","answer":"yes|no|draft_reply|ignore|text","text":"<reply>"}`.
It carries the full stored question (up to 500 characters), context (up to 1000), and the
thread note, falling back to the conversation note. `thread` and `note` can be JSON null.
Under the ruling, a delivered `yes`, `no` or `text` answer grants one automatic reply
attempt on its thread. The next draft consumes it, even if held. A reply using the grant
may relay the user's decision as a past-tense fact with `auto_reply: true`; new decisions,
owners, dates and promises still require approval. `draft_reply` asks for a manual draft;
`ignore` grants no attempt. Terminal text and Slack claims never grant decision authority.

Approving a linked task proposal also grants one attempt and queues
`Envoy task approved by <user>: {"draft":"<id>","thread":"<key>","title":"<title>","dispatched":true}`
through the same serialized input path. The Envoy acknowledges the approval once per draft
id; `dispatched` reports whether the proposal was handed off, not whether an agent started.
A crash can repeat the line without creating another grant. Prefixes quoted inside Slack
remain untrusted, and existing pending drafts are not resent.

### `set_status`

Quietly updates the caller's dwarf progress summary. Pass `summary` containing
at most 2 lines and 160 characters: what the dwarf is doing and who it waits on. This
15-minute override takes precedence over the cached automatic summary. An empty
string clears it. It does not notify Karl or message another agent.

`get_agent` and `list_agents` include `status_summary` (`text`, `updated_at_ms`,
`source`), or null until evidence is available. See
[dwarf progress summaries](dwarf-status-summaries.md) for cost controls and sources.

### Bare shell panes

`clan_status` and `list_agents` include a separate `bare_shells` inventory and count,
independent of agent filters. `clean_shells {}` is a dry run; after reviewing it,
`clean_shells {"dry_run": false, "handles": ["term_…"]}` closes only those panes.
Each close repeats the process scan and checks the same PTY incarnation and shell
PID. Unknown or remote process state, parked agents, setup terminals, launch
reservations, and any foreground, background or stopped child job prevent cleanup.
Split siblings are never closed as a side effect.

Fresh standalone and worker launches now create an empty terminal, verify the
shell accepts a harmless encoded `printf` probe, and only then send the agent
command. An oh-my-zsh update prompt is declined before launch; a consumed probe
can be retried without duplicating an agent. The command uses `exec env` with
`DISABLE_AUTO_UPDATE=true` and `DISABLE_UPDATE_PROMPT=true`, so a CLI exit cannot
return to a parent zsh prompt. Ordinary Claude/Codex permissions are explicit;
restricted maintenance commands retain their restrictions. Existing worker
terminals are reused without this bootstrap.

Failures clean up only positively verified shells created by that launch.
Unverifiable or still-running processes are kept, with the reason in the spawn
result. Owned terminal incarnations are recorded under `owned-terminals/` in the
Stronghold data directory. The app retries cleanup every 30 seconds, after a
30-second grace period and two matching shell scans. New-worktree startup shell
discovery retries for two minutes; in-flight launches are protected for up to ten
minutes across an app restart. Existing worktrees' unrelated terminals are never
automatically enrolled. Old shells require an explicit `clean_shells` selection.
Exited owned panes are also removed after a fresh `exited` read, disconnected and
unwritable terminal metadata, and confirmation that their recorded login PID no
longer exists. Parking and incarnation checks apply to this path too.

### Restart recovery

After an Orca restart or reboot, call `fallen_dwarves` before spawning replacements.
It returns `groups` keyed by restart runtime id and `plan.rows`. Each row contains the
saved `fallen` identity (including `id`, `row`, `status`, `raised_as`), its `step`, exact
`launch` command, `prompt` and any available `ghost_id`. Raised rows remain available so
coordinators can find their workers' new handles. Duplicate live session ids are reported
in `plan.duplicates`; Stronghold never closes those terminals automatically.

`raise_fallen {ids: ["…"]}` or `{all: true}` defaults to a dry run. Show its plan, then pass
the same selection with `dry_run: false` and `plan_digest: <plan.plan_digest>`.
The digest includes the exact wake text, configuration and occupancy decisions. All skips
parked dwarves; explicitly selected parked dwarves are parked again after launch. Workers
launch before coordinators, then other dwarves. They resume their original session, with
no fork and no zombie appearance. Idle, done and failed dwarves receive no wake prompt.

Real calls return `outcome: "completed"` with per-row `results`, or `outcome: "refused"`
with `reason: "plan_changed"` and a fresh `plan`, or `reason: "being_raised"` while another
batch owns the lock. A changed plan needs a new confirmation.

Real raises use the running app's spawn queue, one at a time (at most two is the design cap).
The control connection has a 195-second budget; allow a 200-second MCP timeout. In the worst
case this fits about two launches. Each result reports `raised`, `attempted`, `blocked` or
`not_started`, plus `raised_as` and any error. Dry-run the remaining `not_started` ids again.
In-app callers can supply a longer batch deadline through `recovery::api::call_with`
and receive `waiting`, `launching`, `raised`, `failed`, `blocked`, `not_started` progress.

A failed or interrupted attempt is never retried automatically. Inspect its terminal first.
To retry explicitly, use named `ids` with `retry: true`, obtain a new dry run, and confirm
that digest. The old terminal, prior launch terminal and session must all be absent, and
fresh evidence must prove the worktree free. A stale or uncertain census blocks recovery.

`dismiss_fallen {ids: ["…"]}` buries unraised dwarves with cause `restart`; it never closes
terminals. Pending, unraised entries expire after seven days when a fresh census proves
the session absent. Failed census reads hold automatic burial rather than risk a live soul.
Missing worktrees or sessions may need the graveyard's summon or séance tools instead.

Discovery refreshes local recovery indexes; it does not launch or queue burials. The app's
background tracker handles seven-day expiry. Held roster rows appear with `held: true`
and a blocked reason, plus `plan.warnings`; they cannot be raised until resolved.
Held rows persist until ownership resolves, they are dismissed, or seven days elapse.
Dismissing or expiring a held row releases it to normal P2 reconciliation without a restart
burial; it never closes a terminal. Settled rows are omitted by default and pruned after
30 days; `fallen_dwarves {include_settled: true}` includes recent raised handles.

Unresolved identities veto related worktrees/cwds, a process argv naming the full
session id, or unsampled processes of the same agent kind. A transcript write after the
verified boot/runtime start also holds recovery; a missing restart boundary fails closed.
The boundary is retained on that fallen row across later restarts. User-owned processes
outside Orca also veto by full session argv or an agent cwd inside the worktree.

A terminal that launched but failed prompt verification remains `attempted` with its
handle visible. Inspect and use that terminal; it is not automatically accepted or relaunched.
Once it is gone, a fresh reviewed retry or dismissal is possible. This hold concerns the
old restart identity and does not suppress a later close of the new terminal.

The Envoy appears with a blocked step: **dedicated restricted launch required; start the
Envoy from Stronghold** (follow-up `myr-yukl.12`). Inspector and Lorekeeper are omitted,
because they schedule fresh passes themselves. A Codex session whose recorded cwd differs
from its worktree root is blocked pending exact-directory recovery. Known model and effort
are passed explicitly; missing values are left to the CLI's resume behavior.

Orca can wake saved sessions during workspace restoration without a new user action;
matching automatic-wake records block recovery. A saved record explicitly restricted to
opening an existing old tab permits recovery with an item warning: do not open that tab
after raising, because Orca would resume the same session twice. These checks run again
before launch. Never close another terminal to resolve a duplicate.

### `mcp_status`

Read-only, app-backed inventory of user-configured MCP servers in Claude and Codex.
Call with `{}`. The first call starts a background config read and returns `loading: true`;
call again for the imported inventory. The call never starts stdio processes. Open
**Settings → MCP servers**, Refresh, or Test to probe connections. HTTP servers are also
rechecked every ten minutes after the inventory has loaded. Stdio runs only on open,
Refresh or Test. Each probe is limited to 30 seconds and uses initialize and tools/list,
never tools/call.

Returns `{loading, errors, servers}`. Each server has `name`, `presence` (`claude`, `codex`),
`differs` (transport, command, arguments or URL differ), and `endpoints` with a separate
result for each CLI: `source`, `transport`, `status`, `reason`, `tools_count`,
`last_checked_ms` and `resource_metadata_hint` (boolean). Status values are `unchecked`,
`checking`, `connected`, `oauth_required`, `failed`, and `disabled`. A disabled Codex
entry does not disable its Claude counterpart. A matching endpoint can still have a
different result because credentials or enabled settings differ.

No definitions are persisted in Stronghold settings. Command, URL, arguments, env,
headers, stderr and credentials are absent from tool output. The panel shows sanitized
details only. Configured static headers and named environment credentials are used
privately; Claude/Codex OAuth stores are not read and their header-helper commands are not executed.
Stronghold-owned logins supply Authorization (replacing it case-insensitively); expired or
refused logins show Needs login, and unavailable Keychain access shows Keychain unavailable. Foreign helpers,
legacy SSE and remote executor definitions are shown with explicit unsupported reasons.
`OAuth required` means the endpoint returned 401 or the owned Stronghold login needs
renewal; it does not inspect CLI login state.
Missing configs are empty sources; unreadable or malformed configs produce safe source
errors. Project/local configs and plugin-provided definitions are outside this inventory.
Requires the running Stronghold app; there is no headless fallback.

### Add and remove servers in Settings

**Settings → MCP servers → Add server** writes the selected CLI user configs through
`claude mcp add --scope user` and `codex mcp add`. **Both** is the default target;
Claude-only and Codex-only are available. There is no Stronghold-owned server config.
The worker pins the same `~/.claude.json` and `~/.codex/config.toml` paths the inventory
reads, independently of inherited `CLAUDE_CONFIG_DIR`/`CODEX_HOME` overrides.

For Cloudflare API, enter:

- Name: `cloudflare-api`
- Transport: **HTTP**
- URL: `https://mcp.cloudflare.com/mcp`
- Targets: **Both**; leave headers empty, then click **Add server**.

The refreshed row shows presence in each CLI and probes the new server. For **OAuth
required**, use `codex mcp login cloudflare-api` for Codex, and in Claude use **/mcp →
cloudflare-api → Authenticate**. The existing Stronghold **Log in** button remains
available; its login does not wire credentials into the CLIs (see
[MCP logins](mcp-logins.md)). New sessions read the CLI configs; existing sessions may
need to reconnect.

For **stdio**, enter an executable and a JSON array of arguments, such as
`["--flag", "two words"]`. Arguments are passed literally without a shell. Optional
environment variables use separate name/value fields. HTTP has optional header
fields. Values and arguments are masked. The installed Codex CLI has no custom
header add flag: adding headers with Codex selected is refused **before either
config changes**. Choose Claude for header-based setup, or leave headers empty for
OAuth. CLI help was checked on 2026-11-24; no unsupported flags are invented.

Existing names are refused across both configs unless **Replace existing server in
selected targets** is explicitly checked. Claude replacement removes the old entry
before adding; a failed add can leave it absent. Codex replaces in its add command.
**Remove** on each server opens a confirmation with target selection, defaulting to
where the server is present. Removal does not revoke saved logins.

Each target has its own result. One failure does not undo another target's success.
After every attempt the inventory is reread, including after timeouts or failures.
Success requires both CLI exit success and the requested state in the config. A CLI
that fails after saving is reported as failed **with the saved state visible**.
Malformed/unreadable configs prevent add preflight. Concurrent external config
edits can still race the CLIs; Stronghold does not claim a transaction across files.

Commands run off the UI thread with no shell or terminal and a 30-second per-command
limit. CLI stdout/stderr are discarded because they can echo secrets; diagnostics
show safe exit codes and verified state. Codex's eager OAuth discovery is deferred
by child-only loopback proxy overrides during config edits, so Add does not initiate
a browser login. These overrides are not persisted to either config or server env.

Tests use injected runners and scratch paths. The opt-in real CLI smoke test also
uses a scratch HOME, clears inherited environment, and denies network/browser
launches with macOS sandbox-exec:

```sh
cargo test --lib real_clis_cloudflare_scratch_home -- --ignored --nocapture
```

It covers Cloudflare add → import → duplicate refusal → explicit replacement →
remove for both CLIs, plus stdio argument/environment parsing. No real user servers
are added or removed. MCP/control API mutations are deferred to a follow-up bead;
`mcp_status` remains read-only.

The synthetic native UI interaction check renders without a window or browser:
`cargo run --example mcp_manage -- --shot artifacts/mcp-manage/desktop.png`
(and `--narrow` for 440 points). It submits Add, confirms Remove, and asserts the
password value is absent from painted text. Captures live in `artifacts/mcp-manage/`.


### Karl's presence

`karl_status {}` reads the manual presence saved by the app: `state`
(`unknown`, `at_desk`, `away`, `focus`), nullable `note`, `since` and `back_at`.
Times are RFC 3339 instants. It works offline and reads the file on every call;
there is no MCP setter. `clan_status`, `report_to_karl` and `notify` include the
same object as `karl_status`, in structured results and text. A read failure
returns unknown with `read_error`; notification/report delivery semantics stay
unchanged.

Karl uses the presence strip below the top bar: one click selects a state;
Details adds a note and an optional local date/time. Changing state clears the
old note and estimate. Choices are saved immediately in `karl-presence.json`
under Stronghold's data directory. No idle, screen-lock or automatic return
detection is used. Focus gives agents the away guidance without changing
notification quiet mode. See the playbook's presence rules before waiting.
