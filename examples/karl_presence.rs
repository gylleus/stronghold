//! Native headless QA; no window, network, app process or real presence writes.
//! cargo run --example karl_presence -- artifacts/karl-presence
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use stronghold::{
    presence::{self, Presence, State},
    ui,
};

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    // Set before rendering starts any threads. Keep QA away from Karl's settings/data.
    unsafe {
        std::env::set_var("STRONGHOLD_DATA_DIR", dir.path());
        std::env::set_var("STRONGHOLD_SETTINGS", dir.path().join("settings.json"));
    }
    stronghold::user::set(&stronghold::user::UserSettings {
        name: Some("Karl".into()),
    });
    let gpu = headless::Gpu::new();
    for size in [[1200, 360], [390, 500]] {
        for (label, state) in [
            ("away", State::Away),
            ("desk", State::AtDesk),
            ("focus", State::Focus),
        ] {
            let path = dir.path().join(presence::FILE);
            let saved = Presence::default()
                .change(
                    state,
                    if state == State::AtDesk {
                        ""
                    } else {
                        "Out for lunch; carry on with reversible work."
                    },
                    (state != State::AtDesk).then(|| "2026-12-07T14:30:00Z".into()),
                    "2026-12-07T11:00:00Z",
                )
                .unwrap();
            presence::save(&path, &saved).unwrap();
            let mut panel = ui::presence::Panel::new(path);
            let ctx = egui::Context::default();
            ui::theme::install(&ctx);
            ctx.set_theme(egui::Theme::Dark);
            let mut capture = headless::Capture::new(&gpu, &ctx, size);
            let mut draw = |ui: &mut egui::Ui| {
                ui::top_bar::panel().show(ui, |ui| {
                    ui::top_bar::top_bar(ui, &Default::default(), &Default::default());
                });
                egui::Panel::top("karl_presence").show(ui, |ui| panel.show(ui));
            };
            for i in 0..5 {
                capture.frame(headless::input(size, i as f64 * 0.1, vec![]), &mut draw);
            }
            capture.save(&format!("{out}/{label}-{}.png", size[0]));
            if state == State::Away {
                capture.click("Details…", &mut draw);
                for i in 0..3 {
                    capture.frame(
                        headless::input(size, 1.0 + i as f64 * 0.1, vec![]),
                        &mut draw,
                    );
                }
                capture.save(&format!("{out}/details-{}.png", size[0]));
            }
        }
    }
}
