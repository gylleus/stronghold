//! Headless GPU screenshots of the real terminal pane; never creates a window or sends input.
//! `STRONGHOLD_DATA_DIR=/tmp/prompt-pane cargo run --example prompt_pane -- --shot OUT_DIR`
use eframe::{egui, egui_wgpu, wgpu};
use std::{
    future::Future,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};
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

fn block_on<T>(future: impl Future<Output = T>) -> T {
    struct Thread(std::thread::Thread);
    impl Wake for Thread {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Thread(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let at = args
        .iter()
        .position(|a| a == "--shot")
        .expect("--shot OUT_DIR required");
    let out = args.get(at + 1).expect("output directory");
    std::fs::create_dir_all(out).unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = block_on(adapter.request_device(&Default::default())).unwrap();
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
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut renderer = egui_wgpu::Renderer::new(&device, format, Default::default());
        let mut jobs = vec![];
        for frame in 0..12 {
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
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width as f32, 900.0),
                    )),
                    max_texture_side: Some(8192),
                    time: Some(frame as f64 / 10.0),
                    events,
                    ..Default::default()
                },
                |ui| {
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
                },
            );
            for (id, delta) in &output.textures_delta.set {
                for patch in delta {
                    renderer.update_texture(&device, &queue, *id, patch);
                }
            }
            output.textures_delta.clear();
            jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
        }
        assert_eq!(state.show_screen, screen_tab, "tab interaction: {name}");
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("prompt pane capture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: 1.0,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let commands = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        let stride = (size[0] * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (stride * size[1]) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(size[1]),
                },
            },
            extent,
        );
        queue.submit(commands.into_iter().chain([encoder.finish()]));
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mapped = buffer.slice(..).get_mapped_range().unwrap();
        let pixels: Vec<_> = mapped
            .chunks(stride as usize)
            .flat_map(|row| row[..size[0] as usize * 4].iter().copied())
            .collect();
        let path = format!("{out}/{name}.png");
        image::save_buffer(&path, &pixels, size[0], size[1], image::ColorType::Rgba8).unwrap();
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
