//! Synthetic Gmail login block rendered offscreen; no service, Keychain or network is touched.
//! `cargo run --example gmail_login -- --shot <png> [--light] [--narrow]`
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
