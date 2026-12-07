//! Synthetic Gmail login block rendered offscreen; no Keychain or network is touched.
//! `cargo run --example gmail_login -- --shot <png> [--light] [--narrow] [--mounted]`;
//! `--mounted` draws the real Settings → Envoy section with an empty in-memory login store.
#[path = "support/headless.rs"]
mod headless;
use eframe::egui;
use stronghold::mcp_auth::{Error, Status, ui::RowState};
use stronghold::ui::settings::gmail::{Action, Form, View, block};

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
    if args.iter().any(|a| a == "--mounted") {
        return mounted(&ctx, path, args.iter().any(|a| a == "--narrow"));
    }
    let view = |state, stored, address: Option<&str>| View {
        state,
        stored,
        address: address.map(Into::into),
    };
    let views = [
        (
            "Never connected",
            view(RowState::Status(Status::NeedsLogin), false, None),
        ),
        (
            "Connected (fake account)",
            view(
                RowState::Status(Status::LoggedIn {
                    expires_at: 0,
                    lifetime: Some(3599),
                }),
                true,
                Some("someone@example.com"),
            ),
        ),
        (
            "Refresh refused",
            view(RowState::Status(Status::NeedsLogin), true, None),
        ),
        (
            "Locked Keychain",
            view(
                RowState::Status(Status::Error(Error::Unavailable)),
                true,
                None,
            ),
        ),
        (
            "Browser step",
            view(
                RowState::Working("Waiting for browser login…".into()),
                false,
                None,
            ),
        ),
    ];
    let mut forms: Vec<Form> = views.iter().map(|_| Form::default()).collect();
    let draw = |ui: &mut egui::Ui, forms: &mut Vec<Form>| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Settings → Envoy → Gmail");
            for (i, (caption, view)) in views.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.group(|ui| {
                        ui.weak(*caption);
                        block(ui, view, &mut forms[i]);
                    });
                });
            }
        });
    };
    let gpu = headless::Gpu::new();
    let width = if args.iter().any(|a| a == "--narrow") {
        440
    } else {
        800
    };
    let mut capture = headless::Capture::new(&gpu, &ctx, [width, 1000]);
    capture.idle(0.3, |ui| draw(ui, &mut forms));
    capture.shot(path);

    // Typing a client and clicking Connect empties both fields at once.
    let fresh = view(RowState::Status(Status::NeedsLogin), false, None);
    let mut form = Form::default();
    let mut action = None;
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Settings → Envoy → Gmail");
            if let Some(a) = block(ui, &fresh, &mut form) {
                action = Some(a);
            }
        });
    };
    capture.click("Client id", &mut draw);
    capture.type_text("fake-id.apps.example.com", &mut draw);
    capture.click("Client secret", &mut draw);
    capture.type_text("fake-secret", &mut draw);
    capture.idle(0.2, &mut draw);
    capture.shot(&path.replace(".png", "-typed.png"));
    capture.click("Connect", &mut draw);
    capture.idle(0.2, &mut draw);
    capture.shot(&path.replace(".png", "-actions.png"));
    assert!(
        matches!(action, Some(Action::Connect(Some(_)))),
        "Connect must carry the typed client"
    );
    assert!(form.client_id.is_empty() && form.client_secret.is_empty());
}

fn mounted(ctx: &egui::Context, path: &str, narrow: bool) {
    use stronghold::mcp_auth::{Service, store::MemoryStore};
    use stronghold::ui::settings::{GeneralInfo, NotifyStatus, PaneContext, Section, SettingsPane};
    let dir = tempfile::tempdir().unwrap();
    let mut pane = SettingsPane::load(Some(dir.path().join("settings.json")));
    pane.mcp_auth.configure(Ok(Service::new(
        std::sync::Arc::new(MemoryStore::default()),
        dir.path().join("auth"),
    )));
    pane.open_section(Section::Envoy);
    let general = GeneralInfo {
        data_dir: dir.path().into(),
        socket_path: dir.path().join("control.sock"),
        socket_listening: true,
        version: "0.1.0",
        commit: None,
        playbook_dir: Err("none".into()),
        playbook_version: None,
    };
    let whip_status = Default::default();
    let cx = PaneContext {
        whip_status: &whip_status,
        now_ms: 0,
        king: stronghold::ui::settings::KingStatus {
            auto_mode: false,
            running_model: None,
            env_model: None,
        },
        general: &general,
        voice: Default::default(),
        replies: Default::default(),
        notify: NotifyStatus {
            native: true,
            last_failure: None,
            system_sounds: &[],
        },
        cleanup: Default::default(),
    };
    let gpu = headless::Gpu::new();
    let size = if narrow { [560, 700] } else { [900, 700] };
    let mut capture = headless::Capture::new(&gpu, ctx, size);
    let snapshot = Default::default();
    let mut draw = |ui: &mut egui::Ui| {
        // The app ticks the login runtime every frame; it delivers the status reads.
        pane.mcp_auth.tick(&snapshot, ui.ctx(), false);
        pane.show(ui.ctx(), &cx);
    };
    capture.idle(0.5, &mut draw);
    // The Sources group sits below the fold of the section's scroll area.
    let at = egui::pos2(size[0] as f32 * 0.6, 300.0);
    let mut time = 10.0;
    while capture
        .find("Sources", &mut draw)
        .is_none_or(|p| p.y > 160.0)
    {
        assert!(time < 40.0, "Sources never scrolled into view");
        let events = vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -60.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            },
        ];
        capture.frame(headless::input(size, time, events), &mut draw);
        time += 0.2;
    }
    capture.wait_for("Not connected", 5, &mut draw);
    capture.idle(0.3, &mut draw);
    capture.shot(path);
}
