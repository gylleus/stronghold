# Pending prompts and guarded answers

Reverified 2026-11-05 by Karl's AI agent `prompt-model`, bead `myr-74j0.1`
(REWORK-5), using Claude Code 2.1.318 and Codex 0.162.1.

## Trust boundary

A Claude hook record or pending Codex rollout call defines the prompt. The screen
only verifies that source against a captured native layout. Question input determines its type, options, checkbox semantics and key route.
Permission options use captured native templates; a variable lasting-grant label
is accepted only at its native position between Yes and No with the exact native
prefix, and is displayed verbatim so its scope stays visible.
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
a contiguous visible part of the source. Every remaining row up to that layout’s
native upper boundary must also verify; matching a short suffix cannot leave a
longer command or plan above it unconsumed. Tail-only views remain valid for questions and plans when the
upper boundary is off-screen. Permission commands, paths and diffs must be fully
visible, including their upper boundary; a matching visible tail is insufficient.
Executable subjects match record lines in order, preserving newlines and leading
indentation after stripping only the native gutter or line-number column. A short
screen row cannot stand in for a newline-free record. Claude Bash wraps use the
captured content budget (rule width minus four columns: 148 wide, 96 narrow); a
continuation must reach that edge or leave insufficient room for the next word.
Only the captured single separator space may be lost at a word wrap. Uncaptured
file/Codex wrapping and non-ASCII Bash wrapping remain view-only. Trailing spaces
at a record line end may be absent because Orca trims rows. Question text and rendered plan
prose use whitespace-insensitive matching, retaining
clipping and ellipsis behavior; inline bold, italics and links remain readable. The card receives the entire
source text, including the unseen part of a long question or plan. File approvals
verify the source path (resolving relative paths against hook `cwd`), complete new
content, and, for Edit, old content. Captured simple overwrite diffs may contain
removed rows absent from Write input; those rows are never displayed as source data.
Uncaptured diff layouts are view-only.

Each question of a multi-question call is tried independently. Exactly one must
verify. Only the newest record is eligible; an invalid or mismatched newest input
never falls back to an earlier one. When multiple dialogs are queued, an older
dialog can be view-only until the newest one is displayed. This also applies when
a newer pending Codex exec call masks an asynchronous question.

## Public API for the pane

`ExpectedPrompt { tool_name, tool_input, cwd }` holds complete structured input.
`verify(rows, agent, expected)` is a pure function returning a verified
`PendingPrompt` or a mismatch reason. `resolve(rows, agent, sources)` tries the
newest candidate (the first element of a newest-first slice) and provides the view-only fallback. `None` means no live
prompt: idle composers, working spinners and ordinary output do not create cards.
An unmatched screen becomes ScreenOnly only when legacy prompt detection or an
exact login/error template identifies a prompt; detection supplies no card text
or answer keys. Both samplers run without a transcript reference, so unmapped
trust/bypass templates and source-free questions are still represented. `load_pending(rows, agent,
reference)` reads sources on a worker thread, then calls that same resolver.
`TranscriptRef { path }` identifies the mapped live conversation; the Claude
filename stem identifies its hook-record file. For both card sampling and the
reference carried by `Action::AnswerPrompt`, use
`ClaudeData::prompt_conversation_path(handle)`, never `conversation_path`: the
latter remains heuristic for history. The new accessor requires an exact Claude
pane hook or a Codex worktree with exactly one live session and one recent
interactive rollout candidate. Both polling and guarded reads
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
  Only exact bottom-anchored login templates are classified as Auth; redaction is
  confined to their rows. Agent-written authentication/error prose cannot hide
  MCP arguments.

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
`Advance`, `OpenQueued`, `ChatAboutThis`, and `Cancel`. `PendingPrompt.can_cancel` is true only when the verified footer offers
“Esc to cancel”. The guard re-derives it on every fresh read. Codex synchronous
“Esc to interrupt”, async questions, and the notes editor’s “clear notes” do not
set it; queued questions and plans also have no Cancel route. Advance is Claude-only: Codex Tab adds
notes. Claude plan feedback uses option 3, text, then Enter, with the selected
feedback row verified as a text editor before typing.

