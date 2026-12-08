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
        chat::{ChatPanelState, ChatView, TranscriptView, chat_ui, node_names},
        clan_view::ClanView,
        farm::FarmView,
        graveyard::{ActEnv, GraveyardModal},
        settings::{GeneralInfo, PaneContext, Section, SettingsPane},
        terminal::{InputPanelState, PanelInput},
    },
};

/// Fixed scratch paths for synthetic fixtures; never the real clan's files.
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
    ("details", details),
    ("notifications", notifications),
    ("search", search),
    ("settings", settings),
    ("graveyard", graveyard),
    ("file-viewer", file_viewer),
    ("sidebar", sidebar),
    ("dialogs", dialogs),
    ("panels", panels),
    ("treasury", treasury),
    ("worktrees", worktrees),
    ("worktree-card", worktree_card),
    ("shell", shell),
    ("top-bar", top_bar),
    ("status-bar", status_bar),
    ("whip-log", whip_log),
    ("reviews", reviews),
    ("chronicle", chronicle),
    ("icon-text", icon_text),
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
                let direction = ui::tokens::Direction::ALL
                    .into_iter()
                    .find(|d| Some(d.slug()) == std::env::var("UI_AUDIT_PALETTE").ok().as_deref())
                    .unwrap_or_default();
                if direction.dark(dark) != dark {
                    continue;
                }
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
    // UI_AUDIT_PALETTE selects any Direction slug, including fixed light/dark themes.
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
    let snapshot = clan();
    let names = node_names(Some(&snapshot));
    // The pane, and the whole conversation from its first message.
    for (name, size) in [("king-chat", [560, 820]), ("king-chat-full", [560, 1400])] {
        let mut state = ChatPanelState::default();
        let ctx = context(dark);
        let mut capture = shooter.capture(&ctx, size);
        let mut draw = |ui: &mut egui::Ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                chat_ui(
                    ui,
                    &mut state,
                    ChatView {
                        transcript: &transcript,
                        state: &SessionState::Ready,
                        node_labels: &[],
                        node_name: &names,
                        auto_mode: false,
                        speak_replies: false,
                    },
                );
            });
        };
        capture.idle(0.5, &mut draw);
        capture.click("get_agent", &mut draw);
        capture.idle(1.0, &mut draw);
        shooter.save(&mut capture, name, dark);
    }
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
    t.context_tokens = Some(84_000);
    t.context_window = Some(200_000);
    t.cost_usd = 3.18;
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
    panel.open();
    let restores = Default::default();
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [640, 720]);
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |_| {});
        panel.show(ui.ctx(), &entries, &asks, &restores, &snapshot, None);
    };
    capture.idle(0.9, &mut draw);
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
    capture.click("FYI", &mut draw);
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
        let n = dvalin(prompting, state);
        let mut view = TranscriptView::new("fixture.jsonl".into());
        view.loaded = true;
        view.transcript.items = items;
        let clan = clan();
        let names = ui::chat::node_names(Some(&clan));
        for (shot, collapsed) in [(name.to_owned(), true), (format!("{name}-expanded"), false)] {
            let mut input = InputPanelState::default();
            input.summary_collapsed = collapsed;
            shooter.still(&shot, dark, [560, 820], 1.2, |ui| {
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
                            names: &names,
                        },
                        100,
                    );
                    assert!(response.requests.is_empty(), "capture never sends input");
                });
            });
        }
    }
}

/// The dwarf the pane captures show: at a prompt (status only) or working (status and mission).
fn dvalin(prompting: bool, state: NodeState) -> Node {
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
    n.mission = (!prompting).then(|| Mission {
        text: "Rounds tax per order instead of per line in the checkout API.".into(),
        updated_at_ms: 100 - 40 * MINUTE,
    });
    n
}

