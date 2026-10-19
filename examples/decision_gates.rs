//! Scratch UI: --run <scratch run> --shot <png> [--resolve <gate> --resolution <text>].
use eframe::egui;
use std::time::{Duration, Instant};
use stronghold::{clan::ClanData, orca::OrcaClient, ui::gates::GatePanel};

struct Demo {
    data: ClanData,
    panel: GatePanel,
    shot: String,
    started: Instant,
    shooting: bool,
}
impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            self.panel.show(ui, &self.data, None);
        });
        ctx.request_repaint_after(Duration::from_millis(100));
        if !self.shooting && self.started.elapsed() > Duration::from_millis(1200) {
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
            image::save_buffer(
                &self.shot,
                &bytes,
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert!(
        std::env::var_os("STRONGHOLD_DATA_DIR").is_some(),
        "Use a scratch data directory"
    );
    let args: Vec<String> = std::env::args().collect();
    let arg = |key: &str| {
        args.iter()
            .position(|s| s == key)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let run = arg("--run").expect("--run required");
    let shot = arg("--shot").expect("--shot required");
    let client = OrcaClient::new().without_sender_identity();
    let gates = client.gate_list(&run)?;
    let selected = arg("--resolve").map(|id| {
        gates
            .iter()
            .find(|g| g.id == id)
            .expect("gate belongs to scratch run")
            .clone()
    });
    let mut data = ClanData::default();
    data.runs = client
        .run_list()?
        .into_iter()
        .filter(|r| r.id == run)
        .collect();
    data.terminals = client
        .terminal_list()?
        .terminals
        .into_iter()
        .filter(|t| {
            data.runs
                .iter()
                .any(|r| r.coordinator_handle.as_deref() == Some(&t.handle))
        })
        .collect();
    data.tasks.insert(run.clone(), client.task_list(&run)?);
    data.gates.insert(run.clone(), gates);
    let snapshot =
        stronghold::model::ClanSnapshot::build(&data, stronghold::control::server::now_ms());
    println!(
        "Model: {} run(s), {} gate(s), coordinator {:?}",
        snapshot.runs.len(),
        data.gates[&run].len(),
        snapshot.run(&run).and_then(|r| r.coordinator.clone())
    );
    eframe::run_native(
        "Decision gates — scratch",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([560.0, 360.0]),
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(Demo {
                data,
                panel: GatePanel::default(),
                shot,
                started: Instant::now(),
                shooting: false,
            }))
        }),
    )?;
    if let Some(gate) = selected {
        let resolved =
            client.resolve_gate(&gate, &arg("--resolution").expect("--resolution required"))?;
        println!(
            "Resolved through Stronghold: {} {} {:?}",
            resolved.gate.id, resolved.gate.status, resolved.gate.resolution
        );
        assert!(
            resolved.coordinator_message_error.is_none(),
            "{:?}",
            resolved.coordinator_message_error
        );
        assert!(
            !client
                .gate_list(&run)?
                .iter()
                .any(|g| g.id == gate.id && g.pending())
        );
    }
    Ok(())
}
