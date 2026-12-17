# The Graveyard: keeping and resurrecting dwarf souls

Status: design approved by Karl on 2026-11-13, nothing implemented yet. His decisions are in the
[Decisions](#decisions-2026-11-13) section. Written 2026-11-13 by Mr. Gravekeeper (Karl's AI
agent) for bead `myr-kp8s`, against local `main` at `23a60b6`, Claude Code 2.1.323 and Codex CLI
0.162.1.

## Verdict

**It's feasible, and mostly as Karl guessed.** A dwarf's "soul" is its agent session file plus a
little Stronghold metadata. Both CLIs resume a session by id from any directory, even after its
worktree has been deleted, as long as the session file is where the CLI looks for it. Both also
fork a session into a new one and leave the original untouched. Experiments are in
[section 3](#3-resurrection-mechanics-what-was-tested).

**Today, souls die on a timer no matter what Stronghold does.** Claude Code deletes transcripts
30 days after their last write (`cleanupPeriodDays`, default 30, and Karl doesn't set it). On this
Mac nothing in `~/.claude/projects` is older than 2026-10-14, apart from two transcripts made by
the desktop app, which are exempt. Codex prunes nothing: its rollouts go back to 2026-07-22.
Stronghold's own close, finish and cleanup paths never touch session files. What they lose is the
link that says which session belonged to which dwarf. 222 of the 295 Claude project dirs for Orca
worktrees belong to worktrees that no longer exist. They hold 662 transcripts (1.84 GB) that can
still be resumed today but will age out within a month.

**The design:** at death, copy each dwarf's session files, compressed, into
`~/Documents/agents/graveyard/<ghost>/` with a `manifest.json` and an `epitaph.md`. Offer three
ways back:

- **Resurrect:** `claude --resume <id> --fork-session` or `codex fork <id>` in a recreated
  worktree. The dwarf comes back as a zombie.
- **Séance:** a fresh dwarf briefed from the epitaph.
- **Consult:** a read-only question to the ghost, and nothing spawned.

## Decisions (2026-11-13)

Karl's answers, recorded by Mr. Gravekeeper:

| Question | Decision |
|---|---|
| Where ghosts live | `~/Documents/agents/graveyard`, next to the Ledger, archive and notes |
| Retention | Updated 2026-12-17. After 14 days eligible dwarves enter the [Catacombs](design/graveyard-archive/README.md) and lose their transcripts. Manifests, epitaphs, eulogies and stats stay. A pin keeps the dwarf in the graveyard. |
| How a dwarf comes back | Always as a **new session**: Claude `--resume <id> --fork-session`, Codex `codex fork <id>`. The ghost stays a clean snapshot. |
| How a risen dwarf looks | Visibly undead, a **zombie dwarf**, with flies, stink lines, dust and grave smoke coming off it ([section 4.6](#46-risen-dwarves-look-undead)) |
| Where the graveyard is in the hold | **At the top**, on the surface, with gravestones. Clicking it lists the dead dwarves with their eulogies ([section 4.7](#47-the-graveyard-on-the-surface)). |
| What happens when Karl deletes a dwarf | Its context is saved to the graveyard and a **eulogy** is written ([sections 4.1–4.2](#42-when-ghosts-are-captured)) |
| Claude's `cleanupPeriodDays` | Left at the default 30. The graveyard keeps its own copy, and the reconciler buries idle transcripts at 21 days and snapshots parked dwarves weekly. |
| Backfill of the 662 orphaned transcripts | Not wanted. Capture starts with the dwarves that die after phase P2 ships. |

These defaults stand unless Karl says otherwise:

- Bury every dwarf at every close.
- Leave out the Envoy, Inspector and Lorekeeper.
- Rely on FileVault for encryption at rest.

## 1. What a soul is today

### Claude Code

| Piece | Where | Needed to resume? |
|---|---|---|
| Transcript | `~/.claude/projects/<encoded cwd>/<session-id>.jsonl`. The encoding turns every character that isn't a letter or digit into `-` (`encode_project_dir`, `src/claude/sessions.rs:38`). Each line carries `cwd`, `gitBranch`, `version` and `sessionId`. | **Yes.** It is the whole conversation. |
| Subagent transcripts and large tool outputs | The sibling dir `<session-id>/subagents/*.jsonl` and `<session-id>/tool-results/*` | No. Keep them anyway: the transcript points at tool-result files by absolute path. |
| Rewind checkpoints | `~/.claude/file-history/<session-id>/` | No. Only `/rewind` uses them. |
| Plan-mode plans | `~/.claude/plans/<slug>.md` | No. Nice to have. |
| Auto memory | `~/.claude/projects/<encoded main checkout>/memory/` | No. It is keyed by the repo's main checkout, not the worktree, so it outlives every dwarf. |
| Runtime files | `~/.claude/sessions/<pid>.json` (peer tokens), `session-env/`, `shell-snapshots/`, `paste-cache/` | No. **Never copy them**: they hold live tokens. |
| Folder trust | `~/.claude.json`, per path | No. Interactive resume in an untrusted new folder stops at the trust dialog first, and its default answer is "No, exit". |

Sizes over the last 30 days: 2,185 transcripts in 295 Orca-worktree project dirs. Counting the
sibling dir, the median is 0.6 MB, p90 is 2 MB and the largest is 189 MB, 4.8 GB in all. They
gzip about 4.2×. The Envoy home alone has 1,321 sessions: it is a standing session that clears
itself often.

### Codex

| Piece | Where | Needed to resume? |
|---|---|---|
| Rollout | `~/.codex/sessions/YYYY/MM/DD/rollout-<ts>-<id>.jsonl`. The first record is `session_meta` (id, cwd, source, `forked_from_id`). | **Yes.** It must sit at the **exact path** in the thread's database row. |
| Thread row | `~/.codex/state_5.sqlite`, table `threads` (`rollout_path`, `cwd`, `title`, `git_branch`, `history_mode`) | Yes, for lookup. Keep a JSON copy and never write to the DB. |
| Fork lineage | Parent rollouts named by `forked_from_id` | **Yes, for forks.** A fork cannot be resumed without its parent. Real dwarves are interactive `cli` rollouts with no parent (all 191 in November), so usually one file is enough. |
| Thread names, prompt history, memories | `session_index.jsonl`, `history.jsonl`, `memories_1.sqlite` | No. |

Codex keeps everything: 908 rollouts back to July, 2.2 GB.

### Stronghold and Orca

| Piece | Where | Notes |
|---|---|---|
| Terminal-to-Claude-session link | `<data dir>/session-map.jsonl`, written by the SessionStart hook (`hooks/stronghold-session-hook.sh`). Each line has paneKey, tabId, worktreeId, sessionId, transcriptPath, cwd and source (`startup`, `clear`, `compact` or `resume`). | The only exact link. **Trimmed to its last 2,000 lines at 1 MB**, so it reaches back only to 2026-10-20 (about three weeks). For Codex the link is a guess: the newest interactive rollout whose cwd is the worktree (`src/codex/rollouts.rs`). |
| Finishes, reports, merges, failed runs | `<data dir>/history.jsonl` (`src/history.rs`) | A `FinishedSession` records node id, handle, label, outcome, summary, PR, worktree and branch, but **no session id**. |
| Last progress line | `<data dir>/status-summaries/<handle>.json` | Good material for the epitaph. |
| Reports to Karl | `<data dir>/agent-reports.json` | |
| Parked, interrupted spawns | `parked.json`, `interrupted-spawns.json` | |
| Removed worktrees | `<data dir>/worktree-cleanup.jsonl`, plus `~/Documents/agents/archive/…` (`branch.bundle`, patches, untracked files) and `notes/` | The code half of a resurrection. |
| Orca | Terminal handle and title, worktree id, branch, run/task/dispatch ids, `agent-hooks/last-status.json` | |
| Kickoff prompt and the dwarf's name | Only in the transcript, as the first real user message ("You are Mr. Gravekeeper, a dwarf…") | |

**What resuming needs:** only the transcript for Claude, and the rollout (at its original path)
plus its thread row for Codex. Everything else serves the epitaph or rebuilds the workspace.

## 2. How souls disappear today

| Path | What it does | Session files |
|---|---|---|
| `close_agents` (`src/close.rs`) | `orca orchestration worker-stop`, then `orca terminal close` | Untouched. Stronghold forgets the terminal once it fades. |
| `finish_session` (`src/finish.rs`) | Records a `FinishedSession` in history, then runs the same close. Keeps the worktree. | Untouched. The session id isn't recorded. |
| `clean_worktrees`: manual, automatic (`src/worktrees/automatic.rs`) and wrap-up | `orca worktree rm` or `git worktree remove` (`src/worktrees.rs:1883`, `execute_with_policy` at `:2026`). Saves notes and archives unpushed work first. Orca deletes only branches it can prove merged. | Untouched: nothing under `src/` reads `~/.claude` or `~/.codex` in these paths. The project dir is orphaned, but resume still works (tested). |
| `clean_shells` and the shell sweeper (`src/shells.rs`) | Close bare shells only, where the agent has already exited | Untouched |
| `park_agents` (`src/park.rs`) | Keeps the terminal, session and worktree | Untouched, but a dwarf parked for more than 30 days can lose its transcript to Claude's sweep (below). |

What actually destroys a soul:

1. **Claude's retention sweep.** The 2.1.323 binary says: "Number of days to retain chat
   transcripts before automatic cleanup (default: 30) … Cleanup deletes data only on this
   computer". Ordinary `claude` processes run the sweep, so any session on this Mac can trigger
   it, and it goes by the last write. On disk, the transcript dates drop off a cliff at
   2026-10-14, exactly 30 days ago. Sessions written by the
   desktop app are exempt (`desktopSessionCleanupPeriodDays`), which explains the two survivors
   from August. I did not check whether the sweep skips a transcript that a live, parked process
   still owns.
2. **Losing the link.** Once `session-map.jsonl` trims its old lines, nothing records which
   session a closed dwarf ran, and `history.jsonl` never stored it.
3. **Codex:** only Karl deleting files by hand. Moving a rollout to another date folder also breaks
   it.

## 3. Resurrection mechanics: what was tested

Throwaway sessions in `/private/tmp/gk-exp`, run with every `ORCA_*` and `CLAUDE*` variable
cleared so that no Stronghold or Orca hook fired. Claude used `--model haiku --strict-mcp-config`;
Codex ran with hooks off, every MCP server disabled and low effort. Each session was told a secret
word and created a file.

### Claude Code 2.1.323

| # | Test | Result |
|---|---|---|
| C1 | `--resume <id>` from the same cwd | Works |
| C2 | Worktree deleted, `--resume <id>` from another dir, both `-p` and the interactive TUI | **Works.** Claude finds the id in any project dir. New turns are appended to the original file, and new lines carry the new cwd. |
| C3 | Project dir deleted (what the 30-day sweep does) | `No conversation found with session ID: …` |
| C4 | Copy put back into the current cwd's project dir, or into an unrelated one | Works |
| C5 | `--resume /path/to/<id>.jsonl` | Works, but **appends to that file in place.** Never point it at the graveyard copy without `--fork-session`. |
| C6 | `--resume <ghost path> --fork-session` from a new cwd | **Works.** New session id, a full self-contained copy in the new cwd's project dir, ghost unchanged. The model still remembers the old absolute paths ("created note.txt at …/wt1"). |
| C7 | `-p --resume <ghost path> --fork-session --no-session-persistence` | Answers from the ghost's memory, writes no transcript, ghost unchanged. This is **consult**. |
| C8 | Interactive resume in an untrusted new folder | The trust dialog comes first, with "No, exit" selected |

### Codex 0.162.1

| # | Test | Result |
|---|---|---|
| X1 | cwd deleted, `codex exec resume <id>` from another dir | **Works.** Appends a `turn_context` with the new cwd, and `threads.cwd` is updated. |
| X2 | Rollout removed | `no rollout found for thread id …` |
| X3 | Rollout put back under a **different** date dir | Still `no rollout found`: the lookup uses `threads.rollout_path` |
| X4 | Rollout put back at the **exact original path** | Works |
| X5 | `codex exec fork <id>` | Works, original unchanged. The fork **depends on its parent**: with the parent hidden, resuming the fork fails with `invalid paginated history lineage … missing source rollout`. |
| X6 | Interactive `codex resume <id>` from a different cwd | The TUI asks: *1. Use session directory / 2. Use current directory / 3. Always… / 4. Always…*. Answer it, or launch in the session's own cwd. |

### What breaks, and how to handle it

- **Stale paths:** the ghost remembers absolute paths. Recreating the worktree at the **same
  path** lines everything up. Otherwise the wake prompt says "your old worktree X is now Y".
- **Missing branch:** Orca deletes only branches it can prove merged, so unmerged branches
  survive. Unpushed work is in `archive/…/branch.bundle`. Merged work is already on main. Recreate
  from the local branch, then the remote branch, then the bundle, then the base.
- **cwd mismatch:** Claude doesn't mind. Codex asks (X6).
- **The world moved:** main moved on, PRs merged or closed, beads closed. The wake prompt must
  tell the ghost to re-check before it acts, and give it the facts Stronghold knows.
- **Huge sessions:** resuming near the context limit compacts right away. Séance avoids that.
- **CLI drift:** if a future CLI version can't read an old transcript, fall back to séance.
- **Identity:** a resurrected dwarf is a new terminal with a new node id. The manifest links the
  old node's reports and history, and the spawn reuses the dwarf's name and label.

## 4. Design

### 4.1 Where ghosts live

```
~/Documents/agents/graveyard/            # $STRONGHOLD_GRAVEYARD_DIR overrides; 0700
  .metadata_never_index                  # keep Spotlight out
  index.jsonl                            # one line per ghost; append-only, locked like history.rs
  2026/11/2026-11-13-mr-gravekeeper-4ace2c30/
    manifest.json
    epitaph.md                           # deterministic facts
    eulogy.md                            # model-written, shown in the graveyard
    soul/claude/<encoded cwd>/<session-id>.jsonl.gz
    soul/claude/<encoded cwd>/<session-id>/subagents/*.jsonl.gz
    soul/claude/<encoded cwd>/<session-id>/tool-results/…
    soul/codex/sessions/2026/11/13/rollout-…-<id>.jsonl.gz   # plus any forked_from_id parents
    soul/codex/threads/<id>.json         # the threads row, read-only copy
    stronghold/                          # status summary, this node's reports and history events,
                                         # its session-map lines
```

Paths under `soul/` mirror their original locations, so putting a soul back is a copy to the same
relative path.

The graveyard sits **next to** `ledger/`, `archive/` and `notes/` in the agents dir
(`crate::paths::agents_dir`), and **never inside the Ledger**. basic-memory indexes every file
under its root into SQLite and vector search. Transcripts there would flood `search_notes` and put
secrets into the index.

**Ledger link:** no ghost content goes into the Ledger. The manifest lists the Ledger notes the
dwarf wrote (titles from its `write_note`/`edit_note` calls), so the epitaph can point at them. A
Ledger entry may cite a ghost id. The graveyard has its own search: `index.jsonl` plus the epitaph
text, served by the `graveyard` MCP tool.

`manifest.json` (schema 1):

```json
{
  "schema": 1,
  "ghost_id": "claude:4ace2c30-3f2d-4d41-9dc2-7416bff72959",
  "name": "Mr. Gravekeeper",
  "label": "dwarf-graveyard-research",
  "agent": "claude", "model": "opus", "effort": "xhigh",
  "kind": "terminal",
  "repo": "myrstack",
  "worktree": { "path": "/Users/…/orca/workspaces/myrstack/dwarf-graveyard-research",
                "orca_id": "ee8262ee-…", "branch": "gylleus/dwarf-graveyard-research",
                "head": "23a60b6", "base": "main", "archive": null },
  "orca": { "handle": "term_71d9…", "node_id": "term:term_71d9…", "run_id": null,
            "task_id": null, "dispatch_id": null },
  "links": { "beads": ["myr-kp8s"], "linear": [], "prs": [], "ledger_notes": ["…"] },
  "death": { "at_ms": 0, "cause": "closed|finished|worktree_removed|vanished|aging|manual",
             "finish_outcome": "done", "finish_summary": "…", "last_status": "…" },
  "sessions": [
    { "agent": "claude", "id": "4ace2c30-…", "role": "main|cleared|subagent|lineage",
      "original_path": "~/.claude/projects/-private-…/4ace2c30-….jsonl",
      "ghost_path": "soul/claude/-private-…/4ace2c30-….jsonl.gz",
      "bytes": 273424, "sha256": "…", "first_ts": "…", "last_ts": "…", "cwd": "…",
      "cli_version": "2.1.323" }
  ],
  "previous_ghost": null,
  "pinned": false,
  "captured_by": "stronghold <commit>"
}
```

`epitaph.md` is extracted without a model, so it is cheap, deterministic and leaks nothing new:

- name, label, repo, branch and HEAD, plus the archive path if there is one;
- dates (born, last active, died) and the cause of death;
- the kickoff prompt (first real user message, cut to about 1,500 characters);
- the finish summary and outcome, the last status summary, and the last three reports to Karl;
- PRs, beads, Linear issues and Ledger notes;
- the last assistant message, cut to about 1,500 characters;
- a "How to summon" block with the exact commands.

`eulogy.md` is the part Karl reads in the graveyard (his request, 2026-11-13). It is written by a
model at burial, after the epitaph:

- **Content:** 80–150 words in a warm dwarven voice that stays factual: who the dwarf was (name
  and task), what it did (key decisions, PRs, merges), how it ended (finished, handed over, or
  closed mid-work), what it left unfinished, and its last words (a line from its final message).
- **Input:** the epitaph facts plus a condensed transcript: the kickoff, Karl's messages, the
  dwarf's last few assistant messages and its reports. Capped at about 20k tokens. No raw tool
  output, which keeps cost down and secrets out.
- **How it runs:** the same sandboxed one-shot call that status summaries already use
  (`src/status_summary/worker.rs`): `claude -p --model haiku --effort low --no-session-persistence
  --max-turns 1 --tools "" --strict-mcp-config --setting-sources "" --settings
  '{"disableAllHooks":true}'`, with a eulogy system prompt and a budget of about $0.05. Model
  output is untrusted display text: it is never executed, and it passes the token scrubber.
- **If it fails:** the headstone shows the epitaph's one-line summary, and the writer retries on
  later reconciler ticks, up to 3 tries, while the latest burial is under 30 days old.
- **Updates:** when a ghost is buried again with new context (its transcripts, reports, death or
  finish changed), the eulogy is rewritten and the old one kept as `eulogy-<n>.md`, shown until
  the new one lands. A burial with nothing new, or a snapshot of a dwarf still alive, costs no
  call, and at most 20 eulogies are written in a rolling hour.

### 4.2 When ghosts are captured

There are two steps, so that closing never waits on copying gigabytes:

1. **Death certificate (synchronous, tiny):** at the moment of death, Stronghold still knows the
   node, its terminal, pane key, worktree, branch, run ids and session ids. It writes these to
   `<data dir>/graveyard-queue.json`.
2. **Embalming (background thread):** works through the queue. It finds the files, copies,
   gzips and checks the sha256 of each, writes the manifest and epitaph, and appends to
   `index.jsonl`. The queue survives restarts. This is safe because closing a terminal deletes
   no session files (section 2).
3. **Eulogy (background, after embalming):** writes `eulogy.md` (section 4.1). The headstone
   appears in the graveyard as soon as the death certificate is written. It shows "A eulogy is
   being written…" until the eulogy lands, normally within a minute.

So deleting (closing) a dwarf in Stronghold is enough to put it in the graveyard, with its
context saved and a eulogy written. The other triggers below catch dwarves that leave any other
way.

| Hook point | Cause |
|---|---|
| The close plan runs, from the UI and from control `close` (`src/control/commands.rs:288`), before `CloseTerminal` | `closed` |
| `finish_session`, next to `FinishedSession::record` (`src/finish.rs:198`) | `finished` |
| `execute_with_policy` (`src/worktrees.rs:2026`), before `orca worktree rm`: every session whose cwd is that worktree, plus the archive path | `worktree_removed` (updates an existing ghost if the dwarf was already buried) |
| **Reconciler**, on a poller tick every ~10 min: sessions in `session-map.jsonl` or Codex rollouts whose terminal is gone and that have no ghost | `vanished`: Karl closed the tab, Orca crashed, the agent exited |
| Reconciler: dwarf transcripts not written for 21 days and not buried; parked dwarves get a weekly snapshot | `aging`: beats the 30-day sweep |
| `bury` MCP tool or button | `manual` |

**Which sessions belong to a dwarf:**

- Claude: every session id in `session-map.jsonl` for its pane key. `clear` starts a new id, but
  `compact` keeps the same one (seen in live session-map data by P1, 2026-11-13). The newest id is
  `main`. If the map has nothing, fall back to `SessionLocator` by
  worktree cwd, keeping `entrypoint: cli` only.
- Codex: the mapped rollout plus its `forked_from_id` chain.

**Left out:**

- `sdk-cli` transcripts: Stronghold's own `claude -p` helpers.
- Inspector and Lorekeeper passes (`FinishedSession::is_maintenance_pass`).
- The Envoy: a standing session that clears all the time. Optionally snapshot it on demand only.
- Subagents as separate ghosts. They travel inside their parent's soul.

**Idempotent:** `ghost_id = <agent>:<main session id>`. Burying again adds sessions and updates the
cause or archive. It never duplicates. A summoned dwarf that dies again becomes a new ghost with
`previous_ghost` set.

### 4.3 Size, retention, secrets

- **Volume:** about 130 finishes and 430 worktree removals a month. With a median soul of 0.6 MB
  and gzip at 4.2×, that is roughly **50–150 MB a month**, with rare outliers of about 45 MB each
  compressed. That's 1–2 GB a year.
- **Retention (2026-12-17)**. At 14 days from death, Stronghold saves token counts, estimated
  cost and tool calls and marks the ghost archived in the manifest and index before deleting
  only its graveyard `soul/`. The id, folder, epitaph, eulogy and stats stay. A séance still
  works. A pin, parking, a live or risen dwarf, an open PR of its own, unsaved work, uncertain
  checks or a summon or consultation in progress keep it out of the run. There is no size cap.
  A later burial cannot recapture an archived session. A remaining soul under an archive
  mark is retried using the saved stats.
- **Activation**. Run `stronghold graveyard archive --dry-run` and review its list. Deletion
  is final. Only after Karl approves that exact list, use
  `stronghold graveyard archive --plan-digest <plan_digest>`. A changed list requires new
  approval. Only a successful nonempty run enables the daily pass for that graveyard.
- **Secrets:** transcripts hold raw tool output, which can include environment dumps, tokens and
  customer data. So:
  - Everything stays local: mode 0700/0600, `.metadata_never_index`, never inside the Ledger,
    never synced, uploaded or attached anywhere.
  - Capture refuses, and warns Karl, if the graveyard path resolves under iCloud
    (`~/Library/Mobile Documents`) or `~/Library/CloudStorage`. Right now `~/Documents` is not
    synced and Time Machine has no destination.
  - MCP tools return the manifest and epitaph only, never raw transcript text.
  - The epitaph passes a token scrubber (`ghp_`, `xox[abp]-`, `sk-`, `AKIA`, `Bearer`, JWT shapes)
    because it is the part that gets shown and quoted.
  - Never copy `~/.claude/sessions/*` or Orca hook tokens.
  - **Consult and resurrect send the ghost's context back to the model provider.** That is the
    same provider that saw it the first time, and Karl triggers it explicitly.

### 4.4 Summoning

Three modes, from most to least faithful:

**Resurrect: the same mind, continued.** `summon_ghost` builds a plan, shows it in a dry run, and
then:

1. **Restore the soul if it's missing.** Copy each file back to its `original_path` (gunzip), and
   never overwrite. If the file already exists and its sha256 differs, the live copy has moved on:
   fork from the ghost copy instead. Codex rollouts must go back to their exact path (X3/X4), with
   the parent chain restored first (X5). If the thread row is gone, fall back to séance.
2. **Rebuild the workspace.** In order of preference:
   - the original worktree, if it still exists;
   - the same path, recreated from the local branch, the remote branch, then the archive bundle.
     `orca worktree create --name <old name> --branch <branch>` puts it back under
     `~/orca/workspaces/<repo>/<name>`. Not verified: whether that checks out an existing
     branch or refuses. If it refuses, use `git worktree add` and then let Orca pick the
     worktree up;
   - a new worktree from base.

   The same path is preferred because the paths line up and Codex doesn't ask about its cwd.
3. **Launch through the existing spawn path** (`src/spawn/mod.rs` `launch_command`, with resume
   args added):
   - Always a new session (Karl's decision): the ghost stays a clean snapshot and summoning it
     twice doesn't collide.
   - Claude: `claude --dangerously-skip-permissions --resume <id> --fork-session [--model …] '<wake prompt>'`.
     The fork is a self-contained copy (C6).
   - Codex: `codex --dangerously-bypass-approvals-and-sandbox fork <id> '<wake prompt>'`, in the
     session's cwd. A Codex fork keeps reading its parent rollout (X5). Step 1 has already put
     the parent back at its exact path, and when the risen dwarf dies, its capture follows
     `forked_from_id`, so the parent goes into the new ghost too. If the cwd differs, Stronghold
     answers the cwd prompt, if fork asks it as resume does (X6), with "2" through `press_key`.
   - `spawn/verify.rs` must accept a resumed TUI, which shows the old transcript before the new
     prompt, and must handle the Claude trust dialog for a new path.
4. **Wake prompt** (a template in the playbook):
   > You are {name}, resurrected by Karl on {date}. You were closed on {died} ({cause}). Your
   > worktree is now {new path} (was {old path}), branch {branch} at {head}. Since then: {main
   > moved N commits; PR #… merged/closed; bead … status}. Re-check git status, main and your PR
   > before acting. Karl's request: {text or "report where you left off and wait"}.
5. **Relabel** the new terminal with the old label and name, mark it risen (section 4.6), and add
   a `Summoned` history event.

**Séance: a fresh mind with the memories.** A normal `spawn_session` whose kickoff is the epitaph,
the wake prompt and a pointer to the ghost dir: "read `epitaph.md`; if you need detail, ask with
`consult_ghost`". Use it when the soul was pruned, when resume fails, when the session is enormous,
or when Karl wants a clean start.

**Consult: ask without spawning.** Gunzip the soul to a temp file, then run
`claude -p --resume <tmp> --fork-session --no-session-persistence --model <cheap> '<question>'`
(C7). Codex: `codex exec fork <id> '<question>'` against a restored copy, deleting the fork's
rollout afterwards. This answers "why did Sir Sweepwell pick X?" with no dwarf and no new
transcript.

### 4.5 MCP tools and control API

| Tool | Acts? | Arguments | Returns |
|---|---|---|---|
| `graveyard` | read | `{scope?, query?, repo?, since?, cause?, limit?=20}` | Ghost lines: name, label, repo, died, cause, branch, PR, one-line summary, `ghost_id`, soul kept or pruned |
| `get_ghost` | read | `{ghost_id}` | The manifest (without raw paths to secrets) and `epitaph.md` |
| `consult_ghost` | read (costs tokens) | `{ghost_id, question, model?}` | The ghost's answer. Nothing is spawned or persisted. |
| `summon_ghost` | **acts** (like `close_agents`) | `{ghost_id, mode: "resurrect"\|"seance", worktree: "original"\|"new"\|<path>, prompt?, model?, dry_run?=true}` | The plan: restore steps, worktree steps, exact launch command, warnings (dirty path, branch missing, soul pruned, live copy newer than the ghost). With `dry_run=false`: the new node id. |
| `bury` | acts | `{ids, note?}` | Ghosts captured now without closing (the snapshot also serves parked dwarves) |
| `forget_ghost` | acts, Karl only | `{ghost_id, keep_epitaph?=true}` | Deleted soul (and the epitaph too if `keep_epitaph=false`) |

Control methods to match: `graveyard.list`, `graveyard.get`, `graveyard.summon`,
`graveyard.bury` and `graveyard.forget`. `summon` reuses the spawn executor.

### 4.6 Risen dwarves look undead

Karl asked for revived dwarves to look different, like zombie dwarves. Dwarves are cutout puppets
drawn in code. `dwarf_look` (`src/ui/farm/mod.rs:2292`) builds each one with
`Look::for_role(role, seed_of(node id))` and dresses it in its agent's livery.

**Marking a node risen:** `summon_ghost` writes `<data dir>/risen.json`, keyed by the new node id:
`{ghost_id, original_node_id, name, risen_at_ms}`. This is an overlay like `parked.json`
(`src/park.rs`), so it survives restarts and the MCP process can read it. An entry is dropped
when its terminal is gone.

**The same face, undead:** a risen dwarf is seeded from its **original** node id, so it keeps the
features Karl knew it by. Then a `Look::risen()` transform goes on top:

- **Skin** goes sickly grey-green: desaturated and shifted toward a moss hue. Hair and beard go
  ashen.
- **Clothes** are faded and torn: the tunic and trousers are darkened and desaturated, with a
  ragged hem.
- **Stitches** across the brow or cheek, as a new `Extras.stitches` next to `scar` and
  `eyepatch`.
- **Eyes** glow pale green, with a small glow shape behind them.
- **Pose:** a shamble. Its walk is slower and uneven, its head tilts, and when idle it stands
  arms-forward. Under reduced motion it holds a still arms-forward pose.
- **Rot particles** (Karl's addition, 2026-11-13):
  - **Flies:** two or three dark specks circle the head on uneven loops, with a flicker of wing.
    Now and then one wanders off and comes back.
  - **Stink lines:** two wavy green lines rise from the shoulders, drift up and fade, out of
    phase with each other. They are the classic cartoon smell.
  - **Dust:** a small grey-brown puff at every footfall of the shamble. Crumbs of earth
    sometimes fall from its clothes while it stands still.
  - **Grave smoke:** low grey-green wisps curl around its feet. They are thick for the first
    minutes after it rises, then settle to an occasional puff.
  - **The rising:** when the zombie climbs out of its grave, clods of earth burst out in the
    same ballistic arc as the gold-coin burst (`flight` in `src/ui/farm/particles.rs`), with a
    plume of smoke.

  How they are built:
  - **Like today's particles:** pure functions of the dwarf's seed, the time and its pose, with
    no stored particle state.
  - **Capped:** about a dozen shapes per zombie.
  - **Scale:** below a small on-screen size the flies are dropped, and the stink lines stay so
    the dwarf still reads as rotten.
  - **Reduced motion** (`death::reduce_motion()`): nothing moves. One fly and the two stink
    lines are drawn still beside the dwarf.
  - **The 3D hold** samples the same frames, as it already does for command embers.
  - **Small palettes:** these are shapes (specks, wavy lines, puffs), so they survive the small
    pixel palettes too.
- **Shapes, not only colour:** the stitches, the torn hem and the eye glow are shapes. Stronghold
  can render through a small imported pixel palette (`src/ui/dwarf/palettes.rs`), and the look
  has to read there too, the way guild crests already do.

**Everywhere else:**

- The sidebar row and the hover card show a small headstone glyph and "Risen 13 Nov · was
  closed 2 Oct".
- The node's details link back to its ghost and epitaph.
- A risen dwarf that dies again is buried as a new ghost with `previous_ghost` set. If it is
  summoned again, it rises again, and the epitaph counts the risings.

### 4.7 The graveyard on the surface

Karl wants the graveyard at the **top** of the hold, with gravestones (2026-11-13). The hold is a
side view with sky above the surface, the throne row beneath it, and galleries in the rock below
(`src/ui/farm/layout.rs`). The surface already holds the landing and the Ledger's archive
building, which share a compact strip (`src/ui/farm/surface.rs`, `ledger.rs`). The dead are
buried up there, on the mountainside under the sky:

- **The plot:** a fenced graveyard on the surface strip after the buildings (the archive, then the
  rune stone and temple when the Envoy is live), as
  `Scene.graveyard: Option<Rect>` next to `Scene.ledger`. It keeps its own scale, like the other
  surface buildings, so it stays usable in a packed hold.
- **Gravestones:**
  - One stone per ghost, for the most recent dead (as many as fit, about 6–10), with a "+N" stone
    for the rest.
  - The shapes vary by seed (rounded slab, cross, rune-stone). A pinned ghost gets a small
    lantern.
  - A fresh grave has a mound of turned earth for its first day. A stone whose eulogy is still
    being written shows a faint quill.
  - Hovering a stone shows the dwarf's name, the date it died and the first line of its eulogy.
- **Death ties in:** today a closed dwarf falls to the bottom of the farm and fades
  (`src/ui/farm/death.rs`). Instead, its ghost floats up the shaft to the graveyard and a new
  stone rises. Under reduced motion the stone just appears.
- **Rising ties in:** when a ghost is summoned, its stone cracks, the zombie dwarf (section 4.6)
  climbs out and walks down to its worktree, and the stone stays, marked "risen".
- **Clicking the graveyard** opens a **Graveyard modal**, using the same pattern as the Ledger
  modal (`open_ledger` in `src/ui/farm/mod.rs`; it keeps the workspace as it was):
  - **On the left,** a list of the dead, newest first: name, label, repo, date of death and how
    it ended (finished, handed over, closed, vanished). It has search and a repo filter.
  - **On the right,** the selected dwarf's **eulogy** in full, then the epitaph facts (task,
    branch, PRs, beads, Ledger notes, how long it lived) and the buttons **Resurrect**,
    **Séance**, **Consult**, **Pin** and **Forget**. Consult opens a small chat box.
    Resurrect and Séance show `graveyard_summon`'s dry-run plan:
    - the worktree step, the files to restore and the exact launch;
    - the warnings, and why a real run would be refused;
    - an optional request for the dwarf.

    Confirm runs that plan by its digest. A plan that changed since is shown again, to be
    confirmed again. Once the dwarf is up, the window closes and the new dwarf is selected.
  - Clicking a single stone opens the modal with that dwarf selected.
- **Elsewhere:** the sidebar gets a "Graveyard (N)" link that opens the same modal, and the
  worktree-cleanup dialog says "souls will be buried" for each worktree it removes.

### 4.8 Restart recovery: raising the fallen

**Why.** On 2026-11-16 Karl's Mac rebooted at about 12:04 and all 19 live dwarves died. None of
them was closed, so nothing captured them. The installed app also predated P2, so nothing was
buried. The King restarted 17 of them as **new** sessions, rebuilding context from scratch. Their
real sessions were still on disk the whole time.

**What Karl asked for.** After a restart, Stronghold notices the dwarves whose sessions are still
on disk but whose terminals are gone, and offers to bring them back, ideally in one click. A
brought-back dwarf is a real `claude --resume <id>` / `codex resume <id>` in the same worktree.
This is not the graveyard's fork:
- A fallen dwarf was never closed. It continues as the **same session**: same id, same
  transcript.
- It is not a zombie.

**Facts this rests on** (checked against main `285191e` and the machine after the reboot):

- Stronghold keeps no list of its live dwarves.
  - `session-map.jsonl` is the only record mapping a terminal to its session. It is Claude-only
    (a start hook), keyed by an Orca pane key that a new terminal never reuses, and trimmed to
    2,000 lines. The Envoy fills more than half of those.
  - Codex sessions are only guessed live from the newest rollout for the worktree
    (`codex/rollouts.rs`), and that guess is never saved.
  - `parked.json` drops a dwarf once its terminal is gone.
- Orca keeps `sleepingAgentSessionsByPaneKey` in `profiles/<id>/profile-state.db`, covering both
  Claude and Codex. At shutdown it stamped working sessions `origin=quit`. It lost some records
  in the reboot, though, so it is a fallback source, never the primary one.
- Orca's `runtimeId` (`orca status --json`) changes when Orca restarts. A terminal that vanishes
  while the runtime id stays the same was closed normally; that case belongs to P2.
- Resume is not fork:
  - Claude `--resume <id>` keeps the id and appends to the same file. It works from any directory.
  - Codex `resume <id>` needs the rollout at its exact path and must run in the original cwd, or
    it asks. Its ids share 8-character prefixes, so always use full ids.
- P2's reconciler buries a dwarf as `vanished` after two missed 10-minute checks, unless one of
  its session ids is live again. A same-session resume therefore keeps the dwarf out of the
  graveyard, provided it happens before the reconciler buries it.

**Design.**

1. **The roster** (`<data>/roster.json`, atomic writes, private directory).
   - Stronghold writes it on every poll that changes the live set. Each live dwarf gets one row:
     - node id, terminal handle and pane key;
     - worktree id and path, repo, branch;
     - label;
     - kind (coordinator, worker, terminal) and agent (claude or codex);
     - the **full session id** and transcript path, where known;
     - model and effort, where known;
     - run, task and dispatch ids;
     - the parked flag;
     - last state and status summary;
     - the Orca `runtimeId` and a last-seen time.
   - Session ids come from the session map, the live locators, and Orca's sleeping-session store
     as a read-only fallback. The roster records the id **while the dwarf is alive**, when the
     guess is still unambiguous.
   - A dwarf closed through Stronghold (`close_agents`, `finish_session`, worktree cleanup) leaves
     the roster with that cause and is never offered.
   - The Envoy, Inspector and Lorekeeper are left out if Stronghold restarts them itself; the
     worker checks this.
2. **Detection.** The check runs once Orca's runtime is reachable and its terminal list is fresh
   and not truncated. It fails closed: an error or a truncated list means no verdict yet.
   - A roster row is **fallen** when all of these hold:
     - its `runtimeId` differs from the current one;
     - its terminal is gone;
     - no live terminal runs its session id.
   - The cause is `reboot` when the machine's boot time (`sysctl kern.boottime`) is later than
     the row's last-seen time, and `orca_restart` otherwise.
   - A live terminal whose session can't be resolved blocks a row only when it could be running
     that session. That means it sits in the row's worktree, or its process arguments name the
     session id, or its processes can't be read and it runs the same agent. A transcript written
     to after the restart (its mtime later than `kern.boottime`, or the Orca runtime's start
     time) also blocks the row. Writes in the last seconds before the crash don't.
     - A row held for this reason is listed as uncertain, with the terminal that blocks it. It
       never disappears silently.
     - An unrelated terminal that can't be resolved doesn't hold up the others. After a real
       reboot there is always at least one.
   - Fallen rows go to `<data>/fallen.json`, grouped by the restart that felled them.
3. **The raise plan** (a dry run, like summon's, with a `plan_digest`). For each fallen dwarf,
   it gives one step:
   - **Free worktree:** launch here.
   - **Busy:** someone already works there, using P4's fail-closed `who_works_in`. The dwarf isn't
     raised; the step shows who works there.
   - **Worktree missing:** not raisable in this phase. The step points to `summon_ghost` if the
     dwarf is buried.
   - **Session missing:** the transcript or rollout is gone, so the dwarf can't be raised. Its
     row offers séance through the graveyard, if there is a ghost.

   It also gives the exact launch command:
   - Claude: `claude --dangerously-skip-permissions --resume <id> [--model <m>] [--effort <e>] '<wake>'`.
   - Codex: `codex --dangerously-bypass-approvals-and-sandbox resume <full id> '<wake>'`, run in
     the original cwd.

   It is launched through the spawn plan's existing resume path (`spawn/mod.rs:429-443`, the
   `orca terminal create --command` route), plus a **non-fork** resume variant next to P4's fork.
4. **The wake prompt.** It is short and tailored to the dwarf's kind. Every version says:
   > Stronghold: Karl's computer restarted at {time} ({cause}) and your terminal was lost. This
   > is your same session, resumed in {worktree}. Background processes, dev servers, Monitors,
   > crons and Slack subscriptions you started are gone. Re-check git status and whatever you
   > were waiting on, re-raise any question you had for Karl, then carry on.

   Then, by kind:
   - **A coordinator** is also told to rebind with `orca orchestration run-use --id <run>`, then
     call `fallen_dwarves` to find its raised workers, and put each back on the bus with
     `spawn_session` mode `worker`, `terminal: <new handle>`.
   - **A worker** is told that its dispatch ended with the restart. It commits its WIP, sends
     nothing on the bus, and waits for its coordinator to re-dispatch it to this terminal.
   - **A parked dwarf** isn't raised by "Raise all". It stays on the list until Karl raises it,
     and is then parked again after launch.

   A dwarf that was idle at death, and not waiting on Karl, is resumed **without** a prompt.
   That costs no tokens until someone speaks to it. A resumed session's first turn re-reads its
   whole context uncached, so prompt only the dwarves that were working, stalled or waiting on
   input.
5. **The raise.** A real run takes the dry run's `plan_digest` and refuses a changed plan, like
   summon.
   - It launches **workers first, then coordinators, then the rest**, at most two at a time, each
     waiting for its prompt.
   - It restores the label, records `raised_as` (the new handle) on the fallen row, and adds a
     `Raised` history event.
   - A failed raise is never retried automatically.
   - A per-dwarf lock (shared with summon's lock helper, `store::first_free`) prevents two raises
     of the same dwarf.
6. **The graveyard.**
   - While a dwarf is on the fallen list, P2's reconciler holds its `vanished` burial.
   - When Karl dismisses it, or it is still unraised after 7 days, it is buried with a new death
     cause, **`restart`**.
   - A raised dwarf is never buried for that restart.
7. **Tools.**
   - `fallen_dwarves`: the list, with the plan per dwarf.
   - `raise_fallen {ids | all, dry_run, plan_digest}`.
   - `dismiss_fallen {ids}`.
   - The control API methods to match.
   - The King's and the playbook's restart instructions change from "respawn fresh" to "raise
     the fallen".
8. **The UI** (P9).
   - After detection, a banner in the hold: "19 dwarves fell in the restart at 12:04".
     - **Raise…** opens a dialog with one row per dwarf: label, repo/worktree, agent, last status
       and the plan's step. Rows that can be raised are checked, except parked ones.
     - Its Confirm raises the checked rows with the plan's digest.
     - **Dismiss** buries all of them as `restart`.
   - Raised dwarves walk back in through the hall door, without zombie looks.

## 5. Implementation phases (each one sized for a Codex worker; epic `myr-yukl`)

| Phase | Scope | Depends on |
|---|---|---|
| **P1: `graveyard` module** (`myr-yukl.1`) | Manifest and index types, the store (locked append like `history.rs`), `capture(certificate)` (Claude via the session map and `SessionLocator`, Codex via `RolloutLocator` plus lineage), gzip and sha256 checks, the deterministic epitaph, retention and pruning, and the cloud-sync guard. Unit tests in temp dirs. A `stronghold graveyard bury --worktree <path>` CLI. | – |
| **P2: capture hooks** (`myr-yukl.2`) | Death certificates on close, finish and worktree removal. The persisted embalming queue and its thread. The reconciler (vanished, aging, parked snapshots). Exclusions. | P1 |
| **P3: read tools** (`myr-yukl.3`) | `graveyard`, `get_ghost` and `consult_ghost`, with the control methods and playbook lines | P1 |
| **P4: summon** (`myr-yukl.4`) | `summon_ghost`: the restore plan, worktree rebuild (branch, remote, bundle), fork arguments in `launch_command` (Claude `--resume … --fork-session`, Codex `fork`), Codex cwd answer, verify handling for resumed TUIs and the trust dialog, the wake-prompt template, relabelling, the `risen.json` overlay, the `Summoned` history event, and the séance mode. | P1, P3 |
| **P5: graveyard on the surface** (`myr-yukl.5`) | The fenced plot on the surface strip with gravestones (seeded shapes, +N, fresh mound, quill while writing, hover card), the Graveyard modal (list of the dead plus their eulogies and buttons), the ghost-floats-up death animation, the sidebar link and the cleanup dialog note | P3, P7 (and P4 for the Resurrect button) |
| **P7: eulogies** (`myr-yukl.7`) | `eulogy.md` written after embalming: condensed transcript input, the sandboxed one-shot Haiku call (`chat::config::haiku_oneshot`, shared with status summaries) with a eulogy prompt, the scrubber, retry on the reconciler tick, rewrite on reburial (old ones kept), and a `stronghold graveyard eulogy <ghost_id> [--dry-run]` CLI | P1, P2 |
| **P8: restart recovery** (`myr-yukl.9`) | [Section 4.8](#48-restart-recovery-raising-the-fallen), items 1–7: the roster, fallen detection, the raise plan and digest, the non-fork resume launch, wake prompts, the graveyard hold and the `restart` cause, the `fallen_dwarves`/`raise_fallen`/`dismiss_fallen` tools, and the King's and playbook's restart lines | P2, P4 |
| **P9: the Fallen banner** (`myr-yukl.10`) | Section 4.8, item 8: the banner and the Raise dialog | P8 |
| **P10: worktree selector** (`myr-yukl.11`) | `spawn_session`'s `<repo>/<name>` and bare-name selectors match the folder first, then the branch, the branch without its `owner/` prefix, and the display name, with ambiguity and near-match errors. Found in the same reboot: every labelled spawn renames the display name, so `<repo>/<folder>` failed for 44 of 80 worktrees. | – |
| **P6: zombie dwarves** (`myr-yukl.6`) | `Look::risen()` (original-seed face, undead tint, `Extras.stitches`, torn hem, eye glow), the shamble pose, the rot particles (flies, stink lines, footfall dust, grave smoke, the burst of earth on rising), the risen glyph in the sidebar and hover card, and a check that it reads in small pixel palettes. This is UI only and can be built against a hand-written `risen.json`. | P4 for real use |

P2 and P3 can run in parallel once P1 lands. P7 follows P2. P6 can start at any time, and so can
P5's surface drawing, against a hand-written `index.jsonl`. There is no backfill: Karl declined
it.

## 6. Remaining choices

Karl answered the main questions on 2026-11-13 (see [Decisions](#decisions-2026-11-13)). The
three below run on the recommended default until he says otherwise:

1. **Scope:** bury every dwarf at every close, rather than only the ones Karl marks.
2. **The Envoy, Inspector and Lorekeeper:** left out. They can be snapshotted on demand with
   `bury`.
3. **Encryption at rest:** FileVault only, with no extra key in the Keychain.

## Appendix: evidence

- Retention: transcript dates under `~/.claude/projects`: 2 from 2026-08-25 (desktop app), then
  nothing until 2026-10-14. `~/.claude/settings.json` has no `cleanupPeriodDays`. The setting's
  text was read from the binary at `~/.local/share/claude/versions/2.1.323`.
- Orphans: for each `-Users-gylleus-orca-workspaces-*` project dir, the `cwd` of its first
  transcript was checked for existence: 64 exist, 222 are gone, 9 unknown.
- Codex: `ls ~/.codex/sessions/2026` lists 07–11, 908 rollouts. `threads.history_mode`:
  755 `paginated` and 38 `legacy`.
- Experiment scripts and logs: `/private/tmp/gk-exp` (`cx.sh`, `cxi.sh`, `tty.exp`, `*.json*`).
  Throwaway Claude project dirs were deleted afterwards. The two throwaway Codex `exec` rollouts
  (`01a1d4c9-…`, `01a1d4ca-…`) and their thread rows were left in place, because deleting the rows
  would mean writing to Codex's live database.
- Session-map: 2,000 lines, oldest 2026-10-20. Sources: 1,129 `clear`, 665 `startup`,
  154 `compact`, 52 `resume`.
