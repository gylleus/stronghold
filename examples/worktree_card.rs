//! Dwarf details and tooltip on a synthetic Orca card; --shot saves a frame and exits.
//! --coordinator previews objective naming; --bare keeps only Orca's defaults.
//! --light or --dark picks the theme.

use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::{
    clan::ClanData,
    model::{ClanSnapshot, NodeId},
    orca::{AgentIdentity, Terminal},
};

struct Demo {
    snapshot: ClanSnapshot,
    view: stronghold::ui::clan_view::ClanView,
    shot: Option<String>,
    since: Instant,
    shooting: bool,
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let id = NodeId::terminal("term_card");
        let node = self.snapshot.node(&id).unwrap();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.columns(2, |columns| {
                columns[0].heading("Dwarf details");
                stronghold::ui::terminal::details_panel(
                    &mut columns[0],
                    node,
                    self.snapshot.worktree_cards.get("/wt/cards"),
                    None,
                    None,
                    0,
                );
                columns[1].heading("Hover tooltip");
                self.view.node_tooltip_ui(&mut columns[1], &id);
            });
        });
        let Some(path) = &self.shot else { return };
        if !self.shooting && self.since.elapsed() > Duration::from_millis(1200) {
            self.shooting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|i| {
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
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shot = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let mut card = stronghold::orca::spawn::parse_worktree_list(include_bytes!(
        "../tests/fixtures/orca/worktree_cards.json"
    ))
    .unwrap()
    .worktrees
    .remove(0);
    card.linked_pr = Some(serde_json::json!({"number":42,"state":"open"}));
    card.linear_issue_details = stronghold::orca::cards::parse_linear_issue(include_bytes!(
        "../tests/fixtures/orca/linear_issue.json"
    ))
    .unwrap();
    if args.iter().any(|a| a == "--bare") {
        card.comment = None;
        card.workspace_status = Some("in-progress".into());
        card.linked_pr = None;
        card.linked_linear_issue = None;
        card.linear_issue_details = None;
    }
    let data = ClanData {
        runs: if args.iter().any(|a| a == "--coordinator") {
            card.display_name = Some("Original worktree name".into());
            vec![stronghold::orca::Run {
                id: "run_demo".into(),
                objective: Some(
                    "Recs metafield filters on metaobject and product references".into(),
                ),
                coordinator_handle: Some("term_card".into()),
                ..Default::default()
            }]
        } else {
            vec![]
        },
        worktrees: vec![card],
        terminals: vec![Terminal {
            handle: "term_card".into(),
            title: Some("Worktree cards".into()),
            worktree_path: Some("/wt/cards".into()),
            branch: Some("refs/heads/cards".into()),
            connected: true,
            agent_identity: Some(AgentIdentity::Claude),
            ..Default::default()
        }],
        ..Default::default()
    };
    let snapshot = ClanSnapshot::build(&data, 0);
    let mut view = stronghold::ui::clan_view::ClanView::new();
    view.sync(&snapshot);
    eframe::run_native(
        "Worktree card",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([820.0, 480.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            if args.iter().any(|a| a == "--light") {
                cc.egui_ctx.set_theme(egui::Theme::Light);
            } else if args.iter().any(|a| a == "--dark") {
                cc.egui_ctx.set_theme(egui::Theme::Dark);
            }
            Ok(Box::new(Demo {
                snapshot,
                view,
                shot,
                since: Instant::now(),
                shooting: false,
            }))
        }),
    )
}
