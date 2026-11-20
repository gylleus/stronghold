use serde_json::Value;

use super::tools::bare_name;
use crate::chat::transcript::ToolCall;

/// Whether [`text`] has a message for `call`, without building it.
pub(super) fn is_message(call: &ToolCall) -> bool {
    let Some(input) = &call.input else {
        return false;
    };
    match bare_name(&call.name) {
        "AskUserQuestion" | "request_user_input" | "request_user_input_async" => {
            input["questions"].is_array()
        }
        "ExitPlanMode" | "ask_user" => true,
        "TodoWrite" | "update_plan" => input["todos"].is_array() || input["plan"].is_array(),
        _ => false,
    }
}

/// Human-facing tool messages remain conversation content after the live card disappears.
pub(super) fn text(call: &ToolCall) -> Option<String> {
    if !is_message(call) {
        return None;
    }
    let name = bare_name(&call.name);
    let input = call.input.as_ref()?;
    let mut out = String::new();
    match name {
        "AskUserQuestion" | "request_user_input" | "request_user_input_async" => {
            out.push_str("**Question**\n\n");
            for question in input["questions"].as_array()? {
                if let Some(title) = question["question"]
                    .as_str()
                    .or_else(|| question["title"].as_str())
                {
                    out.push_str(title);
                    out.push_str("\n\n");
                }
                if let Some(options) = question["options"].as_array() {
                    for option in options {
                        let label = option
                            .as_str()
                            .or_else(|| option["label"].as_str())
                            .unwrap_or("");
                        out.push_str(&format!("- {label}"));
                        if let Some(description) = option["description"].as_str() {
                            out.push_str(&format!(": {description}"));
                        }
                        out.push('\n');
                        if let Some(preview) = option["preview"].as_str() {
                            out.push_str(&format!("\n~~~~text\n{preview}\n~~~~\n\n"));
                        }
                    }
                    out.push('\n');
                }
            }
        }
        "ExitPlanMode" => {
            out.push_str("**Plan**\n\n");
            if let Some(plan) = input["plan"].as_str() {
                out.push_str(plan);
            } else if let Some((_, plan)) = call
                .result
                .as_ref()
                .and_then(|r| r.text.split_once("## Approved Plan:"))
            {
                out.push_str(plan.trim());
            } else {
                out.push_str("Plan text was not recorded in this tool call.");
            }
            out.push_str("\n\n");
        }
        "ask_user" => {
            out.push_str("**Question**\n\n");
            for field in [
                "question", "context", "summary", "message", "body", "action", "url",
            ] {
                if let Some(value) = input[field].as_str() {
                    out.push_str(value);
                    out.push_str("\n\n");
                }
            }
            if let Some(options) = input["options"].as_array() {
                for option in options {
                    if let Some(value) = option.as_str() {
                        out.push_str(&format!("- {value}\n"));
                    }
                }
            }
        }
        "TodoWrite" | "update_plan" => {
            out.push_str("**Tasks**\n\n");
            for item in input["todos"]
                .as_array()
                .or_else(|| input["plan"].as_array())?
            {
                let label = item["content"]
                    .as_str()
                    .or_else(|| item["step"].as_str())
                    .unwrap_or("");
                let status = item["status"].as_str().unwrap_or("pending");
                out.push_str(&format!(
                    "- {} {label} · {status}\n",
                    if status == "completed" { "☑" } else { "☐" }
                ));
            }
            return Some(out);
        }
        _ => return None,
    }
    if let Some(result) = &call.result {
        if result.is_error
            && matches!(name, "ExitPlanMode" | "AskUserQuestion")
            && result
                .text
                .starts_with("The user doesn't want to proceed with this tool use.")
        {
            out.push_str(if name == "ExitPlanMode" {
                "**Not approved**\n\n"
            } else {
                "**Not answered**\n\n"
            });
            let feedback = result
                .text
                .split_once("To tell you how to proceed, the user said:\n")
                .map(|(_, text)| {
                    text.split("\n\nNote: The user's next message")
                        .next()
                        .unwrap_or(text)
                        .trim()
                })
                .unwrap_or("The user chose not to proceed.");
            out.push_str(feedback);
            return Some(out);
        }
        out.push_str(if result.is_error {
            "**Error**\n\n"
        } else if name == "ExitPlanMode" {
            "**Plan response**\n\n"
        } else {
            "**Response**\n\n"
        });
        if name == "ExitPlanMode" && result.text.contains("## Approved Plan:") {
            out.push_str(
                result
                    .text
                    .split("## Approved Plan:")
                    .next()
                    .unwrap_or_default()
                    .trim(),
            );
        } else {
            out.push_str(&result_text(
                &result.text,
                name == "request_user_input_async",
            ));
        }
    } else {
        out.push_str("*No response recorded yet.*");
    }
    Some(out)
}

