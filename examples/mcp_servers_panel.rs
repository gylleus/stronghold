//! Headless synthetic panel: --shot <png> [--light]. --live probes user configs read-only.
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use stronghold::mcp_servers::{
    EndpointView, Runtime, ServerView, Snapshot, Source, Status, Transport,
};

fn sample() -> Snapshot {
    let now = stronghold::control::server::now_ms();
    let rows = [
        ("ledger", Transport::Http, Status::Connected, Some(24), None),
        (
            "linear",
            Transport::Http,
            Status::OAuthRequired,
            None,
            Some("HTTP 401"),
        ),
        (
            "foundation-dbhub",
            Transport::Stdio,
            Status::Failed,
            None,
            Some("connection refused"),
        ),
        (
            "local-tools",
            Transport::Stdio,
            Status::Checking,
            None,
            None,
        ),
        ("archive", Transport::Stdio, Status::Disabled, None, None),
        ("search", Transport::Http, Status::Connected, Some(7), None),
    ];
    Snapshot {
        loading: false,
        errors: vec![],
        servers: rows
            .into_iter()
            .map(|(name, transport, status, count, reason)| {
                let mut endpoints = vec![EndpointView {
                    canonical_url: None,
                    login: None,
                    source: Source::Claude,
                    transport,
                    status: status.clone(),
                    reason: reason.map(str::to_owned),
                    tools_count: count,
                    last_checked_ms: (!matches!(status, Status::Checking | Status::Disabled))
                        .then_some(now - 12_000),
                    resource_metadata_hint: status == Status::OAuthRequired,
                    detail: if transport == Transport::Http {
                        format!("https://{name}.example.com/mcp")
                    } else {
                        "npx · 3 arguments hidden".into()
                    },
                    stderr_tail: if name == "foundation-dbhub" {
                        "connect ECONNREFUSED 127.0.0.1:6432".into()
                    } else {
                        String::new()
                    },
                }];
                let both = matches!(name, "ledger" | "search");
                if both {
                    let mut second = endpoints[0].clone();
                    second.source = Source::Codex;
                    if name == "search" {
                        second.status = Status::Failed;
                        second.reason = Some("HTTP 404".into());
                        second.tools_count = None;
                    }
                    endpoints.push(second);
                }
                ServerView {
                    name: name.into(),
                    presence: if both {
                        vec![Source::Claude, Source::Codex]
                    } else {
                        vec![Source::Claude]
                    },
                    differs: name == "search",
                    endpoints,
                }
            })
            .collect(),
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.iter().any(|a| a == "--live") {
        let mut runtime = Runtime::default();
        runtime.refresh();
        while runtime.busy() {
            runtime.tick();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        for error in &runtime.snapshot.errors {
            println!("{error}");
        }
        for server in &runtime.snapshot.servers {
            for endpoint in &server.endpoints {
                println!(
                    "{} / {}: {}",
                    server.name,
                    endpoint.source.title(),
                    endpoint.pill()
                );
            }
        }
        return;
    }
    let path = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .expect("use --shot <png> or --live");
    let ctx = egui::Context::default();
    stronghold::ui::theme::install(&ctx);
    ctx.set_theme(if args.iter().any(|a| a == "--light") {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    let snapshot = sample();
    let now = stronghold::control::server::now_ms();
    let gpu = headless::Gpu::new();
    let mut capture = headless::Capture::new(&gpu, &ctx, [800, 1040]);
    let mut refresh = false;
    let mut tested = None;
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Settings → MCP servers");
            ui.add_space(8.0);
            let out = stronghold::ui::settings::mcp_servers::section(ui, &snapshot, false, now);
            refresh |= out.refresh;
            if out.test.is_some() {
                tested = out.test;
            }
        });
    };
    capture.click("Refresh", &mut draw);
    capture.click("Test", &mut draw);
    capture.click("Details", &mut draw);
    capture.idle(0.3, &mut draw);
    capture.shot(path);
    assert!(refresh, "refresh click not delivered");
    assert!(tested.is_some(), "test click not delivered");
}
