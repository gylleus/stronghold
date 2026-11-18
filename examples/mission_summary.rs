//! Offscreen mission/status fixture: real pane widgets, no windows or live conversations.
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use stronghold::{
    model::ClanSnapshot,
    status_summary::{Summary, mission::Mission},
    ui,
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let data = stronghold::clan::ClanData {
        terminals: vec![stronghold::orca::Terminal {
            handle: "mission-fixture".into(),
            title: Some("Merchant settings".into()),
            agent_identity: Some(stronghold::orca::AgentIdentity::Claude),
            ..Default::default()
        }],
        ..Default::default()
    };
    let snapshot = ClanSnapshot::build(&data, 120_001);
    let mut node = snapshot
        .nodes
        .into_iter()
        .find(|n| n.terminal_handle.is_some())
        .unwrap();
    node.mission = Some(Mission { text: "Adds an option for merchants to keep cart products in recommendations; now making the toggle visible but disabled on non-personalized surfaces.".into(), updated_at_ms: 120_001 - 4 * 86_400_000 });
    node.status_summary = Some(Summary {
        text: "Checking the disabled toggle in the preview. Next: finish the review.".into(),
        updated_at_ms: 60_001,
        source: "auto".into(),
    });
    let gpu = headless::Gpu::new();
    for width in [900, 390] {
        for light in [false, true] {
            for pane in ["chat", "collapsed", "terminal"] {
                let ctx = egui::Context::default();
                ui::theme::install(&ctx);
                ctx.set_theme(if light {
                    egui::Theme::Light
                } else {
                    egui::Theme::Dark
                });
                let theme = if light { "light" } else { "dark" };
                let path = format!("{out}/{pane}-{width}-{theme}.png");
                let size = [width, 700];
                let mut state = ui::terminal::InputPanelState::default();
                state.summary_collapsed = pane == "collapsed";
                let mut conversation = ui::chat::TranscriptView::new("fixture.jsonl".into());
                conversation.loaded = true;
                conversation
                    .transcript
                    .push_user("Please keep the option visible on all surfaces.");
                conversation
                    .transcript
                    .items
                    .push(stronghold::chat::ChatItem::Assistant {
                        text: "The option stays visible, with a note explaining where it applies."
                            .into(),
                        streaming: false,
                    });
                gpu.capture(
                    &ctx,
                    size,
                    (0..5).map(|n| headless::input(size, n as f64 * 0.1, vec![])),
                    &path,
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            if pane == "terminal" {
                                ui::terminal::details_panel(
                                    ui,
                                    &node,
                                    None,
                                    None,
                                    None,
                                    120_001,
                                    &[],
                                );
                            } else {
                                ui::terminal::terminal_panel(
                                    ui,
                                    &node,
                                    None,
                                    ui::terminal::PanelInput {
                                        state: &mut state,
                                        terminal: Some(&data.terminals[0]),
                                        sampled_prompt: None,
                                        sampled_pending: None,
                                        prompt_transcript: None,
                                        conversation: Some(&mut conversation),
                                        is_node: &|_| false,
                                        review_rows: &[],
                                    },
                                    120_001,
                                );
                            }
                        });
                    },
                );
                println!("{path}");
            }
        }
    }
}
