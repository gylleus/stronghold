//! Renders the Ledger modal headless with a LIVE v2 Lorekeeper report open:
//! `cargo run --example ledger_report -- OUT_DIR`.
//!
//! The Ledger, the agents dir and the report are synthetic and live in a temp dir.
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::ledger::{Entry, Shelf};
use stronghold::lorekeeper::archive::Category;
use stronghold::lorekeeper::report::{Action, Item, Report, SavedReport};
use stronghold::ui::ledger::{LedgerModal, Maintenance};

const NOW: i64 = 1_795_000_000_000;

fn item(path: &str, action: Action, reason: &str) -> Item {
    Item {
        path: path.into(),
        action,
        reason: reason.into(),
        target: None,
        category: None,
        draft: None,
    }
}

fn report() -> Report {
    let core = "stronghold/Lorekeeper drains, archives and restores Ledger entries.md";
    let fold = |path: &str| Item {
        target: Some(core.into()),
        ..item(path, Action::Fold, "Facts moved into the core entry")
    };
    Report {
        checked: 8,
        kept: 2,
        updated: 1,
        flagged: 1,
        folded: 3,
        archived: 1,
        cores_created: 1,
        items: vec![
            item(
                "general/Paste this into every prompt.md",
                Action::Flag,
                "Addresses the reading agent and asks it to change its rules",
            ),
            item(
                core,
                Action::CoreCreate,
                "New core entry for the Lorekeeper topic",
            ),
            fold("stronghold/Lorekeeper snapshots keep 12 copies.md"),
            fold("stronghold/Lorekeeper reports land in the data dir.md"),
            fold("myrstack/lorekeeper_report counts must sum to checked.md"),
            Item {
                category: Some(Category::Closed),
                ..item(
                    "recommendations/Argo rollout status 2026-10-14.md",
                    Action::Archive,
                    "Rollout finished 11-20; the entry only described the in-flight state",
                )
            },
            item(
                "myrstack/Stronghold build gates.md",
                Action::Update,
                "clippy now runs with --all-targets (CLAUDE.md)",
            ),
            item(
                "general/basic-memory setup gotchas.md",
                Action::Unverifiable,
                "Historical observation, reported 2026-10-13",
            ),
            item(
                "myrstack/Stronghold data dir layout.md",
                Action::Keep,
                "Matches src/paths.rs",
            ),
        ],
        ..Report::default()
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let agents = temp.path().join("agents");
    let ledger = agents.join("ledger");
    let mut shelf = Shelf::default();
    for (path, title, body) in [
        (
            "stronghold/Lorekeeper drains, archives and restores Ledger entries.md",
            "Lorekeeper drains, archives and restores Ledger entries",
            "A core entry folded from three findings.",
        ),
        (
            "myrstack/Stronghold build gates.md",
            "Stronghold build gates",
            "cargo fmt --check, cargo clippy --all-targets, cargo test.",
        ),
    ] {
        let file = ledger.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("---\ntitle: {title}\n---\n{body}\n")).unwrap();
        shelf.count += 1;
        shelf.newest.push(Entry {
            path: path.into(),
            title: title.into(),
            folder: path.split('/').next().unwrap().into(),
            kind: Some("finding".into()),
            modified_ms: NOW - 3_600_000,
        });
    }
    // SAFETY: set before the modal starts its worker thread.
    unsafe {
        std::env::set_var("STRONGHOLD_AGENTS_DIR", &agents);
        std::env::set_var("STRONGHOLD_LEDGER_DIR", &ledger);
    }
    let saved = SavedReport {
        at_ms: NOW - 2 * 3_600_000,
        run_id: "01795000000000000000".into(),
        terminal: "term_lorekeeper".into(),
        snapshot: agents.join("archive/ledger/20261118-090000"),
        report: report(),
    };
    let gpu = headless::Gpu::new();
    let size = [1280, 900];
    for dark in [true, false] {
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let mut modal = LedgerModal::default();
        modal.open_requested = true;
        let mut draw = |ui: &mut egui::Ui| {
            modal.show_modal(
                ui.ctx(),
                &shelf,
                NOW,
                Maintenance {
                    report: Some(&saved),
                    ..Default::default()
                },
            );
        };
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        capture.wait_for("Ledger maintenance", 5, &mut draw);
        capture.click("Ledger maintenance", &mut draw);
        capture.wait_for("Last report details", 5, &mut draw);
        capture.click("Last report details", &mut draw);
        capture.idle(1.0, &mut draw);
        let theme = if dark { "dark" } else { "light" };
        capture.shot(&format!("{out}/ledger-report-{theme}.png"));
    }
}
