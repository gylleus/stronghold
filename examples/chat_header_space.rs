//! Real King and dwarf chat panes, rendered offscreen without starting the app.
//! `cargo run --example chat_header_space -- artifacts/chat-header-space/after`
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    chat::{ChatItem, SessionState, Transcript},
    model::{Node, NodeId, NodeKind, NodeState},
    orca::{AgentIdentity, Terminal},
    ui::{
        self,
        chat::{ChatPanelState, ChatView, TranscriptView},
        terminal::{InputPanelState, PanelInput},
    },
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let data = tempfile::tempdir().unwrap();
    // SAFETY: no rendering threads have started. Never read the real clan's messages/settings.
    unsafe {
        std::env::set_var("STRONGHOLD_DATA_DIR", data.path());
        std::env::set_var("STRONGHOLD_SETTINGS", data.path().join("settings.json"));
    }
    let gpu = headless::Gpu::new();
    for dark in [true, false] {
        for width in [390, 900] {
            for king in [true, false] {
                let ctx = egui::Context::default();
                ui::theme::install(&ctx);
                ctx.set_theme(if dark {
                    egui::Theme::Dark
                } else {
                    egui::Theme::Light
                });
                let mut transcript = Transcript::default();
                transcript.items = vec![
                    ChatItem::User("Make more room for the conversation.".into()),
                    ChatItem::Assistant { text: "I’m checking the chat layout and keeping the controls within reach.".into(), streaming: false },
                    ChatItem::User("Keep names and live status visible in narrow panes too.".into()),
                    ChatItem::Assistant { text: "The layout will work for both the King and the dwarves. I’ll verify the status colours and actions in the compact view.".into(), streaming: false },
                ];
                transcript.running = true;
                transcript.model = Some("claude-opus-4-6".into());
                transcript.context_tokens = Some(75_000);
                transcript.context_window = Some(200_000);
                let mut chat = ChatPanelState::default();
                let mut view = TranscriptView::new("fixture.jsonl".into());
                view.loaded = true;
                view.transcript.items = transcript.items.clone();
                view.transcript.model = transcript.model.clone();
                let node = Node {
                    id: NodeId::terminal("fixture"),
                    kind: NodeKind::Worker,
                    label: "Tova Cinderhall".into(),
                    terminal_handle: Some("fixture".into()),
                    live: true,
                    run_id: None,
                    task_id: None,
                    dispatch_id: None,
                    agent: Some(AgentIdentity::Claude),
                    worktree_path: Some("/tmp/stronghold".into()),
                    branch: Some("chat-header-space".into()),
                    last_output_ms: None,
                    preview: None,
                    status_summary: None,
                    mission: None,
                    state: NodeState::Working,
                    worker_state: None,
                    dispatch_status: None,
                    worker_terminal_state: None,
                    released_at_ms: None,
                    parked_at_ms: None,
                };
                let terminal = Terminal {
                    handle: "fixture".into(),
                    connected: true,
                    writable: true,
                    ..Default::default()
                };
                let mut input = InputPanelState::default();
                let name = if king { "king" } else { "dwarf" };
                let theme = if dark { "dark" } else { "light" };
                let path = format!("{out}/{name}-{width}-{theme}.png");
                let mut capture = headless::Capture::new(&gpu, &ctx, [width, 600]);
                let mut draw = |ui: &mut egui::Ui| {
                    ui.painter()
                        .rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
                    if king {
                        assert!(
                            ui::chat::chat_ui(
                                ui,
                                &mut chat,
                                ChatView {
                                    transcript: &transcript,
                                    state: &SessionState::Ready,
                                    node_name: &|_| None,
                                    node_labels: &[],
                                    auto_mode: true,
                                    speak_replies: false,
                                }
                            )
                            .is_empty()
                        );
                    } else {
                        let response = ui::terminal::terminal_panel(
                            ui,
                            &node,
                            None,
                            PanelInput {
                                state: &mut input,
                                review_rows: &[],
                                terminal: Some(&terminal),
                                sampled_prompt: None,
                                sampled_pending: None,
                                prompt_transcript: None,
                                conversation: Some(&mut view),
                                names: &|_| Some("Tova Cinderhall".into()),
                            },
                            0,
                        );
                        assert!(
                            response.requests.is_empty()
                                && !response.close
                                && response.review.is_none()
                        );
                    }
                };
                capture.idle(0.6, &mut draw);
                capture.shot(&path);
                if width == 390 {
                    capture.click(&ui::icons::DOTS.to_string(), &mut draw);
                    capture.idle(0.2, &mut draw);
                    capture.shot(&format!("{out}/{name}-{width}-{theme}-menu.png"));
                }
            }
        }
    }
}