fn result_text(text: &str, queued_question: bool) -> String {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return text.to_owned();
    };
    if queued_question && value["accepted"] == true {
        return "Question queued; the reply will appear in the conversation.".into();
    }
    if let Some(answers) = value["answers"].as_object() {
        return answers
            .iter()
            .map(|(id, answer)| {
                let values = answer["answers"]
                    .as_array()
                    .map(|v| {
                        v.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_else(|| answer.to_string());
                format!("{id}: {values}")
            })
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    if let Some(content) = value["content"].as_array() {
        return content
            .iter()
            .filter_map(|v| v["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::transcript::ToolOutcome;
    use serde_json::json;

    #[test]
    fn rejected_plans_and_questions_show_feedback_but_tool_failures_stay_errors() {
        let mut call = ToolCall {
            id: "rejected".into(), name: "ExitPlanMode".into(),
            input: Some(json!({"plan":"Use blue.txt", "questions":[{"question":"Which file?"}]})),
            result: Some(ToolOutcome { is_error: true, text: "The user doesn't want to proceed with this tool use. The tool use was rejected. To tell you how to proceed, the user said:\nUse green.txt instead of blue.txt. Do not implement yet.\n\nNote: The user's next message may contain a correction or preference.".into() }),
            auto: false,
        };
        let rendered = text(&call).unwrap();
        assert!(rendered.contains(
            "**Not approved**\n\nUse green.txt instead of blue.txt. Do not implement yet."
        ));
        assert!(!rendered.contains("**Error**"));
        call.name = "AskUserQuestion".into();
        assert!(text(&call).unwrap().contains("**Not answered**"));
        for name in ["ExitPlanMode", "AskUserQuestion"] {
            call.name = name.into();
            call.result.as_mut().unwrap().text = "Tool execution failed: disconnected".into();
            assert!(
                text(&call)
                    .unwrap()
                    .contains("**Error**\n\nTool execution failed: disconnected")
            );
        }
    }

    #[test]
    fn provider_questions_keep_options_and_actual_answers() {
        let mut call = ToolCall {
            id: "q".into(),
            name: "request_user_input".into(),
            input: Some(
                json!({"questions":[{"question":"Which color?", "options":[{"label":"Blue","description":"Cool"}]}]}),
            ),
            result: Some(ToolOutcome {
                text: r#"{"answers":{"color":{"answers":["Blue","user_note: calm"]}}}"#.into(),
                is_error: false,
            }),
            auto: false,
        };
        let rendered = text(&call).unwrap();
        assert!(
            rendered.contains("Which color?")
                && rendered.contains("Blue: Cool")
                && rendered.contains("color: Blue, user_note: calm")
        );
        call.name = "functions.request_user_input_async".into();
        call.result.as_mut().unwrap().text = r#"{"accepted":true}"#.into();
        assert!(text(&call).unwrap().contains("Question queued"));
    }

    #[test]
    fn plan_with_empty_input_uses_recorded_approved_plan() {
        let call = ToolCall {
            id: "p".into(),
            name: "ExitPlanMode".into(),
            input: Some(json!({})),
            result: Some(ToolOutcome {
                text: "Approved.\n\n## Approved Plan:\n# My plan\n\nKeep it whole.".into(),
                is_error: false,
            }),
            auto: false,
        };
        let rendered = text(&call).unwrap();
        assert_eq!(rendered.matches("# My plan").count(), 1);
        assert!(rendered.contains("Keep it whole."));
    }

    #[test]
    fn reports_and_other_tools_use_collapsible_rows() {
        let mut call = ToolCall {
            id: "r".into(),
            name: "mcp__stronghold__report_to_karl".into(),
            input: Some(json!({"summary":"Ready to review", "action":"Reopen Stronghold"})),
            result: None,
            auto: false,
        };
        assert!(text(&call).is_none());
        call.name = "Bash".into();
        assert!(text(&call).is_none());
    }
}
