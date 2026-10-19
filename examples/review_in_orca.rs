//! Isolated review controls; clicks only record an action. Pass a screenshot path to exit after capture.

use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::model::NodeId;
use stronghold::review::mark::{MarkSource, Origin, ReadyMark};
use stronghold::review::queue::ReviewQueue;
use stronghold::review::view::{AgentRef, ReviewRow};
use stronghold::ui::review::{SectionState, node_orca_menu, review_section};

struct Demo {
    rows: Vec<ReviewRow>,
    last: String,
    shot: Option<String>,
    since: Instant,
    shooting: bool,
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Selected dwarf");
            ui.horizontal(|ui| {
                ui.label("review-worker");
                if let Some(action) = node_orca_menu(ui, &NodeId::terminal("fixture")) {
                    self.last = format!("{action:?}");
                }
            });
            ui.separator();
            if let Some(action) = review_section(
                ui,
                &self.rows,
                None,
                1000,
                SectionState {
                    open: true,
                    scroll: false,
                },
            ) {
                self.last = format!("{action:?}");
            }
            ui.separator();
            ui.label("Palette actions");
            for action in stronghold::ui::commands::ACTIONS
                .iter()
                .filter(|a| ["diff_in_orca", "pr_in_orca", "link_in_orca"].contains(&a.key))
            {
                if ui.button(action.title).clicked() {
                    self.last = action.key.into();
                }
            }
            ui.label(&self.last);
        });
        let Some(path) = &self.shot else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
        if !self.shooting && self.since.elapsed() > Duration::from_millis(1200) {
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
    let mut queue = ReviewQueue::default();
    queue.add(
        &ReadyMark::new(
            "https://github.com/example/project/pull/7",
            Some("Review navigation"),
            None,
            Origin::default(),
            MarkSource::Cli,
            0,
        )
        .unwrap(),
    );
    let rows = queue
        .entries()
        .map(|e| {
            ReviewRow::from_entry(
                e,
                Some(AgentRef {
                    id: NodeId::terminal("fixture"),
                    label: "review-worker".into(),
                    live: true,
                }),
            )
        })
        .collect();
    let shot = std::env::args().nth(1);
    eframe::run_native(
        "Review fixture",
        eframe::NativeOptions {
            persist_window: false,
            persistence_path: std::env::var_os("STRONGHOLD_DATA_DIR")
                .map(|p| std::path::PathBuf::from(p).join("review.ron")),
            viewport: egui::ViewportBuilder::default().with_inner_size([500.0, 480.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            Ok(Box::new(Demo {
                rows,
                last: String::new(),
                shot,
                since: Instant::now(),
                shooting: false,
            }))
        }),
    )
}
