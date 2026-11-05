# Pending prompts and guarded answers

Reverified after structural rework 2026-11-05 by Karl's AI agent `prompt-model`, bead `myr-74j0.1`, against
Claude Code 2.1.318 and Codex 0.162.1. Fixtures in `tests/fixtures/prompts/`
include minimized, sanitized screen responses,
`*-hook.json` hook payloads, and a pending transcript JSONL from owned scratch
terminals. Files explicitly suffixed `_synthetic` were written by hand. No credentials were entered.

## Public API for the pane

`prompt::parse_screen(lines, agent)` identifies the live dialog and constructs a
`PendingPrompt`. `parse_pending(lines, agent, transcript)` adds uniquely matching
transcript text. `enrich(prompt, hook, transcript)` uses the hook first.
`load_pending(lines, agent, reference)` reads sources **on a worker**, for a mapped
live session. `TranscriptRef { path }` identifies the conversation; its Claude
session filename also identifies the pending-hook file.

`PendingPrompt` contains `kind`, `question: Option<String>`, complete `rows`, `options`, `progress`, `permission`,
`plan`, `plan_path`, `source`, `answerability`, `fingerprint`, `input_mode`, `text`,
`agent`, `clipped`, `clipped_start`, and `choose_with_cursor`.
If a question, command, diff or plan cannot be extracted without dropping payload rows,
its field is absent: display the complete `rows` (or `permission.rows`). These are
retained even for view-only dialogs. `screen_window(lines)` is shared by both read paths.
Option IDs identify positions; `key: None` means there is no verified digit route.
Trust, bypass and Claude preview dialogs use verified cursor navigation despite
having no digit keys; `choose_with_cursor` records that screen-derived route.
`clipped` describes the screen, even when `source` supplies full text. Use
`answerability` together with `input_mode == Menu` to enable a new answer action.
`TextSource` distinguishes
`Screen`, `Hook(session_id)`, `Transcript(tool_call_id)`, and `ScreenFallback(reason)`.
A failed hook match is recorded even if the transcript also fails.

Submit `Action::AnswerPrompt { target, fingerprint, transcript, answer }` through
`ActionRunner`. Build `PromptTarget` from the terminal (handle, effective agent,
incarnation). `Answer` supports `Choose`, exact `SetSelection`, Claude `Text`,
Codex `WithNote`, `Advance`, `OpenQueued`, `ChatAboutThis`, and `Cancel`. Cancel
is refused while a Codex question is merely queued: Escape there interrupts the
running turn rather than cancelling an open dialog.
`AnswerOutcome { sent, total, refusal }` counts accepted input steps, not confirmed
agent processing. `DeliveryUnknown` means the next step may have arrived: never
retry it automatically. A runner panic leaves `prompt_outcome: None` and an explicit
unknown-delivery error. Every returned action result requests both the selected
screen refresh and a forced prompt sample, including errors and panics.

The selected screen worker and idle-agent sampler enrich prompts off the UI thread.
`ClanData.pending_prompts` and `control::view::AgentView.pending_prompt` carry the
model independently of the legacy `needs_input` state. `PromptView.question` is
additive. MCP `get_agent` includes the full model and readable question/options.
The pane and existing raw-key controls are deliberately unchanged in this track.

## Live-prompt authority and refusal rules

The screen supplies keys, cursor/check state and the fingerprint. Text sources may
expand text only after compatible visible question/plan text and every substantive
option label match; the CLI's added Other, free-text and Chat entries are excluded
from the tool-option join. Multiple matching transcript candidates are rejected.
Completed synchronous calls are excluded. Accepted asynchronous Codex calls remain
eligible only when a matching live question is on screen. Plan Markdown is reduced
to rendered prose for comparison with Claude's rendered plan.

The guarded parser starts at the last nonblank footer and walks options upward to
1, at one digit column. Only deeper-indented description rows may intervene, and
only Claude's `❯` or Codex's `›` is a cursor. It does not cut at composer-like
payload text. The legacy detector remains separate and retains its existing
fixtures and classifications.

