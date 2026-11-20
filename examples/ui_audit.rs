//! Headless captures of Stronghold's main views for the UI design audit:
//! `cargo run --example ui_audit -- OUT_DIR [--scale 2] [--only <view>]`.
//!
//! Each view is drawn by the real pane code on synthetic data, dark and light, and saved as
//! `OUT_DIR/<view>[-<variant>]-<dark|light>.png` at `--scale` pixels per point (default 2).
//! No window, app, poller or Orca call. Data dir, settings, user name and hour are pinned, and
//! every displayed path is a fixed string, so reruns match.
#[path = "support/headless.rs"]
mod headless;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use serde_json::json;
use stronghold::{
    agent_reports::{EnvoyAsks, Report},
    attention::Entry,
    chat::{
        ChatItem, SessionState, Transcript,
        protocol::{PermissionRequest, parse_line},
        transcript::{ToolCall, ToolOutcome},
    },
    graveyard::{
        Agent, Cause, EulogyState, IndexEntry, Sources,
        summon::Env,
        watch::{Ending, Grave, Plot},
    },
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState, RunSummary, TaskCounts},
    notify::{Severity, Source, history::Entry as Notice},
    orca::{AgentIdentity, Terminal, spawn::Repo},
    poller::ScreenUpdate,
    prompt::{self, ExpectedPrompt},
    review::mark::Origin,
    status_summary::mission::Mission,
    ui::{
        self,
        chat::{ChatPanelState, ChatView, TranscriptView, chat_ui, tool_label},
        clan_view::ClanView,
        farm::FarmView,
        graveyard::{ActEnv, GraveyardModal},
        settings::{GeneralInfo, PaneContext, Section, SettingsPane},
        terminal::{InputPanelState, PanelInput},
    },
};

/// Fixed dir for files a pane opens by path; settings.json is never written.
const SHOWN: &str = "/tmp/stronghold-ui-audit";
const DAY: i64 = 86_400_000;
const MINUTE: i64 = 60_000;

/// Draws one view's captures in one theme (`true`: dark).
type View = fn(&Shooter, bool);

/// Every view, by the name `--only` takes.
const VIEWS: &[(&str, View)] = &[
    ("hold", hold),
    ("king-chat", king_chat),
    ("attention", attention),
    ("terminal", terminal),
    ("notifications", notifications),
    ("search", search),
    ("settings", settings),
    ("graveyard", graveyard),
    ("file-viewer", file_viewer),
    ("sidebar", sidebar),
    ("treasury", treasury),
    ("worktrees", worktrees),
    ("worktree-card", worktree_card),
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        args.iter().position(|a| a == name).map(|i| {
            args.get(i + 1)
                .unwrap_or_else(|| panic!("{name} needs a value"))
        })
    };
    let usage = "usage: ui_audit OUT_DIR [--scale 2] [--only <view>]";
    let out = args.first().filter(|a| !a.starts_with("--")).expect(usage);
    // A typo such as `--scale=3` would otherwise render at the default.
    for flag in args.iter().filter(|a| a.starts_with("--")) {
        assert!(
            ["--scale", "--only"].contains(&flag.as_str()),
            "{flag}: {usage}"
        );
    }
    let scale = flag("--scale").map_or(2.0, |s| s.parse().expect("--scale is a number"));
    let only = flag("--only");
    if let Some(only) = only {
        assert!(
            VIEWS.iter().any(|(name, _)| name == only),
            "unknown view {only}; views: {:?}",
            VIEWS.iter().map(|(name, _)| *name).collect::<Vec<_>>()
        );
    }
    std::fs::create_dir_all(out).unwrap();
    // Panes read this scratch data and settings, never the real clan's.
    let data = tempfile::tempdir().unwrap();
    // SAFETY: no other thread has started yet.
    unsafe {
        std::env::set_var("STRONGHOLD_DATA_DIR", data.path());
        std::env::set_var("STRONGHOLD_SETTINGS", data.path().join("settings.json"));
        // The hold's daylight follows the clock.
        std::env::set_var("STRONGHOLD_HOUR", "12");
    }
    // Fixed, so captures never show the machine account's name.
    stronghold::user::set(&stronghold::user::UserSettings {
        name: Some("Karl".into()),
    });
    let shooter = Shooter {
        gpu: headless::Gpu::new(),
        out: out.clone(),
        scale,
    };
    for (name, view) in VIEWS {
        if only.is_none_or(|only| only == name) {
            for dark in [true, false] {
                view(&shooter, dark);
            }
        }
    }
}

struct Shooter {
    gpu: headless::Gpu,
    out: String,
    scale: f32,
}

impl Shooter {
    fn capture<'a>(&'a self, ctx: &'a egui::Context, size: [u32; 2]) -> headless::Capture<'a> {
        headless::Capture::new(&self.gpu, ctx, size).with_scale(self.scale)
    }

    fn save(&self, capture: &mut headless::Capture, name: &str, dark: bool) {
        let theme = if dark { "dark" } else { "light" };
        capture.shot(&format!("{}/{name}-{theme}.png", self.out));
    }

    /// Draws `seconds` of frames (0.1 s apart) and saves the last.
    fn still(
        &self,
        name: &str,
        dark: bool,
        size: [u32; 2],
        seconds: f64,
        mut draw: impl FnMut(&mut egui::Ui),
    ) {
        let ctx = context(dark);
        let mut capture = self.capture(&ctx, size);
        capture.idle(seconds, &mut draw);
        self.save(&mut capture, name, dark);
    }
}

fn context(dark: bool) -> egui::Context {
    let ctx = egui::Context::default();
    ui::theme::install(&ctx);
    // UI_AUDIT_PALETTE=graphite captures the other interface palette.
    let palette = std::env::var("UI_AUDIT_PALETTE").unwrap_or_default();
    if let Some(direction) = ui::tokens::Direction::ALL
        .into_iter()
        .find(|d| d.slug() == palette)
    {
        ui::theme::set_direction(&ctx, direction);
    }
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx
}

/// Fills the screen like the window behind a floating window or modal.
fn backdrop(ui: &mut egui::Ui) {
    ui.painter()
        .rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
}

fn now_ms() -> i64 {
    stronghold::control::server::now_ms()
}

// ---- The clan ------------------------------------------------------------------------------

