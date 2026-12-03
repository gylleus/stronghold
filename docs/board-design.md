# The Board: lanes, labels and lane agents

Status: design agreed with Karl on 2026-11-30. Step 1 is built (bead `myr-seng.1`, 2026-12-02; how to
use it: [board.md](board.md)), and agents can add and move cards since 2026-12-03 (bead
`myr-seng.2`); the later steps are not. Rows marked **(default)** are Ulf's
fill-ins, which Karl accepted as starting points. Bead `myr-seng`. Written by Ulf Lanewright
(Karl's AI agent) against `ba5455ab`.

## What it is

The Board is one global board of cards. Cards move through lanes. Some lanes and labels are watched
by **lane agents**: when a card lands there, Stronghold starts a dwarf for it. The dwarf does that
stage's work and moves the card on, or back. You always own the start (Backlog → To do). The end
(Ready to merge → Done) follows the card's **merge policy**: either you merge, or the agent merges
and closes the card. Between those two points the clan moves cards by itself, within limits.

Today a coordinator agent tracks where each piece of work is and decides what happens next. The
Board moves that into deterministic Rust rules. Lane agents only do their own stage. This follows
the playbook's token rule that no agent sits watching for events.

## Decisions (2026-11-30)

| Question | Decision |
|---|---|
| Shape | Option C, a hybrid. Stronghold owns cards, lanes, rules and claims. A card can link to a Linear issue. Some lanes are fed by facts Stronghold already tracks (PR state, CI, Ankra, merges). |
| Where it lives in the UI | A view of its own, next to the hold's 2D and 3D views and the file viewer: `2D \| 3D preview \| Board`. It can pop out into a window like Files. |
| Scope | One global board. Repo and project **tags** filter it. |
| Sending cards back | Lane agents may send a card back (e.g. review → In progress with findings). The limit is the **bounce limit**, set under Settings → Board, default **3**. Past it, the card gets the Needs Karl flag and you get an attention report. |
| Dwarf per card | **One dwarf per card per role.** The implementer is kept for the card's whole life. Reviewers and QA are fresh each round. No standing agent per lane. Each lane can override this with a setting. |
| Who merges | A **merge policy** per repo or project tag, set in Settings → Board. `karl`: only you move Ready to merge → Done. `agent`: the card's implementer merges once the Ready-to-merge facts hold, then closes the card. A card with several tags gets the strictest policy among them, and an untagged card gets `karl`. **(default)** `stronghold` → `agent` (as AGENTS.md says today); every other repo → `karl` (as the playbook says). |
| Closing a card | Done closes the card. It stays in the Done lane for 14 days, then it's archived. Agents never delete Linear issues; a linked issue moves to Done. |
| Starting work | Implementer lanes pick up cards from **To do** automatically, within a cap on dwarves running at once and a quota check. |
| Default lanes | Backlog → To do → In progress → In review → Ready to merge → Done, plus a **Needs Karl** flag. Default labels: `needs-review`, `needs-qa`. You can change all of them. |
| Lane agent instructions | Markdown files in the playbook (`playbook/lanes/<lane>.md`), served by `get_playbook`. Everything else about a lane lives in Settings → Board. |
| Epics | Epic cards group and link child cards. No agent works on them. They show progress (n of m Done). |
| Agent-created cards | The King and dwarves create cards with `board_create_card`. A card lands in **Backlog** unless the agent names another lane (Karl, 2026-12-03). The card records who made it. **(default)** Auto-pickup takes a card only if you put it in To do (you created it there or moved it there), so it never starts work you didn't approve. |
| Agents moving cards | **(default)** Agents move cards with `board_move_card`, with a note that goes in the history under their name. Until step 2's lane rules, nothing checks a move. The tool and the playbook tell agents to move only cards they made or ones you asked them to move. Step 2 adds the lane checks to this same tool. Agents can't edit or delete cards. |
| Runs and coordinators | **(default)** Kept unchanged, for work outside the Board. The Board doesn't use Runs. Retiring them is a later decision, once the Board has proven itself. |
| Store | **(default)** `<data dir>/board.json`, written atomically. This matches `review-queue.json`. |

## Concepts

- **Card.** One piece of work that lasts across agents. It has:
  - a title and description;
  - one lane, labels, and tags (repo and project);
  - an optional Linear issue;
  - an optional epic parent;
  - `blocked_by` card ids;
  - once work starts, a worktree, branch and PR;
  - its dwarves (live, parked, and ghosts);
  - a bounce count;
  - a history: moves, findings, notes, who did what and when.

  One card means one worktree, the same as the playbook's "one track = one worktree" rule.
- **Lane.** A column. A lane is either **manual**, where only you put cards in and take them out
  (Backlog, Done), or **watched**, where it has a lane agent. Each lane lists the moves it allows.
- **Label.** A tag on a card that can trigger a lane agent, just like a lane can. Example:
  `needs-qa` on a card In review starts a QA dwarf. The agent removes the label when it's done.
- **Tag.** A filter, not a trigger: a repo (`stronghold`, `recommendations`) or a project. A tag
  also carries the merge policy (`karl` or `agent`).
- **Epic.** A card whose children are cards. It's for linking and progress only. No agent works
  on it.
- **Needs Karl.** A flag, not a lane. It means the bounce limit was hit, an agent is blocked, or a
  gate is waiting. The card stays in its lane and shows up in your attention queue.

## Card lifecycle

```
Backlog ──Karl──▶ To do ──auto pickup──▶ In progress ──implementer──▶ In review
                                             ▲                            │
                                             └──── reviewer sends back ───┤ (bounce ≤ limit)
                                                                          ▼
                     Done ◀──Karl, or the implementer (merge policy)── Ready to merge
```

- **To do → In progress.** On each tick, the engine picks eligible cards. A card is eligible when:
  - it isn't claimed;
  - you put it in To do (an agent's move into To do doesn't count);
  - every card in its `blocked_by` is Done;
  - the lane is under its cap;
  - quota is OK.

  The engine picks oldest first, or by priority once cards have one. It claims the card,
  creates the worktree, and starts the implementer with `spawn_session`, using the lane's
  instructions plus a card brief.
- **In progress → In review.** The implementer calls `move_card` once its PR is open and green.
  The implementer is then **parked**: it keeps its session and leaves the whip and the counts.
- **In review.** A fresh reviewer dwarf reads the card, the diff and earlier rounds' findings. It
  either:
  - moves the card to **Ready to merge**, which is accepted only if the review queue says Ready:
    CI green, Ankra verdict on the head commit, and a ready marker; or
  - sends it back to **In progress** with findings. That bumps the bounce count and wakes the
    parked implementer with the findings.

  Either way, the reviewer then finishes.
- **Ready to merge → Done** depends on the merge policy:
  - **`karl`:** only you. GitHub repos: you merge the PR, and the card follows the merge on its
    own. Local-merge repos: the card's Merge button.
  - **`agent`:** the engine wakes the parked implementer. It merges the way the repo's
    AGENTS.md says: for Stronghold, rerun the gates, then `merge --no-ff` into local main, and on
    a conflict, merge main into its branch and fix it. Then it moves the card to Done. If the merge
    fails, the card stays in Ready to merge and gets the Needs Karl flag.
- **At Done.**
  - The implementer finishes and becomes a ghost linked from the card.
  - The worktree is removed only if the safety check passes: the branch is merged and nothing is
    uncommitted. Otherwise the worktree is kept and flagged.
  - Reopening a Done card starts a fresh implementer, briefed from the card history.

## Lane agents

A lane's settings (Settings → Board):

| Field | Meaning | Default |
|---|---|---|
| `agent` / `model` | Provider and model | Follows Settings → King → Dwarves (Codex for implementers, Opus for reviewers) |
| `instructions` | `playbook/lanes/<lane>.md` | One file per watched lane |
| `trigger` | Card enters the lane, and/or a label is added | Entering the lane |
| `session` | `per_card` (one dwarf for the card's life, parked between turns) or `fresh` (new dwarf each round) | `per_card` for work lanes, `fresh` for review and QA |
| `max_running` | How many dwarves this lane may run at once | 3 for implementers, 2 for reviewers |
| `moves` | Lanes the agent may move a card to | Next lane, and one lane back |
| `requires` | A fact the move must satisfy | Ready to merge requires review-queue Ready |

**Why one dwarf per card per role.** Startup is cheap in tokens: the tool definitions and most of
the system prompt come from the cache. What a dwarf does pay in full is reading the card, the
ticket, the diff and the files. That's worth paying once per review round, because independence
is the point of a review. An implementer doing rework already has that context, so waking it
beats re-reading. A standing agent per lane loses on every count. Its context grows with every
card, and each turn re-reads all of it. Its reviews are biased by earlier cards. And one stuck card
blocks the whole lane.

## Engine and tools

- **Engine.** Rust, in the existing poller loop, with no agent watching. Each tick it:
  1. reads facts: dwarf states, review-queue entries, PR merges, Linear changes for linked cards;
  2. applies the fact-driven moves;
  3. starts lane agents for cards that are eligible and unclaimed.

  A claim is tied to the dwarf. It's released when the dwarf finishes, fails or is closed. If a
  dwarf fails, the card gets a note and the Needs Karl flag; it is never retried silently.
- **MCP tools** (for lane dwarves and the King):
  - `board {lane?, tag?}`: a list view (built).
  - `board_create_card {title, description?, lane?, labels?, tags?}`: lands in Backlog unless
    a lane is named (built). Later: `epic?`, `blocked_by?`.
  - `board_move_card {id, lane, note?}` (built, unchecked). From step 2 it's checked against
    the lane's `moves` and `requires`, and a refusal explains why.
  - `board_card {id}`: the card with its history.
  - `card_note {id, text, kind: finding|note}`: adds to the history.
  - `card_label {id, add?, remove?}`.
- **Existing parts reused:**
  - The **review queue** supplies the facts behind Ready to merge.
  - The **whip** treats lane dwarves like any other dwarf (parked ones are exempt).
  - The **attention queue** gets Needs Karl reports.
  - The **graveyard** keeps the ghosts, which stay reachable with `consult_ghost` from the card.
  - The **quota** poller pauses auto-pickup at the existing threshold.
  - `report_to_karl` stays the way dwarves reach you.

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
- **Interactions:**
  - drag a card between lanes (you can make any move);
  - add or remove labels;
  - new card, new epic;
  - filter by tag;
  - Merge (local-merge repos);
  - Clear Needs Karl.
- **Settings → Board:** lanes, labels, lane agents, bounce limit, Linear state map, pickup caps,
  and tags with their merge policy.

## Build slices

1. **Store and view** (built). `board.json`, the Board view, manual cards, lanes, tags and drag.
   Then **agent cards** (built): `board_create_card` and `board_move_card` through the app, with
   the maker on the tile and every change in the history. No lane agents.
2. **One lane agent.** The engine, claims, `move_card` / `card_note`, the In review lane with a
   fresh reviewer, the bounce limit and Needs Karl.
3. **Implementers.** Auto-pickup from To do, `per_card` sessions with park and wake, worktree per
   card, merge policy per tag (the Merge button, and agent merges), cleanup at Done.
4. **Facts.** Ready to merge gated on the review queue, PR merge → Done, `blocked_by`, epics.
5. **Linear link.** Import, state map, sync both ways.
6. **Label triggers and editable lanes** in Settings → Board.

## Still open

- Card priority and ordering in To do (oldest first until decided).
- Whether the hold should also show lanes (rooms per lane) later, or stay purely about dwarves.
- When to retire Runs and coordinators, if the Board covers the work they do.
- Whether `agent` merges on GitHub repos should run `gh pr merge` themselves, or always leave
  GitHub merges to you. Until that's decided, `agent` applies only to local-merge repos.