/// The Details column for a working dwarf with a mission and a status, collapsed and expanded.
fn details(shooter: &Shooter, dark: bool) {
    let n = dvalin(false, NodeState::Working);
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [340, 520]);
    let mut draw = |ui: &mut egui::Ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui::terminal::details_panel(ui, &n, None, None, None, 100, &[]);
        });
    };
    capture.idle(0.6, &mut draw);
    shooter.save(&mut capture, "details", dark);
    capture.click(
        "Rounding per order is in; running the tax tests.",
        &mut draw,
    );
    capture.idle(0.4, &mut draw);
    shooter.save(&mut capture, "details-expanded", dark);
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
    let direction = ui::tokens::direction(&context(dark));
    let settings_path = Path::new(SHOWN)
        .join(direction.slug())
        .join("settings.json");
    let settings = stronghold::whip::settings::Settings {
        interface_palette: direction,
        ..Default::default()
    };
    settings.save_to(&settings_path).unwrap();
    for section in Section::ALL {
        let slug = section.title().to_lowercase().replace(' ', "-");
        let mut pane = SettingsPane::load(Some(settings_path.clone()));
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
                speech_note: None,
                voice_model: ModelStatus::Missing,
                hotkey_error: None,
            },
            replies: ui::settings::ReplyStatus {
                models: vec!["Qwen3-4B-Instruct-2507-Q4_K_M.gguf".into()],
                model: ModelStatus::Missing,
                to_download: 2_514_170_721,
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
        let ctx = context(dark);
        let mut capture = shooter.capture(&ctx, [1000, 900]);
        let mut draw = |ui: &mut egui::Ui| {
            backdrop(ui);
            pane.mcp_servers.tick();
            pane.mcp_servers.snapshot = snapshot.clone();
            pane.show(ui.ctx(), &cx);
        };
        capture.idle(0.8, &mut draw);
        shooter.save(&mut capture, &format!("settings-{slug}"), dark);
        if section == Section::General {
            capture.click(direction.name(), &mut draw);
            capture.idle(0.2, &mut draw);
            shooter.save(&mut capture, "settings-theme-picker", dark);
        }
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

// ---- The shell -----------------------------------------------------------------------------

/// The whole window: the one-row top bar, the dock in its default arrangement drawn with the
/// real tab style, and the status bar. Clan, Hold and King are the real panes on the clan above.
/// Three dwarves waiting on Karl, for the needs-you pill.
fn shell_needs() -> stronghold::attention::needs::NeedsSummary {
    use stronghold::attention::needs::{Group, NeedsItem, NeedsKind, NeedsSummary, NeedsTarget};
    let need = |key: &str, kind, title: &str, who: &str| NeedsItem {
        key: key.into(),
        group: Group::Dwarf,
        kind,
        title: title.into(),
        subtitle: who.into(),
        since_ms: Some(now_ms() - 4 * MINUTE),
        urgent: false,
        target: NeedsTarget::Node(NodeId::terminal(key)),
    };
    NeedsSummary {
        items: vec![
            need(
                "w-tax",
                NeedsKind::Question,
                "Tax rounding: line or order?",
                "Dvalin Copperkey",
            ),
            need(
                "w-ci",
                NeedsKind::Blocked,
                "Needs the CI logs bucket",
                "Nori Testmarrow",
            ),
            need(
                "w-docs",
                NeedsKind::Todo,
                "Log in to the docs host",
                "Orrin Pageforge",
            ),
        ],
        urgent: 0,
    }
}

/// Both quota meters (Codex warning), two unread notifications, history to go back to.
fn shell_bar() -> ui::top_bar::TopBar {
    use stronghold::ui::top_bar::{Bell, Meter, TopBar};
    let meter = |name: &str, percent, severity| Meter {
        name: name.into(),
        percent,
        severity,
        hover: format!("{name}: {percent}% used"),
    };
    TopBar {
        can_back: true,
        meters: vec![
            meter("Claude", 18.0, stronghold::quota::Severity::Normal),
            meter("Codex", 85.0, stronghold::quota::Severity::Warn),
        ],
        bell: Bell {
            unread: 2,
            tone: Some(ui::tokens::Tone::Warning),
            ..Bell::default()
        },
        ..TopBar::default()
    }
}

/// The away pill's label for [`away_bar`].
const SHELL_AWAY: &str = "Away · 3 merged · 2 new reports · 1 question";

/// [`shell_bar`] after an afternoon away: merges, reports and a question, and history that
/// failed to load.
fn away_bar() -> ui::top_bar::TopBar {
    ui::top_bar::TopBar {
        away: Some(ui::chronicle::AwayPill {
            summary: ui::chronicle::Summary {
                merged: 3,
                reports: 2,
                questions: 1,
                ..Default::default()
            },
            since: "since 14:20".into(),
            error: Some("history.jsonl: permission denied".into()),
        }),
        ..shell_bar()
    }
}

/// A warning-toned update and health, as the shell shows them.
fn shell_status() -> ui::status_bar::StatusBar {
    use stronghold::ui::{
        status_bar::{StatusBar, WhipMode},
        tokens::Tone,
    };
    StatusBar {
        working: 6,
        idle: 4,
        updated: Some(("Updated 5s ago".into(), Tone::Neutral)),
        worktrees: Some("55 worktrees · 101 GB".into()),
        whip: WhipMode::DryRun,
        health: Some((2, Tone::Warning)),
        update: Some("1 merge not installed".into()),
        ..StatusBar::default()
    }
}

/// The status bar alone at the widths it folds through, with reviews and closes too, and at
/// 390 with its `···` menu open.
fn status_bar(shooter: &Shooter, dark: bool) {
    let status = ui::status_bar::StatusBar {
        review: Some((2, 1)),
        closed: Some((3, false)),
        ..shell_status()
    };
    let mut draw = |ui: &mut egui::Ui| {
        backdrop(ui);
        ui::status_bar::panel().show(ui, |ui| {
            ui::status_bar::status_bar(ui, &status, &mut |ui, menu| {
                ui.label(format!("{menu:?}…"));
            });
        });
    };
    for width in [390, 640, 900, 1440] {
        let ctx = context(dark);
        let height = if width == 390 { 260 } else { 60 };
        let mut capture = shooter.capture(&ctx, [width, height]);
        capture.idle(0.3, &mut draw);
        shooter.save(&mut capture, &format!("status-bar-{width}"), dark);
        if width == 390 {
            capture.click(&ui::icons::DOTS.to_string(), &mut draw);
            capture.idle(0.3, &mut draw);
            shooter.save(&mut capture, "status-bar-390-menu", dark);
        }
    }
}

/// The top bar alone at the widths it folds through, and at 390 with its `···` menu open; then
/// with the away pill, at 390 folded into the `···` with the menu and the popover open.
fn top_bar(shooter: &Shooter, dark: bool) {
    let needs = shell_needs();
    let bar = shell_bar();
    let away = away_bar();
    for (prefix, bar) in [("top-bar", &bar), ("top-bar-away", &away)] {
        let mut draw = |ui: &mut egui::Ui| {
            backdrop(ui);
            ui::top_bar::panel().show(ui, |ui| ui::top_bar::top_bar(ui, bar, &needs));
        };
        for width in [390, 640, 900, 1440] {
            let ctx = context(dark);
            let height = if width == 390 { 400 } else { 120 };
            let mut capture = shooter.capture(&ctx, [width, height]);
            capture.idle(0.3, &mut draw);
            shooter.save(&mut capture, &format!("{prefix}-{width}"), dark);
            if width == 390 {
                capture.click(&ui::icons::DOTS.to_string(), &mut draw);
                capture.idle(0.3, &mut draw);
                shooter.save(&mut capture, &format!("{prefix}-390-menu"), dark);
                if bar.away.is_some() {
                    capture.click("While you were away…", &mut draw);
                    capture.idle(0.3, &mut draw);
                    shooter.save(&mut capture, &format!("{prefix}-390-popover"), dark);
                }
            }
        }
    }
}

fn shell(shooter: &Shooter, dark: bool) {
    use stronghold::attention::needs::NeedsSummary;
    use stronghold::ui::dock::{Pane, TabChrome};

    struct Viewer<'a> {
        farm: &'a mut FarmView,
        clan: &'a mut ClanView,
        snapshot: &'a ClanSnapshot,
        needs: &'a NeedsSummary,
        filter: &'a mut ui::sidebar::ClanFilter,
        cache: &'a mut ui::sidebar::SidebarCache,
        transcript: &'a Transcript,
        chat: &'a mut ChatPanelState,
        chrome: TabChrome,
        tab_rects: Vec<(Pane, egui::Rect)>,
    }

    impl egui_dock::TabViewer for Viewer<'_> {
        type Tab = Pane;
        fn id(&mut self, tab: &mut Pane) -> egui::Id {
            egui::Id::new(("pane", *tab))
        }
        fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
            match tab {
                Pane::Sidebar => "Clan",
                Pane::Farm => "Hold",
                Pane::Conversation => "King",
                Pane::Details => "Details",
                Pane::Reviews => "Reviews",
                Pane::Chronicle => "Chronicle",
                Pane::Envoy => "Envoy",
                _ => "Other",
            }
            .into()
        }
        fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Pane) {
            match tab {
                Pane::Farm => {
                    self.farm.show(ui, self.snapshot, self.clan);
                }
                Pane::Sidebar => {
                    ui::sidebar::sidebar_selected(
                        ui,
                        self.snapshot,
                        self.cache,
                        self.filter,
                        None,
                        Some(self.needs),
                        |_| {},
                    );
                }
                Pane::Conversation => {
                    chat_ui(
                        ui,
                        self.chat,
                        ChatView {
                            transcript: self.transcript,
                            state: &SessionState::Ready,
                            node_labels: &[],
                            node_name: &|id: &NodeId| {
                                (id.as_str() == "term:w-tax").then(|| "Dvalin Copperkey".into())
                            },
                            auto_mode: false,
                            speak_replies: false,
                        },
                    );
                }
                _ => {
                    ui.weak("Select a node to see its details.");
                }
            }
        }
        fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
            let closeable = self.is_closeable(tab);
            self.chrome.on_tab(*tab, response, closeable);
            self.tab_rects.push((*tab, response.rect));
        }
        fn is_closeable(&self, tab: &Pane) -> bool {
            matches!(tab, Pane::Conversation | Pane::Reviews | Pane::Chronicle)
        }
        fn scroll_bars(&self, _: &Pane) -> [bool; 2] {
            [false, false]
        }
    }

    let snapshot = clan();
    let entries = reports();
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_attention(&entries);
    let mut clan_view = ClanView::new();
    clan_view.sync(&snapshot);
    let transcript = king_transcript();
    // Docked: the King's tab strip carries its state, New chat and menu, as the app does.
    let mut chat = ChatPanelState {
        docked: true,
        ..ChatPanelState::default()
    };
    let mut filter = Default::default();
    let mut cache = Default::default();
    let mut dock = ui::dock::default_dock();
    let needs = shell_needs();
    let bar = shell_bar();
    let status = shell_status();
    let mut draw = |ui: &mut egui::Ui, bar: &ui::top_bar::TopBar| {
        ui::top_bar::panel().show(ui, |ui| ui::top_bar::top_bar(ui, bar, &needs));
        ui::status_bar::panel().show(ui, |ui| {
            ui::status_bar::status_bar(ui, &status, &mut |_, _| {});
        });
        let style = ui::dock::style(ui);
        let mut viewer = Viewer {
            farm: &mut farm,
            clan: &mut clan_view,
            snapshot: &snapshot,
            needs: &needs,
            filter: &mut filter,
            cache: &mut cache,
            transcript: &transcript,
            chat: &mut chat,
            chrome: TabChrome::default(),
            tab_rects: Vec::new(),
        };
        ui::dock::area(&mut dock, style.clone()).show_inside(ui, &mut viewer);
        let chrome = std::mem::take(&mut viewer.chrome).show(ui, &dock, &style);
        let king = dock
            .iter_leaves()
            .find(|(_, leaf)| leaf.tabs.contains(&Pane::Conversation))
            .map(|(_, leaf)| leaf.tabs.clone())
            .unwrap_or_default();
        for (pane, button) in &chrome.menus {
            if *pane == Pane::Conversation {
                let Some(tabs_right) = viewer
                    .tab_rects
                    .iter()
                    .filter(|(tab, _)| king.contains(tab))
                    .map(|(_, rect)| rect.right())
                    .reduce(f32::max)
                else {
                    continue;
                };
                let area = egui::Rect::from_min_max(
                    egui::pos2(tabs_right + 12.0, button.rect.top()),
                    egui::pos2(button.rect.left() - 4.0, button.rect.bottom()),
                );
                ui::chat::king_strip(ui, area, &SessionState::Ready, false, Some("claude-demo"));
            }
        }
    };
    shooter.still("shell", dark, [1728, 1080], 1.2, |ui| draw(ui, &bar));
    let away = away_bar();
    let ctx = context(dark);
    let mut capture = shooter.capture(&ctx, [1728, 1080]);
    let mut draw_away = |ui: &mut egui::Ui| draw(ui, &away);
    capture.idle(1.2, &mut draw_away);
    shooter.save(&mut capture, "shell-away", dark);
    capture.click(SHELL_AWAY, &mut draw_away);
    capture.idle(0.3, &mut draw_away);
    shooter.save(&mut capture, "shell-away-open", dark);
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

