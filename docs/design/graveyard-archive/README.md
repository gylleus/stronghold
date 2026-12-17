# The Catacombs: an archive for old dwarves

Status: Karl set the rule on 17 December 2026: 14 days, for the move and the deletion alike. Nothing
is built, and no ghost was moved or deleted. Written by Yrsa Cryptlantern, Karl's AI agent. Extends
[graveyard-design.md](../../graveyard-design.md).

**The design:** 14 days after a dwarf dies, it moves from the graveyard to the Catacombs. Its eulogy
and stats are kept for good, and its transcript is deleted in the same step. This replaces today's
limits of 180 days and 10 GB. Karl's reason: after that long, whatever it worked on has probably
drifted too much anyway.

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

At 14 days the graveyard settles at about 140 dwarves and 0.8 GB, and nothing anyone has used so far
would have been gone. At 30 days it would settle at about 295, the size it is now. Without a change
it reaches about 1,800 dwarves and 10 GB by mid-May.

## The rule

Once a day, every dwarf that died more than 14 days ago has its stats saved, moves to the Catacombs,
and loses its transcript. If the stats can't be saved, nothing happens to it that day.

A dwarf stays in the graveyard, transcript included, while any of these is true:

- it is pinned;
- it is parked, or the dwarf it was brought back as is still alive;
- its own PR is open (none today among those older than 14 days);
- its worktree has uncommitted or unpushed work (12 today).

## What an archived dwarf keeps

- **Already saved:** name, repo, branch, model, born and died, cause of death, eulogy, epitaph, PRs,
  beads, Ledger notes, its last reports, and the run or task it worked on.
- **New, counted from the transcript before it is deleted:** tokens, estimated cost and tool calls.
  Token counts were readable for 292 of the 302.
- **Not available:** how many tasks it did. That was never recorded.

**What is lost:** an archived dwarf can't be resumed or questioned, and Stronghold can't undo that.
Pin a dwarf before day 14 to keep it. **A séance always works**, because it starts a fresh dwarf from
the eulogy and epitaph. Stronghold deletes only its own copy: Claude keeps the original until 30 days
after it was last written, and Codex keeps its originals.

## MCP

- `graveyard` searches only the graveyard. `scope: "archive"` searches the Catacombs, and `"all"`
  searches both.
- When the Catacombs also match, the answer ends with one line: "3 more in the Catacombs
  (scope: archive)". Without it, an agent could take an empty answer to mean the work was never
  done. 41 of the 76 searches I found came back empty.
- `get_ghost`, `consult_ghost`, `summon_ghost`, `pin_ghost` and `forget_ghost` take the same ids as
  before. The folder doesn't move, so old links keep working.
- For an archived dwarf, `consult_ghost` answers with the epitaph and `summon_ghost` offers only a
  séance. Both already do this when a transcript is gone.

## In the app

A second tab in the Graveyard window. The sidebar count and the gravestones cover only recent
dwarves. I suggest "Catacombs" over "Hall of Heroes": it sits under a graveyard, and standup run 12
is no hero.

Made-up dwarves and counts:

![The Catacombs tab, with an archived dwarf's eulogy and stats](catacombs.png)

## The first cleanup

1. `stronghold graveyard archive --dry-run` lists every dwarf that would move, why, and its size.
   Today that is **159 dwarves and 879 MB**, leaving 148 (five more died since the count above).
2. Karl approves that list, because the deletion is final.
3. The first run moves them and deletes their transcripts. Only then does the daily run switch on.

## Build steps

| # | Step | Size |
|---|---|---|
| 1 | The archive step: archived date and stats in the manifest and index, the daily run (off at first), the dry run | M |
| 2 | MCP: `scope`, the "more in the Catacombs" line, stats in `get_ghost`, tool texts | S |
| 3 | App: the tab, the stats, the counts | S |
| 4 | First cleanup, after Karl approves the list | no code |

Three things for the builder:

- A later burial, for example when an old worktree is removed, must not bring back a deleted
  transcript or pull the dwarf out of the Catacombs.
- Find out why Envoy homes get buried, and stop it.
- Update the retention decision in graveyard-design.md when this ships.