fn node(handle: &str, label: &str, kind: NodeKind, state: NodeState, repo: &str) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId::terminal(handle),
        kind,
        label: label.into(),
        terminal_handle: Some(handle.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: (kind != NodeKind::King).then_some(AgentIdentity::Claude),
        worktree_path: Some(format!("/tmp/ui-audit/orca/workspaces/{repo}/{handle}")),
        branch: Some(format!("demo/{handle}")),
        last_output_ms: Some(now_ms() - 2 * MINUTE),
        preview: None,
        state,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

/// A run in `api-server` (coordinator and three workers), loose dwarves in three other repos,
/// the Envoy and the King.
fn clan() -> ClanSnapshot {
    let mut snapshot = ClanSnapshot::default();
    snapshot.nodes.push(node(
        "envoy",
        "Envoy",
        NodeKind::Envoy,
        NodeState::Idle,
        "myrstack",
    ));
    let run = "run-checkout";
    for (handle, label, kind, state) in [
        (
            "coord",
            "Master Tallyhorn",
            NodeKind::Coordinator,
            NodeState::Working,
        ),
        (
            "w-cart",
            "Brokk Ironvein",
            NodeKind::Worker,
            NodeState::Working,
        ),
        (
            "w-tax",
            "Dvalin Copperkey",
            NodeKind::Worker,
            NodeState::NeedsInput,
        ),
        (
            "w-receipt",
            "Sir Ledgerly",
            NodeKind::Worker,
            NodeState::Idle,
        ),
    ] {
        let mut n = node(handle, label, kind, state, "api-server");
        n.run_id = Some(run.into());
        snapshot.nodes.push(n);
    }
    for (handle, label, state, repo, mission) in [
        (
            "login",
            "Thora Gatewright",
            NodeState::Working,
            "demo-app",
            Some("Mend the login page's session bug"),
        ),
        (
            "cart-ui",
            "Captain Basket",
            NodeState::Working,
            "demo-app",
            Some("Rework the cart drawer"),
        ),
        (
            "flaky",
            "Nori Testmarrow",
            NodeState::NeedsInput,
            "demo-app",
            None,
        ),
        (
            "guides",
            "Orrin Pageforge",
            NodeState::Idle,
            "docs-site",
            Some("Rewrite the getting-started guide"),
        ),
        (
            "ui-pass",
            "Rurik Glassmere",
            NodeState::Working,
            "myrstack",
            Some("Audit the UI before the redesign"),
        ),
        (
            "stalled",
            "Gimra Slowfuse",
            NodeState::Stalled,
            "docs-site",
            None,
        ),
    ] {
        let mut n = node(handle, label, NodeKind::Terminal, state, repo);
        n.mission = mission.map(|text| Mission {
            text: text.into(),
            updated_at_ms: now_ms() - 20 * MINUTE,
        });
        snapshot.nodes.push(n);
    }
    snapshot.runs = vec![RunSummary {
        id: run.into(),
        objective: Some("Revamp the checkout API".into()),
        coordinator: Some(NodeId::terminal("coord")),
        task_counts: Some(TaskCounts {
            completed: 3,
            dispatched: 3,
            pending: 2,
            ..Default::default()
        }),
    }];
    snapshot.add_king();
    snapshot.apply_reports(&reports());
    snapshot
}

/// A question, a blocker, a todo with a command and a done report, in the queue's order.
fn reports() -> Vec<Entry> {
    let now = now_ms();
    [
        (
            "w-tax",
            "Dvalin Copperkey",
            json!({"kind": "question",
                   "summary": "Tax rounding: round per line or per order? The old API rounds per line; the spec says per order."}),
            4,
        ),
        (
            "flaky",
            "Nori Testmarrow",
            json!({"kind": "blocked",
                   "summary": "The checkout e2e suite times out on CI only; I need the CI logs bucket to dig further."}),
            11,
        ),
        (
            "guides",
            "Orrin Pageforge",
            json!({"kind": "todo", "summary": "Log in to the docs host so I can preview the guide.",
                   "action": "docs-cli login --profile demo", "action_type": "command"}),
            25,
        ),
        (
            "login",
            "Thora Gatewright",
            json!({"kind": "done", "summary": "Login fix merged: the session cookie was set twice. Tests green.",
                   "url": "https://example.com/demo-app/pull/42"}),
            48,
        ),
    ]
    .into_iter()
    .map(|(handle, label, args, minutes_ago)| {
        let origin = Origin {
            terminal_handle: Some(handle.into()),
            ..Default::default()
        };
        let mut report = Report::new(&args, origin, now - minutes_ago * MINUTE).unwrap();
        report.label = label.into();
        Entry {
            node_id: report.node_id.clone(),
            handle: handle.into(),
            label: label.into(),
            slot: 0,
            queued_at_ms: report.at_ms,
            report: Some(report),
        }
    })
    .collect()
}

// ---- Views ---------------------------------------------------------------------------------

/// The hold with the clan, three graves and the reports' badges.
fn hold(shooter: &Shooter, dark: bool) {
    let snapshot = clan();
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_attention(&reports());
    let mut dead = plot();
    dead.graves.truncate(3);
    farm.set_graveyard(Arc::new(dead));
    let mut clan_view = ClanView::new();
    clan_view.sync(&snapshot);
    shooter.still("hold", dark, [1280, 800], 1.2, |ui| {
        farm.show(ui, &snapshot, &mut clan_view);
    });
}

/// The King's chat: turns, a collapsed and an expanded tool row, a markdown reply, a
/// permission card and the input box.
fn king_chat(shooter: &Shooter, dark: bool) {
    let transcript = king_transcript();
    let expand = transcript
        .items
        .iter()
        .filter_map(|item| match item {
            ChatItem::Tool(call) => Some(call),
            _ => None,
        })
        .nth(1)
        .map(|call| format!("{}{}", ui::icons::CHECK, tool_label(call)))
        .unwrap();
    let mut state = ChatPanelState::default();
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [560, 820]);
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            chat_ui(
                ui,
                &mut state,
                ChatView {
                    transcript: &transcript,
                    state: &SessionState::Ready,
                    is_node: &|id: &NodeId| id.as_str() == "term:w-tax",
                    auto_mode: false,
                },
            );
        });
    };
    capture.idle(0.5, &mut draw);
    capture.click(&expand, &mut draw);
    capture.idle(1.0, &mut draw);
    shooter.save(&mut capture, "king-chat", dark);
}

