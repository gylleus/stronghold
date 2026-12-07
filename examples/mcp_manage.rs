//! Offscreen MCP add/remove interactions. Synthetic inventory; no CLI or auth service is run.
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use stronghold::mcp_servers::{
    ConfigPaths, EndpointView, Runtime, ServerView, Source, Status, Transport,
    manage::{Operation, Targets},
};
use stronghold::ui::settings::mcp_servers::{Editor, section_with_actions};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .expect("--shot <png>");
    let tmp = tempfile::tempdir().unwrap();
    let mut runtime = Runtime::new(ConfigPaths {
        claude: tmp.path().join(".claude.json"),
        codex: tmp.path().join(".codex/config.toml"),
    });
    runtime.snapshot.servers.push(ServerView {
        name: "cloudflare-api".into(),
        presence: vec![Source::Claude, Source::Codex],
        differs: false,
        endpoints: [Source::Claude, Source::Codex]
            .into_iter()
            .map(|source| EndpointView {
                source,
                transport: Transport::Http,
                status: Status::OAuthRequired,
                reason: None,
                tools_count: None,
                last_checked_ms: None,
                resource_metadata_hint: true,
                detail: "https://mcp.cloudflare.com/mcp".into(),
                stderr_tail: String::new(),
                canonical_url: None,
            })
            .collect(),
    });
    let mut editor = Editor::default();
    editor.open = true;
    editor.name = "new-server".into();
    editor.address = "https://example.com/mcp".into();
    let ctx = egui::Context::default();
    stronghold::ui::theme::install(&ctx);
    ctx.set_theme(egui::Theme::Dark);
    let gpu = headless::Gpu::new();
    let width = if args.iter().any(|a| a == "--narrow") {
        440
    } else {
        800
    };
    let mut capture = headless::Capture::new(&gpu, &ctx, [width, 1080]);
    let mut added = false;
    let mut removed = false;
    {
        let mut draw = |ui: &mut egui::Ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Settings → MCP servers");
                if let Some(op) = editor.form(ui, &runtime) {
                    match op {
                        Operation::Add(add) => {
                            assert_eq!(add.name, "new-server");
                            assert!(add.targets == Targets::Both);
                            added = true;
                        }
                        Operation::Remove { name, targets } => {
                            assert_eq!(name, "cloudflare-api");
                            assert!(targets == Targets::Both);
                            removed = true;
                        }
                    }
                }
                section_with_actions(ui, &runtime.snapshot, false, 0, |ui, server| {
                    editor.server_actions(ui, server, false)
                });
            });
        };
        capture.idle(0.3, &mut draw);
        capture.shot(path);
        capture.click("Add server", &mut draw);
        capture.idle(0.3, &mut draw);
        capture.click("Remove", &mut draw);
        capture.idle(0.3, &mut draw);
        capture.shot(&path.replace(".png", "-confirm.png"));
        capture.click("Confirm remove", &mut draw);
        capture.idle(0.3, &mut draw);
    }
    assert!(added && removed, "both edits must be explicitly submitted");
    editor.open = true;
    editor.name = "header-server".into();
    editor.address = "https://example.com/mcp".into();
    editor.targets = Targets::Claude;
    editor.values = vec![("Authorization".into(), "never-visible-dummy-secret".into())];
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            editor.form(ui, &runtime);
        });
    };
    assert!(
        capture
            .find("never-visible-dummy-secret", &mut draw)
            .is_none(),
        "secret must not be painted"
    );
    capture.idle(0.3, &mut draw);
    capture.shot(&path.replace(".png", "-masked.png"));
}
