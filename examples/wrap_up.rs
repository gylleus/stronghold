//! Safe fixture: no pollers, executors, or live Orca connections.
//! Add --todos to preview Karl's todo list.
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
fn now() -> i64 {
    stronghold::control::server::now_ms()
}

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
    todos: bool,
    reports: ui::agent_reports::Panel,
}
impl Demo {
    fn new(shot: String) -> Self {
        let todos = std::env::args().any(|a| a == "--todos");
        let mut cases = vec![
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
        if todos {
            cases.insert(
                0,
                (
                    "Recompute progress",
                    "todo",
                    1,
                    "Authenticate gcloud to unblock progress checks.",
                ),
            );
            cases.insert(
                1,
                (
                    "Portal editor",
                    "todo",
                    1,
                    "Add the local callback to the portal Auth0 app.",
                ),
            );
            cases.insert(
                2,
                (
                    "Envoy",
                    "todo",
                    1,
                    "Add the contact DM id to ENVOY-CONTACTS.md.",
                ),
            );
        }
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
        let mut snapshot = ClanSnapshot::build(&data, now());
        let mut entries = Vec::new();
        let mut states = BTreeMap::new();
        let mut cleanup = CleanupPlan {
            evaluated_at_ms: now(),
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
            let mut report = Report::new(
                &serde_json::json!({"kind":kind,"summary":summary,
                    "action": if kind != "todo" { None } else { Some(match name {
                        "Recompute progress" => "gcloud auth login",
                        "Portal editor" => "Add http://localhost:9350/callback to Allowed Callback URLs.",
                        _ => "Add the contact DM id to ENVOY-CONTACTS.md.",
                    }) },
                    "action_type": if kind != "todo" { None } else { Some(if name == "Recompute progress" { "command" } else { "step" }) },
                }),
                Origin {
                    terminal_handle: Some(name.into()),
                    ..Default::default()
                },
                now() - hours * 60 * 60 * 1000,
            )
            .unwrap();
            if name == "Envoy" {
                report.snoozed_until_ms = Some(now() + 3_600_000);
            }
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
                .filter(|n| wrap_up::ready_to_wrap(n, &entries, &snapshot, Some(&cleanup), now()))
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
            todos,
            reports: Default::default(),
        }
    }
}
impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(if self.todos {
                    "Karl's to-do list · scratch fixture"
                } else {
                    "Done reports · scratch fixture"
                });
                if ui.button("Reports").clicked() {
                    self.reports.toggle();
                }
            });
            ui.columns(2, |columns| {
                if !self.todos {
                    columns[0].heading("Reports");
                }
                ui::agent_reports::rows_at(
                    &mut columns[0],
                    &self.entries,
                    &Default::default(),
                    &self.snapshot,
                    now(),
                    true,
                );
                if self.todos {
                    columns[1].heading("Click Done to tell the dwarf and resume work");
                    columns[1].label(
                        "Commands run only after Karl clicks Run in terminal and confirms in chat.",
                    );
                    columns[1].label("Snoozed tasks still keep the dwarf waiting on Karl.");
                    return;
                }
                columns[0].add_space(12.0);
                columns[0].weak("Selected older report");
                ui::agent_reports::rows_at(
                    &mut columns[0],
                    &self.entries[2..3],
                    &Default::default(),
                    &self.snapshot,
                    now(),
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
        } else if self.since.elapsed() > Duration::from_secs(3) {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(30));
    }
}