fn king_transcript() -> Transcript {
    let mut t = Transcript::default();
    t.push_user("How is the clan doing? Anything stuck?");
    let stream = |t: &mut Transcript, lines: &[String]| {
        for line in lines {
            t.apply(&parse_line(line).expect("scripted line"));
        }
    };
    stream(
        &mut t,
        &[
            r#"{"type":"system","subtype":"init","session_id":"s","model":"claude-demo","tools":[]}"#.into(),
        ],
    );
    for (id, name, input, result) in [
        (
            "t1",
            "mcp__stronghold__clan_status",
            json!({}),
            r#"{"working":6,"needs_input":2,"stalled":1}"#,
        ),
        (
            "t2",
            "mcp__stronghold__get_agent",
            json!({"agent": "term:w-tax"}),
            r#"{"label":"Dvalin Copperkey","state":"needs_input","waiting_min":4}"#,
        ),
    ] {
        let use_ = json!({"type": "assistant", "message": {"id": format!("m-{id}"), "content": [
            {"type": "tool_use", "id": id, "name": name, "input": input}]}, "parent_tool_use_id": null});
        let result = json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "content": result}]}, "parent_tool_use_id": null});
        stream(&mut t, &[use_.to_string(), result.to_string()]);
    }
    reply(
        &mut t,
        "Six dwarves are working and **two wait on you**:\n\n\
         - `term:w-tax` asks how to round tax (per line or per order)\n\
         - `term:flaky` is blocked on the CI logs bucket\n\
         - the docs guide needs a login: run `docs-cli login`\n\n\
         One dwarf is stalled in `docs-site`. Want me to nudge it?",
    );
    t.push_user("Yes, nudge it and tell the tax dwarf to round per order.");
    t.push_permission(PermissionRequest {
        request_id: "p1".into(),
        tool_name: "mcp__stronghold__send_to_agent".into(),
        display_name: None,
        input: json!({
            "agent": "term:w-tax",
            "text": "King: round per order, as the spec says."
        }),
        tool_use_id: None,
        description: None,
    });
    // Ends the turn so the input box is usable; the card stays pending.
    stream(
        &mut t,
        &[r#"{"type":"result","subtype":"success","is_error":false}"#.into()],
    );
    t
}

/// A streamed assistant message with `text`, ending the turn.
fn reply(t: &mut Transcript, text: &str) {
    let delta = json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
        "delta": {"type": "text_delta", "text": text}}, "parent_tool_use_id": null});
    for line in [
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m9"}},"parent_tool_use_id":null}"#.to_owned(),
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}},"parent_tool_use_id":null}"#.to_owned(),
        delta.to_string(),
        r#"{"type":"stream_event","event":{"type":"message_stop"},"parent_tool_use_id":null}"#.to_owned(),
    ] {
        t.apply(&parse_line(&line).expect("scripted line"));
    }
}

/// The report cards, then the Reports window opened from the top bar.
fn attention(shooter: &Shooter, dark: bool) {
    let snapshot = clan();
    let entries = reports();
    let asks = EnvoyAsks::default();
    shooter.still("attention", dark, [480, 740], 0.6, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui::agent_reports::rows_at(ui, &entries, &asks, &snapshot, now_ms(), true);
        });
    });
    let mut panel = ui::agent_reports::Panel::default();
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [640, 720]);
    let mut draw = |ui: &mut egui::Ui| {
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.horizontal(|ui| panel.button(ui, &entries));
        });
        egui::CentralPanel::default().show(ui, |_| {});
        panel.show(ui.ctx(), &entries, &asks, &snapshot, None);
    };
    capture.idle(0.3, &mut draw);
    capture.click("Reports (3)", &mut draw);
    capture.idle(0.6, &mut draw);
    shooter.save(&mut capture, "attention-window", dark);

    // A done row's hover actions and its `···` menu.
    let done: Vec<Entry> = entries
        .iter()
        .filter(|e| e.report.as_ref().is_some_and(|r| r.kind == "done"))
        .cloned()
        .collect();
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [480, 300]);
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui::agent_reports::rows_at(ui, &done, &asks, &snapshot, now_ms(), true);
        });
    };
    capture.idle(0.3, &mut draw);
    capture.hover("Thora Gatewright", &mut draw);
    capture.click(&ui::icons::DOTS.to_string(), &mut draw);
    capture.idle(0.4, &mut draw);
    shooter.save(&mut capture, "attention-done-menu", dark);
}

/// A dwarf's pane: one at a choice prompt (prompt card), one with plain agent output.
fn terminal(shooter: &Shooter, dark: bool) {
    let mut sources: Vec<ExpectedPrompt> = serde_json::from_str(include_str!(
        "../tests/fixtures/prompts/structured-sources.json"
    ))
    .unwrap();
    sources.push(
        serde_json::from_str(include_str!(
            "../tests/fixtures/prompts/claude-default-bash-source.json"
        ))
        .unwrap(),
    );
    let agent = AgentIdentity::Claude;
    let terminal = Terminal {
        handle: "w-tax".into(),
        title: Some("Dvalin Copperkey".into()),
        agent_identity: Some(agent.clone()),
        incarnation_id: Some("fixture-incarnation".into()),
        connected: true,
        writable: true,
        ..Default::default()
    };
    for (name, prompting) in [("terminal-prompt", true), ("terminal-output", false)] {
        let (rows, items, state) = if prompting {
            let raw: serde_json::Value =
                serde_json::from_str(include_str!("../tests/fixtures/prompts/claude-second.json"))
                    .unwrap();
            let rows: Vec<String> = serde_json::from_value(raw["tail"].clone()).unwrap();
            let items = vec![
                ChatItem::User("Pick the rounding rule and update the tax module.".into()),
                ChatItem::Assistant {
                    text: "I have a question before continuing. The full prompt is below.".into(),
                    streaming: false,
                },
            ];
            (rows, items, NodeState::NeedsInput)
        } else {
            (
                vec!["Ready for your reply".into()],
                agent_output(),
                NodeState::Working,
            )
        };
        let pending = prompting.then(|| {
            sources
                .iter()
                .find_map(|source| prompt::verify(&rows, Some(&agent), source).ok())
                .or_else(|| prompt::resolve(&rows, Some(&agent), &[]))
                .expect("the choice fixture is live")
        });
        let screen = ScreenUpdate {
            pending_prompt: pending.map(Box::new),
            handle: terminal.handle.clone(),
            lines: rows,
            status: Some(stronghold::orca::TerminalStatus::Running),
            read_at_ms: 100,
            error: None,
        };
        let mut n = node(
            "w-tax",
            "Dvalin Copperkey",
            NodeKind::Worker,
            state,
            "api-server",
        );
        n.last_output_ms = None;
        n.status_summary = Some(stronghold::status_summary::Summary {
            text: if prompting {
                "Waiting for your answer on the sample color. Next: update the tax module."
            } else {
                "Rounding per order is in; running the tax tests. Next: open the PR."
            }
            .into(),
            updated_at_ms: 100 - 2 * MINUTE,
            source: "auto".into(),
        });
        // The output capture also shows the mission line above the status.
        n.mission = (!prompting).then(|| Mission {
            text: "Rounds tax per order instead of per line in the checkout API.".into(),
            updated_at_ms: 100 - 40 * MINUTE,
        });
        let mut view = TranscriptView::new("fixture.jsonl".into());
        view.loaded = true;
        view.transcript.items = items;
        let mut input = InputPanelState::default();
        shooter.still(name, dark, [560, 820], 1.2, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let response = ui::terminal::terminal_panel(
                    ui,
                    &n,
                    Some(&screen),
                    PanelInput {
                        state: &mut input,
                        review_rows: &[],
                        terminal: Some(&terminal),
                        sampled_prompt: None,
                        sampled_pending: None,
                        prompt_transcript: None,
                        conversation: Some(&mut view),
                        is_node: &|_| false,
                    },
                    100,
                );
                assert!(response.requests.is_empty(), "capture never sends input");
            });
        });
    }
}

