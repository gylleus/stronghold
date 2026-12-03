//! A 1:1 voice call with one dwarf: while it is open, what the user says (hands-free, see
//! [`handsfree`], or with the talk hotkey) goes straight into that dwarf's session, and each
//! reply the dwarf finishes is turned into a few spoken sentences by the [narrator] and read in
//! the dwarf's own voice.
//!
//! [`Call`] is the state machine; the app does the I/O it asks for ([`Step`]): typing into the
//! dwarf's terminal, pressing Esc, hanging up, switching, speaking. The dwarf's turns come
//! from [`turns::TurnTail`]. Call control said out loud ("that's all", "stop", "put me through
//! to Quill") is caught by [`phrases`] and never reaches the dwarf.

pub mod handsfree;
pub mod narrator;
pub mod phrases;
pub mod turns;

use std::time::{Duration, Instant};

use self::narrator::{Narrate, NarratorEvent};
use self::phrases::Intent;
use self::turns::TurnEvent;
use super::tts::{SentenceStream, Voice, speakable_sentences};
use crate::model::{Node, NodeId, NodeKind};

/// A narration with no words after this long is replaced by the reply's first sentences.
pub const FALLBACK_AFTER: Duration = Duration::from_secs(5);
/// Sentences of the reply spoken by the fallback.
pub const FALLBACK_SENTENCES: usize = 2;
/// A call with no talking and no dwarf activity for this long hangs up.
pub const IDLE_HANG_UP: Duration = Duration::from_secs(10 * 60);

/// Put before the first thing the user says on a call.
const FRAMING_NOTE: &str = "[Stronghold voice call] {user} is on a 1:1 voice call with you; \
each message starting with 🎙 is what they said, transcribed from speech (expect the odd \
misheard word; ask if something is unclear). A short spoken version of each of your replies is \
read aloud to them, so keep the reply on screen complete and end with at most one clear \
question.";

/// Said in the dwarf's voice when its screen shows a prompt.
pub const NEEDS_OK_LINE: &str = "I need your OK on something. It's on my screen.";
/// Said when a message could not be typed into the dwarf's terminal.
pub const NOT_SENT_LINE: &str = "That didn't reach me. Something on my screen is in the way.";

/// Who is on the line.
#[derive(Debug, Clone, PartialEq)]
pub struct CallInfo {
    pub node: NodeId,
    pub handle: String,
    /// The dwarf's name as the hold shows it.
    pub name: String,
    pub mission: Option<String>,
    pub agent: Option<crate::orca::AgentIdentity>,
    /// The Kokoro voice the dwarf speaks with.
    pub voice: Option<String>,
}

/// What the app should do for the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Type this line into the dwarf's terminal (then [`Call::sent`] with the outcome).
    Send(String),
    /// Stop the dwarf's turn: one Esc.
    Stop,
    HangUp,
    /// Connect to the dwarf named by these (normalized) words instead; see
    /// [`Intent::Connect`] for `sure`. If no dwarf has the name and the words were not `sure`,
    /// the utterance goes to this dwarf ([`Call::say`]).
    Connect {
        name: String,
        sure: bool,
    },
    /// Speak this sentence in the dwarf's voice.
    Speak(String),
}

/// What the call is doing, for the pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    /// The user's turn.
    Ready,
    /// A message is being typed into the dwarf's terminal.
    Sending,
    /// The dwarf is working on a reply.
    Working,
    /// The reply is being put into words.
    Narrating,
    Speaking,
    /// The dwarf's screen shows a prompt that needs the user.
    NeedsOk,
}

#[derive(Debug)]
struct Narration {
    id: u64,
    reply: String,
    since: Instant,
    stream: SentenceStream,
    spoke: bool,
    muted: bool,
}

/// One call's state.
pub struct Call<N> {
    pub info: CallInfo,
    narrator: N,
    framed: bool,
    /// What the user said since the dwarf's last reply.
    said: Vec<String>,
    sending: usize,
    working: bool,
    narration: Option<Narration>,
    needs_ok: bool,
    last_activity: Instant,
    opened: Instant,
}

