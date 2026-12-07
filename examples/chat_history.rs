//! A live agent's conversation pane (or the King's chat) as the app draws it, loaded from the
//! real session, for checking history loading and scrolling.
//!
//! `cargo run --example chat_history -- (--terminal <handle> | --king) [--screen] [--light]
//! [--scroll-up <points>] [--shot out.png]`: `--terminal` shows that Orca terminal's agent with
//! its session transcript (`--screen`: its live screen), `--king` the King's chat with his
//! resumed session. `--scroll-up` scrolls the list up once drawn. With `--shot`, it saves a
//! screenshot once settled and exits. `--rollout <jsonl>` and `--markdown <md>` load
//! reproducible fixtures without reading or mutating app/session state.
//! `--screen-fixture <txt>` previews terminal controls with no live terminal reads.
//! Combine it with `--rollout <jsonl>` for a full agent pane; `--width <points>` tests narrow panes.
//! `--click <x,y>` clicks once before capture (for popup screenshots).
//! `--summary <text>` adds a fixed two-minute-old status summary to an agent fixture.
//! `--scrollback` selects retained output (use a fixture `orca` on PATH for offline captures).

use std::time::{Duration, Instant};

use eframe::egui;
use stronghold::chat::history::HistoryReader;
use stronghold::chat::{SessionState, Transcript};
use stronghold::claude::SessionLocator;
use stronghold::model::{Node, NodeId, NodeKind, NodeState};
use stronghold::orca::{AgentIdentity, OrcaClient, Terminal};
use stronghold::poller::ScreenUpdate;
use stronghold::ui;
use stronghold::ui::chat::TranscriptView;

const SETTLE_TIME: Duration = Duration::from_secs(3);
const SCROLL_AT: Duration = Duration::from_secs(1);
const WINDOW: [f32; 2] = [760.0, 900.0];

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let flag = |name: &str| args.iter().any(|a| a == name);
    let shot = arg("--shot");
    let light = flag("--light");
    let click = arg("--click").map(|s| {
        let (x, y) = s.split_once(',').expect("click x,y");
        (egui::pos2(x.parse().expect("x"), y.parse().expect("y")), 0)
    });
    let show_scrollback = flag("--scrollback");
    let width = arg("--width").map(|s| s.parse::<f32>().expect("width"));
    let scroll_up = arg("--scroll-up").and_then(|s| s.parse::<f32>().ok());
    let mut content = if let Some(path) = arg("--screen-fixture") {
        agent_content(
            Terminal {
                handle: "fixture".into(),
                title: Some("Fewer trips to Orca · fixture".into()),
                agent_identity: Some(AgentIdentity::Claude),
                connected: true,
                writable: true,
                ..Default::default()
            },
            serde_json::from_value(serde_json::json!({
                "tail": std::fs::read_to_string(path).expect("screen fixture").lines().collect::<Vec<_>>()
            })).expect("terminal read fixture"),
            arg("--rollout").map(|path| {
                let mut view = TranscriptView::new(path.clone().into());
                view.apply(&HistoryReader::new(path).read_new().unwrap().unwrap());
                view
            }),
            flag("--screen") || arg("--rollout").is_none(),
        )
    } else if let Some(path) = arg("--markdown") {
        let mut transcript = Transcript::default();
        transcript
            .items
            .push(stronghold::chat::ChatItem::Assistant {
                text: std::fs::read_to_string(path).expect("markdown fixture"),
                streaming: false,
            });
        Content::King(Box::new(transcript))
    } else if let Some(path) = arg("--rollout") {
        let mut view = TranscriptView::new(path.clone().into());
        view.apply(&HistoryReader::new(path).read_new().unwrap().unwrap());
        Content::Transcript(Box::new(view))
    } else {
        match arg("--terminal") {
            Some(handle) => agent(&handle, flag("--screen")),
            None if flag("--king") => king(),
            None => panic!("--terminal <handle>, --king, --rollout <path> or --markdown <path>"),
        }
    };
    if let Some(text) = arg("--summary")
        && let Content::Agent { node, .. } = &mut content
    {
        node.status_summary = Some(stronghold::status_summary::Summary {
            text,
            updated_at_ms: -120_000,
            source: "auto".into(),
        });
    }
    let storage = tempfile::tempdir().expect("isolated preview settings");
    eframe::run_native(
        "chat history",
        eframe::NativeOptions {
            persist_window: false,
            persistence_path: Some(storage.path().to_owned()),
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([width.unwrap_or(WINDOW[0]), WINDOW[1]]),
            ..Default::default()
        },
        Box::new(move |cc| {
            ui::theme::install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(if light {
                egui::Theme::Light
            } else {
                egui::Theme::Dark
            });
            Ok(Box::new(Pane {
                input: {
                    let mut state = ui::terminal::InputPanelState::default();
                    state.show_scrollback = show_scrollback;
                    if let Content::Agent { show_screen, .. } = &content {
                        state.show_screen = *show_screen;
                    }
                    state
                },
                content,
                chat: Default::default(),
                shot,
                scroll_up,
                click,
                since: Instant::now(),
                shooting: false,
            }))
        }),
    )
}

enum Content {
    Transcript(Box<TranscriptView>),
    Agent {
        terminal: Box<Terminal>,
        node: Box<Node>,
        screen: ScreenUpdate,
        view: Box<Option<TranscriptView>>,
        show_screen: bool,
    },
    King(Box<Transcript>),
}