/// A finished stretch of agent work: a request, tool rows and a markdown summary.
fn agent_output() -> Vec<ChatItem> {
    let tool = |id: &str, name: &str, input: serde_json::Value, result: &str| {
        ChatItem::Tool(ToolCall {
            id: id.into(),
            name: name.into(),
            input: Some(input),
            result: Some(ToolOutcome {
                text: result.into(),
                is_error: false,
            }),
            auto: false,
        })
    };
    vec![
        ChatItem::User("Round tax per order and update the tests.".into()),
        ChatItem::Assistant {
            text: "Reading the tax module first.".into(),
            streaming: false,
        },
        tool(
            "a1",
            "Read",
            json!({"file_path": "/tmp/ui-audit/api-server/src/tax.rs"}),
            "pub fn round(lines: &[Line]) -> Cents { … }",
        ),
        tool(
            "a2",
            "Edit",
            json!({"file_path": "/tmp/ui-audit/api-server/src/tax.rs", "old_string": "per_line", "new_string": "per_order"}),
            "The file has been updated.",
        ),
        tool(
            "a3",
            "Bash",
            json!({"command": "cargo test tax", "description": "Run the tax tests"}),
            "test result: ok. 14 passed; 0 failed",
        ),
        ChatItem::Assistant {
            text: "Done. Tax is now rounded **once per order**:\n\n\
                   - `round()` sums the lines before rounding\n\
                   - two tests cover the half-cent cases\n\n\
                   All 14 tax tests pass. Shall I open the PR?"
                .into(),
            streaming: false,
        },
    ]
}

/// The notifications panel: unread, read, a repeat and one expanded.
fn notifications(shooter: &Shooter, dark: bool) {
    let notices = notices();
    let mut panel = ui::notifications::NotificationsPanel::default();
    panel.expand(3);
    let now = now_ms();
    shooter.still("notifications", dark, [420, 720], 1.0, |ui| {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                panel.show(ui, &notices, false, false, false, now);
            });
    });
}

/// Oldest first, as the history keeps them.
fn notices() -> Vec<Notice> {
    let now = now_ms();
    let notice =
        |id, minutes_ago: i64, source, severity, title: &str, message: &str, agent: &str| {
            let at_ms = now - minutes_ago * MINUTE;
            Notice {
                id,
                at_ms,
                first_at_ms: at_ms,
                source,
                severity,
                title: title.into(),
                message: message.into(),
                url: None,
                target: Some(format!("term_{agent}")),
                sender: Some(format!("term_{agent}")),
                agent_label: Some(agent.into()),
                report_badge: None,
                count: 1,
                read: false,
            }
        };
    let mut notices = vec![
        notice(
            1,
            95,
            Source::Review,
            Severity::Info,
            "PR ready for review: cart drawer",
            "The branch is merged locally and the gates are green.",
            "cart-ui",
        ),
        notice(
            2,
            40,
            Source::NeedsInput,
            Severity::Warn,
            "Waiting for input",
            "Allow `cargo install --path .`?",
            "release-tools",
        ),
        notice(
            3,
            12,
            Source::Agent,
            Severity::Info,
            "✓",
            "Merged the login fix; tests passed.",
            "login",
        ),
        notice(
            4,
            3,
            Source::Agent,
            Severity::Urgent,
            "!",
            "Ready for your review.",
            "search-v2",
        ),
        notice(
            5,
            1,
            Source::Escalation,
            Severity::Warn,
            "Stalled for 20 minutes",
            "The whip nudged it twice without progress.",
            "stalled",
        ),
    ];
    notices[0].url = Some("https://example.com/demo-app/pull/12".into());
    notices[0].read = true;
    notices[1].read = true;
    notices[1].count = 3;
    notices[1].first_at_ms -= 14 * MINUTE;
    notices[2].report_badge = Some("✓".into());
    notices[2].agent_label = Some("Login session fix".into());
    notices[2].url = Some("https://example.com/demo-app/pull/42".into());
    notices[3].report_badge = Some("!".into());
    notices[3].agent_label = Some("Search v2 editor PR".into());
    notices
}

/// The ⌘K palette, empty and with results for a query.
fn search(shooter: &Shooter, dark: bool) {
    let snapshot = clan();
    let issues = issues();
    let hidden = BTreeSet::new();
    let actions = ui::commands::ActionContext {
        has_data: true,
        chat_ready: true,
        ..Default::default()
    };
    for (name, query) in [("search", ""), ("search-results", "check")] {
        let mut palette = ui::search::SearchPalette::default();
        palette.open();
        let ctx = context(dark);
        let mut capture = shooter.capture(&ctx, [760, 620]);
        let mut draw = |ui: &mut egui::Ui| {
            backdrop(ui);
            palette.show(ui.ctx(), Some(&snapshot), None, &hidden, &actions, &issues);
        };
        capture.idle(0.3, &mut draw);
        if !query.is_empty() {
            capture.type_text(query, &mut draw);
        }
        capture.idle(0.5, &mut draw);
        shooter.save(&mut capture, name, dark);
    }
}