There are three bounded native exceptions, approved by the coordinator from real
captures: one exact Chat-about-this suffix directly below a solid rule; a bare Codex
notes input directly above its exact notes footer; and the Claude review page ending
with `1. Submit answers` and `2. Cancel`, with the review heading and a provider
cursor. The multi-select's deeper-indented Next row is chrome. A composer below
review options prevents the review grammar from matching.

Claude permission classification starts with the approval line directly above the
options. Bash/Tool use requires proceed; Create, Overwrite and Edit require the
corresponding verb and matching subject basename. Multiple headings, extra payload
delimiters, mismatches, and unknown headings stay view-only. The complete subject
rows remain available; no shorter command or diff is exposed for ambiguous bounds.
Codex command approvals retain every row from the first `$ ` through the row before
the options, including subsequent command lines and any earlier dollar row in a
reason. Checkbox state is read only immediately after `N. `, never from a label.

The fingerprint hashes the **entire shared screen window**, from its top through
the footer, trimming trailing spaces only. Both poller and guard use the last 120
nonblank rows, retaining blank rows inside that window, and the same bounded
`--screen --limit=1000` read. Width changes, wrapping and background changes now
invalidate a click once. There is no prose normalization or payload-based region
selection. Cursor glyphs and checkbox state are normalized only on verified option
rows; native tab-bar checkmarks are normalized too. The explicit preview exception
is the right-hand gutter on verified native preview layouts, whose contents follow
the cursor. Left-column text and all rows above the menu remain in the hash.

A real Overwrite-file prompt retained one fingerprint across five reads over 34.4
seconds without any volatile rows. A separate Codex async series exposed two native
volatile classes. With coordinator approval, exact `• Working (...)` and
`• Waiting for background terminal (...)` timer rows are excluded only above the
earliest dialog boundary; the existing Claude spinner classifier has the same
boundary restriction. A matching row inside payload remains hashed. In the queued
state only, an exact optional ` · <n>s` age on the native question-count row is
removed when immediately between the queue header and answer hint. The count,
indentation and every other row remain hashed. These are the only timer exceptions. After both exceptions, five live async reads
over 35.6 seconds retained one fingerprint; OpenQueued and Choose each accepted
one step.
Tall plans can use a hook only when every visible row matches the full plan's
nonempty suffix and the native footer path matches `planFilePath`; a normal full
plan must match in full. Question suffixes likewise require visible text and every
substantive label. A captured duplicated viewport (`claude-question-suffix`) now
stays view-only: cutting at its old apparent footer would discard screen identity.
Source joins cannot turn unverified controls into answerable ones.

Every key re-reads terminal identity and screen. The guard requires a connected,
writable terminal of the same incarnation, the expected foreground agent, a running
screen response and `limited: false`. A limited read is refused even when the footer
looks complete. Before the first write, changed fingerprint, missing prompt,
unsupported controls or unavailable full text sends zero keys. Later failure reports
accepted steps. There is no speculative Enter after a digit submission.

Cursor movement, checkbox toggles and buffers have separate state preconditions.
Text/notes entry predicts the exact native footer and buffer changes caused by its
own accepted key, then checks the complete resulting fingerprint before continuing.
Adding the Codex notes row may grow the screen or scroll exactly one old top row;
both exact expected screens are checked. Unrelated changes still stop the action.
Text insertion accepts no control characters, and an already-open editor cannot
receive a new digit answer. Preview choices and unnumbered trust/bypass menus use
cursor navigation and Enter. Positions above nine remain unavailable.

Remaining races are explicit: another terminal writer or the CLI can change state
between the last read and send; Orca has no compare-and-send operation. Reads use a
two-second timeout, but this is not atomicity. Identical consecutive dialogs,
including identical visible prefixes of clipped text, cannot be distinguished by a
screen-only fingerprint. A hook record from the same live session can be old yet
textually identical. Fresh matching bounds these risks; it does not eliminate them.
Busy unselected async questions may wait for sampling until the terminal is idle.
Text with repeated/trailing spaces or wrapping can fail the post-insertion buffer
check safely, leaving it typed but unsubmitted. Preview layouts with wrapped
footers have not been elicited; their key route remains an audit gap. These
non-blocking layout and capture gaps are tracked in `myr-74j0.3`. Unknown permission
headings, wrapped native footers, repeated question viewports, and extra native
plan delimiters fail closed and retain all rows.