/// The dialogs and windows: spawn, close, keyboard shortcuts, automations and wrap-up.
fn dialogs(shooter: &Shooter, dark: bool) {
    use stronghold::orca::automations::{
        AutomationSnapshot, parse_automations_list, parse_automations_runs,
    };
    use stronghold::spawn::{Catalog, ModeName};
    use stronghold::ui::spawn::{SpawnClan, SpawnDialog};
    let snapshot = clan();
    let terminals: Vec<stronghold::orca::Terminal> = snapshot
        .nodes
        .iter()
        .filter_map(|n| {
            Some(stronghold::orca::Terminal {
                handle: n.terminal_handle.clone()?,
                title: Some(n.label.clone()),
                connected: true,
                worktree_id: Some("wt".into()),
                tab_id: Some(format!("tab-{}", n.label)),
                ..Default::default()
            })
        })
        .collect();

    let mut spawn = SpawnDialog::default();
    spawn.open(None);
    spawn.set_catalog(Catalog {
        repos: vec![stronghold::orca::spawn::Repo {
            id: "api-server".into(),
            path: "/tmp/ui-audit/api-server".into(),
            ..Default::default()
        }],
        worktrees: vec![],
    });
    spawn.form.mode = ModeName::NewWorktree;
    spawn.form.repo_id = Some("api-server".into());
    spawn.form.name = "checkout-tax".into();
    spawn.form.prompt = "Round tax per order in the checkout API; keep the line totals.".into();
    let dwarves = stronghold::spawn::DwarfSettings::default();
    shooter.still("dialog-spawn", dark, [1000, 860], 0.8, |ui| {
        backdrop(ui);
        spawn.show(ui.ctx(), &SpawnClan::default(), &dwarves);
    });

    let mut close = ui::close::CloseDialog::default();
    let target = snapshot
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Worker)
        .map(|n| n.id.clone())
        .expect("a worker");
    close.request(ui::close::CloseRequest::Nodes(vec![target]));
    let hidden = BTreeSet::new();
    shooter.still("dialog-close", dark, [900, 700], 0.6, |ui| {
        backdrop(ui);
        close.show(ui.ctx(), Some(&snapshot), &terminals, &hidden, None);
    });

    let bindings = ui::keys::bindings::Bindings::default();
    shooter.still("dialog-keyboard", dark, [900, 760], 0.6, |ui| {
        backdrop(ui);
        let mut open = true;
        ui::keys::help_window(ui.ctx(), &mut open, &bindings, "shift+super+KeyE");
    });

    let mut automations = ui::automations::AutomationsPanel::default();
    automations.open = true;
    automations.snapshot = AutomationSnapshot {
        list: parse_automations_list(include_bytes!(
            "../tests/fixtures/orca/automations_list.json"
        ))
        .unwrap(),
        runs: parse_automations_runs(include_bytes!(
            "../tests/fixtures/orca/automations_runs.json"
        ))
        .unwrap(),
    };
    automations.snapshot.list.automations[0].name = "Daily repository review".into();
    shooter.still("dialog-automations", dark, [900, 700], 0.6, |ui| {
        backdrop(ui);
        automations.show(ui.ctx(), &terminals);
    });

    use stronghold::wrap_up::{Plan, Row, Step};
    let row = |label: &str, step: Step, warnings: &[&str], refused: Option<&str>| Row {
        node_id: NodeId::terminal(label),
        report_id: format!("r-{label}"),
        label: label.into(),
        step,
        warnings: warnings.iter().map(|w| (*w).to_owned()).collect(),
        refused: refused.map(str::to_owned),
        cleanup: (refused.is_none()).then(|| format!("/tmp/ui-audit/{label}")),
        cleanup_note: "Merged into main; the cleanup planner approves removing it.".into(),
    };
    let plan = Plan {
        rows: vec![
            row("Dvalin Copperkey", Step::Tell("w-tax".into()), &[], None),
            row(
                "Old terminal",
                Step::Close("w-old".into()),
                &["Uncommitted work: M src/menu.rs"],
                None,
            ),
            row(
                "Brokk Ironvein",
                Step::None,
                &[],
                Some("an open PR is waiting for review"),
            ),
        ],
    };
    shooter.still("dialog-wrap-up", dark, [900, 760], 0.6, |ui| {
        backdrop(ui);
        egui::Window::new("Wrap up")
            .title_bar(false)
            .frame(ui::kit::window_frame(ui.ctx()))
            .collapsible(false)
            .default_width(620.0)
            .show(ui.ctx(), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui::kit::dialog_header(ui, "Wrap up", None);
                ui::wrap_up::plan(ui, &plan)
            });
    });
}

