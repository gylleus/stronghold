# Pending prompts and guarded answers

Reverified 2026-11-05 by Karl's AI agent `prompt-model`, bead `myr-74j0.1`
(REWORK-2), using Claude Code 2.1.318 and Codex 0.162.1.

## Trust boundary

A Claude hook record or pending Codex rollout call defines the prompt. The screen
only verifies that source against a captured native layout. Agent-written rows
never determine the question type, option count, checkbox semantics, or key route.
This replaces screen parsing and subsequent transcript enrichment. The legacy
`detect_prompt` / `PromptKind` detector remains separate and unchanged in behavior;
it supplies state detection, never answer keys or pending-card content.

The verifier starts at the last nonblank row and requires the layout's exact footer.
It walks upward through the expected native suffix and every source option, with
its description, at the native digit column and provider cursor glyph. Unexpected
rows fail verification. Checkbox state is read only immediately after the verified
option number, and only when `multiSelect` in the source is true. Thus a literal
single-choice label such as `[x] Wipe prod` remains a single-choice label.

The question, command or rendered plan immediately above those controls must match
a contiguous visible part of the source. Whitespace, wrapping, the Claude gutter,
and native end ellipsis do not supply new content. The card receives the entire
source text, including the unseen part of a long question or plan. File approvals
verify the source path (resolving relative paths against hook `cwd`), complete new
content, and, for Edit, old content. Captured simple overwrite diffs may contain
removed rows absent from Write input; those rows are never displayed as source data.
Uncaptured diff layouts are view-only.

Each question of a multi-question call is tried independently. Exactly one must
verify. Recent concurrent hook records are tried too: exactly one distinct tool
input must match. Duplicate PreToolUse / PermissionRequest records for the same
input are harmless; differing inputs that both match refuse.

## Public API for the pane

`ExpectedPrompt { tool_name, tool_input, cwd }` holds complete structured input.
`verify(rows, agent, expected)` is a pure function returning a verified
`PendingPrompt` or a mismatch reason. `resolve(rows, agent, sources)` tries the
candidate sources and provides the view-only fallback. `None` means no live
prompt: idle composers, working spinners and ordinary output do not create cards.
An unmatched screen becomes ScreenOnly only when legacy prompt detection or an
exact login/error template identifies a prompt; detection supplies no card text
or answer keys. Both samplers run without a transcript reference, so unmapped
trust/bypass templates and source-free questions are still represented. `load_pending(rows, agent,
reference)` reads sources on a worker thread, then calls that same resolver.
`TranscriptRef { path }` identifies the mapped live conversation; the Claude
filename stem identifies its hook-record directory. Both polling and guarded reads
use `screen_window`, the last 120 nonblank rows with internal blanks retained.

`PendingPrompt.source` is `Structured` or `ScreenOnly`:

- **Structured:** full source `question`, `plan` / `plan_path`, or `permission`
  (`command`, `file`, `diff`, `tool`, `arguments`, and readable source `rows`),
  verified `options`, `progress`, `fingerprint`, and `answerability`. Source-backed
  prompts have no unsourced `rows` fallback. The captured static templates retain
  their screen rows verbatim, with a fixed question and fixed options.
- **ScreenOnly:** the last 40 nonblank rows verbatim and a reason in
  `Answerability::ViewOnly`. `question`, `plan`, `permission`, and `options` are
  empty. Offer the Screen tab; do not synthesize a question or enable answer controls.
  Authentication rows retain the existing URL/code/token redaction.

Use `supported()` and `input_mode == Menu` before offering a new answer.
Option IDs are positions. `key: None` means no digit route. Preview, trust and
bypass templates use `choose_with_cursor`; source `preview` text remains complete
regardless of what the terminal can render. `input_mode` and `text` describe the
verified native editor, so a digit answer cannot enter an already-open text buffer.
The old `clipped`, `clipped_start`, transcript joins, and screen-derived text-source
variants have been removed.