impl<N: Narrate> Call<N> {
    pub fn new(info: CallInfo, narrator: N, now: Instant) -> Self {
        Self {
            info,
            narrator,
            framed: false,
            said: Vec::new(),
            sending: 0,
            working: false,
            narration: None,
            needs_ok: false,
            last_activity: now,
            opened: now,
        }
    }

    /// When the call opened.
    pub fn opened(&self) -> Instant {
        self.opened
    }

    /// The user said `text` on the call.
    pub fn utterance(&mut self, text: &str, now: Instant) -> Step {
        self.last_activity = now;
        match phrases::on_call(text) {
            Intent::HangUp => Step::HangUp,
            Intent::Stop => {
                self.mute();
                Step::Stop
            }
            Intent::Connect { name, sure } => Step::Connect { name, sure },
            Intent::Say => self.say(text, now),
        }
    }

    /// Sends `text` to the dwarf as said, without looking for call control in it.
    pub fn say(&mut self, text: &str, now: Instant) -> Step {
        self.last_activity = now;
        let text = text.trim();
        self.said.push(text.to_owned());
        self.sending += 1;
        let line = crate::user::fill("🎙 {user}: ") + text;
        if std::mem::replace(&mut self.framed, true) {
            Step::Send(line)
        } else {
            Step::Send(format!("{} {line}", crate::user::fill(FRAMING_NOTE)))
        }
    }

    /// The outcome of a [`Step::Send`].
    pub fn sent(&mut self, result: &Result<(), String>, now: Instant) -> Option<Step> {
        self.sending = self.sending.saturating_sub(1);
        self.last_activity = now;
        match result {
            Ok(()) => {
                self.working = true;
                None
            }
            Err(error) => {
                log::warn!("call: message to {} not sent: {error}", self.info.name);
                self.said.pop();
                Some(Step::Speak(NOT_SENT_LINE.into()))
            }
        }
    }

    /// A turn event of the dwarf on the line.
    pub fn turn(&mut self, event: TurnEvent, now: Instant) {
        self.last_activity = now;
        match event {
            TurnEvent::Started => self.working = true,
            TurnEvent::Aborted => self.working = false,
            TurnEvent::Ended { text } => {
                self.working = false;
                let said = std::mem::take(&mut self.said);
                if text.trim().is_empty() {
                    return;
                }
                let said = (!said.is_empty()).then(|| said.join(" "));
                let message = narrator::request(&self.info.name, said.as_deref(), &text);
                let id = self.narrator.narrate(message);
                self.narration = Some(Narration {
                    id,
                    reply: text,
                    since: now,
                    stream: SentenceStream::new(),
                    spoke: false,
                    muted: false,
                });
            }
        }
    }

    /// Whether the dwarf's screen shows a prompt; returns the announcement when one appears.
    pub fn set_needs_ok(&mut self, needs_ok: bool) -> Option<Step> {
        let appeared = needs_ok && !self.needs_ok;
        self.needs_ok = needs_ok;
        appeared.then(|| Step::Speak(NEEDS_OK_LINE.into()))
    }

    /// The user cut the dwarf off: the rest of the current reply stays silent.
    pub fn mute(&mut self) {
        if let Some(n) = &mut self.narration {
            n.muted = true;
        }
    }

