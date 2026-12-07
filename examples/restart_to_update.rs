//! Safe, static update states: no worker, installer, restart or clan services.
//! STRONGHOLD_DATA_DIR=/tmp/stronghold-update-demo cargo run --example restart_to_update -- --shot /tmp/stronghold-updates.png
use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::{
    ui::update::{details, label},
    update::Snapshot,
};
struct Demo {
    shot: String,
    started: Instant,
}
impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Restart to update");
            ui.weak("Scratch examples · buttons have no effects");
            ui.add_space(12.0);
            egui::Grid::new("states").num_columns(2).spacing([18.0, 18.0]).show(ui, |ui| {
                for index in 0..4 {
                    ui.push_id(index, |ui| {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.vertical(|ui| {
                            ui.set_width(470.0);
                            ui.set_min_height(285.0);
                            let state = Snapshot {
                                installed_binary: "/scratch/Applications/Stronghold.app/Contents/MacOS/stronghold".into(),
                                installed_commit: Some(if index == 0 { "b7a950c" } else { "a1b2c3d" }.into()),
                                restart_ready: index == 0,
                                main_checkout: Some("/scratch/repo".into()),
                                merges: if index == 0 { vec![] } else { vec!["Merge Review Bench".into(), "Merge dwarf cycle hotkeys".into(), "Merge Inspector core".into()] },
                                commits_behind: if index == 0 { 0 } else { 8 },
                                ..Default::default()
                            };
                            let installing = index == 2;
                            let error = (index == 3).then_some("Installer exited with status 1; the window stays open.");
                            let log = match index {
                                2 => "Compiling stronghold v0.1.0\nBuilding release bundle…",
                                3 => "error: failed to build stronghold\nThe full error tail appears here. Fix it and retry Install & restart.",
                                _ => "",
                            };
                            if let Some(text) = label(&state, installing, error) {
                                ui.label(text);
                            }
                            ui.separator();
                            details(ui, &state, installing, log, error, &mut None);
                            });
                        });
                    });
                    if index % 2 == 1 { ui.end_row(); }
                }
            });
        });
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.started.elapsed() > Duration::from_millis(1200) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        if let Some(image) = ctx.input(|i| {
            i.raw.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        }) {
            let [w, h] = image.size;
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(
                &self.shot,
                &bytes,
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
fn main() -> eframe::Result {
    env_logger::init();
    assert!(
        std::env::var_os("STRONGHOLD_DATA_DIR").is_some(),
        "Set a scratch data directory"
    );
    let args: Vec<_> = std::env::args().collect();
    let shot = args
        .windows(2)
        .find(|p| p[0] == "--shot")
        .map(|p| p[1].clone())
        .expect("--shot required");
    eframe::run_native(
        "Restart to update — scratch",
        eframe::NativeOptions {
            persistence_path: std::env::var_os("STRONGHOLD_DATA_DIR")
                .map(|dir| std::path::PathBuf::from(dir).join("update-example.ron")),
            viewport: egui::ViewportBuilder::default().with_inner_size([1020.0, 750.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            Ok(Box::new(Demo {
                shot,
                started: Instant::now(),
            }))
        }),
    )
}
