//! Offscreen viewer evidence: cargo run --example file_viewer -- [output directory]
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::{
    file_paths::Location,
    ui::{file_viewer::FileViewer, theme},
};

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "docs/assets/tests/file-viewer".into());
    std::fs::create_dir_all(&out).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let gpu = headless::Gpu::new();
    for (name, size, file, dark) in [
        ("folder-desktop", [1280, 920], "tests/fixtures/files", true),
        ("folder-narrow", [540, 800], "tests/fixtures/files", false),
        (
            "report-desktop",
            [1280, 920],
            "tests/fixtures/files/report.md",
            true,
        ),
        (
            "report-narrow",
            [540, 1000],
            "tests/fixtures/files/report.md",
            false,
        ),
        (
            "source",
            [960, 600],
            "tests/fixtures/files/example.rs:4",
            true,
        ),
        (
            "missing",
            [960, 600],
            "tests/fixtures/files/missing.md",
            true,
        ),
        (
            "image-desktop",
            [1280, 920],
            "docs/assets/tests/file-viewer/report-desktop.png",
            true,
        ),
        (
            "image-narrow",
            [540, 800],
            "docs/assets/tests/file-viewer/report-desktop.png",
            false,
        ),
    ] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let mut viewer = FileViewer::default();
        viewer.focused = true;
        let path = format!("{}/{file}", root.display());
        viewer.open(&ctx, Location::resolve(&path, None).unwrap());
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        for frame in 0..20 {
            capture.frame(headless::input(size, frame as f64 * 0.1, vec![]), |ui| {
                egui::CentralPanel::default().show(ui, |ui| viewer.show(ui));
            });
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        capture.save(&format!("{out}/{name}.png"));
        if name == "image-narrow" {
            capture.click("Actual size", |ui| {
                egui::CentralPanel::default().show(ui, |ui| viewer.show(ui));
            });
            capture.idle(0.2, |ui| {
                egui::CentralPanel::default().show(ui, |ui| viewer.show(ui));
            });
            capture.save(&format!("{out}/image-actual-size.png"));
        }
    }
}