## Capture matrix

“Full” means available in the model, not that the following pane track already
renders it. “Partial” retains visible text with unavailable full text marked;
“waiting” retains an unverified dialog without answer controls.

| Agent / class | Fixture or evidence | Pending text source / display | Verified input |
|---|---|---|---|
| Claude single choice | `claude-second` | Screen; hook/transcript when matching; full | Digit immediately submits |
| Claude long question | `claude-long-question`, `claude-hook-long` | Screen clips; unique transcript or hook restores full text; otherwise partial | Guarded digit with fresh source join; 11,982-character hook E2E |
| Claude multi-select | `claude-multi`, `claude-after-digit` | Labels, descriptions, checked state; full | Digit toggles; cursor stays in place; Tab advances |
| Claude multiple questions / review | `claude-progress`, `claude-review` | Tab names, question, review; full | Tab advances; review digit 1 submits |
| Claude free text | `claude-free-text`, `claude-typed` | Free-text option and active buffer; full | Digit opens editor, literal text, Enter |
| Claude option preview | `claude-preview-before`/`down`, `claude-tall-question`, `claude-question-suffix` (duplicated viewport stays view-only); older `tests/fixtures/screens/claude_choice_preview_2026_10_19.txt` | Full hook preview and question recovery | Digits are ignored in preview dialogs; guarded Down + Enter accepted 2/2 steps and the latest transcript confirmed Blue; replay refused with zero keys |
| Claude preview notes editor | `claude-preview-notes` | Full text when visible; editing mode is separate | New choice actions refused while notes editor is open |
| Claude Chat about this | Real hook scratch capture, numbered option 4; `claude-preview-chat-before`/`down1`/`target` | Full | Digit 4 in ordinary dialogs; cursor navigation + Enter for unnumbered preview Chat |
| Claude Bash | `claude-bash`, `claude-long-bash`, `claude-long-bash-narrow` | Command, explanatory text, verbatim subject rows; full | Digit 1 submits; resize refusal/fresh success verified |
| Claude Write / Overwrite / Edit | `claude-write-permission`, `claude-overwrite`, `claude-edit` | Path and numbered diff; full when visible | Digit 1 submits |
| Claude MCP tool | `claude-mcp` | Tool name/arguments; full | Digit 1 submits a scratch echo MCP call |
| Claude subagent Bash | `claude-subagent-permission` and hook payload | Parent screen has `from the general-purpose agent`; hook has parent session and agent ID; full | Guarded digit 1 accepted; hook joined the subject |
| Claude ExitPlanMode | `claude-hook-plan`, `claude-plan`, `claude-long-plan` | Native plan or suffix visible; hook supplies full Markdown | Guarded digit 2 selects manual edit approval; 16,389-character suffix recovery verified |
| Claude folder trust | `claude-initial` | Full unnumbered dialog | Down then Enter selects trust (default is No) |
| Claude bypass | `claude-bypass`, selected fixture and accepted scratch capture | Full unnumbered dialog | Down then Enter accepts; scratch session then closed |
| Claude login | `claude-login` | Visible nonsecret text, view-only | Never answered |
| Claude errors / usage limits | `claude-error_synthetic`, `claude-usage-limit_synthetic` | Waiting, view-only | Not elicited; controls unverified |
| Claude resume picker | `claude-resume_synthetic` | Generic heading/options; waiting | Not elicited; controls unverified |
| MCP Elicitation | `claude-elicitation_synthetic` | Generic question/options; waiting | Not elicited from a real MCP server; gap |
| Codex sync question / multi-question | `codex-multi`, `codex-progress` | Screen and pending rollout call; full | Digit submits current question immediately |
| Codex long question | `codex-long-question` | 7,011 characters visible in screen response and pending rollout; full | Guarded Cancel verified; no missing-on-disk clipping observed |
| Codex notes on named choice | `codex-note-start`, target/open/typed | Choice cursor plus draft-backed notes; full | Arrows select, Tab opens notes, text, Enter submits choice plus note |
| Codex None of the above | `codex-other-*` | Added free-text choice; full | Down twice, Tab, `Triangle`, Enter; rollout contains None of the above plus user_note |
| Codex async queued / opened | `codex-async-isolated`, `codex-async-open` | Queue lives near composer; open dialog supplies question; full after open | Shift-Left opens; digit submits immediately |
| Codex command approval | `codex-command-isolated` | Screen command and reason; full; rollout already holds exec call | Digit 1 submits |
| Codex edit approval | `codex-edit_synthetic` | Visible diff/question; waiting, view-only | Not elicited; controls unverified |
| Codex plan approval | `codex-plan-approval` | Proposed Plan plus question/options; full | Digit 3 declines implementation |
| Codex model / reasoning | `codex-model` and `codex-model-digit-result` scratch capture | Generic dialog heading/options; full | Digit 2 opens reasoning selector; Escape cancels |
| Codex hooks review / update | `codex-hook-review_synthetic`, `codex-update_synthetic` | Generic heading/options; waiting | Isolated captures disabled personal hooks; controls unverified |
| Codex folder trust / usage limit / resume / error | `codex-trust_synthetic`, `codex-usage-limit_synthetic`, `codex-resume_synthetic`, `codex-error_synthetic` | Generic dialog or error text; waiting | Not elicited; no verified controls |
| Codex auth | `codex-auth-screen` | Visible nonsecret text; view-only | Never answered |
| Shell password / passphrase | `shell-password` | Prompt text; view-only | Never enter secrets through chat |

