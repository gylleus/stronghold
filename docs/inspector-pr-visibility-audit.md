# Inspector PR visibility audit — 2026-10-29

Bead: myr-ycaz. Agent: Codex /root, `gylleus/inspector-pr-visibility`.

Compared `gh search prs --author @me --state open --owner depict-org --updated
'>=2026-10-15' --limit 200 --json number,title,url,repository,createdAt,updatedAt,isDraft`
with the running Stronghold `review_queue` and persisted `review-queue.json`.
Matched by canonical repository + PR number, not incidental links in summaries.

| PR | Before | Finding |
| --- | --- | --- |
| [depict#11065](https://github.com/depict-org/depict/pull/11065) | Queued, draft | Report discovery already works. |
| [recommendations#217](https://github.com/depict-org/recommendations/pull/217) | Queued, draft | Already discovered. |
| [infrastructure-gitops#2328](https://github.com/depict-org/infrastructure-gitops/pull/2328) | **Missing, draft** | Different repo and branch from the dwarf's registered worktree; no persisted report URL. |
| [infrastructure-gitops#2322](https://github.com/depict-org/infrastructure-gitops/pull/2322) | Queued, open | Explicit readiness mark. |
| [infrastructure-gitops#2312](https://github.com/depict-org/infrastructure-gitops/pull/2312) | Queued, open | Explicit readiness mark. |
| [depict#10604](https://github.com/depict-org/depict/pull/10604) | Queued, open | Stack parent remains visible. |
| [depict#10601](https://github.com/depict-org/depict/pull/10601) | Queued, open | Already marked. |
| [depict#10547](https://github.com/depict-org/depict/pull/10547) | Queued, open | Already marked. |
| [realtime#869](https://github.com/depict-org/realtime/pull/869) | Queued, open | Already marked. |

## Root cause

`get_agent` identifies the owner as **Recs merchant overview**, terminal
`term_4c6ba4ba-eb92-470f-98ee-e054f7f94312`, working in
`realtime/recs-merchant-overview` on `gylleus/recs-merchant-overview`.
Its screen explicitly describes editing #2328, waiting for #2322's rollout, then
marking #2328 ready. GitHub identifies #2328's head as
`gylleus/recs-legacy-off-brando` in `depict-org/infrastructure-gitops`.
`clan_data` contains no worktree for that branch. Neither the current report store
nor report history contains #2328. The existing repository/branch matcher cannot
find it, even though other PRs in infrastructure-gitops are being polled.
This is a cross-checkout branch gap, not evidence of a closed dwarf or an unwatched
repository causing this particular miss.

The mechanical fix adds a paginated authenticated-user open-PR lookup, covering
PRs updated in the last 14 days across repositories, independent of live dwarves
or registered worktrees. Branch and report discovery continue to cover older work.
Exact branch matches retain dwarf attribution; account authorship alone does not
invent a dwarf owner. Existing dismissed/reviewed rows are preserved.

## Stack and pass-access checks

`gh pr view https://github.com/depict-org/depict/pull/11042` reports MERGED at
2026-10-28T16:30:23Z, with base `gylleus/recs-ref-names` (#10604's branch).
It is correctly absent from the open queue; do not resurrect it. #10604 is queued.

Inspector pass access already landed on main in `3faf692` (implementation `373ce74`,
bead myr-n342). It lists exact dossier paths, grants per-pass access and completes
with a report on read failures. This change retains that implementation.

## Inspector behavior

Dossiers collect canonical PR references before transcript prose truncation,
including Claude/Codex tool output, terminal output, current/historical reports,
and local/remote git refs. Historical report excerpts carry no actionable report IDs;
only current reports can be acknowledged. Remote refs are restricted to local branches,
the dwarf worktree branch, or known authored PRs. Each checked PR carries GitHub status, source evidence,
and queue membership. Unresolved numbers stay in quoted evidence; ambiguous
ownership does not authorize a correction. Recent authored open PRs are checked
first when the 40-reference bound applies; truncation and lookup failures are shown.

Open missing PRs clearly owned by the dwarf can use the reversible `mark_pr_ready`
correction without a ready marker. Drafts use the existing `not_ready` section.
The MCP path rechecks GitHub state before accepting a mark. Existing queue entries
remain untouched, including their dismissal, attribution and review state.

`stronghold ctl run_inspector` starts one pass using current Inspector settings,
without changing the recurring schedule or mode.
