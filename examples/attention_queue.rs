//! `STRONGHOLD_DATA_DIR=/tmp/queue-demo cargo run --example attention_queue -- --shot /tmp/queue.png`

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
    let narrow = args.iter().any(|a| a == "--narrow");
    eframe::run_native(
        "Audience",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size(if narrow {
                [420.0, 800.0]
            } else {
                [1280.0, 800.0]
            }),
            persist_window: false,
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            Ok(Box::new(Demo::new(shot, narrow)))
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
        }
    }

    fn capture(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.as_ref() else {
            return;
        };
        let captured = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                Event::Screenshot {
                    image, user_data, ..
                } if user_data.data.as_ref().and_then(|d| d.downcast_ref::<u8>())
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
