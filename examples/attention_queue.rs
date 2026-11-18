//! Add `--failures` to preview the run failure details with synthetic tasks.
//!
//! `STRONGHOLD_DATA_DIR=/tmp/queue-demo cargo run --example attention_queue -- --shot /tmp/queue.png`
//! Envoy cards: add `--envoy`. If wgpu renders blank, build with `--features eframe/glow`
//! and pass `--renderer glow`. Envoy fixtures always use a temporary report store.

use eframe::egui::{self, Event, ViewportCommand};
use std::time::{Duration, Instant};
use stronghold::{
    attention::AttentionQueue,
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    ui::{
        clan_view::ClanView,
        farm::FarmView,
        keys::{self, KeyCommand},
    },
};

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|a| a == "--shot")
        .map(|i| args[i + 1].clone());
    let failures = args.iter().any(|a| a == "--failures");
    let envoy = args.iter().any(|a| a == "--envoy");
    let narrow = failures || envoy || args.iter().any(|a| a == "--narrow");
    eframe::run_native(
        "Audience",
        eframe::NativeOptions {
            renderer: args
                .iter()
                .position(|a| a == "--renderer")
                .map(|i| args[i + 1].parse().expect("available renderer"))
                .unwrap_or_default(),
            viewport: egui::ViewportBuilder::default().with_inner_size(if envoy {
                [740.0, 950.0]
            } else if narrow {
                [420.0, 800.0]
            } else {
                [1280.0, 800.0]
            }),
            persist_window: false,
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            let mut demo = Demo::new(shot, narrow);
            if envoy {
                demo.envoy_fixture();
            }
            if failures {
                demo.failure_fixture();
                cc.egui_ctx
                    .data_mut(|d| d.insert_temp(egui::Id::new(("run-failures", "demo")), true));
            }
            Ok(Box::new(demo))
        }),
    )
}

struct Demo {
    snapshot: ClanSnapshot,
    clan: ClanView,
    farm: FarmView,
    queue: AttentionQueue,
    shot: Option<String>,
    since: Instant,
    stage: u8,
    failures: bool,
    envoy: bool,
    drafts: Vec<stronghold::envoy::drafts::Draft>,
    draft_panel: stronghold::ui::envoy::DraftsPanel,
}

impl Demo {
    fn new(shot: Option<String>, narrow: bool) -> Self {
        let mut snapshot = ClanSnapshot::default();
        for (name, state) in [
            ("Ash", NodeState::Working),
            ("Birch", NodeState::Idle),
            ("Cedar", NodeState::NeedsInput),
            ("Elm", NodeState::Working),
            ("Pine", NodeState::Working),
        ] {
            snapshot.nodes.push(Node {
                status_summary: None,
                mission: None,
                id: NodeId::terminal(name),
                kind: NodeKind::Terminal,
                label: name.into(),
                terminal_handle: Some(name.into()),
                live: true,
                run_id: None,
                task_id: None,
                dispatch_id: None,
                agent: None,
                worktree_path: Some("/x/orca/workspaces/demo/queue".into()),
                branch: None,
                last_output_ms: None,
                preview: None,
                state,
                worker_state: None,
                dispatch_status: None,
                worker_terminal_state: None,
                released_at_ms: None,
                parked_at_ms: None,
            });
        }
        let mut queue = AttentionQueue::default();
        for (index, slot) in [(0, 1), (1, 1), (2, 3)] {
            queue.enqueue(&snapshot.nodes[index], slot, index as i64);
        }
        if narrow {
            let mut envoy = snapshot.nodes[4].clone();
            envoy.id = NodeId::terminal("Envoy");
            envoy.kind = NodeKind::Envoy;
            envoy.label = "Envoy".into();
            snapshot.nodes.push(envoy);
        }
        snapshot.add_king();
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        let mut farm = FarmView::new();
        farm.set_reduce_motion(false);
        farm.set_attention(queue.ordered_entries());
        Self {
            snapshot,
            clan,
            farm,
            queue,
            shot,
            since: Instant::now(),
            stage: 0,
            failures: false,
            envoy: false,
            drafts: Vec::new(),
            draft_panel: Default::default(),
        }
    }

    fn failure_fixture(&mut self) {
        use serde_json::json;
        let now = stronghold::control::server::now_ms();
        let mut data = stronghold::clan::ClanData::default();
        data.runs.push(
            serde_json::from_value(
                json!({"id":"demo", "objective":"Restore checkout", "coordinator_handle":"Ash"}),
            )
            .unwrap(),
        );
        data.tasks.insert("demo".into(), [
            ("Compile checkout", "Build failed: unresolved import", "error[E0432]: unresolved import `payments::Receipt`"),
            ("Run integration tests", "Database connection refused", "checkout_test failed\nConnection refused at localhost:5432"),
        ].into_iter().enumerate().map(|(i, (title, reason, output))| {
            let handle = format!("worker{i}");
            data.terminals.push(stronghold::orca::Terminal { handle:handle.clone(), preview:Some(output.into()), ..Default::default() });
            serde_json::from_value(json!({"id":format!("task{i}"), "status":"failed", "display_name":title, "result":reason, "assignee_handle":handle, "completed_at":now - 70 * 60_000})).unwrap()
        }).collect());
        self.snapshot.runs = vec![stronghold::model::RunSummary {
            id: "demo".into(),
            objective: Some("Restore checkout".into()),
            coordinator: Some(NodeId::terminal("Ash")),
            task_counts: Some(stronghold::model::TaskCounts {
                failed: 2,
                completed: 5,
                ..Default::default()
            }),
        }];
        self.snapshot.nodes[0].run_id = Some("demo".into());
        self.snapshot.run_failures.insert(
            "demo".into(),
            stronghold::whip::rules::failures::for_run(&data, "demo"),
        );
        self.failures = true;
    }

