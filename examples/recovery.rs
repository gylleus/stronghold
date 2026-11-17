//! Headless Fallen banner, Raise dialog, progress and notice with a synthetic backend.
#[path = "support/recovery.rs"]
mod fixture;
#[path = "support/headless.rs"]
mod headless;

use app::{
    model::{ClanSnapshot, NodeId, NodeKind, NodeState},
    notify::{Severity, Source, history::Entry},
    ui::{
        clan_view::ClanView,
        farm::FarmView,
        notifications::Toasts,
        recovery::{RecoveryPanel, port::OutcomeStatus},
    },
};
use eframe::egui;
use std::sync::Arc;
use stronghold as app;

fn main() {
    let banner_only = std::env::args().any(|arg| arg == "--banner-only");
    let out = std::env::args()
        .skip(1)
        .find(|arg| arg != "--banner-only")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            directories::BaseDirs::new()
                .expect("home directory")
                .home_dir()
                .join("Documents/agents/tracks/graveyard/P9-evidence")
        });
    std::fs::create_dir_all(&out).unwrap();
    let out = out.canonicalize().unwrap();
    assert!(
        !out.starts_with(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .canonicalize()
                .unwrap()
        ),
        "evidence must be outside the worktree"
    );
    let gpu = headless::Gpu::new();
    for dark in [true, false] {
        render(&gpu, &out.to_string_lossy(), dark, banner_only);
    }
}

fn render(gpu: &headless::Gpu, out: &str, dark: bool, banner_only: bool) {
    let theme = if dark { "dark" } else { "light" };
    let ctx = egui::Context::default();
    app::ui::theme::install(&ctx);
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let fake = Arc::new(fixture::Fake::new());
    fake.state
        .lock()
        .unwrap()
        .outcomes
        .insert(fixture::COORDINATOR.into(), OutcomeStatus::Attempted);
    let (release, held) = crossbeam_channel::bounded(1);
    *fake.raise_hold.lock().unwrap() = Some(held);
    let mut panel = RecoveryPanel::new(fake);
    let snapshot = clan();
    panel.set_clan(&snapshot);
    let mut farm = FarmView::new();
    farm.set_reduce_motion(true);
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let mut toasts = Toasts::default();
    let mut draw = |ui: &mut egui::Ui| {
        panel.show_modal(ui.ctx());
        while let Some(result) = panel.take_notice() {
            let (severity, message) = match result {
                Ok(t) => (Severity::Info, t),
                Err(t) => (Severity::Warn, t),
            };
            toasts.push(&Entry {
                id: 1,
                at_ms: 1794827040000,
                first_at_ms: 1794827040000,
                source: Source::Agent,
                severity,
                title: "Restart recovery".into(),
                report_badge: None,
                message,
                url: None,
                target: None,
                sender: None,
                agent_label: None,
                count: 1,
                read: false,
            });
        }
        egui::Panel::top("hold-title").show(ui, |ui| {
            ui.heading("The Hold");
            panel.banner(ui);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            farm.show(ui, &snapshot, &mut clan);
        });
        toasts.show(ui.ctx(), 55.0);
    };
    let mut capture = headless::Capture::new(gpu, &ctx, [1280, 1000]);
    capture.wait_for("Raise…", 20, &mut draw);
    capture.idle(0.4, &mut draw);
    capture.shot(&format!("{out}/banner-{theme}.png"));
    if banner_only {
        return;
    }
    capture.click("Raise…", &mut draw);
    capture.idle(0.4, &mut draw);
    capture.shot(&format!("{out}/dialog-{theme}.png"));
    capture.click("Raise 2", &mut draw);
    capture.wait_for("Confirm", 20, &mut draw);
    capture.click("Confirm", &mut draw);
    capture.wait_for("Launching", 20, &mut draw);
    capture.shot(&format!("{out}/running-{theme}.png"));
    release.send(()).unwrap();
    capture.wait_for("Failed", 20, &mut draw);
    capture.press_key(egui::Key::Escape, &mut draw);
    capture.idle(0.2, &mut draw);
    capture.shot(&format!("{out}/result-{theme}.png"));
}

fn clan() -> ClanSnapshot {
    let mut snapshot = ClanSnapshot::default();
    for (n, name) in [
        "King",
        "Sir Iron",
        "Lady Ember",
        "Sir Oak",
        "Lady Quartz",
        "Sir Reed",
        "Lady Silver",
        "Sir Slate",
        "Lady Maple",
        "Sir Birch",
        "Lady Rune",
        "Sir Rowan",
    ]
    .into_iter()
    .enumerate()
    {
        let handle = if n == 1 { "term-other" } else { name };
        let mut node = fixture::live_node(handle, name);
        node.state = if n % 3 == 0 {
            NodeState::Idle
        } else {
            NodeState::Working
        };
        node.worktree_path = Some(format!("/tmp/demo-hold/room-{n}"));
        if n == 0 {
            node.id = NodeId::king();
            node.kind = NodeKind::King;
            node.terminal_handle = None;
            node.agent = None;
            node.worktree_path = None;
        }
        snapshot.nodes.push(node);
    }
    snapshot
}
