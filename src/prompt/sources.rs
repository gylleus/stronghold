use std::{path::Path, time::Duration};

use serde_json::Value;

use super::*;
use crate::chat::Transcript;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HookPrompt {
    pub session_id: String,
    pub hook_event_name: String,
    pub tool_name: String,
    pub tool_input: Value,
}

/// Call only for a mapped, live session. Ended sessions are not eligible sources.
pub fn load_hook(source: &TranscriptRef, directory: &Path) -> Option<HookPrompt> {
    let session = source.path.file_stem()?.to_str()?;
    if !session
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let path = directory
        .join("pending-prompts")
        .join(format!("{session}.json"));
    let metadata = std::fs::metadata(&path).ok()?;
    if metadata.modified().ok()?.elapsed().ok()? > Duration::from_secs(86_400) {
        return None;
    }
    let record: HookPrompt = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (record.session_id == session).then_some(record)
}

/// Hook, then current transcript, then screen; the fingerprint is never recomputed.
pub fn enrich(
    mut prompt: PendingPrompt,
    hook: Option<&HookPrompt>,
    transcript: Option<&Transcript>,
) -> PendingPrompt {
    if !prompt.controls_verified {
        return prompt;
    }
    if prompt.agent == Some(AgentIdentity::Claude)
        && let Some(record) = hook
    {
        if join_hook(&mut prompt, record) {
            prompt.source = TextSource::Hook(record.session_id.clone());
            return prompt;
        }
        prompt.source =
            TextSource::ScreenFallback("Hook tool or visible text did not match".into());
    }
    if let Some(transcript) = transcript {
        super::transcript::enrich_transcript(&mut prompt, transcript);
    }
    prompt
}

fn join_hook(prompt: &mut PendingPrompt, record: &HookPrompt) -> bool {
    if !matches!(
        record.hook_event_name.as_str(),
        "PreToolUse" | "PermissionRequest"
    ) {
        return false;
    }
    match (prompt.kind, record.tool_name.as_str()) {
        (Kind::Question | Kind::MultiSelect, "AskUserQuestion") => {
            super::transcript::join_questions(prompt, &record.tool_input)
        }
        (Kind::Plan, "ExitPlanMode") => join_plan(prompt, &record.tool_input),
        (Kind::Permission, "Bash")
            if !prompt.clipped && record.hook_event_name == "PermissionRequest" =>
        {
            let Some(subject) = prompt.permission.as_mut() else {
                return false;
            };
            let Some(visible) = subject.command.as_deref() else {
                return false;
            };
            let Some(full) = record.tool_input["command"].as_str() else {
                return false;
            };
            let visible = visible
                .lines()
                .map(|r| r.trim_start().strip_prefix("│ ").unwrap_or(r))
                .collect::<Vec<_>>()
                .join("\n");
            if !super::transcript::compatible(&visible, full) {
                return false;
            }
            subject.command = Some(full.into());
            true
        }
        _ => false,
    }
}

pub(super) fn join_plan(prompt: &mut PendingPrompt, input: &Value) -> bool {
    if !prompt.controls_verified {
        return false;
    }
    let Some(full) = input["plan"].as_str() else {
        return false;
    };
    let Some(visible) = prompt.plan.as_deref() else {
        return false;
    };
    if prompt.clipped_start {
        let Some(footer) = prompt.plan_path.as_deref() else {
            return false;
        };
        let Some(path) = input["planFilePath"].as_str() else {
            return false;
        };
        let relative = footer.strip_prefix("~/").unwrap_or(footer);
        let same_path = path == footer
            || (!relative.starts_with('/') && path.ends_with(&format!("/{relative}")));
        if !same_path || !plan_matches(visible, full, true) {
            return false;
        }
    } else if !plan_matches(visible, full, false) {
        return false;
    }
    prompt.plan = Some(full.into());
    prompt.answerability = Answerability::Supported;
    true
}

fn plan_matches(visible: &str, full: &str, suffix: bool) -> bool {
    fn rendered(text: &str) -> String {
        use pulldown_cmark::{Event, Parser};
        let mut result = String::new();
        for event in Parser::new(text) {
            match event {
                Event::Text(text) | Event::Code(text) => result.push_str(&text),
                Event::SoftBreak | Event::HardBreak | Event::End(_) => result.push(' '),
                _ => {}
            }
        }
        result
    }
    let visible = rendered(visible);
    let full = rendered(full);
    !prose(&visible).is_empty()
        && if suffix {
            prose(&full).ends_with(&prose(&visible))
        } else {
            super::transcript::compatible(&visible, &full)
        }
}

pub fn load_pending(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    source: Option<&TranscriptRef>,
) -> Option<PendingPrompt> {
    let prompt = parse_screen(lines, agent)?;
    let Some(source) = source else {
        return Some(prompt);
    };
    let hook = (agent == Some(&AgentIdentity::Claude))
        .then(|| load_hook(source, &crate::claude::hook::data_dir()))
        .flatten();
    let joined = enrich(prompt, hook.as_ref(), None);
    if matches!(joined.source, TextSource::Hook(_)) {
        return Some(joined);
    }
    if !matches!(joined.kind, Kind::Question | Kind::MultiSelect | Kind::Plan) {
        return Some(joined);
    }
    let transcript = crate::chat::history::load(&source.path).ok();
    Some(enrich(joined, None, transcript.as_ref()))
}
