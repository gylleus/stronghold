//! The turns of the dwarf on a call, read from its session file as it grows: a Claude
//! transcript (JSONL) or a Codex rollout.
//!
//! [`TurnParser`] turns lines into [`TurnEvent`]s; [`TurnTail`] reads a file's new lines.
//!
//! Claude writes one line per content block of an assistant message, all with the message's id
//! and stop reason, so a turn's final message (`end_turn`) can span several lines, its text
//! after its thinking. The turn ends when the next record of another kind arrives or after
//! [`SETTLE`] without one. Codex's `task_complete` carries the final message itself.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long the lines of a Claude `end_turn` message may keep coming.
pub const SETTLE: Duration = Duration::from_millis(400);

/// How often [`TurnTail`] reads the file.
pub const READ_EVERY: Duration = Duration::from_millis(250);

/// At most this much new text is read at once; a bigger jump skips to the end.
const MAX_READ: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEvent {
    /// The dwarf started working (a prompt arrived or it called a tool).
    Started,
    /// The turn finished; `text` is its final message (may be empty).
    Ended { text: String },
    /// The turn was interrupted.
    Aborted,
}

#[derive(Debug)]
struct Ending {
    message_id: String,
    text: Vec<String>,
    last_line: Instant,
}

/// Turn boundaries of one session file, from its lines in order.
#[derive(Debug, Default)]
pub struct TurnParser {
    running: bool,
    ending: Option<Ending>,
    /// Codex: the newest assistant message of the current turn.
    codex_last: Option<String>,
}

impl TurnParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// A turn is in progress.
    pub fn is_running(&self) -> bool {
        self.running || self.ending.is_some()
    }

    /// Feeds one line of the file.
    pub fn push_line(&mut self, line: &str, now: Instant) -> Vec<TurnEvent> {
        let mut out = Vec::new();
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return out;
        };
        match v["type"].as_str() {
            Some("assistant") => self.claude_assistant(&v, now, &mut out),
            Some("user") => {
                self.flush(&mut out);
                if is_interruption(&v["message"]["content"]) {
                    self.running = false;
                    out.push(TurnEvent::Aborted);
                } else {
                    self.start(&mut out);
                }
            }
            Some("system") => self.flush(&mut out),
            Some("event_msg") => self.codex_event(&v["payload"], &mut out),
            Some("response_item") => self.codex_item(&v["payload"], &mut out),
            _ => {}
        }
        out
    }

    /// Ends a Claude turn whose final message stopped growing.
    pub fn poll(&mut self, now: Instant) -> Option<TurnEvent> {
        let ending = self.ending.as_ref()?;
        if now.saturating_duration_since(ending.last_line) < SETTLE {
            return None;
        }
        let mut out = Vec::new();
        self.flush(&mut out);
        out.pop()
    }

    fn start(&mut self, out: &mut Vec<TurnEvent>) {
        if !self.running {
            self.running = true;
            self.codex_last = None;
            out.push(TurnEvent::Started);
        }
    }

    fn flush(&mut self, out: &mut Vec<TurnEvent>) {
        if let Some(ending) = self.ending.take() {
            self.running = false;
            out.push(TurnEvent::Ended {
                text: ending.text.join("\n\n").trim().to_owned(),
            });
        }
    }

    fn claude_assistant(&mut self, v: &Value, now: Instant, out: &mut Vec<TurnEvent>) {
        // Subagent lines live in their own files; a sidechain line here is not the dwarf's.
        if v["isSidechain"] == true {
            return;
        }
        let message = &v["message"];
        let id = message["id"].as_str().unwrap_or_default().to_owned();
        let texts = message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .filter(|t| !t.trim().is_empty())
            .map(str::to_owned);
        if let Some(ending) = &mut self.ending
            && ending.message_id == id
        {
            ending.text.extend(texts);
            ending.last_line = now;
            return;
        }
        self.flush(out);
        self.start(out);
        if message["stop_reason"] == "end_turn" {
            self.ending = Some(Ending {
                message_id: id,
                text: texts.collect(),
                last_line: now,
            });
        }
    }

    fn codex_event(&mut self, p: &Value, out: &mut Vec<TurnEvent>) {
        let nested = p["root_turn_id"]
            .as_str()
            .zip(p["turn_id"].as_str())
            .is_some_and(|(root, turn)| root != turn);
        match p["type"].as_str() {
            Some("task_started" | "user_message") if !nested => self.start(out),
            Some("agent_message") => {
                if let Some(text) = p["message"].as_str() {
                    self.codex_last = Some(text.to_owned());
                }
            }
            Some("task_complete") if !nested => {
                let text = p["last_agent_message"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| self.codex_last.take())
                    .unwrap_or_default();
                self.running = false;
                self.codex_last = None;
                out.push(TurnEvent::Ended {
                    text: text.trim().to_owned(),
                });
            }
            Some("turn_aborted") if !nested => {
                self.running = false;
                self.codex_last = None;
                out.push(TurnEvent::Aborted);
            }
            _ => {}
        }
    }

    fn codex_item(&mut self, p: &Value, out: &mut Vec<TurnEvent>) {
        match p["type"].as_str() {
            Some("message") if p["role"] == "assistant" => {
                let text: Vec<&str> = p["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|b| b["text"].as_str())
                    .collect();
                if !text.is_empty() {
                    self.codex_last = Some(text.join("\n"));
                }
            }
            Some("function_call" | "custom_tool_call" | "local_shell_call") => self.start(out),
            _ => {}
        }
    }
}