`AnswerOutcome { sent, total, refusal }` counts accepted writes, not completed agent
processing. Unknown delivery is never retried automatically. Every outcome requests
both a fresh prompt sample and Screen refresh. `ClanData.pending_prompts` and
`control::view::AgentView.pending_prompt` expose the model independently of legacy
`needs_input`. The existing pane and raw-key controls are outside this track.

## Answer tokens and per-key checks

The token hashes the complete structured input and every visible dialog row from
its verified native upper boundary through the footer, verbatim. Only native
cursor and checkbox positions are normalized, including Claude's question-header
completion boxes; those states also have per-step preconditions. The sole time
normalization strips the validated ` · Ns` suffix from the native Codex queue
count row, retaining the count and every other row. Static trust
includes the folder path, and review includes the summarized answers. Rows above
the boundary do not affect the token. Visible whitespace changes still change the token, and
executable newline, indentation and within-row differences also fail source verification. Queue age ticks preserve
the token; altered counts do not. Identical re-asks with identical inputs and rows share a token.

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
`pending-prompts/<session_id>.json`, atomically replacing that session's prior
record. Every firing prunes files older than a day across all sessions. The reader
checks session identity and age and reads only that slot; legacy per-session
directories are ignored. Reinstall
the hook after upgrading this implementation and restart existing Claude sessions;
without the hook, their tool prompts are view-only. See [SETUP.md](../SETUP.md).

Codex sources are read from raw rollout JSONL, without display-history truncation.
Pending `request_user_input`, accepted `request_user_input_async`, and literal
`exec_command` / custom `exec` calls are supported. Sync results retire calls; turn
completion, abortion, a new turn, or a user reply retire outstanding sources. Custom
`exec` supports the captured single `text(await tools.exec_command({...}));` form
with literal arguments; computed JavaScript or other wrappers stay view-only.
No rollout code is evaluated. An unsupported or malformed newest pending call
also blocks every older source; it cannot be silently skipped.

## Capture matrix

Real captures are in `tests/fixtures/prompts/`; `structured-sources.json` contains
sanitized tool inputs recovered from those scratch sessions. `_synthetic` still
means hand-written, not live evidence.

| Agent / class | Verified source and captured behavior |
|---|---|
| Claude single choice | AskUserQuestion; digit submits immediately |
| Claude multi-select | Source `multiSelect`; digits toggle fixed checkboxes; Tab advances |
| Claude multiple questions | Unique question match; source supplies position/header; exact review Submit/Cancel template, including answer rows in the token |
| Claude free text | Source question plus native Type-something row; digit, text, Enter |
| Claude clipped long question | Entire source retained; native ellipsized prefix verifies |
| Claude preview | Captured two-option, 34-column preview placeholder layout; Down/Enter; full source preview remains available |
| Claude Bash | Full command and upper boundary; normal default-mode rule grant and auto-mode options, plus permission-rule and auto-mode ask-rule suffixes; rule digit saved a scratch-local allow rule |
| Claude WebFetch | Full source URL/prompt and native domain heading; verbatim domain-rule middle option; digit saved a scratch-local domain allow rule |
| Claude Write / Overwrite / Edit | Full replacement/edit source and path; captured simple diffs; digit approval |
| Claude subagent permission | Parent-session hook and source command; exact background-agent footer variant |
| Claude plan / tall plan | ExitPlanMode `plan` and `planFilePath`; full source despite tail-only viewport; digit 2 selects manual edit approval; option 3/text/Enter rejects with feedback |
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
is stripped only from the native count row before token hashing. Missing sources always refuse tool prompts, even
when those same screens verified in a source-backed test. Static trust, bypass and
review are the explicit source-free exceptions.

## Verification evidence

