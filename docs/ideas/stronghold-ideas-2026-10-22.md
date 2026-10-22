# Stronghold ideas — 2026-10-22

Sixteen ideas for Stronghold, ranked by value per effort. Each one starts from friction seen in
the live clan on 2026-10-22 or in the code at `main` 75858ed. Sizes: **S** is a day or less for
one dwarf, **M** is a few days or a small run, **L** is a campaign.

**Recommended next builds:** ★ 1 Review Bench, ★ 2 Restart to update, ★ 3 Wrap up done dwarves.

Not re-proposed, because they are in progress: the Inspector dwarf (run_d9844ceb13b6), `!` shell
commands in chat (myr-vni7) and Envoy-proposed Ledger entries (run_9d90c95af29c). Open beads
that overlap are named where an idea builds on them.

## What the clan looked like

Snapshot from the read-only tools at about 12:30, 2026-10-22:

- 31 agents, 6 runs, clan state **stalled**. The one stalled node is a Codex worker the dry-run
  whip has escalated about six times since yesterday.
- `king_inbox`: **12 unacknowledged reports**, 9 of them `done`. The oldest is 42 h old. Four
  are labelled with a raw handle (`term_30127d98…`, `term_bdb68d05…`, `term_fdf7f5c7…`,
  `term_3a06e6a5…`). `attention_queue` returned **one** entry.
- `review_queue`: 4 PRs, marked 17 h to 13 days ago. Two have no live agent. One is marked
  ready while Ankra says "changes requested", and one carries a `not_ready` marker.
- `alerts`: two unread "coordinator … is unreachable" warnings for coordinators that
  `list_agents` shows as live Claude sessions.
- Run run_bb8636eb0993 has 5 of 7 tasks failed. Its three dead dispatch nodes are still listed
  next to the live worker that replaced them.
- `health`: whip in dry run, and **macOS notifications denied** for the app.
- Quotas: Claude weekly at 83% (warn), Codex weekly at 27%. The Dwarves default in Settings is
  `opus`, effort `xhigh`.
- Only 7 sessions have ever ended through `finish_session` (`finished.jsonl`), the last on
  10-20. There are 56 worktrees under `~/orca/workspaces`, and scheduled cleanup is off.
- The Stronghold window Karl has open is process 74824, started **10-20 10:25**. The app
  bundle on disk was rebuilt at 10-20 15:48, and five merges have landed since the window
  started (report_to_karl, the Linear pane, the chat recovery from myr-tvwr, the Envoy DM fix).
  The `stronghold mcp` servers run the newer binary.

## Ranking

| # | Idea | Size | Value | Builds on |
|---|------|------|-------|-----------|
| ★1 | Review Bench: a separate tab for PRs waiting on Karl | M | very high | review_queue, egui_dock |
| ★2 | Restart to update | S | high | Settings build line, health |
| ★3 | Wrap up done dwarves | M | high | agent reports, finish_session, clean_worktrees |
| 4 | Waiting on Karl is not stalled | S | high | whip rules |
| 5 | Calm the whip before dry run goes off | S | high | myr-tp5.7 |
| 6 | Never show a raw handle | S | medium-high | agent_reports, model labels |
| 7 | One agent identity, so coordinators stop looking unreachable | S–M | medium-high | detect, forwarder |
| 8 | Keep history out of the counts | S | medium | `is_history` |
| 9 | Make "notifications denied" loud | S | medium | health, myr-5cg |
| 10 | Quota-aware dwarf starts | S–M | medium | quota poller, spawn dialog |
| 11 | Karl's to-do list | M | medium-high | report kinds, Audience |
| 12 | Start a dwarf from anything | S–M | medium | spawn dialog, Linear pane |
| 13 | Failed-task digest per run | S–M | medium | forwarder, attention |
| 14 | Fewer trips to Orca | M | medium | terminal input, Orca review |
| 15 | Clan chronicle | M | medium | finished.jsonl, review queue, standup |
| 16 | Ship-it celebrations | S–M | delight | state pops, death frames, Treasury |

---

## ★1 Review Bench: a separate tab for PRs waiting on Karl (M)

**Problem.** Karl calls this a real pain point: pending reviews are hard to find because they
are mixed in with everything else. In the code:

