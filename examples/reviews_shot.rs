//! Fixture Reviews tab. Pass a screenshot path, optionally --expanded, --narrow or --spawn.

use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::model::NodeId;
use stronghold::review::mark::{MarkSource, Origin, ReadyMark};
use stronghold::review::queue::ReviewQueue;
use stronghold::review::view::{AgentRef, ReviewRow};
use stronghold::ui::reviews::reviews;

struct Demo {
    rows: Vec<ReviewRow>,
    spawn: Option<stronghold::ui::spawn::SpawnDialog>,
    dock: egui_dock::DockState<&'static str>,
    expand: bool,
    click_stage: u8,
    shot: Option<String>,
    since: Instant,
}

impl eframe::App for Demo {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        // Click the Not ready header in the fixed wide fixture before capture.
        if self.expand && self.since.elapsed() > Duration::from_millis(400) {
            let pos = egui::pos2(75.0, 454.0);
            match self.click_stage {
                0 => input.events.push(egui::Event::PointerMoved(pos)),
                1 | 2 => input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: self.click_stage == 1,
                    modifiers: egui::Modifiers::NONE,
                }),
                3 => input
                    .events
                    .push(egui::Event::PointerMoved(egui::pos2(5.0, 5.0))),
                _ => return,
            }
            self.click_stage += 1;
        }
    }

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
        egui::Panel::top("badge").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Review Bench");
                stronghold::ui::reviews::review_badge(ui, 1, 2);
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui_dock::DockArea::new(&mut self.dock)
                .show_inside(ui, &mut Viewer { rows: &self.rows });
        });
        if let Some(dialog) = &mut self.spawn {
            // Fixture only: never submit the returned plan to a runner.
            let _ = dialog.show(&ctx, &Default::default(), &Default::default());
        }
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
    rows: &'a [ReviewRow],
}
impl egui_dock::TabViewer for Viewer<'_> {
    type Tab = &'static str;
    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        egui::Id::new(*tab)
    }
    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        (*tab).into()
    }
    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        if *tab == "Reviews" {
            let _ = reviews(ui, self.rows, None, 20 * 86_400_000);
        } else {
            ui.label("Select a dwarf to view its details.");
        }
    }
}

fn main() -> eframe::Result {
    env_logger::init();
    use stronghold::review::github::{Ankra, Ci, Marker, MarkerKind, PrState, PrStatus};
    let now = 20 * 86_400_000;
    let mut queue = ReviewQueue::default();
    for (number, days, title) in [
        (
            8922,
            13,
            "Keep search results stable across collection updates",
        ),
        (8952, 10, "Refresh collection previews after publishing"),
        (10547, 1, "Guard the new recommendation configuration"),
        (869, 7, "Prepare the realtime index migration"),
    ] {
        let mark = ReadyMark::new(&format!("https://github.com/example/project/pull/{number}"), Some(title),
            Some("Verified behavior and documented the remaining review notes. This summary stays on one line; hover to read all the details and validation evidence."), Origin::default(), MarkSource::Cli, now - days * 86_400_000).unwrap();
        queue.add(&mark);
        let mut status = PrStatus {
            number,
            title: title.into(),
            url: mark.pr.url(),
            state: PrState::Open,
            head_sha: "abcdef123456789".into(),
            ci: Ci::Passing { total: 18 },
            ankra: Some(Ankra {
                verdict: Some("comments".into()),
                reviewed_sha: Some("abcdef123456789".into()),
            }),
            marker: None,
            review_decision: Some("REVIEW_REQUIRED".into()),
            merged_at: None,
            fetched_at_ms: now,
        };
        if number == 8952 {
            status.ankra.as_mut().unwrap().reviewed_sha = Some("0123456789abcde".into());
            status.marker = Some(Marker {
                kind: MarkerKind::Ready,
                sha: Some("0123456789abcde".into()),
                note: None,
            });
        }
        if number == 10547 {
            status.ankra.as_mut().unwrap().verdict = Some("changes requested".into());
        }
        if number == 869 {
            status.state = PrState::Draft;
            status.marker = Some(Marker {
                kind: MarkerKind::NotReady,
                sha: Some("abcdef123456789".into()),
                note: None,
            });
        }
        queue.apply_status(&mark.pr.url(), Ok(status), now);
    }
    let rows: Vec<_> = stronghold::review::view::rows(&queue, now, |_| None)
        .into_iter()
        .map(|mut row| {
            if row.number == 10547 {
                row.agent = Some(AgentRef {
                    id: NodeId::terminal("fixture"),
                    label: "Review dwarf".into(),
                    live: true,
                });
            }
            row
        })
        .collect();
    let spawn = std::env::args().any(|a| a == "--spawn").then(|| {
        use stronghold::orca::spawn::{Repo, Worktree};
        let mut dialog = stronghold::ui::spawn::SpawnDialog::default();
        dialog.form.mode = stronghold::spawn::ModeName::NewWorktree;
        dialog.open_kickoff(stronghold::spawn::kickoff::Kickoff::review(&rows[0]));
        dialog.set_catalog(stronghold::spawn::Catalog {
            repos: vec![Repo {
                id: "fixture-repo".into(),
                display_name: Some("project".into()),
                path: "/tmp/project".into(),
                ..Default::default()
            }],
            worktrees: vec![Worktree {
                id: "fixture-main".into(),
                repo_id: Some("fixture-repo".into()),
                path: "/tmp/project".into(),
                is_main_worktree: true,
                project_id: Some("github:example/project".into()),
                ..Default::default()
            }],
        });
        dialog
    });
    let shot = std::env::args().nth(1);
    let expand = std::env::args().any(|a| a == "--expanded");
    let narrow = std::env::args().any(|a| a == "--narrow");
    eframe::run_native(
        "Reviews fixture",
        eframe::NativeOptions {
            persist_window: false,
            persistence_path: std::env::var_os("STRONGHOLD_DATA_DIR")
                .map(|p| std::path::PathBuf::from(p).join("reviews-shot.ron")),
            viewport: egui::ViewportBuilder::default()
                .with_active(true)
                .with_always_on_top()
                .with_inner_size(if narrow {
                    [320.0, 850.0]
                } else if spawn.is_some() {
                    [880.0, 900.0]
                } else {
                    [880.0, 720.0]
                }),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            let mut dock = egui_dock::DockState::new(vec!["Details", "Reviews"]);
            let reviews = dock.find_tab(&"Reviews").unwrap();
            let _ = dock.set_active_tab(reviews);
            Ok(Box::new(Demo {
                rows,
                spawn,
                dock,
                expand: expand && !narrow,
                click_stage: 0,
                shot,
                since: Instant::now(),
            }))
        }),
    )
}
