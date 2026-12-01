//! Hands-free listening: a [`Listener`] keeps the microphone open and runs a voice activity
//! detector over it on its own thread. It hands back what it hears ([`Heard`]): that speech
//! started, the speech so far while it goes on (so the caller can decide early to interrupt),
//! each stretch of speech once a pause ends it, and that the speech stopped. What the speech
//! says and means is up to the caller ([`super::call::handsfree`]).
//!
//! The detector is Silero VAD v4 through sherpa-onnx. The model is bundled (644 KB, MIT; see
//! `assets/LICENSES.md`) and written next to the speech models on first use.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};

use super::audio_in::{CpalSource, InputSource, SampleSink, StreamResampler, TARGET_RATE};

/// Silero VAD v4 (16 kHz only), as sherpa-onnx publishes it.
const SILERO_VAD: &[u8] = include_bytes!("../../assets/models/silero_vad.onnx");

/// Audio kept from before the detector was sure speech started.
pub const PREROLL: Duration = Duration::from_millis(500);
/// How often the latest speech is handed out while it goes on, when asked for.
pub const PARTIAL_EVERY: Duration = Duration::from_millis(400);
/// How much of the latest speech a [`Heard::Partial`] holds: enough for a few words, and short
/// enough that a voice cutting in is most of it.
pub const PARTIAL_WINDOW: Duration = Duration::from_secs(2);
/// Silence that ends a stretch of speech.
pub const SEGMENT_SILENCE: Duration = Duration::from_millis(500);
/// Shortest speech the detector reports.
pub const MIN_SPEECH: Duration = Duration::from_millis(250);
/// Longer speech is cut into stretches of at most this.
pub const MAX_SEGMENT: Duration = Duration::from_secs(20);
/// Nothing but exact zeros from the microphone for this long means macOS blocked it.
const SILENT_PERMISSION_CHECK: Duration = Duration::from_secs(1);
/// Speech buffered for partials is capped here.
const MAX_SPEECH_BUFFER: Duration = Duration::from_secs(30);

/// What the listener heard.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// Speech started.
    Start,
    /// The last [`PARTIAL_WINDOW`] of speech (16 kHz mono, from a little before it started),
    /// while it goes on; only while [`Listener::set_partials`] is on.
    Partial(Vec<f32>),
    /// A stretch of speech, once a pause ended it (or it hit [`MAX_SEGMENT`]).
    Segment(Vec<f32>),
    /// The speech stopped.
    End,
    /// Listening failed (no microphone, no permission, no detector); nothing more comes.
    Failed(String),
}

/// A voice activity detector over 16 kHz mono audio.
pub trait Vad: Send {
    fn accept(&mut self, samples: &[f32]);
    /// Inside a stretch of speech now.
    fn in_speech(&mut self) -> bool;
    /// Stretches of speech that ended, oldest first.
    fn take_segments(&mut self) -> Vec<Vec<f32>>;
    /// Forgets everything heard so far.
    fn reset(&mut self);
}

/// Silero VAD through sherpa-onnx.
pub struct SileroVad {
    inner: sherpa_rs::silero_vad::SileroVad,
}

impl SileroVad {
    /// Loads the bundled model, writing it into `<speech models>/silero-vad/` first if needed.
    pub fn load() -> Result<Self, String> {
        Self::load_in(&super::models::speech_models_dir().join("silero-vad"))
    }

    /// Loads the bundled model from (written into) `dir`.
    pub fn load_in(dir: &Path) -> Result<Self, String> {
        let path = write_model(dir)?;
        let config = sherpa_rs::silero_vad::SileroVadConfig {
            model: path.to_string_lossy().into_owned(),
            min_silence_duration: SEGMENT_SILENCE.as_secs_f32(),
            min_speech_duration: MIN_SPEECH.as_secs_f32(),
            max_speech_duration: MAX_SEGMENT.as_secs_f32(),
            threshold: 0.5,
            sample_rate: TARGET_RATE,
            window_size: 512,
            provider: Some("cpu".into()),
            num_threads: Some(1),
            debug: false,
        };
        let buffer_secs = MAX_SEGMENT.as_secs_f32() * 3.0;
        let inner = sherpa_rs::silero_vad::SileroVad::new(config, buffer_secs)
            .map_err(|e| format!("could not load the voice detector: {e}"))?;
        Ok(Self { inner })
    }
}

