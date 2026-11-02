use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use super::{
    Binding, Event, Kind,
    parse::{self, Record},
};

const BUDGET: usize = 256 * 1024;
const SLICE: usize = 32 * 1024;
const MAX_LINE: usize = 256 * 1024;

#[derive(Default)]
struct Tail {
    offset: u64,
    identity: u64,
    line: Vec<u8>,
    skipping: bool,
    pending: BTreeMap<String, (Kind, i64)>,
    current: Option<String>,
    continuations: BTreeMap<String, (Kind, i64)>,
    seen: VecDeque<(String, i64)>,
}

fn identity(metadata: &Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        0
    }
}

impl Tail {
    fn baseline(file: &mut File, metadata: &Metadata) -> Self {
        // If attachment falls in an unfinished record, discard its remainder too.
        let mut end = [b'\n'];
        if metadata.len() > 0 {
            let _ = file.seek(SeekFrom::End(-1));
            let _ = file.read_exact(&mut end);
        }
        Self {
            offset: metadata.len(),
            identity: identity(metadata),
            skipping: end[0] != b'\n',
            ..Default::default()
        }
    }

    fn record(&mut self, line: &[u8], now_ms: i64) -> Vec<Kind> {
        self.continuations
            .retain(|_, (_, at)| now_ms - *at < 600_000);
        self.pending.retain(|_, (_, at)| now_ms - *at < 600_000);
        while self
            .seen
            .front()
            .is_some_and(|(_, at)| now_ms - at > 60_000)
        {
            self.seen.pop_front();
        }
        let mut out = Vec::new();
        for record in parse::records(line, now_ms) {
            match record {
                Record::Call { id, kind } => {
                    if self.seen.iter().any(|(old, _)| old == &id) {
                        continue;
                    }
                    self.seen.push_back((id.clone(), now_ms));
                    if self.seen.len() > 128 {
                        self.seen.pop_front();
                    }
                    self.current = Some(id.clone());
                    out.push(Kind::Stop);
                    if kind == Kind::Write || kind.is_command() {
                        if self.pending.len() < 64 {
                            self.pending.insert(id, (kind, now_ms));
                        }
                    } else if kind != Kind::Stop {
                        out.push(kind);
                    }
                }
                Record::Resume { id, key } => {
                    if self.seen.iter().any(|(old, _)| old == &id) {
                        continue;
                    }
                    self.seen.push_back((id.clone(), now_ms));
                    if self.seen.len() > 128 {
                        self.seen.pop_front();
                    }
                    out.push(Kind::Stop);
                    if let Some(pending) = self.continuations.remove(&key) {
                        self.pending.insert(id.clone(), pending);
                        self.current = Some(id);
                    }
                }
                Record::Result {
                    id,
                    success,
                    command,
                } => {
                    if let Some((kind, at)) = self.pending.remove(&id) {
                        if let Some(key) = command.continuation {
                            if self.continuations.len() < 64 {
                                self.continuations.insert(key, (kind, at));
                            }
                        } else if kind.is_command() {
                            if let Some(success) = command.success {
                                out.push(Kind::Command { success });
                            }
                        } else if success && self.current.as_ref() == Some(&id) {
                            out.push(Kind::Write);
                        }
                    }
                }
            }
        }
        out
    }
}

#[derive(Default)]
pub struct Watch {
    bindings: Vec<Binding>,
    files: BTreeMap<PathBuf, Tail>,
    next: usize,
}

impl Watch {
    pub fn bind(&mut self, bindings: Vec<Binding>) {
        self.files.retain(|path, _| {
            self.bindings
                .iter()
                .any(|old| &old.path == path && bindings.contains(old))
        });
        for b in &bindings {
            if !self.bindings.contains(b) {
                log::debug!(target: "stronghold::activity", "bound actor={} file={}", b.actor, b.path.display());
            }
        }
        self.bindings = bindings;
        self.bindings.truncate(256);
    }

    /// Incremental, bounded, round-robin local reads. Historical content is never
    /// played, including after session replacement or file rotation.
    pub fn poll(&mut self, now_ms: i64) -> Vec<Event> {
        let mut out: BTreeMap<(String, bool), Event> = BTreeMap::new();
        let mut budget = BUDGET;
        for _ in 0..self.bindings.len() {
            if budget == 0 {
                break;
            }
            self.next %= self.bindings.len();
            let binding = &self.bindings[self.next];
            self.next += 1;
            let Ok(mut file) = File::open(&binding.path) else {
                continue;
            };
            let Ok(meta) = file.metadata() else { continue };
            let tail = self
                .files
                .entry(binding.path.clone())
                .or_insert_with(|| Tail::baseline(&mut file, &meta));
            if meta.len() < tail.offset || identity(&meta) != tail.identity {
                *tail = Tail::baseline(&mut file, &meta);
            }
            if meta.len() == tail.offset {
                continue;
            }
            if file.seek(SeekFrom::Start(tail.offset)).is_err() {
                continue;
            }
            let mut bytes = vec![0; SLICE.min(budget)];
            let Ok(n) = file.read(&mut bytes) else {
                continue;
            };
            budget -= n;
            tail.offset += n as u64;
            for byte in &bytes[..n] {
                if *byte == b'\n' {
                    if !tail.skipping {
                        let line = std::mem::take(&mut tail.line);
                        for kind in tail.record(&line, now_ms) {
                            log::debug!(target: "stronghold::activity", "received actor={} kind={kind:?}", binding.actor);
                            let event = out
                                .entry((binding.actor.clone(), kind.is_command()))
                                .or_insert_with(|| Event {
                                    binding: binding.clone(),
                                    kind,
                                    at_ms: now_ms,
                                });
                            event.kind = kind;
                        }
                    }
                    tail.skipping = false;
                    tail.line.clear();
                } else if !tail.skipping {
                    if tail.line.len() < MAX_LINE {
                        tail.line.push(*byte);
                    } else {
                        tail.line.clear();
                        tail.skipping = true;
                    }
                }
            }
        }
        out.into_values().collect()
    }
}

/// A slow session/usage scan must not block the 250 ms live tail cadence.
/// Only bindings cross this boundary; parsing and all file I/O stay off the UI.
pub(crate) struct Worker {
    bindings: std::sync::Arc<std::sync::Mutex<Vec<Binding>>>,
    stop: crossbeam_channel::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn spawn(
        inbox: super::Inbox,
        repaint: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let bindings = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let shared = bindings.clone();
        let (stop, receiver) = crossbeam_channel::bounded(1);
        let thread = std::thread::Builder::new()
            .name("tool-activity".into())
            .spawn(move || {
                let mut watch = Watch::default();
                loop {
                    watch.bind(shared.lock().unwrap().clone());
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    let events = watch.poll(now);
                    let changed = !events.is_empty();
                    for event in events {
                        inbox.push(event);
                    }
                    if changed && let Some(repaint) = &repaint {
                        repaint();
                    }
                    match receiver.recv_timeout(std::time::Duration::from_millis(250)) {
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                        _ => break,
                    }
                }
            })
            .expect("spawn tool activity reader");
        Self {
            bindings,
            stop,
            thread: Some(thread),
        }
    }

    pub(crate) fn bind(&self, bindings: Vec<Binding>) {
        *self.bindings.lock().unwrap() = bindings;
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
