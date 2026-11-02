//! Synthetic treasury preview: cargo run --example token_spend -- --shot /tmp/treasury.png
//! Pass --light, --empty, or --unpriced to exercise incomplete pricing. Never reads real usage.
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use stronghold::claude::TokenCounts;
use stronghold::spend::{Day, Snapshot};
use stronghold::ui::{theme, token_spend::Dashboard};

fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args().collect();
    let shot = args
        .windows(2)
        .find(|w| w[0] == "--shot")
        .map(|w| w[1].clone());
    let light = args.iter().any(|a| a == "--light");
    let empty = args.iter().any(|a| a == "--empty");
    let unpriced = args.iter().any(|a| a == "--unpriced");
    eframe::run_native(
        "Token spend preview",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([660.0, 1100.0]),
            persist_window: false,
            ..Default::default()
        },
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(if light {
                egui::Theme::Light
            } else {
                egui::Theme::Dark
            });
            Ok(Box::new(Demo {
                dashboard: Dashboard::default(),
                spend: Arc::new(if empty {
                    Snapshot::default()
                } else {
                    sample(unpriced)
                }),
                shot,
                started: Instant::now(),
            }))
        }),
    )
}

fn sample(unpriced: bool) -> Snapshot {
    let mut spend = Snapshot::default();
    let today = stronghold::spend::today()
        .parse::<jiff::civil::Date>()
        .unwrap();
    for ago in 0..28 {
        let date = today
            .checked_sub(jiff::Span::new().days(ago))
            .unwrap()
            .to_string();
        let mut day = Day::default();
        for (provider, model, name, factor) in [
            ("Claude", "claude-opus-4-6", "Stonecarver", 1),
            (
                "Codex",
                if unpriced { "unknown" } else { "gpt-6.1-sol" },
                "Ironkeeper",
                2,
            ),
        ] {
            let output = (40_000 + ((ago * 71_731 + factor * 29_417) % 220_000)) as u64;
            let tokens = TokenCounts {
                output,
                input: output * 2,
                cache_read: output * 47,
                cache_creation: output / 2,
            };
            day.tokens.input += tokens.input;
            day.tokens.output += tokens.output;
            day.tokens.cache_read += tokens.cache_read;
            day.tokens.cache_creation += tokens.cache_creation;
            day.providers.insert(provider.into(), tokens);
            day.models.insert(format!("{provider} / {model}"), tokens);
            let id = format!("{provider}:demo-session");
            day.agents.insert(id.clone(), tokens);
            day.agent_models.entry(id.clone()).or_default().insert(
                format!("{provider} / {model}"),
                stronghold::spend::ModelUsage {
                    tokens,
                    cache_write_1h: 0,
                },
            );
            spend.names.insert(id, name.into());
        }
        spend.days.insert(date, day);
    }
    spend.with_estimates()
}

struct Demo {
    dashboard: Dashboard,
    spend: Arc<Snapshot>,
    shot: Option<String>,
    started: Instant,
}

impl eframe::App for Demo {
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.dashboard.show(ui, &self.spend));
        });
        if let Some(path) = &self.shot {
            let image = ui.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = image {
                let [w, h] = image.size;
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(path, &bytes, w as u32, h as u32, image::ColorType::Rgba8)
                    .expect("save preview");
                println!("saved {path}");
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.started.elapsed() > Duration::from_millis(500) {
                ui.ctx()
                    .send_viewport_cmd(
                        egui::ViewportCommand::Screenshot(egui::UserData::default()),
                    );
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
    }
}
