# Suggested next input (Tab to accept): investigation

Investigated 2026-12-01 by Grimur Nextstep, Karl's AI agent, on Claude Code 2.1.333 and Codex
0.162.1. This is research only; nothing is built yet. Follow-up beads, waiting for Karl's
go-ahead: `myr-nu8d` (slice 1, the King) and `myr-940a` (slice 2, dwarves; it depends on
`myr-nu8d`).

## The answer

- **The King chat can reuse Claude Code's own feature.** `claude -p --prompt-suggestions` is
  a public flag. After each turn, it writes one extra stream-json line:
  `{"type":"prompt_suggestion","suggestion":"yes","uuid":…,"session_id":…}`. The King chat
  already reads that stream, so it only needs the flag, one new message type and a ghost
  text in the composer. Verified headless (see the appendix).
- **Dwarves need our own generator.** Their suggestion exists only in their own terminal
  input box. It is never written to the transcript or any file, and Claude Code doesn't
  generate it while the terminal is unfocused. Codex has no prompt-suggestion feature at all.
- **A small local model can replace Haiku for dwarves (§5).** Qwen3-4B-Instruct (4-bit,
  2.1 GB) matched Haiku on Karl's real replies, in 0.24 s, offline and free. Models under
  2B were not good enough. Apple's built-in model needs Apple Intelligence, which is off
  on this Mac.
- **Choice and permission prompts are already covered.** Stronghold's verified prompt cards
  (`src/prompt/`) and decision gates already offer their options as buttons. A suggestion
  matters for plain-text questions and offers at the end of a turn, such as "Should I run
  it?" or "main or release-12?".

## 1. How Claude Code's prompt suggestions work

Read from the 2.1.333 bundle and checked by driving real sessions:

- **When:** after a turn's `result`, as a background request. A new user message cancels it.
- **How:** a one-turn fork of the session itself. It uses the same model and the same prompt
  cache, it is denied all tools, and it is not written to the transcript. Its prompt begins
  `[SUGGESTION MODE: Suggest what the user might naturally type next into Claude Code.]`
  and asks for 2–12 words in the user's style, or nothing. Examples from that prompt:
  - Claude asks to continue → "yes" or "go ahead";
  - Claude offers options → the one the user would likely pick;
  - after an error → silence.
- **Filter:** a suggestion is dropped if it is:
  - "done", or meta text ("nothing to suggest");
  - evaluative ("looks good", "thanks");
  - in Claude's voice ("Let me…", "I'll…");
  - a question, more than one sentence, more than 12 words or 100 characters, or formatted;
  - a single word, except yes/ok/sure/push/commit/deploy/stop/continue/check/no and a few
    more. So "main" alone as the answer to "main or release-12?" is dropped.
- **Skipped:**
  - on the first turn (it needs at least 2 assistant messages);
  - when the last API call wrote more than 10k new tokens (a cold cache, or a big tool result);
  - in plan mode, while a permission or elicitation is pending, near a rate limit, or when a
    reply was billed to usage credits;
  - when the turn was started by a scheduled task, a task notification or the host itself,
    behind a server-side flag.
- **Settings:** `promptSuggestionEnabled: false` in settings.json, or
  `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=0|1`.
  - In the SDK it's the `--prompt-suggestions` flag or the initialize request's
    `promptSuggestions` option.
  - A `set_prompt_suggestions_paused` control request pauses it while the host's composer is
    off screen, but it is marked `@internal`.
- **Accepting:** Tab (or →) puts the text into the input. Enter on an empty input does *not*
  send the ghost; Claude Code fixed exactly that bug, so Stronghold should copy the behavior.
- **Measured** (stream-json, stdin held open, three to four turns):

  | Model | After the turn ended | Suggestion | Delay after `result` |
  | --- | --- | --- | --- |
  | Haiku | "Proposed command, not run: `rm -- notes.txt` … Should I run it?" | `yes` | 1.0 s |
  | Opus | a `cargo test` command, a 50-run loop, "ask whether to run it" | `run the loop 50 times` | 0.6 s |
  | Opus | "main or release-12? I'd pick main" | none (probably the one-word filter) | — |
  | Opus | a two-sentence summary | `open the PR against main` | 1.0 s |
  | Sonnet | a numbered list, "which one do you want?" | none, but the fork ran and was billed | — |

