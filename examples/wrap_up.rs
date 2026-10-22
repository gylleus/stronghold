//! Safe fixture: no pollers, executors, or live Orca connections.
//! STRONGHOLD_DATA_DIR=/tmp/wrap-up-fixture cargo run --example wrap_up -- /tmp/wrap-up.png
use eframe::egui::{self, Event, ViewportCommand};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use stronghold::{
    agent_reports::Report,
    attention::Entry,
    clan::ClanData,
    model::{ClanSnapshot, NodeKind, NodeState},
    orca::Terminal,
    review::mark::Origin,
    ui,
    worktrees::{Plan as CleanupPlan, PlanEntry, Verdict},
    wrap_up::{self, TerminalState, WorkStatus},
};
const NOW: i64 = 100 * 60 * 60 * 1000;

fn main() -> eframe::Result {
    let shot = std::env::args().nth(1).expect("screenshot output path");
    eframe::run_native(
        "Wrap up · scratch fixture",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([1380.0, 920.0]),
            persist_window: false,
            ..Default::default()
        },
        Box::new(move |cc| {
            ui::theme::install(&cc.egui_ctx);
            Ok(Box::new(Demo::new(shot)))
        }),
    )
}
struct Demo {
    snapshot: ClanSnapshot,
    entries: Vec<Entry>,
    plan: wrap_up::Plan,
    farm: ui::farm::FarmView,
    clan: ui::clan_view::ClanView,
    shot: String,
    since: Instant,
    requested: bool,
}
impl Demo {
    fn new(shot: String) -> Self {
        let cases = [
            ("Question", "question", 1, "Which release should I target?"),
            (
                "Map labels",
                "done",
                2,
                "Merged the map labels and checked the layout.",
            ),
            (
                "Old terminal",
                "done",
                42,
                "Finished yesterday; terminal has exited.",
            ),
            ("Inspector", "done", 3, "Review checks finished."),
        ];
        let data = ClanData {
            terminals: cases
                .iter()
                .map(|(name, _, _, _)| Terminal {
                    handle: (*name).into(),
                    title: Some((*name).into()),
                    connected: true,
                    worktree_path: Some(format!("/scratch/stronghold/{name}")),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut snapshot = ClanSnapshot::build(&data, NOW);
        let mut entries = Vec::new();
        let mut states = BTreeMap::new();
        let mut cleanup = CleanupPlan {
            evaluated_at_ms: NOW,
            ..Default::default()
        };
        for (name, kind, hours, summary) in cases {
            let node = snapshot
                .nodes
                .iter_mut()
                .find(|n| n.terminal_handle.as_deref() == Some(name))
                .unwrap();
            node.label = name.into();
            node.state = NodeState::Idle;
            node.kind = NodeKind::Terminal;
            let report = Report::new(
                &serde_json::json!({"kind":kind,"summary":summary}),
                Origin {
                    terminal_handle: Some(name.into()),
                    ..Default::default()
                },
                NOW - hours * 60 * 60 * 1000,
            )
            .unwrap();
            entries.push(Entry {
                node_id: node.id.to_string(),
                handle: name.into(),
                label: name.into(),
                slot: 0,
                queued_at_ms: report.at_ms,
                report: Some(report),
            });
            states.insert(
                name.into(),
                if name == "Old terminal" {
                    TerminalState::Dead
                } else {
                    TerminalState::Live
                },
            );
            cleanup.entries.push(PlanEntry {
                path: node.worktree_path.clone().unwrap(),
                wrap_up: WorkStatus {
                    clean: name != "Old terminal",
                    merged: name != "Old terminal",
                    no_open_pr: true,
                    warnings: if name == "Old terminal" {
                        vec![
                            "Uncommitted work: M src/menu.rs".into(),
                            "Unpushed work: 2 commits remain local".into(),
                        ]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                verdict: Verdict {
                    reasons: vec![if name == "Old terminal" {
                        "uncommitted and unpushed work".into()
                    } else {
                        "live terminal".into()
                    }],
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        let plan = wrap_up::plan(&entries, &snapshot, &states, &cleanup);
        let mut farm = ui::farm::FarmView::new();
        farm.set_reduce_motion(true);
        farm.set_attention(&entries);
        farm.set_ready_to_wrap(
            snapshot
                .nodes
                .iter()
                .filter(|n| wrap_up::ready_to_wrap(n, &entries, &snapshot, Some(&cleanup), NOW))
                .map(|n| n.id.clone())
                .collect(),
        );
        let mut clan = ui::clan_view::ClanView::new();
        clan.sync(&snapshot);
        Self {
            snapshot,
            entries,
            plan,
            farm,
            clan,
            shot,
            since: Instant::now(),
            requested: false,
        }
    }
}
impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Done reports · scratch fixture");
            ui.columns(2, |columns| {
                columns[0].heading("Reports");
                ui::agent_reports::rows_at(
                    &mut columns[0],
                    &self.entries,
                    &self.snapshot,
                    NOW,
                    true,
                );
                columns[0].add_space(12.0);
                columns[0].weak("Selected older report");
                ui::agent_reports::rows_at(
                    &mut columns[0],
                    &self.entries[2..3],
                    &self.snapshot,
                    NOW,
                    false,
                );
                ui::wrap_up::plan(&mut columns[1], &self.plan);
            });
            ui.separator();
            self.farm.show(ui, &self.snapshot, &mut self.clan);
        });
        let captured = ui.ctx().input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = captured {
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(
                &self.shot,
                &bytes,
                image.size[0] as u32,
                image.size[1] as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            println!("saved {}", self.shot);
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        } else if !self.requested && self.since.elapsed() > Duration::from_secs(3) {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
            self.requested = true;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(30));
    }
}
