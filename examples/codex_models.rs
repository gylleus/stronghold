//! Isolated preview of the shared Codex picker; no settings writes or agent launches.
//! cargo run --example codex_models -- /tmp/codex-models.png
use eframe::egui;
use std::time::{Duration, Instant};

struct Preview {
    model: Option<String>,
    effort: Option<String>,
    path: Option<String>,
    started: Instant,
    shooting: bool,
}

impl eframe::App for Preview {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Codex model choices");
            ui.label("Dwarves · New dwarf · Inspector · Lorekeeper");
            ui.add_space(12.0);
            stronghold::ui::codex_model::picker(ui, "preview", &mut self.model, &mut self.effort);
            ui.add_space(12.0);
            ui.weak("Codex default keeps the CLI's settings. Custom… accepts your own model id.");
        });
        let Some(path) = &self.path else { return };
        ctx.request_repaint_after(Duration::from_millis(50));
        if !self.shooting && self.started.elapsed() > Duration::from_millis(1500) {
            self.shooting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        if let Some(image) = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        }) {
            let [w, h] = image.size;
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(path, &bytes, w as u32, h as u32, image::ColorType::Rgba8).unwrap();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn main() -> eframe::Result {
    eframe::run_native(
        "Codex models preview",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([620.0, 220.0]),
            ..Default::default()
        },
        Box::new(|cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            Ok(Box::new(Preview {
                model: Some("gpt-6.1-sol".into()),
                effort: Some("high".into()),
                path: std::env::args().nth(1),
                started: Instant::now(),
                shooting: false,
            }))
        }),
    )
}