Probe 3 reproduced the reported failures on `c6dca4e`. Its binding, static-token,
computed-call, auth, composer and feedback cases are regression tests; previous
source-backed fixture and Unicode checks remain. Eight integration tests fail on
the old commit and pass here. Restoring old behavior for newest-source selection,
upper-body consumption, or visible-row tokens independently fails an assertion.
Earlier adversarial row construction is now stored as a synthetic fixture bank,
without dropping cases. REWORK-3 reduced `src/prompt/` from 3013 to 3000 lines;
the public-API binding regressions live in `tests/prompt_binding.rs`.

The read-only pre-test live mapping sample found exact pane hooks and existing
transcripts for 11/11 Claude processes. Of two Codex processes, one had one rollout
candidate and was eligible; this worker had two recent candidates and was
correctly ineligible. These are source-mapping counts, not claims that every
terminal currently has a pending prompt record.

Fresh owned-terminal actions exercised Claude trust, single choice, multi-select,
free text, review, Write/Overwrite/Edit, Bash, long question, preview navigation,
subagent permission, bypass, plan approval and plan rejection with feedback; Codex command approval, notes, queue opening
and async submission also returned successful receipts. A newer pending Codex
exec correctly made an older async question view-only; answering succeeded when
the question became the newest eligible call. Native plan-file setup with blank
or contextual diff rows stayed view-only and was approved only after checking the
owned scratch path and exact hook input. No unrelated terminal received keys.

REWORK-4 reproduced the queued whitespace and hidden-head defects and queue-age
staleness on `5d36c4f`. New assertions refuse Bash, Codex command and file-content
intra-row differences, tail-only permissions and a shorter source without the
permission's upper boundary. All earlier fully visible wrapped permission captures
still verify. Default-mode Bash, WebFetch and Write captures now verify with
verbatim grant labels; live digits enabled the scratch Bash/domain rules and
accept-edits mode (a subsequent Write completed without approval). The aged async
flow retained its token when the count acquired an `8s` suffix and successfully
opened and answered using the original snapshot.

The fresh 82-line heredoc exceeded the normal 60-row viewport: 52 command rows
were visible (sample029 through sample079 plus RUBY) and the remaining eight rows
were the native suffix. It is view-only. The cutoff depends on pane height and
chrome; the previous wrapped 180-word captures fit and remain answerable. The
coordinator explicitly accepted clipped heredocs staying view-only.

Residual limits retained by the REWORK-4 specification: a difference exactly at a
wrap boundary can remain ambiguous, requiring a crafted padded command in a
parallel queue with a single-space difference on screen. A trailing-space-after-
backslash pair also remains indistinguishable after Orca trims that space: the
regression suite records that residual explicitly. If the space is present in
the supplied rows, the differing record is refused. An agent-written rule
inside a static review question can shorten the token's covered region; exploiting
that requires Karl to re-answer between render and click. A scrollback row that
renders blank above a plan can make it view-only, failing closed. Queued dialogs
generally remain view-only until the newest record is the displayed one.

REWORK-5 separately reproduces T1 (short newline vs joined comment), T2
(indentation), T2b (preserved backslash-space), T3 (file content), T4 (Codex command)
and inline-markup plans against `e276989`. Matching sources verify; mismatching
executable subjects resolve view-only and send zero keys. Restoring the old
`trim_end` matcher kills the newline regression. Every earlier real capture still
verifies, including wide and narrow wrapped Bash. Fresh guarded wrapped and
multiline Bash calls, the latter with indentation and a blank line, wrote the
expected scratch files. The API and `src/ui` are unchanged.

Evidence and the final handoff are under
`~/Documents/agents/tracks/myr-74j0-prompt-model-review/rework-5/`.
No worker-owned review round, merge or push was performed; the coordinator owns
the independent gate. Remaining uncaptured layouts belong to `myr-74j0.3`.

```sh
STRONGHOLD_DATA_DIR=/tmp/stronghold-proof cargo run --example prompt_answer -- inspect HANDLE TRANSCRIPT > /tmp/prompt.json
STRONGHOLD_DATA_DIR=/tmp/stronghold-proof cargo run --example prompt_answer -- answer /tmp/prompt.json '{"Choose":2}'
```

Use only owned scratch terminals. The example sends nothing without its explicit
`answer` command. Never run the development app against the real data directory.
