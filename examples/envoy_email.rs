//! Headless captures of the Envoy's email UI from synthetic fixtures; no window, no mailbox:
//! `cargo run --example envoy_email -- OUT_DIR`. Scenes: `task` (a task proposal from an email),
//! `floating` (the same card as the needs-you panel draws it) and `filtered` (the Filtered email
//! list, opened).

#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::envoy::channel::{EmailMeta, EventKind, InboundEvent};
use stronghold::envoy::drafts::Draft;
use stronghold::envoy::gmail::{self, FilteredMail};
use stronghold::envoy::inbox::Inbox;
use stronghold::ui::envoy::DraftsPanel;

const ACCOUNT: &str = "owner@example.com";
const THREAD: &str = "18c0ffee42";

fn email(ts: &str, thread_ts: Option<&str>, from: &str, name: &str, text: &str) -> InboundEvent {
    InboundEvent {
        channel_kind: "gmail".into(),
        conversation: gmail::conversation(THREAD),
        ts: ts.into(),
        thread_ts: thread_ts.map(Into::into),
        user: from.into(),
        user_name: name.into(),
        text: text.into(),
        kind: EventKind::Email,
        permalink: Some(gmail::link(THREAD, ACCOUNT)),
        email: Some(Box::new(EmailMeta {
            message_id: ts.replace('.', ""),
            from: from.into(),
            to: vec![ACCOUNT.into()],
            subject: "Q4 export fails on row 12".into(),
            labels: vec!["INBOX".into()],
            ..Default::default()
        })),
    }
}

fn inbox(now_ms: i64) -> Inbox {
    let root = "1790000000.000001";
    let mut inbox = Inbox::default();
    inbox.gmail.address = ACCOUNT.into();
    inbox.insert(email(
        root,
        None,
        "avery@example.org",
        "Avery Lane",
        "Hi, the Q4 CSV export for Acme Outfitters stops at row 12 with \"invalid unit price\". \
         Could your team take a look before Friday's close?",
    ));
    inbox.insert(email(
        "1790000600.000001",
        Some(root),
        "jo@example.org",
        "Jo Park",
        "Row 12 is the gift card SKU; it has no unit price in the source sheet.",
    ));
    let mail =
        |id: &str, from: &str, name: &str, subject: &str, reason: &str, ago: i64| FilteredMail {
            message_id: id.into(),
            thread_id: format!("t{id}"),
            from: from.into(),
            from_name: name.into(),
            subject: subject.into(),
            reason: reason.into(),
            at_ms: now_ms - ago,
        };
    inbox.gmail.filtered = vec![
        mail(
            "a1",
            "news@example.org",
            "Example News",
            "Your weekly product digest",
            "mailing list",
            7_200_000,
        ),
        mail(
            "b2",
            "no-reply@example.com",
            "Example Store",
            "Your receipt from Example Store",
            "no-reply sender",
            3_600_000,
        ),
        mail(
            "c3",
            "robin@example.org",
            "Robin Hale",
            "Invitation: Q4 planning @ Tue 10:00",
            "calendar notification",
            600_000,
        ),
    ];
    inbox
}

fn task(inbox: &Inbox, now_ms: i64) -> Draft {
    let event = &inbox.events()[0];
    let mut draft = Draft::proposal(
        "Fix the Acme Outfitters Q4 CSV export: row 12 is the gift card SKU, which has no unit \
         price in the source sheet, so the exporter aborts with \"invalid unit price\". Skip or \
         zero-price gift cards, rerun the Q4 export and attach the corrected file for Avery Lane \
         (avery@example.org) before Friday's close."
            .into(),
        Some("acme/exporter".into()),
        "Asked for in a card answer; Avery needs the file before Friday's close.".into(),
        event.permalink.clone().unwrap(),
        now_ms - 900_000,
    );
    draft.event = Some(event.id());
    draft.id = "envoy-draft-1".into();
    draft
}

fn main() {
    let out = std::env::args().nth(1).expect("OUT_DIR");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    let now = stronghold::control::server::now_ms();
    let inbox = inbox(now);
    let drafts = vec![task(&inbox, now)];
    for scene in ["task", "floating", "filtered"] {
        for (theme, name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
            for size in [[1200, 1300], [390, 2000]] {
                let ctx = egui::Context::default();
                stronghold::ui::theme::install(&ctx);
                ctx.set_theme(theme);
                let mut panel = DraftsPanel::default();
                let mut capture = headless::Capture::new(&gpu, &ctx, size);
                let shown: &[Draft] = if scene == "filtered" { &[] } else { &drafts };
                let mut draw = |ui: &mut egui::Ui| {
                    egui::Frame::central_panel(ui.style()).show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        if scene == "floating" {
                            egui::Frame::window(ui.style()).show(ui, |ui| {
                                ui.set_width(ui.available_width().min(496.0));
                                panel.attention_card(ui, &shown[0], &inbox, false);
                            });
                        } else {
                            panel.show(ui, shown, &inbox, false, None);
                        }
                    });
                };
                warm_up(&mut capture, size, &mut draw);
                if scene == "filtered" {
                    // With nothing pending the pane opens on Outbox.
                    capture.click("Inbox", &mut draw);
                    capture.click("Filtered email (3)", &mut draw);
                }
                capture.idle(0.3, &mut draw);
                capture.save(&format!("{out}/{scene}-{name}-{}.png", size[0]));
            }
        }
    }
}

/// Frames enough for first-frame sizing and layout to settle.
fn warm_up(capture: &mut headless::Capture, size: [u32; 2], mut draw: impl FnMut(&mut egui::Ui)) {
    for f in 0..4 {
        capture.frame(
            headless::input(size, 10.0 + f as f64 * 0.1, vec![]),
            &mut draw,
        );
    }
}
