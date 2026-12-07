# The Board: cards, coordinators and checks

Status: design agreed with Karl on 2026-11-30 and revised on 2026-12-07: a coordinator owns each
card, nobody is assigned to a lane, and epics sit outside the lanes. Step 1 is built (bead
`myr-seng.1`, 2026-12-02; how to use it: [board.md](board.md)), and agents can add and move cards
since 2026-12-03 (bead `myr-seng.2`); the later steps are not. Rows marked **(default)** are
Ulf's fill-ins, starting points Karl can change. Bead `myr-seng`. Written by Ulf Lanewright
(Karl's AI agent).

## What it is

The Board is one global board of cards. Each card is one piece of work, and one **coordinator**
owns it from To do to Done. The coordinator plans the work, has Codex workers build it, answers
for it, and merges it when the card's merge policy lets agents merge. That is how a dwarf or a
coordinator drives a ticket today; the Board keeps that ownership and makes it visible.

Lanes show where a card is. No agent is assigned to a lane. Stronghold adds the steps an owner
shouldn't do for itself: when a card enters In review, it starts a fresh **reviewer**, and a QA
dwarf when the card has the `needs-qa` label. You own the start (a card goes into To do because
you or the King put it there). The end (Ready to merge → Done) follows the card's **merge
policy**: either you merge, or the coordinator merges and closes the card.

Today each coordinator tracks its own work and decides what happens next. On the Board, the
routing between owner and checks (who's next, waking the coordinator, the bounce limit) is
deterministic Rust rules. This follows the playbook's token rule that no agent sits watching for
events.

## Decisions

| Question | Decision |
|---|---|
| Shape | Option C, a hybrid. Stronghold owns cards, lanes, rules and claims. A card can link to a Linear issue. Some lanes are fed by facts Stronghold already tracks (PR state, CI, Ankra, merges). |
| Where it lives in the UI | A view of its own, next to the hold's 2D and 3D views and the file viewer: `2D \| 3D preview \| Board`. It can pop out into a window like Files. |
| Scope | One global board. Repo and project **tags** filter it. |
| Who works on a card | A **coordinator** owns each card for its whole life (Karl, 2026-12-07). Codex **workers** it dispatches do the building. A fresh **reviewer**, and QA when asked for, check each round; Stronghold starts them. No agent is assigned to a lane. |
| One card, one PR | **(default)** A card is one PR in one worktree, built by one worker at a time. Work that needs several PRs becomes several cards; the coordinator proposes them with `board_create_card`, and they land in Backlog. |
| Review | Workers on Board cards don't run today's review subagents; the reviewer step replaces them, so review isn't paid for twice (Karl, 2026-12-07). Gates still run before In review. |
| Sending cards back | A reviewer may send a card back to In progress with findings. The limit is the **bounce limit**, set under Settings → Board, default **3**. Past it, the card gets the Needs Karl flag and you get an attention report. |
| Starting work | Stronghold picks up cards from **To do** automatically and starts a coordinator for each, within a cap on cards in progress and a quota check. A card is picked up only if you or the King put it in To do; the King acts only when you ask. A card a dwarf put in To do waits for you (Karl, 2026-12-07). |
| Who merges | A **merge policy** per repo or project tag, set in Settings → Board. `karl`: only you move Ready to merge → Done. `agent`: the card's coordinator merges once the Ready-to-merge facts hold, then closes the card. A card with several tags gets the strictest policy among them, and an untagged card gets `karl`. **(default)** `stronghold` → `agent` (as AGENTS.md says today); every other repo → `karl` (as the playbook says). |
| Closing a card | Done closes the card. It stays in the Done lane for 14 days, then it's archived. Agents never delete Linear issues; a linked issue moves to Done. |
| Default lanes | Backlog → To do → In progress → In review → Ready to merge → Done, plus a **Needs Karl** flag. Default labels: `needs-review`, `needs-qa`. You can change all of them. |
| Instructions | Markdown in the playbook, served by `get_playbook`: the coordinator's rules for Board cards in `AGENT-FLEET-PLAYBOOK.md`, and one file per check (`playbook/checks/review.md`, `qa.md`). Everything else lives in Settings → Board. |
| Epics | Outside the lanes: a static reference to an overarching issue, with a status you set by hand. A card can link to one epic, and the Board can be filtered by epic. No agent works on epics (Karl, 2026-12-07). **(default)** An epic also shows how many of its cards are Done, as information only. |
| Agent-created cards | The King and dwarves create cards with `board_create_card`. A card lands in **Backlog** unless the agent names another lane (Karl, 2026-12-03). The card records who made it. |
| Agents moving cards | **(default)** Agents move cards with `board_move_card`, with a note that goes in the history under their name. Until step 2's lane rules, nothing checks a move. The tool and the playbook tell agents to move only cards they made or ones you asked them to move. Step 2 adds the lane checks to this same tool. Agents can't edit or delete cards. |
| Runs | **(default)** A card's coordinator runs the card as one Orca Run, so worker dispatch, the bus, Stronghold's `Clan event` wake-ups, the whip and gates work as they do today. Stronghold links the card to its Run. Runs outside the Board keep working. |
| Store | **(default)** `<data dir>/board.json`, written atomically. This matches `review-queue.json`. |

## Concepts

- **Card.** One piece of work that lasts across agents. It has:
  - a title and description;
  - one lane, labels, and tags (repo and project);
  - an optional Linear issue;
  - an optional epic;
  - `blocked_by` card ids;
  - once work starts, its coordinator and Run, a worktree, branch and PR;
  - its dwarves: coordinator, workers, reviewers (live, parked, and ghosts);
  - a bounce count;
  - a history: moves, review verdicts, findings, notes, who did what and when.

  One card means one worktree, the same as the playbook's "one track = one worktree" rule.
- **Lane.** A column that shows where a card is. Entering some lanes starts something: To do
  (pickup) and In review (a reviewer). Each lane lists the moves agents may make into it, and the
  facts a move needs.
- **Label.** A tag on a card that can start a check, just like a lane can. Example: `needs-qa`
  on a card In review starts a QA dwarf. The QA dwarf removes the label when it's done.
- **Tag.** A filter, not a trigger: a repo (`stronghold`, `recommendations`) or a project. A tag
  also carries the merge policy (`karl` or `agent`).
- **Epic.** A reference to an overarching issue, kept outside the lanes. You set its status by
  hand. Cards link to it, and the Board can be filtered by it. No agent works on it.
- **Needs Karl.** A flag, not a lane. It means the bounce limit was hit, an agent is blocked, or a
  gate is waiting. The card stays in its lane and shows up in your attention queue.

## Card lifecycle

```
Backlog ──Karl or King──▶ To do ──pickup──▶ In progress ──coordinator──▶ In review
                                                ▲                            │
                                                └──── reviewer sends back ───┤ (bounce ≤ limit)
                                                                             ▼
                      Done ◀──Karl, or the coordinator (merge policy)── Ready to merge
```

- **To do → In progress.** On each tick, the engine picks eligible cards. A card is eligible when:
  - it isn't claimed;
  - you or the King put it in To do;
  - every card in its `blocked_by` is Done;
  - fewer cards than the cap are in progress;
  - quota is OK.

  The engine picks oldest first, or by priority once cards have one. It claims the card and
  starts its coordinator with `spawn_session` (`coordinator: true`), briefed with the card. The
  coordinator creates the card's Run and worktree and dispatches a Codex worker there.
- **In progress.** The worker builds, opens the PR and gets the gates green, then sends
  `worker_done`. Stronghold wakes the coordinator, which checks the result and moves the card to
  In review. Between events the coordinator is idle; Stronghold wakes it.
- **In review.** A fresh reviewer reads the card, the diff and earlier rounds' findings, and
  records a verdict on the head commit:
  - **Changes needed:** the card goes back to In progress with the findings, and its bounce
    count goes up. Stronghold wakes the coordinator, which sends the findings to the same worker
    in a new dispatch (the worker keeps its context).
  - **Pass:** Stronghold wakes the coordinator. It runs today's merge gate (rewrites the PR
    description, sets the ready marker) and moves the card to **Ready to merge**. The move is
    accepted only with a passing verdict on the head commit and, for GitHub repos, a review
    queue that says Ready: CI green and an Ankra verdict on the head commit.

  Either way, the reviewer then finishes.
- **Ready to merge → Done** depends on the merge policy:
  - **`karl`:** only you. GitHub repos: you merge the PR, and the card follows the merge on its
    own. Local-merge repos: the card's Merge button.
  - **`agent`:** Stronghold wakes the coordinator. It merges the way the repo's AGENTS.md says:
    for Stronghold, rerun the gates, then `merge --no-ff` into local main, and on a conflict,
    merge main into the branch and fix it. Then it moves the card to Done. If the merge fails,
    the card stays in Ready to merge and gets the Needs Karl flag.
- **At Done.**
  - The coordinator releases its worker and removes the worktree only if the safety check passes:
    the branch is merged and nothing is uncommitted. Otherwise the worktree is kept and flagged.
  - The coordinator finishes. Its ghost and its workers' ghosts are linked from the card.
  - Reopening a Done card starts a fresh coordinator, briefed from the card history.

## Who works on a card

| Role | Agent | Lives | Started by |
|---|---|---|---|
| Coordinator | Claude, as Settings → King → Dwarves says for coordinators | The card's whole life, idle between events | Stronghold, at pickup |
| Worker | Codex, as Settings → King → Dwarves says for workers | Until Done; a new dispatch for each round of findings | The coordinator |
| Reviewer | **(default)** Opus | One round | Stronghold, when the card enters In review |
| QA | **(default)** Opus, with headless browser tools | One round | Stronghold, when an In review card has `needs-qa` |

Settings → Board holds the cap on cards in progress **(default 3)**, the cap on checks running at
once **(default 2)**, the bounce limit, the check models, and each lane's allowed moves and
required facts.

**Why a coordinator owns each card.** Karl's call (2026-12-07). One agent answers for the card
from start to finish, as today. Claude plans and judges while Codex builds, which is the King's
rule for code. The coordinator keeps the card's context across review rounds and worker restarts,
and running the card as a Run reuses the dispatch machinery that already works. The cost is two
agents per card instead of one. The coordinator is idle between events, so it spends tokens only
when something happens.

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
  1. reads facts: dwarf states, review verdicts, review-queue entries, PR merges, Linear changes
     for linked cards;
  2. applies the fact-driven moves;
  3. starts coordinators for eligible cards, and checks for cards entering In review or
     labelled `needs-qa`;
  4. wakes coordinators when their card's state changes.

  A card is claimed by its coordinator. The claim is released when the coordinator finishes,
  fails or is closed. If it fails, the card gets a note and the Needs Karl flag; it is never
  retried silently.
- **MCP tools** (for coordinators, checks and the King):
  - `board {lane?, tag?}`: a list view (built).
  - `board_create_card {title, description?, lane?, labels?, tags?}`: lands in Backlog unless
    a lane is named (built). Later: `epic?`, `blocked_by?`.
  - `board_move_card {id, lane, note?}` (built, unchecked). From step 2 it's checked against
    the lane's moves and required facts, and a refusal explains why.
  - `card_review {id, verdict: pass|changes, findings?}`: a reviewer's verdict on the head commit.
  - `board_card {id}`: the card with its history.
  - `card_note {id, text}`: adds to the history.
  - `card_label {id, add?, remove?}`.
- **Existing parts reused:**
  - **Orca Runs and the bus** carry the coordinator's dispatches and its workers' reports, and
    Stronghold's `Clan event` lines wake it, as today.
  - The **review queue** supplies the facts behind Ready to merge.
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
  labels, linked issue, the bounce count, and the card's dwarves as small sprites (live, parked or
  ghost). Clicking a sprite selects that dwarf, just like in the hold.
