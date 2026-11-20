//! The King's chat pane: header with the session state and buttons, the message list
//! (user bubbles, markdown replies streaming in, collapsible tool rows, permission cards) and
//! the input box.

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Ui};
use serde_json::Value;

use crate::chat::SessionState;
use crate::chat::context::{ContextGauge, Level};
use crate::chat::history::HistoryChunk;
use crate::chat::permissions::{
    DESTRUCTIVE_TOOLS, own_tool, short_tool_name, summarize_input, truncate,
};
use crate::chat::say::split_say;
use crate::chat::transcript::{ChatItem, Decision, PermissionCard, ToolCall, Transcript};
use crate::model::NodeId;
use crate::ui::message_list::MessageList;

/// Longest tool input/result shown in an expanded row.
const MAX_DETAIL_CHARS: usize = 4000;

/// User messages longer than this many lines show collapsed, with "Show more".
const COLLAPSED_LINES: usize = 12;
/// …or longer than this many characters.
const COLLAPSED_CHARS: usize = 1200;

/// Draft and focus state of the pane, kept by the app across frames.
#[derive(Debug, Default)]
pub struct ChatPanelState {
    pub draft: String,
    /// Focus the input box on the next frame.
    pub focus_input: bool,
    /// Scroll position and row heights of the message list.
    pub list: MessageList,
}

/// A conversation read from a session transcript on disk (an agent's or a subagent's), with
/// its list state.
#[derive(Debug)]
pub struct TranscriptView {
    pub path: PathBuf,
    pub transcript: Transcript,
    pub list: MessageList,
    /// Bytes of the file applied so far; the next chunk must start here.
    read_to: u64,
    /// The first chunk (the whole file as it was) arrived.
    pub loaded: bool,
    /// A suggestion clicked in this transcript; the terminal pane asks before sending it.
    pub suggested_command: Option<String>,
}

impl TranscriptView {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            transcript: Transcript::default(),
            list: MessageList::default(),
            read_to: 0,
            loaded: false,
            suggested_command: None,
        }
    }

    /// Applies `chunk` if it is the next part of this view's file; returns whether it was.
    pub fn apply(&mut self, chunk: &HistoryChunk) -> bool {
        if chunk.path != self.path {
            return false;
        }
        if chunk.reset {
            self.transcript = Transcript::default();
            self.list.reset();
            self.suggested_command = None;
        } else if chunk.start != self.read_to {
            return false;
        }
        for record in &chunk.records {
            self.transcript.apply_history(record);
        }
        self.read_to = chunk.end;
        self.loaded = true;
        true
    }
}

/// What the user did in the pane this frame.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatAction {
    ReviewCommand(String),
    Send(String),
    Interrupt,
    Decide {
        request_id: String,
        decision: Decision,
    },
    NewChat,
    /// Send `/compact` to the King's session.
    Compact,
    Retry,
    SelectNode(NodeId),
    /// The user flipped the Auto switch.
    SetAutoMode(bool),
}

/// What the pane reads each frame.
pub struct ChatView<'a> {
    pub transcript: &'a Transcript,
    pub state: &'a SessionState,
    /// Whether a node id names a node in the current snapshot (only those become links).
    pub is_node: &'a dyn Fn(&NodeId) -> bool,
    /// The King's tool calls run without asking.
    pub auto_mode: bool,
}

/// Line under the input while auto mode is on.
pub const AUTO_HINT: &str = "Auto mode: the King's actions run without asking";

/// Color of the auto mode badge and the say-line tint.
fn accent(ui: &Ui) -> Color32 {
    crate::ui::tokens::of(ui).p.accent
}

/// Color of the auto mode hint and notices: the accent as text on the panel.
fn accent_text(ui: &Ui) -> Color32 {
    crate::ui::tokens::of(ui).p.accent_text
}

/// Id of the input box, for focusing it from a shortcut.
pub fn input_id() -> egui::Id {
    egui::Id::new("king_chat_input")
}

/// Draws the pane into the rest of `ui`.
pub fn chat_ui(ui: &mut Ui, state: &mut ChatPanelState, view: ChatView<'_>) -> Vec<ChatAction> {
    let mut actions = Vec::new();
    let running = view.transcript.running;
    let ready = *view.state == SessionState::Ready;
    header(ui, &view, &mut actions);

    egui::Panel::bottom("king_chat_input_panel")
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            input_box(ui, state, ready, running, &mut actions);
            if view.auto_mode {
                ui.label(RichText::new(AUTO_HINT).small().color(accent_text(ui)));
            }
        });

    if view.transcript.items.is_empty() {
        crate::ui::art::empty_state(
            ui,
            crate::ui::art::Portrait::King,
            96.0,
            "Ask the King",
            "Ask him about the clan, or press Status report above.",
        );
    } else {
        let thinking = running && !streaming_text(view.transcript);
        if let Some(id) = conversation(
            ui,
            "king_chat_messages",
            &mut state.list,
            view.transcript,
            thinking,
            LinkContext {
                is_node: view.is_node,
                base: None,
            },
            &mut actions,
        ) {
            actions.push(ChatAction::SelectNode(id));
        }
    }
    actions
}

struct LinkContext<'a> {
    is_node: &'a dyn Fn(&NodeId) -> bool,
    base: Option<&'a std::path::Path>,
}

/// The message list of `items` (plus a "thinking…" row when `thinking`), drawing only the rows
/// in view. Returns a node whose link was clicked; permission answers go to `actions`.
fn conversation(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    list: &mut MessageList,
    transcript: &Transcript,
    thinking: bool,
    links: LinkContext<'_>,
    actions: &mut Vec<ChatAction>,
) -> Option<NodeId> {
    let mut clicked = None;
    let id = ui.make_persistent_id(&id_salt);
    let hidden = transcript
        .items
        .iter()
        .filter(|item| matches!(item, ChatItem::AgentTraffic(_)))
        .count();
    let mut show = ui.data(|data| {
        data.get_temp::<bool>(id.with("agent_traffic"))
            .unwrap_or(false)
    });
    if hidden > 0 {
        let label = if show {
            "Hide agent messages".to_owned()
        } else {
            format!("{hidden} agent messages hidden")
        };
        if ui
            .add(egui::Button::new(RichText::new(label).small().weak()).frame(false))
            .clicked()
        {
            show = !show;
            ui.data_mut(|data| data.insert_temp(id.with("agent_traffic"), show));
            list.reset();
        }
    }
    let items: Vec<_> = transcript
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| show || !matches!(item, ChatItem::AgentTraffic(_)))
        .collect();
    let now = jiff::Zoned::now();
    let timestamp_height =
        ui.text_style_height(&egui::TextStyle::Small) + ui.spacing().item_spacing.y;
    let len = items.len() + usize::from(thinking);
    let metrics = TextMetrics::of(ui);
    let estimate = |i: usize, width: f32| {
        items.get(i).map_or(metrics.row, |(_, item)| {
            estimate_height(item, width, &metrics)
        }) + if items
            .get(i)
            .is_some_and(|(source, _)| transcript.timestamp(*source).is_some())
        {
            timestamp_height
        } else {
            0.0
        }
    };
    list.show(ui, id_salt, len, &estimate, &mut |ui, i| {
        let Some((source, item)) = items.get(i) else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(WORKING);
            });
            return;
        };
        if let Some(id) = item_ui(ui, item, links.is_node, actions, links.base) {
            clicked = Some(id);
        }
        if let Some(timestamp) = transcript.timestamp(*source) {
            message_timestamp(
                ui,
                timestamp,
                &now,
                matches!(item, ChatItem::User(_) | ChatItem::VoiceUser(_)),
            );
        }
    });
    clicked
}