    /// Advances the narration and the idle timer.
    pub fn tick(&mut self, now: Instant) -> Vec<Step> {
        let mut out = Vec::new();
        for event in self.narrator.poll() {
            let Some(n) = self.narration.as_mut() else {
                continue;
            };
            match event {
                NarratorEvent::Text { id, text } if id == n.id => {
                    let sentences = n.stream.push(&text);
                    speak(n, sentences, &mut out);
                }
                NarratorEvent::Done { id } if id == n.id => {
                    let sentences = n.stream.finish();
                    speak(n, sentences, &mut out);
                    self.narration = None;
                }
                NarratorEvent::Failed { id, error } if id == n.id => {
                    log::warn!("call: narrator failed ({error}); reading the reply instead");
                    if let Some(n) = self.narration.take() {
                        fallback(n, &mut out);
                    }
                }
                _ => {}
            }
        }
        if let Some(n) = &self.narration
            && !n.spoke
            && now.saturating_duration_since(n.since) >= FALLBACK_AFTER
        {
            log::warn!("call: narrator too slow; reading the reply instead");
            if let Some(n) = self.narration.take() {
                fallback(n, &mut out);
            }
        }
        if !out.is_empty() {
            self.last_activity = now;
        }
        let busy = self.working || self.sending > 0 || self.narration.is_some();
        if !busy && now.saturating_duration_since(self.last_activity) >= IDLE_HANG_UP {
            out.push(Step::HangUp);
        }
        out
    }

    /// The call's phase; `speaking` is whether the speaker is playing.
    pub fn phase(&self, speaking: bool) -> CallPhase {
        if self.sending > 0 {
            CallPhase::Sending
        } else if speaking {
            CallPhase::Speaking
        } else if self.needs_ok {
            CallPhase::NeedsOk
        } else if self.narration.as_ref().is_some_and(|n| !n.muted) {
            CallPhase::Narrating
        } else if self.working {
            CallPhase::Working
        } else {
            CallPhase::Ready
        }
    }
}

fn speak(n: &mut Narration, sentences: Vec<String>, out: &mut Vec<Step>) {
    if !sentences.is_empty() {
        n.spoke = true;
    }
    if n.muted {
        return;
    }
    out.extend(sentences.into_iter().map(Step::Speak));
}

fn fallback(n: Narration, out: &mut Vec<Step>) {
    if n.muted || n.spoke {
        return;
    }
    out.extend(
        speakable_sentences(&n.reply)
            .into_iter()
            .take(FALLBACK_SENTENCES)
            .map(Step::Speak),
    );
}

/// Whether the user can call `node`: a live Claude or Codex dwarf with a terminal.
pub fn callable(node: &Node) -> bool {
    matches!(
        node.kind,
        NodeKind::Coordinator | NodeKind::Attendant | NodeKind::Worker | NodeKind::Terminal
    ) && node.live
        && node.released_at_ms.is_none()
        && node.terminal_handle.is_some()
        && node.agent.is_some()
}

