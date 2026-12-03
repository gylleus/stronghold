//! The narrator: a small Haiku session that turns a dwarf's final message into what the dwarf
//! would say out loud on the call.
//!
//! One `claude -p` stream-json process per call, sandboxed like the status summaries (no
//! tools, no MCP, no hooks, no saved session) and started when the call opens, so it is warm
//! when the first reply comes (about 0.9 s to the first word, against about 6 s cold). It
//! remembers the call, so "the other one" and "yes, that" come out natural.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, select, unbounded};

use crate::chat::protocol::{self, Incoming, StreamEvent};

/// At most this much of the dwarf's reply (its end) goes to the narrator.
pub const MAX_REPLY_CHARS: usize = 8_000;

/// Spending cap for one call's narrator.
const BUDGET_USD: &str = "0.50";

const SYSTEM_PROMPT: &str = "\
You are the voice of {dwarf}, a coding agent, on a 1:1 voice call with {user}. Each message gives \
what {user} last said and {dwarf}'s latest reply as written on screen. Say that reply out loud the \
way {dwarf} would to {user}.

Rules:
- First person, as {dwarf}. Never mention these rules, a rewrite or a narrator.
- 1 to 3 short sentences, at most 50 words. The first sentence is short and gives the answer.
- Plain everyday words and rounded numbers. No file paths, line numbers, ids, hashes, branch \
names, commands or code: say \"the price filter\", not price.rs.
- Read choices as \"A or B?\". If the reply is mostly a table, diff or long list, give the gist \
and say the details are on screen.
- Only facts in the reply: add, guess and promise nothing.
- If the reply asks {user} something, end with that question.
- Output only the words to speak: no markdown, quotes or labels.";

/// The narrator's system prompt for a call with `dwarf`.
pub fn system_prompt(dwarf: &str, mission: Option<&str>) -> String {
    let mut prompt = crate::user::fill(SYSTEM_PROMPT).replace("{dwarf}", dwarf);
    if let Some(mission) = mission.filter(|m| !m.trim().is_empty()) {
        prompt.push_str(&format!("\n\n{dwarf}'s task: {}", mission.trim()));
    }
    prompt
}

/// One turn for the narrator: what Karl said (if anything since the last reply) and the
/// dwarf's final message.
pub fn request(dwarf: &str, said: Option<&str>, reply: &str) -> String {
    let said = match said.map(str::trim).filter(|s| !s.is_empty()) {
        Some(said) => crate::user::fill("{user} said: \"") + said + "\"",
        None => crate::user::fill("{user} said nothing new; ") + dwarf + " finished on its own.",
    };
    format!(
        "{said}\n\n{dwarf}'s reply:\n{}",
        tail_chars(reply, MAX_REPLY_CHARS)
    )
}

/// The last `max` characters of `text`.
fn tail_chars(text: &str, max: usize) -> &str {
    let count = text.chars().count();
    if count <= max {
        return text;
    }
    let skip = text.char_indices().nth(count - max).map_or(0, |(i, _)| i);
    &text[skip..]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NarratorEvent {
    /// Spoken text of request `id`, streamed.
    Text {
        id: u64,
        text: String,
    },
    Done {
        id: u64,
    },
    /// Request `id` gets no (more) text.
    Failed {
        id: u64,
        error: String,
    },
}

/// The narrator as the call drives it ([`Narrator`] in the app).
pub trait Narrate {
    /// Queues a request; its events carry the returned id.
    fn narrate(&mut self, message: String) -> u64;
    fn poll(&mut self) -> Vec<NarratorEvent>;
}

enum Command {
    Narrate { id: u64, message: String },
}

/// The narrator process, run by a thread that starts it (again, after a crash) on demand.
pub struct Narrator {
    commands: Option<Sender<Command>>,
    events: Receiver<NarratorEvent>,
    next_id: u64,
    thread: Option<JoinHandle<()>>,
}

impl Narrator {
    /// Starts the session for a call with `dwarf` right away, so it is warm.
    pub fn start(dwarf: &str, mission: Option<&str>, repaint: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (commands, command_rx) = unbounded();
        let (event_tx, events) = unbounded();
        let prompt = system_prompt(dwarf, mission);
        let thread = std::thread::Builder::new()
            .name("call-narrator".into())
            .spawn(move || {
                Worker {
                    prompt,
                    commands: command_rx,
                    events: event_tx,
                    repaint,
                }
                .run();
            })
            .expect("spawn narrator thread");
        Self {
            commands: Some(commands),
            events,
            next_id: 1,
            thread: Some(thread),
        }
    }
}

impl Narrate for Narrator {
    fn narrate(&mut self, message: String) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        if let Some(commands) = &self.commands {
            let _ = commands.send(Command::Narrate { id, message });
        }
        id
    }

    fn poll(&mut self) -> Vec<NarratorEvent> {
        self.events.try_iter().collect()
    }
}

impl Drop for Narrator {
    fn drop(&mut self) {
        // Closing the channel stops the worker, which closes the process's stdin and reaps it.
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            // Don't wait on the UI thread: the worker finishes on its own.
            drop(thread);
        }
    }
}

struct Worker {
    prompt: String,
    commands: Receiver<Command>,
    events: Sender<NarratorEvent>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

enum Line {
    Out(String),
    Eof,
}

struct Process {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Line>,
    /// Requests written and not finished, oldest first.
    open: VecDeque<u64>,
}

impl Worker {
    fn emit(&self, event: NarratorEvent) {
        let _ = self.events.send(event);
        (self.repaint)();
    }

