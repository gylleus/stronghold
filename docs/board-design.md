# The Board: cards, coordinators and checks

Status: design agreed with Karl on 2026-11-30 and revised on 2026-12-07: a coordinator owns each
card, a card is one task that may need several PRs, nobody is assigned to a lane, and epics sit
outside the lanes. Step 1 is built (bead `myr-seng.1`, 2026-12-02; how to use it:
[board.md](board.md)), and agents can add and move cards since 2026-12-03 (bead `myr-seng.2`);
the later steps are not. Rows marked **(default)** are Ulf's fill-ins, starting points Karl can
change. Bead `myr-seng`. Written by Ulf Lanewright (Karl's AI agent).

## What it is

The Board is one global board of cards. Each card is one **task**, and one **coordinator** owns it
from To do to Done, the way a coordinator owns a campaign today. A task may need several PRs, and
nobody can tell how many before the work starts. So the coordinator adds **tracks** as it goes:
each track is a branch in its own worktree (with a PR on GitHub repos), built by a Codex worker.

Lanes show where a card is and who it's waiting on. No agent is assigned to a lane. Stronghold
adds the steps an owner shouldn't do for itself: when the coordinator says a track is ready, a
fresh **reviewer** checks it, and a QA dwarf too when the card has the `needs-qa` label. You own
the start (a card goes into To do because you or the King put it there). Merging follows the
card's **merge policy**: either you merge each track, or the coordinator does.

Today each coordinator tracks its own work and decides what happens next. On the Board, the
routing between owner and checks (who's next, waking the coordinator, the bounce limit, which
lane the card is in) is deterministic Rust rules. This follows the playbook's token rule that no
agent sits watching for events.

## Decisions

| Question | Decision |
|---|---|
| Shape | Option C, a hybrid. Stronghold owns cards, lanes, rules and claims. A card can link to a Linear issue. Some lanes are fed by facts Stronghold already tracks (PR state, CI, Ankra, merges). |
| Where it lives in the UI | A view of its own, next to the hold's 2D and 3D views and the file viewer: `2D \| 3D preview \| Board`. It can pop out into a window like Files. |
| Scope | One global board. Repo and project **tags** filter it. |
| One card, one task | A card is one task, like a coordinator's campaign today. It may need several **tracks**, and the coordinator adds them as the work shows it needs them (Karl, 2026-12-07). Work that is really a different task becomes a new card in Backlog. |
| Who works on a card | A **coordinator** owns each card for its whole life (Karl, 2026-12-07). A Codex **worker** builds each track. A fresh **reviewer**, and QA when asked for, check each round of each track; Stronghold starts them. No agent is assigned to a lane. |
| Review | Each track is reviewed on its own, when the coordinator says it's ready. Workers on Board cards don't run today's review subagents; the reviewer step replaces them, so review isn't paid for twice (Karl, 2026-12-07). Gates still run before review. |
| Sending tracks back | A reviewer may send a track back with findings. The **bounce limit** counts rounds per track, set under Settings → Board, default **3**. Past it, the card gets the Needs Karl flag and you get an attention report. |
| Lanes follow the tracks | **(default)** From In progress on, a card sits in the lane of its least advanced unmerged track: **In progress** while a track is being built or fixed (or none exists yet), **In review** while the rest wait on a reviewer, **Ready to merge** while the rest wait to be merged, **Done** once the coordinator says the task is complete and every track is merged or closed. So the lane tells you who the card is waiting on. You can still drag a card; its next track change puts it back where its tracks say. |
| Starting work | Stronghold picks up cards from **To do** automatically and starts a coordinator for each, within a cap on cards in progress and a quota check. A card is picked up only if you or the King put it in To do; the King acts only when you ask. A card a dwarf put in To do waits for you (Karl, 2026-12-07). |
| Who merges | A **merge policy** per repo or project tag, set in Settings → Board, applied to each track. `karl`: you merge each track. `agent`: the coordinator merges each track once it has passed review and its facts hold. A card with several tags gets the strictest policy among them, and an untagged card gets `karl`. **(default)** `stronghold` → `agent` (as AGENTS.md says today); every other repo → `karl` (as the playbook says). |
| Closing a card | Done closes the card. It stays in the Done lane for 14 days, then it's archived. Agents never delete Linear issues; a linked issue moves to Done. |
| Default lanes | Backlog → To do → In progress → In review → Ready to merge → Done, plus a **Needs Karl** flag. Default labels: `needs-review`, `needs-qa`. You can change all of them. |
| Instructions | Markdown in the playbook, served by `get_playbook`: the coordinator's rules for Board cards in `AGENT-FLEET-PLAYBOOK.md`, and one file per check (`playbook/checks/review.md`, `qa.md`). Everything else lives in Settings → Board. |
| Epics | Outside the lanes: a static reference to an overarching issue, with a status you set by hand. A card can link to one epic, and the Board can be filtered by epic. No agent works on epics (Karl, 2026-12-07). **(default)** An epic also shows how many of its cards are Done, as information only. |
| Agent-created cards | The King and dwarves create cards with `board_create_card`. A card lands in **Backlog** unless the agent names another lane (Karl, 2026-12-03). The card records who made it. |
| Agents moving cards | **(default)** Agents move cards with `board_move_card`, with a note that goes in the history under their name. Until step 2's lane rules, nothing checks a move. The tool and the playbook tell agents to move only cards they made or ones you asked them to move. Once lanes follow the tracks (step 4), coordinators rarely need to move cards. Agents can't edit or delete cards. |
| Runs | A card is one Orca Run (Karl, 2026-12-07). A Run is Orca's container for one coordinator's objective: its tasks, their worker dispatches, the messages between them, and your decision gates. Each track is a task in the card's Run, so dispatch, the bus, Stronghold's `Clan event` wake-ups, the whip and gates work as they do today. Stronghold links the card to its Run and reads track states from it. Runs outside the Board keep working. |
| Store | **(default)** `<data dir>/board.json`, written atomically. This matches `review-queue.json`. |

## Concepts

- **Card.** One task that lasts across agents. It has:
  - a title and description;
  - one lane, labels, and tags (repo and project);
  - an optional Linear issue;
  - an optional epic;
  - `blocked_by` card ids;
  - once work starts, its coordinator, its Run and its tracks;
  - its dwarves: coordinator, workers, reviewers (live, parked, and ghosts);
  - whether the coordinator has said the task is complete;
  - a history: moves, tracks, review verdicts, findings, notes, who did what and when.
- **Track.** One branch in its own worktree, with its PR on GitHub repos, built by one Codex
  worker. It is a task in the card's Run, the playbook's "one track = one worktree". Each track
  has its own review rounds, bounce count and merge.
- **Lane.** A column that shows where a card is. You move cards through Backlog and To do;
  entering To do starts pickup. From In progress on, the card follows its tracks. Each lane lists
  the moves agents may make into it.
- **Label.** A tag on a card that can start a check. Example: on a card with `needs-qa`, each
  track that passes review also gets a QA dwarf.
- **Tag.** A filter, not a trigger: a repo (`stronghold`, `recommendations`) or a project. A tag
  also carries the merge policy (`karl` or `agent`).
- **Epic.** A reference to an overarching issue, kept outside the lanes. You set its status by
  hand. Cards link to it, and the Board can be filtered by it. No agent works on it.
- **Needs Karl.** A flag, not a lane. It means a track hit the bounce limit, a merge failed, an
  agent is blocked, or a gate is waiting. The card stays in its lane and shows up in your
  attention queue.

## Card lifecycle

```
Backlog ──Karl or King──▶ To do ──pickup──▶ In progress · In review · Ready to merge ──▶ Done
                                            └── the lane of the least advanced unmerged track ──┘

A track:   building ──coordinator: ready──▶ in review ──pass──▶ waiting to merge ──merge──▶ merged
              ▲                                 │
              └──────── findings (≤ limit) ─────┘
```

- **Pickup.** On each tick, the engine picks eligible cards from To do. A card is eligible when:
  - it isn't claimed;
  - you or the King put it in To do;
  - every card in its `blocked_by` is Done;
  - fewer cards than the cap are in progress;
  - quota is OK.

  The engine picks oldest first, or by priority once cards have one. It claims the card and
  starts its coordinator with `spawn_session` (`coordinator: true`), briefed with the card. The
  coordinator creates the card's Run, plans the first track or tracks, and dispatches a Codex
  worker for each.
- **Building a track.** The worker builds, opens the PR and gets the gates green, then sends
  `worker_done`. Stronghold wakes the coordinator, which checks the result and says the track is
  ready for review. Between events the coordinator is idle; Stronghold wakes it.
- **Reviewing a track.** A fresh reviewer reads the card, the track's diff and its earlier
  rounds' findings, and records a verdict on the head commit:
  - **Changes needed:** the findings go on the card and the track's bounce count goes up.
    Stronghold wakes the coordinator, which sends the findings to the same worker in a new
    dispatch (the worker keeps its context).
  - **Pass:** Stronghold wakes the coordinator. It runs today's merge gate for that track
    (rewrites the PR description, sets the ready marker). The track then waits to be merged.
    It counts as ready only with a passing verdict on its head commit and, for GitHub repos, a
    review queue that says Ready: CI green and an Ankra verdict on the head commit.

  Either way, the reviewer then finishes.
- **Merging a track** follows the merge policy:
  - **`karl`:** you. GitHub repos: you merge the PR, as today; the review queue lists it.
    Local-merge repos: the track's Merge button on the card.
  - **`agent`:** Stronghold wakes the coordinator. It merges the way the repo's AGENTS.md says:
    for Stronghold, rerun the gates, then `merge --no-ff` into local main, and on a conflict,
    merge main into the branch and fix it. If the merge fails, the card gets the Needs Karl flag.
- **More tracks.** While the card is open, the coordinator can add tracks at any time, for
  example a follow-up PR that the first one showed was needed. Tracks can run side by side or one
  after another; the coordinator orders them inside its Run as it does today.
- **Done.** The coordinator says the task is complete once it needs no more tracks. When every
  track is merged or closed, the card moves to Done:
  - The coordinator releases its workers and removes each worktree only if the safety check
    passes: the branch is merged and nothing is uncommitted. Otherwise the worktree is kept and
    flagged.
  - The coordinator finishes. Its ghost and its workers' ghosts are linked from the card.
  - Reopening a Done card starts a fresh coordinator, briefed from the card history.

## Who works on a card

| Role | Agent | Lives | Started by |
|---|---|---|---|
| Coordinator | Claude, as Settings → King → Dwarves says for coordinators | The card's whole life, idle between events | Stronghold, at pickup |
| Worker | Codex, as Settings → King → Dwarves says for workers | One per track, until it merges; a new dispatch for each round of findings | The coordinator |
| Reviewer | **(default)** Opus | One round of one track | Stronghold, when the coordinator says a track is ready |
| QA | **(default)** Opus, with headless browser tools | One round of one track | Stronghold, when a track passes review on a card with `needs-qa` |

Settings → Board holds the cap on cards in progress **(default 3)**, the cap on checks running at
once **(default 2)**, the bounce limit, the check models, and each lane's allowed moves.

**Why a coordinator owns each card.** Karl's call (2026-12-07). One agent answers for the task
from start to finish, however many PRs it turns out to need, as a coordinator does for a campaign
today. Claude plans and judges while Codex builds, which is the King's rule for code. The
coordinator keeps the task's context across tracks, review rounds and worker restarts, and running
the card as a Run reuses the dispatch machinery that already works. The cost is at least two
agents per card. The coordinator is idle between events, so it spends tokens only when something
happens.

**Why checks are fresh dwarves.** Startup is cheap in tokens: the tool definitions and most of
the system prompt come from the cache. What a dwarf does pay in full is reading the card, the
diff and the files. That's worth paying once per round, because independence is the point of a
check: the reviewer didn't write the code and gets no brief from the author.

**Why no agent per lane.** Every handoff between lane agents means re-reading the whole context
and losing what the previous agent knew. Nobody owns the card, so it's unclear who fixes red CI or
answers your question. A standing lane agent's context grows with every card, its reviews are
biased by earlier cards, and one stuck card blocks the whole lane.

## Engine and tools

- **Engine.** Rust, in the existing poller loop, with no agent watching. Each tick it:
  1. reads facts: dwarf states, the tasks in each card's Run, review verdicts, review-queue
     entries, merges, Linear changes for linked cards;
  2. moves each card to the lane its tracks say;
  3. starts coordinators for eligible cards, and checks for tracks that are ready;
  4. wakes coordinators when one of their tracks changes state.

  A card is claimed by its coordinator. The claim is released when the coordinator finishes,
  fails or is closed. If it fails, the card gets a note and the Needs Karl flag; it is never
  retried silently.
- **MCP tools** (for coordinators, checks and the King):
  - `board {lane?, tag?}`: a list view (built).
  - `board_create_card {title, description?, lane?, labels?, tags?}`: lands in Backlog unless
    a lane is named (built). Later: `epic?`, `blocked_by?`.
  - `board_move_card {id, lane, note?}` (built, unchecked). From step 2 it's checked against
    the lane's allowed moves, and a refusal explains why.
  - `card_request_review {id, track}`: the coordinator says a track is ready; Stronghold starts
    a fresh reviewer. A track is its Run task or its branch.
  - `card_review {id, track, verdict: pass|changes, findings?}`: a reviewer's verdict on the
    track's head commit.
  - `card_complete {id, note?}`: the coordinator says the task needs no more tracks.
  - `board_card {id}`: the card with its tracks and history.
  - `card_note {id, text}`: adds to the history.
  - `card_label {id, add?, remove?}`.
- **Existing parts reused:**
  - **Orca Runs and the bus** carry the coordinator's dispatches and its workers' reports, and
    Stronghold's `Clan event` lines wake it, as today.
  - The **review queue** supplies the facts behind a track being ready to merge.
  - The **whip** treats Board dwarves like any other dwarf (parked ones are exempt).
  - The **attention queue** gets Needs Karl reports.
  - The **graveyard** keeps the ghosts, which stay reachable with `consult_ghost` from the card.
  - The **quota** poller pauses pickup at the existing threshold.
  - `report_to_karl` and `ask_user` stay the way coordinators reach you.

## Linear

- A card can link to an issue. You can add one from the Linear pane ("Add to board"), or the
  card can create one.
- On a move, Stronghold sets the linked issue's state through `orca linear status set`, using a
  lane-to-state map in Settings → Board. **(default)** In progress → In Progress,
  In review / Ready to merge → In Review, Done → Done.
- Changes made in Linear come back on the next Linear poll. A state change made in Linear moves
  the card only into lanes you could move it into yourself. Every sync is written to the card
  history. When both sides changed, the most recent change wins, and the overwritten value is
  noted on the card.
- Unlinked cards never touch Linear, so Stronghold's own beads-tracked work still fits.

## UI

- **Board view:** a column per lane and a card tile per card. A tile shows the title, tags,
  labels, linked issue, the card's tracks as small chips with their state and PR link, and its
  dwarves as small sprites (live, parked or ghost). Clicking a sprite selects that dwarf, just
  like in the hold.
- **Epics:** **(default)** a row above the lanes, each epic with its status and its Done count.
  Clicking one filters the Board to its cards. You set an epic's status and create epics there.
- **Interactions:**
  - drag a card between lanes (you can make any move);
  - add or remove labels;
  - new card;
  - filter by tag or epic;
  - Merge a track (local-merge repos);
  - Clear Needs Karl.
- **Settings → Board:** lanes, labels, caps, check models, bounce limit, Linear state map, and
  tags with their merge policy.

## Build slices

1. **Store and view** (built). `board.json`, the Board view, manual cards, lanes, tags and drag.
   Then **agent cards** (built): `board_create_card` and `board_move_card` through the app, with
   the maker on the tile and every change in the history.
2. **The review step.** The engine, claims, tracks on a card, `card_request_review` /
   `card_review` / `card_note`, a fresh reviewer per ready track, the bounce limit per track and
   Needs Karl. Until step 3, a dwarf working on a card adds its own branch as a track and asks
   for review itself, and lanes are moved by hand.
3. **Coordinators.** Pickup from To do starts a coordinator; card ↔ Run with tracks as its tasks;
   findings go back to the same worker; `card_complete`; the playbook's rules for Board cards,
   including no review subagents; merge policy per tag (the Merge button per track, and agent
   merges); cleanup at Done. "King, do X" creates the card in To do instead of spawning a dwarf.
4. **Facts and epics.** Lanes follow the tracks, the review queue's facts behind Ready to merge,
   PR merges, `blocked_by`, epics outside the lanes.
5. **Linear link.** Import, state map, sync both ways.
6. **QA and editable lanes.** The `needs-qa` check, and lanes and labels in Settings → Board.

## Still open

- Card priority and ordering in To do (oldest first until decided).
- Whether small cards could be owned by one Codex dwarf instead of a coordinator and a worker, if
  two agents per card proves heavy.
- Whether the hold should also show lanes (rooms per lane) later, or stay purely about dwarves.
- When to retire Runs outside the Board, if the Board covers the work they do.
- Whether `agent` merges on GitHub repos should run `gh pr merge` themselves, or always leave
  GitHub merges to you. Until that's decided, `agent` applies only to local-merge repos.
