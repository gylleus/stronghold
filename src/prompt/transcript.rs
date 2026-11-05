use super::*;
use crate::chat::{ChatItem, Transcript};
use serde_json::Value;

pub fn is_prompt_tool(name: &str) -> bool {
    matches!(
        name.rsplit(['.', ':']).next().unwrap_or(name),
        "AskUserQuestion" | "ExitPlanMode" | "request_user_input" | "request_user_input_async"
    )
}

/// Enrich text only after a unique match to the live screen; shortcuts always stay screen-derived.
pub fn parse_pending(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    transcript: Option<&Transcript>,
) -> Option<PendingPrompt> {
    let mut prompt = parse_screen(lines, agent)?;
    if let Some(transcript) = transcript {
        enrich_transcript(&mut prompt, transcript);
    }
    Some(prompt)
}

pub(super) fn enrich_transcript(prompt: &mut PendingPrompt, transcript: &Transcript) {
    if prompt.clipped_start
        || !matches!(prompt.kind, Kind::Question | Kind::MultiSelect | Kind::Plan)
    {
        return;
    }
    let mut candidates = Vec::new();
    for item in transcript.items.iter().rev() {
        if matches!(item, ChatItem::User(_) | ChatItem::VoiceUser(_)) {
            break;
        }
        let ChatItem::Tool(tool) = item else { continue };
        if !is_prompt_tool(&tool.name) {
            continue;
        }
        if tool.result.is_some() && !tool.name.ends_with("request_user_input_async") {
            continue;
        }
        let Some(input) = &tool.input else { continue };
        let mut candidate = prompt.clone();
        let matched = if prompt.kind == Kind::Plan && tool.name.ends_with("ExitPlanMode") {
            super::sources::join_plan(&mut candidate, input)
        } else if prompt.kind != Kind::Plan {
            join_questions(&mut candidate, input)
        } else {
            false
        };
        if matched {
            candidate.source = TextSource::Transcript(tool.id.clone());
            candidates.push(candidate);
        }
    }
    if candidates.len() == 1 {
        *prompt = candidates.remove(0);
    } else {
        let previous = match &prompt.source {
            TextSource::ScreenFallback(reason) => format!("{reason}; "),
            _ => String::new(),
        };
        prompt.source = TextSource::ScreenFallback(format!(
            "{previous}{}",
            if candidates.is_empty() {
                "No matching current tool input"
            } else {
                "Ambiguous tool inputs"
            }
        ));
    }
}

pub(super) fn join_questions(prompt: &mut PendingPrompt, input: &Value) -> bool {
    if !prompt.controls_verified
        || prompt
            .question
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
    {
        return false;
    }
    let Some(questions) = input["questions"].as_array() else {
        return false;
    };
    let candidates: Vec<_> = questions
        .iter()
        .enumerate()
        .filter(|(_, question)| {
            let Some(text) = question["question"]
                .as_str()
                .or_else(|| question["title"].as_str())
            else {
                return false;
            };
            let Some(options) = question["options"].as_array() else {
                return false;
            };
            let visible: Vec<_> = prompt
                .options
                .iter()
                .filter(|o| o.role == OptionRole::Answer)
                .collect();
            (if prompt.clipped_start {
                prose(text).ends_with(&prose(prompt.question.as_deref().unwrap()))
            } else {
                compatible(prompt.question.as_deref().unwrap(), text)
            }) && options.len() == visible.len()
                && visible
                    .iter()
                    .zip(options)
                    .all(|(a, b)| compatible(&a.label, label(b)))
        })
        .collect();
    if candidates.len() != 1 {
        return false;
    }
    let (index, question) = candidates[0];
    prompt.question = Some(
        question["question"]
            .as_str()
            .or_else(|| question["title"].as_str())
            .unwrap()
            .into(),
    );
    prompt.progress.current = Some(index + 1);
    prompt.progress.total = Some(questions.len());
    for (option, full) in prompt
        .options
        .iter_mut()
        .filter(|o| o.role == OptionRole::Answer)
        .zip(question["options"].as_array().unwrap())
    {
        option.label = label(full).into();
        if let Some(description) = full["description"].as_str() {
            option.description = description.into();
        }
        if let Some(preview) = full["preview"].as_str() {
            option.preview = Some(preview.into());
        }
    }
    prompt.answerability = Answerability::Supported;
    true
}

fn label(value: &Value) -> &str {
    value
        .as_str()
        .or_else(|| value["label"].as_str())
        .unwrap_or_default()
}

pub(super) fn compatible(screen: &str, full: &str) -> bool {
    let screen = prose(screen);
    let full = prose(full);
    if let Some(prefix) = screen
        .strip_suffix('…')
        .or_else(|| screen.strip_suffix("..."))
    {
        !prefix.trim().is_empty() && full.starts_with(prefix.trim_end())
    } else {
        screen == full
    }
}
