//! Headless captures of the Envoy approval cards from fixtures; no window or app services:
//! `cargo run --example envoy_attention -- OUT_DIR [--open-history] [--side-by-side]`.
//! `--side-by-side` adds an `attention_card` beside the pane; a debug build paints id clashes.
//! The `tab-*` scenes fill every tab from drafts, requests, automatic sends and triage records.

#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::envoy::channel::{EventKind, InboundEvent};
use stronghold::envoy::drafts::{Draft, DraftStatus, ReplyTo, RequestLink};
use stronghold::envoy::inbox::Inbox;
use stronghold::envoy::requests::Request;
use stronghold::envoy::{auto_reply, triage};
use stronghold::ui::envoy::DraftsPanel;

const CHANNEL: &str = "C0ACME001";
const ROOT: &str = "1790000000.000001";

const ASK: &str = "Hi Robin, quick check before Black Friday: the Acme Outfitters cover-up PDP is \
showing a gift card, a charm and a hat under \"Pairs well with\". Jo thinks the family tags \
were created as a metafield rather than product tags, which would explain why filtering on \
them did nothing. Could you confirm which field the store uses (tag, metafield or variant \
option) so we can point the recs block at it? No rush on the market-name issue; that one is \
ours.";

const DRAFT: &str = "Hi Robin! The family tags on Acme Outfitters are stored as a product \
metafield (custom.pattern_family), not as tags, which is why the tag filter did nothing. I'll \
switch the \"Pairs well with\" block to filter on that metafield and exclude sale items, and \
send you a preview link once it's live on the staging theme.";

fn event(ts: &str, thread_ts: Option<&str>, user_name: &str, text: &str) -> InboundEvent {
    InboundEvent {
        channel_kind: "slack".into(),
        conversation: CHANNEL.into(),
        ts: ts.into(),
        thread_ts: thread_ts.map(Into::into),
        user: "U123".into(),
        user_name: user_name.into(),
        text: text.into(),
        kind: EventKind::Mention,
        permalink: Some(format!(
            "https://example.slack.com/archives/{CHANNEL}/p{}",
            ts.replace('.', "")
        )),
        email: None,
    }
}

fn inbox() -> Inbox {
    let mut inbox = Inbox::default();
    for event in [
        event(
            ROOT,
            None,
            "Jo",
            "Can you look at Acme Outfitters' recs config before I'm off tomorrow? 3 issues in thread.",
        ),
        event(
            "1790000040.000001",
            Some(ROOT),
            "Jo",
            "1) Cover-up PDP shows a gift card, a charm and a hat. 2) Market names are wrong on \
             the DE store. 3) The sale filter ignores compare-at prices.",
        ),
        event(
            "1790000060.000001",
            Some(ROOT),
            "Robin",
            "Quick check before Black Friday: which field do you filter \"Pairs well with\" on?",
        ),
        event(
            "1790000070.000001",
            Some(ROOT),
            "Sam",
            "The DE market names come from the translation app, not from us.",
        ),
        event(
            "1790000080.000001",
            Some(ROOT),
            "Robin",
            "Pattern-family tags were set up in October by the agency, if that helps.",
        ),
        event(
            "1790000100.000001",
            None,
            "Avery",
            "The fixture build is ready. Can someone review it?",
        ),
    ] {
        inbox.insert(event);
    }
    inbox
}