    fn envoy_fixture(&mut self) {
        use serde_json::json;
        let now = stronghold::control::server::now_ms();
        let scratch = tempfile::tempdir().expect("fixture directory");
        let dir = scratch.path();
        let ask = stronghold::ask::AskRequest::from_params(&json!({
            "question":"Does Friday still work for the delivery?", "context":"Review this reply, or give me a new date.",
            "severity":"warn", "thread":"C123:1791300000.000001", "origin":{"terminal_handle":"Envoy"}
        })).unwrap();
        let mut report = stronghold::agent_reports::Report::new(
            &json!({"kind":"question", "summary":ask.question}),
            ask.origin.clone(),
            now - 60_000,
        )
        .unwrap();
        report.envoy = Some(stronghold::agent_reports::EnvoyItem::ask(
            &ask,
            report.id.clone(),
        ));
        report.label = "Envoy".into();
        let mut draft = stronghold::envoy::drafts::Draft::reply(
            stronghold::envoy::drafts::ReplyTo { conversation:"C123".into(), ts:"1791300000.000001".into() },
            None, "Friday works for me. Please send the final checklist by Thursday afternoon so I can review it before delivery.".into(),
            "The team needs a confirmed delivery date.".into(), now - 50_000,
        );
        draft.id = "envoy-draft-39".into();
        self.drafts = vec![draft];
        let mut store =
            stronghold::agent_reports::Store::open(&dir.join(stronghold::agent_reports::FILE))
                .unwrap();
        store.upsert_envoy(report).unwrap();
        store
            .reconcile_envoy_items(&stronghold::agent_reports::envoy::items::DerivedItems::new(
                Some(&self.drafts),
                Some(&stronghold::envoy::EnvoyStuck {
                    count: 3,
                    waited_ms: 7 * 60_000,
                    reason: stronghold::envoy::EnvoyBlockReason::Waiting,
                    detail: String::new(),
                    fixes: vec![
                        stronghold::envoy::EnvoyFix::DeliverNow,
                        stronghold::envoy::EnvoyFix::OpenEnvoy,
                    ],
                }),
                now,
            ))
            .unwrap();
        drop(store);
        self.queue = AttentionQueue::load(dir.join(stronghold::attention::FILE));
        self.snapshot.apply_reports(self.queue.ordered_entries());
        self.envoy = true;
    }

    fn capture(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.as_ref() else {
            return;
        };
        let captured = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                Event::Screenshot {
                    image, user_data, ..
                } if self.envoy
                    || user_data.data.as_ref().and_then(|d| d.downcast_ref::<u8>())
                        == Some(&self.stage) =>
                {
                    Some(image.clone())
                }
                _ => None,
            })
        });
        if let Some(image) = captured {
            let suffix = match self.stage {
                1 => "",
                3 => "-removing",
                _ => "-settled",
            };
            let file = format!("{}{suffix}.png", path.trim_end_matches(".png"));
            let [w, h] = image.size;
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(&file, &bytes, w as u32, h as u32, image::ColorType::Rgba8).unwrap();
            println!("saved {file}");
            if self.failures || self.envoy {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            match self.stage {
                1 => {
                    self.queue.remove(&NodeId::terminal("Ash"));
                    self.farm.set_attention(self.queue.ordered_entries());
                    self.since = Instant::now();
                    self.stage = 2;
                }
                3 => self.stage = 4,
                _ => {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    self.stage = 6;
                }
            }
        }
        self.stage = match self.stage {
            0 if self.since.elapsed() > Duration::from_secs(2) => 1,
            2 if self.since.elapsed() > Duration::from_millis(650) => 3,
            4 if self.since.elapsed() > Duration::from_secs(4) => 5,
            stage => stage,
        };
        if self.stage % 2 == 1 {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::new(self.stage)));
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.envoy {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Attention · Envoy");
                ui.label("Needs input · Slack events continue arriving");
                stronghold::ui::agent_reports::rows_with_envoy(
                    ui,
                    self.queue.ordered_entries(),
                    self.queue.asks(),
                    &self.snapshot,
                    stronghold::control::server::now_ms(),
                    false,
                    Some(&mut stronghold::ui::agent_reports::EnvoyReview {
                        panel: &mut self.draft_panel,
                        drafts: &self.drafts,
                        inbox: &Default::default(),
                        dry_run: true,
                    }),
                );
            });
            self.capture(ui.ctx());
            return;
        }
        if self.failures {
            egui::CentralPanel::default().show(ui, |ui| {
                stronghold::ui::sidebar::sidebar(ui, &self.snapshot, &mut Default::default());
            });
            self.capture(ui.ctx());
            return;
        }
        for command in keys::take_commands(ui.ctx()) {
            if let KeyCommand::QueueSlot(slot) = command
                && let Some(id) = self.clan.selection().iter().next()
                && let Some(node) = self.snapshot.node(id)
            {
                if slot == 0 {
                    self.queue.remove(id);
                } else {
                    self.queue
                        .enqueue(node, slot, self.since.elapsed().as_millis() as i64);
                }
                self.farm.set_attention(self.queue.ordered_entries());
            }
        }
        egui::Panel::top("keys").show(ui, |ui| {
            ui.label(
                "Audience · select a dwarf, 1–9 to queue · § / ` (left of 1) to remove · front nearest King",
            );
        });
        egui::CentralPanel::default().show(ui, |ui| {
            self.farm.show(ui, &self.snapshot, &mut self.clan);
        });
        self.capture(ui.ctx());
    }
}
