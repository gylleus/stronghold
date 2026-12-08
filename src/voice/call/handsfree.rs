//! Hands-free on a call: what to do with what the [`Listener`](crate::voice::listen::Listener)
//! hears. Speech is transcribed with the shared recognizer, then:
//! - Talking over the dwarf's voice stops it ([`Act::BargeIn`]) as soon as the words so far
//!   show it is the user saying something: two words that are not an acknowledgement, or one
//!   like "stop", "wait", "no" or "actually". "Yeah", "mhm" and "okay" never interrupt.
//! - What the user said goes to the dwarf ([`Act::Say`]) once they pause: [`END_PAUSE`] after
//!   the detector's own half second, or [`LONG_END_PAUSE`] when the words trail off ("and…",
//!   "so the…").
//! - A lone acknowledgement is dropped ([`Act::Ignored`]) unless the dwarf just asked a
//!   question and is waiting for the answer, when "yeah" is the answer.
//!
//! Without echo cancellation, a microphone near speakers hears the dwarf's voice. Those words
//! are told apart by matching them against the lines being spoken ([`Kind::Echo`]); barge-in
//! looks only at the last two seconds of speech, where a voice cutting in is most of what the
//! recognizer hears. Once a call has heard such an echo (speakers, not headphones), speech
//! that overlapped the dwarf's voice is transcribed only from where the user is clear: from
//! just before they cut in, or from when the voice stopped. Speech that overlapped the voice
//! without cutting in or outlasting it was the echo, perhaps with a "yeah", and is dropped.
//! Words of the dwarf's line left at the start or end are trimmed, and when the recognizer
//! followed the dwarf's voice instead of the user's (a short "No." under a long sentence), the
//! words of the window that cut in are used instead.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::phrases::normalize;
use crate::voice::audio_in::TARGET_RATE;
use crate::voice::dictation::Recognize;
use crate::voice::listen::{Heard, MIN_SPEECH, PARTIAL_WINDOW, SEGMENT_SILENCE};
use crate::voice::stt::SttError;

/// Quiet after the detector closed the last stretch of speech before the utterance is final.
pub const END_PAUSE: Duration = Duration::from_millis(600);
/// The same when the words so far trail off.
pub const LONG_END_PAUSE: Duration = Duration::from_millis(1_800);
/// The dwarf's voice can still be in the microphone this long after the speaker stops.
pub const ECHO_TAIL: Duration = Duration::from_millis(1_500);
/// On speakers, speech that cut in is transcribed from this long before the cut-in at most:
/// the window that showed it, plus the time it took to transcribe…
const BEFORE_CUT_IN: Duration = PARTIAL_WINDOW.saturating_add(Duration::from_millis(300));
/// …and from this long before the end of the last window that was only the echo at least
/// (the user may have started a moment before their words showed).
const BEFORE_LAST_ECHO: Duration = Duration::from_millis(300);
/// On speakers, speech that outlasted the dwarf's voice is transcribed from this long after
/// the voice stopped (the room's echo dies down).
const AFTER_VOICE: Duration = Duration::from_millis(100);

/// The call as hands-free needs it this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moment {
    /// The dwarf's voice is playing.
    pub speaking: bool,
    /// A reply is being put into words (not playing yet).
    pub narrating: bool,
    /// The dwarf is waiting for the user.
    pub ready: bool,
}

/// What the app should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// The user is talking over the dwarf: stop its voice and the rest of that reply.
    BargeIn,
    /// The user said this.
    Say(String),
    /// Heard and dropped (an acknowledgement or a stray sound), for the pill and the log.
    Ignored(String),
    /// The speech model is not on disk, so nothing can be heard: offer its download.
    NoModel,
}

/// What a transcript is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// No words, or only "um" and "the".
    Nothing,
    /// Only words of what the dwarf is saying.
    Echo,
    /// Only "yeah", "mhm", "okay", "got it"…
    Backchannel,
    Speech,
}

/// Sounds that carry nothing.
const FILLER: &[&str] = &[
    "um", "umm", "uh", "uhh", "er", "erm", "eh", "hm", "hmm", "mm",
];

/// Acknowledgements: on their own they neither interrupt nor get sent.
const BACKCHANNEL: &[&str] = &[
    "yeah",
    "yes",
    "yep",
    "yup",
    "ya",
    "yah",
    "mhm",
    "mmhmm",
    "uhhuh",
    "huh",
    "okay",
    "ok",
    "okey",
    "k",
    "right",
    "sure",
    "cool",
    "nice",
    "great",
    "good",
    "alright",
    "all",
    "gotcha",
    "got",
    "see",
    "oh",
    "ah",
    "aha",
    "wow",
    "true",
    "exactly",
    "indeed",
    "perfect",
    "awesome",
    "interesting",
    "totally",
    "makes",
    "sense",
    "sounds",
    "fair",
    "enough",
    "thanks",
    "thank",
    "fine",
    "lovely",
    "sweet",
    "neat",
    "really",
    "absolutely",
    "definitely",
    "ha",
    "haha",
];