/// The bundled model's path in `dir`, written (atomically) unless an identical copy is there:
/// sherpa-onnx exits the process on a bad model file, so the bytes are checked.
fn write_model(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join("silero_vad.onnx");
    if std::fs::read(&path).is_ok_and(|on_disk| on_disk == SILERO_VAD) {
        return Ok(path);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".silero_vad.onnx.{}", std::process::id()));
    std::fs::write(&tmp, SILERO_VAD).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

impl Vad for SileroVad {
    fn accept(&mut self, samples: &[f32]) {
        self.inner.accept_waveform(samples.to_vec());
    }
    fn in_speech(&mut self) -> bool {
        self.inner.is_speech()
    }
    fn take_segments(&mut self) -> Vec<Vec<f32>> {
        let mut out = Vec::new();
        while !self.inner.is_empty() {
            out.push(self.inner.front().samples);
            self.inner.pop();
        }
        out
    }
    fn reset(&mut self) {
        self.inner.clear();
    }
}

fn samples_in(d: Duration) -> usize {
    (d.as_secs_f64() * f64::from(TARGET_RATE)) as usize
}

/// Turns the detector's view of 16 kHz audio into [`Heard`] events.
pub struct Segmenter {
    vad: Box<dyn Vad>,
    /// The last [`PREROLL`] of audio while nobody speaks.
    preroll: VecDeque<f32>,
    /// The speech so far (from the preroll), while it goes on.
    speech: Option<Vec<f32>>,
    since_partial: usize,
}

impl Segmenter {
    pub fn new(vad: Box<dyn Vad>) -> Self {
        Self {
            vad,
            preroll: VecDeque::with_capacity(samples_in(PREROLL)),
            speech: None,
            since_partial: 0,
        }
    }

    /// Feeds 16 kHz mono audio; `partials` asks for [`Heard::Partial`] while speech goes on.
    pub fn feed(&mut self, samples: &[f32], partials: bool) -> Vec<Heard> {
        let mut out = Vec::new();
        self.vad.accept(samples);
        let in_speech = self.vad.in_speech();
        match &mut self.speech {
            None => {
                self.preroll.extend(samples);
                let excess = self.preroll.len().saturating_sub(samples_in(PREROLL));
                self.preroll.drain(..excess);
                if in_speech {
                    self.speech = Some(self.preroll.drain(..).collect());
                    self.since_partial = 0;
                    out.push(Heard::Start);
                }
            }
            Some(speech) => {
                if speech.len() < samples_in(MAX_SPEECH_BUFFER) {
                    speech.extend_from_slice(samples);
                }
                self.since_partial += samples.len();
                if partials && in_speech && self.since_partial >= samples_in(PARTIAL_EVERY) {
                    self.since_partial = 0;
                    let from = speech.len().saturating_sub(samples_in(PARTIAL_WINDOW));
                    out.push(Heard::Partial(speech[from..].to_vec()));
                }
            }
        }
        out.extend(self.vad.take_segments().into_iter().map(Heard::Segment));
        if !in_speech && self.speech.take().is_some() {
            out.push(Heard::End);
        }
        out
    }

    /// Forgets everything heard (the user switched to push-to-talk).
    pub fn reset(&mut self) {
        self.vad.reset();
        self.preroll.clear();
        self.speech = None;
    }
}

/// Builds the detector on the listener's thread.
pub type VadFactory = Box<dyn FnOnce() -> Result<Box<dyn Vad>, String> + Send>;