/// The pending drafts for `scene`, or the decided ones for "decided".
fn drafts(scene: &str, now: i64) -> Vec<Draft> {
    let link = RequestLink {
        id: "envoy-request-7".into(),
        turn_id: 1,
        original_ask: ASK.into(),
        requester: "Tarn Gistforge".into(),
        why: "Recs config for Acme Outfitters goes live after Black Friday".into(),
        agent: false,
        karl_asked: None,
    };
    let gateway = Draft::outgoing(
        CHANNEL.into(),
        Some(ROOT.into()),
        DRAFT.into(),
        "Robin owns the store's catalogue setup".into(),
        link,
        now - 3_600_000,
    );
    let reply = Draft::reply(
        ReplyTo {
            conversation: CHANNEL.into(),
            ts: "1790000100.000001".into(),
        },
        Some("1790000100.000001".into()),
        "The build is ready for review. I will report back once it has been checked.".into(),
        "Avery asked for a build update.".into(),
        now - 7_200_000,
    );
    let mut drafts = match scene {
        "inbox" => vec![gateway, reply],
        "agent" => {
            let link = RequestLink {
                id: "envoy-request-9".into(),
                turn_id: 1,
                original_ask: "Please review abc012def at 2026-10-06T12:34:56Z. Count: 42.".into(),
                requester: "Build dwarf".into(),
                why: "The release branch waits on Morgan's review".into(),
                agent: true,
                karl_asked: Some("Ask Morgan's agent to review the build".into()),
            };
            vec![Draft::outgoing(
                stronghold::envoy::settings::AGENT_COMMS.into(),
                None,
                link.verbatim(),
                "Morgan's agent owns the review queue".into(),
                link,
                now - 600_000,
            )]
        }
        "ledger" => {
            let args = serde_json::json!({
                "action": "write",
                "title": "Acme Outfitters pattern-family tags live in a product metafield",
                "directory": "shop",
                "note_type": "finding",
                "body": "Acme Outfitters stores pattern families in the product metafield \
                         custom.pattern_family, not in product tags. Filter recs blocks on the \
                         metafield; tag filters match nothing.",
                "rationale": "Robin confirmed the field in the recs-config thread.",
                "slack_link": format!("https://example.slack.com/archives/{CHANNEL}/p1790000060000001"),
            });
            let (proposal, why, link) = stronghold::envoy::ledger::Proposal::parse(&args).unwrap();
            vec![Draft::ledger(proposal, why, link, now - 900_000)]
        }
        "task" => vec![Draft::proposal(
            "Point the Acme Outfitters \"Pairs well with\" block at custom.pattern_family and exclude \
             sale items; send Robin a staging preview link."
                .into(),
            Some("acme/shop".into()),
            "Robin confirmed the field and Jo is off from tomorrow.".into(),
            format!("https://example.slack.com/archives/{CHANNEL}/p1790000060000001"),
            now - 1_200_000,
        )],
        _ => {
            let mut sent = reply.clone();
            sent.status = DraftStatus::Sent;
            let mut rejected = gateway.clone();
            rejected.status = DraftStatus::Rejected;
            let mut failed = reply;
            failed.status = DraftStatus::Failed;
            failed.error = Some("Slack refused the post: not_in_channel.".into());
            let mut dry = gateway;
            dry.status = DraftStatus::DryRunSent;
            vec![sent, rejected, failed, dry]
        }
    };
    for (i, draft) in drafts.iter_mut().enumerate() {
        draft.id = format!("envoy-draft-{}", i + 1);
        draft.updated_ms = now - 300_000 * i as i64;
    }
    drafts
}

/// A scene: the fixtures the pane gets and the label clicked before each shot.
#[derive(Default)]
struct Scene {
    drafts: Vec<Draft>,
    requests: Vec<Request>,
    sends: Vec<auto_reply::Record>,
    triage: Vec<triage::Record>,
    click: Option<String>,
}

fn scene(name: &str, now: i64) -> Scene {
    match name {
        "tab-needs-you" | "tab-needs-you-empty" | "tab-waiting" | "tab-history" | "tab-menu" => {
            tabs(name, now)
        }
        "decided" => Scene {
            drafts: drafts("decided", now),
            click: Some("History".into()),
            ..Scene::default()
        },
        "history" => Scene {
            drafts: drafts("inbox", now),
            click: Some("In this thread · 4 other messages".into()),
            ..Scene::default()
        },
        other => Scene {
            drafts: drafts(other, now),
            ..Scene::default()
        },
    }
}

