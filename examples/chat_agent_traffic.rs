//! Offscreen before/after captures; no app, window, pollers or live terminals.
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    chat::{ChatItem, history::parse_line},
    ui::chat::{TranscriptView, transcript_conversation},
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    for size in [[900, 1000], [390, 844]] {
        for before in [true, false] {
            let mut view = TranscriptView::new("redacted.jsonl".into());
            view.loaded = true;
            view.transcript.push_user("Please check the task.");
            for line in include_str!("../tests/fixtures/chat-system-traffic/claude.jsonl")
                .lines()
                .chain(include_str!("../tests/fixtures/chat-system-traffic/codex.jsonl").lines())
            {
                for record in parse_line(line) {
                    view.transcript.apply_history(&record);
                }
            }
            if before {
                for item in &mut view.transcript.items {
                    if let ChatItem::AgentTraffic(text) = item {
                        *item = ChatItem::User(text.clone());
                    }
                }
            }
            view.transcript.items.push(ChatItem::Assistant {
                text: "The task is complete. All checks passed.".into(),
                streaming: false,
            });
            let ctx = egui::Context::default();
            stronghold::ui::theme::install(&ctx);
            ctx.set_theme(egui::Theme::Dark);
            let label = if before { "before" } else { "after" };
            let path = format!("{out}/{label}-{}.png", size[0]);
            gpu.capture(
                &ctx,
                size,
                (0..5).map(|n| headless::input(size, 10.0 + n as f64 * 0.1, vec![])),
                &path,
                |ui| {
                    ui.heading("Worker · agent chat");
                    transcript_conversation(
                        ui,
                        "traffic-demo",
                        Some(&mut view),
                        false,
                        &|_| false,
                        None,
                    );
                },
            );
            println!("{path}");
        }
    }
}
