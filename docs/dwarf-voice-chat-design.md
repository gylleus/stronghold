# Talking with a dwarf by voice: design proposal

Sir Echo (Karl's AI agent), 2026-11-26. Exploration only: no product code changed.

**Goal:** Karl presses a key, speaks to one dwarf, and hears that dwarf answer out loud,
back and forth, with no typing and no reading. The full detail stays on screen.

## TL;DR

- **Most of the voice stack exists and is local:** mic capture, Parakeet speech-to-text
  (STT), Kokoro text-to-speech (TTS), the `Talk` state machine, and the `<say>` rules all
  work today. The King's chat is just their only target. ⌘E dictation can already put text
  in a dwarf's composer.
- **What's missing is the dwarf side:** a way to say which dwarf Karl is talking to, a
  send that doesn't need Enter, a short spoken reply from the dwarf, and a fast signal that
  the dwarf's turn has ended. Right now Stronghold only marks a dwarf idle after up to 30 s.
- **Latency comes from the dwarf's thinking, not the voice.** Voice costs about 1–3 s per
  turn. The King takes a median of 33 s to start answering (measured, below). No STT or TTS
  choice changes that, so the design has to make waiting feel natural.
- **Recommendation:** let the dwarf drive the conversation itself.
  - Keep the pipeline local (Parakeet + Kokoro) and push-to-talk.
  - Add a `speak` tool to the stronghold MCP server. The dwarf calls it with one or two
    plain sentences, and Stronghold says them in that dwarf's own Kokoro voice.
  - If the dwarf never calls `speak`, Stronghold falls back to reading the start of the
    turn's last message.
  - The MVP is about 1–2 days of work.
- **The full version adds:**
  - hands-free listening, with voice activity detection (VAD), end-of-turn detection and
    echo cancellation;
  - interrupting by voice ("barge-in");
  - spoken progress during long turns;
  - instant answers to "what are you doing?" from Stronghold's own data;
  - a queue for spoken replies from several dwarves.
- **A cloud speech-to-speech model in front of the dwarf** is an optional experiment, not
  the base. OpenAI's GPT-Live-1.1 can hand work to a backend agent, which makes it the best
  candidate. It answers fast but adds a second brain that only paraphrases the dwarf, and it
  sends Karl's voice off the Mac. There is still no Claude audio API.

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

| Step | MVP (local) | Notes |
| --- | --- | --- |
| Release key → transcript | 0.2–0.7 s | Parakeet, batch, measured |
| Transcript → in the dwarf's PTY | ~0.1–0.5 s (estimate) | `orca` subprocess; not measured |
| **Dwarf thinks and works** | **5–60+ s** | King median 33 s; dwarves doing real work, often longer |
| `speak` call → first audio | 0.3–2 s | Kokoro, depends on first-sentence length and CPU load |

Voice is about 1–3 s of a 10–60 s turn. Three things follow:

1. **Acknowledge instantly.** Play a short earcon (a sound cue) and show "Sir Echo is
   thinking" the moment the text lands. The silence is the dwarf working, not something
   broken.
2. **Let Karl walk away.** Karl can talk to dwarf A, switch to dwarf B while A works,
   and hear A's answer when it's ready, in A's voice.
3. **A cloud speech-to-speech model only removes the voice second or two.** It can't make
   the dwarf think faster unless it answers *instead of* the dwarf.

## 4. Options

### 4.1 Who drives the conversation

**A. The dwarf drives (recommended).** The transcript goes into the dwarf's session. The dwarf
answers in its own words, and Stronghold speaks a short line.

- **For:** one brain with the full code context and no paraphrasing. No extra model cost.
  Works the same for Claude and Codex. Fully local audio.
- **Against:** reply latency is the dwarf's turn time. It relies on the dwarf following a
  convention, and the fallback covers that. No small talk while it works.

**B. A speech-to-speech front model (OpenAI Realtime or GPT-Live, Gemini Live).** A realtime
voice model holds the conversation. It has tools: `send_to_agent`, `get_agent`/status, and
`press_key esc`. OpenAI's GPT-Live-1.1 is built for exactly this pattern with "client
delegation": the voice keeps talking while the app runs the task, and the app feeds the
dwarf's result back for it to say. It is the version of B worth trying.

- **For:** sub-second replies, natural voice interruption with server-side VAD, and instant
  "what are you doing?".
- **Against:**
  - **Two brains:** the front model doesn't know the code and paraphrases or
    misrepresents what the dwarf said. Design talk, the actual goal, needs the dwarf's
    reasoning, so the front model becomes a slow relay.
  - **Cost and privacy:** it bills per audio minute, and Karl's voice plus the dwarf's
    replies go to OpenAI or Google.
  - **More to build:** a second agent loop to maintain, over a WebSocket from Rust.

**C. Hybrid "front desk" (recommended for v2).** Keep A for content. Stronghold
handles control phrases and status questions itself:

- **Control phrases:** "stop", "repeat that", "slower", "switch to Quill".
- **Status questions:** "what are you doing?", "how long?", answered from status summaries
  and `set_status`.

This is deterministic or uses a tiny model, and it never paraphrases the dwarf's answers.

### 4.2 Getting a short spoken reply out of the dwarf

| Way | For | Against |
| --- | --- | --- |
| **`speak` MCP tool** (recommended) | Structured, so no parsing. Instant: Stronghold gets it the moment the model calls it, before the turn ends. Works mid-turn for progress lines. `origin` already identifies the caller. Same for Claude and Codex. Rules live in the tool description, which survives compaction. | One extra tool call, though the audio starts while the model continues. A visible tool row in the terminal. The dwarf may forget to call it, so a fallback is needed. |
| `<say>` tag in the final text (the King's way) | Already written, plus `SayFilter`. | Literal tags show in the TUI. Only available at turn end. Needs parsers for two transcript formats. No progress lines. |
| Fallback: first 1–2 sentences of the last message | No cooperation needed. `SayFilter` fallback logic exists. | Often reads as "I'll now…" or markdown-heavy text, and isn't tuned for listening. |
| Summarize the last message with Haiku | Good spoken quality | +1–2 s, cost, and the dwarf's text leaves the Mac a second time (it already went to Anthropic once). |
| Read the whole output | — | Unlistenable. Detail belongs on screen. |

### 4.3 Turn-taking

- **Push-to-talk (MVP).** The existing global hotkey, routed to the conversation's dwarf.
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

## 5. Recommendation

The dwarf drives the conversation (4.1 A):

- local Parakeet + Kokoro;
- push-to-talk on the existing hotkey;
- a `speak` MCP tool with a last-message fallback;
- one dwarf "on the line" at a time, each dwarf with its own voice.

Then grow toward C, hands-free with Stronghold answering status itself, without adding a
second brain on content. Keep the cloud stack as opt-in experiments. TTS is the first thing
to try a faster engine for if Kokoro feels slow when the clan is busy.

## 6. MVP: about 1–2 days

**What Karl does:**

1. In a dwarf's panel, click **🎙 Talk** (or run "Talk with <dwarf>" from the palette). A
   pill shows "On the line with Sir Echo".
2. Hold the talk hotkey and speak. On release the text is sent right away, an earcon
   plays, and the pill shows "thinking".
3. The dwarf calls `speak`. Stronghold says the line in Sir Echo's voice while the full
   answer appears in the terminal. The hotkey keeps going to Sir Echo until Karl hangs up
   (the pill's ✕, Esc in the pill, or 10 minutes of silence). Then it goes back to the King.

**Changes:**

1. **Voice target.**
   - Generalize `KingChat` into a `VoiceTarget` trait; the King keeps its implementation.
   - Add a `DwarfLine { node, handle }` implementation:
     - `send_voice` → `Action::CheckedSend` with a short prefix;
     - `can_send` → not at a permission prompt;
     - `interrupt` → priority Esc;
     - `is_running` → from the pinned turn tracker (step 3).
   - `AppTalk` routes `TalkKey` to the open line, else the King (`src/app/talk.rs:401`).
2. **Message prefix.** Keep it short; the rules live in the tool description:
   `🎙 Karl (by voice): <transcript>` plus `— answer with the speak tool, then continue
   normally.` The terminal shows exactly what was sent.
3. **Pinned turn tracker.**
   - A per-line transcript tail at about 250 ms, reusing `file_activity` parsing and the
     `graveyard/transcript.rs` extractors.
   - Emits TurnEnd with the final text: Claude's `end_turn` text blocks, Codex's
     `last_agent_message`.
   - If there's no exact session match, the line opens but says "can't hear Sir Echo's
     replies".
4. **`speak` MCP tool** in `src/mcp/tools.rs`.
   - Input: `{text}`, at most about 40 words, checked server side.
   - Path: control command → app → the `Speaker` with the dwarf's voice.
   - It speaks only if Karl has an open line with the caller, or a "speak all dwarves"
     setting is on. Otherwise it returns "Karl isn't listening; nothing was spoken", so
     dwarves can't talk over each other or over the King.
   - The tool description carries the `say_rules!` text: plain words, answer first, no
     ids, offer details, a short first sentence (for Kokoro's first-audio time).
5. **Fallback.** On TurnEnd with no `speak` call that turn, speak the first 2 sentences of
   the final text through `speakable_sentences` and the `SayFilter` fallback cap.
6. **Per-dwarf voice.** A stable hash of the dwarf's name picks an English Kokoro voice,
   never the King's, with an override in Voice settings later.
7. **Status cues.**
   - Earcon on send.
   - Pill phases from `TalkPhase`, plus "needs your OK" when the dwarf hits a permission
     prompt. That one is spoken once ("Sir Echo needs your OK on a command"); answering
     prompts by voice is not in the MVP.
8. **Tests:** `talk.rs` already uses fakes for mic, STT, speaker and chat. Add a
   `DwarfLine` fake and tests for:
   - routing;
   - follow-up while working;
   - the "stop" word;
   - fallback when `speak` is missing;
   - refusing at a permission prompt.

**Explicitly not in the MVP:** hands-free listening, interrupting by voice, cloud anything,
several open lines at once, answering permission prompts by voice.

**Throwaway check before building (half an hour):** time the full loop on one real dwarf,
using `orca terminal send` plus a hand-written `speak` line. That gives the send latency
and Kokoro under real load.

## 7. Full conversation version (v2+)

- **Hands-free mode** per line:
  - VAD (Silero/TEN via sherpa-rs), end of turn by silence, then a Smart-Turn-style model.
  - A "listening" ring on the dwarf.
  - Optional wake word via sherpa's keyword spotter ("Echo, …") to pick the dwarf by name.
- **Echo cancellation and voice barge-in:** mic capture on `AVAudioEngine` with voice
  processing on. Speech during playback stops Kokoro and starts a new utterance.
- **Front desk (4.1 C):** "stop", "repeat", "slower", "switch to <dwarf>", "what are you
  doing?", "how far along?". These are answered from `set_status` and status summaries
  without touching the dwarf.
- **Progress speech:** for turns over about 30 s, the dwarf may call `speak` before long
  steps ("running the integration tests, about two minutes"). Stronghold can also say a
  status-summary change.
- **Spoken reply queue across dwarves:** replies from other open lines wait and play
  between Karl's turns, prefixed with the dwarf's name.
- **Faster first audio** if Kokoro is the bottleneck when the clan is busy, in order:
  - higher thread priority (QoS) and 8 threads for the TTS thread;
  - Kokoro on CoreML, so it runs on the Neural Engine away from the busy CPU, with the
    same voices;
  - a cloud TTS behind a setting (ElevenLabs Flash or Cartesia, about $0.006 per line).
- **Streaming STT** (sherpa-onnx Nemotron streaming 0.6B) only if hands-free feels slow.
  Parakeet on a VAD-cut segment should be enough.
- **Cloud speech-to-speech experiment (4.1 B)** behind a setting, only if Karl wants it
  after trying the local version. Use GPT-Live-1.1 delegation, with the dwarf as the
  delegated backend; it costs about $3/hour of open conversation plus the backend.
- **Avoid deprecated OpenAI models:** gpt-4o-transcribe / mini-transcribe /
  gpt-4o-mini-tts / gpt-realtime all shut down between Jan and Feb 2027.

## 8. Open questions for Karl

1. **Talking while the dwarf works:** queue as a follow-up (my default), or interrupt and
   send like the King?
2. **Push-to-talk first, or straight to hands-free?** Hands-free needs headphones until
   echo cancellation lands.
3. **Is cloud audio acceptable at all?** If not, the local stack is the whole plan. If
   yes, which experiment first: faster cloud TTS, or a Realtime front model?
4. **Which dwarves may speak:** only the one on the line, or should any dwarf be allowed
   to speak a "done" or "question" report when Karl opts in?
5. **Language:** English only? Parakeet v3 handles 25 European languages including
   Swedish. Kokoro has no Swedish voice.
6. **Where the Talk button lives:** the terminal header, the details column, the clan
   context menu, or all three.

## Appendix: reproduce the measurements

- STT and King latency: `grep -hE "transcribed in|first reply text"
  ~/Library/Logs/Stronghold/stronghold.log*`.
- Kokoro/Parakeet spike: a standalone crate with `sherpa-rs = { version = "0.6.8",
  features = ["static"] }`. It loads the installed models from `~/Library/Application
  Support/{Stronghold,orca}/speech-models/` and times `KokoroTts::create` and
  `TransducerRecognizer::transcribe`. It isn't part of this repo.
