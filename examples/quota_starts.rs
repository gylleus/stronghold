//! Static quota-aware spawn preview. Uses restart_to_update's screenshot harness.
//! STRONGHOLD_DATA_DIR=/tmp/stronghold-quota-demo cargo run --example quota_starts -- --shot /tmp/stronghold-quota.png
//! No Orca calls, settings writes, or session launches.
use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::orca::spawn::Repo;
use stronghold::quota::Quotas;
use stronghold::spawn::{Catalog, DwarfSettings, ModeName};
use stronghold::ui::spawn::{SpawnClan, SpawnDialog};
struct Demo {
    shot: String,
    started: Instant,
    dialog: SpawnDialog,
    settings_view: bool,
}
impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Quota-aware dwarf starts");
            ui.weak("Static fixture · launches disabled");
            if self.settings_view {
                ui.add_space(20.0);
                ui.heading("Settings → General");
                stronghold::ui::settings::general::spawn_preferences(
                    ui,
                    &mut self.dialog.form.spawn_settings,
                );
            }
            stronghold::ui::quota::quota_chips(
                ui,
                &self.dialog.form.quotas,
                stronghold::control::server::now_ms(),
            );
        });
        if !self.settings_view {
            let _ = self.dialog.show(
                &ctx,
                &SpawnClan::default(),
                &DwarfSettings {
                    model: Some("opus".into()),
                    effort: Some("xhigh".into()),
                    ..Default::default()
                },
            );
        }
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
        "Quota-aware starts — scratch",
        eframe::NativeOptions {
            persistence_path: std::env::var_os("STRONGHOLD_DATA_DIR")
                .map(|dir| std::path::PathBuf::from(dir).join("quota-example.ron")),
            viewport: egui::ViewportBuilder::default().with_inner_size([1020.0, 800.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            let now = stronghold::control::server::now_ms();
            let bytes = serde_json::to_vec(&serde_json::json!({"ok":true,"result":{"rateLimits":{
                "claude":{"status":"ok","weekly":{"usedPercent":83,"resetsAt":now + 86_400_000},
                    "session":{"usedPercent":21,"resetsAt":now + 7_200_000}},
                "codex":{"status":"ok","weekly":{"usedPercent":27,"resetsAt":now + 172_800_000}}
            }}}))
            .unwrap();
            let mut dialog = SpawnDialog::default();
            dialog.open(None);
            dialog.set_catalog(Catalog {
                repos: vec![Repo {
                    id: "scratch".into(),
                    path: "/scratch/stronghold".into(),
                    ..Default::default()
                }],
                worktrees: vec![],
            });
            dialog.form.mode = ModeName::NewWorktree;
            dialog.form.repo_id = Some("scratch".into());
            dialog.form.name = "quota-starts".into();
            dialog.form.prompt =
                "Implement quota-aware dwarf starts. Use fixtures; never start real dwarves."
                    .into();
            dialog.form.quotas = Quotas::from_account_list(
                &stronghold::orca::accounts::parse_account_list(&bytes).unwrap(),
                now,
            );
            Ok(Box::new(Demo {
                shot,
                started: Instant::now(),
                dialog,
                settings_view: args.iter().any(|a| a == "--settings"),
            }))
        }),
    )
}