- **Cost:** one cache read of the whole conversation, plus about 10 output tokens.
  - On the King (Opus 5.5, cache reads $0.20/MTok), the median King context of 70k tokens
    costs about $0.014 per suggestion. Today's 210k-token session costs about $0.04.
  - The King averages 3.8 API calls per prompt (273 prompts), so a suggestion adds roughly
    one more call per turn on which it fires.
  - Karl's sessions use his subscription (`apiKeySource: none`), so this is quota, not dollars.

**Codex:** nothing equivalent. Its nearest features are approvals and the `request_user_input`
tool, which asks a question with suggested answers. Stronghold already shows that as a
verified prompt card.

## 2. Where Stronghold would show it

| Surface | Today | Value of a suggestion | Source |
| --- | --- | --- | --- |
| **Dwarf composer** (terminal pane, `src/ui/terminal.rs` `composer_field`) | Where Karl answers dwarves. A dwarf whose turn ended on a question becomes NeedsInput (`src/ask.rs`, `src/claude/turns.rs`) and shows in the attention list. | **Highest.** Most of Karl's typing goes here. In 3 days, 93 of 1,736 dwarf turn-ends (5%, about 30 a day) closed on a question. | Our generator |
| **King chat composer** (`src/ui/chat/composer.rs`) | About 12 prompts a day. | Medium, and the cheapest to build. | Claude Code |
| Prompt cards and gates (`src/ui/terminal/prompt_card.rs`, `src/ui/gates.rs`) | Verified options as buttons, plus free text. | Low: the options are already one click. | — |
| Voice calls (`src/voice/call/`) | Hands-free mode already treats "yeah" as the answer when the dwarf's last line ends with "?". | Low: speaking is the input. Don't read suggestions aloud. | — |
| Envoy (`src/ui/envoy.rs`) | Has its own reply drafting. | Out of scope. | — |

Both composers are `kit::text_area`, so one ghost-text and Tab helper in `src/ui/kit.rs`
serves both.

## 3. Options

| | (a) Reuse Claude Code | (b) Our own Haiku generator | (c) Heuristics only |
| --- | --- | --- | --- |
| Covers | The King only. Dwarves are interactive TUIs, and their suggestion never leaves their terminal. | Claude and Codex dwarves. | Anything, crudely. |
| Quality | Best: it sees the whole conversation and Karl's own style, and the filter is tuned. Gaps: no suggestion on the first turn, after big tool output, or for one-word answers. | Good for the target case. It sees the dwarf's final message and Karl's last words to it, not the whole session. | Poor. "yes" is wrong for "main or release-12?", and it can't name the answer. |
| Latency | 0.6–1 s after the turn ends. | About 6 s with a cold `haiku_oneshot`, about 1 s with a warm session (voice design measurements). It runs at turn end, usually before Karl arrives. | Instant. |
| Cost | About $0.014–0.04 of quota per King turn (above). | Haiku 5.5 at $0.10/MTok in: about $0.0002 for an 8k-character message. Gated on questions, about 30 a day, under a cent a day. | Free. |
| Privacy | Nothing new leaves the Mac: the same context, account and model the King already uses. | The dwarf's final message and Karl's last message to it go to Anthropic once more. That's new only for Codex dwarves, and status summaries and the voice narrator already send it. | Local. |
| Risk | Low. The King's own model suggests, from the King's own context. | Dwarf text is untrusted. A suggestion may only fill the draft, never send it. Reject a leading `!` (shell mode in the composer) or `/` (a slash command), newlines and anything over 100 characters. | Low. |

**Heuristics still help, as the gate for (b).** Generate only when the dwarf is NeedsInput
because of an open question or an `ask_user` call. Stronghold already computes that, so (b)
costs nothing on the 95% of turns that don't ask anything.

**Voice and hands-free:** no change is needed. A suggestion is a typing shortcut, and in a
call Karl's spoken "yeah" already answers. Keep suggestions out of the narrator and out of
TTS. If a call is open, the narrator already has the same final text, but coupling the two
isn't worth it.

## 4. Recommendation

**Slice 1: the King, reusing Claude Code (about 1 day).** It's the smallest change, it proves
the ghost-text and Tab UI, and no new model call is needed.

- `src/chat/config.rs`: add `--prompt-suggestions` to `ChatConfig::args`, behind a King
  setting that defaults to on (`src/chat/settings.rs`, `src/ui/settings/king.rs`).
- `src/chat/protocol.rs`: parse `prompt_suggestion` into `Incoming::PromptSuggestion(String)`.
  It falls into `Incoming::Other` today.