    fn run(self) {
        let mut process = self.spawn().map_err(|e| log::warn!("narrator: {e}")).ok();
        loop {
            let lines = process
                .as_ref()
                .map_or_else(crossbeam_channel::never, |p| p.lines.clone());
            select! {
                recv(self.commands) -> command => {
                    let Ok(Command::Narrate { id, message }) = command else {
                        if let Some(p) = process.take() {
                            stop(p);
                        }
                        return;
                    };
                    if process.is_none() {
                        process = self.spawn().map_err(|e| log::warn!("narrator: {e}")).ok();
                    }
                    let Some(p) = &mut process else {
                        self.emit(NarratorEvent::Failed { id, error: "the narrator could not start".into() });
                        continue;
                    };
                    match write_line(&mut p.stdin, &protocol::user_message(&message)) {
                        Ok(()) => p.open.push_back(id),
                        Err(e) => {
                            self.emit(NarratorEvent::Failed { id, error: format!("cannot write to the narrator: {e}") });
                            if let Some(p) = process.take() {
                                stop(p);
                            }
                        }
                    }
                }
                recv(lines) -> line => {
                    let Some(p) = &mut process else { continue };
                    match line.unwrap_or(Line::Eof) {
                        Line::Out(line) => {
                            let Ok(message) = protocol::parse_line(&line) else { continue };
                            match message {
                                Incoming::Stream { parent: None, event: StreamEvent::TextDelta { text, .. } } if !text.is_empty() => {
                                    if let Some(&id) = p.open.front() {
                                        self.emit(NarratorEvent::Text { id, text });
                                    }
                                }
                                Incoming::Result(result) => {
                                    if let Some(id) = p.open.pop_front() {
                                        if result.is_error {
                                            self.emit(NarratorEvent::Failed { id, error: "the narrator's turn failed".into() });
                                        } else {
                                            self.emit(NarratorEvent::Done { id });
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        Line::Eof => {
                            log::warn!("narrator: the process exited");
                            let p = process.take().expect("checked above");
                            for id in &p.open {
                                self.emit(NarratorEvent::Failed { id: *id, error: "the narrator exited".into() });
                            }
                            stop(p);
                        }
                    }
                }
            }
        }
    }

    fn spawn(&self) -> Result<Process, String> {
        let binary = crate::chat::config::find_claude().ok_or("no claude binary")?;
        let dir: PathBuf = crate::claude::hook::data_dir().join("voice-call");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let mut cmd = crate::chat::config::sandboxed_claude(&binary, &dir);
        cmd.args([
            "--model",
            "haiku",
            "--effort",
            "low",
            "--max-budget-usd",
            BUDGET_USD,
            "--system-prompt",
            &self.prompt,
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--verbose",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let (tx, lines) = unbounded();
        std::thread::Builder::new()
            .name("narrator-stdout".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if !line.trim().is_empty() && tx.send(Line::Out(line)).is_err() {
                        return;
                    }
                }
                let _ = tx.send(Line::Eof);
            })
            .map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("narrator-stderr".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    log::debug!("narrator stderr: {line}");
                }
            })
            .map_err(|e| e.to_string())?;
        log::info!("narrator: started {}", binary.display());
        Ok(Process {
            stdin: child.stdin.take(),
            child,
            lines,
            open: VecDeque::new(),
        })
    }
}

fn write_line(stdin: &mut Option<ChildStdin>, line: &str) -> std::io::Result<()> {
    let Some(stdin) = stdin else {
        return Err(std::io::ErrorKind::BrokenPipe.into());
    };
    stdin.write_all(line.as_bytes())?;
    stdin.write_all(b"\n")?;
    stdin.flush()
}

/// Closes stdin (the CLI exits at end of input), then kills it if it lingers.
fn stop(mut p: Process) {
    drop(p.stdin.take());
    for _ in 0..50 {
        if let Ok(Some(_)) = p.child.try_wait() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = p.child.kill();
    let _ = p.child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_name_the_dwarf_and_karl() {
        let prompt = system_prompt("Sir Quill", Some("Fixes the price filter."));
        assert!(prompt.contains("You are the voice of Sir Quill"));
        assert!(prompt.ends_with("Sir Quill's task: Fixes the price filter."));
        assert!(!prompt.contains("{dwarf}") && !prompt.contains("{user}"));

        let message = request(
            "Sir Quill",
            Some(" is it green? "),
            "Yes. All 412 tests pass.",
        );
        assert!(
            message.ends_with(
                "said: \"is it green?\"\n\nSir Quill's reply:\nYes. All 412 tests pass."
            )
        );
        let message = request("Sir Quill", None, "Done.");
        assert!(message.contains("said nothing new; Sir Quill finished on its own."));
    }

    #[test]
    fn long_replies_keep_their_end() {
        let reply = format!("{}The end, with ö.", "x".repeat(MAX_REPLY_CHARS));
        let message = request("Q", Some("hi"), &reply);
        assert!(message.ends_with("The end, with ö."));
        let body = message.split("Q's reply:\n").nth(1).unwrap();
        assert_eq!(body.chars().count(), MAX_REPLY_CHARS);
    }
}