/// The smaller panels and menus: broadcast, decisions, Linear issues, health and update.
fn panels(shooter: &Shooter, dark: bool) {
    use stronghold::clan::ClanData;
    use stronghold::health::{Check, HealthReport, Level};
    let snapshot = clan();
    let gate = stronghold::orca::gates::parse_gate_list(include_bytes!(
        "../tests/fixtures/orca/gate_list.json"
    ))
    .expect("gate fixture")
    .remove(0);
    let mut data = ClanData::default();
    data.runs.push(stronghold::orca::Run {
        id: gate.run_id.clone(),
        coordinator_handle: Some("coord".into()),
        ..Default::default()
    });
    data.terminals.push(stronghold::orca::Terminal {
        handle: "coord".into(),
        connected: true,
        ..Default::default()
    });
    data.gates.insert(gate.run_id.clone(), vec![gate]);
    let cache = stronghold::linear::Cache {
        fetched_at_ms: Some(now_ms() - 3 * MINUTE),
        issues: issues(),
    };
    let report = HealthReport {
        level: Level::Warn,
        checked_at_ms: Some(now_ms() - 2 * MINUTE),
        window_commit: "4f2c9e1".into(),
        checks: [
            ("Orca CLI", Level::Ok, "orca 1.4.2 on PATH", None),
            (
                "GitHub CLI",
                Level::Warn,
                "token expires in 3 days",
                Some("run gh auth refresh"),
            ),
            ("Whip", Level::Off, "off in Settings", None),
        ]
        .into_iter()
        .map(|(name, level, detail, fix)| Check {
            key: name.to_lowercase(),
            name: name.into(),
            level,
            detail: detail.into(),
            fix: fix.map(Into::into),
        })
        .collect(),
    };
    let update = stronghold::update::Snapshot {
        installed_binary: "/Applications/Stronghold.app/Contents/MacOS/stronghold".into(),
        installed_commit: Some("4f2c9e1".into()),
        main_checkout: Some("/tmp/ui-audit/stronghold".into()),
        merges: vec![
            "Merge design slice 3: one-row top bar".into(),
            "Merge Settings on the kit".into(),
        ],
        commits_behind: 2,
        ..Default::default()
    };
    let mut composer = ui::broadcast::BroadcastComposer::new();
    let mut gates = ui::gates::GatePanel::default();
    let mut linear = ui::linear::LinearPane::default();
    linear.select("DEMO-97".into());
    shooter.still("panels", dark, [1440, 1000], 0.6, |ui| {
        let t = ui::tokens::of(ui);
        egui::Frame::new()
            .fill(t.p.canvas)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.columns(3, |cols| {
                    let pane = |ui: &mut egui::Ui, f: &mut dyn FnMut(&mut egui::Ui)| {
                        egui::Frame::new()
                            .fill(t.p.panel)
                            .stroke(egui::Stroke::new(1.0, t.p.border_subtle))
                            .corner_radius(ui::tokens::radius::LG)
                            .inner_margin(16)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                f(ui);
                            });
                        ui.add_space(12.0);
                    };
                    pane(&mut cols[0], &mut |ui| {
                        composer.ui(ui, Some(&snapshot), || unreachable!("never sends"));
                    });
                    pane(&mut cols[0], &mut |ui| {
                        gates.show(ui, &data, None);
                    });
                    pane(&mut cols[1], &mut |ui| {
                        ui.set_max_height(900.0);
                        linear.show(ui, &cache, None, now_ms());
                    });
                    ui::kit::popover_frame(cols[2].ctx()).show(&mut cols[2], |ui| {
                        ui::health::menu(ui, &report, now_ms());
                    });
                    cols[2].add_space(12.0);
                    ui::kit::popover_frame(cols[2].ctx()).show(&mut cols[2], |ui| {
                        let mut action = None;
                        ui::update::details(ui, &update, false, "", None, &mut action);
                    });
                });
            });
    });
}