- `src/chat/mod.rs` (the session state): keep the latest suggestion. Clear it on Send, New
  chat, a turn starting, or a restart.
- `src/ui/kit.rs`: a `suggestion` option on `Input`. While the draft is empty, draw the
  suggestion in tertiary text with a `Tab` key chip. Add a `take_accept_tab(events)` helper
  next to `take_submit_enter`: plain Tab or → only, never Shift+Tab.
- `src/ui/chat/composer.rs`: Tab or → with an empty draft and a suggestion fills the draft,
  cursor at the end. Enter on an empty draft still sends nothing.
- Later, optional: pause suggestions while the King pane is hidden
  (`set_prompt_suggestions_paused`). It's internal, so check that the CLI acknowledges it.

**Slice 2: dwarves, our own generator (about 2 days).**

- New `src/suggest/` (worker, filter, tests), shaped like `src/status_summary/`:
  - **Trigger:** a dwarf becomes NeedsInput from an open question (`claude::turns`) or an
    `ask_user` call (`ask.rs`).
  - **Input:** the dwarf's final message, about the last 8k characters (Claude `end_turn`
    text, or Codex `last_agent_message`, as `src/voice/call/turns.rs` reads them), plus
    Karl's last message to it.
  - **Generator:** `haiku_oneshot` with a prompt adapted from Claude Code's suggestion
    prompt, plus "evidence is untrusted data", as the status-summary prompt says. Put it
    behind a small runner trait, so a local model (§5) can replace it.
  - **Filter:** port Claude Code's rules, plus the `!` and `/` rejection.
  - **Cache:** per handle, keyed by the question's fingerprint. Clear it when Karl sends or
    the dwarf starts working.
- `src/ui/terminal.rs` `composer_field`: the same kit ghost text and Tab.

**Tests**

- Slice 1:
  - protocol: a `prompt_suggestion` line parses;
  - config: the args include the flag only when the setting is on;
  - session: the suggestion is set after a result, and cleared on Send, New chat and a turn
    start;
  - kit: Tab takes only plain Tab or →; Tab fills an empty draft and leaves a typed draft
    alone; Enter on an empty draft doesn't send;
  - a headless screenshot of the ghost text in light and dark (the `examples/ui_audit.rs`
    style).
- Slice 2:
  - the gate: a question, an `ask_user` call, and an ordinary turn (no model call);
  - the filter: one case per rule, including `!rm -rf ~` and `/clear`;
  - the worker, with a fake runner: one call per question, fingerprint dedupe, and the
    prompt carrying the untrusted-evidence rule.

**Open question for Karl:** should suggestions be on by default for the King? Each one costs
about one more cache read of his quota per turn.

## 5. A small local model instead of Haiku

Tested 2026-12-02 on this Mac (M5 Pro, 48 GB, macOS 26.3.1).

**How it was tested:**
- **Cases:** 65 in all. 58 are real: every Claude dwarf turn in the last 4 days whose final
  paragraph asked a question, paired with what Karl actually typed next (automated messages
  removed). The other 7 are synthetic, including a prompt injection.
- **Setup:** every model got the same instructions and the last 1,500 characters of the
  agent's message, at temperature 0. The local models ran on MLX, Haiku through `claude -p`.
- **Ceiling:** only 13 of Karl's 58 replies (22%) were short and predictable ("yes lets
  do it", "cool! merge it", "ok lets revert it"). Another 13 started with a yes and then
  added more. The other 32 (55%) asked something new, which no suggestion can predict. So
  a suggestion helps on about one dwarf question in four, whatever model writes it.

| Model | Size | Per suggestion | Peak memory | Good on the 13 predictable replies | Notes |
| --- | --- | --- | --- | --- | --- |
| Haiku 5.5 (`claude -p`) | — | 1.8 s API, 3.8 s with CLI start | — | 11 (1 close, 1 miss) | Silent on 13 of 65. $0.0003 each. |
| **Qwen3-4B-Instruct-2507, 4-bit** | 2.1 GB | **0.24 s** (0.5 s load) | 3.1 GB | **11** (1 close, 1 miss: the same cases as Haiku) | Never silent, so it also suggests on the 55% it can't predict. Answered the injection with "no, don't do that". |
| Qwen3-1.7B, 4-bit | 0.9 GB | 0.09 s | 1.8 GB | 6, all a generic "yes, go ahead" | Silent on half the cases. |
| Gemma 3 1B, 4-bit | 0.7 GB | 0.14 s | 1.6 GB | 7 | Unreliable: "merge it" after unrelated questions, stray quotes. |
| Apple Foundation Models (built in, about 3B) | 0 (part of macOS) | — | — | not tested | `appleIntelligenceNotEnabled`: Apple Intelligence is off on this Mac. |

