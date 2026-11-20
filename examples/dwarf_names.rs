//! Headless naming preview with synthetic agents; never opens an app window.
//! `cargo run --example dwarf_names -- target/dwarf-names`
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    orca::AgentIdentity,
    ui::{clan_view::ClanView, farm::FarmView},
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    let names = [
        "Brokk Freshtally",
        "Master Nameplate",
        "Captain Undertow",
        "Sir Flint",
        "Sir Brokk Stonehelm",
    ];
    let mut snapshot = ClanSnapshot::default();
    for (i, name) in names.into_iter().enumerate() {
        snapshot.nodes.push(Node {
            id: NodeId::terminal(&format!("naming-{i}")),
            kind: NodeKind::Terminal,
            label: name.into(),
            status_summary: None,
            mission: None,
            terminal_handle: None,
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: Some(AgentIdentity::Codex),
            worktree_path: Some(format!("/tmp/naming-fixture/hold/dwarf-{i}")),
            branch: None,
            last_output_ms: None,
            preview: None,
            state: NodeState::Working,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        });
    }
    for (view, size, hover) in [
        ("desktop", [1280, 800], egui::pos2(320.0, 475.0)),
        ("mobile", [390, 844], egui::pos2(212.0, 266.0)),
    ] {
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(egui::Theme::Dark);
        let mut farm = FarmView::new();
        farm.set_reduce_motion(true);
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        let frames = (0..12).map(|f| headless::input(size, 30.0 + f as f64 * 0.04, vec![]));
        let path = format!("{out}/{view}.png");
        for input in frames {
            capture.frame(input, |ui| {
                farm.show(ui, &snapshot, &mut clan);
            });
        }
        capture.save(&path);
        println!("{path}");
        let frames = (0..40).map(|f| {
            let events = if f == 0 {
                vec![egui::Event::PointerMoved(hover)]
            } else {
                vec![]
            };
            headless::input(size, 40.0 + f as f64 * 0.05, events)
        });
        let path = format!("{out}/{view}-hover.png");
        for input in frames {
            capture.frame(input, |ui| {
                farm.show(ui, &snapshot, &mut clan);
            });
        }
        capture.save(&path);
        println!("{path}");
    }
}