/// Words that say nothing on their own.
const FUNCTION: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "so", "to", "of", "in", "on", "at", "it", "its", "is",
    "are", "was", "be", "i", "im", "you", "we", "they", "he", "she", "that", "this", "there",
    "just", "like", "well", "then", "now", "me", "my", "for", "with",
];

/// One of these interrupts on its own.
const INTERJECTIONS: &[&str] = &[
    "stop", "wait", "no", "nope", "hold", "pause", "quiet", "shush", "cancel", "actually",
];

/// An utterance ending on one of these is probably not finished.
const TRAILING: &[&str] = &[
    "and", "but", "so", "or", "because", "cause", "then", "the", "a", "an", "to", "of", "with",
    "for", "if", "that", "which", "um", "uh", "umm", "like", "maybe", "also", "plus", "into",
    "from", "about", "is", "are", "was", "should", "could", "would", "will", "can", "i", "we",
    "my", "your", "our",
];

/// Lowercase words; hyphens join ("mm-hmm" → "mmhmm", "uh-huh" → "uhhuh").
fn norm(text: &str) -> String {
    normalize(&text.replace('-', ""))
}

fn words(text: &str) -> Vec<String> {
    norm(text)
        .split(' ')
        .filter(|w| !w.is_empty() && !FILLER.contains(w))
        .map(str::to_owned)
        .collect()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = if ca == *cb {
                prev
            } else {
                1 + prev.min(cur).min(row[j])
            };
            prev = cur;
        }
    }
    row[b.len()]
}

/// Whether `word` is (close to) one of `echo`: the recognizer hears a voice from the speakers
/// a little differently, and cuts the last word of the speech so far.
fn in_echo(echo: &[String], word: &str) -> bool {
    echo.iter().any(|e| {
        e == word
            || (word.len() >= 3 && e.len() >= 4 && e.starts_with(word))
            || (word.len() >= 4 && e.len() >= 4 && word.starts_with(e.as_str()))
            || (word.len() >= 5 && edit_distance(e, word) <= 1)
    })
}

/// What `text` is, given the words of the dwarf's lines that may be echoing.
pub fn classify(text: &str, echo: &[String]) -> Kind {
    let words = words(text);
    if words.is_empty() {
        return Kind::Nothing;
    }
    let novel: Vec<&String> = words.iter().filter(|w| !in_echo(echo, w)).collect();
    if novel.is_empty() {
        return Kind::Echo;
    }
    let quiet = |w: &&String| BACKCHANNEL.contains(&w.as_str()) || FUNCTION.contains(&w.as_str());
    if novel.iter().all(quiet) {
        if novel.iter().any(|w| BACKCHANNEL.contains(&w.as_str())) {
            Kind::Backchannel
        } else {
            Kind::Nothing
        }
    } else {
        Kind::Speech
    }
}

/// Whether the words so far are the user talking over the dwarf. `partial` speech may end in a
/// cut-off word, which does not count unless it is an interjection.
pub fn barges_in(text: &str, echo: &[String], partial: bool) -> bool {
    let mut words = words(text);
    if partial
        && words
            .last()
            .is_some_and(|w| !INTERJECTIONS.contains(&w.as_str()))
    {
        words.pop();
    }
    let said: Vec<&String> = words
        .iter()
        .filter(|w| !in_echo(echo, w) && !BACKCHANNEL.contains(&w.as_str()))
        .collect();
    said.iter().any(|w| INTERJECTIONS.contains(&w.as_str()))
        || said
            .iter()
            .filter(|w| !FUNCTION.contains(&w.as_str()))
            .count()
            >= 2
}

/// `text` without a run of two or more words of the dwarf's line at its start or end.
pub fn strip_echo(text: &str, echo: &[String]) -> String {
    let raw: Vec<&str> = text.split_whitespace().collect();
    let is_echo = |w: &&str| {
        let n = norm(w);
        !n.is_empty() && in_echo(echo, &n)
    };
    let lead = raw.iter().take_while(|w| is_echo(w)).count();
    let start = if lead >= 2 { lead } else { 0 };
    let rest = &raw[start..];
    let trail = rest.iter().rev().take_while(|w| is_echo(w)).count();
    let end = if trail >= 2 {
        rest.len() - trail
    } else {
        rest.len()
    };
    rest[..end].join(" ")
}

/// The words of a window that cut in: without the dwarf's line at its edges or a cut-off last
/// word.
fn cut_in_words(window: &str, echo: &[String]) -> String {
    let text = strip_echo(window, echo);
    let mut raw: Vec<&str> = text.split_whitespace().collect();
    if raw
        .last()
        .is_some_and(|w| !INTERJECTIONS.contains(&norm(w).as_str()))
    {
        raw.pop();
    }
    raw.join(" ")
}

/// Whether `text` has any of the words the user cut in with.
fn said_any(text: &str, cut_in: &str, echo: &[String]) -> bool {
    let said = words(text);
    words(cut_in)
        .iter()
        .filter(|w| !in_echo(echo, w) && !BACKCHANNEL.contains(&w.as_str()))
        .any(|w| said.contains(w))
}

