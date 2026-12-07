//! Read-only presence, plus context on status and notification receipts.
use super::tools::ToolOutput;
use serde_json::{Value, json};
use std::path::Path;

pub fn definition() -> Value {
    json!({
        "name": "karl_status",
        "title": "Karl's presence",
        "description": format!("Read Karl's manual presence (state, note, since, back_at), including while Stronghold is closed. Times are RFC 3339; missing state is unknown. This tool cannot set presence. {}", crate::presence::RULES),
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
        "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
    })
}

pub fn read(path: Option<&Path>) -> ToolOutput {
    let loaded = path
        .map(crate::presence::load)
        .unwrap_or_else(|| Ok(Default::default()));
    let (presence, error) = match loaded {
        Ok(p) => (p, None),
        Err(e) => (Default::default(), Some(e)),
    };
    let mut value = json!(presence);
    if let Some(error) = &error {
        value["read_error"] = json!(error);
    }
    ToolOutput {
        text: format!(
            "Karl's presence (manually set): {}\n{}",
            value,
            crate::presence::RULES
        ),
        structured: Some(value),
        is_error: error.is_some(),
    }
}

pub fn append(path: Option<&Path>, output: &mut ToolOutput) {
    let presence = read(path);
    output.text.push_str(&format!("\n\n{}", presence.text));
    // Preserve the action's success/error: failing to read presence must never imply
    // that a delivered report needs resending.
    if let Some(Value::Object(fields)) = output.structured.as_mut() {
        fields.insert("karl_status".into(), presence.structured.unwrap());
    }
}
