use super::*;
use crate::chat::transcript::ToolOutcome;
use crate::ui::test_util::{shapes, texts};
use serde_json::json;

fn call(name: &str, input: Value) -> ToolCall {
    ToolCall {
        id: "call".into(),
        name: name.into(),
        input: Some(input),
        result: Some(ToolOutcome {
            text: "private-result".into(),
            is_error: true,
        }),
        auto: false,
    }
}

#[test]
fn tool_subjects_are_short_and_human_readable() {
    for (name, input, expected) in [
        (
            "Read",
            json!({"file_path":"/workspace/docs/mcp.md"}),
            "mcp.md",
        ),
        (
            "mcp__stronghold__spawn_session",
            json!({"prompt":"Long machinery", "name":"Ivar Streamgauge"}),
            "Ivar Streamgauge",
        ),
        (
            "functions.update_plan",
            json!({"plan":[{"step":"First"},{"step":"Second"}]}),
            "2 steps",
        ),
    ] {
        assert_eq!(title(&call(name, input)).summary.as_deref(), Some(expected));
    }
    let mut grep = call("Grep", json!({"pattern":"text"}));
    grep.result = Some(ToolOutcome {
        text: r#"{"numMatches":12}"#.into(),
        is_error: false,
    });
    assert_eq!(title(&grep).summary.as_deref(), Some("12 matches"));
}

#[test]
fn expansion_follows_the_call_within_one_session_and_is_not_persisted() {
    let call = call("Read", json!({"file_path":"mcp.md"}));
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let session = Id::new("session-a");
    let mut header = Rect::NOTHING;
    let mut draw = |scope, row, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(390.0, 800.0))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.push_id(row, |ui| {
                    header = tool_row(ui, scope, &call).rect;
                });
            },
        );
        out.textures_delta.clear();
        (texts(&out), header)
    };
    let (text, header) = draw(session, 0, vec![]);
    assert!(!text.iter().any(|s| s.contains("private-result")));
    let at = header.center();
    for pressed in [true, false] {
        draw(
            session,
            0,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
    assert!(
        draw(session, 3, vec![])
            .0
            .iter()
            .any(|s| s.contains("private-result")),
        "inserting a preceding row keeps this call expanded"
    );
    assert!(
        !draw(Id::new("session-b"), 3, vec![])
            .0
            .iter()
            .any(|s| s.contains("private-result"))
    );
    assert!(
        draw(session, 3, vec![])
            .0
            .iter()
            .any(|s| s.contains("private-result"))
    );
    let saved = ctx.memory(|memory| ron::to_string(memory).unwrap());
    ctx.memory_mut(|memory| *memory = ron::from_str(&saved).unwrap());
    assert!(
        !draw(session, 3, vec![])
            .0
            .iter()
            .any(|s| s.contains("private-result")),
        "restarting resets expansion"
    );
}

#[test]
fn closed_groups_mark_errors_and_keep_details_hidden() {
    let failed = call("Read", json!({"file_path":"mcp.md"}));
    let mut running = call("Bash", json!({"command":"cargo test"}));
    running.id = "running".into();
    running.result = None;
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut danger = Color32::TRANSPARENT;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        danger = tokens::of(ui).p.danger;
        tool_group(ui, Id::new("session"), &[&failed, &running]);
    });
    out.textures_delta.clear();
    let text = texts(&out);
    assert!(text.contains(&"2 tool calls · 1 failed · 1 running".into()));
    assert!(
        !text
            .iter()
            .any(|s| s.contains("private-result") || s == "Input" || s == "Read")
    );
    assert!(shapes(&out).iter().any(|shape| matches!(shape, egui::Shape::Text(t) if t.galley.text() == icons::X.to_string() && t.fallback_color == danger)));
}
