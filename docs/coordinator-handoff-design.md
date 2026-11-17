# Coordinator handoff: investigators hand off, coordinators are born

Design by Sir Handoff, Karl's AI agent, 2026-11-16. Bead `myr-w3h7`. Investigation and design
only: nothing here changes behaviour yet. Code references are to local `main` at `7a9fff5`.

## Verdict

Today a coordinator is whatever terminal happens to run `orca orchestration run-create`. Nothing
in Stronghold records that a session was *meant* to coordinate. So an investigation dwarf that
loads the coordinator playbook mid-session becomes one, on the model and in the worktree it
started with. Its name gives way to the Run objective, and every later wake replays its whole
investigation.

**Recommended workflow:**

1. Start investigators as ordinary dwarves (Opus). They never create Runs.
2. When the work needs a Run, the investigator ends with a done report that recommends a
   handoff. Karl says "hand off".
3. The investigator calls **`handoff_to_coordinator`**. Stronghold starts a fresh coordinator
   (Fable by default, from a new *Coordinators* setting) in its own worktree, creates the Run
   bound to it, and seeds it with a handoff brief in `~/Documents/agents/handoffs/`. In the
   hold it is a coordinator from birth, with a handoff edge from the investigator.
4. The investigator idles as an advisor the coordinator can consult read-only. Karl lets it go
   whenever he likes; after that its ghost stays consultable.

The primitive also gives plain `spawn_session {coordinator: true}` the same "coordinator from
birth" treatment. That flag is currently dropped after it picks the model.

Part of this works today with no code: phase P0 below is a playbook-only manual handoff.

## 1. How coordinators exist today

### 1.1 There is no coordinator until a Run names one

- Orca records the terminal that ran `run-create` as the Run's `coordinator_handle`. Stronghold
  never creates or rebinds Runs itself. The only `run-create`/`run-use` strings in `src/` are
  in prompts and comments (`src/playbook/fill.rs:403`, `src/recovery/plan.rs:101`).
- `ClanData::run_roles` (`src/clan/roles.rs:90-115`) decides who coordinates a Run from
  behaviour. It looks at the declared handle, its forwards, the task creators and the bus senders,
  and splits out an *attendant* when the declared terminal only forwards (`roles.rs:246-271`).
  When the declared terminal is gone, `declared_or_rebound_coordinator` (`src/clan.rs:204-245`)
  falls back to the latest live task creator or bus sender.
- `ClanSnapshot::build` makes a terminal a `NodeKind::Coordinator` only when some Run resolves
  to it (`src/model/mod.rs:313-321`). Otherwise it is a `Worker` or a loose `Terminal`. A
  terminal that coordinates several Runs is shown under one: the active, most recently updated
  one (`pick_run_per_coordinator`, `model/mod.rs:814-840`).
- Edges exist only from a coordinator to its attendant and workers (`model/mod.rs:421-440`).
  There is no lineage between loose dwarves.

### 1.2 `spawn_session {coordinator: true}` only picks defaults

- The flag is parsed (`src/spawn/resolve.rs:74-75`, `:120`) and refused with worker mode
  (`:166-169`).
- Its only effect is in `SpawnSettings::defaults` (`src/spawn/settings.rs:53-98`), called from
  `submit_spawn` (`src/app/spawn.rs:224-252`). That function picks the agent, model and effort.
- `SpawnArgs::resolve` builds the `SpawnRequest` without it (`resolve.rs:277-286`). Nothing
  downstream knows the session was meant to coordinate. A born coordinator is a loose
  `Terminal` until it runs `run-create`.
- The "New dwarf…" dialog has the same checkbox, "Coordinator (plans and delegates work)"
  (`src/ui/spawn.rs:690-695`), with the same effect.
- The MCP tool is defined at `src/mcp/tools.rs:408` (the `coordinator` param at `:465`), and
  its handler at `:1839-1843` just forwards to the control API.

### 1.3 The coordinator role is a prompt you load