/// Something for every tab; `tab-needs-you-empty` leaves out what needs the user.
fn tabs(name: &str, now: i64) -> Scene {
    const HOUR: i64 = 3_600_000;
    let pending = drafts("inbox", now);
    let at = |mut draft: Draft, id: &str, ago: i64| {
        draft.id = id.into();
        draft.created_ms = now - ago - HOUR;
        draft.updated_ms = now - ago;
        draft
    };
    let mut failed = at(pending[1].clone(), "envoy-draft-3", HOUR / 2);
    failed.status = DraftStatus::Failed;
    failed.text = "The staging preview is up; the link is in the thread above.".into();
    failed.error = Some("Slack refused the post: not_in_channel.".into());
    let mut revising = at(pending[0].clone(), "envoy-draft-4", HOUR / 4);
    revising.feedback = Some("Mention that Jo is off from tomorrow.".into());
    let mut scheduled = at(pending[1].clone(), "envoy-draft-5", 120_000);
    scheduled.text = "The fixture build passed its checks.".into();
    scheduled.automatic = true;
    scheduled.auto_at_ms = Some(now + 90_000);
    let mut sent = at(pending[1].clone(), "envoy-draft-6", 2 * HOUR);
    sent.status = DraftStatus::Sent;
    let mut declined = at(pending[0].clone(), "envoy-draft-7", 26 * HOUR);
    declined.status = DraftStatus::Rejected;
    let mut recorded = at(pending[1].clone(), "envoy-draft-8", 74 * HOUR);
    recorded.status = DraftStatus::DryRunSent;
    let mut requests: Vec<_> = (0..3)
        .map(|i| request(&format!("envoy-request-{}", i + 1), now - (i + 1) * HOUR))
        .collect();
    let mut settled = request("envoy-request-4", now - 27 * HOUR);
    settled.settled = true;
    requests.push(settled);
    let needs_you = name != "tab-needs-you-empty";
    let mut drafts = vec![revising, scheduled, sent, declined, recorded];
    if needs_you {
        drafts.splice(0..0, pending.into_iter().chain([failed]));
        requests.push(binding(now - HOUR / 3));
    }
    Scene {
        drafts,
        requests,
        sends: vec![
            send(auto_reply::Status::Reserved, now - 60_000),
            send(auto_reply::Status::Sent, now - 28 * HOUR),
        ],
        triage: vec![triage_record(now - 3 * HOUR)],
        click: match name {
            "tab-waiting" => Some("Waiting".into()),
            "tab-history" => Some("History".into()),
            "tab-menu" => Some(stronghold::ui::icons::DOTS.to_string()),
            _ => None,
        },
    }
}

/// A sent request watching its thread for replies to the build dwarf.
fn request(id: &str, created_ms: i64) -> Request {
    use stronghold::envoy::requests::{Requester, Status, Thread, Turn};
    Request {
        id: id.into(),
        to: "Avery · release review".into(),
        requester: Some(
            Requester::from_origin(stronghold::review::mark::Origin {
                terminal_handle: Some("Build dwarf".into()),
                ..Default::default()
            })
            .unwrap(),
        ),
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
            created_ms,
            status: Status::Sent,
            draft_id: None,
            forwarded: false,
            dry_run: false,
            error: None,
        }],
        thread: Some(Thread {
            conversation: CHANNEL.into(),
            ts: ROOT.into(),
        }),
        status: Status::Sent,
        settled: false,
        adopted_ms: None,
        reply_after_us: None,
        orphan_kept: false,
        close_requested: false,
        deliveries: Vec::new(),
    }
}

/// An adopted thread the Envoy proposes routing to the build dwarf.
fn binding(created_ms: i64) -> Request {
    use stronghold::envoy::requests::{BindingPreview, BindingProposal, Thread};
    let mut request = request("envoy-request-5", created_ms);
    let requester = request.requester.take().unwrap();
    request.to = "Release coordination".into();
    request.binding_approved = false;
    request.binding_sequence = 1;
    request.turns.clear();
    request.adopted_ms = Some(created_ms);
    request.thread = Some(Thread {
        conversation: CHANNEL.into(),
        ts: "1790000100.000001".into(),
    });
    request.binding_proposal = Some(BindingProposal {
        id: 1,
        requester,
        reason: "The build dwarf owns the release review.".into(),
        preview: BindingPreview {
            thread: request.thread.clone().unwrap(),
            first_line: "The fixture build is ready. Can someone review it?".into(),
            slack_link: format!("https://example.slack.com/archives/{CHANNEL}/p1790000100000001"),
        },
    });
    request
}