fn issues() -> Vec<stronghold::linear::Issue> {
    [
        (
            "DEMO-101",
            "Checkout API: round tax per order",
            "In Progress",
            "started",
        ),
        (
            "DEMO-97",
            "Checkout e2e suite times out on CI",
            "Todo",
            "unstarted",
        ),
        (
            "DEMO-88",
            "Docs: getting-started guide rewrite",
            "In Review",
            "started",
        ),
    ]
    .into_iter()
    .map(|(id, title, state, kind)| stronghold::linear::Issue {
        identifier: id.into(),
        title: title.into(),
        url: format!("https://example.com/issues/{id}"),
        description: None,
        state: stronghold::linear::State {
            name: state.into(),
            kind: kind.into(),
            color: None,
        },
        project: None,
        priority_label: "Medium".into(),
        updated_at: "2026-11-19T12:00:00Z".into(),
    })
    .collect()
}

/// The Settings window at every section, on fixtures for each section's states.
fn settings(shooter: &Shooter, dark: bool) {
    use stronghold::mcp_servers::{
        ConfigPaths, EndpointView, Runtime, ServerView, Snapshot, Source, Status, Transport,
    };
    use stronghold::ui::settings::{ModelStatus, VoiceStatus, worktrees};
    let general = GeneralInfo {
        data_dir: "/tmp/ui-audit/data".into(),
        socket_path: "/tmp/ui-audit/data/control.sock".into(),
        socket_listening: true,
        version: "0.1.0",
        commit: Some("1b0b685"),
        playbook_dir: Ok("/tmp/ui-audit/playbook".into()),
        playbook_version: Some("1b0b685 (clean) · hash 3f9a1c2".into()),
    };
    let whip_status = Default::default();
    let sounds = ["Glass", "Ping", "Submarine"].map(String::from);
    let voices = [
        (0, "af_heart"),
        (1, "bm_george"),
        (2, "am_adam"),
        (3, "ff_siwis"),
    ]
    .map(|(id, name)| stronghold::voice::tts::Voice {
        id,
        name: name.into(),
    });
    let cleanup = stronghold::worktrees::automatic::Run {
        at_ms: now_ms() - 40 * MINUTE,
        summary: "Auto-cleanup removed 2 merged worktrees (1.4 GB).".into(),
    };
    let endpoint = |source, transport, status: Status, tools, reason: Option<&str>| EndpointView {
        canonical_url: None,
        source,
        transport,
        status,
        reason: reason.map(str::to_owned),
        tools_count: tools,
        last_checked_ms: Some(now_ms() - 12_000),
        resource_metadata_hint: false,
        detail: if transport == Transport::Http {
            "https://tools.example.com/mcp".into()
        } else {
            "npx · 3 arguments hidden".into()
        },
        stderr_tail: String::new(),
    };
    let snapshot = Snapshot {
        loading: false,
        errors: vec![],
        servers: vec![
            ServerView {
                name: "ledger".into(),
                presence: vec![Source::Claude, Source::Codex],
                differs: false,
                endpoints: vec![
                    endpoint(
                        Source::Claude,
                        Transport::Http,
                        Status::Connected,
                        Some(24),
                        None,
                    ),
                    endpoint(
                        Source::Codex,
                        Transport::Http,
                        Status::Connected,
                        Some(24),
                        None,
                    ),
                ],
            },
            ServerView {
                name: "tracker".into(),
                presence: vec![Source::Claude],
                differs: false,
                endpoints: vec![endpoint(
                    Source::Claude,
                    Transport::Http,
                    Status::OAuthRequired,
                    None,
                    Some("HTTP 401"),
                )],
            },
            ServerView {
                name: "local-db".into(),
                presence: vec![Source::Claude, Source::Codex],
                differs: true,
                endpoints: vec![
                    endpoint(
                        Source::Claude,
                        Transport::Stdio,
                        Status::Failed,
                        None,
                        Some("connection refused"),
                    ),
                    endpoint(
                        Source::Codex,
                        Transport::Stdio,
                        Status::Connected,
                        Some(7),
                        None,
                    ),
                ],
            },
        ],
    };
    for section in Section::ALL {
        let slug = section.title().to_lowercase().replace(' ', "-");
        let mut pane = SettingsPane::load(Some(Path::new(SHOWN).join("settings.json")));
        // Reads no real MCP config and probes nothing; the snapshot below is what it shows.
        pane.mcp_servers = Runtime::new(ConfigPaths {
            claude: Path::new(SHOWN).join("no-claude.json"),
            codex: Path::new(SHOWN).join("no-codex.toml"),
        });
        pane.lorekeeper_last = Some(stronghold::schedule::Run {
            at_ms: now_ms() - 3 * 60 * MINUTE,
            summary: "Tended 12 entries: 9 still true, 2 updated, 1 retired (dry run).".into(),
        });
        pane.inspector_status = "Last pass 4 min ago · 8 dwarves inspected".into();
        pane.inspector_corrections = vec![
            json!({"id": "c1", "agent": {"label": "Dvalin Copperkey"},
                   "action": {"kind": "mark_done"}, "applied": true, "undone_at_ms": null,
                   "mode": "live", "evidence": "Merged to main 20 min ago; the card still said in review."}),
            json!({"id": "c2", "agent": {"label": "Tova Cinderhall"},
                   "action": {"kind": "nudge_report"}, "applied": false, "undone_at_ms": null,
                   "mode": "dry_run", "evidence": "Idle 2 h with an open PR and no report."}),
        ];
        pane.open_section(section);
        let cx = PaneContext {
            whip_status: &whip_status,
            now_ms: now_ms(),
            king: ui::settings::KingStatus {
                auto_mode: false,
                running_model: Some("claude-demo"),
                env_model: None,
            },
            general: &general,
            voice: VoiceStatus {
                voices: &voices,
                speech_model: ModelStatus::Installed("Loaded".into()),
                voice_model: ModelStatus::Missing,
                hotkey_error: None,
            },
            notify: ui::settings::NotifyStatus {
                native: true,
                last_failure: None,
                system_sounds: &sounds,
            },
            cleanup: worktrees::Status {
                last: Some(&cleanup),
                running: false,
                busy: false,
            },
        };
        shooter.still(&format!("settings-{slug}"), dark, [1000, 900], 0.8, |ui| {
            backdrop(ui);
            pane.mcp_servers.tick();
            pane.mcp_servers.snapshot = snapshot.clone();
            pane.show(ui.ctx(), &cx);
        });
    }
}

