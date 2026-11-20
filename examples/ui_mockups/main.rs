//! Design-pass mockups, rendered headless with egui itself so they show what egui can do:
//! `cargo run --example ui_mockups -- OUT_DIR [--only <view>] [--scale 2] [--boards AUDIT_DIR]`.
//!
//! Each view is drawn from the proposed tokens (`tokens.rs`) and components (`kit.rs`) in both
//! directions (Graphite, Forge) and both themes. All data is synthetic. No window opens.

mod boards;
mod capture;
mod kit;
mod tokens;
mod views;

use eframe::egui;
use tokens::{Direction, Tokens};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).expect("output directory").clone();
    let arg = |key: &str| {
        args.iter()
            .position(|a| a == key)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let only = arg("--only");
    let scale: f32 = arg("--scale").map_or(2.0, |s| s.parse().unwrap());
    let directions: Vec<Direction> = match arg("--direction").as_deref() {
        Some("graphite") => vec![Direction::Graphite],
        Some("forge") => vec![Direction::Forge],
        _ => vec![Direction::Graphite, Direction::Forge],
    };
    let themes: Vec<bool> = match arg("--theme").as_deref() {
        Some("dark") => vec![true],
        Some("light") => vec![false],
        _ => vec![true, false],
    };
    std::fs::create_dir_all(&out).unwrap();
    let gpu = capture::Gpu::new();
    for view in views::ALL {
        if only.as_deref().is_some_and(|o| o != view.name) {
            continue;
        }
        for &direction in &directions {
            for &dark in &themes {
                let t = Tokens::new(direction, dark);
                let ctx = egui::Context::default();
                tokens::install(&ctx, &t);
                let mut state = views::State::new(&t);
                let path = format!(
                    "{out}/{}-{}-{}.png",
                    view.name,
                    direction.slug(),
                    if dark { "dark" } else { "light" }
                );
                gpu.capture(&ctx, view.size, scale, 6, &path, |ui| {
                    (view.draw)(ui, &t, &mut state)
                });
                println!("{path}");
            }
        }
    }
    if let Some(audit) = arg("--boards") {
        boards::render(&gpu, &audit, &out);
    }
}
