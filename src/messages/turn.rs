//! Replay from a durable pre-send cursor. Only a user record (not a queue
//! operation, summary, tool output or assistant echo) starts the answer.
//! Keep TurnParser's Claude block coalescing and Codex final-text fallback.
use super::*;
use crate::voice::call::turns::{SETTLE, TurnEvent, TurnParser};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Seek, SeekFrom},
    time::Instant,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Cursor {
    pub session: String,
    pub path: PathBuf,
    pub offset: u64,
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct Receipt {
    pub queued: bool,
    pub started_at: Option<i64>,
    pub read_at: Option<i64>,
    pub end: Option<TurnEvent>,
    pub reports: Vec<String>,
    pub ended_at: Option<i64>,
    pub answer_key: Option<String>,
}

fn text(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return Some(s.to_owned());
    }
    let blocks = v.as_array()?;
    let texts: Vec<_> = blocks
        .iter()
        .filter(|b| matches!(b["type"].as_str(), Some("text" | "input_text")))
        .filter_map(|b| b["text"].as_str())
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}
// Claude Code records multiline pastes with an ID on *both* tags. Match
// only a complete wrapper so a quotation inside another prompt cannot count.
fn matches_prompt(input: &str, needle: &str, claude: bool) -> bool {
    let input = input.trim();
    let needle = needle.trim();
    if input == needle {
        return true;
    }
    if !claude {
        return false;
    }
    let Some((id, rest)) = input
        .strip_prefix("<pasted_content id=\"")
        .and_then(|s| s.split_once("\">\n"))
    else {
        return false;
    };
    !id.is_empty()
        && id.bytes().all(|c| c.is_ascii_digit())
        && rest
            .strip_suffix(&format!("\n</pasted_content id=\"{id}\">"))
            .is_some_and(|body| body.trim() == needle)
}

fn prompt(v: &Value) -> Option<String> {
    let p = &v["payload"];
    match v["type"].as_str()? {
        "user" => text(&v["message"]["content"]),
        "attachment"
            if v["attachment"]["type"] == "queued_command"
                && v["attachment"]["commandMode"] != "task-notification" =>
        {
            text(&v["attachment"]["prompt"])
        }
        "event_msg" if p["type"] == "user_message" => text(&p["message"]),
        "response_item" if p["type"] == "message" && p["role"] == "user" => text(&p["content"]),
        _ => None,
    }
}
fn report(block: &Value) -> Option<String> {
    let name = block["name"].as_str()?;
    let key = if name.ends_with("report_to_karl") {
        "summary"
    } else if name.ends_with("ask_user") {
        "question"
    } else {
        return None;
    };
    let args: Value = if let Some(s) = block["arguments"].as_str() {
        serde_json::from_str(s).ok()?
    } else {
        block["input"].clone()
    };
    Some(args[key].as_str()?.trim().to_owned())
}
fn timestamp(v: &Value) -> Option<i64> {
    v["timestamp"]
        .as_str()
        .and_then(crate::orca::parse_timestamp_ms)
        .or_else(|| v["timestamp"].as_i64())
}

