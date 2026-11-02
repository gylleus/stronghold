//! Explicit command outcomes and continuation handles, never stdout guessing.
use serde_json::Value;

#[derive(Default)]
pub(super) struct Completion {
    pub success: Option<bool>,
    pub continuation: Option<String>,
}

pub(super) fn parse(value: &Value) -> Completion {
    if let Some(blocks) = value.as_array() {
        let mut known = blocks
            .iter()
            .filter(|b| matches!(b["type"].as_str(), Some("input_text" | "text")))
            .map(|b| parse(&b["text"]))
            .filter(|c| c.success.is_some() || c.continuation.is_some());
        let first = known.next().unwrap_or_default();
        return if known.next().is_none() {
            first
        } else {
            Completion::default()
        };
    }
    if let Some(code) = value["exit_code"]
        .as_i64()
        .or_else(|| value.pointer("/metadata/exit_code").and_then(Value::as_i64))
    {
        return Completion {
            success: Some(code == 0),
            continuation: None,
        };
    }
    if let Some(session) = value["session_id"].as_i64() {
        return Completion {
            success: None,
            continuation: Some(format!("process:{session}")),
        };
    }
    let Some(text) = value.as_str() else {
        return Completion::default();
    };
    if let Ok(json) = serde_json::from_str::<Value>(text) {
        return parse(&json);
    }
    for line in text
        .lines()
        .take_while(|l| !matches!(*l, "Output:" | "Final output:"))
    {
        for prefix in [
            "Process exited with code ",
            "Process exit code: ",
            "Exit code: ",
        ] {
            if let Some(code) = line
                .strip_prefix(prefix)
                .and_then(|s| s.trim().parse::<i64>().ok())
            {
                return Completion {
                    success: Some(code == 0),
                    continuation: None,
                };
            }
        }
        if let Some(id) = line.strip_prefix("Process running with session ID ") {
            return Completion {
                success: None,
                continuation: Some(format!("process:{}", id.trim())),
            };
        }
        if let Some(id) = line.strip_prefix("Script running with cell ID ") {
            return Completion {
                success: None,
                continuation: Some(format!("cell:{}", id.trim())),
            };
        }
    }
    Completion::default()
}
