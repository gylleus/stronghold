//! Milestone override, attributed only to the caller's terminal.
use crate::mcp::{backend::Control, review::ReviewEnv, tools::ToolOutput};
use serde_json::{Value, json};

pub fn definition() -> Value {
    json!({"name":"set_status","description":"Set your dwarf's short where-I-am summary: current step, waiting on, next. Call at milestones. Overrides automatic summaries for 15 minutes; an empty summary restores automatic updates immediately. Local display only; does not notify Karl or message anyone.","inputSchema":{"type":"object","properties":{"summary":{"type":"string","maxLength":480}},"required":["summary"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}})
}

pub fn call(control: &mut dyn Control, env: &ReviewEnv, args: &Value) -> ToolOutput {
    let result = (|| -> Result<Value, String> {
        let text = args["summary"].as_str().ok_or("summary must be a string")?;
        if text.chars().count() > 480 || text.lines().count() > 3 {
            return Err("Use at most 480 characters and 3 lines".into());
        }
        let mut report = crate::agent_reports::Report::new(
            &json!({"kind":"done","summary":"status identity"}),
            env.origin.clone(),
            crate::control::server::now_ms(),
        )?;
        crate::mcp::king_inbox::resolve_label(control, &mut report);
        let handle = report
            .node_id
            .strip_prefix("term:")
            .or(env.origin.terminal_handle.as_deref())
            .ok_or("Cannot resolve caller terminal")?;
        let root = env
            .agent_reports
            .as_ref()
            .and_then(|p| p.parent())
            .ok_or("No data directory")?
            .join("status-summaries");
        let text = super::bounded(text);
        let cleared = text.is_empty();
        let now = crate::control::server::now_ms();
        super::update(&root, handle, |c| {
            c.explicit = (!text.is_empty()).then_some(super::Summary {
                text,
                updated_at_ms: now,
                source: "agent".into(),
            });
            if c.explicit.is_none() {
                c.attempted_at_ms = 0;
            }
        })
        .map_err(|e| e.to_string())?;
        Ok(
            json!({"outcome":"recorded","handle":handle,"override_minutes":if cleared { 0 } else { 15 }}),
        )
    })();
    match result {
        Ok(value) => ToolOutput {
            text: if value["override_minutes"] == 0 {
                "Automatic status updates restored."
            } else {
                "Status updated for 15 minutes."
            }
            .into(),
            structured: Some(value),
            is_error: false,
        },
        Err(e) => ToolOutput {
            text: e,
            structured: None,
            is_error: true,
        },
    }
}
