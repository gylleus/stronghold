# Orca 1.4.287 record audit

Verified 2026-12-03 for myr-ztmc. Installed version read from
`/Applications/Orca.app/Contents/Info.plist`. CLI implementation inspected under
`/Applications/Orca.app/Contents/Resources/app.asar.unpacked/out/cli/`.

Stronghold decodes runtime records, while Orca's default orchestration output now
projects those records into an agent-facing summary. Requesting `--full` restores
the records; the existing serde types still fit. The shared client continues to
append only `--json`, because other command groups reject `--full`.

| Parsed call | Evidence and result | Change |
| --- | --- | --- |
| `orchestration run-list` | Live paired output: 10 concise rows with `id`/`objective`; 46 full rows with `coordinator_handle`, generation, legacy flag and timestamps. | `--full` |
| `orchestration task-list` | Live paired output: concise `id`/`status`/`title`; full snake_case `run_id`, `task_title`, `display_name`, `spec`, `deps`, `result`, creator identity and timestamps. | `--full` |
| `orchestration worker-list` | Live paired output: concise `state`/`terminal`; full `workerState`, `dispatchStatus`, `agentTerminalHandle`, `runId`, `resource`, and inventory `counts`. | `--full` |
| `orchestration gate-list` | Live paired samples are empty; a full-mode scan of all 46 visible runs also found no gates. `gates/gate-handlers.js` projects `task_id` to `taskId` and drops `run_id` and `resolution`; existing `Gate` needs the full row. | `--full` |
| `orchestration inbox` | `messages/message-inbox-handlers.js` and `message-agent-views.js`: concise renames sender/recipient/read fields, omits run/thread/timestamps, truncates body to 200 characters and keeps only IDs in payload. `InboxMessage` needs the original fields, phase/outcome and rejection payload. | `--full` |
| `orchestration send` | `messages/message-send-handler.js`: concise flattens `message.id` to `messageId` and projects queued/group receipts. `SendResult` reads nested `message`, `relay` and `messages`. | `--full` |
| `orchestration task-create` | `tasks/task-handlers.js` / `task-agent-views.js`: concise returns `taskId`/`status`, not the nested `task` consumed by spawn. | `--full` |
| `orchestration worker-start` | `workers/worker-launch-handler.js` / `worker-start-agent-view.js`: concise replaces `effects` with terminal/workspace IDs, drops `stage`, and turns residual resources into descriptions. `WorkerStarted` needs the effects and failure details to locate the new terminal and describe the outcome. | `--full` |
| `orchestration gate-resolve` | `gates/gate-handlers.js`: concise returns `gateId`/`taskId`/`status`, not nested `gate`. | `--full` |
| `orchestration worker-stop` | `workers/worker-terminal-handlers.js` / `agent-view.js`: fields are unchanged, but concise failure receipts become `ok:false`. Full mode preserves the runtime `ok:true` receipt on exit 1, needed for typed `stop_unknown` handling. | `--full` |
| `terminal list`, `repo list`, `worktree list`, `account list`, `automations list`, `linear list-issues` | Live default output retains fields consumed by their types. Each live `--full` attempt returns `invalid_argument` / unknown flag. | None |
| `linear issue` | `linear/linear-request-builders.js`: `--full` requests comments, children, attachments, relations and activity. Stronghold only reads identifier/title/url, already present in the base issue. | None |
| `terminal read/send/switch/close/create/wait`, `worktree ps/create/set/rm`, `file open-changed`, `tab create`, `automations runs/run/create`, `diagnostics memory`, `status` | Installed command specs and handlers: no orchestration projection and no `--full` flag. Existing parsed shapes remain the runtime records. | None |

The audit included `src/orca/*`, poller trait implementations, action argument
builders, spawn plans/execution, worktree operations, Linear polling, health,
shell/process/recovery diagnostics, quick commands, and Lorekeeper lookup.
`run-show` was additionally compared live (concise fields versus nested `run`);
Stronghold has no `run-show`, `dispatch-show`, or `worker-show` call site.
Quick command requests reuse the terminal-create and agent-spawn paths.

Only list/show commands were invoked against live Orca. Inbox, diagnostics,
terminal reads and mutations were inspected in installed source rather than run,
to respect this task's stricter list/show/current allowance. No app was started.

## Fixtures and regression checks

`tests/fixtures/orca/1.4.287/` contains sampled real CLI output captured on the
verification date. Run/task prose, the task's embedded result prose/files/report
path, and workspace paths are sanitized. Record keys, IDs, timestamps, nulls and
JSON-string encodings are preserved. The worker fixture omits the unused
`projection`, pagination, scope and warning metadata; aggregate counts retain
the captured inventory totals rather than pretending the sample is a full list.

The run/task fake CLI chooses the concise or full capture using the arguments
actually passed by `OrcaClient`. The original builders fail the coordinator and
full-argument assertions. A separate fake CLI verifies that a nonzero worker-stop
exit still returns its typed uncertain-stop receipt. It models the installed
handler's envelope change using the existing `worker_stop_unknown.json` fixture;
no live stop is executed. All ten changed builders have flag assertions.

Run the read-only live client probe without starting Stronghold:

```sh
cargo test --test orca_full_records live_full_records -- --ignored --nocapture
```

The probe prints run-to-coordinator mappings and per-run task field counts, and
requires at least one coordinator and one task. The first verification returned
46 runs, 38 coordinators and 488 tasks, including:

```text
run_11a8c311b758 → term_4c0a0e1a-a0a0-41d1-aa75-aa47d5a6a797
```

## Limits observed

- Full task records in the sampled runtime omit `assignee_handle` and
  `dispatch_id`; these remain optional. Worker records retain task/run/terminal
  associations. This change does not invent missing fields.
- No live gate record existed, so gate row compatibility is covered by the
  existing fixtures and the installed handler inspection, not a new live row.
- Full worker-list still returns a 100-row page (`total: 493`, `hasMore: true`
  during capture). Stronghold does not follow that cursor today. Pagination is
  a separate limitation tracked as myr-4der; this fix restores record fields
  without changing it.

— Ylva Fullview, Karl's AI agent