/// Continuous listening on its own thread; stops when dropped.
pub struct Listener {
    stop: Sender<()>,
    events: Receiver<Heard>,
    partials: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// Listens to the default microphone with Silero VAD.
    pub fn microphone(notify: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        Self::start(
            Arc::new(CpalSource),
            Box::new(|| SileroVad::load().map(|v| Box::new(v) as Box<dyn Vad>)),
            notify,
        )
    }

    /// Listens to `source` with the detector `make_vad` builds; `notify` runs after new events.
    pub fn start(
        source: Arc<dyn InputSource>,
        make_vad: VadFactory,
        notify: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let (stop, stop_rx) = bounded::<()>(1);
        let (events_tx, events) = unbounded();
        let partials = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let run = Run {
            events: events_tx,
            notify,
            partials: partials.clone(),
            paused: paused.clone(),
            level: level.clone(),
        };
        let thread = thread::Builder::new()
            .name("listen".into())
            .spawn(move || run.run(source.as_ref(), make_vad, &stop_rx))
            .expect("spawn the listening thread");
        Self {
            stop,
            events,
            partials,
            paused,
            level,
            thread: Some(thread),
        }
    }

    /// What was heard since the last poll.
    pub fn poll(&self) -> Vec<Heard> {
        self.events.try_iter().collect()
    }

    /// Hand out the speech so far while it goes on.
    pub fn set_partials(&self, on: bool) {
        self.partials.store(on, Ordering::Relaxed);
    }