`get_playbook {role: coordinator}` serves `AGENT-FLEET-PLAYBOOK.md` plus `_AGENT_PROTOCOL.md`
(`list_playbook`). The same text is the `/mcp__stronghold__coordinator` prompt. Any session can
load it at any time. The playbook's setup section starts with `run-create … # from the
coordinator` (`playbook/AGENT-FLEET-PLAYBOOK.md:100-105`), so loading the role is the moment an
investigator becomes a coordinator. Other role facts that matter here:

- Topology still says the coordinator is `claude --model claude-opus-5-5`
  (`AGENT-FLEET-PLAYBOOK.md:26`).
- "Fable (`claude-fable-5-1`) is never a default. Use it only when Karl explicitly asks"
  (`:168`). The id is stale (section 2).
- Succession already exists as one sentence: before `/exit` with a live Run, "hand it to a
  successor (`run-use --run <id>` from the new session)" (`:247-248`).
- Coordinators "never watch", keep context small, and push transcripts through ≤10-line
  subagent summaries (`:219-233`). That is the token-economy case for a fresh coordinator.

### 1.4 Model selection and the quota rule

- `SpawnSettings` holds `default_agent` and `claude_weekly_threshold: Some(80)`
  (`settings.rs:14-33`). `DwarfSettings` holds the Claude model and effort, plus Codex's own
  (`settings.rs:130-191`). Karl edits both in Settings → King → Dwarves.
- `defaults()` (`settings.rs:53-98`): an explicit agent, model or effort wins. When the rule is
  active (Claude weekly ≥ threshold), it does two things:
  - It moves non-explicit workers to Codex.
  - It gives Claude coordinators with no model `sonnet` at `medium` (`:72-80`).
  Otherwise the Dwarves default fills in. There is no separate coordinator default.
- `quota_active` reads only `Quotas::claude_weekly()`, the `weekly` window (`src/quota.rs:137-146`).
  The quota feed already carries a separate **`fableWeekly`** window, labelled "Fable wk"
  (`quota.rs:234-241`). Nothing in the spawn path reads it.
- Live at 2026-11-16 ~18:30: Claude wk 53%, **Fable wk 0%**, Codex wk 98% (critical). The rule
  also never reads Codex's own window before moving workers to Codex. That is outside this
  design, but the same fix covers it (section 3.9).

### 1.5 kickoff and attendant_brief

- `kickoff {task_id}` fills `KICKOFF-TEMPLATE.md` for a **worker track** in an active Run. It is
  the wrong shape for a coordinator: one track, files owned, port range.
- `attendant_brief {run_id}` fills `ATTENDANT-BRIEF-TEMPLATE.md`. That template is a fallback
  watcher for when Stronghold is down (`AGENT-FLEET-PLAYBOOK.md:482-489`). It is not a
  coordinator brief.
- The nearest existing thing to a handoff is UI-only. `Kickoff::report` (`src/spawn/kickoff.rs:47-78`)
  opens the New dwarf dialog prefilled from a report: "Follow up: <label>", the report summary
  as context, and the ticket. It carries no lineage, no Run and no coordinator role.
- `WAKE-TEMPLATE.md` and `RESTART-WAKE-TEMPLATE.md` (graveyard and recovery) are first prompts
  that Stronghold fills. The handoff brief should be a sibling of these.

### 1.6 What breaks when an investigator becomes a coordinator

Two live examples on 2026-11-16. Both branches are named as investigations.

| Node | Branch / worktree | Label shown | Tokens |
|---|---|---|---|
| `term_a5053505…` (Mr. Gravekeeper) | `myrstack/dwarf-graveyard-research` | "Graveyard (epic myr-yukl): bury closed…" | 81.5M, 98% cache reads |
| `term_e3174d35…` (VROOM-3831 coordinator) | `recommendations/recs-ab-test-investigation`, coordinating **depict** PRs | "VROOM-3831: recommendations A/B testing…" | 28.7M |

| Aspect | Today | What's wrong |
|---|---|---|
| Run owner | The terminal that ran `run-create`. Orca types a nudge into it for every bus message, heartbeats included (Ledger: "Orca nudges a bound coordinator terminal for every bus message"). | The owner carries the whole investigation, and every wake replays it: context × wakes. |
| Node kind | `Terminal` until `run-create`, then `Coordinator` (`model/mod.rs:313-321`). | The kind flips mid-life. Even a born coordinator is a `Terminal` until its first `run-create` (1.2). |
| Label | A coordinator's label is replaced by the Run objective (`model/mod.rs:316-321`). A terminal's label is its worktree's Orca name (`model/mod.rs:917-923`, `src/model/label.rs:28-35`). | The dwarf's name disappears: Mr. Gravekeeper shows as its objective. |
| Model | Whatever the investigation was started on. | The only way to put a Run on Fable is a new session, and there is no primitive for that. |
| Worktree | The investigation's worktree, branch and repo become the coordinator's home. | VROOM-3831 lives in `recommendations` while it coordinates `depict`. Finish guards check that worktree's git state (`src/finish.rs:380`). |
| Whip | Loose terminals get no automatic stall rules; the rules run per Run (`src/whip/rules.rs:162-177`). After `run-create`, a Run with no tasks is nudged once its coordinator is quiet past the threshold (`rules.rs:428-464`). A terminal that creates a second Run makes the first one "superseded", and the whip stops watching it (`rules.rs:190-205`). | An investigator that creates its Run early and keeps researching gets nudged. One that starts a second campaign silently drops the first. |
| Restart recovery | The roster records the kind and model per dwarf (`src/recovery/mod.rs:35-53`). Coordinators get the `run-use` wake (`recovery/plan.rs:101`). | A dwarf meant to coordinate but not yet bound is raised as a plain terminal. |
| Shared worktree | Two dwarves in one worktree share its Orca name, which is their label. A restart raise refuses a worktree another live dwarf works in (`recovery/plan.rs:287-297`, `Step::Busy`). | This is why the coordinator must not simply open a second terminal in the investigator's worktree. |

## 2. Fable specifics (verified 2026-11-16)

- **The alias works.** On Claude Code 2.1.325, `claude -p --model fable --effort low` and
  `--effort max` both ran. `modelUsage` named **`claude-fable-5-2`** each time. Command:
  `claude -p --model fable --effort <e> --tools '' --no-session-persistence --setting-sources ""
  --output-format json "Reply with the single word ok."` in a scratch dir.
- **spawn_session passes it straight through.** `valid_model` accepts `fable`. `launch_command`
  builds `claude --model fable --effort high '<prompt>'` (`src/spawn/mod.rs:698`). Existing
  tests cover `model: fable, effort: high` (`src/mcp/tests.rs:1905-1917`).
- **Effort levels:** `low, medium, high, xhigh, max`. These match both Stronghold's
  `EFFORT_LEVELS` (`src/chat/settings.rs:21`) and the CLI help.
- **Fable has its own weekly window**, `fableWeekly` ("Fable wk"). Not verified: whether Fable
  usage *also* counts toward the Claude `weekly` window. Watch both windows during the first
  Fable coordinator run.
- **Stale ids in four places:**
  - `MODEL_IDS` lists `claude-fable-5-1` and `claude-fable-5` but not `5-2`
    (`src/chat/settings.rs:12-18`).
  - A doc comment in `src/spawn/settings.rs:135`.
  - The playbook (`AGENT-FLEET-PLAYBOOK.md:168`).
  - Karl's `~/.claude/settings.json`, whose `modelSettings` sets `effortLevel: high` for
    `"claude-fable-5-1"`. The alias now resolves to `5-2`, so that per-model effort probably no
    longer applies, and Fable sessions with no `--effort` would get the global `xhigh`. (Not
    verified: whether `modelSettings` matches ids exactly.)

  Use the alias `fable` and always pass the effort explicitly.
- **The model is invisible on nodes.** `get_agent` shows `agent: claude` but not the model. The
  recovery roster does track it (`recovery/mod.rs:45-46`).

## 3. Design

### 3.1 Roles

**Investigator.** Any standalone dwarf: a loose terminal, not dispatched, not a coordinator.

- It investigates, designs and prototypes. When that is its task, it ships a single-track change
  in its own worktree. It may use subagents.
- It never runs `run-create`, `run-use`, `task-create` or `worker-start`. It never starts
  sessions to run work in parallel.
- When the work needs a Run, it says so in its done report and recommends a handoff. That
  means two or more tracks, or a track that should go to a Codex worker behind a gate. On
  Karl's go it calls `handoff_to_coordinator`.
- After the handoff it answers only Karl. It never messages the coordinator or its workers.

**Coordinator.** Born as one: by `handoff_to_coordinator`, by `spawn_session {coordinator:
true}`, or from the dialog with Coordinator ticked.

- It owns exactly one Run from its first minute.
- **It writes no product code.** It may edit:
  - process and track docs (kickoff specs, `REWORK-n.md`, the Run's contract);
  - PR descriptions (the ready marker);
  - beads and tickets;
  - merge-conflict resolution while merging an already-gated track, where the repo has the
    coordinator merge (myrstack's local `main`).

  Everything else is a worker task, "small" fixes included. Why: a coordinator's context is
  replayed on every wake, and Fable tokens are the dearest. Section 1.6's coordinators run at
  28–81M tokens.
- It investigates only through subagents with short summaries, or through an investigation
  worker whose deliverable is a doc.
- A new objective means a new coordinator, not a second Run in the same terminal (the
  superseded-Run trap in 1.6).
- In-place promotion ("you coordinate it yourself") is **not** offered. If Karl wants the
  investigator's own context, the tool's brief can point at it, and `consult_dwarf` (3.7)
  reaches it.

### 3.2 The tool

```jsonc
handoff_to_coordinator {
  "objective":    "VROOM-3831: recs A/B testing V1, internal and flagged",  // required; becomes the Run objective (≤ 300 chars)
  "label":        "Lady Splitwell",       // required; the coordinator's dwarf name, unique among live dwarves
  "brief":        "<markdown>",           // required; the handoff template's body sections (3.6)
  "approval":     "user",                 // required; Karl said hand off (like finish_session)
  "repo":         "recommendations",      // default: the caller's repo
  "worktree":     "new",                  // default "new"; an existing worktree only if no live dwarf works there
  "name":         "recs-ab-coordinator",  // new worktree name; default from the label
  "base_branch":  "main",                 // default: the repo's base ref, as for any new worktree
  "agent": "claude", "model": "fable", "effort": "high",  // default: Settings → Coordinators, quota-aware (3.9)
  "linear_issue": "VROOM-3831",           // default: the caller's worktree ticket
  "dry_run":      false                   // true: the plan, the filled brief and the resolved model, no launch
}
→ {
  "run_id": "run_…", "brief_path": "~/Documents/agents/handoffs/2026-11-16-lady-splitwell.md",
  "coordinator": {"node": "term:…", "handle": "…", "label": "Lady Splitwell",
                  "model": "fable", "effort": "high", "quota_rule": null},
  "worktree": "~/orca/workspaces/recommendations/recs-ab-coordinator",
  "parent": "term:…", "verified": true
}
```

The caller is identified the way `finish_session` and `report_to_karl` identify theirs. The tool
refuses in these cases:

- **A worker:** its coordinator decides.
- **A coordinator:** for now. That is succession (3.11).
- **No `approval: "user"`.**
- **An existing worktree where a live dwarf works:** shared labels, and a blocked restart raise.

### 3.3 What it does, in order

All of this goes through the existing spawn plan and executor (`src/spawn/mod.rs:409`,
`src/spawn/exec.rs`). There are two new steps.

1. **Resolve** agent, model and effort from the Coordinators setting and the quota rule (3.9).
2. **Write the brief.** Fill `HANDOFF-TEMPLATE.md` (section 4.2) with:
   - the parent's name, node id, terminal handle, session id, worktree, branch and HEAD;
   - the objective, the label, the model and effort;
   - the caller's `brief` as the body.

   Save it to `<agents dir>/handoffs/<date>-<label-slug>.md`. That is outside every worktree,
   so it survives worktree cleanup and is the report link. `<agents dir>` is
   `~/Documents/agents` or `STRONGHOLD_AGENTS_DIR`, as `clean_worktrees` uses it.
3. **Spawn.** `CreateWorktree` → `NameWorktree(label)` → `DirenvAllow` → `CreateTerminal`
   (`claude --model fable --effort high '<short kickoff>'`). The short kickoff says: you are
   <label>, a coordinator; read <brief path> first.
4. **New `Step::CreateRun`**, as soon as `CreateTerminal` returned the handle:
   `orca orchestration run-create --objective <objective> --from <new handle> --json`.
   - Write the Run id into the brief before the agent reads it. Claude takes seconds to boot.
   - The brief also tells the coordinator to confirm with `orca orchestration run-current
     --json`. If that shows none (the step failed), it creates the Run itself.
5. `WaitIdle` → `Verify` → `CloseStartupShell`, as today.
6. **Record the handoff** in a new Stronghold store, `handoffs.json`: parent node and session,
   child handle, Run, objective, model, effort, brief path, time. Also record the child's **role
   intent** (`coordinator`). See 3.8.
7. **Report on the parent.** Record `done` on the parent: "Handed off to Lady Splitwell (fable,
   high), run_…", with the url set to the brief. That is one notification for the event.

### 3.4 Run creation: Stronghold creates it up front

Up front, because:

- the objective is exactly what was approved;
- gates, whip rules, the forwarder and the recovery roster see a Run from the first minute;
- the brief can name the Run.

**The load-bearing fact to verify first (P3):** that `run-create --from <handle>`, run by
Stronghold rather than inside that terminal, binds that handle as `coordinator_handle`. That
includes Orca's mailbox nudge. `orca orchestration run-create --help` documents `--from
<handle>`. Stronghold already acts `--from` the coordinator for `task-create`
(`src/orca/spawn.rs:401-419`) and `gate-resolve` (Ledger: "Orca gate-resolve accepts only the
Run's current coordinator identity").

If Orca refuses, step 4 drops out and the coordinator runs `run-create` as its first action. The
role intent (3.8) still makes it a coordinator from birth, so Karl sees no difference.

### 3.5 Worktree: a new one by default

- Two dwarves in one worktree share a label, since the worktree's Orca name is the label
  (`model/mod.rs:917-923`). A restart raise also refuses a worktree another live dwarf works
  in (`recovery/plan.rs:287-297`). So the coordinator does **not** open a terminal in the
  investigator's worktree while the investigator lives.
- The coordinator reads the investigator's files by absolute path. The playbook already allows
  that ("a second reader is fine", core principle 2). It needs no branch of its own work, so
  the default base is the repo's usual one.
- `worktree: <existing>` is for an idle worktree, e.g. after the investigator has finished.

### 3.6 The handoff brief

It is a new template, `HANDOFF-TEMPLATE.md`, not the kickoff template. A kickoff specifies one
track for a worker; a handoff seeds a campaign for a coordinator. Stronghold fills the header
and the investigator writes the body. Every section is required, even when its answer is
"none":

1. **Header (Stronghold):** who you are (name, coordinator, model and effort), your Run, your
   worktree, and who handed off. The parent's name, node id, session id, worktree, branch and
   HEAD tell the coordinator where the evidence lives and what to consult.
2. **Objective and definition of done** for the Run.
3. **Findings:** a ≤15-line summary, then pointers. Pointers are the findings or design doc (an
   absolute path and the commit it is at), key `file:line` references, Ledger entries
   (titles/permalinks), tickets, beads and PRs.
4. **Decisions already made with Karl.** Quote each one with its date. Merge and authority
   limits go here verbatim, e.g. "Karl authorised merging the recommendations PR only".
5. **Open decisions.** List them, or write none. The coordinator settles them with `ask_user`
   before dispatching (playbook: dispatch only with `Open decisions: none`).
6. **Proposed tracks** (optional): the investigator's split, files each would own, and merge
   order. The coordinator owns the final plan.
7. **Load-bearing facts to verify** and **what not to redo**.
8. **Footer (template):** the coordinator role rules and first actions. Load role
   `coordinator`; confirm the Run; plan; dispatch through `spawn_session` mode `worker`. To ask
   the investigator, use `consult_dwarf`, never its terminal.

### 3.7 The investigator afterwards

- **It stays idle and reports done** (step 7 does this for it). It is an advisor on file, not
  a participant. Karl can still talk to it. An idle Claude session costs nothing until spoken
  to.
- **The coordinator consults it read-only** through a new `consult_dwarf {node, question,
  model?}`. This is the graveyard's `consult_ghost` mechanism pointed at a live or parked
  dwarf's session. It runs `claude -p --resume <copy> --fork-session --no-session-persistence`
  with no tools (`src/graveyard/consult.rs:1-3, 87, 176`). The Ledger records that this works
  for dead dwarves.
  - It never types into the investigator's terminal and leaves no transcript.
  - It costs a full uncached read of the investigator's context, so the brief says: brief
    first, consult only for what the brief doesn't answer.
- **Karl lets it go** with `finish_session {outcome: handed_over, approval: user}`. It is then
  buried like any dwarf, and `consult_ghost` keeps working. Its findings live in
  `~/Documents/agents/handoffs/` (and the Ledger or repo where they belong). That means a
  clean worktree, and the finish guards don't trip.

### 3.8 How it looks in Stronghold

- **A coordinator from birth.** The new role-intent store maps a terminal handle (and session
  id, for restarts) to `coordinator`, plus the Run when it is known.
  - `ClanSnapshot::build` makes such a terminal a `Coordinator`, even before Orca's binding is
    observed (state "starting" until its Run resolves).
  - `spawn_session {coordinator: true}` and the dialog checkbox record the same intent. Today's
    dropped flag (1.2) starts meaning something.
- **The label is the dwarf's name** for every coordinator. The Run objective moves to the
  subtitle, the tooltip and the run row. That changes `model/mod.rs:316-321`.
- **A handoff edge.** A new `EdgeKind::Handoff`, drawn from the parent to the coordinator while
  both live (dotted). The coordinator's tooltip and `get_agent` always show "handed off from
  Sir X" (with the ghost id once buried).
- **The model is shown** on coordinator nodes and in `get_agent` ("Fable · high"). It comes from
  the role intent, or the recovery roster's model.

### 3.9 The Coordinators setting and the quota rule

- **New setting:** Settings → King → Dwarves gets a second row, *Coordinators: agent, model,
  effort* (`dwarves.coordinator`). Karl would set fable / high. When empty, coordinators use
  today's Dwarves default.
- **The quota rule reads the window that bills the model.** A new
  `Quotas::window_for(agent, model)` returns `fableWeekly` for Fable, `weekly` for other Claude
  models, and Codex's `weekly` for Codex. Proposed coordinator resolution:

| Fable wk | Claude wk | Coordinator gets |
|---|---|---|
| < threshold | < threshold | fable / high (the setting) |
| < threshold | ≥ threshold | fable / high, **if** Fable doesn't also bill the Claude weekly window (verify, section 2); otherwise sonnet / medium |
| ≥ threshold | < threshold | the Dwarves default (e.g. opus) |
| ≥ threshold | ≥ threshold | sonnet / medium (today's rule) |

- An explicit model still wins. The result carries a quota note whenever the chosen model's
  window is at or above the threshold.
- The same `window_for` lets the worker rule check Codex's own window before moving workers to
  Codex. That is separate, but it is the same small function.

### 3.10 Restart recovery and the graveyard (Mr. Gravekeeper's run)

Points to coordinate with epic `myr-yukl`; none of them changes its design:

- **The roster's `kind` comes from the role intent**, so a coordinator born by handoff gets the
  coordinator wake (`run-use`) even before Orca binds it. Model and effort are already in the
  roster, so a raised Fable coordinator comes back on Fable. The Ledger records that a
  same-session resume keeps its model even without `--model`.
- **Lineage travels with the soul.** The death certificate and manifest gain
  `handoff: {parent, run, brief_path}`. A raised coordinator gets its edge back via
  `raised_as`, and its wake can name the brief.
- **Summoning a dead coordinator forks a second mind for a Run that may live on.** Its wake should
  say "your Run was <id>; don't `run-use` unless Karl makes you its coordinator again".
- **`consult_dwarf` shares `src/graveyard/consult.rs`.** Raise order (workers, coordinators,
  then the rest) needs no change: the parent investigator is "the rest".

### 3.11 Later: succession (coordinator to coordinator)

The same tool, called by a coordinator, moves its live Run to a fresh session on another model.
That is Karl's quickest path to Fable for Runs already going. Stronghold would run
`run-use --id <run> --from <new handle>` instead of `run-create`, and the old coordinator
becomes the advisor.

Verify first: `run-use --help` says `--takeover-legacy` must run inside the terminal it binds.
Whether plain `--from` works from outside is unknown. Workers keep their dispatches, since
`task-create` and `gate-resolve` follow the current coordinator handle.

### 3.12 Alternatives considered

- **The coordinator creates its own Run.** This needs no Orca dependency, but there is a window
  where it is a terminal, and the objective is whatever it types. It is kept as the fallback
  inside step 4.
- **Reuse the investigator's worktree.** Cheaper, but it gives a shared label and a blocked
  raise (3.5).
- **A report button only (no MCP tool).** Karl clicks "Start coordinator" on a done report and
  gets a prefilled dialog (`Kickoff::report`). That is good UI, and it is listed in P6. But the
  investigator writes the brief best, so the tool stays the primitive.

## 4. Playbook changes

### 4.1 `AGENT-FLEET-PLAYBOOK.md`

**Topology** (`:26`), replace the coordinator line with:

```
 ├─ Coordinator: born as one (handoff_to_coordinator, or spawn_session coordinator: true) on the
 │  Coordinators model in Settings → King → Dwarves. Owns one Run from its first minute.
 │  Dispatches tracks, relays decisions, runs the merge gate, owns every merge. Writes no
 │  product code. Does NOT watch the bus.