/// Whether `text` trails off, so the user probably has more to say.
pub fn trails_off(text: &str) -> bool {
    let text = text.trim_end();
    if text.ends_with([',', '-', '…']) || text.ends_with("...") {
        return true;
    }
    norm(text)
        .rsplit(' ')
        .next()
        .is_some_and(|w| TRAILING.contains(&w))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    /// A window of speech that ended at this time.
    Partial(Instant),
    Segment,
}

/// What the user is saying now.
#[derive(Debug)]
struct Utterance {
    texts: Vec<String>,
    /// Stretches sent to the recognizer and not answered yet.
    waiting: usize,
    /// When the speech last stopped (`None` while it goes on).
    stopped: Option<Instant>,
    started: Instant,
    /// It began while the dwarf's voice could be in the microphone.
    over_echo: bool,
    /// It already stopped the dwarf.
    barged: bool,
    /// When it stopped the dwarf.
    barged_at: Option<Instant>,
    /// The words of the window that stopped the dwarf, without its echo and cut-off end.
    cut_in: Option<String>,
    /// The end of the last window of it that was only the dwarf's echo.
    echo_until: Option<Instant>,
    /// Stretches of speech over the dwarf's voice, with when each began, kept until the
    /// speech ends shows which part of them is the user ([`HandsFree::release`]).
    held: Vec<(Instant, Vec<f32>)>,
    /// Only what the user said after the dwarf's voice stopped was transcribed: it holds no
    /// echo, and it answers whatever the dwarf asked.
    after_voice: bool,
}

/// The hands-free machine for one call.
pub struct HandsFree<R> {
    stt: R,
    /// Requests to the recognizer in order, with the utterance generation they belong to.
    jobs: VecDeque<(Job, u64)>,
    generation: u64,
    partial_out: bool,
    hearing: bool,
    utterance: Option<Utterance>,
    /// Words of the dwarf's lines that may be in the microphone, until `echo_until`.
    echo: Vec<String>,
    echo_until: Option<Instant>,
    /// When the dwarf's voice last stopped.
    voice_stopped: Option<Instant>,
    was_speaking: bool,
    /// The dwarf's last line asked something.
    question: bool,
    /// This call heard the dwarf's voice through the microphone (speakers, not headphones).
    echo_heard: bool,
}

impl<R: Recognize> HandsFree<R> {
    pub fn new(stt: R) -> Self {
        Self {
            stt,
            jobs: VecDeque::new(),
            generation: 0,
            partial_out: false,
            hearing: false,
            utterance: None,
            echo: Vec::new(),
            echo_until: None,
            voice_stopped: None,
            was_speaking: false,
            question: false,
            echo_heard: false,
        }
    }

    /// The user is speaking, or what they said is not final yet.
    pub fn hearing(&self) -> bool {
        self.hearing || self.utterance.is_some()
    }

    /// [`hearing`](Self::hearing), unless it is likely only the dwarf's voice from the
    /// speakers (for the pill).
    pub fn hearing_user(&self, now: Instant) -> bool {
        let echo_only = self.echo_heard
            && self.echo_live(now)
            && self.utterance.as_ref().is_some_and(|u| !u.barged);
        self.hearing() && !echo_only
    }

    /// The call heard the dwarf's own voice in the microphone.
    pub fn echo_heard(&self) -> bool {
        self.echo_heard
    }

    /// The dwarf is about to say `text`.
    pub fn spoke(&mut self, text: &str, now: Instant) {
        self.echo.extend(words(text));
        self.echo_until = Some(now + ECHO_TAIL);
        self.question = text.trim_end().ends_with('?');
    }

    /// Drops what is being said (push-to-talk took the microphone).
    pub fn reset(&mut self) {
        self.generation += 1;
        self.utterance = None;
        self.hearing = false;
    }

    /// Whether the listener should hand out the speech so far: the user is talking over the
    /// dwarf's voice and has not stopped it yet.
    pub fn wants_partials(&self, moment: &Moment) -> bool {
        moment.speaking && self.hearing && self.utterance.as_ref().is_some_and(|u| !u.barged)
    }

    fn update_echo(&mut self, moment: &Moment, now: Instant) {
        if moment.speaking {
            self.echo_until = Some(now + ECHO_TAIL);
        } else if self.was_speaking {
            self.voice_stopped = Some(now);
        }
        self.was_speaking = moment.speaking;
        let needed = self.utterance.as_ref().is_some_and(|u| u.over_echo);
        if !needed && self.echo_until.is_some_and(|until| now >= until) {
            self.echo.clear();
            self.echo_until = None;
        }
    }

    fn echo_live(&self, now: Instant) -> bool {
        self.echo_until.is_some_and(|until| now < until)
    }

