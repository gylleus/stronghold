use super::Kind;
use serde_json::Value;

pub(super) enum Record {
    Call { id: String, kind: Kind },
    Result { id: String, success: bool },
}

pub(super) fn records(line: &[u8], now_ms: i64) -> Vec<Record> {
    let Ok(v) = serde_json::from_slice::<Value>(line) else {
        return vec![];
    };
    if let Some(at) = v["timestamp"]
        .as_str()
        .and_then(crate::claude::subagents::parse_iso_ms)
        && !(0..=10_000).contains(&now_ms.saturating_sub(at))
    {
        return vec![];
    }
    let mut out = Vec::new();
    let mut call = |id: &Value, name: &Value, input: &Value| {
        if let (Some(id), Some(kind)) = (
            id.as_str(),
            Some(classify(name.as_str().unwrap_or(""), input).unwrap_or(Kind::Stop)),
        ) && !id.is_empty()
        {
            out.push(Record::Call {
                id: id.into(),
                kind,
            });
        }
    };
    if let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) {
        for b in blocks {
            if b["type"] == "tool_use" {
                call(&b["id"], &b["name"], &b["input"]);
            }
        }
        for b in blocks {
            if b["type"] == "tool_result"
                && let Some(id) = b["tool_use_id"].as_str()
            {
                out.push(Record::Result {
                    id: id.into(),
                    success: b["is_error"] != true,
                });
            }
        }
    }
    if v["type"] == "response_item" {
        let p = &v["payload"];
        match p["type"].as_str() {
            Some("function_call" | "custom_tool_call") => {
                let input = p["arguments"]
                    .as_str()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_else(|| p["input"].clone());
                if let (Some(id), Some(kind)) = (
                    p["call_id"].as_str(),
                    Some(classify(p["name"].as_str().unwrap_or(""), &input).unwrap_or(Kind::Stop)),
                ) {
                    out.push(Record::Call {
                        id: id.into(),
                        kind,
                    });
                }
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                if let Some(id) = p["call_id"].as_str() {
                    out.push(Record::Result {
                        id: id.into(),
                        success: successful(&p["output"]) && p["is_error"] != true,
                    });
                }
            }
            _ => {}
        }
    }
    if v.pointer("/message/stop_reason").and_then(Value::as_str) == Some("end_turn")
        || (v["type"] == "event_msg"
            && matches!(
                v["payload"]["type"].as_str(),
                Some("task_complete" | "turn_aborted")
            ))
    {
        out.push(Record::Call {
            id: format!("turn-end-{now_ms}"),
            kind: Kind::Stop,
        });
    }
    out
}

fn successful(output: &Value) -> bool {
    if let Some(blocks) = output.as_array() {
        if blocks.iter().any(|b| {
            b["text"]
                .as_str()
                .is_some_and(|s| s.starts_with("Script running") || s.starts_with("Script failed"))
        }) {
            return false;
        }
        // The code-mode apply_patch adapter acknowledges a successful awaited
        // patch with {}. Only its completed, single-output envelope is accepted;
        // bare {}, empty output and arbitrary scripts remain unknown.
        let empty_ack = blocks.len() == 2
            && blocks[0]["text"]
                .as_str()
                .is_some_and(|s| s.starts_with("Script completed"))
            && blocks[1]["text"].as_str() == Some("{}");
        return empty_ack
            || blocks
                .iter()
                .filter(|b| b["type"] == "input_text" || b["type"] == "text")
                .any(|b| successful(&b["text"]));
    }
    if output["is_error"] == true || output["isError"] == true {
        return false;
    }
    if let Some(code) = output["exit_code"].as_i64().or_else(|| {
        output
            .pointer("/metadata/exit_code")
            .and_then(Value::as_i64)
    }) {
        return code == 0;
    }
    let Some(text) = output.as_str() else {
        return false;
    };
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return successful(&value);
    }
    if text.contains("Script running")
        || text.contains("Error")
        || text.contains("error:")
        || text.contains("failed")
    {
        return false;
    }
    // Rollout tools do not all carry a structured exit code. Require their explicit
    // success marker, never infer a write from arbitrary model-generated text.
    text.contains("Process exited with code 0")
        || text.contains("Process exit code: 0")
        || text.contains("Success. Updated the following files:")
        || text.contains("\"exit_code\":0")
        || text.contains("\"exit_code\": 0")
}

pub(super) fn classify(name: &str, input: &Value) -> Option<Kind> {
    let name = name.strip_prefix("functions.").unwrap_or(name);
    match name {
        "Read" | "read_file" => Some(Kind::Read),
        "Grep" | "Glob" | "List" | "LS" | "list_directory" => Some(Kind::Search),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch" | "write_file"
        | "edit_file" => Some(Kind::Write),
        "Bash" | "exec_command" | "shell_command" | "shell" => {
            let command = input["cmd"]
                .as_str()
                .or_else(|| input["command"].as_str())?;
            super::shell::classify(command)
        }
        "exec" => nested(input.as_str()?),
        _ => None,
    }
}

/// Recognize only a single literal tool invocation, optionally wrapped in text().
/// This is not a JavaScript interpreter: batches, variables and branches are unknown.
fn nested(script: &str) -> Option<Kind> {
    let script = script.trim();
    let script = if script.starts_with("// @exec:") {
        script.split_once('\n')?.1
    } else {
        script
    };
    let script = script.trim().trim_end_matches(';').trim();
    let script = script
        .strip_prefix("text(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(script)
        .trim();
    let script = script.strip_prefix("await ").unwrap_or(script).trim();
    let (name, argument) = script.strip_prefix("tools.")?.split_once('(')?;
    if !matches!(name, "exec_command" | "apply_patch") {
        return None;
    }
    let argument = argument.strip_suffix(')')?.trim();
    let input = if argument.starts_with('{') {
        super::literal::value(argument)?
    } else {
        super::literal::value(argument)?
    };
    classify(name, &input)
}
