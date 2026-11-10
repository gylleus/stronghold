//! Headless captures of the Envoy pane's Triage audit over sanitized records:
//! `cargo run --example envoy_triage_audit -- OUT_DIR`. `--ruling` instead captures
//! Settings → Envoy's approval rows and the Inbox's Automatic sends.
#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use stronghold::envoy::channel::{EventKind, InboundEvent};
use stronghold::envoy::inbox::Inbox;
use stronghold::envoy::triage::{self, AppAddressee, Filter, Log, Record, Relevance};
use stronghold::ui::envoy::DraftsPanel;

const SIZE: [u32; 2] = [560, 760];

fn records(now: i64) -> Vec<Record> {
    let rows = [
        (
            "mention",
            "U0ASKER001",
            Relevance::Addressed,
            "find_facts",
            "asks what the checkout alert means; needs the rule and recent PRs",
        ),
        (
            "mention",
            "U0ASKER001",
            Relevance::Addressed,
            "find_facts_refused",
            "event addresses someone else",
        ),
        (
            "agent_comms",
            "U0COWORK02",
            Relevance::None,
            "ignore",
            "channel chatter",
        ),
        (
            "thread_reply",
            "U0ASKER001",
            Relevance::Addressed,
            "ignore",
            "an acknowledgement",
        ),
        (
            "thread_reply",
            "U0COWORK03",
            Relevance::Addressed,
            "untriaged",
            "no verdict before the Envoy's turn ended",
        ),
        (
            "agent_comms",
            "U0COWORK02",
            Relevance::None,
            "note",
            "context for the deploy thread",
        ),
        (
            "dm",
            "U0COWORK04",
            Relevance::Addressed,
            "answer",
            "states the release date from the changelog",
        ),
        (
            "agent_comms",
            "U0COWORK05",
            Relevance::OwnedArea,
            "relay",
            "forwards a build failure to the dwarf on it",
        ),
        (
            "request",
            "",
            Relevance::None,
            "request",
            "a dwarf asks for a review link",
        ),
        (
            "mention",
            "U0COWORK04",
            Relevance::Addressed,
            "ask_karl",
            "needs a decision on the rollout",
        ),
        (
            "thread_reply",
            "U0COWORK05",
            Relevance::None,
            "find_facts_refused",
            "event is neither addressed to the user nor in an owned channel",
        ),
        (
            "agent_comms",
            "U0COWORK05",
            Relevance::OwnedArea,
            "fyi",
            "the nightly deploy finished",
        ),
    ];
    rows.iter()
        .enumerate()
        .map(|(i, (kind, user, relevance, verdict, reason))| {
            let ts = format!("{}.{:06}", now / 1000 - 3600 + i as i64 * 300, i + 1);
            Record {
                at_ms: now - 3_600_000 + i as i64 * 300_000,
                event: format!("C0ALERTS001:{ts}"),
                conversation: "C0ALERTS001".into(),
                thread_ts: None,
                kind: (*kind).into(),
                user: (*user).into(),
                permalink: (*kind != "request").then(|| {
                    format!(
                        "https://example.slack.com/archives/C0ALERTS001/p{}",
                        ts.replace('.', "")
                    )
                }),
                app_addressee: AppAddressee {
                    value: if *relevance == Relevance::Addressed {
                        "karl"
                    } else {
                        "unclear"
                    }
                    .into(),
                    why: "fixture".into(),
                },
                relevance: *relevance,
                verdict: (*verdict).into(),
                reason: (*reason).into(),
            }
        })
        .collect()
}