```

**New section after _Core principles_:**

```markdown
## Roles: investigators hand off, coordinators are born

- **Investigators** (any standalone dwarf) research, design and ship single-track changes. They
  never run `run-create`, `run-use`, `task-create` or `worker-start`, and never start sessions
  to work in parallel. When the work needs a Run, the done report recommends a handoff; on
  {user}'s go, call `handoff_to_coordinator` with the objective, a dwarf name and the brief
  (`HANDOFF-TEMPLATE.md` sections), then stay idle. Answer only {user}; never message the
  coordinator or its workers.
- **Coordinators** are born as one and own exactly one Run. They write no product code: only
  track and process docs, PR descriptions, beads/tickets, and conflict resolution while merging
  a gated track. Anything else is a worker task. Investigate through subagents or an
  investigation worker. A new objective gets a new coordinator, not a second Run.
- Never load the coordinator role in a session that wasn't born a coordinator. If {user} asks
  you to coordinate, hand off.
```

**Setup and dispatch** (`:102-105`), after the `run-create` line:

```markdown
A coordinator born by `handoff_to_coordinator` already has its Run: confirm it with
`orca orchestration run-current --json`, and create it only if that shows none.
```

**Model tiering** (`:160-169`), replace the coordinator and Fable bullets with:

```markdown
  - **Coordinators: the Coordinators default** in Settings → King → Dwarves (for example Fable,
    effort high); `handoff_to_coordinator` and `spawn_session {coordinator: true}` apply it.
    The quota rule reads the window that bills the model (Fable wk for Fable) and falls back
    to the Dwarves default, then Sonnet at medium effort. Explicit choices win.
  - **Planners, initial drafters and reviewers: the Dwarves default.** Claude reviewer
    subagents use Opus (Agent tool `model: "opus"`), never Fable.
  - Name Fable by its alias `fable` (it resolves to the current Fable); pass an effort with it.
