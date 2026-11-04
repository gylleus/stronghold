# Pending prompts and guarded answers

Verified 2026-11-04 by Karl's AI agent `prompt-model`, bead `myr-74j0.1`, against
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

`PendingPrompt` contains `kind`, `question`, `options`, `progress`, `permission`,
`plan`, `plan_path`, `source`, `answerability`, `fingerprint`, `input_mode`, `text`,
`agent`, `clipped`, `clipped_start`, and `choose_with_cursor`.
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

Tall native plans can lose their opening heading and show only the end. An
ExitPlanMode **hook** can recover such a plan only when every visible plan row
matches the nonempty normalized suffix and the native footer path matches
`planFilePath`. There is no file reader. The screen-only fingerprint includes that
suffix and footer path; a height change refuses the old click once. Ordinary plan
prose wrapping at the same visible extent does not change the fingerprint. If the
native opening has scrolled off while two delimiter rows remain, the frame stays
view-only; suffix recovery requires exactly one closing delimiter.

A real question with 70-line option previews retained its full question at normal
height (Claude replaced the large preview with a notice). At reduced height its
beginning scrolled away, leaving a nonempty question suffix. The hook recovers it
only when that suffix and all substantive option labels match. If no question rows
are visible, labels alone cannot recover it: it stays view-only with an explicit
note. That zero-question-row case is regression-tested by cropping the real capture;
it was not observed in the normal or reduced-height captures. Cropped multi-select
fixtures exercise the same refusal and hook-only suffix recovery. Source recovery from
these suffix layouts requires a hook; transcript-only recovery stays conservative.

Every key re-reads both terminal identity and screen. The guard requires a connected,
writable terminal of the same incarnation with the expected foreground agent,
a running screen response, and no limited read. The action requests up to 1,000
rows: the default preview budget marked the tall plan limited, while this larger
bounded request returned the same visible rows without that flag. A response still
marked limited is refused. Screen failure, missing prompt,
changed fingerprint, unsupported controls, or missing full text sends zero steps
before the first write. Later failure reports the exact accepted-step count.
Live local identity coverage was 11/11: ten Claude terminals and one Codex terminal,
including terminals whose Orca identity metadata was absent but process evidence
was conclusive. No keys were sent to those other terminals. Remote process identity
is not available through this local process probe and is refused.

Cursor and checkbox state are excluded from the fingerprint, but each navigation,
checkbox toggle, text entry and Enter has explicit state preconditions. Stale
checkbox frames are briefly polled without repeating a key; unexpected state stops
the action. Verified digit submission is one step: there is no speculative extra Enter. Claude
preview dialogs instead navigate to the target and verify its cursor before Enter.
A real capture showed that digit 2 alone is accepted by Orca but ignored by this
layout; the native Down + Enter route confirmed Blue in its tool result.
Text insertion accepts no control characters. An existing text/notes edit mode
cannot accidentally receive a digit answer. Options beyond nine are not answerable, including cursor routes.

Permission fingerprints include **all subject screen rows verbatim**, trimming
trailing spaces only. This includes command, file, diff and tool arguments. A change
in internal spaces or line boundaries changes the fingerprint. Coordinator-approved
exception to the original wrapping requirement: resizing a permission dialog
refuses the old click once; the next click uses the freshly displayed fingerprint.
A real 180-word Bash command remained fully visible at widths 152 and 100. The old
snapshot refused with zero steps; the refreshed snapshot accepted one. It wrapped
but did not clip, so no clipped-command hook override was needed or enabled.
Truly clipped permission subjects and option labels remain view-only. Transcripts never relax them. Permission frames with duplicate headings or
footer-like or composer-like text inside the subject also remain view-only; every subject row stays
in the fingerprint, including text that resembles dialog chrome. A permission
heading left above a later composer also forces view-only status until that
scrollback leaves the screen. Competing question headers or extra native plan
delimiters similarly stay view-only.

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
non-blocking layout and capture gaps are tracked in `myr-74j0.3`.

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
| Claude option preview | `claude-preview-before`/`down`, `claude-tall-question`, `claude-question-suffix`; older `tests/fixtures/screens/claude_choice_preview_2026_10_19.txt` | Full hook preview and question recovery | Digits are ignored in preview dialogs; guarded Down + Enter accepted 2/2 steps and the latest transcript confirmed Blue; replay refused with zero keys |
| Claude preview notes editor | `claude-preview-notes` | Full text when visible; editing mode is separate | New choice actions refused while notes editor is open |
| Claude Chat about this | Real hook scratch capture, numbered option 4; `claude-preview-chat-before`/`down1`/`target` | Full | Digit 4 in ordinary dialogs; cursor navigation + Enter for unnumbered preview Chat |
| Claude Bash | `claude-bash`, `claude-long-bash`, `claude-long-bash-narrow` | Command, explanatory text, verbatim subject rows; full | Digit 1 submits; resize refusal/fresh success verified |
| Claude Write / Edit | `claude-write-permission`, `claude-edit` | Path and numbered diff; full when visible | Digit 1 submits |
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
“Choose an answer”; the new legacy wrapper projects from the shared parser. Existing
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

The spawn verifier's older modal grammar is reused for legacy numbered trust and
bypass recognition. Real current Claude menus are unnumbered and default to No;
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
