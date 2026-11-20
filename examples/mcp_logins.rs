//! Synthetic login controls rendered offscreen; no production service or browser is constructed.
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use stronghold::mcp_auth::{
    Error, Status,
    ui::{RowState, controls},
};
use stronghold::mcp_servers::{EndpointView, ServerView, Snapshot, Source, Transport};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let path = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .expect("--shot <png>");
    let ctx = egui::Context::default();
    stronghold::ui::theme::install(&ctx);
    ctx.set_theme(if args.iter().any(|a| a == "--light") {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    let now = stronghold::control::server::now_ms();
    let snapshot = Snapshot {
        loading: false,
        errors: vec![],
        servers: [
            "linear",
            "sentry",
            "observability",
            "offline",
            "short-lived",
        ]
        .into_iter()
        .map(|name| ServerView {
            name: name.into(),
            presence: vec![Source::Claude, Source::Codex],
            differs: false,
            endpoints: vec![EndpointView {
                source: Source::Claude,
                transport: Transport::Http,
                status: stronghold::mcp_servers::Status::OAuthRequired,
                reason: None,
                tools_count: None,
                last_checked_ms: Some(now),
                resource_metadata_hint: true,
                detail: format!("https://{name}.example.com/mcp"),
                stderr_tail: String::new(),
                canonical_url: None,
            }],
        })
        .collect(),
    };
    let mut states = [
        RowState::Status(Status::NeedsLogin),
        RowState::Status(Status::LoggedIn {
            expires_at: 0,
            lifetime: None,
        }),
        RowState::Working("Waiting for browser login…".into()),
        RowState::Error(Error::Unavailable),
        RowState::Status(Status::LoggedIn {
            expires_at: (now as u64 / 1000) + 60,
            lifetime: Some(60),
        }),
    ];
    let mut login = false;
    let mut logout = false;
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Settings → MCP servers");
            stronghold::ui::settings::mcp_servers::section_with_actions(
                ui,
                &snapshot,
                false,
                now,
                |ui, server| {
                    let index = snapshot
                        .servers
                        .iter()
                        .position(|s| s.name == server.name)
                        .unwrap();
                    if let Some(action) = controls(
                        ui,
                        &states[index],
                        true,
                        matches!(index, 1 | 4),
                        "Claude + Codex",
                    ) {
                        if action {
                            login = true;
                            states[index] = RowState::Working("Waiting for browser login…".into());
                        } else {
                            logout = true;
                            states[index] = RowState::LoggedOut(None);
                        }
                    }
                },
            );
        });
    };
    let gpu = headless::Gpu::new();
    let width = if args.iter().any(|a| a == "--narrow") {
        440
    } else {
        800
    };
    let mut capture = headless::Capture::new(&gpu, &ctx, [width, 1080]);
    capture.idle(0.3, &mut draw);
    capture.shot(path);
    capture.click("Log in", &mut draw);
    capture.click("Log out", &mut draw);
    capture.idle(0.3, &mut draw);
    capture.shot(&path.replace(".png", "-actions.png"));
    assert!(login && logout, "both actions must be delivered");
}