// ---- The treasury -------------------------------------------------------------------------

/// The token-spend window over 28 synthetic days of two providers; also empty, with an
/// unpriced model, and while history is still being counted after an error.
fn treasury(shooter: &Shooter, dark: bool) {
    let scanning = stronghold::spend::Snapshot {
        scanning: true,
        error: Some("Codex history: permission denied reading ~/.codex/sessions".into()),
        ..spend_sample(false)
    };
    // The breakdown (providers, models, dwarves) is below the fold: scrolled from "TODAY".
    for (name, spend, scroll) in [
        ("treasury", spend_sample(false), None),
        (
            "treasury-empty",
            stronghold::spend::Snapshot::default(),
            None,
        ),
        ("treasury-unpriced", spend_sample(true), None),
        ("treasury-scanning", scanning, None),
        ("treasury-breakdown", spend_sample(false), Some("TODAY")),
    ] {
        let spend = Arc::new(spend);
        let mut dashboard = ui::token_spend::Dashboard::default();
        let ctx = context(dark);
        let mut capture = shooter.capture(&ctx, [660, 1100]);
        let mut draw = |ui: &mut egui::Ui| {
            backdrop(ui);
            dashboard.window(ui.ctx(), &mut true, &spend);
        };
        capture.idle(0.6, &mut draw);
        if let Some(label) = scroll {
            scroll_down(&mut capture, label, [660, 1100], &mut draw);
        }
        shooter.save(&mut capture, name, dark);
    }
}

