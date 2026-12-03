//! Capture the real King chat pane offscreen, without opening a window or starting a session.
//! `cargo run --example king_chat_header -- artifacts/king-chat-header`
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    chat::{ChatItem, SessionState, Transcript},
    ui::chat::{ChatPanelState, ChatView, chat_ui},
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    for size in [[900, 600], [390, 600]] {
        for running in [false, true] {
            let ctx = egui::Context::default();
            stronghold::ui::theme::install(&ctx);
            ctx.set_theme(egui::Theme::Dark);
            let mut transcript = Transcript::default();
            transcript.push_user("What should we work on next?");
            transcript.items.push(ChatItem::Assistant {
                text: "The clan is ready for a new task.".into(),
                streaming: false,
            });
            transcript.running = running;
            transcript.model = Some("claude-opus-4-6".into());
            transcript.context_tokens = Some(150_000);
            transcript.context_window = Some(200_000);
            let mut panel = ChatPanelState {
                docked: true,
                ..Default::default()
            };
            let status = if running { "running" } else { "ready" };
            let path = format!("{out}/{status}-{}.png", size[0]);
            gpu.capture(
                &ctx,
                size,
                (0..5).map(|n| headless::input(size, n as f64 * 0.1, vec![])),
                &path,
                |ui| {
                    assert!(
                        chat_ui(
                            ui,
                            &mut panel,
                            ChatView {
                                transcript: &transcript,
                                state: &SessionState::Ready,
                                node_labels: &[],
                                node_name: &|_| None,
                                speak_replies: false,
                                auto_mode: true,
                            },
                        )
                        .is_empty()
                    );
                },
            );
            println!("{path}");
        }
    }
}