## Persistence audit and hook installation

Four independent pending Claude sessions were sampled at approximately 5, 30 and
120 seconds after their dialog appeared. Short/long AskUserQuestion and Bash had
no pending tool-use record in raw JSONL at any sample. ExitPlanMode had only earlier
ToolSearch/EnterPlanMode records. An earlier multi-turn capture *did* persist a long
AskUserQuestion before its answer, so absence is not universal and cannot be timed
away. Clipped text was still unavailable after two minutes without the hook.

Codex synchronous `request_user_input` was already present in raw rollout at 5,
30 and 120 seconds. Command approval likewise persisted the outer **custom tool
call** `exec` with its command before approval. The first timing extractor selected
only function calls and missed this; a corrected 5/30/120 series includes custom
calls and hashes the unchanged raw rollout. Async input writes an immediate
`accepted:true`; its answer arrives later in a user message containing
`send_user_message_question_reply`, not a delayed function result. The queue can
vanish when the turn ends; historical transcript questions are never live authority.

`stronghold install-hook` installs `stronghold-prompt-hook.sh` plus the existing
session mapping hook. Exact `PreToolUse` matcher: `AskUserQuestion|ExitPlanMode`.
`PermissionRequest` has no matcher, so any actual permission dialog can be recorded.
A real ordinary Read did not invoke the script; an AskUserQuestion, native plan,
Bash and subagent Bash dialog did. Native ExitPlanMode's PreToolUse **and**
PermissionRequest payloads both included identical `plan` and `planFilePath` fields.
No empty overwrite occurred. A deliberately non-native plan file produced an empty
ExitPlanMode input and a generic exit-mode dialog, not a native plan presentation.
There is no screen-path plan reader.

The script uses plain sh, no jq, writes no output, always exits zero, and never
returns a decision. It atomically replaces `pending-prompts/<session_id>.json`
with a mode-0600 file. Readers require a matching session and ignore files older
than a day. Only live mapped terminals are supplied to background readers; action
workers verify live identity before source reads. Files are not continuously swept:
old records can consume disk but are ineligible sources. Hooks from another tool,
another question or another session cannot supply text. Concurrent subagent dialogs
share the session slot; newest wins, so an overwritten nonmatching prompt falls back
to transcript/screen rather than approving from it.

Installation/uninstallation preserves unrelated settings and Orca wildcard hooks.
The health doctor reports missing script or entries with `stronghold install-hook`.
Tests and captures used scratch settings via `claude --settings <scratch file>`;
Karl's real `~/.claude/settings.json` was never edited. Existing sessions need a
restart after installation. See [SETUP.md](../SETUP.md).

