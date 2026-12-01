# Talking with a dwarf by voice: design proposal

Sir Echo (Karl's AI agent). First draft 2026-11-26; revised 2026-11-30 after Karl's input.

**Status (2026-11-30): the MVP is built**, with the defaults of §9: the narrator speaks as the
dwarf, talking while it works queues a follow-up, push-to-talk. Code: `src/voice/call/` (turn
tail, phrases, narrator, call state machine) and `src/app/call.rs` (routing, sends, speech).

- **Start a call:** 📞 Talk on a dwarf's details panel; "Voice call with the selected dwarf"
  in the palette; "put me through to <exact name>" to the talk hotkey; or the King's
  `open_line` tool (only his chat can call it: its process carries `STRONGHOLD_KING_CHAT`).
- **On the call:** the pill and overlay show "📞 Sir Quill is working…"; earcons on connect,
  send and hang-up (macOS system sounds). Messages go through a runner of their own, Esc
  through another.
- **Not built yet:** the hang-up note to the King (open question 2), permission answers by
  voice, calls on hold.

**Status (2026-12-01): calls are hands-free** (Settings › Voice › "Hands-free calls", on by
default; the pill's 🎙 Mute turns the microphone off for the call; the talk hotkey still works
and takes over the microphone while held). Code: `src/voice/listen.rs` (microphone, Silero
VAD, segments and 2 s windows) and `src/voice/call/handsfree.rs` (barge-in, endpointing,
acknowledgements, echo); the Parakeet worker is shared with push-to-talk.

- **Endpointing:** an utterance goes out ~1.1 s after the user stops (the detector's 0.5 s,
  then 0.6 s), or ~2.3 s when it trails off ("and…", "so the…"). Pieces with shorter pauses
  join into one message.
- **Barge-in:** while the dwarf's voice plays, the last 2 s of speech is transcribed every
  0.4 s. Two words that are not an acknowledgement or the dwarf's own line, or one of "stop",
  "wait", "no", "actually"…, stop the voice and mute the rest of the reply. Speech over a
  reply still being narrated cancels it once final.
- **Acknowledgements:** "yeah", "mhm", "okay", "got it"… alone never interrupt and are not
  sent ("“Yeah” not sent" in the pill), except as the answer to a question the dwarf just
  finished asking.
- **Speakers without echo cancellation:** the microphone hears the dwarf. Windows that are
  only its line prove it (and are ignored); speech over the voice is then transcribed only
  from just before the user cut in, or from when the voice stopped, and speech that did
  neither is the echo. If the recognizer still follows the dwarf's voice, the cut-in words
  are used.
- **Measured offline** (Kokoro `bm_george` line through a simulated speaker echo, user clips
  from macOS `say`, real Silero + Parakeet, paced in real time; 3 runs, stable): no false
  barge-in or message with the user silent, at normal or loud speaker volume; "yeah" and
  "mm hmm, okay" over the voice ignored; barge-in 0.4–0.55 s after the user starts on
  speakers, 0.85 s on headphones, ~1.7 s at loud volume; transcripts exact ("Wait, use the
  main branch instead.", "No.", "Actually, rerun the failing tests first."), except the
  loud case lost its first word. "Yes, open it." and "Yeah." right after the question were
  sent as answers.
- **Not built:** OS echo cancellation (macOS Voice Processing I/O, with the dwarf's voice
  played through the same unit) would make barge-in on speakers as quick as on headphones.

**Goal:** Karl enters a **1-on-1 voice call with one dwarf**. He speaks; the dwarf answers
out loud; they go back and forth to push a feature forward, with no typing and no reading.
The full detail stays on screen. **The King is the front desk:** he puts Karl through to
the right dwarf and starts calls.

## TL;DR

- **Three pieces, all built on what Stronghold already has.**
  1. **The call.** Karl's talk hotkey goes to one dwarf until he hangs up. Each utterance is
     transcribed on the Mac and sent straight into the dwarf's session. A pill shows who
     Karl is talking to and what's happening (listening, thinking, speaking).
  2. **The narrator.** When the dwarf finishes a turn, Stronghold hands its final message
     to a small, warm Haiku session. That session rewrites it as 1–3 spoken sentences, and
     Kokoro says them in the dwarf's own voice.
     - The dwarf needs no special tools. It works the same for Claude and Codex dwarves.
     - Nothing raw is read aloud: no paths, ids or code.
  3. **The King as front desk.** "Put me through to whoever's on the price filter."
     - The King finds the dwarf, can brief Karl first, and calls a new `open_line` tool.
     - He can also start a new dwarf and connect Karl to it.
     - "That's all" or "back to the King" ends the call.
- **Measured:**
  - **Narrator:** a warm Haiku session starts its reply about 0.9 s after getting the
    dwarf's text and finishes in about 1.1 s, for about $0.0002 per turn. A cold
    `claude -p` takes about 6 s, so it has to stay warm.
  - **Speech-to-text:** Parakeet takes about 0.45 s for a 5 s utterance.
  - **The real wait is the dwarf thinking:** the King takes a median of 33 s to start a
    voice reply. The design makes that wait feel natural rather than trying to remove it.
- **Everything audio stays on the Mac.** Parakeet and Kokoro run locally. Only text leaves
  the Mac: the dwarf's final message goes to Haiku, as status summaries already do today.
- **MVP: about 2–3 days.** Push-to-talk, one call at a time, the narrator, the King's
  `open_line`, and hang-up phrases.
- **The full version adds:**
  - hands-free listening;
  - interrupting by voice (needs echo cancellation);
  - spoken progress during long turns;
  - answering permission prompts by voice;
  - several calls on hold.
- **A cloud speech-to-speech model** (OpenAI GPT-Live) stays an optional experiment. With
  a narrator in place it adds little.

## 1. What exists today

| Piece | Where | Notes |
| --- | --- | --- |
| Mic capture | `src/voice/audio_in.rs` | cpal, default input, resampled to 16 kHz mono, max 120 s. No echo cancellation. |
| STT | `src/voice/stt.rs` | Parakeet TDT 0.6B v3 int8 via sherpa-onnx. Batch, not streaming: the whole clip is transcribed on release. Loaded once and kept warm. |
| Dictation machine | `src/voice/dictation.rs` | Press/release, latched mode, one shared mic and model. ⌘E routes the text to the focused field, including a dwarf's composer (`src/app/dictation.rs:276`), but doesn't send it. |
| TTS | `src/voice/tts.rs`, `tts/speakable.rs` | Kokoro v1.0 via sherpa-onnx with a sentence pipeline: sentence 1 plays while sentence 2 is synthesized. About 50 voices, about 28 of them English. Markdown is cleaned into speakable text. |
| Talk state machine | `src/voice/talk.rs` | Global hold-to-talk hotkey (`src/hotkey.rs`). Pressing stops speech, so you can interrupt by key. Transcripts queue until the chat can take them, and a mid-turn press interrupts the King. Phases: Listening, Transcribing, Waiting, Thinking, Speaking. The chat sits behind `trait KingChat` (`talk.rs:52`), the natural place to plug in a dwarf. |
| Spoken line | `src/chat/say.rs`, `src/chat/voice.rs` | `VOICE_NOTE` asks for one `<say>…</say>` line: at most 25 words, plain words, answer first, no ids. `SayFilter` streams only that line. Without one, it speaks the first 2 sentences. |
| The King | `src/chat/mod.rs`, `config.rs:170` | A `claude -p` process with stream-json that Stronghold owns, so replies arrive as token deltas. Dwarves have none of this. |
| Farm visuals | `docs/assets/voice-lightning/` | The "lightning" stream can already target a selected dwarf. |

**Claude Code's own `/voice`** ([docs](https://code.claude.com/docs/en/voice-dictation)) is
dictation into the prompt only: hold Space, cloud transcription, needs a claude.ai login.
There are no spoken replies, it needs terminal focus, and it doesn't exist for Codex. It's not
a substitute.

### Measured on Karl's Mac (M5 Pro, 18 cores)

From `~/Library/Logs/Stronghold/stronghold.log*`, normal use:

- **Parakeet STT:** about 70–90 ms per second of audio. A 5 s utterance takes about
  0.45 s, and 9 s takes about 0.65 s (40 samples). The model takes 3–8 s to load at
  startup, then stays warm.
- **King, voice message sent → first reply text:** 1–66 s, median about 33 s (20 samples).
  This is agent time: tool calls, then the say-line.

From a throwaway spike (`scratchpad/voice-spike`, same sherpa-rs configs). It ran with the
clan busy, load average about 35:

- **Kokoro, 4 threads:**
  - 2 words in 0.8 s;
  - 9 words in about 2 s;
  - 15 words in 3–4 s;
  - 31 words in 7–9 s.
  - That's a real-time factor of about 0.6–1.0, so synthesis takes about as long as the
    speech itself.
- **Kokoro, 8 threads:** a real-time factor of about 0.55–0.6.
- **Kokoro with the CoreML provider:** no gain.
- **Parakeet on the same load:** about 0.25 s per second of audio, 3× slower than in the
  logs. So Kokoro is probably about 3× faster on a quiet machine. Even so, **a long first
  sentence delays the first audio by seconds when the clan is busy.**
- **`say -o` (macOS system voice):** a real-time factor of about 0.2 under the same load,
  plus about 1 s of process startup.

## 2. How a dwarf is different from the King

The dwarf-side plumbing, with file references:

- **Sending text:** `send_to_agent` → control socket → `orca terminal send --text … --enter`
  (`src/orca/commands.rs:96`).
  - Each call is a new `orca` subprocess, and Orca waits up to about 30 s for the agent to react.
  - All actions run in order on one thread (`src/actions.rs:545`), so **an Esc waits
    behind a send still in progress.**
  - The UI composer's `CheckedSend` refuses to type into a permission prompt
    (`src/actions.rs:361`). MCP `send_to_agent` doesn't check.
- **Typing while the dwarf works:** Claude Code and Codex both hold typed input until they
  can take it. Stronghold doesn't queue anything itself.
- **Reading the reply:** there is no token stream.
  - **Claude:** writes whole blocks to its JSONL. The final text is in the record with
    `stop_reason:"end_turn"`.
  - **Codex:** writes `task_complete.last_agent_message` in its rollout. It exists in real
    rollouts on this Mac, but nothing reads it yet.
- **Detecting the end of a turn:**
  - **Fast path:** `file_activity` (`src/file_activity/parse.rs:107`) sees
    `end_turn`/`task_complete`/`turn_aborted` within 250 ms, but the event carries no
    text and only drives animations.
  - **Slow path:** the working → idle state lags up to 30 s (`WORKING_WINDOW_MS`,
    `src/model/state.rs:140`).
- **Hooks:** there is no Claude Stop hook today, and Codex has no hooks at all. The hook
  would provide the last assistant message (`docs/dwarf-status-summaries.md:17`).
- **Session mapping:** this is a guess for Codex (latest rollout in the folder) and for
  Claude sessions without a hook. A voice target needs its own pinned transcript tail.
  Today only the *selected* dwarf's transcript is tailed (`src/claude/worker.rs:139`).
- **Interrupting:** `press_key esc` sends a single raw Esc. Don't use Ctrl-C, which can
  start exiting an idle CLI, or a double Esc, which opens rewind in Claude.
- **No system prompt to inject:** any voice instructions must travel with the message or
  in an MCP tool description.

## 3. Where the time goes (one voice turn)

| Step | Time | Notes |
| --- | --- | --- |
| Release key → transcript | 0.2–0.7 s | Parakeet, batch, measured |
| Transcript → in the dwarf's terminal | ~0.1–0.5 s (estimate) | `orca` subprocess; not measured |
| **Dwarf thinks and works** | **5–60+ s** | King median 33 s; dwarves doing real work, often longer |
| Turn end seen | ≤0.25 s | Transcript tail pinned to the dwarf on the call |
| Narrator: final text → spoken text | ~0.9 s to first word, ~1.1 s done | warm Haiku session, measured (§ Appendix) |
| Spoken text → first audio | 0.3–2 s | Kokoro, depends on first-sentence length and CPU load |

The pipeline costs about 2–4 s around a dwarf turn that lasts 10–60 s. So:

1. **Acknowledge instantly.** Play a short earcon (a sound cue) and show "Sir Quill is
   thinking" the moment the text lands. The silence is the dwarf working, not something
   broken.
2. **Keep the first spoken sentence short,** so Kokoro starts quickly. This goes in the
   narrator's rules.
3. **A cloud speech-to-speech model only removes the voice second or two.** It can't make
   the dwarf think faster unless it answers *instead of* the dwarf.

## 4. Options

### 4.1 Who drives the conversation

**A. The dwarf drives the content (recommended).** Karl's words go into the dwarf's session
verbatim, and the dwarf answers with its full code context.

- **For:** one brain thinking, with no paraphrasing on the way in. No change to how dwarves
  work. Same for Claude and Codex.
- **Against:** reply latency is the dwarf's turn time. No small talk while it works.

**B. A speech-to-speech front model (OpenAI Realtime or GPT-Live, Gemini Live).** A realtime
voice model holds the conversation. It has tools: `send_to_agent`, `get_agent`/status, and
`press_key esc`. OpenAI's GPT-Live-1.1 is built for exactly this pattern with "client
delegation": the voice keeps talking while the app runs the task, and the app feeds the
dwarf's result back for it to say.

- **For:** sub-second replies, natural voice interruption with server-side VAD, and instant
  "what are you doing?".
- **Against:**
  - **Two brains:** the front model doesn't know the code and paraphrases Karl's words on
    the way in.
  - **Cost and privacy:** it bills per audio minute, and Karl's voice goes to OpenAI or
    Google.
  - **More to build:** a second agent loop over a WebSocket from Rust.
- With a narrator and the King as front desk, B's remaining advantage is small talk while
  the dwarf works.

**C. The King as front desk (Karl's call, recommended).** The King routes Karl to dwarves
and starts calls (§5.3). Stronghold itself handles call control: hang up, switch, stop,
repeat. That doesn't need a model.

### 4.2 Turning the dwarf's output into something to listen to

Karl prefers transforming the output over reading it raw.

| Way | For | Against |
| --- | --- | --- |
| **Narrator: a warm Haiku session per call** (recommended) | Needs nothing from the dwarf, so no tool, no tag and no compliance risk. Same for Claude and Codex. The dwarf's terminal stays clean. Remembers the call, so "the other one" and "yes, that" come out natural. Sandboxed with no tools, so dwarf text can't make it act. Measured: 0.9 s to first word when warm, ~$0.0002 per turn. | Adds ~1 s. A second model rewords the dwarf's answer, which the rules limit (only facts in the reply). The dwarf's final text goes to Anthropic once more; for Codex dwarves that's new, but status summaries already do it. A cold start takes ~6 s, so the session opens with the call. |
| The dwarf speaks for itself (`speak` MCP tool) | The dwarf knows best what matters. Can speak mid-turn. | Depends on every dwarf following the convention. Adds a tool row to the terminal, and the dwarf's prompt mixes coding with voice style. |
| `<say>` tag in the final text (the King's way) | Already written (`SayFilter`). | Literal tags in the terminal; only at turn end. |
| Raw TTS of the first 1–2 sentences | No model | Reads "I'll now…" and markdown, file paths, ids. Karl ruled this out. |

**Sample narrator output** (synthetic dwarf reply, 2026-11-30):

> *Dwarf (on screen):* "I found it. In `src/filters/price.rs:212`, `apply_price_filter`
> drops any product whose `variants` array is empty… removes 3 of 15 products… Options:
> 1. … 2. … I lean towards 2… Want me to go with option 2 and open a PR?"
>
> *Narrator (spoken):* "The price filter drops products with no variants, which removes 3
> of the 15 shoe products: the gift cards and two bundles. I'd only exclude them when a
> price filter is active. Want me to do that and open a PR?"

### 4.3 Turn-taking

- **Push-to-talk (MVP).** The existing global hotkey, routed to the dwarf on the call.
  - It's predictable, needs no echo cancellation, and never sends by accident.
  - A press while the dwarf speaks stops it, as today.
- **Talking while the dwarf works.** For the King, a press mid-turn interrupts. For a
  dwarf in the middle of edits, that is destructive. Two choices:
  - **Queue (recommended):** send the message as a follow-up that the CLI queues. Claude
    folds it in mid-turn, which suits corrections like "no, use the other table". (Codex's
    queue/steer behavior is not verified yet.)
  - **Stop:** if the whole utterance is "stop" / "wait" / "hold on", send a single Esc on
    a priority path that skips the action queue.
- **Toggle / hands-free (v2).** Listen continuously, and cut utterances with Silero or TEN
  VAD. Both are already in sherpa-rs 0.6.8, next to the models we ship.
  - End of turn after about 0.8 s of silence, or with a semantic model such as Smart Turn
    (ONNX) so a thinking pause doesn't send half a sentence.
  - Parakeet on a VAD-cut segment is fast enough: no streaming STT needed.
- **Interrupting by voice (v2).** Needs echo cancellation. Speaking over the dwarf triggers
  VAD while TTS plays, which stops the speech.
  - With speakers, the mic hears Kokoro, so mic capture has to move from cpal to
    `AVAudioEngine` with voice processing (macOS's built-in echo cancellation).
  - Headphones make it work without that.

### 4.4 Technology

Prices and latencies come from vendor pages, accessed 2026-11-26. Vendor latency claims
usually cover model time only, without the network. TTFA means time to first audio. The full
source list is in the Ledger note *"Voice-stack landscape Nov 2026"* (directory
`stronghold`).

**Speech-to-text**

| Option | Latency | Cost | Quality / notes | Privacy | Mac / Rust fit |
| --- | --- | --- | --- | --- | --- |
| **Parakeet TDT v3, sherpa-onnx (today)** | ~0.08 s per s of audio, batch | free | Strong English accuracy; 25 European languages including Swedish. Offline only, so a hands-free mode cuts audio with VAD. | on device | already in the app |
| Nemotron streaming 0.6B (sherpa-onnx) | 0.16–0.56 s chunks | free | True streaming with punctuation, average WER 7–8%. | on device | same crate, new model download |
| Apple SpeechAnalyzer (macOS 26) | streaming partials | free | Less accurate and 5× slower than Parakeet in Argmax's test. | on device | Swift-only actor, needs a Swift shim |
| whisper.cpp | ~3 s when streaming | free | Not a streaming model; a sliding window cuts words. | on device | adds nothing over Parakeet |
| Deepgram Flux | ~260 ms end of turn (vendor) | $0.0065/min | Built-in end-of-turn detection, plus an "eager" early signal. | used for model training unless you opt out (`mip_opt_out`) | WebSocket |
| AssemblyAI STT-3.7 Realtime | not published | $0.30–0.45/hr of open socket | Bills idle socket time. | trains unless you opt out | WebSocket |
| OpenAI gpt-live-transcribe | not published | $0.017/min | **gpt-4o-(mini-)transcribe is deprecated** (shutdown 2027-02-26). | 30-day abuse retention | WebSocket |
| ElevenLabs Scribe v2 Realtime | ~150 ms (vendor) | ~$0.22/hr | Zero retention only for enterprise customers. | | WebSocket |

**Text-to-speech**

| Option | TTFA | Cost | Quality / notes | Privacy | Mac / Rust fit |
| --- | --- | --- | --- | --- | --- |
| **Kokoro-82M, sherpa-onnx (today)** | ≈ time to synthesize sentence 1: real-time factor ~0.6–1.0 with the clan busy, likely ~0.2–0.3 when quiet | free | Good. ~28 English voices, so one voice per dwarf. No Swedish. | on device | already in the app |
| Kokoro CoreML (Neural Engine) | community: 30 s of audio in 0.4 s | free | The same voices, off the busy CPU. | on device | Swift/CoreML shim |
| AVSpeechSynthesizer | near-instant, streams | free | Below Kokoro; can use Karl's Personal Voice. | on device | objc2 |
| Kyutai Pocket TTS | ~200 ms, 2 CPU cores | free | New, 100M parameters. | on device | Python/PyTorch, no Rust path |
| ElevenLabs Flash / v4 Turbo | ~75–100 ms (vendor) | $0.04 per 1k chars (a say-line is ~$0.006) | Top quality on the Artificial Analysis leaderboard. | enterprise-only zero retention | WebSocket / HTTP stream |
| Cartesia Sonic-3.6 | <90 ms (vendor); 128 ms measured with network | ~$0.04–0.05 per 1k chars | Very fast. | zero retention not stated | WebSocket |
| Deepgram Aura-2 | ~90 ms (vendor) | $0.03 per 1k chars | | as Deepgram above | WebSocket |
| OpenAI gpt-4o-mini-tts | | | **Deprecated**, shutdown 2027-01-06. | | |

**Speech-to-speech (voice front model)**

| Option | TTFA (Artificial Analysis) | Cost | Hand-off to a dwarf | Privacy |
| --- | --- | --- | --- | --- |
| OpenAI gpt-realtime-2.1 (/-mini) | 0.97–1.21 s (mini 0.85 s) | ~$0.02/min of Karl speaking + $0.08/min of model speaking (mini ~¼ of that), plus the context billed again every turn | Function calling, semantic VAD. A tool could be `send_to_agent`. | 30-day abuse retention; zero retention needs OpenAI's approval |
| **OpenAI GPT-Live-1.1** | ~1.2–1.3 s | $0.05/min active, $0.02/min standby, plus the backend model | **Built-in delegation:** the app runs the work and feeds results back as spoken commentary (≤500 tokens). The voice keeps talking while the backend works. This is the closest fit for "voice front, Claude Code or Codex dwarf behind it". | as above |
| Google Gemini 3.8 Live | ~1.2 s | ~$0.005/min in, $0.018/min out | Non-blocking function calls, with "tell me when idle" scheduling. Sessions last ~10–15 min unless resumed. | paid tier isn't used to improve Google's products |
| Anthropic | — | — | **There is no Claude audio API.** Claude dwarves need STT → text → TTS. | — |

**Turn-taking pieces (all local, all fit Rust):**

- **Silero VAD v6** and **TEN VAD** are already in sherpa-rs 0.6.8. Silero takes under 1 ms
  per 32 ms chunk.
- **Pipecat Smart Turn v3.2** is an end-of-turn model that works on audio: an 8 MB ONNX
  file, about 10 ms on CPU, BSD-2 license, with a community Rust crate `wavekat-turn`.
- **Echo cancellation for interrupting by voice on speakers** comes from `AVAudioEngine`
  with `setVoiceProcessingEnabled(true)` (macOS's VoiceProcessingIO, through objc2 or the
  `sys-voice` crate). cpal can't do it. It needs about 200 ms to adjust at the start of
  playback.

**Frameworks:** Pipecat and LiveKit Agents are Python/Node pipelines built for servers. They
are useful as reference designs, not as something to embed in a native Rust app.

## 5. The design

### 5.1 The call (conversation mode)

**Starting a call:**

- The King connects Karl (§5.3).
- Or Karl clicks **📞 Talk** on a dwarf's panel or in its context menu.
- Or "Talk with <dwarf>" from the palette.

**When a call opens:**

1. An earcon plays.
2. A call pill shows "On the line with Sir Quill" and the phase: listening, sending,
   thinking, speaking, needs your OK.
3. The camera and terminal panel focus on that dwarf.
4. A warm narrator session starts.
5. The dwarf gets a single framing note with Karl's first words: "Karl is on a 1:1 voice
   call with you. A short version of each reply is read aloud; keep the screen version
   complete, and end with at most one clear question."

**During the call:**

- **The talk hotkey goes to this dwarf, not the King.** Hold, speak, release, and it's sent.
- **After the framing note,** each message is just `🎙 Karl: <transcript>`, so the
  terminal shows exactly what was said.
- **A press while the dwarf is speaking** stops the speech, as today.
- **A press while the dwarf is working** sends a follow-up the CLI queues (default). If the
  whole utterance is "stop", "wait" or "hold on", Stronghold sends a single Esc on a
  priority path that skips the action queue.
- **Permission prompts:** the call announces "Sir Quill needs your OK on a command", once.
  Karl approves on screen; voice approval is for later.

**Ending or switching:**

- **Hang up:** "that's all", "thanks, bye", "hang up", "back to the King", the pill's ✕, or
  10 minutes of silence.
  - Stronghold catches these phrases itself, only for short utterances of 5 words or
    fewer, so they never reach the dwarf.
  - The hotkey goes back to the King.
- **Switch:** "Put me through to Echo" during a call.
  - An exact dwarf name switches directly.
  - Anything fuzzier goes to the King.

### 5.2 The narrator

- **What it is:** one `claude -p --input-format stream-json` session per call. It's the same
  machinery as the King (`src/chat/protocol.rs`), sandboxed like `haiku_oneshot`: Haiku,
  low effort, no tools, no MCP, no hooks, scrubbed environment.
  - It's started when the call opens, so it's warm.
  - It's closed on hang-up, so memory is per call.
- **Input per turn:**
  - Karl's last utterance;
  - the dwarf's final message, about the last 8k characters: Claude `end_turn` text
    blocks, or Codex `last_agent_message`;
  - the dwarf's name and mission summary;
  - whether the turn ended on a question.
- **Rules** (system prompt):
  - Speak as the dwarf, in the first person.
  - 1–3 sentences, at most about 50 words, a short first sentence.
  - Answer first; plain words; rounded numbers.
  - No paths, ids, hashes or code. Say "the price filter", not `price.rs:212`.
  - Read options as "A or B?". End with the dwarf's question, if it asked one.
  - Only facts in the reply. If it's mostly a diff or a table, say "it's on screen".
- **Output:** streamed. The existing `SentenceStream` feeds Kokoro sentence by sentence, in
  the dwarf's voice.
- **Fallback:** if the narrator fails or takes over 5 s, Kokoro speaks the first 2 cleaned
  sentences of the final text (`speakable_sentences`), so Karl always hears something.
- **Per-dwarf voice:** a stable hash of the name picks an English Kokoro voice (28 to choose
  from), never the King's. It can be overridden in Voice settings.

### 5.3 The King as front desk

- **Karl talks to the King when no call is open,** exactly as today. The King gets one new
  tool and a short section in his system prompt.
- **`open_line {agent, note?}`** (stronghold MCP):
  - Stronghold accepts it only from the King's own process. It sees the call in the King's
    stream, or the King's MCP server carries a marker. Dwarves can't open calls.
  - It returns "connected", or why not: no exact transcript match, or the dwarf is at a
    permission prompt.
- **Typical flow:** "Put me through to whoever's on the price filter."
  1. The King reads `list_agents` and the mission summaries.
  2. He says, in his `<say>` line: "Sir Quill has it. Tests are green, waiting on review.
     Putting you through."
  3. He calls `open_line`. The call opens.
- **New work:** "Start a dwarf on the size filter and put me through."
  1. `spawn_session`, then `open_line`.
  2. The dwarf's first reply is narrated when its first turn ends.
- **Speed:** the King's median 33 s is too slow for "put me through to Quill".
  - Stronghold catches "talk to / put me through to <exact dwarf name>" itself and opens
    the call instantly.
  - The King handles everything fuzzy, such as "whoever's on…" or "the dwarf that…".
- **After hang-up:** the King's next turn gets a one-line note: "Karl talked with Sir Quill
  for 6 min; last spoken lines: …". Then "what did Quill and I decide?" works. This is
  open question 2.

## 6. Recommendation

Build A + C with the narrator: local Parakeet and Kokoro, push-to-talk, one call at a time,
a warm Haiku narrator per call, and the King as front desk with `open_line`.

- Keep the dwarf unchanged apart from the framing note.
- Keep the cloud stack as opt-in experiments.
- If Kokoro feels slow while the clan is busy, faster TTS is the first thing to change.

## 7. MVP: about 2–3 days

**Day 1: the call works from a button.**

1. **Voice target.**
   - Generalize `KingChat` (`src/voice/talk.rs:52`) into a `VoiceTarget` trait; the King
     keeps his implementation.
   - Add a `DwarfLine { node, handle }` implementation:
     - `send_voice` → `Action::CheckedSend` (refuses at permission prompts);
     - `interrupt` → priority Esc;
     - `is_running` → from the turn tracker.
   - `AppTalk` routes `TalkKey` to the open call, else the King (`src/app/talk.rs:401`).
   - The dwarf-call variant of `Talk` sends follow-ups mid-turn instead of interrupting.
2. **Pinned turn tracker.**
   - A ~250 ms transcript tail for the dwarf on the call. It reuses `file_activity`
     parsing and the `graveyard/transcript.rs` extractors.
   - Emits TurnEnd with the final text. Codex's `last_agent_message` isn't read anywhere
     yet.
   - With no exact session match, the call says "I can't hear Sir Quill's replies"
     instead of going silent.
3. **Narrator session.**
   - Reuses `ChatSession`/protocol with a sandboxed Haiku config.
   - Feeds its text deltas through `SentenceStream` → `Speaker` with the dwarf's voice.
   - Fallback as in §5.2.
4. **Call pill and Talk button.** Phases from `TalkPhase` plus "needs your OK".
   Earcons on connect, send and hang-up.

**Day 2: front desk and hang-up.**

5. **The King's `open_line`:**
   - the MCP tool;
   - the King-only check;
   - the King's prompt section on routing and briefing;
   - `spawn_session` + `open_line` for new work.
6. **Local call control:**
   - hang-up phrases;
   - "talk to / put me through to <exact name>";
   - the "stop" word → Esc;
   - the 10-minute idle hang-up.
7. **Hang-up note** for the King's next turn, if Karl wants it (open question 2).

**Day 3 (buffer): tests and tuning.** `talk.rs` already has fakes for mic, STT, speaker and
chat. Add fakes for `DwarfLine` and the narrator, and tests for:

- routing during and after a call;
- follow-up while working;
- the stop word;
- hang-up phrases staying out of the dwarf;
- narrator fallback;
- refusing at a permission prompt;
- `open_line` refused from a non-King caller.

Then tune the narrator prompt on a few real dwarf replies, with Karl.

**Not in the MVP:**

- hands-free listening;
- interrupting by voice;
- several calls at once;
- answering permission prompts by voice;
- cloud audio.

## 8. Full conversation version (later)

- **Hands-free during a call.**
  - VAD (Silero/TEN, already in sherpa-rs), end of turn by silence, then a Smart Turn
    model so thinking pauses don't send half a sentence.
  - Headphones until echo cancellation lands.
- **Echo cancellation and interrupting by voice.**
  - Mic capture on `AVAudioEngine` with voice processing.
  - Speaking over the dwarf stops Kokoro and starts a new utterance.
- **Progress during long turns.**
  - If a turn runs past about 30 s, the narrator gets the dwarf's latest in-between text
    (Claude writes "Now let me run the tests" between tool calls) and says one line: "Still
    on it, running the tests now."
  - At most one such line every 30 s.
- **Permission prompts by voice.**
  - "Go ahead" approves, using the existing verified-prompt path. Stronghold already
    checks the screen against hook or rollout records before answering a prompt.
  - The narrator first reads what's being asked in plain words.
- **"What are you doing?" mid-turn** is answered from `set_status` and status summaries,
  without interrupting the dwarf.
- **Calls on hold.** Karl switches to dwarf B while A works. A's answer waits and plays
  when Karl comes back, or as "Sir Quill has an answer" between turns.
- **Faster first audio,** if Kokoro is the bottleneck while the clan is busy, in order:
  - higher thread priority (QoS) and 8 threads for the TTS thread;
  - Kokoro on CoreML, on the Neural Engine;
  - a cloud TTS behind a setting (about $0.006 per line).
- **Cloud speech-to-speech experiment** (GPT-Live-1.1 delegation) behind a setting, only
  if Karl wants small talk while dwarves work.
- **Avoid deprecated OpenAI models:** gpt-4o-transcribe / mini-transcribe /
  gpt-4o-mini-tts / gpt-realtime all shut down between Jan and Feb 2027.

## 9. Open questions for Karl

1. **Who's speaking:**
   - the narrator speaks *as* the dwarf, first person, in the dwarf's voice (my default);
   - or as a narrator, "Quill says the filter drops…".
2. **After you hang up,** should the King get a short note on what you and the dwarf
   discussed?
3. **Talking while the dwarf works:** queue as a follow-up (my default), or interrupt and
   send like the King does?
4. **Push-to-talk first, or straight to hands-free?** Hands-free needs headphones until
   echo cancellation lands.
5. **Codex dwarves' replies go to Haiku for narration.** Status summaries already send
   them to Haiku. Is that fine?
6. **Language:** English only? Parakeet understands Swedish; Kokoro has no Swedish voice.

## Appendix: reproduce the measurements

- STT and King latency: `grep -hE "transcribed in|first reply text"
  ~/Library/Logs/Stronghold/stronghold.log*`.
- Kokoro/Parakeet spike: a standalone crate with `sherpa-rs = { version = "0.6.8",
  features = ["static"] }`. It loads the installed models from `~/Library/Application
  Support/{Stronghold,orca}/speech-models/` and times `KokoroTts::create` and
  `TransducerRecognizer::transcribe`. It isn't part of this repo.
- Narrator, 2026-11-30, synthetic dwarf replies only:
  - Haiku through Stronghold's sandboxed `claude -p` flags (no tools, MCP, hooks or
    session), streaming partial messages.
  - **Cold one-shot:** first word after 5.6–6.3 s; the API's share was 2.7–3.3 s, so about
    3 s is CLI startup. $0.00013–0.00029 per call (3 runs).
  - **Warm `--input-format stream-json` session:** first word after 0.85–0.91 s, done
    after 1.1 s (3 turns in one session).
