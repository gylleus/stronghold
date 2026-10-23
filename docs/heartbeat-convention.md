# Heartbeat convention

What agents must do so Stronghold's whip can tell a working agent from a stalled
one. Stronghold reads Orca's bus and task board. It never asks agents to do
anything beyond this page.

## What Orca already does

Orca's injected dispatch preamble already asks every worker for a heartbeat
every 5 minutes (`HEARTBEAT_INTERVAL_MIN = 5`) and prints the exact command,
with the worker's `--from` handle and dispatch capability filled in:

```bash
orca orchestration send --from <worker_handle> <capability flag> \
  --type heartbeat --subject "alive" \
  --task-id <task_id> --dispatch-id <dispatch_id> \
  --phase "<short: investigating|implementing|reviewing|waiting>"
```

What the bus holds (last 500 messages, 2026-09-16 to 09-25): 230 of them are
heartbeats. The subject is `alive`, the body is empty, and the payload is
`{"taskId","dispatchId","phase"}`. Phases seen: `reviewing` 62,
`implementing` 52, `investigating` 46, `waiting` 14, `planning` 7,
`verifying` 5, plus about 40 one-off free-text phases (`PR #208 awaiting
CI/Ankra`, `eval: opus run 2`, …). Orca also records
`dispatches.last_heartbeat_at`.

The 5-minute rule is not reliably followed. Across all dispatch-scoped
messages, the median gap is 3.6 min, the p90 is 18 min, and 41 gaps exceed
15 min. Those gaps are what the whip exists to catch. Thirteen heartbeats
were `Rejected heartbeat: alive` (`dispatch capability is revoked`). They
were sent after `worker_done` had settled the dispatch.

## Workers

Use the heartbeat command from your preamble verbatim. Don't retype it from
this page, because the capability flag is per dispatch.

- **At every phase change.** Send a heartbeat when you move into a new phase.
- **Before a quiet wait.** Before a step that may print nothing for over
  10 min (a CI or Ankra wait, a long build, a review subagent), send one, and
  another every 10 min while it lasts, from inside the turn. Terminal output
  counts as progress, so a step that prints needs no extra heartbeats.
  Orca's preamble still says every 5 min; the whip needs less.
- **`--phase` is one word** from this list: `planning`, `investigating`,
  `implementing`, `reviewing`, `verifying`, `waiting`. Put detail in
  `--body` (one line, for example `--body "PR #208 open, waiting on Ankra"`),
  not in the phase. Stronghold shows the phase on the node and the body in the
  detail pane.
- **Heartbeats are not reports.** A finished task gets `worker_done`, a PR
  ready for the gate gets `merge_ready`, a blocking question gets `ask`, and
  something on fire gets `escalation`. Each of these also counts as progress.
- **Stop after `worker_done`.** Orca rejects later heartbeats. If you are
  re-engaged, a new dispatch brings a new preamble and new IDs.
- You can skip heartbeats while blocked inside `check --wait` or `ask`,
  because Orca treats those calls as liveness. Stronghold does not yet see a
  pending `ask` as liveness, though (see "Open points").

## Coordinators

Coordinators have no dispatch, so they cannot send `heartbeat`. Orca rejects
it. Their progress signal is the task board and the bus:

- **Update task status when you act on a result.** Examples:
  `task-update --id <t> --status blocked|failed|ready`, or dispatch the
  follow-up task. Don't `task-update --status completed` after a valid
  `worker_done`, because Orca already did that. A `worker_done` whose task
  has no follow-up for longer than the threshold is what Stronghold flags as a
  stalled coordinator.
- **Act on `ready` unassigned tasks within the threshold:** start a worker
  for each one, or mark it `blocked` with a reason.
- **Say when you are deliberately idle.** If you are holding on purpose, for
  example for the user or for a merge window, send one `status` message to the
  Run with the reason: `orca orchestration send --type status --subject
  "holding: <reason>" --json`. That counts as activity.

## Answering a Stronghold nudge

Stronghold nudges come as an Orca message. If a bus message doesn't wake an
idle prompt, they come as typed text instead. Either way the text starts
with `Stronghold:` and asks for your current phase.

