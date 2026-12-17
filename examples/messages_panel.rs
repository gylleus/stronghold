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

const NOW: i64 = 1_798_395_120_000;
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
            "The refund receipt shows the wrong total. Fix it here or separately?",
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
        "answered" | "prompt" | "lost" | "unverified" | "read"
    ) {
        snapshot.messages.push(message(
            "reply",
            "Karl",
            "reply",
            "1. Per order (recommended)",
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
            _ => "sent",
        };
        snapshot.deliveries.insert("reply".into(), serde_json::from_value(serde_json::json!({"id":"reply","at_ms":NOW,"stage":stage,"attempts":1,"retry_at_ms":0,"read_at_ms":NOW})).unwrap());
    }
    if state == "orrin" {
        snapshot.messages.clear();
        snapshot.statuses.clear();
    }
    snapshot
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
fn draw(ui: &mut egui::Ui, node: &Node, state: &mut InputPanelState) {
    egui::Frame::new().inner_margin(16).show(ui, |ui| {
        terminal_panel(
            ui,
            node,
            None,
            PanelInput {
                review_rows: &[],
                state,
                terminal: None,
                sampled_prompt: None,
                sampled_pending: None,
                prompt_transcript: None,
                conversation: None,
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
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scenario in [
            "dvalin",
            "replying",
            "answered",
            "history",
            "tova",
            "orrin",
            "mobile",
            "popout",
            "todo",
            "prompt",
            "lost",
            "unverified",
            "read",
        ] {
            let size = if scenario == "mobile" {
                [340, 720]
            } else {
                [560, 800]
            };
            let ctx = egui::Context::default();
            stronghold::ui::theme::install(&ctx);
            ctx.set_theme(theme);
            let mut state = InputPanelState::with_messages();
            let panel = state.messages.as_mut().unwrap();
            panel.update(Arc::new(Model::from_snapshot(fixture(scenario))));
            panel.select("term:dvalin");
            if matches!(
                scenario,
                "replying" | "answered" | "prompt" | "lost" | "unverified" | "read" | "todo"
            ) {
                panel.thread = Some(if scenario == "todo" { "todo" } else { "q" }.into());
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
            let node = node(
                if scenario == "tova" {
                    "Tova Threadkeeper"
                } else if scenario == "orrin" {
                    "Orrin Beaconhall"
                } else {
                    "Dvalin Copperkey"
                },
                scenario == "tova",
            );
            let mut capture = headless::Capture::new(&gpu, &ctx, size).with_scale(2.0);
            for f in 0..4 {
                capture.frame(headless::input(size, f as f64, vec![]), |ui| {
                    draw(ui, &node, &mut state)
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
    let mut state = InputPanelState::with_messages();
    state.messages.as_mut().unwrap().update(model);
    let node = node("Dvalin Copperkey", false);
    for _ in 0..5 {
        let _ = ctx.run_ui(headless::input([560, 800], 0.0, vec![]), |ui| {
            draw(ui, &node, &mut state)
        });
    }
    let mut timings = Vec::new();
    for f in 0..200 {
        let start = Instant::now();
        let _ = ctx.run_ui(headless::input([560, 800], f as f64, vec![]), |ui| {
            draw(ui, &node, &mut state)
        });
        timings.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    timings.sort_by(f64::total_cmp);
    let report = serde_json::json!({"messages":2000,"frames":200,"projection_ms":build.as_secs_f64()*1000.0,"median_layout_ms":timings[100],"p95_layout_ms":timings[190],"max_layout_ms":timings[199],"renderer":"real terminal_panel, headless wgpu, 2x dark/light captures","live_data_used":false});
    std::fs::write(
        format!("{out}/performance.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();
    println!("{report}");
}