/// A conversation read from disk into the rest of `ui`: a spinner until its first chunk, a
/// note when it is empty, else the message list (with a "working…" row while `running`).
/// Returns a node whose link was clicked.
pub fn transcript_conversation(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    view: Option<&mut TranscriptView>,
    running: bool,
    is_node: &dyn Fn(&NodeId) -> bool,
    base: Option<&std::path::Path>,
) -> Option<NodeId> {
    let Some(view) = view.filter(|v| v.loaded) else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.weak("Loading the conversation…");
        });
        return None;
    };
    if view.transcript.items.is_empty() {
        ui.weak("No messages yet.");
        return None;
    }
    let mut actions = Vec::new();
    let selected = conversation(
        ui,
        id_salt,
        &mut view.list,
        &view.transcript,
        running,
        LinkContext { is_node, base },
        &mut actions,
    );
    for action in actions {
        if let ChatAction::ReviewCommand(command) = action {
            view.suggested_command = Some(command);
        }
    }
    selected
}

/// The same muted model label in every conversation header.
pub fn model_label(ui: &mut Ui, model: Option<&str>) {
    if let Some(model) = model.filter(|m| !m.trim().is_empty()) {
        ui.weak(model);
    }
}

fn timestamp_labels(timestamp: jiff::Timestamp, now: &jiff::Zoned) -> (String, String) {
    let local = timestamp.to_zoned(now.time_zone().clone());
    let format = if local.date() == now.date() {
        "%H:%M"
    } else {
        "%Y-%m-%d %H:%M"
    };
    (
        local.strftime(format).to_string(),
        local.strftime("%Y-%m-%d %H:%M:%S %:z").to_string(),
    )
}

fn message_timestamp(ui: &mut Ui, timestamp: jiff::Timestamp, now: &jiff::Zoned, user: bool) {
    let (short, full) = timestamp_labels(timestamp, now);
    let layout = if user {
        egui::Layout::right_to_left(egui::Align::Center)
    } else {
        egui::Layout::left_to_right(egui::Align::Center)
    };
    let size = egui::vec2(
        ui.available_width(),
        ui.text_style_height(&egui::TextStyle::Small),
    );
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.label(
            RichText::new(short)
                .small()
                .color(ui.visuals().weak_text_color()),
        )
        .on_hover_text(full);
    });
}

/// The last row of a conversation whose agent is at work.
pub const WORKING: &str = "working…";

/// Row height and average character width of the body font, for estimating row heights.
struct TextMetrics {
    row: f32,
    char_width: f32,
}

impl TextMetrics {
    fn of(ui: &Ui) -> Self {
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.ctx().fonts_mut(|f| Self {
            row: f.row_height(&font),
            char_width: f.glyph_width(&font, 'n'),
        })
    }

    /// Height of `text` wrapped at `width`.
    fn text_height(&self, text: &str, width: f32) -> f32 {
        let per_line = (width / self.char_width).max(8.0);
        let lines: f32 = text
            .lines()
            .map(|l| (l.chars().count() as f32 / per_line).ceil().max(1.0))
            .sum();
        lines.max(1.0) * self.row
    }
}

/// A guess at the height of `item` at `width`, before it is first drawn.
fn estimate_height(item: &ChatItem, width: f32, m: &TextMetrics) -> f32 {
    match item {
        ChatItem::User(text) | ChatItem::VoiceUser(text) => {
            let shown: String = if is_long(text) {
                text.lines()
                    .take(COLLAPSED_LINES)
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                text.clone()
            };
            m.text_height(&shown, width * 0.8 - 24.0) + 14.0
        }
        ChatItem::Inbox(message) => m.text_height(&message.message, width) + m.row * 3.0,
        ChatItem::Assistant { text, .. } => {
            // Only a height estimate: avoid parsing every off-screen message each frame.
            m.text_height(text, width) + m.row * (0.5 + 3.0 * text.matches('!').count() as f32)
        }
        ChatItem::AgentTraffic(text) => m.text_height(text, width),
        ChatItem::CommandOutput(text) => m.text_height(text, width) + 20.0,
        ChatItem::Permission(card) if card.decision.is_none() => m.row * 8.0,
        ChatItem::Error(text) => m.text_height(text, width),
        ChatItem::Tool(call) => {
            tool_history::text(call).map_or(m.row, |text| m.text_height(&text, width) + m.row * 4.0)
        }
        ChatItem::Permission(_) | ChatItem::Notice(_) | ChatItem::System(_) => m.row,
    }
}

/// Whether the newest item is reply text still streaming in (the thinking indicator hides).
fn streaming_text(transcript: &Transcript) -> bool {
    matches!(
        transcript.items.last(),
        Some(ChatItem::Assistant { streaming: true, text }) if !text.is_empty()
    )
}

/// Label and color of the session state.
pub fn state_text(
    state: &SessionState,
    running: bool,
    visuals: &egui::Visuals,
) -> (String, Color32) {
    match state {
        SessionState::Ready if running => ("running".into(), visuals.warn_fg_color),
        SessionState::Ready => ("ready".into(), Color32::from_rgb(0x4c, 0xaf, 0x50)),
        SessionState::Starting => ("starting…".into(), visuals.weak_text_color()),
        SessionState::Crashed { retry_in, .. } => (
            format!("crashed · restarting in {}s", retry_in.as_secs().max(1)),
            visuals.error_fg_color,
        ),
        SessionState::Unavailable(_) => ("unavailable".into(), visuals.error_fg_color),
        SessionState::Stopped => ("stopped".into(), visuals.weak_text_color()),
    }
}