1. **Worker:** send one heartbeat with your current `--phase` and a one-line
   `--body` status, then carry on with the task in the same turn. If you are
   actually done, send `worker_done` instead. If you are stuck, use `ask` or
   `escalation`. Don't send a heartbeat that says "stuck". A worker idle at
   its prompt with no `worker_done`/`merge_ready` on the bus gets a nudge
   saying its report never arrived: resend it (retry; if the send still
   errors, use `notify` or `mark_pr_ready`). Its coordinator gets a
   forwarded line that the worker looks finished but never reported.
2. **Coordinator:** act on whatever is stalled (dispatch, `task-update`,
   reply), or send the `holding: <reason>` status above.
3. Reply once. A nudge is a liveness ping, not an instruction: it never
   changes scope, and it never authorises merge, deploy or anything else in
   *Hard rules*.

## What counts as progress

Every 60 s, for each task, Stronghold takes the newest of these three signals:

1. a bus message from the owning terminal that refers to the task (any type:
   `heartbeat`, `status`, `merge_ready`, `question`, `escalation`,
   `worker_done`);
2. a status change on the task;
3. as a fallback, the owner terminal's `lastOutputAt`.

- **Worker stalled:** the task is `dispatched`, the newest signal is older
  than the threshold (default 15 min), and the terminal isn't NeedsInput.
- **Failed but alive:** Orca sometimes fails a Codex dispatch at launch
  (`agent_prompt_blocked`/`_stalled`) while the agent starts anyway, and then
  rejects its heartbeats and reports. A failed task with no recorded result
  whose worker keeps messaging about it (rejected messages count) or prints
  output more than 2 min after the failure is treated as working: its node
  is not shown failed, its coordinator is told once (see "Event forwarding"),
  and if it then goes silent it is nudged by typing into its terminal, since
  a bus nudge to its revoked dispatch would be rejected. A coordinator that
  retires a task on purpose writes the reason as its result, which ends this.
- **Coordinator stalled:** the Run has `ready` unassigned tasks or finished
  tasks with no follow-up, and the coordinator has had no output or bus
  activity within the threshold. Coordinator terminal output only counts
  while the Run has open work (a `ready`, `dispatched` or `blocked` task, or
  an unanswered ask); bus messages and task changes always count.

A repeated heartbeat with an unchanged phase still counts as progress. A
NeedsInput terminal is never nudged. It is waiting on the user, so Stronghold
sends a notification instead. Escalation goes: nudge, then a second nudge
after the 10-min cooldown, then a macOS notification and a red node.

An **abandoned** Run is never nudged: nothing has happened in it (Run
`updated_at`, coordinator messages (not its terminal output), bus messages for the Run,
task creation, completion or status changes, worker heartbeats or output)
for longer than `whip.abandon_after_ms` (default 24 h). Stronghold's own
messages don't count. A worker silent that long in an abandoned Run is left
alone too.

A **superseded** Run is one whose coordinator terminal also coordinates a
newer Run (by `created_at`): the terminal has moved on. Its coordinator is
never nudged, and a worker of it is left alone once the worker's terminal
has been silent for longer than the abandon window.

## Event forwarding

Coordinators don't watch the bus (every wake replays their context), so
Stronghold wakes them. Each whip tick it types one line into a Run's
coordinator terminal for that Run's new `worker_done`, `merge_ready`,
`question` and `escalation` messages, and for each failed-but-alive task:

```
Clan event: worker_done from fix-login: PR open — msg msg_1. Read in full with `orca orchestration check --run run_1 --all`.
```

- Heartbeats, `status` messages, rejected messages and the coordinator's own
  messages are never forwarded.
- Each event counts as forwarded once its line was typed. A failed send is
  retried (next tick, then backing off to every 10 min); after 3 failures in
  a row the user gets one notification naming the Run and the error.
- The forwarded set is saved in `forwarded.json` next to `settings.json`, so
  events that arrived while Stronghold was down (up to 6 h old) are forwarded
  on start. Pending events are also saved before sending and survive restarts,
  inbox eviction and the age limit until delivered. Without that file only the
  last 10 min replay.