/// The Graveyard window at a dwarf with its eulogy.
fn graveyard(shooter: &Shooter, dark: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut plot = plot();
    plot.graves[1].entry.eulogy = EulogyState::Written;
    write_ghost(&root, &plot.graves[1]);
    let ghost = plot.graves[1].entry.ghost_id.clone();
    let shown = Arc::new(plot);
    let mut modal = GraveyardModal::new(
        Some(root.clone()),
        ActEnv {
            sources: Sources::under(&root).unwrap(),
            env: Arc::new(DemoEnv),
            spawn: None,
        },
    );
    modal.request(Some(ghost));
    // Gives the window's reader thread time to answer.
    shooter.still("graveyard", dark, [1100, 720], 1.5, |ui| {
        backdrop(ui);
        modal.show_modal(ui.ctx(), &shown);
    });
}

/// A Markdown report in the Files viewer.
fn file_viewer(shooter: &Shooter, dark: bool) {
    let ctx = context(dark);
    let mut viewer = ui::file_viewer::FileViewer::default();
    viewer.focused = true;
    std::fs::create_dir_all(SHOWN).unwrap();
    let path = format!("{SHOWN}/report.md");
    std::fs::write(&path, include_str!("../tests/fixtures/files/report.md")).unwrap();
    viewer.open(
        &ctx,
        stronghold::file_paths::Location::resolve(&path, None).unwrap(),
    );
    let mut capture = shooter.capture(&ctx, [900, 820]);
    capture.idle(2.0, |ui| {
        egui::CentralPanel::default().show(ui, |ui| viewer.show(ui));
    });
    shooter.save(&mut capture, "file-viewer", dark);
}

/// The Clan sidebar pane as the app lays it out: what needs Karl, repos with runs and loose
/// dwarves (one selected), the graveyard link and the whip log.
fn sidebar(shooter: &Shooter, dark: bool) {
    let snapshot = clan();
    let entries = reports();
    let asks = EnvoyAsks::default();
    let mut filter = Default::default();
    let mut cache = Default::default();
    let mut whip_log = ui::whip_log::WhipLog::default();
    let whip_status = Default::default();
    let now = now_ms();
    let none = BTreeSet::new();
    let needs = stronghold::attention::needs::collect(
        &stronghold::attention::needs::NeedsInputs {
            drafts: &[],
            hidden_drafts: &none,
            requests: &[],
            dismissed_requests: &none,
            reports: &entries,
            asks: &asks,
            snapshot: &snapshot,
            gates: Vec::new(),
        },
        now,
    );
    let selected = NodeId::terminal("flaky");
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::Frame::side_top_panel(ui.style()).show(ui, |ui| {
                ui::sidebar::sidebar_selected(
                    ui,
                    &snapshot,
                    &mut cache,
                    &mut filter,
                    Some(&selected),
                    Some(&needs),
                    |ui| {
                        let _ = ui.link("Graveyard (10)");
                        whip_log.section(ui, &whip_status, &snapshot, now);
                    },
                );
            });
        });
    };
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [360, 900]);
    capture.idle(1.0, &mut draw);
    shooter.save(&mut capture, "sidebar", dark);
    // The filters, behind the Repos header's funnel.
    capture.click(&ui::icons::FUNNEL.to_string(), &mut draw);
    capture.idle(0.4, &mut draw);
    shooter.save(&mut capture, "sidebar-filters", dark);
}

// ---- The graveyard -------------------------------------------------------------------------

const EULOGY: &str = "Here lies Thrarik Flintbrow, who was sent to mend the demo app's login \
page and stayed until it held. He traced a session bug through three layers of middleware, \
found a cookie set twice, and fixed it with one careful line. He wrote the tests first, as a \
good dwarf should, and argued with the linter until it agreed with him. His pull request \
merged on a quiet Thursday, and he handed the follow-up to his clan before he was closed. He \
left one question open: whether the old login route can go. His last words: \"Gates green, \
the door is mended.\"";

fn grave(n: usize, name: &str, age_ms: i64, ending: Ending) -> Grave {
    let repo = if n.is_multiple_of(3) {
        "docs-site"
    } else {
        "demo-app"
    };
    Grave {
        entry: IndexEntry {
            ghost_id: format!("claude:ghost-{n}"),
            name: Some(name.into()),
            label: format!("task-{n}"),
            repo: Some(repo.into()),
            branch: Some(format!("demo/task-{n}")),
            died_at_ms: now_ms() - age_ms,
            cause: match ending {
                Ending::Died(cause) => cause,
                _ => Cause::Finished,
            },
            agent: Agent::Claude,
            dir: format!("2026/11/2026-11-10-ghost-{n}"),
            soul_kept: true,
            soul_bytes: 150_000,
            pinned: false,
            eulogy: EulogyState::Written,
            summary: format!("Finished task {n} and handed it over."),
            node_id: format!("term:dead-{n}"),
            sessions: Vec::new(),
            forgotten: false,
        },
        ending,
        eulogy_line: Some(format!("Here lies {name}, who finished task {n}.")),
    }
}

/// Ten dead: the newest with its eulogy pending, two pinned.
fn plot() -> Plot {
    let names = [
        "Grimdok Coalbeard",
        "Thrarik Flintbrow",
        "Brombar Ironfoot",
        "Gorri Deephelm",
        "Kordal Anvilfist",
        "Hornar Stonebelly",
        "Dunmund Emberpick",
        "Ulfrik Gritshield",
        "Barek Alebrow",
        "Torgar Copperdelve",
    ];
    let endings = [
        Ending::Died(Cause::Finished),
        Ending::HandedOver,
        Ending::Died(Cause::Closed),
        Ending::Died(Cause::Vanished),
        Ending::Died(Cause::WorktreeRemoved),
    ];
    let mut graves: Vec<Grave> = names
        .iter()
        .enumerate()
        .map(|(i, name)| grave(i, name, 3 * 3_600_000 + i as i64 * DAY, endings[i % 5]))
        .collect();
    graves[0].entry.eulogy = EulogyState::Pending;
    graves[0].eulogy_line = None;
    graves[2].entry.pinned = true;
    graves[5].entry.pinned = true;
    Plot {
        graves,
        queued: Vec::new(),
    }
}