fn send(status: auto_reply::Status, at_ms: i64) -> auto_reply::Record {
    auto_reply::Record {
        draft_id: format!("auto-{at_ms}"),
        conversation: CHANNEL.into(),
        asker_name: "Avery".into(),
        question: "Which branch has the fixture build?".into(),
        text: "The fixture build is on release/fixtures.".into(),
        thread_link: format!("https://example.slack.com/archives/{CHANNEL}/p1790000000000001"),
        status,
        created_ms: at_ms,
        updated_ms: at_ms,
        ..Default::default()
    }
}

fn triage_record(at_ms: i64) -> triage::Record {
    serde_json::from_value(serde_json::json!({
        "at_ms": at_ms, "event": format!("{CHANNEL}:1790000070.000001"), "conversation": CHANNEL,
        "thread_ts": ROOT, "kind": "mention", "user": "U234", "permalink": null,
        "app_addressee": {"value": "none", "why": "not addressed to the user"},
        "relevance": "none", "verdict": "fyi", "reason": "Sam answers the DE market names.",
    }))
    .unwrap()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("OUT_DIR");
    let flags: Vec<String> = args.collect();
    let flag = |name: &str| flags.iter().any(|a| a == name);
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    let now = stronghold::control::server::now_ms();
    let inbox = inbox();
    let mut scenes = vec![
        "inbox",
        "agent",
        "ledger",
        "task",
        "decided",
        "tab-needs-you",
        "tab-needs-you-empty",
        "tab-waiting",
        "tab-history",
        "tab-menu",
    ];
    if flag("--open-history") {
        scenes.push("history");
    }
    if flag("--side-by-side") {
        side_by_side(&gpu, &out, &inbox, &drafts("inbox", now));
    }
    for name in scenes {
        let scene = scene(name, now);
        for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
            for size in [[1200, 1300], [740, 1500], [390, 2000]] {
                let ctx = egui::Context::default();
                stronghold::ui::theme::install(&ctx);
                ctx.set_theme(theme);
                let mut panel = DraftsPanel::default();
                panel.set_requests(&scene.requests);
                panel.set_auto_replies(&scene.sends, true);
                panel.set_triage(&scene.triage);
                let mut capture = headless::Capture::new(&gpu, &ctx, size);
                let mut draw = |ui: &mut egui::Ui| {
                    egui::Frame::central_panel(ui.style()).show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            panel.show(ui, &scene.drafts, &inbox, false, None);
                        });
                    });
                };
                warm_up(&mut capture, size, &mut draw);
                if let Some(label) = &scene.click {
                    capture.click(label, &mut draw);
                }
                // Past the 600 ms cooldown a tab click arms, so buttons draw enabled.
                capture.idle(0.8, &mut draw);
                capture.save(&format!("{out}/{name}-{theme_name}-{}.png", size[0]));
            }
        }
    }
}

/// The pane beside a floating-panel-sized `attention_card` of `drafts[0]`, editor open in both.
fn side_by_side(gpu: &headless::Gpu, out: &str, inbox: &Inbox, drafts: &[Draft]) {
    let size = [1240, 1500];
    let ctx = egui::Context::default();
    stronghold::ui::theme::install(&ctx);
    ctx.set_theme(egui::Theme::Dark);
    let mut panel = DraftsPanel::default();
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    let mut draw = |ui: &mut egui::Ui| {
        egui::Frame::central_panel(ui.style()).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(690.0, 1480.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        panel.show(ui, drafts, inbox, false, None);
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(520.0, 1480.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::Frame::window(ui.style()).show(ui, |ui| {
                            ui.set_width(496.0);
                            ui.strong("Floating panel (attention_card)");
                            panel.attention_card(ui, &drafts[0], inbox, false);
                        });
                    },
                );
            });
        });
    };
    warm_up(&mut capture, size, &mut draw);
    capture.click("Edit", &mut draw);
    capture.click("In this thread · 4 other messages", &mut draw);
    capture.idle(0.3, &mut draw);
    capture.save(&format!("{out}/side-by-side-dark-1240.png"));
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