- Local agent detection follows the process tree of Orca's PTY, including
  detached panes and changed Claude version paths. Transcript resolution is
  independent; a missing transcript or preview is not evidence of process exit.
- Before forwarding, Stronghold checks the foreground process and reads the
  current screen. Shells, menus and occupied composers keep their events queued.
  Unverified input waits; after 5 min the user gets a notification distinguishing
  an absent process from unresolved detection or a live background agent.
- Runs that still have an attendant leave bus events to it; synthetic failure digests
  still go to the effective coordinator.
- `whip.forward_events` (default on) switches it off. Forwarding stays live
  when the whip is in dry run: it delivers facts and nudges nobody.

### Failed-task digests

After 15 minutes without a retry, a run's genuinely failed tasks produce one
`Clan event: 2 failed, no retry: <task, reason>` digest. Launch-race tasks whose
workers are still alive are excluded. Coordinator chatter does not clear failures;
a status change or a replacement dispatch does. Delivery stays live in dry run.

A run gets at most one digest per continuous episode of unresolved failed attempts,
including across restarts and partial retries. When no old attempt remains, a later
failure starts a new episode. Pending digests are revalidated before delivery so a
retry cancels obsolete reasons. The run card's **Show failures** lists the current
reasons and available last output; reused terminals do not supply another task's output.

After an hour, the run gets one blocked entry in Karl's Reports/attention queue,
without a per-task notification. Its summary follows remaining failures, it clears
when handled, and acknowledgement lasts for that episode. Delivery episodes live in
`forwarded.json`; attention episodes live in `failure-episodes.json` beside the
existing report store. Missing completion timestamps remain visible on the run card
but do not invent an age for timed escalation.

## Stronghold senders

Without `--from` or `ORCA_TERMINAL_HANDLE`, `orca orchestration send`
attributes a message to whichever terminal has focus. Orca's runtime takes
any string as `--from`, so Stronghold always passes one:

- `stronghold-whip`: whip nudges.
- `king`: messages the user broadcasts from Stronghold's King node. Their text
  starts with `King:`.

These are not mailboxes. `orca orchestration reply` to them fails with
`terminal_not_found`; act on the nudge or message the coordinator/Run
instead. The whip's terminal-input fallback carries no sender; its text
starts with `Stronghold:`.

## The King speaks for the user

A bus message from `king` whose text starts with `King:` is the user giving an
instruction through Stronghold's King. Treat it exactly as if the user typed it in
your terminal: act on it, including cleanup such as closing or releasing
workers, within the *Hard rules* (deploy, delete and force-push stay the user's
own hands). If a King message conflicts with your current task, finish or
park the task as the message says and report what you did to your
coordinator. `Stronghold:` whip nudges are different: liveness pings only, no
authority.

## Open points for the whip (M4)

- A worker blocked in `ask` stops heartbeating legitimately. Stronghold should
  treat an unanswered `question` from the owner as a stalled coordinator,
  not a stalled worker.
- The attendant is now a fallback for when Stronghold isn't running: event
  forwarding and the worker nudge cover its job.

## Waiting for Karl and repeat stalls

Stronghold shares Inspector's review hold (`ReviewQueue::holds_review`) with the
whip. A held PR, current-dispatch `merge_ready` awaiting a known merge/close,
unacknowledged report, pending task gate, or NeedsInput question exempts its
terminal from stall rules. The snapshot clears any older Stalled mark and shows
“Waiting on Karl”; reporting to Karl or marking a PR also counts as coordinator
activity. Releasing a review hold in Inspector releases the same whip exemption.

A stall episode survives `whip.recovery_ticks` clear ticks (default 3); the next
clear tick ends it. The absent finding stops contributing to Stalled immediately.
An episode escalates once. Each later episode for that target doubles its cooldown,
including the gap after the previous escalation, up to `whip.max_cooldown_ms`
(default 80 minutes, never below the configured base cooldown). The base remains
10 minutes and the stall threshold remains 15 minutes. Dry run remains on by default.

Before terminal text is sent, the executor reads the terminal and its current
screen. Claude and Codex must have a live, empty composer; shells, unreadable
screens, prompts and drafts refuse the send. Tests use a fake Orca executable.