/// Writes the ghost's manifest, eulogy and index line for the window to read.
fn write_ghost(root: &Path, grave: &Grave) {
    let e = &grave.entry;
    let dir = root.join(&e.dir);
    std::fs::create_dir_all(&dir).unwrap();
    let born = jiff::Timestamp::from_millisecond(e.died_at_ms - 2 * DAY - 5 * 3_600_000).unwrap();
    let manifest = json!({
        "schema": 1, "ghost_id": e.ghost_id, "name": e.name, "label": e.label,
        "agent": "claude", "repo": e.repo,
        "worktree": {"path": "/tmp/ui-audit/demo-app/task-1", "branch": e.branch},
        "orca": {"node_id": e.node_id},
        "links": {"prs": ["https://example.com/demo-app/pull/42"], "beads": ["demo-12"],
                  "ledger_notes": ["Session cookie was set twice"]},
        "death": {"at_ms": e.died_at_ms, "cause": "finished",
                  "finish": {"outcome": "handed_over", "summary": "PR merged; follow-up handed to the clan."}},
        "kickoff": "You are Thrarik Flintbrow, a dwarf in the clan.\n\nMend the demo app's login page.",
        "sessions": [{"agent": "claude", "id": "s-1", "role": "main", "original_path": "/tmp/x",
                      "ghost_path": "soul/x.jsonl.gz", "bytes": 1, "sha256": "0", "modified_ms": 0,
                      "first_ts": born.to_string()}],
        "soul_kept": true, "soul_bytes": 150000, "eulogy": "written",
        "summary": e.summary, "buried_at_ms": e.died_at_ms, "captured_by": "example",
        "risings": [],
    });
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join(stronghold::graveyard::watch::EULOGY_FILE), EULOGY).unwrap();
    let mut line = serde_json::to_value(e).unwrap();
    line["eulogy"] = json!("written");
    std::fs::write(root.join("index.jsonl"), format!("{line}\n")).unwrap();
}

/// A summon's world where everything is settled.
struct DemoEnv;

impl Env for DemoEnv {
    fn repos(&self) -> Result<Vec<Repo>, String> {
        Ok(Vec::new())
    }
    fn who_works_in(&self, _path: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn pr_state(&self, _url: &str, _deadline: Instant) -> Option<String> {
        Some("MERGED".into())
    }
    fn bead_status(&self, _id: &str, _dir: &str, _deadline: Instant) -> Option<String> {
        Some("closed".into())
    }
    fn now_ms(&self) -> i64 {
        now_ms()
    }
}

// ---- The treasury -------------------------------------------------------------------------

/// The token-spend window over 28 synthetic days of two providers; also empty, with an
/// unpriced model, and while history is still being counted after an error.
fn treasury(shooter: &Shooter, dark: bool) {
    for (name, spend) in [
        ("treasury", spend_sample(false)),
        ("treasury-empty", stronghold::spend::Snapshot::default()),
        ("treasury-unpriced", spend_sample(true)),
        (
            "treasury-scanning",
            stronghold::spend::Snapshot {
                scanning: true,
                error: Some("Codex history: permission denied reading ~/.codex/sessions".into()),
                ..spend_sample(false)
            },
        ),
    ] {
        let spend = Arc::new(spend);
        let mut dashboard = ui::token_spend::Dashboard::default();
        shooter.still(name, dark, [660, 1100], 0.6, |ui| {
            backdrop(ui);
            dashboard.window(ui.ctx(), &mut true, &spend);
        });
    }
    // The breakdown below the fold: providers, models and dwarves.
    let spend = Arc::new(spend_sample(false));
    let mut dashboard = ui::token_spend::Dashboard::default();
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [660, 1100]);
    let mut draw = |ui: &mut egui::Ui| {
        backdrop(ui);
        dashboard.window(ui.ctx(), &mut true, &spend);
    };
    capture.idle(0.5, &mut draw);
    scroll_down(
        &mut capture,
        egui::pos2(330.0, 500.0),
        [660, 1100],
        &mut draw,
    );
    shooter.save(&mut capture, "treasury-breakdown", dark);
}

/// Rests the pointer at `at` and wheels the scroll area under it to its end.
fn scroll_down(
    capture: &mut headless::Capture,
    at: egui::Pos2,
    size: [u32; 2],
    draw: &mut impl FnMut(&mut egui::Ui),
) {
    capture.frame(
        headless::input(
            size,
            30.0,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -5000.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                },
            ],
        ),
        &mut *draw,
    );
    capture.idle(0.6, draw);
}

fn spend_sample(unpriced: bool) -> stronghold::spend::Snapshot {
    use stronghold::spend::{Day, ModelUsage, Snapshot};
    let mut spend = Snapshot::default();
    let today = stronghold::spend::today()
        .parse::<jiff::civil::Date>()
        .unwrap();
    for ago in 0..28_i64 {
        let date = today
            .checked_sub(jiff::Span::new().days(ago))
            .unwrap()
            .to_string();
        let mut day = Day::default();
        for (provider, model, name, factor) in [
            ("Claude", "claude-opus-4-6", "Stonecarver", 1),
            (
                "Codex",
                if unpriced { "unknown" } else { "gpt-6.1-sol" },
                "Ironkeeper",
                2,
            ),
        ] {
            let output = (40_000 + ((ago * 71_731 + factor * 29_417) % 220_000)) as u64;
            let tokens = stronghold::claude::TokenCounts {
                output,
                input: output * 2,
                cache_read: output * 47,
                cache_creation: output / 2,
            };
            day.tokens.input += tokens.input;
            day.tokens.output += tokens.output;
            day.tokens.cache_read += tokens.cache_read;
            day.tokens.cache_creation += tokens.cache_creation;
            day.providers.insert(provider.into(), tokens);
            day.models.insert(format!("{provider} / {model}"), tokens);
            let id = format!("{provider}:demo-session");
            day.agents.insert(id.clone(), tokens);
            day.agent_models.entry(id.clone()).or_default().insert(
                format!("{provider} / {model}"),
                ModelUsage {
                    tokens,
                    cache_write_1h: 0,
                },
            );
            spend.names.insert(id, name.into());
        }
        spend.days.insert(date, day);
    }
    spend.with_estimates()
}

// ---- Worktrees -----------------------------------------------------------------------------

