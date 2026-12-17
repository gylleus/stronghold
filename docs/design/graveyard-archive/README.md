# The Catacombs: an archive for old dwarves

Status: proposal, waiting for Karl. Nothing is built, and no ghost was moved or deleted.
Written 17 December 2026 by Yrsa Cryptlantern, Karl's AI agent. Extends
[graveyard-design.md](../../graveyard-design.md).

**Proposal:** a dwarf leaves the graveyard for the Catacombs 14 days after it dies. Its transcript
is deleted 30 days after it dies, and its eulogy and stats are kept for good. Moving can be undone.
Deleting can't, so it stays off until Karl approves it separately.

## What the graveyard holds today

| | |
|---|---|
| Dwarves | 302, about 10 more each day. The oldest died 31 days ago, when the graveyard began. |
| Disk | 1.67 GB. All but 12 MB is transcripts. The largest dwarf is 105 MB, and the top 10% hold half. |
| Transcripts kept | 297 of 302. For the other 5, none was found at burial. |
| Pinned | 0 |
| Noise | 22 standup runs (7 MB) and 4 Envoy homes (81 MB), which the original design meant to leave out. Reviewers are not a problem: only 3. |
| Pruning | Runs daily, last on 16 December. It has never deleted anything, because its limits are 180 days and 10 GB. |
| MCP answer | 20 dwarves by default, about 8,700 characters. |
| How old a dwarf is when used | All 17 that were brought back had died within about 6 days. The latest read or question came at 12 days. |

The usage row covers one month and can't see questions asked in the app window.

**30 days is too slow for the list.** It would move 4 dwarves today, and the graveyard would settle
at about 295, the size it is now. At 14 days it settles at about 140, and nothing anyone has used so
far would have been gone. Without a change it reaches about 1,800 dwarves and 10 GB by mid-May.

## The rule

| When | What happens |
|---|---|
| 14 days after death | Moves to the Catacombs. The transcript is still there. |
| 2 days after death | The same, for automation runs (such as standups) and Envoy homes. |
| 30 days after death, and at least 14 days after the move | The transcript is deleted, once the stats are saved. |

A dwarf stays in the graveyard while any of these is true:

- it is pinned (pinned dwarves are also never deleted);
- it is parked, or the dwarf it was brought back as is still alive;
- its own PR is open (none today among those older than 14 days);
- its worktree has uncommitted or unpushed work (11 today).

## What an archived dwarf keeps

- **Already saved:** name, repo, branch, model, born and died, cause of death, eulogy, epitaph, PRs,
  beads, Ledger notes, its last reports, and the run or task it worked on.
- **New, counted from the transcript before it is deleted:** tokens, estimated cost and tool calls.
  Token counts were readable for 292 of the 302.
- **Not available:** how many tasks it did. That was never recorded.

**What is lost:** once the transcript is deleted, the dwarf can't be resumed or questioned. Claude
deletes its own copy after 30 days too, so for Claude dwarves this is final. Codex keeps its
originals, so Codex's own copy stays on disk. **A séance always works**, because it starts a fresh
dwarf from the eulogy and epitaph.

## MCP

- `graveyard` searches only the graveyard. `scope: "archive"` searches the Catacombs, and `"all"`
  searches both.
- When the Catacombs also match, the answer ends with one line: "3 more in the Catacombs
  (scope: archive)". Without it, an agent could take an empty answer to mean the work was never
  done. 41 of the 76 searches I found came back empty.
- `get_ghost`, `consult_ghost`, `summon_ghost`, `pin_ghost` and `forget_ghost` take the same ids as
  before. The folder doesn't move, so old links keep working.
- After deletion, `consult_ghost` answers with the epitaph and `summon_ghost` offers only a séance.
  Both already behave this way.
- `pin_ghost` on an archived dwarf brings it back to the graveyard. That is the undo.

## In the app

A second tab in the Graveyard window. The sidebar count and the gravestones cover only recent
dwarves. I suggest "Catacombs" over "Hall of Heroes": it sits under a graveyard, and standup run 12
is no hero.

During the undo period, and after the transcript is deleted (made-up dwarves):

![Catacombs tab during the undo period](catacombs-undo-period.png)
![Catacombs tab after the transcript is deleted](catacombs-for-good.png)

## The first cleanup

1. `stronghold graveyard archive --dry-run` lists every dwarf that would move, why, and its size.
   Today that is **167 dwarves and 851 MB**, leaving 135.
2. Karl approves the list, and they move. This frees no space yet, and pinning undoes it.
3. At least 14 days later, a second dry run lists the transcripts to delete. Nothing is deleted
   until Karl approves that list. Both steps run daily on their own only after their first approval.

## Build steps

| # | Step | Size |
|---|---|---|
| 1 | The move: archived date and stats in the manifest and index, the daily check, the dry run, pin as undo | M |
| 2 | MCP: `scope`, the "more in the Catacombs" line, stats in `get_ghost`, tool texts | S |
| 3 | App: the tab, the stats, the counts | S |
| 4 | First move, after Karl approves the list | no code |
| 5 | Transcript deletion at 30 days, off until Karl approves it | S |

Two things for the builder:

- A later burial, for example when an old worktree is removed, must not bring back a deleted
  transcript or pull the dwarf out of the Catacombs.
- Find out why Envoy homes get buried, and stop it.
