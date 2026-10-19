//! Isolated automation panel preview; buttons record their action without calling Orca.

use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::orca::Terminal;
use stronghold::orca::automations::{
    AutomationSnapshot, parse_automations_list, parse_automations_runs,
};

struct Demo {
    snapshot: AutomationSnapshot,
    terminals: Vec<Terminal>,
    action: String,
    shot: Option<String>,
    since: Instant,
    shooting: bool,
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if let Some(action) = stronghold::ui::automations::contents(
                    ui,
                    &self.snapshot,
                    &self.terminals,
                    false,
                    None,
                ) {
                    self.action = format!("Preview action: {action:?}");
                }
                ui.label(&self.action);
            });
        let Some(path) = &self.shot else { return };
        ctx.request_repaint_after(Duration::from_millis(50));
        if !self.shooting && self.since.elapsed() > Duration::from_millis(1500) {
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
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shot = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1).cloned());
    eframe::run_native(
        "Automations preview",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([680.0, 540.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            let mut snapshot = AutomationSnapshot {
                list: parse_automations_list(include_bytes!(
                    "../tests/fixtures/orca/automations_list.json"
                ))
                .unwrap(),
                runs: parse_automations_runs(include_bytes!(
                    "../tests/fixtures/orca/automations_runs.json"
                ))
                .unwrap(),
            };
            snapshot.list.automations[0].name = "Daily repository review".into();
            Ok(Box::new(Demo {
                snapshot,
                terminals: vec![Terminal {
                    handle: "preview".into(),
                    worktree_id: Some("workspace".into()),
                    tab_id: Some("tab".into()),
                    leaf_id: Some("leaf".into()),
                    pty_id: Some("pty".into()),
                    connected: true,
                    ..Default::default()
                }],
                action: String::new(),
                shot,
                since: Instant::now(),
                shooting: false,
            }))
        }),
    )
}