- **Epics:** **(default)** a row above the lanes, each epic with its status and its Done count.
  Clicking one filters the Board to its cards. You set an epic's status and create epics there.
- **Interactions:**
  - drag a card between lanes (you can make any move);
  - add or remove labels;
  - new card;
  - filter by tag or epic;
  - Merge (local-merge repos);
  - Clear Needs Karl.
- **Settings → Board:** lanes, labels, caps, check models, bounce limit, Linear state map, and
  tags with their merge policy.

## Build slices

1. **Store and view** (built). `board.json`, the Board view, manual cards, lanes, tags and drag.
   Then **agent cards** (built): `board_create_card` and `board_move_card` through the app, with
   the maker on the tile and every change in the history.
2. **The review step.** The engine, claims, `card_review` / `card_note`, a fresh reviewer when a
   card enters In review, the bounce limit and Needs Karl. Until step 3, any dwarf working on a
   card can move it to In review itself.
3. **Coordinators.** Pickup from To do starts a coordinator; card ↔ Run; findings go back to the
   same worker; the playbook's rules for Board cards, including no review subagents; merge policy
   per tag (the Merge button, and agent merges); cleanup at Done. "King, do X" creates the card
   in To do instead of spawning a dwarf.
4. **Facts and epics.** Ready to merge gated on the review queue, PR merge → Done, `blocked_by`,
   epics outside the lanes.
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
