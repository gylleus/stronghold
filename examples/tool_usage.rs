//! Offscreen fixture only: cargo run --example tool_usage -- docs/assets/tests/tool-usage
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::tool_usage::{DAY_MS, Event, Journal};
use stronghold::ui::{
    ledger::{LedgerModal, Maintenance},
    tool_usage::Panel,
};

fn main() {
    let scratch = tempfile::tempdir().unwrap();
    // Before creating any worker/GPU threads: the Entries sizing frame also stays isolated.
    unsafe {
        std::env::set_var("STRONGHOLD_LEDGER_DIR", scratch.path());
    }
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let now = "2026-12-07T12:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    let mut journal = Journal {
        started_ms: Some(now - 9 * DAY_MS),
        ..Default::default()
    };
    for (tool, dwarf, count, age) in [
        ("clan_status", "ragna", 18, 0),
        ("clan_status", "brynja", 7, 0),
        ("report_to_karl", "ragna", 4, 0),
        ("set_status", "brynja", 11, 0),
        ("get_playbook", "ragna", 2, 3 * DAY_MS),
    ] {
        for n in 0..count {
            journal.events.push(Event {
                tool: tool.into(),
                dwarf: format!("term:{dwarf}"),
                repo: "myrstack".into(),
                at_ms: now - age - n * 1000,
                ok: n != 1,
            });
        }
    }
    let dwarves: std::collections::BTreeMap<String, String> = [
        ("ragna", "Ragna Tallyhorn"),
        ("brynja", "Brynja Deskbell"),
        ("ulf", "Ulf Lanewright"),
    ]
    .into_iter()
    .map(|(id, name)| (format!("term:{id}"), name.into()))
    .collect();
    let gpu = headless::Gpu::new();
    for (name, size, empty) in [
        ("desktop", [1280, 900], false),
        ("narrow", [430, 932], false),
        ("empty", [1280, 900], true),
    ] {
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(egui::Theme::Dark);
        let mut pane = LedgerModal::default();
        pane.open_requested = true;
        pane.usage = Panel::preview(
            if empty {
                Journal::default()
            } else {
                journal.clone()
            },
            dwarves.clone(),
        );
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        let draw = |ui: &mut egui::Ui| {
            pane.show_modal(ui.ctx(), &Default::default(), now, Maintenance::default())
        };
        capture.click("Tool usage", draw);
        if !empty {
            capture.click("clan_status — 25 calls · 2 errors", |ui| {
                pane.show_modal(ui.ctx(), &Default::default(), now, Maintenance::default())
            });
        }
        for i in 0..12 {
            capture.frame(headless::input(size, 2.0 + i as f64 / 10.0, vec![]), |ui| {
                pane.show_modal(ui.ctx(), &Default::default(), now, Maintenance::default())
            });
        }
        capture.save(&format!("{out}/{name}.png"));
    }
}