- The queue is a collapsing "Ready for review (N)" section inside the King's Details pane
  (`src/ui/review.rs:142-178`). It only shows while the King is selected. It shares the pane
  with gates, the needs-input and stalled lists, runs, the whip, quotas, the playbook and
  broadcast (`src/ui/king.rs:120-218`). Its height is capped at 30% of the window
  (`src/ui/review.rs:178`).
- The top-bar "Review N" badge selects the King and opens that section
  (`src/ui/review.rs:379-390`). The Cmd+K "Review queue" action has no shortcut
  (`src/ui/commands.rs:172-177`). The hold's Treasury room is decorative and only holds PRs
  whose agent is a live, idle dwarf.
- Rows are sorted newest mark first (`src/review/queue.rs:265`). The oldest PRs, #8922 at 13
  days and #8952 at 10 days, sink to the bottom. Age is small grey text with no threshold.
- Ankra's verdict is plain text, coloured only when it is stale. "Changes requested" looks the
  same as "approved".
- The count includes PRs whose marker says `not_ready`, because `is_visible` ignores the
  marker (`src/review/queue.rs:251-256`). realtime#869 counts as ready for review.
- Review notifications are Info toasts, mixed in the Notifications pane with needs-input,
  escalations, agent alerts, Envoy and Lorekeeper events.

**Idea.** A dock tab that holds only PRs waiting on Karl, built on the existing review queue
data.

*Where it lives*

- A new `Pane::Reviews` tab in `src/ui/dock.rs`, next to `Notifications`, `Envoy` and `Linear`.
  By default it is tabbed with Details, so it gets a full column instead of 30% of one. Karl can
  drag it anywhere, and the layout persists like the other panes.
- The top-bar badge focuses this tab instead of selecting the King. Cmd+R toggles it (free
  today in `src/ui/keys.rs`). The Cmd+K action is renamed "Reviews" and takes the same
  shortcut. Clicking the Treasury room in the hold opens it too.
- The King column keeps one line: "4 PRs waiting · Open Reviews".

*What each row shows (two lines)*

1. A state dot, `repo#number` and the title as a link that opens the PR in the browser, and
   the age since the mark as a chip. The chip is plain under a day, amber from 1 to 3 days and
   red after 3 days.
2. Chips:
   - **CI**: `✓ 18`, `✗ 2 failing` or `◌ running`.
   - **Ankra**: `approved` (green), `comments` (neutral) or `changes requested` (red). When
     Ankra reviewed an older commit, the chip turns amber with `↻ old head` and a tooltip
     naming both SHAs.
   - **Marker**: `ready`, `not ready` (grey), `↻ stale` when the marker is on an older head,
     or `no marker`.
   - `pushed since review` and GitHub's review decision, when set.
   - **Agent**: a link that selects the dwarf. If the agent is gone, the chip says
     `agent gone` and offers *Start dwarf on PR* (idea 12).

   Actions on the right: *Open*, *PR in Orca*, *Reviewed* and *Dismiss*. The agent's one-line
   summary sits under the row, cut to one line, and expands on hover.

*Sections and sort order*

- **Ready.** The marker is ready or absent, CI passes, and Ankra hasn't requested changes on
  the head. Oldest first, so whatever has waited longest is on top.
- **Needs a look.** CI is failing, Ankra requested changes, the Ankra verdict or the marker is
  stale, or commits were pushed since the review. Oldest first. Each row leads with the reason,
  for example "Ankra: changes requested".
- **Not ready.** The marker says `not_ready`, or the PR is still a draft. Collapsed by default.
- The badge counts **Ready** only. "Needs a look" shows as a second amber number:
  `Review 1 · 2`.

With today's queue the tab would show:

- **Ready**: depict#8922 (13 d, red). Its marker is absent, CI passes and Ankra left comments.
- **Needs a look**:
  - depict#8952 (10 d): the marker is stale.
  - depict#10547 (17 h): Ankra requested changes on the head.
- **Not ready**: realtime#869 (7 d).

Nothing else goes in the tab: no gates, reports or alerts.

*Fixes that come with it*

- Compute the section in `src/review/view.rs` as one tested `needs_attention`-style function.
  `review_queue` over MCP returns the same section, so the King and the tab agree.
