use super::*;
use serde_json::Value;
use std::{path::Path, time::Duration};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HookPrompt {
    pub session_id: String,
    pub hook_event_name: String,
    pub tool_name: String,
    pub tool_input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ExpectedPrompt {
    pub tool_name: String,
    pub tool_input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

impl HookPrompt {
    pub fn expected(&self) -> Option<ExpectedPrompt> {
        (self.hook_event_name == "PermissionRequest"
            || (self.hook_event_name == "PreToolUse"
                && matches!(self.tool_name.as_str(), "AskUserQuestion" | "ExitPlanMode")))
        .then(|| ExpectedPrompt {
            tool_name: self.tool_name.clone(),
            tool_input: self.tool_input.clone(),
            cwd: self.cwd.clone(),
        })
    }
}

/// Only mapped live sessions may supply sources. Retain concurrent subagent requests.
pub fn load_hooks(source: &TranscriptRef, directory: &Path) -> Vec<HookPrompt> {
    let Some(session) = source.path.file_stem().and_then(|s| s.to_str()) else {
        return vec![];
    };
    if session.is_empty()
        || !session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return vec![];
    }
    let directory = directory.join("pending-prompts").join(session);
    let Ok(files) = std::fs::read_dir(directory) else {
        return vec![];
    };
    let mut files: Vec<_> = files
        .flatten()
        .filter_map(|f| {
            let m = f.metadata().ok()?;
            let modified = m.modified().ok()?;
            (m.is_file()
                && f.path().extension().is_some_and(|e| e == "json")
                && modified.elapsed().ok()? < Duration::from_secs(86_400))
            .then_some((modified, f.path()))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files
        .into_iter()
        .take(16)
        .filter_map(|(_, path)| {
            let hook: HookPrompt = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            (hook.session_id == session).then_some(hook)
        })
        .collect()
}

pub fn is_prompt_tool(name: &str) -> bool {
    matches!(
        name.rsplit(['.', ':']).next().unwrap_or(name),
        "AskUserQuestion" | "ExitPlanMode" | "request_user_input" | "request_user_input_async"
    )
}

/// Exactly one distinct input must verify; duplicate hooks for the same call are harmless.
pub fn resolve(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    sources: &[ExpectedPrompt],
) -> Option<PendingPrompt> {
    if lines.iter().all(|r| r.trim().is_empty()) {
        return None;
    }
    let mut matches = vec![];
    for expected in sources {
        if matches
            .iter()
            .any(|p: &PendingPrompt| p.expected.as_ref() == Some(expected))
        {
            continue;
        }
        if let Ok(p) = verify(lines, agent, expected) {
            matches.push(p);
        }
    }
    match matches.len() {
        1 => matches.pop(),
        0 => parse_screen(lines, agent),
        _ => Some(screen::screen_only(
            lines,
            agent,
            "Multiple distinct structured inputs match",
        )),
    }
}

pub(super) fn load_sources(agent: &AgentIdentity, source: &TranscriptRef) -> Vec<ExpectedPrompt> {
    match agent {
        AgentIdentity::Claude => load_hooks(source, &crate::claude::hook::data_dir())
            .iter()
            .filter_map(HookPrompt::expected)
            .collect(),
        AgentIdentity::Codex => load_rollout(&source.path).unwrap_or_default(),
        _ => vec![],
    }
}

pub fn load_pending(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    source: Option<&TranscriptRef>,
) -> Option<PendingPrompt> {
    let sources = agent
        .zip(source)
        .map(|(a, s)| load_sources(a, s))
        .unwrap_or_default();
    resolve(lines, agent, &sources)
}

// Read raw calls: display-history truncation must not change the approval token.
fn load_rollout(path: &Path) -> Option<Vec<ExpectedPrompt>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut calls: Vec<(String, ExpectedPrompt)> = vec![];
    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let p = &record["payload"];
        match (record["type"].as_str(), p["type"].as_str()) {
            (Some("event_msg"), Some("task_started" | "task_complete" | "turn_aborted")) => {
                calls.clear()
            }
            (Some("response_item"), Some("message")) if p["role"] == "user" => calls.clear(),
            (Some("response_item"), Some("function_call" | "custom_tool_call")) => {
                let Some(name) = p["name"].as_str() else {
                    continue;
                };
                let name = name.rsplit(['.', ':']).next().unwrap_or(name);
                if !matches!(
                    name,
                    "request_user_input" | "request_user_input_async" | "exec" | "exec_command"
                ) {
                    continue;
                }
                let input = if p["type"] == "function_call" {
                    serde_json::from_str(p["arguments"].as_str().unwrap_or("")).ok()
                } else {
                    p["input"].as_str().map(|s| serde_json::json!({"input":s}))
                };
                if let (Some(input), Some(id)) = (input, p["call_id"].as_str()) {
                    calls.push((
                        id.into(),
                        ExpectedPrompt {
                            tool_name: name.into(),
                            tool_input: input,
                            cwd: None,
                        },
                    ));
                }
            }
            (Some("response_item"), Some("function_call_output" | "custom_tool_call_output")) => {
                let output = p["output"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .unwrap_or_else(|| p["output"].clone());
                calls.retain(|(id, call)| {
                    p["call_id"] != *id
                        || (call.tool_name == "request_user_input_async"
                            && output["accepted"] == true)
                });
            }
            _ => {}
        }
    }
    Some(
        calls
            .into_iter()
            .rev()
            .take(16)
            .map(|(_, call)| call)
            .collect(),
    )
}

/// Accept only a single literal exec call; never evaluate rollout code or guess computed arguments.
pub(super) fn command_input(expected: &ExpectedPrompt) -> Option<Value> {
    if expected.tool_name == "exec_command" {
        return Some(expected.tool_input.clone());
    }
    let code = expected.tool_input["input"].as_str()?.trim();
    let code = code
        .strip_prefix("text(await tools.exec_command(")?
        .strip_suffix(");")?
        .strip_suffix(')')?
        .trim();
    let mut rest = code.strip_prefix('{')?.trim();
    let mut object = serde_json::Map::new();
    loop {
        if let Some(end) = rest.strip_prefix('}') {
            return end.trim().is_empty().then_some(Value::Object(object));
        }
        let (key, after) = rest.split_once(':')?;
        let key = key.trim().trim_matches('"');
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        let mut values =
            serde_json::Deserializer::from_str(after.trim_start()).into_iter::<Value>();
        let value = values.next()?.ok()?;
        if object.insert(key.into(), value).is_some() {
            return None;
        }
        rest = after.trim_start().get(values.byte_offset()..)?.trim_start();
        if let Some(next) = rest.strip_prefix(',') {
            rest = next.trim_start();
        } else if !rest.starts_with('}') {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rollout_sources_follow_pending_call_and_turn_lifetimes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let call = |name: &str, id: &str| json!({"type":"response_item","payload":{"type":"function_call","name":name,"call_id":id,"arguments":"{\"questions\":[{\"title\":\"Question?\",\"options\":[\"A\",\"B\"]}]}"}});
        let result = |id: &str| json!({"type":"response_item","payload":{"type":"function_call_output","call_id":id,"output":"{\"accepted\":true}"}});
        let write = |records: Vec<Value>| {
            std::fs::write(
                &path,
                records
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .unwrap()
        };
        write(vec![
            call("request_user_input", "sync"),
            call("request_user_input_async", "async"),
            result("async"),
        ]);
        assert_eq!(load_rollout(&path).unwrap().len(), 2);
        let mut rejected = result("async");
        rejected["payload"]["output"] = json!("{\"accepted\":false}");
        write(vec![call("request_user_input_async", "async"), rejected]);
        assert!(load_rollout(&path).unwrap().is_empty());
        write(vec![call("request_user_input", "sync"), result("sync")]);
        assert!(load_rollout(&path).unwrap().is_empty());
        for event in ["task_complete", "turn_aborted", "task_started"] {
            write(vec![
                call("request_user_input_async", "async"),
                result("async"),
                json!({"type":"event_msg","payload":{"type":event}}),
            ]);
            assert!(load_rollout(&path).unwrap().is_empty());
        }
        write(vec![
            call("request_user_input_async", "async"),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"send_user_message_question_reply"}]}}),
        ]);
        assert!(load_rollout(&path).unwrap().is_empty());
        let code = format!(
            "text(await tools.exec_command({{cmd:{},sandbox_permissions:\"require_escalated\"}}));",
            json!("x".repeat(12_000))
        );
        write(vec![
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"cmd","input":code}}),
        ]);
        assert_eq!(load_rollout(&path).unwrap()[0].tool_input["input"], code);
    }
}