/// Settings → Envoy's approval rows and the Inbox's Automatic sends, in both themes.
fn ruling(out: &str) {
    use stronghold::envoy::auto_reply::{Record as Sent, Source, SourceKind, Status};
    use stronghold::envoy::settings::{AGENT_COMMS, EnvoySettings, Rule};
    let now = stronghold::control::server::now_ms();
    let sent = |n: i64, rule: Rule, status: Status, to: &str, text: &str| Sent {
        draft_id: format!("envoy-draft-{n}"),
        event_id: String::new(),
        conversation: AGENT_COMMS.into(),
        thread_root: "1790000000.000100".into(),
        asker: String::new(),
        asker_name: to.into(),
        asker_is_bot: false,
        question: String::new(),
        text: text.into(),
        sources: Vec::new(),
        thread_link: "https://example.slack.com/archives/C0BHZLG3X63/p1790000000000100".into(),
        status,
        created_ms: now - n * 600_000,
        updated_ms: now - n * 600_000,
        notified: true,
        reason: None,
        findings: Vec::new(),
        rule,
        requester: Some("Build dwarf".into()),
        karl_asked: None,
    };
    let mut answer = sent(
        2,
        Rule::Factual,
        Status::Sent,
        "Avery (U0COWORK01)",
        "The cache key is a hash of the normalized query and the index version.",
    );
    answer.requester = None;
    answer.question = "How does the cache choose its key?".into();
    answer.sources = vec![Source {
        kind: SourceKind::Code,
        reference: "src/cache.rs".into(),
    }];
    let mut quoted = sent(
        1,
        Rule::Ruling,
        Status::Sent,
        "Avery's agent",
        "#12 merged at 09:00 UTC; can you rerun the e2e suite?",
    );
    quoted.karl_asked = Some("send it to Avery's agent".into());
    let records = vec![
        quoted,
        answer,
        sent(
            3,
            Rule::DwarfAsk,
            Status::DryRun,
            "Riley's agent",
            "Which branch carries the fallback fix?",
        ),
    ];
    let gpu = headless::Gpu::new();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let name = if theme == egui::Theme::Dark {
            "dark"
        } else {
            "light"
        };
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(theme);
        let mut settings = EnvoySettings::default();
        let mut draw = |ui: &mut egui::Ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.strong("Approval policies");
                stronghold::ui::settings::envoy::approval_rows(ui, &mut settings);
            });
        };
        let mut capture = headless::Capture::new(&gpu, &ctx, [560, 300]);
        for f in 0..3 {
            capture.frame(
                headless::input([560, 300], f as f64 * 0.1, vec![]),
                &mut draw,
            );
        }
        let path = format!("{out}/ruling-settings-{name}.png");
        capture.save(&path);
        println!("{path}");
        // A renderer only knows the textures of its own context.
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(theme);
        let mut panel = DraftsPanel::default();
        panel.set_auto_replies(&records, true);
        let inbox = Inbox::default();
        let mut draw = |ui: &mut egui::Ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert!(panel.show(ui, &[], &inbox, false, None).is_none());
            });
        };
        let mut capture = headless::Capture::new(&gpu, &ctx, SIZE);
        for f in 0..3 {
            capture.frame(headless::input(SIZE, f as f64 * 0.1, vec![]), &mut draw);
        }
        let path = format!("{out}/ruling-automatic-sends-{name}.png");
        capture.save(&path);
        println!("{path}");
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    if std::env::args().any(|a| a == "--ruling") {
        return ruling(&out);
    }
    let data = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("STRONGHOLD_DATA_DIR", data.path()) };
    let now = stronghold::control::server::now_ms();
    let path = data.path().join(triage::FILE);
    Log::new(path.clone()).append(&records(now)).unwrap();
    let loaded = Log::new(path).recent().to_vec();
    let mut inbox = Inbox::default();
    for (record, name) in loaded
        .iter()
        .zip(["Avery", "Avery", "Riley", "Avery", "Jordan"])
    {
        let (conversation, ts) = record.event.split_once(':').unwrap();
        inbox.insert(InboundEvent {
            channel_kind: "slack".into(),
            conversation: conversation.into(),
            ts: ts.into(),
            thread_ts: None,
            user: record.user.clone(),
            user_name: name.into(),
            text: String::new(),
            kind: EventKind::Mention,
            permalink: record.permalink.clone(),
        });
    }
    let gpu = headless::Gpu::new();
    for (name, theme, filter) in [
        ("dark-all", egui::Theme::Dark, Filter::All),
        (
            "light-disagreements",
            egui::Theme::Light,
            Filter::Disagreements,
        ),
        ("dark-refused", egui::Theme::Dark, Filter::Refused),
    ] {
        let ctx = egui::Context::default();
        stronghold::ui::theme::install(&ctx);
        ctx.set_theme(theme);
        let mut panel = DraftsPanel::default();
        panel.set_triage(&loaded);
        let mut draw = |ui: &mut egui::Ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert!(panel.show(ui, &[], &inbox, true, None).is_none());
            });
        };
        let mut capture = headless::Capture::new(&gpu, &ctx, SIZE);
        capture.click("Triage", &mut draw);
        if filter != Filter::All {
            let count = loaded.iter().filter(|r| filter.matches(r)).count();
            capture.click(&format!("{} ({count})", filter.label()), &mut draw);
        }
        for f in 0..3 {
            capture.frame(
                headless::input(SIZE, 20.0 + f as f64 * 0.1, vec![]),
                &mut draw,
            );
        }
        let path = format!("{out}/{name}.png");
        capture.save(&path);
        println!("{path}");
    }
}
