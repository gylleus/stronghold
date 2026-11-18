//! Headless GPU screenshots of the real terminal pane; never creates a window or sends input.
//! `STRONGHOLD_DATA_DIR=/tmp/prompt-pane cargo run --example prompt_pane -- --shot OUT_DIR`
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    actions::{Action, ActionResult},
    chat::ChatItem,
    model::{Node, NodeId, NodeKind, NodeState},
    orca::{AgentIdentity, Terminal},
    poller::ScreenUpdate,
    prompt::{self, Answer, AnswerOutcome, ExpectedPrompt, PromptTarget, Refusal},
    ui::{
        self,
        chat::TranscriptView,
        terminal::{ActionRequest, InputKind, InputPanelState, PanelInput},
    },
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let at = args
        .iter()
        .position(|a| a == "--shot")
        .expect("--shot OUT_DIR required");
    let out = args.get(at + 1).expect("output directory");
    std::fs::create_dir_all(out).unwrap();
    let gpu = headless::Gpu::new();
    let mut sources: Vec<ExpectedPrompt> = serde_json::from_str(include_str!(
        "../tests/fixtures/prompts/structured-sources.json"
    ))
    .unwrap();
    sources.push(
        serde_json::from_str(include_str!(
            "../tests/fixtures/prompts/claude-default-bash-source.json"
        ))
        .unwrap(),
    );
    for (name, fixture, width, light, screen_tab, scroll) in [
        ("choice", "claude-second", 760, false, false, false),
        (
            "long-question",
            "claude-tall-question",
            760,
            false,
            false,
            false,
        ),
        (
            "long-question-options",
            "claude-tall-question",
            760,
            false,
            false,
            true,
        ),
        ("tall-plan", "claude-long-plan", 760, false, false, false),
        (
            "tall-plan-options",
            "claude-long-plan",
            760,
            false,
            false,
            true,
        ),
        ("bash", "claude-bash", 760, false, false, false),
        (
            "bash-normal-session",
            "claude-default-bash",
            760,
            false,
            false,
            false,
        ),
        ("diff", "claude-edit", 760, false, false, false),
        ("screen", "claude-long-plan", 760, false, true, false),
        ("back-to-chat", "claude-second", 760, false, false, false),
        (
            "screen-only",
            "codex-plan-approval",
            760,
            false,
            false,
            false,
        ),
        ("refusal", "claude-second", 760, false, false, false),
        ("prose", "", 760, false, false, false),
        (
            "multi-light-narrow",
            "claude-multi",
            360,
            true,
            false,
            false,
        ),
        ("multi-question", "codex-progress", 760, false, false, false),
        ("review", "claude-review", 760, false, false, true),
        ("preview", "claude-preview-before", 760, false, false, false),
        ("queued", "codex-async-isolated", 760, false, false, false),
    ] {
        let agent = if fixture.starts_with("codex") {
            AgentIdentity::Codex
        } else {
            AgentIdentity::Claude
        };
        let terminal = Terminal {
            handle: "fixture".into(),
            title: Some("Chat-first dwarf".into()),
            agent_identity: Some(agent.clone()),
            incarnation_id: Some("fixture-incarnation".into()),
            connected: true,
            writable: true,
            ..Default::default()
        };
        let rows: Vec<String> = if fixture.is_empty() {
            vec!["Ready for your reply".into()]
        } else {
            let raw: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(format!(
                    "{}/tests/fixtures/prompts/{fixture}.json",
                    env!("CARGO_MANIFEST_DIR")
                ))
                .unwrap(),
            )
            .unwrap();
            serde_json::from_value(raw["tail"].clone()).unwrap()
        };
        let pending = if fixture.is_empty() {
            None
        } else {
            sources
                .iter()
                .find_map(|source| prompt::verify(&rows, Some(&agent), source).ok())
                .or_else(|| prompt::resolve(&rows, Some(&agent), &[]))
        };
        if !fixture.is_empty() {
            assert!(pending.is_some(), "{fixture} must be live");
        }
        let screen = ScreenUpdate {
            pending_prompt: pending.clone().map(Box::new),
            handle: terminal.handle.clone(),
            lines: rows,
            status: Some(stronghold::orca::TerminalStatus::Running),
            read_at_ms: 100,
            error: None,
        };
        let node = Node {
            status_summary: None,
            mission: None,
            id: NodeId::terminal("fixture"),
            kind: NodeKind::Worker,
            label: "Chat-first dwarf".into(),
            terminal_handle: Some("fixture".into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: Some(agent),
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            state: NodeState::NeedsInput,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        };
        let mut view = TranscriptView::new("fixture.jsonl".into());
        view.loaded = true;
        view.transcript.items = vec![
            ChatItem::User("Help me choose the next step.".into()),
            ChatItem::Assistant {
                text: if name == "prose" {
                    "Which part would you like me to work on next?"
                } else {
                    "I have a question before continuing. The full prompt is below."
                }
                .into(),
                streaming: false,
            },
        ];
        let mut state = InputPanelState::default();
        state.show_screen = name == "back-to-chat";
        if name == "refusal" {
            let request = ActionRequest {
                action: Action::AnswerPrompt {
                    target: PromptTarget::from_terminal(&terminal).unwrap(),
                    fingerprint: pending.as_ref().unwrap().fingerprint.clone(),
                    transcript: None,
                    answer: Answer::Choose(1),
                },
                kind: InputKind::Answer,
            };
            state.submitted(1, &request);
            state.on_result(
                &ActionResult {
                    id: 1,
                    action: request.action,
                    outcome: Err("changed".into()),
                    note: None,
                    prompt_outcome: Some(AnswerOutcome {
                        sent: 0,
                        total: 1,
                        refusal: Some(Refusal::Changed),
                    }),
                },
                90,
            );
        }
        let ctx = egui::Context::default();
        ui::theme::install(&ctx);
        ctx.set_theme(if light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        });
        let size = [width, 900];
        let inputs: Vec<_> = (0..12)
            .map(|frame| {
                let events = if (screen_tab || name == "back-to-chat") && (3..6).contains(&frame) {
                    let pos = egui::pos2(if screen_tab { 98.0 } else { 33.0 }, 54.0);
                    vec![if frame == 3 {
                        egui::Event::PointerMoved(pos)
                    } else {
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: frame == 4,
                            modifiers: egui::Modifiers::NONE,
                        }
                    }]
                } else if scroll && frame == 7 {
                    vec![
                        egui::Event::PointerMoved(egui::pos2(width as f32 / 2.0, 500.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -20000.0),
                            modifiers: egui::Modifiers::NONE,
                            phase: egui::TouchPhase::Move,
                        },
                    ]
                } else {
                    vec![]
                };
                headless::input(size, frame as f64 / 10.0, events)
            })
            .collect();
        let path = format!("{out}/{name}.png");
        gpu.capture(&ctx, size, inputs, &path, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let response = ui::terminal::terminal_panel(
                    ui,
                    &node,
                    Some(&screen),
                    PanelInput {
                        state: &mut state,
                        review_rows: &[],
                        terminal: Some(&terminal),
                        sampled_prompt: None,
                        sampled_pending: None,
                        prompt_transcript: None,
                        conversation: Some(&mut view),
                        is_node: &|_| false,
                    },
                    100,
                );
                assert!(response.requests.is_empty(), "capture never sends input");
            });
        });
        assert_eq!(state.show_screen, screen_tab, "tab interaction: {name}");
        println!(
            "{name}: {} → {path}",
            pending.as_ref().map_or("prose", |p| if p.supported() {
                "structured"
            } else {
                "screen-only"
            })
        );
    }
}
