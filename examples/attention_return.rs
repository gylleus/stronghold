//! Headless return-to-work captures: cargo run --example attention_return -- OUT_DIR.
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    ui::{clan_view::ClanView, farm::FarmView},
};

fn node(name: &str, kind: NodeKind, state: NodeState) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId(name.into()),
        kind,
        label: name.into(),
        terminal_handle: Some(name.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: Some("/tmp/attention-fixture/repo/wt".into()),
        branch: None,
        last_output_ms: None,
        preview: None,
        state,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    for size in [[480, 360], [1280, 800]] {
        let mut raw = ClanSnapshot::default();
        raw.nodes
            .push(node("Hakon", NodeKind::Terminal, NodeState::NeedsInput));
        raw.nodes.push(node(
            "Still blocked",
            NodeKind::Terminal,
            NodeState::NeedsInput,
        ));
        raw.nodes.push(node(
            "Audience slot",
            NodeKind::Terminal,
            NodeState::Working,
        ));
        raw.add_king();
        let mut attention = stronghold::attention::AttentionQueue::default();
        attention.enqueue(&raw.nodes[2], 1, 0);
        let mut entries = attention.ordered_entries().to_vec();
        for name in ["Hakon", "Still blocked"] {
            let mut report = stronghold::agent_reports::Report::new(
                &serde_json::json!({"kind":"question", "summary":"Which tunnel?"}),
                stronghold::review::Origin {
                    terminal_handle: Some(name.into()),
                    ..Default::default()
                },
                0,
            )
            .unwrap();
            report.node_id = name.into();
            entries.push(stronghold::attention::Entry {
                node_id: name.into(),
                handle: name.into(),
                label: name.into(),
                slot: 0,
                queued_at_ms: 0,
                report: Some(report),
            });
        }
        let mut farm = FarmView::new();
        farm.set_attention(&entries);
        farm.set_reduce_motion(true);
        let mut clan = ClanView::new();
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(egui::Theme::Dark);
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        for (step, state) in [
            ("blocked", NodeState::NeedsInput),
            ("working", NodeState::Working),
        ] {
            raw.nodes[0].state = state;
            let mut snapshot = raw.clone();
            snapshot.apply_reports(&entries);
            clan.sync(&snapshot);
            let path = format!("{out}/{}x{}-{step}.png", size[0], size[1]);
            let frames = (0..4).map(|f| {
                if step == "working" && f == 1 {
                    std::thread::sleep(std::time::Duration::from_millis(2100));
                }
                headless::input(
                    size,
                    if step == "working" { 20.0 } else { 10.0 } + f as f64,
                    vec![],
                )
            });
            for input in frames {
                capture.frame(input, |ui| {
                    farm.show(ui, &snapshot, &mut clan);
                });
            }
            capture.save(&path);
            println!("{path}");
        }
    }
}