/// Rests the pointer on the text `label` and wheels the scroll area under it to its end.
fn scroll_down(
    capture: &mut headless::Capture,
    label: &str,
    size: [u32; 2],
    draw: &mut impl FnMut(&mut egui::Ui),
) {
    let at = capture
        .find(label, &mut *draw)
        .unwrap_or_else(|| panic!("no {label} to scroll from"));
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
    let menu = format!("{} worktrees", listed.len() - 1);
    for (name, size, click, scroll) in [
        ("worktrees", [1000, 680], None, false),
        ("worktrees-census", [1000, 680], Some(menu.as_str()), false),
        ("worktrees-keep", [1000, 680], Some("KEEP"), true),
        // At 430 pt or less the panel sits at its 260 pt minimum.
        ("worktrees-narrow", [430, 680], None, false),
    ] {
        let ctx = context(dark);
        let mut panel = WorktreePanel::new(&ctx);
        panel.show_plan(cleanup_plan());
        let mut capture = shooter.capture(&ctx, size);
        let mut draw = |ui: &mut egui::Ui| {
            // Stands in for the status bar, which opens the same menu.
            egui::Panel::top("audit_top_bar").show(ui, |ui| {
                ui.menu_button(panel.summary(&listed), |ui| panel.menu(ui, &listed));
            });
            panel.show(ui);
            egui::CentralPanel::default().show(ui, |_| {});
        };
        capture.idle(0.5, &mut draw);
        if let Some(label) = click {
            capture.click(label, &mut draw);
            capture.idle(0.4, &mut draw);
        }
        if scroll {
            scroll_down(&mut capture, "CLEAR", size, &mut draw);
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

// ---- Panels: whip log, Review Bench, Chronicle ----------------------------------------------

/// The sidebar's whip log with a few decisions.
fn whip_log(shooter: &Shooter, dark: bool) {
    use stronghold::whip::{WhipLogEntry, WhipLogItem, WhipStatus};
    let snapshot = clan();
    let now = now_ms();
    let mut log = ui::whip_log::WhipLog::default();
    log.extend(
        [
            (
                "nudge #1 via bus to dispatch:d1",
                "worker term_w-tax task t1",
                "Stronghold: no progress for 14 min",
                true,
                "dry-run",
                false,
                40,
            ),
            (
                "escalate via King to term:flaky",
                "terminal term_flaky",
                "Stalled 32 min after two nudges",
                false,
                "failed: bus closed",
                false,
                12,
            ),
            (
                "nudge #1 via keys to term:guides",
                "terminal term_guides",
                "Waiting on input",
                false,
                "sent",
                true,
                3,
            ),
        ]
        .into_iter()
        .enumerate()
        .map(
            |(i, (action, target, reason, dry_run, outcome, manual, minutes))| WhipLogItem {
                seq: i as u64 + 1,
                entry: WhipLogEntry {
                    at_ms: now - minutes * MINUTE,
                    action: action.into(),
                    target: target.into(),
                    reason: reason.into(),
                    dry_run,
                    outcome: outcome.into(),
                    manual,
                },
                handle: None,
                run_id: None,
                task_id: None,
            },
        ),
    );
    let status = WhipStatus {
        enabled: true,
        dry_run: true,
        findings: 3,
        last_tick_ms: Some(now - MINUTE),
        ..Default::default()
    };
    shooter.still("whip-log", dark, [360, 420], 0.6, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            log.section(ui, &status, &snapshot, now);
        });
    });
}

