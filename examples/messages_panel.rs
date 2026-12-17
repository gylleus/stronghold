//! Real pane, synthetic data, no window or live Stronghold data.
//! cargo run --example messages_panel -- docs/design/dwarf-messages/native
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use std::{sync::Arc, time::Instant};
use stronghold::{
    messages::{Message, Snapshot, Status},
    model::{Node, NodeId, NodeKind, NodeState},
    ui::{
        messages::{Draft, Model},
        terminal::{InputPanelState, PanelInput, terminal_panel},
    },
};

const NOW: i64 = 1_797_520_320_000;
fn message(
    id: &str,
    from: &str,
    kind: &str,
    text: &str,
    parent: Option<&str>,
    minutes: i64,
) -> Message {
    Message {
        id: id.into(),
        from: from.into(),
        to: if from == "Karl" {
            "term:dvalin"
        } else {
            "Karl"
        }
        .into(),
        kind: kind.into(),
        text: text.into(),
        reply_to: parent.map(str::to_owned),
        at_ms: NOW - minutes * 60_000,
        ..Default::default()
    }
}
fn fixture(state: &str) -> Snapshot {
    let mut snapshot = Snapshot::default();
    snapshot.messages = vec![
        message(
            "q",
            "term:dvalin",
            "question",
            "Round tax per order or per line?\nThey differ on 214 of 9,800 orders, by at most 2 öre.\n1. Per order (recommended)\n2. Per line",
            None,
            4,
        ),
        message(
            "todo",
            "term:dvalin",
            "todo",
            "Log in to the tax sandbox so I can test refunds\ntaxbox login --env sandbox",
            None,
            25,
        ),
        message(
            "receipt",
            "Karl",
            "message",
            "The refund receipt shows the wrong total. Fix it here or separately?\nThe discount is missing from the total. Fixing it now.",
            None,
            39,
        ),
        message(
            "done1",
            "term:dvalin",
            "done",
            "The rounding tests pass.",
            None,
            90,
        ),
        message(
            "done2",
            "term:dvalin",
            "done",
            "Tax fixtures updated.",
            None,
            100,
        ),
    ];
    snapshot.messages[1].action = Some("taxbox login --env sandbox".into());
    snapshot.messages[1].action_type = Some("command".into());
    snapshot.statuses = vec![
        Status {
            dwarf: "term:dvalin".into(),
            at_ms: NOW - 3_600_000,
            text: "Tax fixtures are ready. Checking refunds next.".into(),
            automatic: false,
        },
        Status {
            dwarf: "term:dvalin".into(),
            at_ms: NOW - 240_000,
            text: "Tax module nearly done. Two things need you.".into(),
            automatic: false,
        },
    ];
    if matches!(
        state,
        "answered"
            | "prompt"
            | "lost"
            | "unverified"
            | "read"
            | "no-receipt"
            | "multiple-receipts"
            | "closed"
    ) {
        snapshot.messages.push(message(
            "reply",
            "Karl",
            "reply",
            "1. Per order",
            Some("q"),
            0,
        ));
        snapshot.statuses.last_mut().unwrap().text =
            "Tax module nearly done. One thing needs you.".into();
        let stage = match state {
            "prompt" => "prompt",
            "lost" => "lost",
            "unverified" => "unverified",
            "read" => "read",
            "answered" => "answered",
            "no-receipt" => "no_receipt",
            "multiple-receipts" => "multiple_receipts",
            "closed" => "closed_before_answer",
            _ => "sent",
        };
        snapshot.deliveries.insert("reply".into(), serde_json::from_value(serde_json::json!({"id":"reply","at_ms":NOW,"stage":stage,"attempts":1,"retry_at_ms":0,"read_at_ms":if stage == "read" || stage == "answered" || stage == "closed_before_answer" { Some(NOW) } else { None },"anyway": if state == "unverified" { Some(serde_json::json!({"target":{"handle":"dvalin","agent":"codex","incarnation_id":"fixture"},"worktree":"/tmp/messages-fixture","started":NOW,"approved_at":null,"attempted_at":null})) } else { None }})).unwrap());
    }
    if state == "answered" {
        snapshot.messages.push(message(
            "answer",
            "term:dvalin",
            "reply",
            "Per order it is. I'll finish the tax module with that rule.",
            Some("reply"),
            0,
        ));
    }
    if state == "orrin" {
        snapshot.messages.clear();
        snapshot.statuses.clear();
    }
    if matches!(state, "tova" | "tova-back") {
        snapshot.messages.retain(|m| m.id.starts_with("done"));
        snapshot.messages.push(message(
            "never",
            "term:dvalin",
            "question",
            "Delete the old search index? I kept it for now.",
            None,
            1440,
        ));
        snapshot.statuses = vec![Status {
            dwarf: "term:dvalin".into(),
            at_ms: NOW - 86_400_000,
            text: "Search index merged.".into(),
            automatic: false,
        }];
    }
    snapshot
}
fn conversation() -> stronghold::ui::chat::TranscriptView {
    use stronghold::chat::history::{HistoryChunk, HistoryRecord};
    let path = std::path::PathBuf::from("/synthetic/messages-chat.jsonl");
    let mut view = stronghold::ui::chat::TranscriptView::new(path.clone());
    view.apply(&HistoryChunk { path, reset: true, start: 0, end: 1, records: vec![
        HistoryRecord::Prompt("Please check tax rounding and refunds.".into()),
        HistoryRecord::Message(stronghold::chat::protocol::parse_line(r#"{"type":"assistant","message":{"id":"fixture","content":[{"type":"text","text":"The rounding tests pass. I am checking the refund receipt next."}]}}"#).unwrap())
    ] });
    view
}
fn node(name: &str, dead: bool) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId::terminal("dvalin"),
        kind: NodeKind::Worker,
        label: name.into(),
        terminal_handle: Some("dvalin".into()),
        live: !dead,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: Some("/tmp/messages-fixture/demo-app".into()),
        branch: Some("gylleus/tax-rounding".into()),
        last_output_ms: None,
        preview: None,
        state: if dead {
            NodeState::Done
        } else {
            NodeState::NeedsInput
        },
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}
fn draw(
    ui: &mut egui::Ui,
    node: &Node,
    state: &mut InputPanelState,
    screen: Option<&stronghold::poller::ScreenUpdate>,
    conversation: &mut stronghold::ui::chat::TranscriptView,
) {
    egui::Frame::new()
        .fill(stronghold::ui::tokens::of(ui).p.panel)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            terminal_panel(
                ui,
                node,
                screen,
                PanelInput {
                    review_rows: &[],
                    state,
                    terminal: None,
                    sampled_prompt: None,
                    sampled_pending: None,
                    prompt_transcript: None,
                    conversation: Some(conversation),
                    names: &|_| None,
                },
                NOW,
            );
        });
}
fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    let receipt_path = format!("{out}/refund-receipt.png");
    let receipt_ctx = egui::Context::default();
    stronghold::ui::theme::install(&receipt_ctx);
    receipt_ctx.set_theme(egui::Theme::Light);
    gpu.capture(
        &receipt_ctx,
        [240, 260],
        [headless::input([240, 260], 0.0, vec![])],
        &receipt_path,
        |ui| {
            egui::Frame::new()
                .fill(stronghold::ui::tokens::of(ui).p.panel)
                .inner_margin(20)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.heading("DEMO SHOP");
                    ui.label("Refund receipt · #1048");
                    ui.add_space(16.0);
                    ui.separator();
                    ui.label("Linen shirt                   400 kr");
                    ui.label("Discount                     −40 kr");
                    ui.label("Tax included                  72 kr");
                    ui.add_space(16.0);
                    ui.separator();
                    ui.strong("Refund total                  400 kr");
                    ui.add_space(16.0);
                    ui.label("Expected: 360 kr");
                });
        },
    );
    let receipt = image::open(&receipt_path).unwrap().to_rgba8();

    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scenario in [
            "dvalin",
            "replying",
            "answered",
            "history",
            "tova",
            "tova-back",
            "orrin",
            "mobile",
            "popout",
            "todo",
            "chat",
            "prompt",
            "lost",
            "unverified",
            "read",
            "no-receipt",
            "multiple-receipts",
            "closed",
        ] {
            let size = if scenario == "mobile" {
                [340, 720]
            } else {
                [560, 800]
            };
            let ctx = egui::Context::default();
            stronghold::ui::theme::install(&ctx);
            ctx.set_theme(theme);
            let mut conversation = conversation();
            let mut state = InputPanelState::with_messages();
            let panel = state.messages.as_mut().unwrap();
            panel.update(Arc::new(Model::from_snapshot(fixture(scenario))));
            panel.select("term:dvalin");
            panel.set_returned("term:dvalin", scenario == "tova-back");
            if scenario == "chat" {
                panel.active = false;
            }
            if matches!(
                scenario,
                "replying"
                    | "answered"
                    | "prompt"
                    | "lost"
                    | "unverified"
                    | "read"
                    | "no-receipt"
                    | "multiple-receipts"
                    | "closed"
                    | "todo"
            ) {
                panel.open("term:dvalin", if scenario == "todo" { "todo" } else { "q" });
            }
            if scenario == "replying" {
                panel.drafts.insert(
                    "q".into(),
                    Draft {
                        text: "Per order, please.".into(),
                        ..Default::default()
                    },
                );
            }
            if scenario == "history" {
                panel.statuses_open = true;
                panel.finished_open = true;
            }
            if scenario == "replying" {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [receipt.width() as usize, receipt.height() as usize],
                    receipt.as_raw(),
                );
                let path = std::path::PathBuf::from(&receipt_path);
                panel.image_ready(&ctx, path.clone(), Ok(image));
                panel.drafts.get_mut("q").unwrap().pictures.push(path);
            }
            let lines: Vec<String> =
                include_str!("../tests/fixtures/screens/claude_permission_bash_synthetic.txt")
                    .lines()
                    .map(str::to_owned)
                    .collect();
            let screen = (scenario == "prompt").then(|| stronghold::poller::ScreenUpdate {
                pending_prompt: stronghold::prompt::parse_screen(
                    &lines,
                    Some(&stronghold::orca::AgentIdentity::Claude),
                )
                .map(Box::new),
                handle: "dvalin".into(),
                lines,
                status: None,
                read_at_ms: NOW,
                error: None,
            });
            let node = node(
                if matches!(scenario, "tova" | "tova-back") {
                    "Tova Threadkeeper"
                } else if scenario == "orrin" {
                    "Orrin Beaconhall"
                } else {
                    "Dvalin Copperkey"
                },
                matches!(scenario, "tova" | "tova-back"),
            );
            let mut capture = headless::Capture::new(&gpu, &ctx, size).with_scale(2.0);
            for f in 0..4 {
                capture.frame(headless::input(size, f as f64, vec![]), |ui| {
                    if scenario == "tova-back" {
                        let mut open = true;
                        egui::Window::new("Tova Threadkeeper · Messages")
                            .id(egui::Id::new("dead-dwarf-messages"))
                            .open(&mut open)
                            .fixed_pos([8.0, 8.0])
                            .default_size([520.0, 740.0])
                            .show(ui.ctx(), |ui| {
                                state.messages.as_mut().unwrap().show(
                                    ui,
                                    "term:dvalin",
                                    "Tova Threadkeeper",
                                    true,
                                    NOW,
                                );
                            });
                    } else {
                        draw(ui, &node, &mut state, screen.as_ref(), &mut conversation)
                    }
                });
            }
            let path = format!(
                "{out}/{scenario}-{}.png",
                if theme == egui::Theme::Dark {
                    "dark"
                } else {
                    "light"
                }
            );
            capture.save(&path);
            println!("{path}");
        }
    }
    let mut snapshot = Snapshot::default();
    snapshot.messages = (0..2000)
        .map(|i| {
            message(
                &format!("q{i}"),
                "term:dvalin",
                "question",
                &format!("Question {i}?"),
                None,
                i,
            )
        })
        .collect();
    let start = Instant::now();
    let model = Arc::new(Model::from_snapshot(snapshot));
    let build = start.elapsed();
    let ctx = egui::Context::default();
    stronghold::ui::theme::install(&ctx);
    let mut conversation = conversation();
    let mut state = InputPanelState::with_messages();
    state.messages.as_mut().unwrap().update(model.clone());
    let node = node("Dvalin Copperkey", false);
    for _ in 0..5 {
        let mut output = ctx.run_ui(headless::input([560, 800], 0.0, vec![]), |ui| {
            draw(ui, &node, &mut state, None, &mut conversation)
        });
        output.textures_delta.clear();
    }
    let mut timings = Vec::new();
    for f in 0..200 {
        let start = Instant::now();
        let mut output = ctx.run_ui(headless::input([560, 800], f as f64, vec![]), |ui| {
            draw(ui, &node, &mut state, None, &mut conversation)
        });
        output.textures_delta.clear();
        timings.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    timings.sort_by(f64::total_cmp);
    let mut needs_times = Vec::new();
    let dismissals = stronghold::attention::dismissals::Dismissals::default();
    for _ in 0..200 {
        let start = Instant::now();
        let mut summary = stronghold::attention::needs::NeedsSummary::default();
        stronghold::ui::messages::model::merge_needs(&mut summary, &model, None, &dismissals, NOW);
        let _visible = summary.clone().visible();
        needs_times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    needs_times.sort_by(f64::total_cmp);
    let report = serde_json::json!({"messages":2000,"frames":200,"projection_ms":build.as_secs_f64()*1000.0,"median_layout_ms":timings[100],"p95_layout_ms":timings[190],"max_layout_ms":timings[199],"p95_needs_projection_ms":needs_times[190],"renderer":"real terminal_panel, headless wgpu, 2x dark/light captures","live_data_used":false});
    std::fs::write(
        format!("{out}/performance.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();
    println!("{report}");
}
