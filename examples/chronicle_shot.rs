//! Scratch Chronicle fixture; screenshot readback follows reviews_shot.rs.
use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::history::{Event, History, Kind, Snapshot};
struct Demo {
    panel: stronghold::ui::chronicle::Panel,
    history: Snapshot,
    dock: egui_dock::DockState<&'static str>,
    shot: Option<String>,
    since: Instant,
}
impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Complete GPU readbacks for the fixture screenshot.
        if let Some(render) = frame.wgpu_render_state() {
            let _ = render.device.poll(eframe::wgpu::PollType::Poll);
        }
        let ctx = ui.ctx().clone();
        if self.since.elapsed() < Duration::from_secs(2) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }

        egui::Panel::top("away").show(ui, |ui| {
            stronghold::ui::chronicle::away_card(
                ui,
                &stronghold::ui::chronicle::Summary {
                    merged: 2,
                    reports: 3,
                    questions: 1,
                    failed: 1,
                    finishes: 2,
                },
            );
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui_dock::DockArea::new(&mut self.dock).show_inside(
                ui,
                &mut Viewer {
                    panel: &mut self.panel,
                    history: &self.history,
                },
            );
        });
        let Some(path) = &self.shot else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.since.elapsed() > Duration::from_millis(1200) {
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
struct Viewer<'a> {
    panel: &'a mut stronghold::ui::chronicle::Panel,
    history: &'a Snapshot,
}
impl egui_dock::TabViewer for Viewer<'_> {
    type Tab = &'static str;
    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        egui::Id::new(*tab)
    }
    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        (*tab).into()
    }
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut Self::Tab) {
        let _ = self.panel.show(ui, self.history);
    }
}
fn main() -> eframe::Result {
    let dir = std::env::var_os("STRONGHOLD_DATA_DIR").expect("set a scratch STRONGHOLD_DATA_DIR");
    let history = History::new(std::path::Path::new(&dir));
    let now = jiff::Zoned::now()
        .start_of_day()
        .unwrap()
        .timestamp()
        .as_millisecond()
        + 12 * 3_600_000;
    let events = [
        (
            Kind::Merge,
            "Search dwarf",
            "shop",
            "Keep search results stable across collection updates",
            0,
        ),
        (
            Kind::Report,
            "Chronicle dwarf",
            "stronghold",
            "Clan chronicle is ready, with durable history and a catch-up card",
            1,
        ),
        (
            Kind::Acknowledged,
            "Review dwarf",
            "shop",
            "Review Bench now groups PRs by readiness",
            2,
        ),
        (
            Kind::WrappedUp,
            "Treasury dwarf",
            "stronghold",
            "Daily token totals persist across restarts",
            3,
        ),
        (
            Kind::Finish,
            "Cleanup dwarf",
            "stronghold",
            "Finished: safely removed stale worktrees",
            25,
        ),
        (
            Kind::FailedRun,
            "Index dwarf",
            "shop",
            "Refresh search index — failed task: rebuild timed out",
            26,
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (kind, label, repo, summary, hours))| Event {
        id: format!("fixture:{i}"),
        kind,
        at_ms: now - hours * 3_600_000,
        observed: false,
        dwarf: label.into(),
        label: label.into(),
        repo: Some(repo.into()),
        summary: summary.into(),
        url: (kind == Kind::Merge).then(|| "https://github.com/example/shop/pull/1".into()),
        report: None,
        finish: None,
        run_id: None,
    })
    .collect::<Vec<_>>();
    history.append(&events).unwrap();
    let snapshot = history.read().unwrap();
    let shot = std::env::args().nth(1);
    let narrow = std::env::args().any(|a| a == "--narrow");
    eframe::run_native(
        "Chronicle fixture",
        eframe::NativeOptions {
            persist_window: false,
            persistence_path: Some(std::path::PathBuf::from(dir).join("chronicle-shot.ron")),
            viewport: egui::ViewportBuilder::default()
                .with_active(true)
                .with_always_on_top()
                .with_inner_size(if narrow {
                    [360.0, 850.0]
                } else {
                    [930.0, 760.0]
                }),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            Ok(Box::new(Demo {
                panel: Default::default(),
                history: snapshot,
                dock: egui_dock::DockState::new(vec!["Chronicle"]),
                shot,
                since: Instant::now(),
            }))
        }),
    )
}