/// The worktree cleanup side panel at its review stage (wide, narrow, with Keep open), and the
/// top bar's census popup.
fn worktrees(shooter: &Shooter, dark: bool) {
    use stronghold::ui::worktrees::WorktreePanel;
    let listed = worktree_list();
    for (name, size, click) in [
        ("worktrees", [1000, 680], None),
        (
            "worktrees-census",
            [1000, 680],
            Some(format!("{} worktrees", listed.len() - 1)),
        ),
        ("worktrees-keep", [1000, 680], Some("KEEP".to_owned())),
        // At 430 pt or less the panel sits at its 260 pt minimum.
        ("worktrees-narrow", [430, 680], None),
    ] {
        let ctx = context(dark);
        let mut panel = WorktreePanel::new(&ctx);
        panel.show_plan(cleanup_plan());
        let mut capture = shooter.capture(&ctx, size);
        let mut draw = |ui: &mut egui::Ui| {
            egui::Panel::top("audit_top_bar").show(ui, |ui| panel.top_bar(ui, &listed));
            panel.show(ui);
            egui::CentralPanel::default().show(ui, |_| {});
        };
        capture.idle(0.5, &mut draw);
        if let Some(label) = click {
            capture.click(&label, &mut draw);
            capture.idle(0.4, &mut draw);
        }
        if name == "worktrees-keep" {
            scroll_down(&mut capture, egui::pos2(800.0, 400.0), size, &mut draw);
        }
        shooter.save(&mut capture, name, dark);
    }
}

/// Orca's worktree list: the main checkout and three linked worktrees in two repos.
fn worktree_list() -> Vec<stronghold::orca::spawn::Worktree> {
    let card = |repo: &str, name: &str, main: bool| {
        serde_json::from_value::<stronghold::orca::spawn::Worktree>(json!({
            "id": format!("{repo}::/tmp/ui-audit/{repo}/{name}"),
            "repoId": repo,
            "path": format!("/tmp/ui-audit/orca/workspaces/{repo}/{name}"),
            "branch": format!("refs/heads/karl/{name}"),
            "isMainWorktree": main,
        }))
        .expect("worktree fixture")
    };
    vec![
        card("stronghold", "main", true),
        card("stronghold", "farm-view", false),
        card("stronghold", "graph-trackpad-pan", false),
        card("web", "recs-pool-dedupe", false),
    ]
}

fn plan_entry(
    repo: &str,
    name: &str,
    bytes: Option<u64>,
    remove: bool,
    reason: &str,
) -> stronghold::worktrees::PlanEntry {
    use stronghold::worktrees::{BuildDir, PlanEntry, Verdict};
    PlanEntry {
        unlisted: false,
        wrap_up: Default::default(),
        id: format!("{repo}::{name}"),
        name: name.into(),
        repo: repo.into(),
        path: format!("~/orca/workspaces/{repo}/{name}"),
        branch: Some(format!("karl/{name}")),
        bytes,
        build: bytes
            .filter(|_| !remove)
            .map(|b| {
                vec![
                    BuildDir {
                        path: "target".into(),
                        bytes: b * 3 / 5,
                    },
                    BuildDir {
                        path: ".venv".into(),
                        bytes: b / 5,
                    },
                ]
            })
            .unwrap_or_default(),
        verdict: Verdict {
            remove,
            reasons: vec![reason.into()],
            ..Verdict::default()
        },
    }
}

/// Six worktrees to clear, three kept and one folder git doesn't know.
fn cleanup_plan() -> stronghold::worktrees::Plan {
    const GB: u64 = 1024 * 1024 * 1024;
    stronghold::worktrees::Plan {
        entries: vec![
            plan_entry(
                "stronghold",
                "farm-view",
                Some(12 * GB),
                true,
                "everything is in origin/main",
            ),
            plan_entry(
                "stronghold",
                "graph-trackpad-pan",
                Some(6 * GB),
                true,
                "merged into main",
            ),
            plan_entry(
                "web",
                "recs-pool-dedupe",
                Some(5 * GB),
                true,
                "PR #135 merged; HEAD is on origin/karl/recs-pool-dedupe",
            ),
            plan_entry(
                "shop",
                "docs-recs-custom-css",
                Some(GB / 3),
                true,
                "PR #8291 closed; HEAD is on origin/karl/docs-recs-custom-css",
            ),
            plan_entry(
                "web",
                "rperf",
                Some(4 * GB),
                true,
                "HEAD is in merged PR #150's head",
            ),
            plan_entry(
                "web",
                "serving-field",
                Some(GB * 12 / 5),
                true,
                "PR #137 closed; HEAD is on origin/karl/live-static-baseline",
            ),
            plan_entry(
                "web",
                "demo-check-store",
                Some(3 * GB),
                false,
                "untracked files need a decision: demo-check/ (139 MB)",
            ),
            plan_entry(
                "shop",
                "live-cart",
                None,
                false,
                "live terminal: live-cart; PR #8118 is open",
            ),
            plan_entry(
                "api",
                "median-per-pricelist",
                Some(2 * GB),
                false,
                "1 uncommitted change (?? MEDIAN-PRICELIST-REPORT.md)",
            ),
        ],
        orphans: vec!["~/orca/workspaces/platform/upload-flow-fix".into()],
        evaluated_at_ms: 0,
    }
}

/// Orca's worktree card in a dwarf's details (full) and in its hover card (compact), plus a
/// card with only Orca's defaults.
fn worktree_card(shooter: &Shooter, dark: bool) {
    let mut card = stronghold::orca::spawn::parse_worktree_list(include_bytes!(
        "../tests/fixtures/orca/worktree_cards.json"
    ))
    .unwrap()
    .worktrees
    .remove(0);
    card.linked_pr = Some(json!({
        "number": 42,
        "state": "open",
        "url": "https://github.com/acme/api/pull/42"
    }));
    card.linear_issue_details = stronghold::orca::cards::parse_linear_issue(include_bytes!(
        "../tests/fixtures/orca/linear_issue.json"
    ))
    .unwrap();
    let mut bare = card.clone();
    bare.comment = None;
    bare.workspace_status = Some("in-progress".into());
    bare.linked_pr = None;
    bare.linked_linear_issue = None;
    bare.linear_issue_details = None;
    shooter.still("worktree-card", dark, [760, 300], 0.3, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.columns(3, |columns| {
                ui::worktree_card::show(&mut columns[0], &card, false);
                ui::worktree_card::show(&mut columns[1], &card, true);
                ui::worktree_card::show(&mut columns[2], &bare, false);
            });
        });
    });
}