/// The Review Bench with a PR in each section.
fn reviews(shooter: &Shooter, dark: bool) {
    use stronghold::review::github::{Ci, PrState};
    use stronghold::review::view::{AgentRef, ReviewRow, ReviewSection};
    let now = now_ms();
    let row = |section, number: u64, title: &str, ci, marker, age_h: i64| ReviewRow {
        section,
        reason: (section == ReviewSection::NeedsLook).then_some("Stale ready marker"),
        fetched_at_ms: Some(now),
        ankra_sha: Some("abcdef123".into()),
        marker_sha: Some("abcdef123".into()),
        url: format!("https://github.com/acme/api/pull/{number}"),
        repo: "acme/api".into(),
        number,
        title: title.into(),
        summary: Some("Green, threads closed; ready for a human look.".into()),
        agent: Some(AgentRef {
            id: NodeId::terminal("w-tax"),
            label: "Dvalin Copperkey".into(),
            live: true,
        }),
        agent_handle: None,
        source: "tool",
        marked_ms: now - age_h * 3_600_000,
        review_hold_released: false,
        state: Some(PrState::Open),
        ci: Some(ci),
        head_sha: Some("92b1c94".into()),
        ankra_verdict: Some("looks good".into()),
        ankra_on_head: Some(section != ReviewSection::NeedsLook),
        marker,
        marker_on_head: Some(section != ReviewSection::NeedsLook),
        review_decision: None,
        error: None,
        updated_since_review: false,
    };
    let rows = [
        row(
            ReviewSection::Ready,
            255,
            "Round tax per order in checkout",
            Ci::Passing { total: 9 },
            Some("ready"),
            2,
        ),
        row(
            ReviewSection::NeedsLook,
            256,
            "Gate the legacy config retirement",
            Ci::Pending {
                pending: 1,
                total: 9,
            },
            Some("ready"),
            30,
        ),
        row(
            ReviewSection::NotReady,
            257,
            "Draft: receipts rework",
            Ci::Failing {
                failed: 2,
                total: 9,
            },
            None,
            80,
        ),
    ];
    shooter.still("reviews", dark, [560, 720], 0.6, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui::reviews::reviews(ui, &rows, None, now);
        });
    });
}