    /// Paused, audio is dropped and the detector forgets what it heard (push-to-talk has the
    /// microphone).
    pub fn pause(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// Input level in 0..=1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The listener thread's side.
struct Run {
    events: Sender<Heard>,
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
    partials: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
}

impl Run {
    fn send(&self, heard: Vec<Heard>) {
        if heard.is_empty() {
            return;
        }
        for h in heard {
            let _ = self.events.send(h);
        }
        if let Some(notify) = &self.notify {
            notify();
        }
    }

    fn run(self, source: &dyn InputSource, make_vad: VadFactory, stop: &Receiver<()>) {
        let mut segmenter = match make_vad() {
            Ok(vad) => Segmenter::new(vad),
            Err(e) => return self.send(vec![Heard::Failed(e)]),
        };
        // About 5 s of blocks; a stalled thread drops audio rather than growing.
        let (blocks_tx, blocks) = bounded::<Vec<f32>>(512);
        let sink = SampleSink::streaming(blocks_tx);
        let _guard = match source.start(sink.clone()) {
            Ok(guard) => guard,
            Err(e) => return self.send(vec![Heard::Failed(e.to_string())]),
        };
        let started = Instant::now();
        let mut resampler: Option<StreamResampler> = None;
        let mut was_paused = false;
        loop {
            select! {
                recv(stop) -> _ => return,
                recv(blocks) -> block => {
                    let Ok(block) = block else { return };
                    self.level.store(sink.level().to_bits(), Ordering::Relaxed);
                    if self.paused.load(Ordering::Relaxed) {
                        if !was_paused {
                            segmenter.reset();
                            was_paused = true;
                        }
                        continue;
                    }
                    was_paused = false;
                    let resampler = resampler
                        .get_or_insert_with(|| StreamResampler::new(sink.rate(), TARGET_RATE));
                    let samples = resampler.push(&block);
                    let partials = self.partials.load(Ordering::Relaxed);
                    self.send(segmenter.feed(&samples, partials));
                },
                default(Duration::from_millis(250)) => {},
            }
            if let Some(err) = sink.failure() {
                return self.send(vec![Heard::Failed(err.to_string())]);
            }
            if !sink.heard() && started.elapsed() >= SILENT_PERMISSION_CHECK {
                let err = super::audio_in::RecordError::PermissionDenied;
                return self.send(vec![Heard::Failed(err.to_string())]);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::voice::audio_in::{CaptureGuard, RecordError};

    /// Speech wherever a block's peak is over 0.05, ending after `silence` quiet samples.
    pub(crate) struct LevelVad {
        silence: usize,
        quiet: usize,
        current: Option<Vec<f32>>,
        done: Vec<Vec<f32>>,
        pub(crate) resets: Arc<Mutex<usize>>,
    }

    impl LevelVad {
        pub(crate) fn new(silence: usize) -> Self {
            Self {
                silence,
                quiet: 0,
                current: None,
                done: Vec::new(),
                resets: Arc::default(),
            }
        }
    }

    impl Vad for LevelVad {
        fn accept(&mut self, samples: &[f32]) {
            let loud = samples.iter().any(|s| s.abs() > 0.05);
            match &mut self.current {
                Some(cur) => {
                    cur.extend_from_slice(samples);
                    self.quiet = if loud { 0 } else { self.quiet + samples.len() };
                    if self.quiet >= self.silence {
                        self.done.extend(self.current.take());
                    }
                }
                None if loud => {
                    self.current = Some(samples.to_vec());
                    self.quiet = 0;
                }
                None => {}
            }
        }
        fn in_speech(&mut self) -> bool {
            self.current.is_some()
        }
        fn take_segments(&mut self) -> Vec<Vec<f32>> {
            std::mem::take(&mut self.done)
        }
        fn reset(&mut self) {
            *self.resets.lock().unwrap() += 1;
            self.current = None;
            self.done.clear();
        }
    }

    fn block(level: f32, n: usize) -> Vec<f32> {
        vec![level; n]
    }

    #[test]
    fn segmenter_reports_start_partials_segment_and_end() {
        let mut s = Segmenter::new(Box::new(LevelVad::new(3_200)));
        assert!(s.feed(&block(0.0, 16_000), true).is_empty());
        let heard = s.feed(&block(0.2, 1_600), true);
        assert_eq!(heard, [Heard::Start]);
        let mut partials = Vec::new();
        for _ in 0..20 {
            for h in s.feed(&block(0.2, 1_600), true) {
                match h {
                    Heard::Partial(p) => partials.push(p.len()),
                    other => panic!("{other:?}"),
                }
            }
        }
        // One partial per 400 ms of speech: the preroll (which ends with the first loud block)
        // and the speech since, up to the last two seconds.
        let preroll = samples_in(PREROLL);
        let window = samples_in(PARTIAL_WINDOW);
        assert_eq!(
            partials,
            [
                preroll + 6_400,
                preroll + 12_800,
                preroll + 19_200,
                window,
                window
            ]
        );
        let heard = s.feed(&block(0.0, 1_600), true);
        assert!(heard.is_empty(), "a short pause does not end it: {heard:?}");
        let heard = s.feed(&block(0.0, 1_600), true);
        assert!(
            matches!(&heard[..], [Heard::Segment(seg), Heard::End] if seg.len() == 21 * 1_600 + 3_200)
        );
        assert!(s.feed(&block(0.0, 1_600), true).is_empty());
    }

    #[test]
    fn segmenter_skips_partials_unless_asked_and_forgets_on_reset() {
        let vad = LevelVad::new(800);
        let resets = vad.resets.clone();
        let mut s = Segmenter::new(Box::new(vad));
        let mut heard = Vec::new();
        for _ in 0..20 {
            heard.extend(s.feed(&block(0.3, 800), false));
        }
        assert_eq!(heard, [Heard::Start]);
        s.reset();
        assert_eq!(*resets.lock().unwrap(), 1);
        assert!(
            s.feed(&block(0.0, 800), false).is_empty(),
            "no End after a reset"
        );
        assert_eq!(s.feed(&block(0.3, 800), false), [Heard::Start]);
    }

    /// Plays `frames` (16 kHz mono) on start, in 10 ms blocks.
    struct Clip {
        frames: Vec<f32>,
        fail: Option<RecordError>,
    }

    impl InputSource for Clip {
        fn start(&self, sink: SampleSink) -> Result<Box<dyn CaptureGuard>, RecordError> {
            if let Some(err) = &self.fail {
                return Err(err.clone());
            }
            sink.set_rate(16_000);
            for chunk in self.frames.chunks(160) {
                sink.push(chunk, 1);
            }
            Ok(Box::new(()))
        }
    }

    fn collect(listener: &Listener, until: impl Fn(&[Heard]) -> bool) -> Vec<Heard> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut all = Vec::new();
        while !until(&all) && Instant::now() < deadline {
            all.extend(listener.poll());
            thread::sleep(Duration::from_millis(2));
        }
        all
    }

    #[test]
    fn listener_hears_a_clip_and_stops_when_dropped() {
        let mut frames = vec![0.01; 8_000];
        frames.extend(vec![0.3; 16_000]);
        frames.extend(vec![0.01; 16_000]);
        let listener = Listener::start(
            Arc::new(Clip { frames, fail: None }),
            Box::new(|| Ok(Box::new(LevelVad::new(4_000)) as Box<dyn Vad>)),
            None,
        );
        let heard = collect(&listener, |h| h.contains(&Heard::End));
        assert_eq!(heard.first(), Some(&Heard::Start));
        assert!(
            heard
                .iter()
                .any(|h| matches!(h, Heard::Segment(s) if s.len() >= 16_000)),
            "{heard:?}"
        );
        assert_eq!(heard.last(), Some(&Heard::End));
        assert!(listener.level() > 0.0);
        drop(listener);
    }

    #[test]
    fn listener_reports_failures() {
        let listener = Listener::start(
            Arc::new(Clip {
                frames: vec![],
                fail: Some(RecordError::NoInputDevice),
            }),
            Box::new(|| Ok(Box::new(LevelVad::new(800)) as Box<dyn Vad>)),
            None,
        );
        let heard = collect(&listener, |h| !h.is_empty());
        assert!(matches!(&heard[..], [Heard::Failed(e)] if e.contains("No microphone")));

        let listener = Listener::start(
            Arc::new(Clip {
                frames: vec![],
                fail: None,
            }),
            Box::new(|| Err("no detector".into())),
            None,
        );
        assert_eq!(
            collect(&listener, |h| !h.is_empty()),
            [Heard::Failed("no detector".into())]
        );
    }

    /// The real detector on the spoken fixture: one stretch of speech, about as long as the
    /// words, and nothing for silence.
    #[test]
    fn silero_finds_the_speech_in_the_fixture() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/voice/show_me_the_stalled_agents.wav"
        ))
        .unwrap();
        let (samples, rate) = crate::voice::audio_in::read_wav(&bytes).unwrap();
        assert_eq!(rate, TARGET_RATE);
        let dir = tempfile::tempdir().unwrap();
        let vad = SileroVad::load_in(dir.path()).unwrap();
        // Loading again reuses the written model.
        let _again = SileroVad::load_in(dir.path()).unwrap();
        let mut s = Segmenter::new(Box::new(vad));
        let mut audio = vec![0.0; 16_000];
        audio.extend(&samples);
        audio.extend(vec![0.0; 24_000]);
        let mut heard = Vec::new();
        for chunk in audio.chunks(160) {
            heard.extend(s.feed(chunk, false));
        }
        let segments: Vec<usize> = heard
            .iter()
            .filter_map(|h| match h {
                Heard::Segment(s) => Some(s.len()),
                _ => None,
            })
            .collect();
        assert_eq!(heard.first(), Some(&Heard::Start), "{heard:?}");
        assert_eq!(heard.last(), Some(&Heard::End));
        assert_eq!(segments.len(), 1, "{segments:?}");
        let speech = segments[0] as f32 / 16_000.0;
        let words = samples.len() as f32 / 16_000.0;
        assert!(
            speech > 0.6 * words && speech < words + 0.6,
            "{speech:.2} s of speech in {words:.2} s"
        );

        let mut s = Segmenter::new(Box::new(SileroVad::load_in(dir.path()).unwrap()));
        let quiet: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * 0.37).sin() * 0.002)
            .collect();
        let heard: Vec<Heard> = quiet.chunks(160).flat_map(|c| s.feed(c, false)).collect();
        assert!(heard.is_empty(), "{heard:?}");
    }
}