/// The voice a dwarf speaks with: an English voice picked by a stable hash of its name, never
/// `king_voice`.
pub fn voice_for(name: &str, voices: &[Voice], king_voice: &str) -> Option<String> {
    let choices: Vec<&Voice> = voices
        .iter()
        .filter(|v| v.is_english() && v.name != king_voice)
        .collect();
    if choices.is_empty() {
        return None;
    }
    // FNV-1a: stable across runs and platforms, unlike the std hasher.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let index = usize::try_from(hash % choices.len() as u64).unwrap_or(0);
    Some(choices[index].name.clone())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[derive(Clone, Default)]
    struct FakeNarrator {
        asked: Rc<RefCell<Vec<String>>>,
        events: Rc<RefCell<Vec<NarratorEvent>>>,
    }

    impl Narrate for FakeNarrator {
        fn narrate(&mut self, message: String) -> u64 {
            self.asked.borrow_mut().push(message);
            self.asked.borrow().len() as u64
        }
        fn poll(&mut self) -> Vec<NarratorEvent> {
            std::mem::take(&mut *self.events.borrow_mut())
        }
    }

    impl FakeNarrator {
        fn say(&self, id: u64, text: &str) {
            self.events.borrow_mut().push(NarratorEvent::Text {
                id,
                text: text.into(),
            });
        }
        fn done(&self, id: u64) {
            self.events.borrow_mut().push(NarratorEvent::Done { id });
        }
    }

    fn info() -> CallInfo {
        CallInfo {
            node: NodeId::terminal("t1"),
            handle: "t1".into(),
            name: "Sir Quill".into(),
            mission: None,
            agent: None,
            voice: None,
        }
    }

    fn call() -> (Call<FakeNarrator>, FakeNarrator, Instant) {
        let narrator = FakeNarrator::default();
        let now = Instant::now();
        (Call::new(info(), narrator.clone(), now), narrator, now)
    }

    fn speak(steps: &[Step]) -> Vec<&str> {
        steps
            .iter()
            .filter_map(|s| match s {
                Step::Speak(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_turn_on_the_call() {
        let (mut call, narrator, t0) = call();
        assert_eq!(call.phase(false), CallPhase::Ready);

        // The first message carries the framing note, later ones only the words.
        let Step::Send(first) = call.utterance("Is the build green?", t0) else {
            panic!("sent");
        };
        assert!(first.starts_with("[Stronghold voice call]"));
        assert!(first.ends_with(": Is the build green?"));
        assert!(first.contains("🎙 "));
        assert_eq!(call.phase(false), CallPhase::Sending);
        assert_eq!(call.sent(&Ok(()), t0), None);
        assert_eq!(call.phase(false), CallPhase::Working);
        call.turn(TurnEvent::Started, t0);

        call.turn(
            TurnEvent::Ended {
                text: "Yes. `cargo test` passes (412 tests).".into(),
            },
            t0,
        );
        assert_eq!(call.phase(false), CallPhase::Narrating);
        let asked = narrator.asked.borrow()[0].clone();
        assert!(asked.contains("said: \"Is the build green?\""), "{asked}");
        assert!(asked.ends_with("Sir Quill's reply:\nYes. `cargo test` passes (412 tests)."));

        narrator.say(1, "Yes, it's green. All four hundred");
        assert_eq!(speak(&call.tick(t0)), ["Yes, it's green."]);
        narrator.say(1, " tests pass.");
        narrator.done(1);
        assert_eq!(speak(&call.tick(t0)), ["All four hundred tests pass."]);
        assert_eq!(call.phase(true), CallPhase::Speaking);
        assert_eq!(call.phase(false), CallPhase::Ready);

        let Step::Send(second) = call.utterance("Open the PR.", t0) else {
            panic!("sent");
        };
        assert!(second.starts_with("🎙 ") && second.ends_with(": Open the PR."));
    }

    #[test]
    fn control_phrases_stay_local() {
        let (mut call, _, t0) = call();
        assert_eq!(call.utterance("That's all, thanks.", t0), Step::HangUp);
        assert_eq!(call.utterance("Stop.", t0), Step::Stop);
        assert_eq!(
            call.utterance("Put me through to Captain Sluice.", t0),
            Step::Connect {
                name: "captain sluice".into(),
                sure: true
            }
        );
        assert_eq!(call.phase(false), CallPhase::Ready, "nothing was sent");
        // The framing note still goes with the first real message.
        let Step::Send(first) = call.utterance("Hi.", t0) else {
            panic!("sent");
        };
        assert!(first.starts_with("[Stronghold voice call]"));
    }

    #[test]
    fn slow_or_failed_narration_reads_the_reply() {
        let (mut call, narrator, t0) = call();
        let reply = "The filter drops bundles. I fixed it in `price.rs`. Tests pass. PR next.";
        call.turn(TurnEvent::Ended { text: reply.into() }, t0);
        assert_eq!(call.tick(t0 + FALLBACK_AFTER / 2), []);
        assert_eq!(
            speak(&call.tick(t0 + FALLBACK_AFTER)),
            ["The filter drops bundles.", "I fixed it in price.rs."]
        );
        // The narrator's late words are not spoken on top.
        narrator.say(1, "Late words.");
        narrator.done(1);
        assert_eq!(call.tick(t0 + FALLBACK_AFTER * 2), []);

        call.turn(TurnEvent::Ended { text: reply.into() }, t0);
        narrator.events.borrow_mut().push(NarratorEvent::Failed {
            id: 2,
            error: "exited".into(),
        });
        assert_eq!(speak(&call.tick(t0)).len(), 2);
    }

    #[test]
    fn muting_and_empty_replies() {
        let (mut call, narrator, t0) = call();
        call.turn(TurnEvent::Ended { text: "  ".into() }, t0);
        assert!(narrator.asked.borrow().is_empty(), "nothing to say");

        call.turn(
            TurnEvent::Ended {
                text: "Long answer.".into(),
            },
            t0,
        );
        narrator.say(1, "First. Second");
        assert_eq!(speak(&call.tick(t0)), ["First."]);
        call.mute();
        narrator.say(1, ". Third.");
        narrator.done(1);
        assert_eq!(call.tick(t0), []);
        assert_eq!(call.tick(t0 + FALLBACK_AFTER), [], "muted: no fallback");
    }

    #[test]
    fn a_reply_after_several_utterances_and_one_on_its_own() {
        let (mut call, narrator, t0) = call();
        call.utterance("Fix the filter.", t0);
        call.sent(&Ok(()), t0);
        call.utterance("And add a test.", t0);
        call.sent(&Ok(()), t0);
        call.turn(
            TurnEvent::Ended {
                text: "Done.".into(),
            },
            t0,
        );
        assert!(narrator.asked.borrow()[0].contains("\"Fix the filter. And add a test.\""));
        call.turn(
            TurnEvent::Ended {
                text: "CI passed.".into(),
            },
            t0,
        );
        assert!(narrator.asked.borrow()[1].contains("finished on its own"));
    }

    #[test]
    fn failed_sends_prompts_and_idle_hang_up() {
        let (mut call, narrator, t0) = call();
        call.utterance("Merge it.", t0);
        assert_eq!(
            call.sent(&Err("A prompt appeared. Nothing was sent.".into()), t0),
            Some(Step::Speak(NOT_SENT_LINE.into()))
        );
        call.turn(TurnEvent::Ended { text: "Hm.".into() }, t0);
        assert!(
            narrator.asked.borrow()[0].contains("said nothing new"),
            "an unsent message is not what the dwarf answered"
        );

        assert_eq!(
            call.set_needs_ok(true),
            Some(Step::Speak(NEEDS_OK_LINE.into()))
        );
        assert_eq!(call.set_needs_ok(true), None, "announced once");
        assert_eq!(call.phase(false), CallPhase::NeedsOk);
        assert_eq!(call.set_needs_ok(false), None);

        let t1 = t0 + Duration::from_secs(1);
        call.narration = None;
        assert_eq!(call.tick(t1), []);
        call.turn(TurnEvent::Started, t1);
        assert_eq!(
            call.tick(t1 + IDLE_HANG_UP),
            [],
            "the dwarf is still working"
        );
        call.turn(TurnEvent::Aborted, t1);
        assert_eq!(call.tick(t1 + IDLE_HANG_UP), [Step::HangUp]);
    }

    #[test]
    fn dwarf_voices_are_stable_english_and_never_the_kings() {
        let voices: Vec<Voice> = ["af_heart", "am_adam", "bf_emma", "ef_dora", "bm_george"]
            .iter()
            .enumerate()
            .map(|(i, n)| Voice {
                id: i as i32,
                name: (*n).into(),
            })
            .collect();
        for name in ["Sir Quill", "Captain Sluice", "Brokk Freshtally", "x"] {
            let voice = voice_for(name, &voices, "af_heart").unwrap();
            assert_eq!(voice_for(name, &voices, "af_heart").unwrap(), voice);
            assert!(voice != "af_heart" && voice != "ef_dora", "{voice}");
        }
        assert_eq!(voice_for("x", &voices[..1], "af_heart"), None);
    }
}
