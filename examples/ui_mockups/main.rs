//! Design-pass mockups, rendered headless with egui itself so they show what egui can do:
//! `cargo run --example ui_mockups -- OUT_DIR [--only <view>] [--scale 2] [--boards AUDIT_DIR]`.
//!
//! Each view is drawn from the app's tokens and component kit (`stronghold::ui::{tokens, kit}`)
//! in every interface palette and its supported appearances. All data is synthetic. No window opens.

mod boards;
mod capture;
mod views;

use eframe::egui;
use stronghold::ui::theme;
use stronghold::ui::tokens::{self, Direction, Tokens};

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
    let directions: Vec<Direction> = match arg("--direction") {
        Some(slug) => vec![
            Direction::ALL
                .into_iter()
                .find(|d| d.slug() == slug)
                .unwrap_or_else(|| panic!("unknown direction: {slug}")),
        ],
        None => Direction::ALL.to_vec(),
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
                if direction.dark(dark) != dark {
                    continue;
                }
                let t = Tokens::new(direction, dark);
                let ctx = context(t);
                let mut state = views::State::new(&t);
                let path = format!(
                    "{out}/{}-{}-{}.png",
                    view.name,
                    direction.slug(),
                    if dark { "dark" } else { "light" }
                );
                gpu.capture(&ctx, view.size, scale, 6, &path, |ui| {
                    // The views paint with `t`, the kit with the context's tokens.
                    debug_assert_eq!(tokens::of(ui), t);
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

/// A context with the app's theme in `t`'s palette and theme.
fn context(t: Tokens) -> egui::Context {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    theme::set_direction(&ctx, t.direction);
    ctx.set_theme(if t.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx
}
