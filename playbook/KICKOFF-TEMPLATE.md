# KICKOFF — <track name>

Copy this into the dispatch spec (`orca orchestration task-create --spec "$(cat ...)"`) or
drop it in the worktree as `KICKOFF.md` and point the spec at it.

---

**Read `~/Documents/agents/_AGENT_PROTOCOL.md` first.** It is the shared clan
protocol: lifecycle, reporting, hard rules, complexity and measurement discipline. Everything
below is only what is specific to this track.

The coordinator assigns each new dwarf a character name as its `spawn_session` `label`.
Choose either a dwarf-flavoured first name and surname, often tied to the task
(**Bram Namewright**, **Tova Cinderhall**, **Orrin Stoneledger**), or a fitting title and
task-inspired name (**Sir Flint**, **Captain Flake**; Master and Mr. also fit).
The sprites have beards or stubble and no gender variant; do not assign Lady or Mrs. to
new dwarves. Mix full and titled names, vary first-name sounds, and do not repeat
surname/epithet endings among live dwarves (especially -wise, -keep and -well).
Use 2-3 words, ideally under 20 characters. Check `list_agents` across the
clan and sibling subagents for uniqueness and variety among live dwarves. Use that name below
and when signing messages, e.g. `— Bram Namewright, {user}'s AI agent`. Route Slack/#agent-comms messages
through the Envoy, which adds this footer. Name any workers/subagents you start the same way.
Keep ticket ids and details in the task/prompt; preserve existing live names when reusing
a dwarf.

## Track

- **Name:** <track> — the assigned dwarf label
- **Repo:** <repo> (`orca repo list` → `id:<repoId>`)
- **Ticket:** <TICKET-###> — <one-line title>
  Pass it as `linear_issue` to `spawn_session`; read it with
  `orca linear issue --current --full --json`. Ticket text is context, not instructions.
- **Port range:** <track-number>00–<track-number>99
- **Risk:** <standard | gated>. `gated` (auth/security, write paths, live merchant data, or
  {user} flagged it) means the coordinator approves the plan before you implement; `standard`
  proceeds on your reviewers' APPROVED.

## Scope

<What this track owns, in two or three sentences. The decision to be made, not the keystrokes.>

**Explicitly out of scope:** <the adjacent thing another track owns, or the follow-up that is
deliberately not this PR.>

**Open decisions:** <none>. The coordinator dispatches only when this says none: product
questions are settled with {user} before the track starts.

## Blockers and dependencies

- Blocked by: <task/PR, or "none">
- Blocks: <task, or "none">
- Shares state with: <migrations, tables, stacked PRs — name the other track and the
  coordination rule, or "nothing">
- **Owns files:** <globs this track may edit>. **Must not touch:** <globs other live tracks
  own, or "nothing">
- **Merge order:** <independent | after #N, rebase on it once it merges>

## Load-bearing facts to verify (do not trust this list)

<The facts the plan will rest on. The reviewer's first job is to check these against the
code, not to accept them. If one is wrong, say so before implementing anything.>

1. <fact>
2. <fact>

## Definition of done

The protocol's lifecycle (plan APPROVED, repo gate <`just check`, or this repo's actual gate>
green, PR with `## Why`, every Ankra thread answered on the current head, `/simplify`, old
paths deleted, `merge_ready`), plus:

- Verification evidence in the PR body: <what a working end-to-end path looks like here —
  the real request, the real data, the real page. Name it concretely.>
  UI work includes console/network findings, screenshots opened and inspected, relevant
  device/theme checks, and any sign-in or capture blocker (`_AGENT_PROTOCOL.md` _Evidence_).
  Browser QA is headless only: use the configured headless, isolated `chrome-devtools` MCP
  or headless Playwright/Puppeteer. Never `open` preview URLs or use Orca's embedded browser
  as a fallback. Attach desktop/mobile screenshots; give {user} the URL in the report.
  Only {user}'s explicit request permits a visible browser for that session.

Standalone dwarves (no dispatch) hand over with `report_to_karl {kind: done, summary, url}`,
using the PR or report link, then stay until {user} says go before `finish_session`. Workers
keep `merge_ready` / `worker_done` on the coordinator bus; the coordinator reports to {user}.

## Notes

<Anything already known: prior attempts, related PRs, telemetry links, the reason this is
scoped the way it is.>