Submit `Action::AnswerPrompt { target, fingerprint, transcript, answer }` through
`ActionRunner`. `PromptTarget` binds handle, agent and terminal incarnation.
`Answer` remains semantic: `Choose`, `SetSelection`, Claude `Text`, Codex `WithNote`,
`Advance`, `OpenQueued`, `ChatAboutThis`, and `Cancel`. Cancel is unavailable on a
queued Codex question because Escape there interrupts the running turn.

`AnswerOutcome { sent, total, refusal }` counts accepted writes, not completed agent
processing. Unknown delivery is never retried automatically. Every outcome requests
both a fresh prompt sample and Screen refresh. `ClanData.pending_prompts` and
`control::view::AgentView.pending_prompt` expose the model independently of legacy
`needs_input`. The existing pane and raw-key controls are outside this track.

## Answer tokens and per-key checks

The token hashes the complete tool name/input (and available working directory),
active question, native option text, and footer. Cursor and checkbox state are
normalized only at verified positions; they have separate per-step preconditions.
The source includes hidden question tails and previews, so revising either changes
the token even if the displayed prefix and labels stay identical. Identical re-asks
with identical input are deliberately the same question. Whole-screen hashing,
spinner classifications, and queue-age fingerprint normalization are gone.

Before every key, the guard re-reads terminal identity, screen **and sources**.
It requires the same connected, writable, foreground agent/incarnation, a running
screen response, and `limited: false`. It verifies the new screen against the current
source and token, then checks the expected cursor, checkbox state, input mode and
buffer. Native text/notes transitions are predicted only at verified option rows
and footer positions. Failure before the first write sends zero keys; later failure
reports exactly how many writes were accepted. Digit submission gets no speculative
Enter. Control characters in supplied text are refused.

Orca has no compare-and-send operation. A CLI or another writer can still change
state between the final read and the write; two-second read timeouts do not make
this atomic. Textually identical old hook records can also match identical re-asks.
These limits remain explicit.

## Sources and installation

Claude's raw transcript is not an answering source: pending tool calls are not
reliably persisted there. The hook records `AskUserQuestion` and `ExitPlanMode` at
PreToolUse and all actual PermissionRequest events, including subagent permissions.
Question text, descriptions, previews, plan text, commands and files come from
`tool_input`; `cwd` resolves relative file paths.

`stronghold install-hook` installs the silent, plain-sh prompt hook and existing
session mapping hook, preserving unrelated settings. The script always exits zero,
returns no decision, and writes private mode-0600 files atomically under
`pending-prompts/<session_id>/<unique-name>.json`. It removes only that session's
files older than a day. The reader checks session identity and age and tries the
newest 16 records. The former single `<session_id>.json` slot is not read. Reinstall
the hook after upgrading this implementation and restart existing Claude sessions;
without the hook, their tool prompts are view-only. See [SETUP.md](../SETUP.md).

Codex sources are read from raw rollout JSONL, without display-history truncation.
Pending `request_user_input`, accepted `request_user_input_async`, and literal
`exec_command` / custom `exec` calls are supported. Sync results retire calls; turn
completion, abortion, a new turn, or a user reply retire outstanding sources. Custom
`exec` supports the captured single `text(await tools.exec_command({...}));` form
with literal arguments; computed JavaScript or other wrappers stay view-only.
No rollout code is evaluated.

## Capture matrix

Real captures are in `tests/fixtures/prompts/`; `structured-sources.json` contains
sanitized tool inputs recovered from those scratch sessions. `_synthetic` still
means hand-written, not live evidence.