fn header(ui: &mut Ui, view: &ChatView<'_>, actions: &mut Vec<ChatAction>) {
    let running = view.transcript.running;
    ui.horizontal(|ui| {
        ui.add(crate::ui::art::king_avatar(
            ui.ctx(),
            ui.text_style_height(&egui::TextStyle::Body) + 4.0,
        ));
        ui.label(RichText::new("Chat").strong());
        let (text, color) = state_text(view.state, running, ui.visuals());
        ui.label(RichText::new(format!("● {text}")).color(color))
            .on_hover_text(match view.state {
                SessionState::Crashed { reason, .. } => reason.as_str(),
                _ => "The King's Claude Code session",
            });
        if view.auto_mode {
            auto_badge(ui);
        }
        model_label(ui, view.transcript.model.as_deref());
        if let Some(gauge) = view.transcript.context_gauge() {
            context_gauge(ui, &gauge);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button("New chat")
                .on_hover_text("Start a fresh conversation")
                .clicked()
            {
                actions.push(ChatAction::NewChat);
            }
            let mut auto = view.auto_mode;
            if ui
                .toggle_value(&mut auto, "Auto")
                .on_hover_text(
                    "Auto mode: every tool call of the King's (Stronghold sends, keys, closes, \
                     spawns and whip changes, file reads, web fetches, other MCP servers) \
                     runs without asking. close_agents still dry-runs unless told otherwise.",
                )
                .changed()
            {
                actions.push(ChatAction::SetAutoMode(auto));
            }
            // Status report is in the top bar, right above this header.
            if running
                && ui
                    .button("⏹ Stop")
                    .on_hover_text("Interrupt this turn")
                    .clicked()
            {
                actions.push(ChatAction::Interrupt);
            }
        });
    });
    if let Some(gauge) = view
        .transcript
        .context_gauge()
        .filter(ContextGauge::offers_actions)
    {
        context_offer(ui, &gauge, can_compact(view), actions);
    }
    if let SessionState::Unavailable(hint) = view.state {
        ui.colored_label(ui.visuals().error_fg_color, hint);
        if ui.button("Retry").clicked() {
            actions.push(ChatAction::Retry);
        }
    }
    ui.separator();
}

/// Color of the context gauge at `level`.
pub fn context_color(level: Level, visuals: &egui::Visuals) -> Color32 {
    match level {
        Level::Normal => visuals.weak_text_color(),
        Level::Warn => visuals.warn_fg_color,
        Level::Critical => visuals.error_fg_color,
    }
}

/// A short bar and the percent of the context window in use, tokens in the tooltip.
fn context_gauge(ui: &mut Ui, gauge: &ContextGauge) {
    let color = context_color(gauge.level(), ui.visuals());
    let fraction = (gauge.percent() / 100.0).clamp(0.0, 1.0);
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let bar_height = ui.text_style_height(&egui::TextStyle::Small);
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_width(40.0)
                    .desired_height(bar_height * 0.5)
                    .fill(color),
            );
            ui.label(
                RichText::new(format!("{:.0}%", gauge.percent()))
                    .small()
                    .color(color),
            );
        })
        .response;
    response.on_hover_text(gauge.tooltip());
}

/// Whether Compact can be sent now: the session is ready and no turn runs.
fn can_compact(view: &ChatView<'_>) -> bool {
    *view.state == SessionState::Ready && !view.transcript.running
}

/// The line under the header once the context is nearly full: Compact and New chat.
fn context_offer(
    ui: &mut Ui,
    gauge: &ContextGauge,
    can_compact: bool,
    actions: &mut Vec<ChatAction>,
) {
    let color = context_color(gauge.level(), ui.visuals());
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!(
                "Context {:.0}% full: compact it or start a new chat.",
                gauge.percent()
            ))
            .color(color),
        )
        .on_hover_text(gauge.tooltip());
        if ui
            .add_enabled(can_compact, egui::Button::new("Compact"))
            .on_hover_text("Send /compact: the King summarizes the conversation so far")
            .on_disabled_hover_text("Wait for the King to finish this turn")
            .clicked()
        {
            actions.push(ChatAction::Compact);
        }
        if ui
            .button("New chat")
            .on_hover_text("Start a fresh conversation")
            .clicked()
        {
            actions.push(ChatAction::NewChat);
        }
    });
}

fn auto_badge(ui: &mut Ui) {
    egui::Frame::new()
        .fill(accent(ui))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new("AUTO")
                    .small()
                    .strong()
                    .color(crate::ui::tokens::of(ui).p.on_accent),
            )
        })
        .response
        .on_hover_text("Auto mode is on: the King's actions run without asking");
}

fn input_box(
    ui: &mut Ui,
    state: &mut ChatPanelState,
    ready: bool,
    running: bool,
    actions: &mut Vec<ChatAction>,
) {
    ui.add_space(4.0);
    let id = input_id();
    let can_send = ready && !running && !state.draft.trim().is_empty();
    // Enter sends; take it before the text box sees it (Shift+Enter still adds a line).
    let enter = ready
        && ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|i| crate::ui::terminal::take_submit_enter(&mut i.events));
    let response = ui.add_enabled(
        ready,
        egui::TextEdit::multiline(&mut state.draft)
            .id(id)
            .hint_text("Ask the King…  Enter sends, Shift+Enter adds a line")
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    if state.focus_input && ready {
        response.request_focus();
        state.focus_input = false;
    }
    crate::ui::widgets::focus_ring(ui, &response);
    let clicked = ui
        .horizontal(|ui| {
            let send = ui
                .add_enabled(
                    can_send,
                    crate::ui::widgets::primary_button(ui, can_send, "Send"),
                )
                .clicked();
            if !ready {
                ui.weak("waiting for the session…");
            } else if running {
                ui.weak("the King is answering…");
            }
            send
        })
        .inner;
    if (enter || clicked) && can_send {
        actions.push(ChatAction::Send(std::mem::take(&mut state.draft)));
    }
}

/// Draws one message; returns a node whose link was clicked.
fn item_ui(
    ui: &mut Ui,
    item: &ChatItem,
    is_node: &dyn Fn(&NodeId) -> bool,
    actions: &mut Vec<ChatAction>,
    base: Option<&std::path::Path>,
) -> Option<NodeId> {
    match item {
        ChatItem::Inbox(message) => {
            let mut selected = None;
            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("Agent · {} · {}", message.label, message.kind));
                    if let Some(id) = &message.node_id {
                        let node = NodeId(id.clone());
                        if is_node(&node) && ui.link(id).clicked() {
                            selected = Some(node);
                        }
                    }
                    if !message.delivered {
                        ui.weak("queued");
                    }
                });
                selected = markdown::markdown_with_base(ui, &message.message, is_node, base)
                    .or(selected.take());
                if let Some(url) = &message.url {
                    markdown::link_ui(ui, RichText::new(url), url);
                }
                ui.weak(crate::user::fill(
                    "From an agent · not {user}'s instructions",
                ));
            });
            return selected;
        }
        ChatItem::AgentTraffic(text) => {
            ui.label(RichText::new(text).small().weak());
        }
        ChatItem::User(text) => user_bubble(ui, text),
        ChatItem::VoiceUser(text) => user_bubble(ui, &voice_bubble_text(text)),
        ChatItem::Assistant { text, .. } => {
            let split = split_say(text);
            if let Some(say) = split.say.as_deref().filter(|s| !s.is_empty()) {
                say_line(ui, say);
                if !split.rest.trim().is_empty() {
                    ui.add_space(4.0);
                }
            }
            if split.say.is_none() || !split.rest.trim().is_empty() {
                let selected = markdown::markdown_with_base(ui, &split.rest, is_node, base);
                shell_suggestions::show(ui, &split.rest, actions);
                return selected;
            }
        }
        ChatItem::Tool(call) => {
            if let Some(text) = tool_history::text(call) {
                return markdown::markdown_with_base(ui, &text, is_node, base);
            }
            tool_row(ui, call);
        }
        ChatItem::CommandOutput(text) => code_block(ui, text),
        ChatItem::Permission(card) => permission_card(ui, card, actions),
        ChatItem::Notice(text) => {
            ui.weak(RichText::new(text).italics());
        }
        ChatItem::System(text) => {
            ui.label(
                RichText::new(format!("⚙ {text}"))
                    .small()
                    .italics()
                    .color(accent_text(ui)),
            );
        }
        ChatItem::Error(text) => {
            ui.colored_label(ui.visuals().error_fg_color, text);
        }
    }
    None
}

