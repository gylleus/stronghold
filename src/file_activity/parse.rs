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
        if let (Some(id), Some(kind)) = (id.as_str(), classify(name.as_str().unwrap_or(""), input))
            && !id.is_empty()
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
                    classify(p["name"].as_str().unwrap_or(""), &input),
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
    out
}

fn successful(output: &Value) -> bool {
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
            shell(command)
        }
        "exec" => nested(input.as_str()?),
        _ => None,
    }
}

/// Deliberately small shell grammar. No pipelines, redirections, command
/// substitution or quoted command examples can masquerade as executed tools.
fn shell(command: &str) -> Option<Kind> {
    if command.contains([';', '|', '&', '\n', '>', '<', '`', '$']) {
        return None;
    }
    let mut words = command.split_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    match program {
        "cat" | "head" | "tail" | "less" => Some(Kind::Read),
        "sed" if !words.any(|s| s.starts_with("-i") || s.starts_with("--in-place")) => {
            Some(Kind::Read)
        }
        "rg" | "grep" | "ls" | "tree" => Some(Kind::Search),
        "find" | "fd"
            if !words.any(|s| {
                matches!(
                    s,
                    "-exec"
                        | "-execdir"
                        | "-delete"
                        | "-ok"
                        | "-x"
                        | "-X"
                        | "--exec"
                        | "--exec-batch"
                )
            }) =>
        {
            Some(Kind::Search)
        }
        _ => None,
    }
}

/// Recognize only a single literal tool invocation, optionally wrapped in text().
/// This is not a JavaScript interpreter: batches, variables and branches are unknown.
fn nested(script: &str) -> Option<Kind> {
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
        literal_object(argument)?
    } else {
        serde_json::from_str(argument).ok()?
    };
    classify(name, &input)
}

/// JSON literals with bare identifier keys, the common code-mode tool syntax.
fn literal_object(source: &str) -> Option<Value> {
    let mut json = String::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            json.push_str(source.get(start..i)?);
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &source[start..i];
            if source[i..].trim_start().starts_with(':') {
                json.push_str(&serde_json::to_string(word).ok()?);
            } else if matches!(word, "true" | "false" | "null") {
                json.push_str(word);
            } else {
                return None;
            }
        } else if bytes[i].is_ascii() {
            json.push(bytes[i] as char);
            i += 1;
        } else {
            return None;
        }
    }
    serde_json::from_str(&json).ok()
}