/// The agent in Orca terminal `handle`, its screen and its session's conversation.
fn agent(handle: &str, show_screen: bool) -> Content {
    let orca = OrcaClient::new();
    let screen = orca.terminal_read_screen(handle).expect("read screen");
    let terminal: Terminal = orca
        .terminal_list()
        .expect("terminal list")
        .terminals
        .into_iter()
        .find(|t| t.handle == handle)
        .expect("no such terminal");
    let path = if terminal.agent_identity == Some(AgentIdentity::Codex) {
        stronghold::codex::RolloutLocator::new(stronghold::codex::default_sessions_root())
            .map_terminals(
                std::slice::from_ref(&terminal),
                stronghold::control::server::now_ms(),
            )
            .remove(handle)
            .map(|m| m.rollout.path)
    } else {
        let hooks = stronghold::claude::hook::load_hook_mappings(
            &stronghold::claude::hook::default_session_map_path(),
        );
        SessionLocator::default()
            .map_terminals(std::slice::from_ref(&terminal), Some(&hooks))
            .get(handle)
            .and_then(|m| m.session())
            .map(|s| s.transcript_path.clone())
    };
    let view = path.map(|path| {
        let started = Instant::now();
        let mut view = TranscriptView::new(path.clone());
        let chunk = HistoryReader::new(&path)
            .read_new()
            .expect("read transcript")
            .expect("transcript");
        view.apply(&chunk);
        eprintln!(
            "{}: {} records → {} items in {:?}",
            path.display(),
            chunk.records.len(),
            view.transcript.items.len(),
            started.elapsed()
        );
        view
    });
    agent_content(terminal, screen, view, show_screen)
}

fn agent_content(
    terminal: Terminal,
    screen: stronghold::orca::TerminalRead,
    view: Option<TranscriptView>,
    show_screen: bool,
) -> Content {
    let handle = terminal.handle.as_str();
    let node = Node {
        status_summary: None,
        mission: None,
        id: NodeId::terminal(handle),
        kind: NodeKind::Coordinator,
        label: terminal.title.clone().unwrap_or_else(|| handle.to_owned()),
        terminal_handle: Some(handle.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: terminal.agent_identity.clone(),
        worktree_path: terminal.worktree_path.clone(),
        branch: None,
        last_output_ms: None,
        preview: None,
        state: NodeState::Idle,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    };
    Content::Agent {
        node: Box::new(node),
        screen: ScreenUpdate {
            pending_prompt: None,
            handle: handle.to_owned(),
            lines: screen.tail,
            status: screen.status,
            read_at_ms: 0,
            error: None,
        },
        view: Box::new(view),
        show_screen,
        terminal: Box::new(terminal),
    }
}

/// The King's resumed conversation, as the chat loads it at start.
fn king() -> Content {
    let dir = stronghold::claude::hook::data_dir().join("chat");
    let record = stronghold::chat::session::SessionStore::saved(&dir).expect("no King session");
    let info = SessionLocator::default()
        .find_session(&record.session_id, Some(&dir))
        .expect("no King transcript");
    let transcript = stronghold::chat::history::load(&info.transcript_path).expect("read");
    eprintln!(
        "{}: {} items",
        info.transcript_path.display(),
        transcript.items.len()
    );
    Content::King(Box::new(transcript))
}

struct Pane {
    content: Content,
    input: ui::terminal::InputPanelState,
    chat: ui::chat::ChatPanelState,
    shot: Option<String>,
    scroll_up: Option<f32>,
    click: Option<(egui::Pos2, u8)>,
    since: Instant,
    shooting: bool,
}

impl eframe::App for Pane {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.since.elapsed() >= SCROLL_AT
            && let Some((at, phase)) = &mut self.click
        {
            raw.events.push(if *phase == 0 {
                egui::Event::PointerMoved(*at)
            } else {
                egui::Event::PointerButton {
                    pos: *at,
                    button: egui::PointerButton::Primary,
                    pressed: *phase == 1,
                    modifiers: egui::Modifiers::NONE,
                }
            });
            *phase += 1;
            if *phase == 3 {
                self.click = None;
            }
        }
        if self.since.elapsed() >= SCROLL_AT
            && let Some(points) = self.scroll_up.take()
        {
            let at = egui::pos2(WINDOW[0] / 2.0, WINDOW[1] / 2.0);
            raw.events.push(egui::Event::PointerMoved(at));
            raw.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, points),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            });
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| match &mut self.content {
            Content::Transcript(view) => {
                ui.heading("Codex · transcript fixture");
                ui::chat::transcript_conversation(
                    ui,
                    "fixture",
                    Some(view),
                    false,
                    &|_| false,
                    None,
                );
            }
            Content::Agent {
                terminal,
                node,
                screen,
                view,
                ..
            } => {
                let input = ui::terminal::PanelInput {
                    review_rows: &[],
                    state: &mut self.input,
                    terminal: Some(terminal),
                    sampled_prompt: None,
                    sampled_pending: None,
                    prompt_transcript: None,
                    conversation: view.as_mut().as_mut(),
                    names: &|_| None,
                };
                ui::terminal::terminal_panel(ui, node, Some(screen), input, 0);
            }
            Content::King(transcript) => {
                let view = ui::chat::ChatView {
                    transcript,
                    state: &SessionState::Ready,
                    node_labels: &[],
                    node_name: &|_| None,
                    auto_mode: false,
                    speak_replies: false,
                };
                ui::chat::chat_ui(ui, &mut self.chat, view);
            }
        });
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        let Some(path) = &self.shot else { return };
        if !self.shooting && self.since.elapsed() >= SETTLE_TIME {
            self.shooting = true;
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            return;
        }
        let image = ui.ctx().input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [w, h] = image.size;
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(path, &bytes, w as u32, h as u32, image::ColorType::Rgba8)
                .expect("save screenshot");
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
