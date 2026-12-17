# The Board: cards, coordinators and checks

Status: design agreed with Karl on 2026-11-30 and revised on 2026-12-07: a coordinator owns each
card, a card is one task that may need several PRs, nobody is assigned to a lane, and epics sit
outside the lanes. Step 1 is built (bead `myr-seng.1`, 2026-12-02; how to use it:
[board.md](board.md)), and agents can add and move cards since 2026-12-03 (bead `myr-seng.2`);
the later steps are not. On 2026-12-15, [the opened card: assignee, comments and
attachments](#the-opened-card-assignee-comments-and-attachments) was added as a design for cards
B-4 and B-5. On 2026-12-16 Karl chose direction B for it; nothing there is built yet. Rows marked
**(default)** are Ulf's fill-ins,
starting points Karl can change. Bead `myr-seng`. Written by Ulf Lanewright (Karl's AI agent).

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
| Shape | Option C, a hybrid. Stronghold owns cards, lanes, rules and claims. A card can link to a Linear issue. Some lanes are fed by facts Stronghold already tracks (PR state, CI, merges). |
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
  - once work starts, its owner (its coordinator from step 3 on), its Run and its tracks;
  - its dwarves: coordinator, workers, reviewers (live, parked, and ghosts);
  - whether the coordinator has said the task is complete;
  - a thread: comments, the owner's replies and reports, and their attachments;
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
    review queue that says Ready: CI green on the head commit.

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
  - `board_claim_card` (built); card comments need no new tool: see
    [The opened card](#the-opened-card-assignee-comments-and-attachments).
- **Existing parts reused:**
  - **Orca Runs and the bus** carry the coordinator's dispatches and its workers' reports, and
    Stronghold's `Clan event` lines wake it, as today.
  - The **review queue** supplies the facts behind a track being ready to merge.
  - The **whip** treats Board dwarves like any other dwarf (parked ones are exempt).
  - The **attention queue** gets Needs Karl reports.
  - The **graveyard** keeps the ghosts, which stay reachable with `consult_ghost` from the card.
  - The **quota** poller pauses pickup at the existing threshold.
  - `report_to_karl` and `ask_user` stay the way coordinators reach you.

## The opened card: assignee, comments and attachments

Status: design for cards B-4 (comments and attachments) and B-5 (a cleaner opened card with an
assignee), 2026-12-15. On 2026-12-16 Karl chose direction B, a conversation with a side panel.
**Built on 2026-12-17:** the assignee and the reading view (steps 1 and 2 of the
[smallest version](#smallest-useful-first-version)), then the card's thread and comment box on
B-3's store, with Solveig's delivery hooks (step 3). On 2026-12-17 the shared model dropped
`read_messages` and `reply`.
Mockups: [design/board-card/](design/board-card/README.md). How it works today:
[board.md](board.md).

Karl wants:
- **B-4:** a card that works like a Jira ticket. It has a thread of comments, with images and
  files attached, and the card's dwarf picks them up without anyone relaying them.
- **B-5:** an opened card that shows only what matters at first, with the rest condensed or
  hidden.
- **B-5:** an assignee on the card, so one click goes to the dwarf that owns it.

Messages and attachments are shared with B-3, a message thread with each dwarf (Solveig
Threadloom), so there is one system, not two. B-3's doc owns the message store, attachments
and delivery: [messages-design.md](messages-design.md), on branch
`gylleus/dwarf-message-threads` until it's merged. This section covers how the Board uses them.

**The shared model**, agreed with Solveig on 2026-12-15 and updated on 2026-12-17, when Karl
chose design A for Messages and asked for no new tools or tool calls on the dwarves:
- **The store:** one message store, `messages.jsonl`. A message has:
  - an id, such as `M-12`;
  - an author: you, the King, a dwarf or Stronghold;
  - an optional recipient dwarf;
  - text and attachments;
  - the message it answers, if any;
  - optionally, a card.
- **Threads are views of the store.** A dwarf's thread (B-3) is every message to or from that
  dwarf, and a card's thread is every message on that card. So your comment to a card's owner,
  and the owner's reply, show in both places but are stored once.
- **No tools for messages.** The dwarf gets everything in the typed text and answers as usual,
  Claude and Codex alike. There is nothing to look up and nothing to call.
- **Delivery:** Stronghold types the whole comment into the dwarf's terminal, then one
  `Picture: <path>` line for each file. Right before typing, it checks the screen: the same
  session, and never a menu. A message counts as read once the dwarf's session shows it.
- **The answer:** Stronghold follows the dwarf's session from the typed comment to the end of
  that turn, and puts the turn's closing message in the thread. If the dwarf calls
  `report_to_karl` or `ask_user` in that turn, that is the answer instead, so nothing shows
  twice.
- **Files:** Stronghold copies each file to `attachments/<checksum>.<type>` in its data folder,
  up to 20 MB a file.
- **Resumed dwarves:** the store keeps the links between a dwarf's old and new terminal and
  session, and offers one lookup: this dwarf's terminal now. Solveig builds it.

### The opened card

Today a card opens as an edit form: every field, both pickers, and the history at once
([today](design/board-card/today-dark.png)). It should open for reading, with editing as a
separate step.

There are two directions, mocked on B-4 and on B-1, whose brief is long:

| | A: one reading column | B: a conversation with a side panel (chosen) |
|---|---|---|
| First view | The id, lane, title and assignee; the brief's first 3 lines; a one-line Details summary; then the thread. | The title across the top. On the left, the brief (4 lines) and the thread as a chat. On the right, the assignee, the lane and a folded "More details". |
| Hidden until you ask | Labels, tags, who made the card, files and history, behind Details (one click). | The same, behind More details (one click). |
| Width | Today's dialog, 600 | 920 |
| Thread | Flat, like Linear or Jira: avatar, name, time, text. | Chat bubbles: yours on the right, the dwarf's on the left. |

**Karl chose B on 2026-12-16** (Ulf had recommended A). The chat and the brief are in view as
soon as the card opens. The assignee, the lane, labels and the other facts are secondary, so they
sit on the right, and you never scroll past them to reach the conversation.

**What B needs:**
- **Narrow windows.** Below about 760 px wide, such as in a popped-out window, the side panel
  becomes one row under the title: the assignee chip, the lane pill and a More details button.
  The chat still comes first.
- **One look for messages.** The card's thread and B-3's Messages tab draw messages the same way,
  so Solveig and Ulf agree on the bubbles before either is built.

**Also in the opened card:**
- **Reading first.** The pencil opens today's form (title, brief, lane, labels and tags).
  Saving or pressing Escape goes back to reading. A new card still opens as the form.
- **The lane** is a select in the side panel (a pill in the narrow row). One click moves the
  card.
- **The brief** shows its first lines, and "Show more" opens the rest in place.
- **Details** fold into one line that says what's inside, such as
  `design · stronghold · 1 file · 2 changes`.
- **The comment box** stays at the bottom: "Comment to Ulf. Paste or drop images", with attach
  and send. In the comment box ⌘↩ sends; in the edit form it saves.
- **Deleting:** you can delete your own comment until the owner has read it. Editing comments
  comes later.

### The assignee

The card's assignee is its **owner**: the one dwarf driving the card, and the one its comments
go to. Today that's a single dwarf; from step 3 on, it's the card's coordinator. Workers and
reviewers are never the assignee: the coordinator passes on what a worker needs, attachment
paths included.

| Question | Decision |
|---|---|
| How it's stored | `owner {name, terminal}` on the card in `board.json`: the dwarf's name and its last known terminal. Cards saved before have no owner. |
| Who sets it | A dwarf claims a card with `board_claim_card {id}`. The King names the dwarf it starts for a card: `board_create_card {…, owner}` for a new card, or `board_claim_card {id, owner}` for an existing one. From step 3 on, pickup sets the coordinator. You can change it with Assign in the card. Every change goes in the history. This replaces the "Owner:" line the King writes into descriptions today. |
| A new terminal after a resume | A raised dwarf gets a new terminal, and a summoned one a new session as well. The card uses the shared store's "this dwarf's terminal now" lookup and updates the terminal it keeps. Until that lookup exists, it matches the dwarf by name, which survives both a raise and a summon. |
| A dead owner | The chip shows a ghost and "in the Graveyard". Clicking it opens the dwarf's Graveyard entry. This is the same rule as B-2 (`attention::navigation::destination`): a live dwarf by terminal or name, otherwise its newest Graveyard entry. |
| No owner | The chip says "No owner · Assign". Assign lists the live dwarves, or asks the King to start one for the card. |
| On the tile | The owner's portrait and state dot. Clicking them opens the dwarf, as in the hold. |

The chip in each state is in
[design/board-card/card-assignee-dark.png](design/board-card/card-assignee-dark.png).
- **Working, waiting on you or parked:** a click opens the dwarf. Waiting on you opens it at the
  question.
- **Gone:** a click opens its Graveyard entry.

**The assignee can ship first, as a small change.** It needs:
- the `owner` field;
- `owner` on `board_create_card`, and `board_claim_card`;
- the chip on the tile and in the card;
- B-2's rule for the click.

It doesn't need B-3's store, because it matches a resumed dwarf by name until the lookup exists.
The reading view (A, without the thread) can ship with it. Comments come once B-3's store and
deliverer exist.

### Who receives a comment, and when

| The card is in | The owner is | What happens to your comment |
|---|---|---|
| Backlog or To do | anyone, or nobody | It's saved and nobody is told. When work starts, it's typed to the owner, after the brief, with its own receipt (see "What a new owner gets"). |
| In progress, In review or Ready to merge | idle or working | Stronghold types the comment into the owner's terminal, with a path for each picture. A dwarf that's working picks it up as soon as it can, without dropping its work. |
| the same | at a prompt or menu | It's held until the prompt is answered, because nothing is ever typed into a menu. |
| the same | parked | **(default)** Stronghold wakes the owner, then delivers it. A comment on an active card means "act on this". |
| the same | lost in a restart | It's held until the owner is raised, then delivered to its new terminal. |
| the same | dead | It's held, and the card gets Needs Karl. You choose: bring the owner back with the comment, ask its ghost, or start a new owner briefed from the card. This is never automatic. |
| the same | nobody | It's held, and the card shows "No owner · Assign". The next owner gets it. |
| Done | anyone | **(default)** It's saved as a note and not delivered, and the card stays Done. "Reopen and send" moves the card back to In progress and delivers it, as above. |

The typed text follows B-3's form: the whole comment, then a path for each picture.

```
Karl comments on B-4 "Comments and attachments on cards" (M-31): Make the empty state quieter.
Karl comments on B-4 "Comments and attachments on cards" (M-32): The button should sit lower, like this.
Picture: /Users/…/Stronghold/attachments/3f9c….png
```

Delivery is at least once and survives a restart of Stronghold, as B-3 describes.

### The owner's replies

- **Replying:** the owner just answers. The closing message of the turn your comment started goes
  in the thread as the reply, showing its first lines; a click opens the rest. Until the turn ends,
  your comment shows "Read 16:12".
- **Reports:** when the owner calls `report_to_karl` or `ask_user`, the message goes on its
  card automatically, because Stronghold knows which card the dwarf owns. So the thread shows the
  owner's progress, questions, blockers and finished work next to your comments, and the owner
  needs no call to post on its card. **(default)** A dwarf that owns more than one card reports to
  the one it claimed last; there is no `card` argument.
- **Notifications:** as in B-3. A plain reply notifies you quietly and stays out of Needs you,
  unless it asks something. There are no unread counters; a dot on the tile marks a new message
  since you last opened the card (not built yet).
- **The King** comments only when you ask it to, and its comments show the crown.
- **One flat list:** a card's thread is all its messages in time order. A reply shows a one-line
  quote of the message it answers.
- **A dwarf commenting on its own** uses an existing board tool, not a new one. **(default)**
  `board_move_card`'s `lane` becomes optional: a `note` without a lane goes on the card's thread
  and leaves the card where it is. A move's note shows in the thread too. This is how a dwarf
  that doesn't own a card notes something it found there.
- **What reaches the owner:** only your comments and the King's are typed into its terminal.
  **(default, not built yet)** Other dwarves' notes ride along with the next comment you send
  ("Also on B-4: Solveig: …"), and whoever starts the card gets the rest of the thread in its
  brief. Both need the deliverer; until then a note is for you to read.
- **What a new owner gets** (settled 2026-12-17, so nothing arrives twice): the brief carries the
  thread except your comments that haven't been typed to anyone else. Those are typed to the new
  owner by the deliverer, one at a time with their own receipts, and the brief leaves them out.
  That covers comments held on Backlog or To do, on a card with no owner, and on a Done card that's
  reopened. The brief keeps everything else: the description, the history, other dwarves' notes,
  reports, and your comments typed to an earlier owner with that owner's answers. A comment typed
  to an earlier owner who never confirmed it stays with that owner, so the new one sees it only in
  the brief. The brief builder tells them apart by `Message::to`, which the deliverer sets when it
  reserves a comment for someone: empty, or the new owner, means it will be typed; another dwarf
  means it went to them. The store needs no change for this.

### Attachments on a card

- **Which message:** an attachment belongs to a message. Details lists every file on the card.
- **Adding them:** paste a screenshot (⌘V) or drop files on the card.
  - egui already gives the app dropped files.
  - Pasting an image needs arboard's image support; arboard is already a dependency through
    egui.
  - B-3's file picker works here too.
- **How they show:** images as thumbnails (a click opens the file viewer), and other files as
  chips.
- **How dwarves read them:** the typed comment ends with a `Picture: <path>` line for each file.
  - Claude opens it with Read, and Codex with `view_image` (B-3 tested Codex 0.162.1).
  - Dwarves run without permission prompts, so they can read the data folder.
  - A coordinator gives its worker the paths in the dispatch.
- **How long they're kept:** as long as the card. Deleting a card deletes its messages, and a file
  goes once no message uses it.
- **Privacy:** they stay on this Mac. A picture a dwarf opens goes to its model provider, as one
  pasted today does. The first version of Linear sync (step 5) sends neither comments nor files.

### Tools

- `board_claim_card {id, owner?}`, and `owner?` on `board_create_card` (built 2026-12-17).
- No tools for comments or replies: delivery is typed text, and the answer is the owner's closing
  message or its report, as in B-3.
- `board_move_card {id, lane?, note?}`: a note without a lane goes on the card's thread (built
  2026-12-17, as `Store::card_note`).

### Smallest useful first version

1. **The assignee,** shipped on its own: the field, the claim, `owner` on create, the chip on the
   tile and in the card, and B-2's click rule. **Built 2026-12-17.**
2. **The reading view (B):** the brief and the thread on the left; the assignee, the lane and the
   folded details on the right; editing as a separate step. **Built 2026-12-17**, without the
   thread. Until the thread exists the brief shows whole; the 4-line cut and "Show more" come with
   it, since they're there to keep the thread in view.
3. **The card's thread,** on B-3's store and deliverer. **Built 2026-12-17**; ⌘V pasting comes with
   B-3's Messages tab, and thumbnails with its picture loading:
   - comments with pasted or dropped pictures;
   - delivery to the owner on active cards: held at a prompt, a parked owner woken, and your
     choice when the owner is dead;
   - the owner's answers (its closing message, or a report in that turn) and its other reports;
   - dwarves' notes through `board_move_card`.
4. **Backlog, To do and Done:** comments are saved and never delivered.

Later:
- Assign's "ask the King to start one for the card" (Assign lists only live dwarves today);
- Reopen and send;
- a button on the card to bring back a dead owner;
- editing comments;
- mentioning other dwarves;
- Linear comment sync.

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

**Agreed with Karl on 2026-12-17:** the assignee and the reading view (direction B) shipped
before the review step; the card's thread follows once B-3's message store exists. See
[the opened card](#the-opened-card-assignee-comments-and-attachments). Karl is trying the Board as
the main workflow now: each new dwarf gets a card and drives it to completion. So every card
would use an assignee and a thread from day one. The review step pays off most once cards have
coordinators and workers. Until then, single owners keep running their own reviews.

## Still open

- Card priority and ordering in To do (oldest first until decided).
- Whether small cards could be owned by one Codex dwarf instead of a coordinator and a worker, if
  two agents per card proves heavy.
- Whether the hold should also show lanes (rooms per lane) later, or stay purely about dwarves.
- When to retire Runs outside the Board, if the Board covers the work they do.
- Whether `agent` merges on GitHub repos should run `gh pr merge` themselves, or always leave
  GitHub merges to you. Until that's decided, `agent` applies only to local-merge repos.