The [Claude hook reference](https://code.claude.com/docs/en/hooks#exitplanmode)
documents injected plan text. The captures above verify the installed version.

## Load-bearing facts checked

The old detector discarded the rows above `first_row`, while the pane showed
“Choose an answer”; legacy detection now runs separately from strict pending-prompt parsing. Existing
state detection fixtures retain their classifications. Blind raw-key routes still
exist because pane changes belong to the following track. `needs_input` still also
means unanswered reports or prose questions, neither of which invents a live dialog.

The original subagent AskUserQuestion claim is contradicted on Claude 2.1.318:
both a general-purpose attempt and an explicitly configured AskUserQuestion-only
agent failed; the runtime reported that tool is unavailable to subagents. No
synthetic subagent-question success is claimed. Subagent **permissions** do work:
a real parent-screen Bash dialog, parent-session hook record with agent ID, and
one-step guarded answer were captured. Its tool call lives under the subagent
transcript, so the hook closes the parent-transcript gap.

Real current Claude trust and bypass menus are unnumbered and default to No;
the existing spawn path mishandles these independently. That issue is tracked as
`myr-w677`; this track does not alter `src/spawn`.

## Reproduce the guarded action

Use only your own scratch terminal. The example does not install hooks or launch
agents, and never sends to a terminal unless the explicit `answer` command is used.

```sh
cargo run --example prompt_answer -- identities
STRONGHOLD_DATA_DIR=/tmp/stronghold-proof cargo run --example prompt_answer -- inspect HANDLE TRANSCRIPT > /tmp/prompt.json
STRONGHOLD_DATA_DIR=/tmp/stronghold-proof cargo run --example prompt_answer -- answer /tmp/prompt.json '{"Choose":2}'
```

Successful Claude and Codex examples each returned `sent:1,total:1,refusal:null`;
transcript/rollout confirmed Blue. After advancing the prompt, replaying the same
snapshot returned `sent:0,total:0,refusal:Changed`. Both included
`RefreshPrompt(handle)` and `RefreshScreen`. The hook-backed long Claude question
rendered 11,982 characters while the earlier pending raw transcript lacked its call.
Real Chat navigation, Cancel, wrapped-command resize, plan approval and subagent
permission checks use this same `OrcaExecutor::execute_detailed` action path.

Durable capture outputs, timing samples, mutation logs and independent reviewer
verdicts are under `~/Documents/agents/tracks/myr-74j0-prompt-model-review/` and linked
from the live Dolt bead `myr-74j0.1` (the passive JSONL export may lag). Unit tests exercise the shared parser,
source matching, source age, full long input retention, key preconditions, failures
and partial sends; mutation checks deliberately break the guard and require red tests.

## REWORK-1 evidence

The independent probe became five regression groups, all red against `af9d821` and
all green after the structural rewrite. Added tests cover the native suffix/review
exceptions, provider glyphs and same-column interruptions, matching overwrite
approval/path, complete fields across every permission/question fixture, a screen
over 120 rows, limited reads and unrelated changes during editor transitions.
Three mutations restored the old last-cursor label projection, skipped approval/type
agreement, and selected only the first two payload rules; each was killed by an
assertion in its corresponding regression, rather than a compilation failure.

Fresh owned-terminal E2E used the actual `OrcaExecutor` path: Claude overwrite
accepted 1/1 steps and changed scratch `sample.txt` from alpha to beta; multi-select
accepted 3/3, free text 3/3, and review 1/1. Codex command approval accepted 1/1 and
notes on Blue accepted 4/4; async OpenQueued and the subsequent choice each
accepted 1/1. The hook recovered the full 11,982-character Claude
question and accepted 1/1; unlike the earlier timing audit, this fresh session had
already persisted the call in raw JSONL before the answer. The source selected was
still the matching hook, and no missing-persistence claim is made for this rerun.
Old snapshots after completion returned zero-key `NoPrompt` refusals. Output captures,
red-test logs, mutation logs and gate logs are in the `rework-1` subdirectory of the
durable report directory above. No worker-owned review round was run for this
rework; the coordinator owns the independent review and merge gate.