```

**Coordinator duties** (`:247-248`), replace "hand it to a successor (`run-use --run <id>`
from the new session) or tell {user}" with "tell {user}; once succession ships, hand the Run off
with `handoff_to_coordinator`".

**Failure modes**, add:

```markdown
| Investigation dwarf became a coordinator mid-session (wrong model, objective as its name) | Investigators never `run-create`; hand off with `handoff_to_coordinator` |
```

### 4.2 New `HANDOFF-TEMPLATE.md`

```markdown
# HANDOFF: <coordinator name> takes over from <investigator name>

Stronghold fills the header when `handoff_to_coordinator` runs and saves the brief under
`~/Documents/agents/handoffs/`. The investigator writes sections 1–6.

---

You are **<coordinator name>**, a coordinator in {user}'s clan, on <model> (effort <effort>).
Sign as `— <coordinator name>, {user}'s AI agent`.

- **Your Run:** <run_id> (objective: "<objective>"). Confirm with
  `orca orchestration run-current --json`; if it shows none, run
  `orca orchestration run-create --objective "<objective>" --json` yourself.
- **Your worktree:** <path> (branch <branch>). You write no product code there.
- **Handed off by:** <investigator name> (`<node id>`, session `<session id>`), worktree
  <path>, branch <branch> at <sha>. Read its files by absolute path. Ask it questions only
  with `consult_dwarf {node: "<node id>", question}`, and only for what this brief doesn't
  answer. Never type into its terminal.