/// The Chronicle over a day of clan events.
fn chronicle(shooter: &Shooter, dark: bool) {
    use stronghold::history::{Event, Kind, Snapshot};
    let now = now_ms();
    let event = |id: &str, kind, minutes: i64, label: &str, repo: &str, summary: &str| Event {
        id: id.into(),
        kind,
        at_ms: now - minutes * MINUTE,
        observed: false,
        dwarf: label.to_lowercase(),
        label: label.into(),
        repo: Some(repo.into()),
        summary: summary.into(),
        url: None,
        report: None,
        finish: None,
        run_id: None,
    };
    let history = Snapshot {
        events: vec![
            event(
                "1",
                Kind::Finish,
                300,
                "Thora Gatewright",
                "demo-app",
                "Login fix merged: the session cookie was set twice.",
            ),
            event(
                "2",
                Kind::Report,
                120,
                "Dvalin Copperkey",
                "api-server",
                "Tax rounding: per line or per order?",
            ),
            event(
                "3",
                Kind::Merge,
                60,
                "Nori Testmarrow",
                "api-server",
                "Checkout e2e suite stabilised.",
            ),
            event(
                "4",
                Kind::FailedRun,
                20,
                "Master Tallyhorn",
                "api-server",
                "Run failed: two workers timed out.",
            ),
        ],
        incomplete: false,
    };
    let mut panel = ui::chronicle::Panel::default();
    shooter.still("chronicle", dark, [560, 620], 0.6, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            panel.show(ui, &history);
        });
    });
}

// ---- Icons in text -------------------------------------------------------------------------

/// Every icon `icons.rs` names, drawn in the text font (as a label or segment draws an icon
/// char) beside the icon font: the two match when the text font falls through to Phosphor.
fn icon_text(shooter: &Shooter, dark: bool) {
    let icons: Vec<(&str, char)> = include_str!("../src/ui/icons.rs")
        .lines()
        .filter_map(|line| {
            let (name, rest) = line
                .strip_prefix("pub const ")?
                .split_once(": char = '\\u{")?;
            let hex = rest.split('}').next()?;
            Some((name, char::from_u32(u32::from_str_radix(hex, 16).ok()?)?))
        })
        .collect();
    let rows = icons.len().div_ceil(3);
    shooter.still("icon-text", dark, [1200, 640], 0.3, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            let t = ui::tokens::of(ui);
            let ty = ui::tokens::ty::SMALL;
            ui::kit::text_line(
                ui,
                "Each icon: text font · icon font · name",
                ty,
                t.p.text_tertiary,
            );
            ui.add_space(8.0);
            ui.columns(3, |cols| {
                for (col, chunk) in cols.iter_mut().zip(icons.chunks(rows)) {
                    egui::Grid::new(chunk[0].0)
                        .spacing([14.0, 4.0])
                        .show(col, |ui| {
                            for &(name, c) in chunk {
                                let label = ui::tokens::ty::LABEL.size(18.0);
                                ui::kit::text_line(ui, &c.to_string(), label, t.p.text);
                                ui::kit::icon_text(ui, c, 18.0, t.p.text);
                                let name = ui::kit::job(
                                    ui.ctx(),
                                    name,
                                    ty,
                                    t.p.text_secondary,
                                    f32::INFINITY,
                                );
                                ui.add(egui::Label::new(name).extend());
                                ui.end_row();
                            }
                        });
                }
            });
        });
    });
}