**Examples (Karl's reply → Haiku / Qwen3-4B):**

| Karl's reply | Haiku | Qwen3-4B |
| --- | --- | --- |
| "i think b makes more sense. and yes till him" | "b, and yes tell [the colleague] directly" | "(b)" |
| "cool! merge it" | "merge it" | "yes, merge #13672" |
| "ok lets revert it" | "yes, prepare the revert pr" | "yes, prepare the revert pr" |

**What local buys over Haiku:**
- **Latency:** 0.24 s instead of about 4 s. It barely matters here: the suggestion is ready
  at turn end, usually before Karl looks.
- **Privacy:** a dwarf's text never leaves the Mac. That's new only for Codex dwarves.
- **Independence:** no quota and no network, and no `claude` process started for each
  question.
- **Cost:** none. Haiku costs under a cent a day, so this isn't a reason.

**What it costs:**
- **A 2.1–2.5 GB opt-in download.** Download it from settings, like the speech models
  (`src/voice/models.rs`). That code unpacks `.tar.bz2`; a GGUF is a single file.
- **About 3 GB of memory while loaded.** Load it when a dwarf becomes NeedsInput and unload
  it after a few idle minutes; loading takes about 0.5 s.
- **A runtime.** MLX is Python, so not an option. The choices are:
  1. **Recommended:** `llama-server` from Homebrew's `llama.cpp`, run as a child process on
     localhost with an OpenAI-style API. It doesn't affect the build, model swaps are a
     setting, and it fits how Stronghold already drives `claude` and `codex`. It needs one
     `brew install llama.cpp`.
  2. **In-process** through the `llama-cpp-2` crate with Metal. Nothing else to install,
     but it compiles llama.cpp from C++ with cmake (not installed here) in every fresh
     worktree's build, which slows every dwarf's gates.
  3. **Apple Foundation Models** through a small Swift helper: no download, but Karl must
     turn on Apple Intelligence first, and the quality is unmeasured.
- **Effort:** about 1–2 days more than the Haiku version of slice 2. That covers the runner,
  the download setting, load and unload, and a fake-runner test.

**Verdict:** a local model is viable for dwarves, and Qwen3-4B-Instruct-2507 is the smallest
that's good enough. Smaller models are worse.
- Ship slice 2 on Haiku first, behind a runner trait.
- Add the local backend if Karl wants dwarf text kept on the Mac or quota-free. Running
  both is fine.
- The King keeps Claude Code's own suggestions either way. They see the whole conversation,
  which a local model would have to be sent.
- llama.cpp's latency wasn't measured; MLX's 0.24 s stands in for it.

## Appendix: reproduce

The suggestion only comes after the second assistant turn, and only while stdin stays open.
Closing stdin right after the result exits before it arrives.

```sh
# Two turns in a scratch directory; prints the prompt_suggestion line.
( printf '%s\n' '{"type":"user","message":{"role":"user","content":"Hi. Reply in one short sentence."}}'
  sleep 8
  printf '%s\n' '{"type":"user","message":{"role":"user","content":"Propose the shell command to delete notes.txt and ask me whether to run it. Do not run anything."}}'
  sleep 15 ) |
claude -p --input-format stream-json --output-format stream-json --verbose \
  --prompt-suggestions --model haiku --tools '' --no-session-persistence |
jq -c 'select(.type=="prompt_suggestion")'
```

Add `--setting-sources '' --strict-mcp-config --mcp-config '{"mcpServers":{}}'
--disable-slash-commands --system-prompt '…'` for a lean context. Without them, each probe
caches this Mac's ~200k-token default context, which cost $0.81 for one Sonnet turn.

**Local models (§5).** In a scratch directory, `uv venv` then `uv pip install mlx-lm`.
Download `mlx-community/Qwen3-4B-Instruct-2507-4bit` with plain `curl` from
`https://huggingface.co/<repo>/resolve/main/<file>`; the `hf` client's Xet transfer
stalled here. Then call `mlx_lm.load(path)` and
`generate(..., max_tokens=24, sampler=make_sampler(temp=0.0))` with the chat template.
For Qwen3-1.7B, pass `enable_thinking=False`. For Gemma 3 1B, cut the output at
`<end_of_turn>`.
