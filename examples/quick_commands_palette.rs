//! Synthetic palette preview: --shot <png> captures and exits; --empty shows setup guidance.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use eframe::egui;
use stronghold::ui::commands::{ActionContext, QuickCommandEntry};
use stronghold::ui::search::SearchPalette;

struct Demo {
    palette: SearchPalette,
    actions: ActionContext,
    shot: Option<String>,
    since: Instant,
    shooting: bool,
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ui.label("Quick Commands fixture — no commands are executed");
        self.palette
            .show(&ctx, None, None, &BTreeSet::new(), &self.actions, &[]);
        let Some(path) = &self.shot else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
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
    let args: Vec<_> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let empty = args.iter().any(|a| a == "--empty");
    let entries = if empty {
        vec![]
    } else {
        stronghold::orca::quick_commands::parse(include_bytes!(
            "../src/orca/quick_commands/fixture.json"
        ))
        .unwrap()
        .into_iter()
        .filter(|c| c.applies_to(Some("repo-a")))
        .map(|c| QuickCommandEntry {
            disabled_reason: c.disabled_reason(),
            id: c.id,
            label: c.label,
            worktree: Some("repo-a::/scratch/wt".into()),
        })
        .collect()
    };
    eframe::run_native(
        "Quick Commands preview",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([650.0, 650.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            let mut palette = SearchPalette::default();
            palette.open();
            Ok(Box::new(Demo {
                palette,
                actions: ActionContext {
                    quick_commands: entries,
                    quick_commands_hint: empty
                        .then(|| stronghold::orca::quick_commands::EMPTY_HINT.into()),
                    ..Default::default()
                },
                shot,
                since: Instant::now(),
                shooting: false,
            }))
        }),
    )
}