/// Claude's note for an interrupted turn: `[Request interrupted by user…]`.
fn is_interruption(content: &Value) -> bool {
    let has = |t: &str| t.starts_with("[Request interrupted by user");
    match content {
        Value::String(s) => has(s),
        Value::Array(blocks) => blocks
            .iter()
            .any(|b| b["type"] == "text" && b["text"].as_str().is_some_and(has)),
        _ => false,
    }
}

/// Reads the new lines of a session file into a [`TurnParser`].
#[derive(Debug)]
pub struct TurnTail {
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
    parser: TurnParser,
    last_read: Option<Instant>,
}

impl TurnTail {
    /// Follows `path` from its current end: only turns after now are seen.
    pub fn open(path: &Path) -> Self {
        let offset = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Self {
            path: path.to_owned(),
            offset,
            partial: Vec::new(),
            parser: TurnParser::new(),
            last_read: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_running(&self) -> bool {
        self.parser.is_running()
    }

    /// Reads what was appended (at most every [`READ_EVERY`]) and returns its turn events.
    pub fn poll(&mut self, now: Instant) -> Vec<TurnEvent> {
        let mut out = Vec::new();
        if self
            .last_read
            .is_none_or(|at| now.saturating_duration_since(at) >= READ_EVERY)
        {
            self.last_read = Some(now);
            for line in self.read_lines() {
                out.extend(self.parser.push_line(&line, now));
            }
        }
        out.extend(self.parser.poll(now));
        out
    }

    fn read_lines(&mut self) -> Vec<String> {
        let Ok(mut file) = std::fs::File::open(&self.path) else {
            return Vec::new();
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset || len - self.offset > MAX_READ {
            // Replaced or a huge jump: start over from the end.
            self.offset = len;
            self.partial.clear();
            return Vec::new();
        }
        if len == self.offset || file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        if file.take(len - self.offset).read_to_end(&mut buf).is_err() {
            return Vec::new();
        }
        self.offset += buf.len() as u64;
        self.partial.extend_from_slice(&buf);
        let Some(last_newline) = self.partial.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let rest = self.partial.split_off(last_newline + 1);
        let complete = std::mem::replace(&mut self.partial, rest);
        String::from_utf8_lossy(&complete)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn assistant(id: &str, stop: Option<&str>, block: Value) -> String {
        json!({"type": "assistant", "message": {"id": id, "stop_reason": stop, "content": [block]}})
            .to_string()
    }

    fn text(t: &str) -> Value {
        json!({"type": "text", "text": t})
    }

    #[test]
    fn claude_turn_ends_with_its_final_message_text() {
        let mut p = TurnParser::new();
        let t0 = Instant::now();
        let prompt =
            json!({"type": "user", "message": {"role": "user", "content": "🎙 Karl: is it green?"}});
        assert_eq!(p.push_line(&prompt.to_string(), t0), [TurnEvent::Started]);
        let tool = json!({"type": "tool_use", "id": "t1", "name": "Bash", "input": {}});
        assert_eq!(
            p.push_line(&assistant("m1", Some("tool_use"), tool), t0),
            []
        );
        let result = json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]}});
        assert_eq!(p.push_line(&result.to_string(), t0), []);
        // The final message: thinking first, then its text on a later line.
        let thinking = json!({"type": "thinking", "thinking": "…"});
        assert_eq!(
            p.push_line(&assistant("m2", Some("end_turn"), thinking), t0),
            []
        );
        assert_eq!(p.poll(t0 + Duration::from_millis(100)), None);
        assert_eq!(
            p.push_line(
                &assistant("m2", Some("end_turn"), text("Yes, all green.")),
                t0 + Duration::from_millis(150)
            ),
            []
        );
        assert!(p.is_running());
        assert_eq!(p.poll(t0 + Duration::from_millis(400)), None, "settling");
        assert_eq!(
            p.poll(t0 + Duration::from_millis(600)),
            Some(TurnEvent::Ended {
                text: "Yes, all green.".into()
            })
        );
        assert!(!p.is_running());
        assert_eq!(p.poll(t0 + Duration::from_secs(5)), None);
    }