/// Marker in front of the King's spoken line.
pub const SAY_MARKER: &str = "🔊";

/// The reply's spoken line (`<say>…</say>`): a highlighted summary above the rest, with the
/// speaker icon, or an accent bar where the font lacks it.
fn say_line(ui: &mut Ui, say: &str) {
    let accent = accent(ui);
    let has_icon = can_draw(ui, SAY_MARKER);
    let frame = egui::Frame::new()
        .fill(accent.gamma_multiply(0.18))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if has_icon {
                    ui.label(SAY_MARKER);
                }
                ui.add(egui::Label::new(RichText::new(say).strong()).wrap());
            });
        });
    if !has_icon {
        let rect = frame.response.rect;
        let bar = egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + 3.0, rect.max.y));
        ui.painter().rect_filled(bar, 1.5, accent);
    }
}

/// Whether the body font draws the character `c` rather than the replacement glyph.
pub fn can_draw(ui: &Ui, c: &str) -> bool {
    /// What egui draws for a missing glyph.
    const REPLACEMENT: char = '◻';
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.ctx().fonts_mut(|f| {
        if f.has_glyphs(&font, c) {
            return true;
        }
        // `has_glyphs` is also false for anything in the replacement glyph's own face (the
        // emoji font), so compare the drawn glyph's size with the replacement's (a glyph
        // that happens to match it counts as missing).
        let galley = f.layout_no_wrap(format!("{c}{REPLACEMENT}"), font, Color32::WHITE);
        let glyphs: Vec<_> = galley.rows.iter().flat_map(|r| &r.row.glyphs).collect();
        matches!(glyphs.as_slice(), [a, b]
            if a.uv_rect.size != b.uv_rect.size)
    })
}

/// Marker in front of a message the user spoke (🎙 is not in egui's default fonts; 🎤 is).
pub const VOICE_MARKER: &str = "🎤";

/// A voice message's bubble text.
pub fn voice_bubble_text(text: &str) -> String {
    format!("{VOICE_MARKER} {text}")
}

/// Whether a user message is long enough to show collapsed.
fn is_long(text: &str) -> bool {
    text.len() > COLLAPSED_CHARS || text.lines().count() > COLLAPSED_LINES
}

/// The start of a long message shown collapsed: its first lines, cut to the size limit.
fn collapsed(text: &str) -> String {
    let head: String = text
        .lines()
        .take(COLLAPSED_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{}…",
        truncate(&head, COLLAPSED_CHARS)
            .trim_end_matches('…')
            .trim_end()
    )
}

/// Text of the toggle under a collapsed message.
pub const SHOW_MORE: &str = "Show more";

fn user_bubble(ui: &mut Ui, text: &str) {
    let long = is_long(text);
    let id = ui.id().with("expanded");
    let mut expanded = long && ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        egui::Frame::new()
            .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.35))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(12, 7))
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width() * 0.8);
                // The bubble sits on the right; its lines read left to right.
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    if long && !expanded {
                        bubble_text(ui, &collapsed(text));
                    } else {
                        bubble_text(ui, text);
                    }
                    if long {
                        let label = if expanded { "Show less" } else { SHOW_MORE };
                        if ui.link(RichText::new(label).small()).clicked() {
                            expanded = !expanded;
                            ui.data_mut(|d| d.insert_temp(id, expanded));
                        }
                    }
                });
            });
    });
}

/// A user message's text, its web links clickable.
fn bubble_text(ui: &mut Ui, text: &str) {
    let mut spans = Vec::new();
    push_plain(&mut spans, text, &|_| false, false);
    if !spans.iter().any(|s| matches!(s, Span::Link { .. })) {
        ui.add(egui::Label::new(text).wrap());
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for span in spans {
            match span {
                Span::Link { text, url, .. } => link_ui(ui, RichText::new(text), &url),
                Span::Plain(s) => {
                    ui.label(s);
                }
                _ => {}
            }
        }
    });
}

/// `✓`, `✗` or `…` for a tool call's outcome.
pub fn tool_status_mark(call: &ToolCall) -> &'static str {
    match &call.result {
        None => "…",
        Some(r) if r.is_error => "✗",
        Some(_) => "✓",
    }
}

/// A tool row's title: name, outcome, what it ran on (the command, file, …) and, when auto
/// mode allowed it, an `auto` marker.
pub fn tool_title(call: &ToolCall) -> String {
    let (name, rest) = tool_parts(call);
    format!("🔧 {name} {}{rest}", tool_status_mark(call))
}

/// The text a tool row draws after its status icon: [`tool_title`] without the marks.
pub fn tool_label(call: &ToolCall) -> String {
    let (name, rest) = tool_parts(call);
    format!("{name}{rest}")
}

/// A tool call's short name, and what follows it: ` · summary` and ` · auto`.
fn tool_parts(call: &ToolCall) -> (String, String) {
    if let Some(label) = receipt_label(call) {
        return (
            label,
            if call.auto {
                " · auto".into()
            } else {
                String::new()
            },
        );
    }
    let mut rest = String::new();
    if let Some(summary) = call
        .input
        .as_ref()
        .map(crate::claude::transcript::tool_summary)
        .filter(|s| !s.is_empty())
    {
        rest.push_str(" · ");
        rest.push_str(&summary);
    }
    if call.auto {
        rest.push_str(" · auto");
    }
    (short_tool_name(&call.name), rest)
}