    /// Feeds one event from the listener (not [`Heard::Failed`], which is the app's).
    pub fn heard(&mut self, heard: Heard, moment: &Moment, now: Instant) {
        self.update_echo(moment, now);
        let over_echo = self.echo_live(now);
        let new = |now| Utterance {
            texts: Vec::new(),
            waiting: 0,
            stopped: None,
            started: now,
            over_echo,
            barged: false,
            barged_at: None,
            cut_in: None,
            echo_until: None,
            held: Vec::new(),
            after_voice: false,
        };
        match heard {
            Heard::Start => {
                self.hearing = true;
                let u = self.utterance.get_or_insert_with(|| new(now));
                u.stopped = None;
                u.over_echo |= over_echo;
            }
            Heard::Partial(samples) => {
                if self.wants_partials(moment) && !self.partial_out {
                    self.stt.submit(samples);
                    self.jobs.push_back((Job::Partial(now), self.generation));
                    self.partial_out = true;
                }
            }
            Heard::Segment(samples) => {
                let u = self.utterance.get_or_insert_with(|| new(now));
                if u.over_echo {
                    let length =
                        Duration::from_secs_f64(samples.len() as f64 / f64::from(TARGET_RATE));
                    let began = now
                        .checked_sub(SEGMENT_SILENCE + length)
                        .unwrap_or(u.started);
                    u.held.push((began, samples));
                } else {
                    u.waiting += 1;
                    self.stt.submit(samples);
                    self.jobs.push_back((Job::Segment, self.generation));
                }
            }
            Heard::End => {
                self.hearing = false;
                if let Some(mut u) = self.utterance.take() {
                    u.stopped = Some(now);
                    self.release(&mut u, moment);
                    self.utterance = Some(u);
                }
            }
            Heard::Failed(_) => {}
        }
    }

    /// The speech is over: sends the held stretches to the recognizer, from where the user is
    /// clear of the dwarf's voice (all of them on headphones).
    fn release(&mut self, u: &mut Utterance, moment: &Moment) {
        let held = std::mem::take(&mut u.held);
        if held.is_empty() {
            return;
        }
        let from = if !self.echo_heard {
            None
        } else if let Some(at) = u.barged_at {
            let window = at.checked_sub(BEFORE_CUT_IN).unwrap_or(at);
            let echo = u.echo_until.and_then(|e| e.checked_sub(BEFORE_LAST_ECHO));
            Some(echo.map_or(window, |e| e.max(window)))
        } else if let Some(stopped) = self.voice_stopped.filter(|s| *s > u.started)
            && !moment.speaking
        {
            u.after_voice = true;
            Some(stopped + AFTER_VOICE)
        } else {
            log::debug!("hands-free: speech under the dwarf's voice dropped as its echo");
            return;
        };
        let min = (MIN_SPEECH.as_secs_f64() * f64::from(TARGET_RATE)) as usize;
        for (began, samples) in held {
            let skip = from.map_or(0, |from| {
                let secs = from.saturating_duration_since(began).as_secs_f64();
                ((secs * f64::from(TARGET_RATE)) as usize).min(samples.len())
            });
            log::debug!(
                "hands-free: {:.1} s of speech under the voice, {:.1} s kept",
                samples.len() as f32 / TARGET_RATE as f32,
                (samples.len() - skip) as f32 / TARGET_RATE as f32
            );
            if samples.len() - skip < min {
                continue;
            }
            u.waiting += 1;
            self.stt.submit(samples[skip..].to_vec());
            self.jobs.push_back((Job::Segment, self.generation));
        }
    }

    /// Collects transcripts and finishes utterances. Call every frame.
    pub fn tick(&mut self, moment: &Moment, now: Instant) -> Vec<Act> {
        self.update_echo(moment, now);
        let mut acts = Vec::new();
        while let Some(result) = self.stt.poll() {
            let Some((job, generation)) = self.jobs.pop_front() else {
                continue;
            };
            let partial = match job {
                Job::Partial(ended) => Some(ended),
                Job::Segment => None,
            };
            if partial.is_some() {
                self.partial_out = false;
            }
            let current = generation == self.generation;
            let text = match result {
                Ok(t) => t.text,
                Err(SttError::ModelMissing) => {
                    if !acts.contains(&Act::NoModel) {
                        acts.push(Act::NoModel);
                    }
                    String::new()
                }
                Err(e) => {
                    log::warn!("hands-free: transcription failed: {e}");
                    String::new()
                }
            };
            let Some(u) = self.utterance.as_mut().filter(|_| current) else {
                continue;
            };
            if job == Job::Segment {
                u.waiting = u.waiting.saturating_sub(1);
                if !text.trim().is_empty() {
                    u.texts.push(text.trim().to_owned());
                }
            }
            if !moment.speaking || u.barged {
                continue;
            }
            match (classify(&text, &self.echo), partial) {
                // Only a window heard while the voice plays proves the microphone hears it: a
                // whole stretch may be the user repeating the dwarf's words.
                (Kind::Echo, Some(ended)) => {
                    self.echo_heard = true;
                    u.echo_until = Some(u.echo_until.map_or(ended, |e| e.max(ended)));
                }
                (Kind::Echo, None) => {}
                _ if barges_in(&text, &self.echo, partial.is_some()) => {
                    u.barged = true;
                    u.barged_at = Some(now);
                    u.cut_in = Some(cut_in_words(&text, &self.echo));
                    acts.push(Act::BargeIn);
                }
                _ => {}
            }
        }
        self.finish(moment, now, &mut acts);
        acts
    }

