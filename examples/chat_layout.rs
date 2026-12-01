//! Synthetic King chat, rendered entirely offscreen for layout regression evidence.
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use serde_json::json;
use stronghold::chat::transcript::{ToolCall, ToolOutcome};
use stronghold::{
    chat::{ChatItem, SessionState, Transcript},
    ui::{
        chat::{ChatPanelState, ChatView, chat_ui},
        theme,
    },
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    for target in [
        "chat-900",
        "chat-390",
        "tools-390",
        "details-390",
        "streaming-390",
        "resized-900",
    ] {
        capture_scenario(&gpu, &out, target);
    }
}

fn capture_scenario(gpu: &headless::Gpu, out: &str, target: &str) {
    let ctx = egui::Context::default();
    theme::install(&ctx);

    ctx.set_theme(egui::Theme::Dark);
    let mut state = ChatPanelState::default();
    let mut transcript = Transcript::default();
    transcript
        .items
        .push(ChatItem::User("Please inspect the chat layout.".into()));
    transcript.items.push(ChatItem::Assistant { text: "Read **the plan** `docs/mcp.md` and inspect the wrapped response. Check **all changes** `src/ui/chat.rs` before continuing with [the linked documentation with many words](https://example.com/docs). The next sentence must remain readable.\n\nA second paragraph follows the wrapped text.".into(), streaming: false });
    for (i, name, input, error) in [
        (0, "Read", json!({"file_path":"docs/mcp.md"}), false),
        (
            1,
            "spawn_session",
            json!({"name":"Ivar Streamgauge", "prompt":"Inspect the layout"}),
            false,
        ),
        (2, "Grep", json!({"pattern":"wrapped"}), true),
    ] {
        transcript.items.push(ChatItem::Tool(ToolCall {
            id: format!("tool-{i}"),
            name: name.into(),
            input: Some(input),
            result: Some(ToolOutcome {
                text: if error {
                    "Search failed: file unavailable"
                } else {
                    "Inspection complete"
                }
                .into(),
                is_error: error,
            }),
            auto: false,
        }));
    }
    transcript.items.push(ChatItem::Assistant {
        text: "The tools are finished. This prose stays visible.".into(),
        streaming: false,
    });
    let mut capture = headless::Capture::new(gpu, &ctx, [900, 1100]);
    for width in [900, 390] {
        capture.resize([width, 1100]);
        capture.idle(0.8, |ui| draw(ui, &mut state, &transcript));
        if target == format!("chat-{width}") {
            capture.shot(&format!("{out}/{target}.png"));
            return;
        }
    }
    capture.click("3 tool calls · 1 failed", |ui| {
        draw(ui, &mut state, &transcript)
    });
    capture.idle(0.3, |ui| draw(ui, &mut state, &transcript));
    if target == "tools-390" {
        capture.shot(&format!("{out}/{target}.png"));
        return;
    }
    capture.click("Grep", |ui| draw(ui, &mut state, &transcript));
    capture.idle(0.3, |ui| draw(ui, &mut state, &transcript));
    if target == "details-390" {
        capture.shot(&format!("{out}/{target}.png"));
        return;
    }
    capture.click("3 tool calls · 1 failed", |ui| {
        draw(ui, &mut state, &transcript)
    });
    transcript.running = true;
    let reply = "The tools are finished. Checking **the result** `docs/mcp.md` while this reply streams in. Its wrapped lines stay readable after a pane resize.";
    for end in (1..reply.len()).step_by(9).chain([reply.len()]) {
        *transcript.items.last_mut().unwrap() = ChatItem::Assistant {
            text: reply[..end].into(),
            streaming: true,
        };
        capture.idle(0.1, |ui| draw(ui, &mut state, &transcript));
    }
    if target == "streaming-390" {
        capture.shot(&format!("{out}/{target}.png"));
        return;
    }
    capture.resize([900, 1100]);
    capture.idle(0.3, |ui| draw(ui, &mut state, &transcript));
    capture.shot(&format!("{out}/resized-900.png"));
}

fn draw(ui: &mut egui::Ui, state: &mut ChatPanelState, transcript: &Transcript) {
    chat_ui(
        ui,
        state,
        ChatView {
            transcript,
            state: &SessionState::Ready,
            node_labels: &[],
            node_name: &|_| None,
            auto_mode: false,
            speak_replies: false,
        },
    );
}
