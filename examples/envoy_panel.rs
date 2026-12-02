//! Synthetic Envoy panel: `cargo run --example envoy_panel -- [--outbox] [--highlight] [--shot path.png]`;
//! `--outbox` swaps in decided drafts: the failed one on Needs you, the rest on History.
//! Headless inbox captures: `cargo run --example envoy_panel -- --headless DIR [--collapse-all] [--held]`.
//! Message classification captures: `cargo run --example envoy_panel -- --headless DIR --message-history`.
//! Decisions only change these in-memory fixtures; no app services or delivery are started.

#[path = "support/headless.rs"]
mod headless;

use std::time::{Duration, Instant};

use eframe::egui;
use stronghold::envoy::channel::{EventKind, InboundEvent};
use stronghold::envoy::drafts::{Draft, DraftStatus, ReplyTo};
use stronghold::envoy::inbox::Inbox;
use stronghold::ui::envoy::{DraftAction, DraftsPanel};

struct Demo {
    panel: DraftsPanel,
    drafts: Vec<Draft>,
    inbox: Inbox,
    shot: Option<String>,
    since: Instant,
    shooting: bool,
    settings: Option<stronghold::envoy::settings::EnvoySettings>,
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(settings) = &mut self.settings {
                ui.heading("Envoy settings");
                ui.strong("Approval policies");
                stronghold::ui::settings::envoy::auto_reply_checkbox(ui, settings);
                ui.label("Checked factual answers to internal coworkers and bots. Commitments, offers and sensitive information always wait.");
                return;
            }
            if let Some(action) = self.panel.show(ui, &self.drafts, &self.inbox, true, None) {
                let (id, status, text) = match action {
                    DraftAction::Approve { id, text, .. } => {
                        (id, DraftStatus::DryRunSent, Some(text))
                    }
                    DraftAction::ApproveLedger { id, .. } => (id, DraftStatus::DryRunSent, None),
                    DraftAction::Reject { id, .. } => (id, DraftStatus::Rejected, None),
                    _ => return,
                };
                let draft = self.drafts.iter_mut().find(|d| d.id == id).unwrap();
                draft.status = status;
                if let Some(text) = text {
                    draft.text = text;
                }
                self.panel.result(&id, Ok(()));
            }
        });
        let Some(path) = &self.shot else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
        if !self.shooting && self.since.elapsed() > Duration::from_millis(1200) {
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
            image::save_buffer(path, &bytes, w as u32, h as u32, image::ColorType::Rgba8)
                .expect("save screenshot");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn fixtures(outbox: bool) -> (Vec<Draft>, Inbox) {
    let link = "https://example.slack.com/archives/C123/p1790000000000001";
    let mut inbox = Inbox::default();
    inbox.insert(InboundEvent {
        channel_kind: "slack".into(),
        conversation: "C123".into(),
        ts: "1790000000.000001".into(),
        thread_ts: None,
        user: "U123".into(),
        user_name: "Avery".into(),
        text: "The fixture build is ready. Can someone review it?".into(),
        kind: EventKind::AgentComms,
        permalink: Some(link.into()),
        email: None,
    });
    let reply = Draft::reply(
        ReplyTo {
            conversation: "C123".into(),
            ts: "1790000000.000001".into(),
        },
        Some("1790000000.000001".into()),
        "The build is ready for review. I will report back once it has been checked.".into(),
        "Avery asked for a build update.".into(),
        0,
    );
    let task = Draft::proposal(
        "Review the fixture build and report any regressions.".into(),
        Some("stronghold".into()),
        "Avery requested a review; the King can start a dwarf to check it.".into(),
        link.into(),
        0,
    );
    let mut drafts = if outbox {
        let mut recorded = task.clone();
        recorded.status = DraftStatus::DryRunSent;
        let mut failed = reply.clone();
        failed.status = DraftStatus::Failed;
        failed.error = Some("Fixture: connection lost before delivery could be confirmed.".into());
        let mut sent = reply.clone();
        sent.status = DraftStatus::Sent;
        let mut rejected = task;
        rejected.status = DraftStatus::Rejected;
        vec![rejected, sent, recorded, failed]
    } else {
        vec![reply, task]
    };
    for (i, draft) in drafts.iter_mut().enumerate() {
        draft.id = format!("envoy-draft-{}", i + 1);
        draft.updated_ms = i as i64;
    }
    (drafts, inbox)
}

fn request_fixtures(outbox: bool) -> Vec<stronghold::envoy::requests::Request> {
    use stronghold::envoy::requests::{
        BindingPreview, BindingProposal, Request, Requester, Status, Thread, Turn,
    };
    let requester = Requester::from_origin(stronghold::review::mark::Origin {
        terminal_handle: Some("Build dwarf".into()),
        ..Default::default()
    })
    .unwrap();
    let base = Request {
        id: "envoy-request-1".into(),
        to: "Avery · release review".into(),
        requester: Some(requester.clone()),
        binding_approved: true,
        binding_sequence: 0,
        binding_proposal: None,
        turns: vec![Turn {
            id: 1,
            ask: "Please review the fixture release.".into(),
            karl_asked: None,
            why: "Unblock the release".into(),
            urgency: "normal".into(),
            expect_reply: true,
            created_ms: 0,
            status: Status::Queued,
            draft_id: None,
            forwarded: false,
            dry_run: false,
            error: None,
        }],
        thread: Some(Thread {
            conversation: "C123".into(),
            ts: "1790000000.000001".into(),
        }),
        status: Status::Queued,
        settled: outbox,
        adopted_ms: None,
        reply_after_us: None,
        orphan_kept: false,
        close_requested: false,
        deliveries: Vec::new(),
    };
    let mut sent = base.clone();
    sent.id = "envoy-request-2".into();
    sent.status = Status::Sent;
    sent.turns[0].status = Status::Sent;
    let mut orphan = base.clone();
    orphan.id = "envoy-request-3".into();
    orphan.to = "Release coordination".into();
    orphan.requester = None;
    orphan.binding_approved = false;
    orphan.adopted_ms = Some(0);
    orphan.status = Status::Sent;
    orphan.turns.clear();
    let mut binding = orphan.clone();
    binding.id = "envoy-request-4".into();
    binding.binding_sequence = 1;
    binding.binding_proposal = Some(BindingProposal {
        id: 1,
        requester,
        reason: "The build dwarf owns the release review.".into(),
        preview: BindingPreview {
            thread: binding.thread.clone().unwrap(),
            first_line: "Who is reviewing this release?".into(),
            slack_link: "https://example.slack.com/archives/C123/p1790000000000001".into(),
        },
    });
    vec![base, sent, binding, orphan]
}

// Synthetic requests only; no Slack, app services, or native window.
fn capture_inbox(directory: &str, collapse_all: bool, held: bool) {
    std::fs::create_dir_all(directory).unwrap();
    let gpu = headless::Gpu::new();
    for size in [[1200, 1100], [390, 844]] {
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(egui::Theme::Dark);
        let (mut drafts, inbox) = fixtures(false);
        drafts.truncate(1);
        if held {
            let scratch = tempfile::tempdir().unwrap();
            let mut queue =
                stronghold::envoy::drafts::DraftQueue::load(scratch.path().join("drafts.json"))
                    .unwrap();
            drafts[0].content_kind = stronghold::envoy::content::ContentKind::Factual;
            drafts[0].text = "The fixture build passed its checks.".into();
            drafts[0] = queue.create(drafts[0].clone()).unwrap();
        }
        let now = stronghold::control::server::now_ms();
        drafts[0].created_ms = now - 7_200_000;
        drafts[0].updated_ms = now - 300_000;
        let mut requests = request_fixtures(false);
        requests = vec![requests[1].clone()];
        for i in 1..10 {
            let mut request = requests[0].clone();
            request.id = format!("envoy-request-{}", i + 2);
            request.to = format!("Release review {}", i + 1);
            requests.push(request);
        }
        for (i, request) in requests.iter_mut().enumerate() {
            request.turns[0].created_ms = now - if i % 2 == 0 { 7_200_000 } else { 172_800_000 };
        }
        let mut panel = DraftsPanel::default();
        panel.set_requests(&requests);
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        let mut draw = |ui: &mut egui::Ui| {
            panel.show(ui, &drafts, &inbox, false, None);
        };
        for f in 0..4 {
            capture.frame(
                headless::input(size, 10.0 + f as f64 * 0.1, vec![]),
                &mut draw,
            );
        }
        if collapse_all {
            capture.click(&stronghold::ui::icons::DOTS.to_string(), &mut draw);
            capture.click("Collapse all", &mut draw);
        }
        capture.save(&format!("{directory}/{}x{}.png", size[0], size[1]));
    }
}

// Includes an old undelivered message and an old forwarded message to exercise the cutoff.
fn capture_messages(directory: &str) {
    std::fs::create_dir_all(directory).unwrap();
    let gpu = headless::Gpu::new();
    let now = stronghold::control::server::now_ms();
    let mut inbox = Inbox::default();
    for (age, name, text, forwarded) in [
        (60_000, "Avery", "New message waiting for the Envoy.", false),
        (
            31 * 86_400_000,
            "Morgan",
            "Still waiting, even after 31 days.",
            false,
        ),
        (
            120_000,
            "Robin",
            "This message has been passed to the Envoy.",
            true,
        ),
        (
            32 * 86_400_000,
            "Casey",
            "Old forwarded message: retained, outside display history.",
            true,
        ),
    ] {
        let event = InboundEvent {
            channel_kind: "slack".into(),
            conversation: "C123".into(),
            ts: format!("{}.000000", (now - age) / 1000),
            thread_ts: None,
            user: name.into(),
            user_name: name.into(),
            text: text.into(),
            kind: EventKind::Mention,
            permalink: None,
            email: None,
        };
        let id = event.id();
        inbox.insert(event);
        if forwarded {
            inbox.mark_forwarded(&[id]);
        }
    }
    for size in [[1200, 900], [390, 844]] {
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(egui::Theme::Dark);
        let mut panel = DraftsPanel::default();
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        let mut draw = |ui: &mut egui::Ui| {
            panel.show(ui, &[], &inbox, false, None);
        };
        for f in 0..4 {
            capture.frame(
                headless::input(size, 10.0 + f as f64 * 0.1, vec![]),
                &mut draw,
            );
        }
        for tab in ["Waiting", "History"] {
            capture.click(tab, &mut draw);
            capture.click(&stronghold::ui::icons::DOTS.to_string(), &mut draw);
            capture.click("Expand all", &mut draw);
            capture.idle(0.8, &mut draw);
            capture.save(&format!(
                "{directory}/{}-{}x{}.png",
                tab.to_lowercase(),
                size[0],
                size[1]
            ));
            capture.click(&stronghold::ui::icons::DOTS.to_string(), &mut draw);
            capture.click("Clear this tab…", &mut draw);
            capture.idle(0.8, &mut draw);
            capture.save(&format!(
                "{directory}/{}-clear-{}x{}.png",
                tab.to_lowercase(),
                size[0],
                size[1]
            ));
            capture.click("Cancel", &mut draw);
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--headless") {
        if args.iter().any(|a| a == "--message-history") {
            capture_messages(args.get(i + 1).expect("--headless OUTPUT_DIRECTORY"));
            return Ok(());
        }
        capture_inbox(
            args.get(i + 1).expect("--headless OUTPUT_DIRECTORY"),
            args.iter().any(|a| a == "--collapse-all"),
            args.iter().any(|a| a == "--held"),
        );
        return Ok(());
    }
    let shot = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let outbox = args.iter().any(|a| a == "--outbox");
    let (mut drafts, inbox) = fixtures(outbox);
    let settings_shot = args.iter().any(|a| a == "--settings");
    let auto_shot = args.iter().any(|a| a == "--auto-replies");
    let held_shot = args.iter().any(|a| a == "--held");
    if auto_shot {
        drafts.clear();
    }
    if held_shot {
        drafts.truncate(1);
        drafts[0].auto_reply = Some(
            serde_json::from_value(
                serde_json::json!({"hold":"answer contains commitment wording"}),
            )
            .unwrap(),
        );
    }
    let gateway = args.iter().any(|a| a == "--gateway");
    if gateway {
        let link=stronghold::envoy::drafts::RequestLink{id:"envoy-request-1".into(),turn_id:1,original_ask:"Please review abc012def at 2026-10-06T12:34:56Z.\nCount: 42\n```rust\nlet x = 17;\n```\n".into(),requester:"Build dwarf".into(),why:"Unblock the fixture release review".into(),agent:true,karl_asked:None};
        let mut draft = Draft::outgoing(
            "C123".into(),
            None,
            link.verbatim(),
            "Avery owns this review".into(),
            link,
            stronghold::control::server::now_ms(),
        );
        draft.id = "envoy-draft-1".into();
        if args.iter().any(|a| a == "--on-behalf") {
            draft.request.as_mut().unwrap().karl_asked =
                Some("Send these details via the Envoy".into());
            if outbox {
                draft.status = DraftStatus::DryRunSent;
                draft.approved_at = Some(stronghold::control::server::now_ms());
                draft.approved_by = Some(stronghold::user::name());
            }
        } else {
            draft.automatic = true;
            draft.auto_at_ms = Some(stronghold::control::server::now_ms() + 120_000);
        }
        drafts = vec![draft];
    }
    if args.iter().any(|a| a == "--ledger" || a == "--ledger-edit") {
        let mut value = serde_json::json!({"action":"write","title":"Release review ownership",
            "directory":"stronghold","note_type":"finding","body":"Avery owns release reviews.\n\nContact Avery in the release channel for build sign-off.",
            "rationale":"Avery confirmed their responsibility in the release thread; useful for future handoffs.",
            "slack_link":"https://example.slack.com/archives/C123/p1790000000000001"});
        if args.iter().any(|a| a == "--ledger-edit") {
            value.as_object_mut().unwrap().remove("body");
            value["action"] = serde_json::json!("edit");
            value["identifier"] = serde_json::json!("stronghold/release-review-ownership.md");
            value["operation"] = serde_json::json!("find_replace");
            value["find_text"] = serde_json::json!("Casey owns release reviews.");
            value["content"] = serde_json::json!(
                "Avery owns release reviews.\nContact Avery in the release channel for build sign-off."
            );
        }
        let (proposal, why, link) = stronghold::envoy::ledger::Proposal::parse(&value).unwrap();
        let mut draft = Draft::ledger(proposal, why, link, stronghold::control::server::now_ms());
        draft.id = "envoy-ledger-fixture".into();
        if args.iter().any(|a| a == "--ledger-error") {
            draft.error = Some("Ledger write not confirmed. Check the entry before approving again; the outcome may be unknown.".into());
        }
        drafts = vec![draft];
    }
    eframe::run_native(
        "Envoy fixture",
        eframe::NativeOptions {
            persist_window: false,
            persistence_path: std::env::var_os("STRONGHOLD_DATA_DIR")
                .map(|dir| std::path::PathBuf::from(dir).join("envoy-panel.ron")),
            viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 1500.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            let mut panel = DraftsPanel::default();
            if !auto_shot
                && !held_shot
                && !args.iter().any(|a| a == "--ledger" || a == "--ledger-edit")
            {
                panel.set_requests(&request_fixtures(outbox));
            }
            if auto_shot {
                use stronghold::envoy::auto_reply::{Record, Source, SourceKind, Status};
                panel.set_auto_replies(&[Record {
                    draft_id:"envoy-draft-fixture".into(),event_id:"C123:1.000001".into(),conversation:"C123".into(),thread_root:"1.000001".into(),asker:"U123".into(),asker_name:"Avery (U123)".into(),asker_is_bot:false,
                    question:"How does the cache choose its key?".into(),text:"The cache hashes the normalized query together with the index version. Entries expire after 15 minutes.".into(),sources:vec![Source{kind:SourceKind::Code,reference:"src/cache.rs:42".into()}],thread_link:"https://example.slack.com/archives/C123/p1".into(),status:Status::Sent,created_ms:stronghold::control::server::now_ms(),updated_ms:stronghold::control::server::now_ms(),notified:true,reason:None,findings:vec![],rule:Default::default(),requester:None,karl_asked:None
                }],true);
            }
            if args.iter().any(|a| a == "--highlight") {
                panel.open_draft(&drafts[0].id);
            }
            if gateway {
                let mut orphan = stronghold::envoy::requests::Request {
                    id: "envoy-request-2".into(),
                    to: "Adopted fixture thread".into(),
                    requester: None,
                    binding_approved: false,
                    binding_sequence: 0,
                    binding_proposal: None,
                    turns: Vec::new(),
                    thread: Some(stronghold::envoy::requests::Thread {
                        conversation: "D123".into(),
                        ts: "1790000000.000001".into(),
                    }),
                    status: stronghold::envoy::requests::Status::Sent,
                    settled: false,
                    adopted_ms: Some(0),
                    reply_after_us: None,
                    orphan_kept: false,
                    close_requested: false,
                    deliveries: Vec::new(),
                };
                if args.iter().any(|a| a == "--binding") {
                    orphan.binding_sequence = 1;
                    orphan.binding_proposal = Some(stronghold::envoy::requests::BindingProposal {
                        id: 1,
                        requester: stronghold::envoy::requests::Requester::from_origin(
                            stronghold::review::mark::Origin {
                                terminal_handle: Some("Build dwarf".into()),
                                ..Default::default()
                            },
                        )
                        .unwrap(),
                        reason: "The build dwarf owns this review and needs the replies.".into(),
                        preview: stronghold::envoy::requests::BindingPreview {
                            thread: orphan.thread.clone().unwrap(),
                            first_line: "Please review the fixture release.".into(),
                            slack_link: "https://example.slack.com/archives/D123/p1790000000000001"
                                .into(),
                        },
                    });
                }
                panel.set_requests(&[orphan]);
            }
            if args.iter().any(|a| a == "--confirm-clear") {
                panel.confirm_clear(&drafts, &inbox);
            }
            Ok(Box::new(Demo {
                panel,
                drafts,
                inbox,
                shot,
                since: Instant::now(),
                shooting: false,
                settings: settings_shot.then(|| stronghold::envoy::settings::EnvoySettings {
                    auto_reply_facts: true,
                    ..Default::default()
                }),
            }))
        }),
    )
}