- *PR in Orca* fails when the marking terminal is gone ("The marking or selected terminal is no
  longer live", `src/orca/review.rs:229`). Resolve the worktree by branch instead.
- Send the "ready for review" toast when a PR enters **Ready**, not at mark time, which is
  before CI and Ankra are known (`src/app/review.rs:123-131`).

**Touches:** `src/ui/dock.rs`, a new `src/ui/reviews.rs` (moving most of `src/ui/review.rs`),
`src/review/view.rs`, `src/review/queue.rs`, `src/orca/review.rs`, `src/ui/commands.rs`,
`src/ui/keys.rs`, and the Treasury click in `src/ui/farm/mod.rs`. myr-tp5.12 (ready marker
detection) fits in naturally, but this idea doesn't depend on it.

## ★2 Restart to update (S)

**Problem.** Karl's open Stronghold is two days old and is missing five merges. A newer build
has been installed since 10-20 15:48 and has never been launched. The MCP servers use the new
binary and the window uses the old one, so the two disagree. `king_inbox` (MCP, reads the file)
lists 12 open reports, but `attention_queue` (asks the window) lists one, because the old
window has never read `agent-reports.json` (`src/control/server.rs:139-145`). Nothing shows the
skew: `ping` returns only `CARGO_PKG_VERSION`, and the build commit
(`STRONGHOLD_GIT_COMMIT`) is only printed in Settings › General
(`src/ui/settings/general.rs:28-29`). Every dwarf's done report ends with "run just install and
reopen Stronghold". That step is easy to skip, and when it is skipped the merged work never
reaches Karl.

**Idea.**

- The window compares its own build commit with the binary on disk (path and mtime) and with
  the `main` HEAD of `~/repo/saker/myrstack`.
- If a newer binary is installed, a top-bar pill says "Update ready · Restart". Restarting
  saves the layout and reopens the app.
- If `main` has merges that aren't built yet, the pill says "3 merges not installed". It lists
  them and offers *Install & restart*, which runs `scripts/install.sh` in the background and
  shows the log if it fails.
- `ping` and `health` report the window's commit, so MCP clients and the King can say "the
  window is behind" instead of returning confusing data.
- Optional: after a merge, a dwarf's done report could carry `requires_restart: true`, so the
  pill names who is waiting on it.

**Touches:** `src/control/server.rs`, `src/health.rs`, `src/ui/health.rs`, the top bar in
`src/app.rs`, and `scripts/install.sh` (it already sets `STRONGHOLD_GIT_COMMIT`).

## ★3 Wrap up done dwarves (M)

**Problem.** Finished dwarves don't leave.

- Nine `done` reports are unacknowledged, the oldest 42 h old. The playbook tells dwarves to
  report, stay, and leave through `finish_session` once Karl says go. Only 7 sessions have ever
  done that.
- A done report doesn't change the node's state (`src/model/mod.rs:500-508`). The dwarf sits
  Idle with a ✓ badge, and its terminal stays open.
- An open terminal blocks worktree cleanup ("live terminal", `src/worktrees.rs:580`). Idle
  finished dwarves therefore hold their worktrees: 56 exist today, and scheduled cleanup is
  off.
- Acknowledging a report (✕ or digit 0) only drops the card
  (`src/ui/agent_reports.rs:42-49`, `src/app/attention.rs:35-40`). There is no bulk action, and
  cards show no age.
- After a restart, the Audience room will fill with 12 dwarves at once (`src/attention.rs:69-87`
  turns every unacknowledged report into an entry).

**Idea.** Turn "acknowledge" into "wrap up" and make it one click, alone or in bulk.

- Each done card gets a split button:
  - *Acknowledge*: today's behaviour.
  - *Wrap up*:
    - If the terminal is live, send it the protocol line "Karl says you can go", which makes
      the dwarf call `finish_session` with `approval: user`.
    - If the terminal is dead, close it.
    - If the work is merged, queue the worktree for cleanup. That is the myr-tp5.13 action,
      under its ancestor guard.
  - *Park*: for dwarves Karl wants to keep.
- A **"ready to wrap"** mark in the hold, for an idle dwarf with a done report whose worktree
  is clean, and either merged or pushed with no open PR.
- *Wrap up all done (n)* in the Audience header shows the plan first, like `close_agents` with
  dry_run. *Acknowledge older than 24 h* is there for the rest.
- Cards show their age ("42 h"). Done reports older than a day move under a "Waiting to wrap"
  fold, so new questions stay on top.

**Touches:** `src/ui/agent_reports.rs`, `src/app/attention.rs`, `src/attention.rs`,
`src/finish.rs`, `src/close.rs`, `src/park.rs`, `src/worktrees.rs` (facts only), and the hold
marks in `src/ui/farm/layout.rs`. Builds on myr-tp5.13.

## 4 Waiting on Karl is not stalled (S)

**Problem.** The Shopify recs coordinator (run_24b0e4293ae0) finished its only task and has
been waiting since yesterday for Karl to merge #10547, which is in the review queue. The whip
escalated it with "coordinator idle … finished task(s) with no follow-up", and that escalation
is one reason the whole clan reads **stalled**. The whip's input has only the poll, the
needs-input handles and the parked handles (`src/whip/runner.rs:41-48`). It knows nothing
about the review queue, `merge_ready` or done reports. `holding:` is worked out again on every
tick from the newest coordinator message, and any later message clears it
(`src/whip/progress.rs:252-258`, `:683`).

**Idea.** Give "waiting on Karl" a single definition and let the whip skip it:

- a PR of the node in the review queue,
- an unmerged `merge_ready`,
- an unacknowledged done report,
- a pending gate,
- an open question or blocker.

These nodes get a calm "waiting on Karl" mark (the PR-ready mark already exists) and never
count toward a stalled clan. A coordinator's `report_to_karl` or `mark_pr_ready` counts as
activity.

**Touches:** `src/whip/runner.rs` (`WhipInput`), `src/whip/rules.rs`, `src/whip/progress.rs`,
`src/model/king.rs`, and `feed_whip` in `src/app.rs`. The Inspector work (myr-o0jb.1 "sticky
review holds") should share this definition rather than add a second one.

## 5 Calm the whip before dry run goes off (S)

**Problem.** One Codex worker went nudge → nudge → escalate at least six times in 20 hours
(whip log seq 49–77). The ladder only forgets a target when its finding disappears for a single
60 s tick (`src/whip/engine.rs:152-154`). A needs-input flicker or one line of output resets it.
In dry run each round still marks the node Stalled (`src/whip/runner.rs:299`, `src/app.rs:1238`).
With dry run off (myr-tp5.7), Karl would get a pop-up and the worker two nudges per round. Also,
the nudge #2 fallback types text and Enter into the terminal (`src/whip/engine.rs:214`,
`src/whip/actions.rs:357`) without the liveness check the forwarder does. It could type into a
bare shell.

**Idea.**

- Keep a target's ladder state for N ticks after the finding disappears.
- Double the cooldown on each repeat escalation of the same target.
- Allow one escalation notification per target per episode.
- Guard terminal nudges with the same session-live check the forwarder uses.

Do this as a precondition of myr-tp5.7.

**Touches:** `src/whip/engine.rs`, `src/whip/actions.rs`, `src/whip/rules.rs`.

## 6 Never show a raw handle (S)

**Problem.**

- Alert titles read "✓ term_902dc290-…" and "! term_3a06e6a5-…" although Stronghold knows those
  dwarves as "Envoy DM scope fix" and "Recs v2 editor PR". `Report::new` seeds the label with
  the terminal handle, because the MCP process doesn't know the node
  (`src/agent_reports.rs:49-50`). `notice()` freezes `"{badge} {label}"` into the title
  (`src/agent_reports.rs:116-118`). The window later resolves `agent_label` but never rewrites
  the title.
- The labels on the reports themselves are only repaired by a window running the new code
  (`src/attention.rs:215-223`). Four of the twelve are still handles.
- Labels also drift: the coordinator labelled "Borastapeter similar recs" now runs "Recs
  metafield filters on metaobject and product references". Coordinator labels come from the
  worktree's display name, which is set once at spawn (`src/model/mod.rs:756-772`).

**Idea.**

- Resolve the label at write time. The MCP process can ask the window over the control socket,
  or fall back to the worktree display name, then the branch, then the task title.
- Build alert titles from the resolved label when the alert is shown, not when it is stored.
- For coordinators, show the run objective's short form as the label, with the worktree name
  as the subtitle.

**Touches:** `src/agent_reports.rs`, `src/mcp/king_inbox.rs`, `src/notify/agent.rs`,
`src/model/mod.rs`, `src/model/label.rs`.

## 7 One agent identity, so coordinators stop looking unreachable (S–M)

**Problem.** Two unread alerts say the coordinators of run_3760bec0228b and run_bb8636eb0993
are "unreachable … no live Claude session". `list_agents` shows both as live Claude sessions.

- The forwarder's check reads Orca's raw `agent_identity` and requires a Claude-looking screen
  (`src/whip/forward.rs:194-196`, `src/detect.rs:423-453`). The node display patches a null
  identity from the hook session map (`src/model/mod.rs:293-299`). The two sources disagree.
- Several live coordinators have `agent=null` from Orca. The screen markers don't include the
  "auto mode on" footer Karl's sessions show.
- The same raw identity gates the needs-input sampler (`src/poller.rs:268-282`), Codex rollout
  mapping and Envoy delivery (`src/app/envoy.rs:1807`).
- The alert can't say which check failed.

**Idea.**

- One `effective_identity(node)` helper (Orca, then hooks, then rollouts) used by the
  forwarder, sampler, whip and Envoy.
- Add the auto-mode footers to the markers.
- Put the handle and the failed check in the "unreachable" alert, for example "screen ends in
  a shell prompt" or "no coordinator resolved".

**Touches:** `src/detect.rs`, `src/whip/forward.rs`, `src/whip/engine.rs`, `src/model/mod.rs`,
`src/poller.rs`, `src/app/envoy.rs`.

## 8 Keep history out of the counts (S)

**Problem.** Three dead dispatch nodes from run_bb8636eb0993, all labelled "Recs progress
pipeline", are still listed next to the live worker that replaced them. Failed and done dispatch
records never expire (`src/model/mod.rs:305-322`). Only released workers fade after 10 min. The
hold already hides them with `is_history` (`src/ui/farm/layout.rs:785-790`). The sidebar,
Cmd+K search, `list_agents`, `clan_status` and the King's "31 dwarves" headline still count
them (`src/model/king.rs:38-46`), along with ghost done-report nodes.

**Idea.**

- Apply `is_history` in the snapshot, so counts and lists agree with the hold.
- Fold superseded attempts into a "3 earlier attempts" chip on the live worker, which opens
  their failure reasons.
- `list_agents` gains `include_history=false` by default.

**Touches:** `src/model/mod.rs`, `src/model/king.rs`, `src/ui/sidebar.rs`, `src/ui/search.rs`,
`src/mcp/tools.rs`.

## 9 Make "notifications denied" loud (S)

**Problem.** `health` says macOS notifications are denied for Stronghold. Native posts fail
(`src/notify/native.rs:256-257`). Alerts still reach the inbox, and in-app toasts show for 8–20
seconds (`src/ui/notifications.rs:40-46`), but with Stronghold in the background Karl sees
nothing. The only signs are an amber "● 1 issue" dot and a red line deep in Settings ›
Notifications.

**Idea.**

- The first time native delivery is denied, show a sticky banner with *Open System Settings*.
  It deep-links to the Notifications pane and is re-checked when Stronghold comes to the front.
- While native delivery is off, show the count of open questions and blockers in the Dock
  badge, so Karl sees waiting work from any app (`sync_unread_badges` already exists in
  `src/app/notifications.rs`).

**Touches:** `src/health.rs`, `src/ui/health.rs`, `src/app/notifications.rs`,
`src/ui/notifications.rs`. Builds on myr-5cg.

## 10 Quota-aware dwarf starts (S–M)

**Problem.** Claude weekly is at 83% while the Dwarves default is `opus` with effort `xhigh`.
Nothing uses quota state: no warning in the spawn dialog, nothing in the King's prompt beyond
the tool name (`src/chat/config.rs:54`), nothing in the whip. The spawn form always starts on
Claude (`src/spawn/mod.rs:49-51`), and there is no default-agent setting. The top-bar chip shows
only the highest window that isn't stale (`src/quota.rs:58`). When a window's reset time passes,
the chip can fall back to a lower window and hide a weekly warning.

**Idea.**

- A line in the spawn dialog: "Claude weekly 83%, resets 19:00 · Codex 27%", plus a one-click
  *Use Codex*.
- A Settings rule: above X% Claude weekly, new dwarves default to Codex and coordinators to
  Sonnet.
- One notification when a window crosses 80% or 95%.
- Quota lines go in the King's and coordinators' context, so they pick cheaper workers without
  being asked.

**Touches:** `src/ui/spawn.rs`, `src/spawn/settings.rs`, `src/quota.rs`, `src/chat/config.rs`,
`src/notify.rs`.

## 11 Karl's to-do list (M)

**Problem.** Some asks are tasks, not questions:

- "run `gcloud auth login` once" (Recs recompute progress),
- "add the localhost:9350 callback to the portal Auth0 app" (Recs v2 editor PR),
- "add Florian's DM id to ENVOY-CONTACTS.md" (Envoy).

Today these arrive as `blocked` reports, `notify` alerts or plain text. They sort in one bucket
with questions (`src/agent_reports.rs:106`, `src/attention.rs:161`). Nothing tells the dwarf
when Karl has done the step, so the agents poll every 10 minutes.

**Idea.**

- A `todo` report kind (or `blocked` with `action`): a checklist item with the exact command or
  link.
- *Done* sends "Karl did it: <item>" to the dwarf, which then continues straight away.
- *Snooze 1 h*.
- A separate "For Karl to do" list above the Audience, with the count in the top bar.
- A command item can have *Run in terminal* once the bang-commands work lands.

**Touches:** `src/agent_reports.rs`, `src/attention.rs`, `src/ui/agent_reports.rs`,
`src/mcp/tools.rs` (report_to_karl schema), and the protocol's _Reporting_ section.

## 12 Start a dwarf from anything (S–M)

**Problem.** The New dwarf dialog starts empty every time:

- no templates,
- no recent prompts,
- no per-repo defaults,
- no memory of the last repo, agent or mode.

The form also keeps the prompt after launch (`src/ui/spawn.rs:351`), so a second ⌘↩ in Worktree
mode would start the same work twice. The Linear pane's only action is *Send to King*
(`src/ui/linear.rs:119`). Review rows whose agent is gone offer no way to hand them to someone.

**Idea.**

- *Start dwarf* on Linear issues, review rows, reports and Envoy events. Each opens the dialog
  pre-filled with repo, label, Linear key, link and a kickoff from KICKOFF-TEMPLATE.
- The dialog remembers repo, agent and mode, keeps the last 10 prompts under ↑, and clears
  the prompt after a launch.

**Touches:** `src/ui/spawn.rs`, `src/app/spawn.rs`, `src/ui/linear.rs`, `src/ui/review.rs`,
`src/persist.rs`, `src/playbook/fill.rs`.

## 13 Failed-task digest per run (S–M)

**Problem.** run_bb8636eb0993 has 5 of 7 tasks failed. Truly failed tasks:

- are never retried,
- are never reported to Karl,
- show only as a "5 failed" count in the sidebar and in MCP summaries.

The whip's one related rule ("finished task(s) with no follow-up", `src/whip/rules.rs:310`)
clears on any later coordinator message. `alive_after_failure` (`src/clan.rs:132`) only covers
Codex launch races.

**Idea.**

- When a run gets a failed task that is not retried within 15 minutes, send the coordinator one
  digest event ("2 failed, no retry: <reasons>").
- Add a line to the run's sidebar card with *Show failures*.
- After an hour, raise an attention entry for Karl.

**Touches:** `src/whip/rules.rs`, `src/whip/forward.rs`, `src/attention.rs`,
`src/ui/sidebar.rs`.

## 14 Fewer trips to Orca (M)

**Problem.** Karl still leaves Stronghold for common steps:

- The terminal input knows only:
  - text and Enter,
  - Esc, Tab and Space,
  - digits and arrows,
  - Ctrl-C (`src/actions.rs:26-52`).

  There is no y/n letter, Shift-Tab (Claude's mode toggle), other Ctrl chords or scrollback,
  because only the current screen is read (`src/poller.rs:166`).
- Report links open in the default browser (`src/app/attention.rs:45`), not in an Orca tab.
- *PR in Orca* needs the marking terminal to be live (idea 1).

**Idea.**

- Add the missing keys to the input bar, with a key strip under prompts.
- Add a scrollback view backed by `terminal read` with an offset, or by the transcript for
  Claude.
- Open report and alert links in an Orca browser tab when the dwarf has a worktree.

**Touches:** `src/actions.rs`, `src/ui/terminal.rs`, `src/orca/*`, `src/app/attention.rs`.

## 15 Clan chronicle (M)

**Problem.** There is no history in the UI:

- `finished.jsonl` has 7 lines.
- The Closed (n) menu is in memory only.
- The review queue keeps resolved entries for 14 days but never shows them
  (`src/review/queue.rs:27`).
- Merged PRs vanish 5 minutes after the merge.
- `standup` assembles merges, reports and completed tasks, but only as MCP text.

Karl can't see what the clan shipped this week, or what happened while he was away.

**Idea.**

- An append-only `history.jsonl`: finishes, acknowledged reports, merges, failed runs.
- A "Chronicle" dock tab grouped by day, with filters by repo and dwarf.
- When Stronghold comes to the front after an hour away, or after the laptop sleeps, a small
  "While you were away" card: 2 merged, 3 new reports, 1 question, 1 run failed.
- Standup reads the same file.

**Touches:** a new `src/history.rs`, `src/review/queue.rs`, `src/finish.rs`, `src/ui/dock.rs`,
`src/mcp/standup.rs`.

## 16 Ship-it celebrations (S–M)

**Problem.** The hold has good animation machinery: state pops, death frames, rubble, camera
wobble, daylight. But the moments Karl cares about pass silently. Pops fire only when a node
goes from working to done or idle (`src/ui/state_pop.rs:46`). A merged PR or an acknowledged
report gets nothing.

**Idea.**

- When a review-queue PR merges, its dwarf carries a gold ingot out of the Treasury to a vault
  on the surface, with a bell (pop sounds setting). The vault's pile grows with the week's
  merges and resets on Monday.
- On *Wrap up* (idea 3), the dwarf tips its hat and walks out of the Audience, reusing the
  death-frame timing without the fall.
- A small plaque per dwarf, "3 reports shipped", from the chronicle (idea 15).

**Touches:** `src/ui/state_pop.rs`, `src/ui/farm/pops.rs`, `src/ui/farm/death.rs`,
`src/ui/farm/attention.rs`, `src/ui/farm/mod.rs` (Treasury), and merge detection in
`src/review/`.

---

## Bugs found on the way

Each is worth a bead whether or not the ideas go ahead.

1. Alert titles freeze the raw handle (`src/agent_reports.rs:116-118`), although the label is
   resolved later (idea 6).
2. The review badge and count include PRs with a `not_ready` marker
   (`src/review/queue.rs:251-256`).
3. *PR in Orca* and *Uncommitted changes in Orca* fail once the marking terminal is gone
   (`src/orca/review.rs:229`).
4. The whip's nudge #2 types into a terminal without a liveness guard
   (`src/whip/actions.rs:357`). Fix it before myr-tp5.7.
5. The forwarder uses raw Orca identity while the node display uses the hook-patched identity
   (`src/whip/forward.rs:194` vs `src/model/mod.rs:293`).
6. The New dwarf dialog keeps its prompt after launch (`src/ui/spawn.rs:351`).
7. The quota chip can hide a weekly warning once a window's reset time passes
   (`src/quota.rs:58`).
8. Possible frame hitch: `refresh_reports` holds a blocking flock on `agent-reports.json` on
   the UI thread (`src/agent_reports.rs:159`, `src/app.rs:1257`). Not confirmed.

## How this was gathered

Read-only, on 2026-10-22:

- **Stronghold MCP**: `clan_status`, `list_agents`, `attention_queue`, `king_inbox`, `alerts`,
  `review_queue`, `whip_status`, `health`, `quotas`, `automations` and `gates`.
- **Saved state**: the files in `~/Library/Application Support/Stronghold`.
- **Code**: three Sonnet subagents read it at 75858ed:
  - attention and clutter,
  - the whip and state detection,
  - reviews, quotas, spawning and Orca.

  I spot-checked the key line references. Nothing was started, sent or changed in the clan.
