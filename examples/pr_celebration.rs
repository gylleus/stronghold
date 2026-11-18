//! Isolated fixture: `cargo run --example pr_celebration -- --shot /tmp/cheer.png --at-ms 380`.
//! Add `--reduced-motion`, `--3d`, or `--small`. Without --shot, press Y to cheer again.
use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::{
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    ui::{clan_view::ClanView, farm::FarmView},
};

struct Demo {
    farm: FarmView,
    clan: ClanView,
    snapshot: ClanSnapshot,
    shot: Option<String>,
    age: f64,
    started: Instant,
    triggered: bool,
    requested: bool,
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.shot.is_some() {
            ctx.input_mut(|i| {
                i.time = if self.triggered {
                    10.0 + self.age
                } else {
                    10.0
                }
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(
                "PR arrival · Y to replay · two PRs coalesced on the dwarf + Treasury fallback",
            );
            self.farm.show(ui, &self.snapshot, &mut self.clan);
        });
        self.farm.three_d.finish_frame(&ctx);
        if (!self.triggered && self.started.elapsed() > Duration::from_millis(600))
            || ctx.input(|i| i.key_pressed(egui::Key::Y))
        {
            let now = ctx.input(|i| i.time);
            for _ in 0..2 {
                self.farm.celebrate_pr(Some(NodeId::terminal("demo")), now);
            }
            self.farm.celebrate_pr(None, now);
            self.triggered = true;
        }
        ctx.request_repaint_after(Duration::from_millis(33));
        if let Some(path) = &self.shot {
            if !self.requested && self.started.elapsed() > Duration::from_millis(1800) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                self.requested = true;
            }
            let image = ctx.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = image {
                let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    path,
                    &bytes,
                    image.size[0] as u32,
                    image.size[1] as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn node(id: NodeId, kind: NodeKind, label: &str) -> Node {
    Node {
        id,
        kind,
        label: label.into(),
        terminal_handle: Some("demo".into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: Some("/demo/orca/workspaces/stronghold/celebration".into()),
        branch: Some("celebration".into()),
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
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let shot = value("--shot");
    let age = value("--at-ms").map_or(0.38, |v| v.parse::<f64>().unwrap() / 1000.0);
    let still = args.iter().any(|a| a == "--reduced-motion");
    let three_d = args.iter().any(|a| a == "--3d");
    let small = args.iter().any(|a| a == "--small");
    eframe::run_native(
        "PR celebration",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size(if small {
                [420.0, 420.0]
            } else {
                [960.0, 640.0]
            }),
            persist_window: false,
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            cc.egui_ctx
                .style_mut_of(egui::Theme::Dark, |style| style.animation_time = 0.0);
            let mut snapshot = ClanSnapshot::default();
            snapshot.nodes.extend([
                node(NodeId::king(), NodeKind::King, "King"),
                node(NodeId::terminal("demo"), NodeKind::Terminal, "PR dwarf"),
            ]);
            let mut clan = ClanView::new();
            clan.sync(&snapshot);
            let mut farm = FarmView::new();
            farm.set_reduce_motion(still);
            farm.three_d.set_render_state(cc.wgpu_render_state.clone());
            farm.three_d.enabled = three_d;
            farm.three_d.camera.first_person = false;
            Ok(Box::new(Demo {
                farm,
                clan,
                snapshot,
                shot,
                age,
                started: Instant::now(),
                triggered: false,
                requested: false,
            }))
        }),
    )
}