    /// Ends the utterance once the user has paused long enough and every stretch of it is
    /// transcribed.
    fn finish(&mut self, moment: &Moment, now: Instant, acts: &mut Vec<Act>) {
        let Some(u) = &self.utterance else {
            return;
        };
        let Some(stopped) = u.stopped else {
            return;
        };
        if self.hearing || u.waiting > 0 {
            return;
        }
        let text = u.texts.join(" ");
        let pause = if trails_off(&text) {
            LONG_END_PAUSE
        } else {
            END_PAUSE
        };
        if now.saturating_duration_since(stopped) < pause {
            return;
        }
        let Some(u) = self.utterance.take() else {
            return;
        };
        // The echo matters only where the microphone heard the speakers.
        let echoed = u.over_echo && self.echo_heard && !u.after_voice;
        let echo: &[String] = if echoed { &self.echo } else { &[] };
        let mut text = if echoed {
            strip_echo(&text, echo)
        } else {
            text
        };
        if echoed && let Some(cut_in) = u.cut_in.filter(|c| !said_any(&text, c, echo)) {
            log::debug!("hands-free: the recognizer followed the echo; using the cut-in words");
            text = cut_in;
        }
        match classify(&text, echo) {
            Kind::Nothing => {
                if !text.is_empty() {
                    log::debug!("hands-free: nothing in {text:?}");
                }
            }
            Kind::Echo => {}
            Kind::Backchannel => {
                // "Yeah" answers a question the user heard, not one still being asked.
                let after_question = !u.over_echo
                    || u.after_voice
                    || self
                        .voice_stopped
                        .is_some_and(|s| u.started + Duration::from_millis(700) >= s);
                if moment.ready && !moment.speaking && self.question && after_question {
                    self.question = false;
                    acts.push(Act::Say(text));
                } else {
                    acts.push(Act::Ignored(text));
                }
            }
            Kind::Speech => {
                if !u.barged && (moment.speaking || moment.narrating) {
                    acts.push(Act::BargeIn);
                }
                self.question = false;
                acts.push(Act::Say(text));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::voice::stt::Transcript;

    /// Answers each submission with the next text the test releases (`None`: no model).
    #[derive(Clone, Default)]
    struct Stt {
        /// Seconds of audio in each submission.
        submitted: Rc<RefCell<Vec<f32>>>,
        ready: Rc<RefCell<VecDeque<Option<String>>>>,
    }

    impl Stt {
        fn answer(&self, text: &str) {
            self.ready.borrow_mut().push_back(Some(text.into()));
        }
        fn model_missing(&self) {
            self.ready.borrow_mut().push_back(None);
        }
        fn submitted(&self) -> usize {
            self.submitted.borrow().len()
        }
        fn last_secs(&self) -> f32 {
            self.submitted.borrow().last().copied().unwrap_or(0.0)
        }
    }

    impl Recognize for Stt {
        fn model_available(&self) -> bool {
            true
        }
        fn warm(&mut self) {}
        fn submit(&mut self, samples: Vec<f32>) {
            self.submitted
                .borrow_mut()
                .push(samples.len() as f32 / 16_000.0);
        }
        fn poll(&mut self) -> Option<Result<Transcript, SttError>> {
            let Some(text) = self.ready.borrow_mut().pop_front()? else {
                return Some(Err(SttError::ModelMissing));
            };
            Some(Ok(Transcript {
                text,
                audio: Duration::from_secs(1),
                took: Duration::from_millis(10),
                load: None,
            }))
        }
    }

    const READY: Moment = Moment {
        speaking: false,
        narrating: false,
        ready: true,
    };
    const WORKING: Moment = Moment {
        speaking: false,
        narrating: false,
        ready: false,
    };
    const SPEAKING: Moment = Moment {
        speaking: true,
        narrating: false,
        ready: false,
    };
    const NARRATING: Moment = Moment {
        speaking: false,
        narrating: true,
        ready: false,
    };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn machine() -> (HandsFree<Stt>, Stt) {
        let stt = Stt::default();
        (HandsFree::new(stt.clone()), stt)
    }

    /// One stretch of speech heard at `at`, transcribed as `text`.
    fn say(h: &mut HandsFree<Stt>, stt: &Stt, moment: &Moment, at: Instant, text: &str) {
        h.heard(Heard::Start, moment, at);
        h.heard(Heard::Segment(vec![0.1; 16_000]), moment, at);
        h.heard(Heard::End, moment, at);
        stt.answer(text);
    }

    fn echo(text: &str) -> Vec<String> {
        words(text)
    }

    /// Without the speech model nothing can be heard: say so once, so the app offers it.
    #[test]
    fn a_missing_speech_model_is_reported_once() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.heard(Heard::Start, &READY, t);
        h.heard(Heard::Segment(vec![0.1; 16_000]), &READY, t);
        h.heard(Heard::Segment(vec![0.1; 16_000]), &READY, t);
        h.heard(Heard::End, &READY, t);
        assert_eq!(stt.submitted(), 2);
        stt.model_missing();
        stt.model_missing();
        assert_eq!(h.tick(&READY, t + ms(3000)), vec![Act::NoModel]);
        assert_eq!(h.tick(&READY, t + ms(4000)), vec![], "nothing is sent");
    }

    #[test]
    fn what_the_user_says_goes_out_after_a_pause() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        say(&mut h, &stt, &READY, t, "Fix the flaky test.");
        assert!(h.hearing());
        assert_eq!(h.tick(&READY, t + ms(100)), []);
        assert_eq!(
            h.tick(&READY, t + END_PAUSE),
            [Act::Say("Fix the flaky test.".into())]
        );
        assert!(!h.hearing());
        assert_eq!(h.tick(&READY, t + ms(5_000)), []);
    }

    #[test]
    fn trailing_words_wait_longer_and_more_speech_joins_in() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        say(&mut h, &stt, &WORKING, t, "Let's fix the test and");
        assert_eq!(h.tick(&WORKING, t + END_PAUSE), [], "it trails off");
        let t2 = t + ms(1_000);
        say(&mut h, &stt, &WORKING, t2, "rerun it.");
        assert_eq!(h.tick(&WORKING, t2 + ms(100)), []);
        assert_eq!(
            h.tick(&WORKING, t2 + END_PAUSE),
            [Act::Say("Let's fix the test and rerun it.".into())]
        );

        let t3 = t2 + ms(5_000);
        say(&mut h, &stt, &WORKING, t3, "Deploy it to");
        assert_eq!(h.tick(&WORKING, t3 + LONG_END_PAUSE - ms(1)), []);
        assert_eq!(
            h.tick(&WORKING, t3 + LONG_END_PAUSE),
            [Act::Say("Deploy it to".into())],
            "it goes out in the end"
        );
    }