/// Reports and notifications read as one line; only a completed call claims success.
fn receipt_label(call: &ToolCall) -> Option<String> {
    let name = call.name.rsplit(['.', ':']).next().unwrap_or(&call.name);
    let name = name.rsplit("__").next().unwrap_or(name);
    let success = call.result.as_ref().is_some_and(|r| !r.is_error);
    let (label, field) = match name {
        "report_to_karl" => (
            if success {
                "Reported to {user}"
            } else {
                "Report to {user}"
            },
            "summary",
        ),
        "notify" => ("Notification", "title"),
        "set_status" => (
            if success {
                "Status updated"
            } else {
                "Update status"
            },
            "summary",
        ),
        "mark_pr_ready" => (
            if success {
                "PR marked ready"
            } else {
                "Mark PR ready"
            },
            "pr_url",
        ),
        _ => return None,
    };
    let summary = call
        .input
        .as_ref()
        .and_then(|input| input[field].as_str())
        .unwrap_or("");
    let summary = truncate(
        &summary.split_whitespace().collect::<Vec<_>>().join(" "),
        160,
    );
    let label = crate::user::fill(label);
    Some(if summary.is_empty() {
        label
    } else {
        format!("{label}: {summary}")
    })
}

fn tool_row(ui: &mut Ui, call: &ToolCall) -> egui::CollapsingResponse<()> {
    let visuals = ui.visuals();
    let (icon, icon_color, color) = match &call.result {
        Some(r) if r.is_error => (
            crate::ui::icons::X,
            visuals.error_fg_color,
            visuals.error_fg_color,
        ),
        Some(_) => (
            crate::ui::icons::CHECK,
            crate::ui::clan_view::state_color(crate::model::NodeState::Done, visuals.dark_mode),
            visuals.weak_text_color(),
        ),
        None => (
            crate::ui::icons::HOURGLASS_HIGH,
            visuals.weak_text_color(),
            visuals.weak_text_color(),
        ),
    };
    let mut title = crate::ui::icons::with_icon(
        ui,
        icon,
        &tool_label(call),
        egui::TextStyle::Small,
        Some(color),
    );
    if let Some(section) = title.sections.first_mut() {
        section.format.color = icon_color;
    }
    title.wrap.max_width = ui.available_width() - 24.0;
    title.wrap.max_rows = 1;
    egui::CollapsingHeader::new(title)
        .id_salt(("chat_tool", &call.id))
        .show_background(false)
        .default_open(false)
        .show(ui, |ui| {
            if let Some(input) = &call.input {
                ui.weak("Input");
                code_block(ui, &truncate(&pretty(input), MAX_DETAIL_CHARS));
            }
            match &call.result {
                Some(result) => {
                    ui.weak(if result.is_error { "Error" } else { "Result" });
                    code_block(ui, &truncate(&pretty_text(&result.text), MAX_DETAIL_CHARS));
                }
                None => {
                    ui.weak("running…");
                }
            }
        })
}

fn permission_card(ui: &mut Ui, card: &PermissionCard, actions: &mut Vec<ChatAction>) {
    let request = &card.request;
    let name = short_tool_name(&request.tool_name);
    let reaches_agents =
        own_tool(&request.tool_name).is_some_and(|t| DESTRUCTIVE_TOOLS.contains(&t));
    if let Some(decision) = card.decision {
        let text = match decision {
            Decision::Allow => format!("✓ Approved {name}"),
            Decision::AlwaysAllow => format!("✓ Approved {name} (always, this chat)"),
            Decision::Deny => format!("✗ Denied {name}"),
            Decision::Cancelled => format!("– {name}: request cancelled"),
            Decision::Auto => format!("✓ Approved {name} (auto mode)"),
        };
        ui.weak(text);
        return;
    }
    let accent = ui.visuals().warn_fg_color;
    egui::Frame::group(ui.style())
        .stroke(egui::Stroke::new(1.5, accent))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(format!("Allow {name}?"))
                    .strong()
                    .color(accent),
            );
            if reaches_agents {
                ui.weak("This acts on agents as the King; they treat it as your instruction.");
            }
            if let Some(description) = &request.description {
                ui.weak(description);
            }
            egui::Grid::new(("perm_grid", &request.request_id))
                .num_columns(2)
                .spacing([8.0, 2.0])
                .show(ui, |ui| {
                    for (key, value) in summarize_input(&request.input, 240) {
                        ui.weak(key);
                        ui.add(egui::Label::new(value).wrap());
                        ui.end_row();
                    }
                });
            egui::CollapsingHeader::new(RichText::new("Full input").small())
                .id_salt(("perm_input", &request.request_id))
                .default_open(false)
                .show(ui, |ui| {
                    code_block(ui, &truncate(&pretty(&request.input), MAX_DETAIL_CHARS));
                });
            ui.horizontal_wrapped(|ui| {
                let mut decide = |decision| {
                    actions.push(ChatAction::Decide {
                        request_id: request.request_id.clone(),
                        decision,
                    });
                };
                if ui.button(RichText::new("Approve").strong()).clicked() {
                    decide(Decision::Allow);
                }
                if ui.button("Deny").clicked() {
                    decide(Decision::Deny);
                }
                if ui.button("Always allow this tool for this chat").clicked() {
                    decide(Decision::AlwaysAllow);
                }
            });
        });
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// Pretty-prints `text` when it is JSON.
fn pretty_text(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => pretty(&v),
        _ => text.to_owned(),
    }
}

fn code_block(ui: &mut Ui, text: &str) {
    let frame = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            crate::ui::file_links::text(ui, text, true);
        });
    // Hover reveals a copy button in the corner (contains_pointer, so it survives its own hover).
    if frame.response.contains_pointer() {
        let rect = frame.response.rect;
        let button = egui::Rect::from_min_size(
            egui::pos2(rect.right() - 54.0, rect.top() + 4.0),
            egui::vec2(48.0, 20.0),
        );
        if ui
            .put(button, egui::Button::new(RichText::new("Copy").small()))
            .on_hover_text("Copy this block")
            .clicked()
        {
            ui.ctx().copy_text(text.to_owned());
        }
    }
}

