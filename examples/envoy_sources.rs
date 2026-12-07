//! Settings → Envoy → Sources rendered offscreen. `--shot <png>` (plus `-write-off`,
//! `-gmail-hover` and, signed in to Gmail, `-gmail-on` shots), optionally `--light`, `--narrow`.
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use stronghold::envoy::settings::EnvoySettings;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .expect("--shot <png>");
    let ctx = egui::Context::default();
    stronghold::ui::theme::install(&ctx);
    ctx.set_theme(if args.iter().any(|a| a == "--light") {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    let settings = std::cell::RefCell::new(EnvoySettings::default());
    let connected = std::cell::Cell::new(false);
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Settings → Envoy");
            ui.separator();
            ui.strong("Sources");
            stronghold::ui::settings::envoy::source_rows(
                ui,
                &mut settings.borrow_mut(),
                connected.get(),
            );
        });
    };
    let gpu = headless::Gpu::new();
    let width = if args.iter().any(|a| a == "--narrow") {
        440
    } else {
        800
    };
    let mut capture = headless::Capture::new(&gpu, &ctx, [width, 240]);
    capture.idle(0.3, &mut draw);
    capture.shot(path);
    capture.click("Envoy can write to Slack", &mut draw);
    capture.idle(0.3, &mut draw);
    capture.shot(&path.replace(".png", "-write-off.png"));
    capture.click("Enabled", &mut draw);
    // egui hides tooltips after a click until the pointer moves on and back.
    capture.hover("Gmail", &mut draw);
    capture.hover("Enabled", &mut draw);
    capture.idle(1.5, &mut draw);
    capture.shot(&path.replace(".png", "-gmail-hover.png"));
    assert!(
        !settings.borrow().sources.slack.write,
        "the Slack box toggles write"
    );
    assert!(
        !settings.borrow().sources.gmail.enabled,
        "the disabled Enabled box ignores the click"
    );
    connected.set(true);
    capture.click("Enabled", &mut draw);
    capture.hover("Gmail", &mut draw);
    capture.idle(0.3, &mut draw);
    capture.shot(&path.replace(".png", "-gmail-on.png"));
    assert!(
        settings.borrow().sources.gmail.enabled,
        "signed in, the Enabled box turns Gmail on"
    );
}
