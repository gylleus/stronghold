//! Headless GPU captures of the real hold: cargo run --example attention_surface -- OUT_DIR.
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    ui::{
        clan_view::ClanView,
        farm::{FarmView, rubble},
    },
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
        for count in [1, 4, 24] {
            let mut snapshot = ClanSnapshot::default();
            for (name, kind) in [
                ("king", NodeKind::King),
                ("Envoy", NodeKind::Envoy),
                ("Ledger", NodeKind::Lorekeeper),
            ] {
                snapshot.nodes.push(node(name, kind, NodeState::Idle));
            }
            for i in 0..count {
                snapshot.nodes.push(node(
                    &format!("Wait {:02}", i + 1),
                    NodeKind::Terminal,
                    NodeState::NeedsInput,
                ));
            }
            snapshot.nodes.push(node(
                "Audience slot",
                NodeKind::Terminal,
                NodeState::Working,
            ));
            let mut attention = stronghold::attention::AttentionQueue::default();
            attention.enqueue(snapshot.nodes.last().unwrap(), 1, 0);
            let mut farm = FarmView::new();
            farm.set_attention(attention.ordered_entries());
            farm.set_reduce_motion(std::env::args().any(|a| a == "--reduced-motion"));
            farm.set_rubble(
                vec![rubble::Site {
                    id: "fixture".into(),
                    name: "Old worktree".into(),
                    health: rubble::Health::Removable,
                    bytes: Some(1024 * 1024 * 1024),
                }],
                None,
            );
            let mut clan = ClanView::new();
            clan.sync(&snapshot);
            let ctx = egui::Context::default();
            stronghold::ui::theme::install(&ctx);
            ctx.set_theme(egui::Theme::Dark);
            let path = format!("{out}/{}x{}-{count}.png", size[0], size[1]);
            let frames = (0..4).map(|f| headless::input(size, 10.0 + f as f64 * 0.01, vec![]));
            gpu.capture(&ctx, size, frames, &path, |ui| {
                farm.show(ui, &snapshot, &mut clan);
            });
            println!("{path}");
        }
    }
}