mod markdown;
mod shell_suggestions;
mod tool_history;
#[cfg(test)]
use markdown::{Block, parse_blocks, parse_spans};
pub use markdown::{PreparedMarkdown, is_web_url, markdown, markdown_with_base, trim_url};
use markdown::{Span, link_ui, push_plain};

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::chat::protocol::{PermissionRequest, parse_line};

    fn any_node(_: &NodeId) -> bool {
        true
    }

    #[test]
    fn quotes_and_italic_are_not_literal_markup() {
        assert_ne!(
            parse_blocks("> quote"),
            vec![Block::Paragraph(vec![Span::Plain("> quote".into())])]
        );
        assert_ne!(
            parse_spans("*italic*", &any_node),
            vec![Span::Plain("*italic*".into())]
        );
    }

    #[test]
    fn spans_find_code_bold_and_nodes() {
        let spans = parse_spans(
            "**2** stalled: `term:term_ab-1`, sub:s1:a2. and `x`",
            &any_node,
        );
        assert_eq!(
            spans,
            vec![
                Span::Bold("2".into()),
                Span::Plain(" stalled: ".into()),
                Span::Node(NodeId("term:term_ab-1".into())),
                Span::Plain(", ".into()),
                Span::Node(NodeId("sub:s1:a2".into())),
                Span::Plain(". and ".into()),
                Span::Code("x".into()),
            ]
        );
        // Unknown nodes stay text; unmatched markers are literal.
        let none = |_: &NodeId| false;
        assert_eq!(
            parse_spans("`term:term_1` term:term_2 **open", &none),
            vec![
                Span::Code("term:term_1".into()),
                Span::Plain(" term:term_2 **open".into()),
            ]
        );
        assert_eq!(
            parse_spans("determ:x", &any_node),
            vec![Span::Plain("determ:x".into())]
        );
    }

    fn link(url: &str, code: bool) -> Span {
        Span::Link {
            text: url.into(),
            url: url.into(),
            code,
        }
    }

    #[test]
    fn spans_find_web_links() {
        let pr = "https://github.com/acme/web/pull/142";
        assert_eq!(
            parse_spans(
                &format!("See {pr}. Also [#142]({pr}) and `{pr}`"),
                &any_node
            ),
            vec![
                Span::Plain("See ".into()),
                link(pr, false),
                Span::Plain(". Also ".into()),
                Span::Link {
                    text: "#142".into(),
                    url: pr.into(),
                    code: false,
                },
                Span::Plain(" and ".into()),
                link(pr, true),
            ]
        );
        // A url inside longer inline code; a node id next to a url.
        assert_eq!(
            parse_spans(
                "`gh pr view http://x.io/1` term:term_1 (https://a.b/c)",
                &any_node
            ),
            vec![
                Span::Code("gh pr view ".into()),
                link("http://x.io/1", true),
                Span::Plain(" ".into()),
                Span::Node(NodeId("term:term_1".into())),
                Span::Plain(" (".into()),
                link("https://a.b/c", false),
                Span::Plain(")".into()),
            ]
        );
        // Only http(s) links; stray brackets and non-web schemes stay text.
        assert_eq!(
            parse_spans(
                "[x](javascript:alert(1)) [a] ftp://h xhttps://h https://",
                &any_node
            ),
            vec![Span::Plain(
                "[x](javascript:alert(1)) [a] ftp://h xhttps://h https://".into()
            )]
        );
    }

    #[test]
    fn inbox_messages_render_local_markdown_and_separate_file_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.html").display().to_string();
        let item = ChatItem::Inbox(Box::new(crate::king_inbox::InboxMessage {
            id: "old-report".into(),
            at_ms: 0,
            message: format!("Read [mockup]({path})"),
            kind: "done".into(),
            url: Some(path.clone()),
            origin: Default::default(),
            node_id: None,
            label: "Dwarf".into(),
            session_id: None,
            delivered: true,
        }));
        for label in ["mockup", &path] {
            crate::ui::test_util::click_label(label, |ui| {
                item_ui(ui, &item, &|_| false, &mut vec![], None);
                assert!(ui.ctx().output(|o| o.commands.is_empty()));
            });
        }
    }

    #[test]
    fn bare_urls_trim_trailing_punctuation() {
        for (raw, want) in [
            ("https://a.io/x).", "https://a.io/x"),
            ("https://a.io/x,", "https://a.io/x"),
            ("https://a.io/x;:", "https://a.io/x"),
            ("https://a.io/x?!'\"", "https://a.io/x"),
            (
                "https://en.wikipedia.org/wiki/Rust_(language)",
                "https://en.wikipedia.org/wiki/Rust_(language)",
            ),
            (
                "https://en.wikipedia.org/wiki/Rust_(language)).",
                "https://en.wikipedia.org/wiki/Rust_(language)",
            ),
            ("https://a.io/q?x=1&y=[2]]", "https://a.io/q?x=1&y=[2]"),
            ("https://a.io/", "https://a.io/"),
        ] {
            assert_eq!(trim_url(raw), want, "{raw}");
            assert_eq!(parse_spans(raw, &any_node)[0], link(want, false), "{raw}");
        }
        assert!(is_web_url("HTTPS://a.io"));
        assert!(!is_web_url("mailto:a@b.io"));
        assert!(!is_web_url("hidden→excludes"));
        assert!(parse_spans("hidden→excludes", &any_node).len() == 1);
    }

    /// Clicking a link opens its url; node links still select.
    #[test]
    fn clicking_links_opens_urls_and_selects_nodes() {
        use crate::ui::test_util::click_label;
        let text =
            "PR: [#142](https://github.com/o/r/pull/142), node `term:term_1`, `https://a.io/x`";
        let opened = |label: &str| {
            click_label(label, |ui| {
                let node = markdown(ui, text, &any_node);
                let url = ui.ctx().output(|o| {
                    o.commands.iter().find_map(|c| match c {
                        egui::OutputCommand::OpenUrl(u) => Some(u.url.clone()),
                        _ => None,
                    })
                });
                (node, url)
            })
        };
        assert_eq!(
            opened("#142"),
            (None, Some("https://github.com/o/r/pull/142".into()))
        );
        assert_eq!(
            opened("https://a.io/x"),
            (None, Some("https://a.io/x".into()))
        );
        assert_eq!(
            opened("term:term_1"),
            (Some(NodeId("term:term_1".into())), None)
        );
    }

    #[test]
    fn timestamp_labels_use_local_dates_and_full_hover_time() {
        let now: jiff::Zoned = "2026-10-09T00:30:00+02:00[Europe/Stockholm]"
            .parse()
            .unwrap();
        let today = "2026-10-08T22:15:00Z".parse().unwrap();
        assert_eq!(
            timestamp_labels(today, &now),
            ("00:15".into(), "2026-10-09 00:15:00 +02:00".into())
        );
        let yesterday = "2026-10-08T21:59:00Z".parse().unwrap();
        assert_eq!(timestamp_labels(yesterday, &now).0, "2026-10-08 23:59");
        let last_year = "2025-10-09T11:52:00Z".parse().unwrap();
        assert_eq!(timestamp_labels(last_year, &now).0, "2025-10-09 13:52");
    }

    fn scripted_transcript() -> Transcript {
        let mut t = Transcript::default();
        t.push_user("How many agents need input?");
        let lines = [
            r#"{"type":"system","subtype":"init","session_id":"s","model":"claude-test","tools":[]}"#,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"mcp__stronghold__clan_status"}},"parent_tool_use_id":null}"#,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"mcp__stronghold__clan_status","input":{}}]},"parent_tool_use_id":null}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"{\"needs_input\":[]}"}]},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m2"}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"**None** need input; `term:term_1` is stalled.\n\n- run A: 3/5"}},"parent_tool_use_id":null}"#,
        ];
        for line in lines {
            t.apply(&parse_line(line).unwrap());
        }
        t.push_permission(PermissionRequest {
            request_id: "p1".into(),
            tool_name: "mcp__stronghold__send_to_agent".into(),
            display_name: None,
            input: json!({"agent": "term:term_1", "text": "King: carry on"}),
            tool_use_id: None,
            description: None,
        });
        t
    }

    /// Renders the pane headlessly for a few frames with a scripted conversation and a
    /// permission card, and clicks nothing.
    #[test]
    fn pane_draws_headless() {
        let transcript = scripted_transcript();
        assert!(transcript.running);
        assert!(matches!(transcript.tool_calls().next(), Some(c) if tool_status_mark(c) == "✓"));
        let ctx = egui::Context::default();
        let mut state = ChatPanelState {
            focus_input: true,
            ..ChatPanelState::default()
        };
        for (session, auto_mode) in [
            (SessionState::Starting, false),
            (SessionState::Ready, false),
            (SessionState::Ready, true),
            (
                SessionState::Crashed {
                    reason: "exit 1".into(),
                    retry_in: std::time::Duration::from_secs(2),
                },
                true,
            ),
            (SessionState::Unavailable("no claude".into()), false),
        ] {
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let actions = chat_ui(
                        ui,
                        &mut state,
                        ChatView {
                            transcript: &transcript,
                            state: &session,
                            is_node: &|id| id.as_str() == "term:term_1",
                            auto_mode,
                        },
                    );
                    assert!(actions.is_empty(), "{actions:?}");
                });
                output.textures_delta.clear();
            }
        }
        assert!(!state.focus_input, "focus request consumed once ready");
    }

    /// A spoken message shows as Karl said it, with the voice marker.
    #[test]
    fn voice_messages_show_the_marker() {
        let mut transcript = Transcript::default();
        transcript.push_voice_user("How many agents need input?");
        let ctx = egui::Context::default();
        let mut state = ChatPanelState::default();
        let mut output = None;
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                chat_ui(
                    ui,
                    &mut state,
                    ChatView {
                        transcript: &transcript,
                        state: &SessionState::Ready,
                        is_node: &any_node,
                        auto_mode: false,
                    },
                );
            });
            out.textures_delta.clear();
            output = Some(out);
        }
        let output = output.unwrap();
        let text = voice_bubble_text("How many agents need input?");
        assert!(crate::ui::test_util::text_center(&output, &text).is_some());
    }

    /// Enter in the focused input box sends the draft; Shift+Enter does not.
    #[test]
    fn enter_sends_the_draft() {
        let transcript = Transcript::default();
        let ctx = egui::Context::default();
        let mut state = ChatPanelState {
            draft: "status?".into(),
            focus_input: true,
            ..ChatPanelState::default()
        };
        let frame = |state: &mut ChatPanelState, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(input, |ui| {
                actions = chat_ui(
                    ui,
                    state,
                    ChatView {
                        transcript: &transcript,
                        state: &SessionState::Ready,
                        is_node: &any_node,
                        auto_mode: false,
                    },
                );
            });
            output.textures_delta.clear();
            actions
        };
        let enter = |shift: bool| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: if shift {
                egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::NONE
            },
        };
        assert!(frame(&mut state, vec![]).is_empty());
        assert!(frame(&mut state, vec![enter(true)]).is_empty());
        let actions = frame(&mut state, vec![enter(false)]);
        assert_eq!(actions.len(), 1, "{actions:?}");
        let ChatAction::Send(text) = &actions[0] else {
            panic!("{actions:?}");
        };
        assert!(text.starts_with("status?"));
        assert!(state.draft.is_empty());
    }

    #[test]
    fn orchestration_fixture_is_hidden_in_chat() {
        let mut transcript = Transcript::default();
        transcript.push_user("Please check the task.");
        for line in include_str!("../../tests/fixtures/chat-system-traffic/claude.jsonl")
            .lines()
            .chain(include_str!("../../tests/fixtures/chat-system-traffic/codex.jsonl").lines())
        {
            for record in crate::chat::history::parse_line(line) {
                transcript.apply_history(&record);
            }
        }
        transcript.items.push(ChatItem::Assistant {
            text: "The task is complete.".into(),
            streaming: false,
        });
        let (_, text) = draw(&transcript, false, vec![]);
        assert!(!text.contains("You have 1"), "{text}");
        assert!(!text.contains("Stronghold: run"), "{text}");
        assert!(text.contains("5 agent messages hidden"), "{text}");
        assert!(text.contains("Please check the task."), "{text}");
        assert!(text.contains("The task is complete."), "{text}");
    }

    #[test]
    fn agent_traffic_toggle_expands_collapses_and_keeps_local_user_words() {
        let ctx = egui::Context::default();
        let mut view = TranscriptView::new("fixture.jsonl".into());
        view.loaded = true;
        view.transcript.push_user("King: my own words");
        view.transcript
            .items
            .push(ChatItem::AgentTraffic("bus payload marker".into()));
        let mut button = egui::Pos2::ZERO;
        for expanded in [false, true, false] {
            let events = if button == egui::Pos2::ZERO {
                vec![]
            } else {
                vec![
                    egui::Event::PointerMoved(button),
                    egui::Event::PointerButton {
                        pos: button,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    },
                    egui::Event::PointerButton {
                        pos: button,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Default::default(),
                    },
                ]
            };
            // Settle one frame after the click, including the virtual list's height reset.
            let mut output = None;
            for events in [events, vec![]] {
                let mut frame = ctx.run_ui(
                    egui::RawInput {
                        events,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(700.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        transcript_conversation(
                            ui,
                            "toggle-test",
                            Some(&mut view),
                            false,
                            &any_node,
                            None,
                        );
                    },
                );
                frame.textures_delta.clear();
                output = Some(frame);
            }
            let output = output.unwrap();
            let label = if expanded {
                "Hide agent messages"
            } else {
                "1 agent messages hidden"
            };
            button = crate::ui::test_util::text_center(&output, label).expect("traffic toggle");
            assert_eq!(
                crate::ui::test_util::text_center(&output, "bus payload marker").is_some(),
                expanded
            );
            assert!(crate::ui::test_util::text_center(&output, "King: my own words").is_some());
        }
    }

    /// Frames of the pane with `transcript`; returns the actions and all text drawn.
    fn draw(
        transcript: &Transcript,
        auto_mode: bool,
        events: Vec<egui::Event>,
    ) -> (Vec<ChatAction>, String) {
        let ctx = egui::Context::default();
        let mut state = ChatPanelState::default();
        let mut actions = Vec::new();
        let mut shapes = Vec::new();
        for events in [Vec::new(), events] {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 900.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                actions = chat_ui(
                    ui,
                    &mut state,
                    ChatView {
                        transcript,
                        state: &SessionState::Ready,
                        is_node: &any_node,
                        auto_mode,
                    },
                );
            });
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        let mut text = String::new();
        for shape in shapes {
            if let egui::epaint::Shape::Text(t) = shape.shape {
                text.push_str(t.galley.text());
                text.push('\n');
            }
        }
        (actions, text)
    }

    #[test]
    fn tool_receipts_expand_and_collapse_on_click_without_leaking_errors() {
        use crate::chat::transcript::ToolOutcome;
        for name in [
            "mcp__stronghold__report_to_karl",
            "functions.mcp__stronghold__notify",
            "set_status",
            "mark_pr_ready",
            "Bash",
        ] {
            for is_error in [false, true] {
                let call = ToolCall {
                    id: "receipt".into(),
                    name: name.into(),
                    auto: false,
                    input: Some(
                        json!({"summary":"Research is done", "title":"Research is done", "pr_url":"https://github.com/o/r/pull/1"}),
                    ),
                    result: Some(ToolOutcome {
                        text: "raw-receipt-marker".into(),
                        is_error,
                    }),
                };
                let ctx = egui::Context::default();
                ctx.global_style_mut(|style| style.animation_time = 0.0);
                let mut header = egui::Rect::NOTHING;
                for (frame, expanded) in [false, true, false].into_iter().enumerate() {
                    let pos = header.center();
                    let events = if frame == 0 {
                        vec![]
                    } else {
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                modifiers: Default::default(),
                            },
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: Default::default(),
                            },
                        ]
                    };
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(700.0, 900.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            header = tool_row(ui, &call).header_response.rect;
                        },
                    );
                    output.textures_delta.clear();
                    let text = output
                        .shapes
                        .iter()
                        .filter_map(|s| match &s.shape {
                            egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    assert_eq!(
                        text.contains("raw-receipt-marker"),
                        expanded,
                        "{name}, error={is_error}, frame={frame}: {text}"
                    );
                    assert_eq!(tool_status_mark(&call), if is_error { "✗" } else { "✓" });
                }
            }
        }
    }

    #[test]
    fn report_receipts_are_collapsed_in_the_conversation() {
        let mut t = Transcript::default();
        t.apply(&parse_line(r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"r","name":"mcp__stronghold__report_to_karl","input":{"summary":"Research is done"}}]}}"#).unwrap());
        t.apply(&parse_line(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"r","content":"{\"outcome\":\"recorded\",\"report\":{\"id\":\"receipt-secret\"}}"}]}}"#).unwrap());
        let (_, text) = draw(&t, false, vec![]);
        assert!(
            text.contains("Reported to Karl: Research is done"),
            "{text}"
        );
        assert!(!text.contains("receipt-secret"), "{text}");
        assert!(!text.contains("Response"), "{text}");
    }

    #[test]
    fn auto_mode_shows_badge_hint_notice_and_markers() {
        let mut t = Transcript::default();
        t.push_system(crate::chat::auto_mode::notice(true));
        t.apply(&parse_line(r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t9","name":"mcp__stronghold__send_to_agent","input":{}}]},"parent_tool_use_id":null}"#).unwrap());
        t.mark_auto(&PermissionRequest {
            request_id: "p9".into(),
            tool_name: "mcp__stronghold__send_to_agent".into(),
            display_name: None,
            input: json!({}),
            tool_use_id: Some("t9".into()),
            description: None,
        });
        let call = t.tool_calls().next().unwrap();
        assert!(call.auto);
        assert_eq!(tool_title(call), "🔧 send_to_agent … · auto");

        let (_, on) = draw(&t, true, Vec::new());
        assert!(on.contains("AUTO"), "{on}");
        assert!(on.contains(AUTO_HINT), "{on}");
        assert!(
            on.contains("⚙ Auto mode on: the King's actions run without asking"),
            "{on}"
        );
        assert!(on.contains("send_to_agent · auto"), "{on}");

        let (_, off) = draw(&Transcript::default(), false, Vec::new());
        assert!(off.contains("Auto"), "the switch is always there: {off}");
        assert!(!off.contains("AUTO") && !off.contains(AUTO_HINT), "{off}");
    }

    /// The header shows the context percent; past 80% Compact and New chat are offered.
    #[test]
    fn context_gauge_shows_percent_and_offers_actions_when_nearly_full() {
        let with_context = |tokens: u64| {
            let mut t = Transcript::default();
            t.context_tokens = Some(tokens);
            t.context_window = Some(200_000);
            t
        };
        let (_, none) = draw(&Transcript::default(), false, Vec::new());
        assert!(!none.contains('%'), "{none}");

        let (_, half) = draw(&with_context(100_000), false, Vec::new());
        assert!(half.contains("50%"), "{half}");
        assert!(!half.contains("Compact"), "{half}");

        let (_, full) = draw(&with_context(180_000), false, Vec::new());
        assert!(full.contains("90%"), "{full}");
        assert!(
            full.contains("Context 90% full: compact it or start a new chat."),
            "{full}"
        );
        assert!(full.contains("Compact"), "{full}");

        let visuals = egui::Visuals::dark();
        assert_eq!(context_color(Level::Warn, &visuals), visuals.warn_fg_color);
        assert_eq!(
            context_color(Level::Critical, &visuals),
            visuals.error_fg_color
        );
    }

    /// The say-line shows as a highlighted summary with the speaker icon, tags hidden, above
    /// the rest; replies without tags show as before.
    #[test]
    fn say_line_is_shown_apart_and_tags_are_hidden() {
        let reply = |text: &str, streaming: bool| ChatItem::Assistant {
            text: text.into(),
            streaming,
        };
        let mut t = Transcript::default();
        t.items.push(reply(
            "<say>Two agents need you. Want the list?</say>\n\n**Details**: `term:term_1` waits",
            false,
        ));
        t.items.push(reply("Plain reply, no tags.", false));
        t.items.push(reply("<say>Still stream", true));
        t.items.push(reply("Half a tag <sa", true));
        let (_, text) = draw(&t, false, Vec::new());
        assert!(!text.contains("<say") && !text.contains("say>"), "{text}");
        assert!(!text.contains("<sa"), "{text}");
        assert!(
            text.contains("Two agents need you. Want the list?"),
            "{text}"
        );
        assert!(text.contains(SAY_MARKER), "{text}");
        assert!(text.contains("Details"), "{text}");
        assert!(text.contains("Plain reply, no tags."), "{text}");
        assert!(text.contains("Still stream"), "{text}");
        let say_at = text.find("Two agents").unwrap();
        let details_at = text.find("Details").unwrap();
        assert!(say_at < details_at, "the say-line comes first: {text}");
        assert_eq!(text.matches(SAY_MARKER).count(), 2, "{text}");
    }

    #[test]
    fn the_speaker_icon_is_in_the_font() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(can_draw(ui, SAY_MARKER));
            assert!(can_draw(ui, VOICE_MARKER));
            assert!(can_draw(ui, "a"));
            assert!(!can_draw(ui, "\u{10FFFD}"), "a private-use char is missing");
        });
        output.textures_delta.clear();
    }
}