    #[test]
    fn a_following_record_ends_the_claude_turn_at_once() {
        let mut p = TurnParser::new();
        let t0 = Instant::now();
        p.push_line(&assistant("m1", Some("end_turn"), text("Done.")), t0);
        let system = json!({"type": "system", "subtype": "turn_duration"});
        assert_eq!(
            p.push_line(&system.to_string(), t0),
            [TurnEvent::Ended {
                text: "Done.".into()
            }]
        );
    }

    #[test]
    fn claude_interruptions_and_sidechains() {
        let mut p = TurnParser::new();
        let t0 = Instant::now();
        let side = json!({"type": "assistant", "isSidechain": true, "message": {"id": "s", "stop_reason": "end_turn", "content": [text("sub")]}});
        assert_eq!(p.push_line(&side.to_string(), t0), []);
        let tool = json!({"type": "tool_use", "id": "t1", "name": "Bash", "input": {}});
        assert_eq!(
            p.push_line(&assistant("m1", Some("tool_use"), tool), t0),
            [TurnEvent::Started]
        );
        let stop = json!({"type": "user", "message": {"content": [{"type": "text", "text": "[Request interrupted by user for tool use]"}]}});
        assert_eq!(p.push_line(&stop.to_string(), t0), [TurnEvent::Aborted]);
        assert!(!p.is_running());
    }

    #[test]
    fn codex_turns() {
        let mut p = TurnParser::new();
        let t0 = Instant::now();
        let ev = |payload: Value| json!({"type": "event_msg", "payload": payload}).to_string();
        assert_eq!(
            p.push_line(
                &ev(json!({"type": "task_started", "turn_id": "a", "root_turn_id": "a"})),
                t0
            ),
            [TurnEvent::Started]
        );
        // A nested turn's completion is not the dwarf's.
        assert_eq!(
            p.push_line(&ev(json!({"type": "task_complete", "turn_id": "b", "root_turn_id": "a", "last_agent_message": "child"})), t0),
            []
        );
        let message = json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Fallback text."}]}});
        p.push_line(&message.to_string(), t0);
        assert_eq!(
            p.push_line(&ev(json!({"type": "task_complete", "turn_id": "a", "root_turn_id": "a", "last_agent_message": null})), t0),
            [TurnEvent::Ended {
                text: "Fallback text.".into()
            }]
        );
        assert_eq!(
            p.push_line(&ev(json!({"type": "task_started"})), t0),
            [TurnEvent::Started]
        );
        assert_eq!(
            p.push_line(
                &ev(json!({"type": "task_complete", "last_agent_message": "Merged it."})),
                t0
            ),
            [TurnEvent::Ended {
                text: "Merged it.".into()
            }]
        );
        p.push_line(&ev(json!({"type": "task_started"})), t0);
        assert_eq!(
            p.push_line(&ev(json!({"type": "turn_aborted"})), t0),
            [TurnEvent::Aborted]
        );
    }

    #[test]
    fn tail_reads_only_new_complete_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        std::fs::write(
            &path,
            assistant("old", Some("end_turn"), text("Old.")) + "\n",
        )
        .unwrap();
        let mut tail = TurnTail::open(&path);
        let t0 = Instant::now();
        assert_eq!(tail.poll(t0), [], "history before the call is skipped");
        let line = json!({"type": "event_msg", "payload": {"type": "task_complete", "last_agent_message": "New."}}).to_string();
        let (head, rest) = line.split_at(10);
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(head.as_bytes()).unwrap();
        assert_eq!(tail.poll(t0 + READ_EVERY), [], "half a line waits");
        f.write_all(format!("{rest}\n").as_bytes()).unwrap();
        assert_eq!(tail.poll(t0 + READ_EVERY / 2), [], "throttled");
        assert_eq!(
            tail.poll(t0 + READ_EVERY * 2),
            [TurnEvent::Ended {
                text: "New.".into()
            }]
        );
    }
}