    #[test]
    fn acknowledgements_are_dropped_unless_they_answer_a_question() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        say(&mut h, &stt, &WORKING, t, "Yeah.");
        assert_eq!(
            h.tick(&WORKING, t + END_PAUSE),
            [Act::Ignored("Yeah.".into())]
        );
        say(&mut h, &stt, &READY, t, "Okay, got it.");
        assert_eq!(
            h.tick(&READY, t + END_PAUSE),
            [Act::Ignored("Okay, got it.".into())],
            "nothing was asked"
        );
        say(&mut h, &stt, &READY, t, "Um.");
        assert_eq!(h.tick(&READY, t + END_PAUSE), [], "\"um\" waits for more");
        assert_eq!(
            h.tick(&READY, t + LONG_END_PAUSE),
            [],
            "and is then dropped quietly"
        );
        say(&mut h, &stt, &READY, t, "No.");
        assert_eq!(h.tick(&READY, t + END_PAUSE), [Act::Say("No.".into())]);

        // The dwarf asks; "yeah" right after it is the answer.
        let t = t + ms(10_000);
        h.spoke("Tests pass. Should I push the branch?", t);
        h.tick(&SPEAKING, t + ms(100));
        let done = t + ms(3_000);
        h.tick(&READY, done);
        say(&mut h, &stt, &READY, done + ms(300), "Yeah.");
        assert_eq!(
            h.tick(&READY, done + ms(300) + END_PAUSE),
            [Act::Say("Yeah.".into())]
        );
        // The question was answered.
        say(&mut h, &stt, &READY, done + ms(3_000), "Yeah.");
        assert_eq!(
            h.tick(&READY, done + ms(3_000) + END_PAUSE),
            [Act::Ignored("Yeah.".into())]
        );
    }

    #[test]
    fn a_yeah_during_the_question_is_not_the_answer() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.spoke(
            "I looked at the logs and found two failures. Should I fix both?",
            t,
        );
        h.tick(&SPEAKING, t);
        say(&mut h, &stt, &SPEAKING, t + ms(500), "Mhm.");
        h.tick(&SPEAKING, t + ms(600));
        let done = t + ms(4_000);
        assert_eq!(h.tick(&READY, done), [Act::Ignored("Mhm.".into())]);
    }

    #[test]
    fn talking_over_the_dwarf_stops_it_on_the_words_so_far() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.spoke("I fixed the failing tests and pushed the branch.", t);
        h.tick(&SPEAKING, t);
        h.heard(Heard::Start, &SPEAKING, t + ms(500));
        assert!(h.wants_partials(&SPEAKING));
        h.heard(Heard::Partial(vec![0.1; 8_000]), &SPEAKING, t + ms(900));
        h.heard(Heard::Partial(vec![0.1; 9_000]), &SPEAKING, t + ms(950));
        assert_eq!(stt.submitted(), 1, "one partial at a time");
        stt.answer("Wait, use");
        assert_eq!(h.tick(&SPEAKING, t + ms(1_000)), [Act::BargeIn]);
        assert!(!h.wants_partials(&SPEAKING), "it already stopped the dwarf");
        h.heard(Heard::Segment(vec![0.1; 30_000]), &WORKING, t + ms(2_400));
        h.heard(Heard::End, &WORKING, t + ms(2_400));
        stt.answer("Wait, use main instead.");
        assert_eq!(
            h.tick(&READY, t + ms(2_400) + END_PAUSE),
            [Act::Say("Wait, use main instead.".into())],
            "no second barge-in"
        );
    }

    #[test]
    fn acknowledgements_and_the_dwarfs_own_voice_never_interrupt() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        let line = "I fixed the failing tests and pushed the branch.";
        h.spoke(line, t);
        h.tick(&SPEAKING, t);
        h.heard(Heard::Start, &SPEAKING, t);
        for (i, partial) in [
            "mhm yeah",
            "I fixed the faili",
            "I fix the failing test and pu",
        ]
        .iter()
        .enumerate()
        {
            let at = t + ms(400 * (i as u64 + 1));
            h.heard(Heard::Partial(vec![0.1; 8_000]), &SPEAKING, at);
            stt.answer(partial);
            assert_eq!(h.tick(&SPEAKING, at), [], "{partial}");
        }
        assert!(h.echo_heard(), "the microphone hears the speakers");
        h.heard(Heard::Segment(vec![0.1; 40_000]), &SPEAKING, t + ms(2_500));
        h.heard(Heard::End, &SPEAKING, t + ms(2_500));
        assert_eq!(h.tick(&SPEAKING, t + ms(2_500) + END_PAUSE), []);
        assert_eq!(
            stt.submitted(),
            3,
            "speech under the voice that neither cut in nor outlasted it is its echo"
        );
        assert!(!h.hearing());
    }

    #[test]
    fn with_speakers_an_answer_right_after_the_question_is_heard_clear() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.spoke("CI passed. Should I open the pull request?", t);
        h.tick(&SPEAKING, t);
        h.heard(Heard::Start, &SPEAKING, t + ms(100));
        h.heard(Heard::Partial(vec![0.1; 8_000]), &SPEAKING, t + ms(500));
        stt.answer("CI passed. Should");
        assert_eq!(h.tick(&SPEAKING, t + ms(500)), []);
        // The voice stops at 3 s; the user answers at once, with no pause the detector sees.
        h.tick(&READY, t + ms(3_000));
        let end = t + ms(4_600);
        h.heard(Heard::Segment(vec![0.1; 16_000 * 4]), &READY, end);
        h.heard(Heard::End, &READY, end);
        assert_eq!(stt.submitted(), 2);
        let clear = stt.last_secs();
        assert!(
            (clear - 1.0).abs() < 0.05,
            "only after the voice: {clear:.2} s"
        );
        stt.answer("Yes, open it.");
        assert_eq!(
            h.tick(&READY, end + END_PAUSE),
            [Act::Say("Yes, open it.".into())]
        );
    }

    #[test]
    fn with_speakers_the_dwarfs_words_are_trimmed_from_the_users() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.spoke("I fixed the failing tests and pushed the branch.", t);
        h.tick(&SPEAKING, t);
        h.heard(Heard::Start, &SPEAKING, t);
        h.heard(Heard::Partial(vec![0.1; 8_000]), &SPEAKING, t + ms(400));
        stt.answer("I fixed the");
        assert_eq!(h.tick(&SPEAKING, t + ms(400)), []);
        h.heard(Heard::Partial(vec![0.1; 8_000]), &SPEAKING, t + ms(800));
        stt.answer("I fixed the failing no stop that");
        assert_eq!(h.tick(&SPEAKING, t + ms(800)), [Act::BargeIn]);
        h.heard(
            Heard::Segment(vec![0.1; 16_000 * 6]),
            &WORKING,
            t + ms(3_000),
        );
        h.heard(Heard::End, &WORKING, t + ms(3_000));
        // Six seconds of speech that began at t - 3.5 s. The window ending at t + 0.4 s was
        // only the echo, so the user is heard from t + 0.1 s.
        let clear = stt.last_secs();
        assert!(
            (clear - 2.4).abs() < 0.05,
            "from just before the last echo-only window ended: {clear:.2} s"
        );
        stt.answer("I fixed the failing no, stop, revert that push.");
        assert_eq!(
            h.tick(&WORKING, t + ms(3_000) + END_PAUSE),
            [Act::Say("no, stop, revert that push.".into())]
        );
    }

    #[test]
    fn when_the_recognizer_follows_the_echo_the_cut_in_words_count() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.spoke(
            "I fixed the failing tests in the checkout flow and pushed the branch.",
            t,
        );
        h.tick(&SPEAKING, t);
        h.heard(Heard::Start, &SPEAKING, t);
        h.heard(Heard::Partial(vec![0.1; 8_000]), &SPEAKING, t + ms(400));
        stt.answer("I fixed the failing");
        h.tick(&SPEAKING, t + ms(400));
        h.heard(Heard::Partial(vec![0.1; 8_000]), &SPEAKING, t + ms(800));
        stt.answer("checkout flow. No.");
        assert_eq!(h.tick(&SPEAKING, t + ms(800)), [Act::BargeIn]);
        h.heard(Heard::Segment(vec![0.1; 40_000]), &WORKING, t + ms(2_000));
        h.heard(Heard::End, &WORKING, t + ms(2_000));
        stt.answer("the checkout and put it");
        assert_eq!(
            h.tick(&WORKING, t + ms(2_000) + END_PAUSE),
            [Act::Say("No.".into())]
        );
    }

    #[test]
    fn on_headphones_the_dwarfs_words_can_be_the_users() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.spoke("Should I open the pull request?", t);
        h.tick(&SPEAKING, t);
        say(
            &mut h,
            &stt,
            &SPEAKING,
            t + ms(500),
            "Open the pull request.",
        );
        assert_eq!(
            h.tick(&SPEAKING, t + ms(500) + END_PAUSE),
            [Act::BargeIn, Act::Say("Open the pull request.".into())]
        );
        assert!(!h.echo_heard());
    }

    #[test]
    fn speech_over_a_reply_in_the_making_cancels_it() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        say(
            &mut h,
            &stt,
            &NARRATING,
            t,
            "Actually, check the logs first.",
        );
        assert_eq!(
            h.tick(&NARRATING, t + END_PAUSE),
            [
                Act::BargeIn,
                Act::Say("Actually, check the logs first.".into())
            ]
        );
        say(&mut h, &stt, &NARRATING, t, "Okay.");
        assert_eq!(
            h.tick(&NARRATING, t + END_PAUSE),
            [Act::Ignored("Okay.".into())],
            "an acknowledgement lets the reply come"
        );
    }

    #[test]
    fn reset_drops_the_utterance_and_its_late_transcripts() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        say(&mut h, &stt, &READY, t, "half a thought");
        h.reset();
        assert!(!h.hearing());
        assert_eq!(h.tick(&READY, t + ms(5_000)), []);
        say(&mut h, &stt, &READY, t + ms(6_000), "Run the build.");
        assert_eq!(
            h.tick(&READY, t + ms(6_000) + END_PAUSE),
            [Act::Say("Run the build.".into())]
        );
    }

    #[test]
    fn the_echo_is_forgotten_after_the_voice_stops() {
        let (mut h, stt) = machine();
        let t = Instant::now();
        h.spoke("Deploy the staging branch?", t);
        h.tick(&SPEAKING, t);
        h.tick(&READY, t + ms(2_000));
        let later = t + ms(2_000) + ECHO_TAIL;
        h.tick(&READY, later);
        say(&mut h, &stt, &READY, later, "Deploy the staging branch.");
        assert_eq!(
            h.tick(&READY, later + END_PAUSE),
            [Act::Say("Deploy the staging branch.".into())],
            "the user may repeat the dwarf's words once it is quiet"
        );
    }

    #[test]
    fn kinds_of_transcripts() {
        let line = echo("I fixed the failing tests and pushed the branch.");
        assert_eq!(classify("", &[]), Kind::Nothing);
        assert_eq!(classify("Um, uh.", &[]), Kind::Nothing);
        assert_eq!(classify("The.", &[]), Kind::Nothing);
        assert_eq!(classify("Yeah, okay, thank you.", &[]), Kind::Backchannel);
        assert_eq!(classify("Mm-hmm.", &[]), Kind::Backchannel);
        assert_eq!(classify("Got it, makes sense.", &[]), Kind::Backchannel);
        assert_eq!(classify("No.", &[]), Kind::Speech);
        assert_eq!(classify("Push it.", &[]), Kind::Speech);
        assert_eq!(classify("I fix the failing test", &line), Kind::Echo);
        assert_eq!(classify("pushed the brunch", &line), Kind::Echo);
        assert_eq!(classify("the failing tests yeah", &line), Kind::Backchannel);
        assert_eq!(classify("the failing tests rebase", &line), Kind::Speech);
    }

    #[test]
    fn what_interrupts() {
        let line = echo("I fixed the failing tests and pushed the branch.");
        assert!(barges_in("wait", &[], true), "an interjection, even last");
        assert!(barges_in("No, the other one", &[], false));
        assert!(barges_in("use main", &[], false));
        assert!(
            !barges_in("use main", &[], true),
            "the cut-off last word waits"
        );
        assert!(barges_in("use main ins", &[], true));
        assert!(!barges_in("yeah right okay", &[], false));
        assert!(!barges_in("the", &[], false));
        assert!(!barges_in("I fixed the failing tests", &line, false));
        assert!(!barges_in("I fixed the failing tests deploy", &line, false));
        assert!(barges_in(
            "I fixed the failing tests deploy staging",
            &line,
            false
        ));
        assert!(barges_in("stop", &line, false));
    }

    #[test]
    fn echo_trimming_and_trailing_off() {
        let line = echo("I fixed the failing tests and pushed the branch.");
        assert_eq!(
            strip_echo("I fixed the failing no, revert it.", &line),
            "no, revert it."
        );
        assert_eq!(
            strip_echo("Revert it. And pushed the branch.", &line),
            "Revert it."
        );
        assert_eq!(
            strip_echo("Tests are fine.", &line),
            "Tests are fine.",
            "one matching word stays"
        );
        assert_eq!(strip_echo("the branch", &line), "");
        assert!(trails_off("Fix it and"));
        assert!(trails_off("Fix the, "));
        assert!(trails_off("so the..."));
        assert!(!trails_off("Fix it."));
        assert!(!trails_off(""));
    }
}