impl Cursor {
    pub fn scan(&self, needle: &str, since: i64, now: i64) -> io::Result<Receipt> {
        let file = fs::File::open(&self.path)?;
        let metadata = file.metadata()?;
        let mut reader = BufReader::new(file);
        // A replaced/truncated file cannot prove that a later turn is the
        // answer. Look for the original input again, with its time bound.
        let start = if metadata.len() < self.offset {
            0
        } else {
            self.offset
        };
        reader.seek(SeekFrom::Start(start))?;
        let mut receipt = Receipt::default();
        let mut parser = TurnParser::new();
        let instant = Instant::now();
        let mut line = String::new();
        let mut turn = None;
        let mut last_time = None;
        let mut position = start;
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                break;
            }
            position += line.len() as u64;
            if !line.ends_with('\n') {
                return Ok(receipt);
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if v["isSidechain"] == true {
                continue;
            }
            let p = &v["payload"];
            let typ = v["type"].as_str().unwrap_or_default();
            let event = p["type"].as_str().unwrap_or_default();
            let tid = p["turn_id"].as_str();
            if tid
                .zip(p["root_turn_id"].as_str())
                .is_some_and(|(t, r)| t != r)
            {
                continue;
            }
            let foreign = v["sessionId"]
                .as_str()
                .or_else(|| (typ == "session_meta").then(|| p["id"].as_str()).flatten())
                .is_some_and(|id| id != self.session);
            if foreign {
                if receipt.read_at.is_some() {
                    receipt.end = Some(TurnEvent::Aborted);
                }
                break;
            }
            if v["isCompactSummary"] == true
                || v["subtype"] == "compact_boundary"
                || typ == "compacted"
                || event == "context_compacted"
            {
                continue;
            }
            if v["isMeta"] == true || p["channel"] == "analysis" || p["phase"] == "commentary" {
                continue;
            }
            let tool_result = typ == "user"
                && v["message"]["content"]
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "tool_result"));
            if tool_result || v["isApiErrorMessage"] == true {
                continue;
            }
            // Claude records mid-turn prompts as queued_command attachments.
            // A new top-level prompt belongs to another turn, even when the
            // previous one failed without a closing record.
            if receipt.read_at.is_some() && typ == "user" {
                receipt.end = Some(parser.poll(instant + SETTLE).unwrap_or(TurnEvent::Aborted));
                break;
            }
            let at = timestamp(&v);
            if typ == "queue-operation" && receipt.read_at.is_none() {
                if text(&v["content"]).is_some_and(|s| matches_prompt(&s, needle, true))
                    && at.is_none_or(|t| t >= since)
                {
                    match v["operation"].as_str() {
                        Some("enqueue") => receipt.queued = true,
                        Some("remove") => receipt.queued = false,
                        _ => {}
                    }
                }
                continue;
            }
            if receipt.read_at.is_none()
                && let Some(input) = prompt(&v)
            {
                if !matches_prompt(&input, needle, matches!(typ, "user" | "attachment"))
                    || at.is_some_and(|t| t < since)
                    || (start == 0 && self.offset != 0 && at.is_none())
                {
                    continue;
                }
                receipt.queued = false;
                receipt.started_at = at;
                receipt.read_at = Some(at.unwrap_or(now));
                if tid.is_some() {
                    turn = tid.map(str::to_owned);
                }
            }
            if receipt.read_at.is_none() {
                if event == "task_started" {
                    turn = tid.map(str::to_owned);
                }
                continue;
            }
            if tid.zip(turn.as_deref()).is_some_and(|(t, old)| t != old) {
                if matches!(event, "task_complete" | "turn_aborted") {
                    continue;
                }
                receipt.end = Some(TurnEvent::Aborted);
                break;
            }
            if typ == "session_meta"
                || (event == "task_started" && (turn.is_none() || tid.is_none()))
            {
                receipt.end = Some(TurnEvent::Aborted);
                break;
            }
            if typ == "event_msg" && event == "mcp_tool_call_begin" {
                let invocation = &p["invocation"];
                receipt.reports.extend(report(
                    &serde_json::json!({"name":invocation["tool"],"input":invocation["arguments"]}),
                ));
            }
            if typ == "assistant" {
                receipt.reports.extend(
                    v["message"]["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|b| b["type"] == "tool_use")
                        .filter_map(report),
                );
            } else if typ == "response_item" && event == "function_call" {
                receipt.reports.extend(report(p));
            }
            // The same end record is visible from every input cursor in the turn.
            if (typ == "assistant" && v["message"]["stop_reason"] == "end_turn")
                || (typ == "event_msg" && event == "task_complete")
            {
                receipt.answer_key = Some(format!("turn:{}:{position}", self.session));
            }
            last_time = at.or(last_time);
            if let Some(end) = parser
                .push_line(&line, instant)
                .into_iter()
                .find(|e| *e != TurnEvent::Started)
            {
                receipt.end = Some(end);
                break;
            }
        }
        if receipt.end.is_none()
            && metadata
                .modified()?
                .elapsed()
                .is_ok_and(|age| age >= SETTLE)
        {
            receipt.end = parser.poll(instant + SETTLE);
        }
        if receipt.end.is_some() {
            receipt.ended_at = last_time;
        }
        Ok(receipt)
    }
}