| Agent / class | Verified source and captured behavior |
|---|---|
| Claude single choice | AskUserQuestion; digit submits immediately |
| Claude multi-select | Source `multiSelect`; digits toggle fixed checkboxes; Tab advances |
| Claude multiple questions | Unique question match; source supplies position/header; exact review Submit/Cancel template |
| Claude free text | Source question plus native Type-something row; digit, text, Enter |
| Claude clipped long question | Entire source retained; native ellipsized prefix verifies |
| Claude preview | Captured two-option, 34-column preview placeholder layout; Down/Enter; full source preview remains available |
| Claude Bash | Command source; both permission-rule and auto-mode ask-rule suffixes captured |
| Claude Write / Overwrite / Edit | Full replacement/edit source and path; captured simple diffs; digit approval |
| Claude subagent permission | Parent-session hook and source command; exact background-agent footer variant |
| Claude plan / tall plan | ExitPlanMode `plan` and `planFilePath`; full source despite tail-only viewport; digit 2 selects manual edit approval |
| Claude trust / bypass | Exact captured unnumbered bottom templates; Down then Enter |
| Codex sync / multi-question | Pending rollout call; source question/position/options; digit submission |
| Codex named-choice notes / Other | Pending sync call; cursor navigation, Tab, text, Enter |
| Codex async queue / open question | Current async call; captured bottom composer/queue template opens with Shift-Left, then verified source options submit by digit |
| Codex command approval | Pending literal exec call; full command source; digit approval |
| Login, auth, password, errors, usage limits | View-only; authentication details redacted |
| Generic menus, resume, Codex plan/model dialogs | View-only: no supported structured source or exact static template |
| Claude MCP permissions / MCP elicitation | View-only: no verified source-to-layout implementation in this revision |
| Codex edit, trust, update, hooks review | View-only: real supported templates have not been captured |

Additional safe refusals: wrapped native footers, full-height preview artwork,
preview layouts other than the captured placeholder, background-task status rows below
a permission footer, the preview Chat row retaining
a second cursor, clipped/context/interleaved file diffs, and unrecognized Codex queue
status/footer variants. The queue template recognizes its native status slot but
never displays that slot as question text; elapsed age is checked for syntax and
is not part of the answer token. Missing sources always refuse tool prompts, even
when those same screens verified in a source-backed test. Static trust, bypass and
review are the explicit source-free exceptions.

## Verification evidence

Both adversarial probes were rerun against `31f58fe`. The second reproduced
wrong-key checkbox routing, hidden-text token collisions, false menu/queue promotion,
and the Unicode preview panic. Regression groups cover both probes, source changes
between keys, ambiguity, source-free zero-key refusal, all fixtures and Unicode row
mutations. Three deliberate mutations (drop the bottom anchor, accept an unexpected
option row, read checkbox state anywhere) each failed a regression assertion.

Fresh owned-terminal runs through `examples/prompt_answer.rs` exercised Claude
trust, bypass, single choice, multi-select through free text and review, Write/Overwrite/Edit,
Bash, a long clipped question, preview navigation, subagent permission and a tall
native plan. Codex command approval, synchronous notes, queued opening and async
answering also ran through the action. Tool results/rollout replies and scratch file
contents confirm receipt; stale replays sent zero keys. A long plan-file Write was
view-only because its diff was clipped; that scratch setup step was checked against
the full hook input and answered natively before testing the plan approval itself.

Durable logs, baseline probes, mutation results and live receipts are under
`~/Documents/agents/tracks/myr-74j0-prompt-model-review/rework-2/`.
No worker-owned review round, merge or push was performed; the coordinator owns the
independent review and merge gate. Remaining uncaptured layouts belong to `myr-74j0.3`.

```sh
STRONGHOLD_DATA_DIR=/tmp/stronghold-proof cargo run --example prompt_answer -- inspect HANDLE TRANSCRIPT > /tmp/prompt.json
STRONGHOLD_DATA_DIR=/tmp/stronghold-proof cargo run --example prompt_answer -- answer /tmp/prompt.json '{"Choose":2}'
```

Use only owned scratch terminals. The example sends nothing without its explicit
`answer` command. Never run the development app against the real data directory.