First: load your rules with `get_playbook {role: coordinator}`, read this brief and every
document in Findings, search the Ledger, then plan. Settle every open decision with `ask_user`
before you dispatch.

## 1. Objective and definition of done
## 2. Findings (≤ 15 lines, then pointers: docs at commit, file:line, Ledger, tickets, beads, PRs)
## 3. Decisions already made with {user} (quoted, dated; authority and merge limits verbatim)
## 4. Open decisions (or "none")
## 5. Proposed tracks (optional: scope, files owned, merge order)
## 6. Load-bearing facts to verify, and what not to redo
```

### 4.3 `_AGENT_PROTOCOL.md`

No change. Line 39 already keeps reviewer subagents off Fable.

## 5. Implementation phases (each sized for one Codex worker)

| Phase | What | Depends on |
|---|---|---|
| **P0: playbook only** (usable today) | Add the 4.1 text and `HANDOFF-TEMPLATE.md`, and fix the Fable ids (playbook `:168`, `src/chat/settings.rs:12-18` adds `claude-fable-5-2`, the comment at `src/spawn/settings.rs:135`). Until P3, a handoff is done by hand in three steps. (1) The investigator writes the brief to `~/Documents/agents/handoffs/`. (2) On Karl's go it calls `spawn_session {mode: new_worktree, coordinator: true, model: "fable", effort: "high", label, prompt: "You are <label>, a coordinator. Read <brief path> first."}`, and the coordinator runs `run-create` itself. (3) It reports done and idles. | – |
| **P1: Coordinators setting and model-aware quota** | `dwarves.coordinator` (`src/spawn/settings.rs`), a Settings row (`src/ui/settings/king.rs`), `Quotas::window_for` (`src/quota.rs`), and the 3.9 resolution table in `SpawnSettings::defaults`. Update the `quota_guidance` text and the `spawn_session` description. Table-driven tests in `settings.rs`, as the existing `quota_defaults_for_workers_and_coordinators` test does. | – |
| **P2: coordinator from birth** | Role-intent store (new `src/handoff/store.rs`, an atomically written JSON file like `parked.json` in `src/park.rs`). Spawn records the intent for `coordinator: true`. `ClanSnapshot::build` uses it for kind, the "starting" state and label = dwarf name. `EdgeKind::Handoff`, plus farm layout and tooltip. Control-view fields `born_as`, `parent`, `model`, and `get_agent` shows them. Snapshot tests. | – |
| **P3: `handoff_to_coordinator`** | First verify `run-create --from` against a scratch Run, and record the result in the Ledger. Then: `Step::CreateRun` in the plan; the `handoff` control method and the MCP tool (refusals and dry run as in 3.2); brief filling in `src/playbook/fill.rs`; the brief file under the agents dir; the parent's done report; `handoffs.json`. Tests for plan building, refusals and the fill. | P1, P2 |
| **P4: `consult_dwarf`** | A read-only consult of a live or parked dwarf's session through `src/graveyard/consult.rs` (a temp copy of the live transcript). The MCP tool, and its line in the template footer. | – |
| **P5: recovery and graveyard** | Roster kind from the role intent; `handoff` in the death certificate and manifest; the raise wake names the brief; the summon wake warns about a living Run (3.10). Coordinate with the myr-yukl run; land after it. | P2, P3, myr-yukl |
| **P6: succession and UI** | Coordinator-to-coordinator via `run-use --from` (verify first, 3.11). A "Hand off…" action on a dwarf or done report, opening the New dwarf dialog prefilled as a coordinator (`Kickoff::handoff`). | P3 |

P0 can ship at once. P1, P2 and P4 can run in parallel; P3 joins them.

## 6. Open questions for Karl

1. **The Coordinators default.** Fable at effort `high`? That is what `~/.claude/settings.json`
   meant for Fable; the global effort is `xhigh`.
2. **The quota fallback.** When Fable wk reaches the threshold, should coordinators fall back
   to the Dwarves default (Opus) or straight to Sonnet at medium? And should Claude wk at the
   threshold still move a Fable coordinator to Sonnet? That second one only matters if Fable
   also bills the Claude window.
3. **Labels.** Should every coordinator show its dwarf name, with the Run objective as the
   subtitle?
4. **Coding.** Coordinators write no product code, with the exceptions in 3.1. Agreed?
5. **Approval.** The investigator calls the tool only after Karl says "hand off" (`approval:
   user`), like `finish_session`. Or should Stronghold also offer a one-click "Start
   coordinator" on its done report (P6)?

## Appendix: evidence

- Worktree base: this worktree was created on `origin/main` (`f5d8593`), 593 commits behind local
  `main`, and fast-forwarded to `7a9fff5` before any reading. This is the stale-base issue in the
  Ledger ("spawn_session can create worker worktrees on stale origin/main").
- `mcp__stronghold__quotas` at 2026-11-16 ~18:30: Claude `weekly` 53%, `fableWeekly` 0%, Codex
  `weekly` 98%.
- `mcp__stronghold__list_agents` / `get_agent` for `term_a5053505…` and `term_e3174d35…`: kind
  `coordinator`, the label is the objective, and the token totals are as in 1.6.
- `orca orchestration run-create --help`: `--objective <text> [--from <handle>]`.
  `run-use --help`: `--id <run_id> [--from <handle>] [--takeover-legacy]`;
  `--takeover-legacy` must run in the terminal it binds.
- Fable probe: section 2.
