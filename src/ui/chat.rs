//! The King's chat pane, and the conversation view of any session transcript.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, CornerRadius, Layout, Margin, RichText, TextStyle, Ui, UiBuilder};

use crate::chat::SessionState;
use crate::chat::history::HistoryChunk;
use crate::chat::permissions::truncate;
use crate::chat::say::split_say;
use crate::chat::transcript::{ChatItem, Decision, ToolCall, Transcript};
use crate::model::{ClanSnapshot, NodeId};
use crate::ui::icons;
use crate::ui::kit::{self, Face, Kind};
use crate::ui::message_list::MessageList;
use crate::ui::tokens::{self, Tone, Weight, radius, space, ty};

/// User messages longer than this many lines offer an optional "Show less".
const COLLAPSED_LINES: usize = 12;
/// …or longer than this many characters.
const COLLAPSED_CHARS: usize = 1200;
/// The speaker's turns sit right of their avatar.
const INDENT: f32 = 30.0;
const AVATAR: f32 = 22.0;
/// A speaker line and the gap under it.
const SPEAKER_LINE: f32 = AVATAR + space::SM;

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
    /// Who speaks the agent's turns (its dwarf's name); "Agent" when unset.
    pub speaker: Option<String>,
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
            speaker: None,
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
    /// Dictate into the input box.
    Dictate,
    OpenPalette,
    /// Flip "Speak replies".
    ToggleSpeakReplies,
}

/// What the pane reads each frame.
pub struct ChatView<'a> {
    pub transcript: &'a Transcript,
    pub state: &'a SessionState,
    /// The name of a node id in the current snapshot, see [`node_names`]. Only nodes become
    /// links.
    pub node_name: &'a dyn Fn(&NodeId) -> Option<String>,
    /// Unique live dwarf labels, longest first, from [`node_labels`].
    pub node_labels: &'a [(String, NodeId)],
    /// The King's tool calls run without asking.
    pub auto_mode: bool,
    /// The King's replies are spoken aloud.
    pub speak_replies: bool,
}

/// Names for node references: the node's label (its id when the label is blank), for nodes in
/// `snapshot` only.
pub fn node_names(snapshot: Option<&ClanSnapshot>) -> impl Fn(&NodeId) -> Option<String> + '_ {
    move |id| {
        let label = snapshot?.node(id)?.label.trim();
        Some(if label.is_empty() {
            id.0.clone()
        } else {
            label.to_owned()
        })
    }
}

/// Reverse lookup for exact prose mentions. Dead/parked nodes and generic labels do not
/// identify a live dwarf; duplicate labels must never select an arbitrary node.
pub fn node_labels(snapshot: Option<&ClanSnapshot>) -> Vec<(String, NodeId)> {
    let mut labels = std::collections::HashMap::<String, Option<NodeId>>::new();
    for node in snapshot.into_iter().flat_map(|s| &s.nodes) {
        let label = node.label.trim();
        let generic = label.to_ascii_lowercase();
        if !node.live
            || node.is_parked()
            || node.released_at_ms.is_some()
            || node.kind == crate::model::NodeKind::King
            || label.chars().count() < 4
            || matches!(
                generic.as_str(),
                "envoy"
                    | "lorekeeper"
                    | "inspector"
                    | "codex"
                    | "claude"
                    | "codex ready"
                    | "claude ready"
                    | "worker"
                    | "coordinator"
                    | "attendant"
                    | "terminal"
                    | "dwarf"
                    | "agent"
            )
        {
            continue;
        }
        labels
            .entry(label.to_owned())
            .and_modify(|id| {
                if id.as_ref() != Some(&node.id) {
                    *id = None;
                }
            })
            .or_insert_with(|| Some(node.id.clone()));
    }
    let mut labels: Vec<_> = labels
        .into_iter()
        .filter_map(|(name, id)| id.map(|id| (name, id)))
        .collect();
    labels.sort_by(|(a, _), (b, _)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    labels
}

/// Footer note while auto mode is on.
pub const AUTO_HINT: &str = "Auto mode: the King's actions run without asking";

/// Id of the input box, for focusing it from a shortcut.
pub fn input_id() -> egui::Id {
    egui::Id::new("king_chat_input")
}

/// Draws the pane into the rest of `ui`.
pub fn chat_ui(ui: &mut Ui, state: &mut ChatPanelState, view: ChatView<'_>) -> Vec<ChatAction> {
    let mut actions = Vec::new();
    egui::Panel::bottom("king_chat_input_panel")
        // The panel clips at its edges; the margin leaves the focus ring room.
        .frame(egui::Frame::NONE.inner_margin(Margin::symmetric(space::XS as i8, 0)))
        .show_separator_line(false)
        .show(ui, |ui| composer::bottom(ui, state, &view, &mut actions));
    if view.transcript.items.is_empty() {
        crate::ui::art::empty_state(
            ui,
            crate::ui::art::Portrait::King,
            96.0,
            "Ask the King",
            "Ask him about the clan, or run Status report from the palette.",
        );
    } else {
        ui.add_space(space::MD);
        let thinking = view.transcript.running && !streaming_text(view.transcript);
        let cx = Cx {
            names: view.node_name,
            labels: view.node_labels,
            base: None,
            voice: Voice {
                name: "King",
                face: Avatar::Icon(icons::CROWN),
                tone: Tone::Warning,
            },
        };
        if let Some(id) = conversation(
            ui,
            "king_chat_messages",
            &mut state.list,
            view.transcript,
            thinking,
            &cx,
            &mut actions,
        ) {
            actions.push(ChatAction::SelectNode(id));
        }
    }
    actions
}

/// Whether Compact can be sent now: the session is ready and no turn runs.
fn can_compact(state: &SessionState, running: bool) -> bool {
    *state == SessionState::Ready && !running
}

/// Who speaks the agent's side of a conversation.
struct Voice<'a> {
    name: &'a str,
    face: Avatar,
    tone: Tone,
}

enum Avatar {
    Icon(char),
    Initials(String),
}

impl<'a> Voice<'a> {
    /// A transcript's agent: its dwarf's name and initials, or a generic robot.
    fn agent(name: Option<&'a str>) -> Self {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        Voice {
            name: name.unwrap_or("Agent"),
            face: name.map_or(Avatar::Icon(icons::ROBOT), |n| {
                Avatar::Initials(initials(n))
            }),
            tone: Tone::Info,
        }
    }

    fn face(&self) -> Face<'_> {
        match &self.face {
            Avatar::Icon(glyph) => Face::Icon(*glyph),
            Avatar::Initials(s) => Face::Initials(s),
        }
    }
}

/// "Dvalin Copperkey" → "DC".
fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// What a conversation needs besides its transcript.
struct Cx<'a> {
    names: &'a dyn Fn(&NodeId) -> Option<String>,
    labels: &'a [(String, NodeId)],
    /// Relative links resolve against this (the agent's worktree).
    base: Option<&'a Path>,
    voice: Voice<'a>,
}

/// One row of the message list.
enum Row<'a> {
    /// An item and its index in the transcript.
    Item(usize, &'a ChatItem),
    /// Consecutive tool calls, and the transcript index of the first.
    Tools(Vec<&'a ToolCall>, usize),
    /// The agent is at work and nothing streams yet.
    Thinking,
}

impl Row<'_> {
    /// Part of the speaker's turn, indented under their avatar. The user's messages, notes,
    /// agent mail and errors span the whole width.
    fn in_turn(&self) -> bool {
        !matches!(
            self,
            Row::Item(
                _,
                ChatItem::User(_)
                    | ChatItem::VoiceUser(_)
                    | ChatItem::Inbox(_)
                    | ChatItem::AgentTraffic(_)
                    | ChatItem::Notice(_)
                    | ChatItem::System(_)
                    | ChatItem::CommandOutput(_)
                    | ChatItem::Error(_),
            )
        )
    }

    fn source(&self) -> Option<usize> {
        match self {
            Row::Item(source, _) | Row::Tools(_, source) => Some(*source),
            Row::Thinking => None,
        }
    }
}

/// The list's rows: tool calls without their own text grouped, empty replies dropped.
fn rows<'a>(items: &[(usize, &'a ChatItem)], thinking: bool) -> Vec<Row<'a>> {
    let mut rows: Vec<Row<'a>> = Vec::new();
    for &(source, item) in items {
        match item {
            ChatItem::Assistant { text, .. } if text.trim().is_empty() => continue,
            ChatItem::Tool(call) if tool_history::text(call).is_none() => {
                if let Some(Row::Tools(calls, _)) = rows.last_mut() {
                    calls.push(call);
                } else {
                    rows.push(Row::Tools(vec![call], source));
                }
                continue;
            }
            _ => {}
        }
        rows.push(Row::Item(source, item));
    }
    if thinking {
        rows.push(Row::Thinking);
    }
    rows
}

/// Which rows begin a turn of the speaker's: their first row after anything else.
fn turn_starts(rows: &[Row]) -> Vec<bool> {
    (0..rows.len())
        .map(|i| rows[i].in_turn() && (i == 0 || !rows[i - 1].in_turn()))
        .collect()
}

/// The message list of `transcript` (plus a "working…" row when `thinking`), drawing only the
/// rows in view. Returns a node whose link was clicked; permission answers go to `actions`.
fn conversation(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    list: &mut MessageList,
    transcript: &Transcript,
    thinking: bool,
    cx: &Cx<'_>,
    actions: &mut Vec<ChatAction>,
) -> Option<NodeId> {
    let t = tokens::of(ui);
    ui.push_id((&id_salt, &transcript.session_id), |ui| {
        let body = ty::BODY.resolve(ui.ctx());
        ui.style_mut().text_styles.insert(TextStyle::Body, body);
        ui.visuals_mut().widgets.noninteractive.fg_stroke.color = t.p.text;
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
            if ui.add(kit::button(Kind::Ghost, &label).small()).clicked() {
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
        let rows = rows(&items, thinking);
        let starts = turn_starts(&rows);
        let now = jiff::Zoned::now();
        let metrics = TextMetrics::of(ui);
        let estimate = |i: usize, width: f32| {
            estimate_row(&rows[i], width, &metrics) + if starts[i] { SPEAKER_LINE } else { 0.0 }
        };
        let mut clicked = None;
        list.show(ui, &id_salt, rows.len(), &estimate, &mut |ui, i| {
            let row = &rows[i];
            // Times show where a turn begins and on rows outside turns.
            let when = (starts[i] || !row.in_turn())
                .then(|| row.source().and_then(|s| transcript.timestamp(s)))
                .flatten()
                .map(|ts| timestamp_labels(ts, &now));
            let selected = match row {
                Row::Item(_, item) if !row.in_turn() => {
                    item_ui(ui, item, when.as_ref(), cx, actions)
                }
                _ => {
                    if starts[i] {
                        speaker_line(ui, &cx.voice, when.as_ref());
                        ui.add_space(space::SM);
                    }
                    indented(ui, |ui| match row {
                        Row::Item(_, item) => item_ui(ui, item, None, cx, actions),
                        Row::Tools(calls, _) => {
                            if let [call] = calls.as_slice() {
                                tools::tool_row(ui, id, call);
                            } else {
                                tools::tool_group(ui, id, calls);
                            }
                            None
                        }
                        Row::Thinking => {
                            note(ui, true, WORKING);
                            None
                        }
                    })
                }
            };
            if selected.is_some() {
                clicked = selected;
            }
        });
        clicked
    })
    .inner
}

/// `body` indented to the speaker's text column.
fn indented<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let mut rect = ui.available_rect_before_wrap();
    rect.min.x += INDENT;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
        body,
    )
    .inner
}

/// The speaker's avatar, name and the time their turn began.
fn speaker_line(ui: &mut Ui, voice: &Voice<'_>, when: Option<&(String, String)>) {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        kit::avatar(ui, voice.face(), voice.tone, AVATAR);
        kit::text_line(ui, voice.name, ty::LABEL, t.p.text);
        if let Some((short, full)) = when {
            kit::text_line(ui, short, ty::SMALL, t.p.text_tertiary).on_hover_text(full);
        }
    });
}

/// A quiet line: loading, an empty conversation, the agent at work.
fn note(ui: &mut Ui, spinner: bool, text: &str) {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        if spinner {
            ui.add(egui::Spinner::new().size(14.0).color(t.p.text_tertiary));
        }
        kit::text_line(ui, text, ty::SMALL, t.p.text_tertiary);
    });
}

/// A conversation read from disk into the rest of `ui`: a spinner until its first chunk, a
/// note when it is empty, else the message list (with a "working…" row while `running`).
/// Node references show their ids; returns a node whose link was clicked.
pub fn transcript_conversation(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    view: Option<&mut TranscriptView>,
    running: bool,
    is_node: &dyn Fn(&NodeId) -> bool,
    base: Option<&Path>,
) -> Option<NodeId> {
    let names = markdown::names_from(is_node);
    transcript_conversation_with_names(ui, id_salt, view, running, &names, base)
}

/// [`transcript_conversation`], node references shown by the name `names` gives them (see
/// [`node_names`]).
pub fn transcript_conversation_with_names(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    view: Option<&mut TranscriptView>,
    running: bool,
    names: &dyn Fn(&NodeId) -> Option<String>,
    base: Option<&Path>,
) -> Option<NodeId> {
    let Some(view) = view.filter(|v| v.loaded) else {
        note(ui, true, "Loading the conversation…");
        return None;
    };
    if view.transcript.items.is_empty() {
        note(ui, false, "No messages yet.");
        return None;
    }
    let cx = Cx {
        names,
        labels: &[],
        base,
        voice: Voice::agent(view.speaker.as_deref()),
    };
    let mut actions = Vec::new();
    let selected = conversation(
        ui,
        id_salt,
        &mut view.list,
        &view.transcript,
        running,
        &cx,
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

/// The last row of a conversation whose agent is at work.
pub const WORKING: &str = "working…";

/// Line height and average character width of the reading text, for estimating row heights.
struct TextMetrics {
    row: f32,
    char_width: f32,
}

impl TextMetrics {
    fn of(ui: &Ui) -> Self {
        let font = TextStyle::Body.resolve(ui.style());
        Self {
            row: markdown::line_height(font.size),
            char_width: ui.ctx().fonts_mut(|f| f.glyph_width(&font, 'n')),
        }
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

fn estimate_row(row: &Row, width: f32, m: &TextMetrics) -> f32 {
    match row {
        Row::Thinking => m.row,
        Row::Tools(calls, _) => tools::estimate(calls.len()),
        Row::Item(_, item) if row.in_turn() => estimate_height(item, width - INDENT, m),
        Row::Item(_, item) => estimate_height(item, width, m),
    }
}

/// A guess at the height of `item` at `width`, before it is first drawn.
fn estimate_height(item: &ChatItem, width: f32, m: &TextMetrics) -> f32 {
    match item {
        ChatItem::User(text) | ChatItem::VoiceUser(text) => {
            m.text_height(text, width * 0.82 - 28.0) + 20.0
        }
        ChatItem::Inbox(message) => m.text_height(&message.message, width) + m.row * 3.0,
        ChatItem::Assistant { text, .. } => {
            // Only a height estimate: avoid parsing every off-screen message each frame.
            m.text_height(text, width) + m.row * (0.5 + 3.0 * text.matches('!').count() as f32)
        }
        ChatItem::AgentTraffic(text) => m.text_height(text, width),
        ChatItem::CommandOutput(text) => m.text_height(text, width) + 40.0,
        ChatItem::Permission(card) if card.decision.is_none() => m.row * 9.0,
        ChatItem::Error(text) => m.text_height(text, width) + 20.0,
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

/// Draws one item; returns a node whose link was clicked. `when` is `None` inside a turn.
fn item_ui(
    ui: &mut Ui,
    item: &ChatItem,
    when: Option<&(String, String)>,
    cx: &Cx<'_>,
    actions: &mut Vec<ChatAction>,
) -> Option<NodeId> {
    let t = tokens::of(ui);
    let full = |response: egui::Response| {
        if let Some((_, full)) = when {
            response.on_hover_text(full);
        }
    };
    match item {
        ChatItem::Inbox(message) => return inbox_card(ui, message, when, cx),
        ChatItem::AgentTraffic(text) => full(kit::text(ui, text, ty::SMALL, t.p.text_tertiary)),
        ChatItem::User(text) => user_bubble(ui, text, when.map(|(_, full)| full.clone())),
        ChatItem::VoiceUser(text) => user_bubble(
            ui,
            &voice_bubble_text(text),
            when.map(|(_, full)| full.clone()),
        ),
        ChatItem::Assistant { text, .. } => {
            let split = split_say(text);
            let mut selected = None;
            if let Some(say) = split.say.as_deref().filter(|s| !s.is_empty()) {
                selected = say_line(ui, say, cx);
                if !split.rest.trim().is_empty() {
                    ui.add_space(space::XS);
                }
            }
            if split.say.is_none() || !split.rest.trim().is_empty() {
                selected =
                    markdown::markdown_with_labels(ui, &split.rest, cx.names, cx.base, cx.labels)
                        .or(selected);
                shell_suggestions::show(ui, &split.rest, actions);
            }
            return selected;
        }
        // Other tool calls are grouped in their own rows.
        ChatItem::Tool(call) => {
            return tool_history::text(call)
                .and_then(|text| markdown::markdown_with_names(ui, &text, cx.names, cx.base));
        }
        ChatItem::CommandOutput(text) => markdown::code_block(ui, "Output", text),
        ChatItem::Permission(card) => permission::card(ui, card, cx.names, actions),
        ChatItem::Notice(text) => full(
            ui.label(
                RichText::new(text)
                    .small()
                    .italics()
                    .color(t.p.text_tertiary),
            ),
        ),
        ChatItem::System(text) => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                kit::icon_text(ui, icons::GEAR, 13.0, t.p.accent_text);
                full(kit::text(ui, text, ty::SMALL, t.p.text_secondary));
            });
        }
        ChatItem::Error(text) => {
            kit::callout(ui, Tone::Danger, icons::WARNING_CIRCLE, |ui| {
                full(kit::text(ui, text, ty::UI, t.p.text));
            });
        }
    }
    None
}

/// A message an agent sent the King, marked as not from the user.
fn inbox_card(
    ui: &mut Ui,
    message: &crate::king_inbox::InboxMessage,
    when: Option<&(String, String)>,
    cx: &Cx<'_>,
) -> Option<NodeId> {
    let t = tokens::of(ui);
    let mut selected = None;
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::SM;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::avatar(ui, Face::Icon(icons::ROBOT), Tone::Info, 20.0);
            kit::text(ui, &message.label, ty::LABEL, t.p.text);
            kit::pill(ui, Tone::Neutral, false, &message.kind);
            if let Some(id) = &message.node_id {
                let node = NodeId(id.clone());
                let font = ty::SMALL.weight(Weight::Medium).resolve(ui.ctx());
                if let Some(name) = (cx.names)(&node)
                    && markdown::node_link(ui, RichText::new(name).font(font), &node).clicked()
                {
                    selected = Some(node);
                }
            }
            if !message.delivered {
                kit::pill(ui, Tone::Warning, false, "queued");
            }
            if let Some((short, full)) = when {
                kit::text_line(ui, short, ty::SMALL, t.p.text_tertiary).on_hover_text(full);
            }
        });
        selected = markdown::markdown_with_names(ui, &message.message, cx.names, cx.base)
            .or(selected.take());
        if let Some(url) = &message.url {
            link_ui(ui, RichText::new(url), url);
        }
        kit::text(
            ui,
            &crate::user::fill("From an agent · not {user}'s instructions"),
            ty::SMALL,
            t.p.text_tertiary,
        );
    });
    selected
}

/// The reply's spoken line (`<say>…</say>`): a tinted summary above the rest.
fn say_line(ui: &mut Ui, say: &str, cx: &Cx<'_>) -> Option<NodeId> {
    let mut selected = None;
    kit::callout(ui, Tone::Accent, icons::SPEAKER_HIGH, |ui| {
        selected = markdown::markdown_with_labels(ui, say, cx.names, cx.base, cx.labels);
    });
    selected
}

/// Whether the body font draws the character `c` rather than the replacement glyph.
pub fn can_draw(ui: &Ui, c: &str) -> bool {
    /// What egui draws for a missing glyph.
    const REPLACEMENT: char = '◻';
    let font = TextStyle::Body.resolve(ui.style());
    ui.ctx().fonts_mut(|f| {
        if f.has_glyphs(&font, c) {
            return true;
        }
        // `has_glyphs` is also false for anything in the replacement glyph's own face (the
        // emoji font), so compare the drawn glyph's size with the replacement's (a glyph
        // that happens to match it counts as missing).
        let galley = f.layout_no_wrap(format!("{c}{REPLACEMENT}"), font, egui::Color32::WHITE);
        let glyphs: Vec<_> = galley.rows.iter().flat_map(|r| &r.row.glyphs).collect();
        matches!(glyphs.as_slice(), [a, b]
            if a.uv_rect.size != b.uv_rect.size)
    })
}

/// A voice message's bubble text: the mic icon, then the message.
pub fn voice_bubble_text(text: &str) -> String {
    format!("{} {text}", icons::MIC)
}

/// Whether a user message is long enough to offer a collapse toggle.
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

/// The user's message: a right-aligned neutral bubble; `when` shows on hover.
fn user_bubble(ui: &mut Ui, text: &str, when: Option<String>) {
    let t = tokens::of(ui);
    let long = is_long(text);
    let id = ui.id().with("expanded");
    let mut expanded = long && ui.data(|d| d.get_temp::<bool>(id).unwrap_or(true));
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let max = (ui.available_width() * 0.82).max(120.0);
        let frame = egui::Frame::new()
            .fill(t.p.active)
            .corner_radius(CornerRadius {
                nw: radius::XL,
                ne: radius::XL,
                sw: radius::XL,
                se: radius::XS,
            })
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_max_width(max - 28.0);
                // The bubble sits on the right; its lines read left to right.
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    if long && !expanded {
                        bubble_text(ui, &collapsed(text));
                    } else {
                        bubble_text(ui, text);
                    }
                    if long {
                        let label = if expanded { "Show less" } else { SHOW_MORE };
                        let label = RichText::new(label)
                            .small()
                            .color(ui.visuals().hyperlink_color);
                        if ui.link(label).clicked() {
                            expanded = !expanded;
                            ui.data_mut(|d| d.insert_temp(id, expanded));
                        }
                    }
                });
            });
        if let Some(when) = when {
            frame.response.on_hover_text(when);
        }
    });
}

/// A user message's text, its web links clickable.
fn bubble_text(ui: &mut Ui, text: &str) {
    let mut spans = Vec::new();
    push_plain(&mut spans, text, &|_| None, false);
    markdown::body_paragraph(ui, &spans);
}

mod chrome;
mod composer;
pub use chrome::king_menu;
mod markdown;
mod permission;
mod shell_suggestions;
mod tool_history;
mod tools;
#[cfg(test)]
use markdown::{Block, Span, parse_blocks, parse_spans};
pub use markdown::{
    PreparedMarkdown, is_web_url, markdown, markdown_with_base, markdown_with_names, trim_url,
};
use markdown::{link_ui, looks_like_node, push_plain};

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::chat::protocol::{PermissionRequest, parse_line};

    fn any_node(_: &NodeId) -> bool {
        true
    }

    /// Every node id names a node, shown by its id.
    fn any_name(id: &NodeId) -> Option<String> {
        Some(id.0.clone())
    }

    fn node(id: &str) -> Span {
        Span::Node {
            id: NodeId(id.into()),
            name: id.into(),
        }
    }

    #[test]
    fn long_user_prose_is_visible_by_default() {
        let message = format!(
            "{}Last line stays visible.",
            "A line of Karl's prose.\n".repeat(20)
        );
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            user_bubble(ui, &message, None)
        });
        out.textures_delta.clear();
        let text = crate::ui::test_util::texts(&out).join("\n");
        assert!(text.contains("Last line stays visible."));
        assert!(text.contains("Show less"));
    }

    #[test]
    fn quotes_and_italic_are_not_literal_markup() {
        assert_ne!(
            parse_blocks("> quote"),
            vec![Block::Paragraph(vec![Span::Plain("> quote".into())])]
        );
        assert_ne!(
            parse_spans("*italic*", &any_name),
            vec![Span::Plain("*italic*".into())]
        );
    }

    #[test]
    fn spans_find_code_bold_and_nodes() {
        let spans = parse_spans(
            "**2** stalled: `term:term_ab-1`, sub:s1:a2. and `x`",
            &any_name,
        );
        assert_eq!(
            spans,
            vec![
                Span::Bold("2".into()),
                Span::Plain(" stalled: ".into()),
                node("term:term_ab-1"),
                Span::Plain(", ".into()),
                node("sub:s1:a2"),
                Span::Plain(". and ".into()),
                Span::Code("x".into()),
            ]
        );
        // Unknown nodes stay text; unmatched markers are literal.
        let none = |_: &NodeId| None;
        assert_eq!(
            parse_spans("`term:term_1` term:term_2 **open", &none),
            vec![
                Span::Code("term:term_1".into()),
                Span::Plain(" term:term_2 **open".into()),
            ]
        );
        assert_eq!(
            parse_spans("determ:x", &any_name),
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
                &any_name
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
                &any_name
            ),
            vec![
                Span::Code("gh pr view ".into()),
                link("http://x.io/1", true),
                Span::Plain(" ".into()),
                node("term:term_1"),
                Span::Plain(" (".into()),
                link("https://a.b/c", false),
                Span::Plain(")".into()),
            ]
        );
        // Only http(s) links; stray brackets and non-web schemes stay text.
        assert_eq!(
            parse_spans(
                "[x](javascript:alert(1)) [a] ftp://h xhttps://h https://",
                &any_name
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
                let cx = Cx {
                    names: &|_| None,
                    labels: &[],
                    base: None,
                    voice: Voice::agent(None),
                };
                item_ui(ui, &item, None, &cx, &mut vec![]);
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
            assert_eq!(parse_spans(raw, &any_name)[0], link(want, false), "{raw}");
        }
        assert!(is_web_url("HTTPS://a.io"));
        assert!(!is_web_url("mailto:a@b.io"));
        assert!(!is_web_url("hidden→excludes"));
        assert!(parse_spans("hidden→excludes", &any_name).len() == 1);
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
        assert!(
            matches!(transcript.tool_calls().next(), Some(c) if c.result.as_ref().is_some_and(|r| !r.is_error))
        );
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
                            node_labels: &[],
                            node_name: &|id| {
                                (id.as_str() == "term:term_1").then(|| "Dvalin".into())
                            },
                            auto_mode,
                            speak_replies: auto_mode,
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
                        node_labels: &[],
                        node_name: &any_name,
                        auto_mode: false,
                        speak_replies: false,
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
                        node_labels: &[],
                        node_name: &any_name,
                        auto_mode: false,
                        speak_replies: false,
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
                        node_labels: &[],
                        node_name: &any_name,
                        auto_mode,
                        speak_replies: false,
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
                            header = tools::tool_row(ui, egui::Id::new("test"), &call).rect;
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
            text.contains("Reported to Karl\nResearch is done"),
            "{text}"
        );
        assert!(!text.contains("receipt-secret"), "{text}");
        assert!(!text.contains("Response"), "{text}");
    }

    #[test]
    fn auto_mode_shows_hint_notice_and_markers() {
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

        let (_, on) = draw(&t, true, Vec::new());
        assert!(
            on.contains("send_to_agent") && on.contains("\nauto\n"),
            "{on}"
        );
        assert!(on.contains(AUTO_HINT), "{on}");
        assert!(
            on.contains("Auto mode on: the King's actions run without asking"),
            "{on}"
        );

        let (_, off) = draw(&Transcript::default(), false, Vec::new());
        // Auto mode is reachable through the composer and dock menus.
        assert!(
            off.contains("New chat"),
            "composer actions remain visible: {off}"
        );
        assert!(!off.contains(AUTO_HINT), "{off}");
    }

    /// The footer shows the context percent; past 80% Compact and New chat are offered.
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
        let marker = icons::SPEAKER_HIGH.to_string();
        assert!(text.contains(&marker), "{text}");
        assert!(text.contains("Details"), "{text}");
        assert!(text.contains("Plain reply, no tags."), "{text}");
        assert!(text.contains("Still stream"), "{text}");
        let say_at = text.find("Two agents").unwrap();
        let details_at = text.find("Details").unwrap();
        assert!(say_at < details_at, "the say-line comes first: {text}");
        assert_eq!(text.matches(&marker).count(), 2, "{text}");
    }

    #[test]
    fn can_draw_tells_missing_glyphs() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(can_draw(ui, "a"));
            assert!(!can_draw(ui, "\u{10FFFD}"), "a private-use char is missing");
        });
        output.textures_delta.clear();
    }

    /// A node with no name in the snapshot stays code.
    #[test]
    fn node_references_show_the_dwarf_name_and_select_it() {
        let names =
            |id: &NodeId| (id.as_str() == "term:w-tax").then(|| "Dvalin Copperkey".to_owned());
        let text = "`term:w-tax` asks, term:w-tax again; `term:gone` is code";
        let clicked = crate::ui::test_util::click_label("Dvalin Copperkey", |ui| {
            markdown_with_names(ui, text, &names, None)
        });
        assert_eq!(clicked, Some(NodeId("term:w-tax".into())));
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            markdown_with_names(ui, text, &names, None);
        });
        output.textures_delta.clear();
        let texts = crate::ui::test_util::texts(&output);
        assert_eq!(
            texts.iter().filter(|t| *t == "Dvalin Copperkey").count(),
            2,
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t == "term:gone"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("term:w-tax")), "{texts:?}");
    }

    /// Consecutive tool calls share one row; a reply after them stays in their turn.
    #[test]
    fn tool_runs_group_into_one_row_and_a_turn_has_one_speaker_line() {
        let read = ChatItem::Tool(ToolCall {
            id: "a".into(),
            name: "Read".into(),
            input: None,
            result: None,
            auto: false,
        });
        let bash = ChatItem::Tool(ToolCall {
            id: "b".into(),
            name: "Bash".into(),
            input: None,
            result: None,
            auto: false,
        });
        let user = ChatItem::User("Status?".into());
        let reply = ChatItem::Assistant {
            text: "All fine.".into(),
            streaming: false,
        };
        let empty = ChatItem::Assistant {
            text: String::new(),
            streaming: false,
        };
        let items: Vec<(usize, &ChatItem)> = [&user, &read, &empty, &bash, &reply, &user, &reply]
            .into_iter()
            .enumerate()
            .collect();
        let rows = rows(&items, true);
        let shape: Vec<_> = rows
            .iter()
            .map(|row| match row {
                Row::Item(_, ChatItem::User(_)) => "user".to_owned(),
                Row::Item(_, ChatItem::Assistant { .. }) => "reply".to_owned(),
                Row::Tools(calls, first) => format!("tools {} from {first}", calls.len()),
                Row::Thinking => "thinking".to_owned(),
                Row::Item(..) => "other".to_owned(),
            })
            .collect();
        assert_eq!(
            shape,
            [
                "user",
                "tools 2 from 1",
                "reply",
                "user",
                "reply",
                "thinking"
            ]
        );
        assert_eq!(turn_starts(&rows), [false, true, false, false, true, false]);
    }

    #[test]
    fn tool_groups_start_folded_and_toggle_from_the_header() {
        let mut t = Transcript::default();
        t.push_user("Status?");
        for (id, name) in [("a", "Read"), ("b", "Bash")] {
            t.items.push(ChatItem::Tool(ToolCall {
                id: id.into(),
                name: name.into(),
                input: None,
                result: None,
                auto: false,
            }));
        }
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut state = ChatPanelState::default();
        let mut frame = |events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    chat_ui(
                        ui,
                        &mut state,
                        ChatView {
                            transcript: &t,
                            state: &SessionState::Ready,
                            node_labels: &[],
                            node_name: &any_name,
                            auto_mode: false,
                            speak_replies: false,
                        },
                    );
                },
            );
            output.textures_delta.clear();
            output
        };
        frame(vec![]);
        let folded = frame(vec![]);
        assert!(crate::ui::test_util::text_center(&folded, "Bash").is_none());
        let at = crate::ui::test_util::text_center(&folded, "2 tool calls · 2 running")
            .expect("group header");
        frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }]);
        }
        let open = frame(vec![]);
        assert!(crate::ui::test_util::text_center(&open, "2 tool calls · 2 running").is_some());
        assert!(crate::ui::test_util::text_center(&open, "Bash").is_some());
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }]);
        }
        assert!(crate::ui::test_util::text_center(&frame(vec![]), "Bash").is_none());
    }

    #[test]
    fn list_items_sit_a_line_apart_and_code_is_a_rounded_chip() {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            markdown(ui, "- one\n- two `code`\n- three", &|_| false);
        });
        output.textures_delta.clear();
        let top = |label: &str| {
            crate::ui::test_util::text_center(&output, label)
                .unwrap_or_else(|| panic!("{label}"))
                .y
        };
        let line = markdown::line_height(13.0);
        let pitch = top("two ") - top("one");
        assert!(
            (pitch - line - markdown::ITEM_GAP).abs() < 1.0,
            "pitch {pitch}"
        );
        let code = crate::ui::test_util::text_center(&output, "code").unwrap();
        let chip = crate::ui::test_util::shapes(&output)
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Rect(r) if r.rect.contains(code) => Some(r.clone()),
                _ => None,
            })
            .expect("chip behind the code");
        assert_eq!(chip.corner_radius, egui::CornerRadius::same(radius::XS));
    }

    #[test]
    fn reverse_names_exclude_ambiguous_short_generic_and_non_live_labels() {
        let mut snapshot = ClanSnapshot::default();
        snapshot.add_king();
        let template = snapshot.nodes[0].clone();
        for (i, label) in [
            "Sigurd",
            "Sigurd Keyreader",
            "Duplicate Name",
            "Duplicate Name",
            "Axe",
            "Envoy",
            "Codex ready",
            "",
            "Gone Dwarf",
            "Parked Dwarf",
            "Released Dwarf",
            "Tóva Flint",
        ]
        .iter()
        .enumerate()
        {
            let mut node = template.clone();
            node.kind = crate::model::NodeKind::Terminal;
            node.id = NodeId::terminal(&i.to_string());
            node.label = (*label).into();
            node.live = *label != "Gone Dwarf";
            node.parked_at_ms = (*label == "Parked Dwarf").then_some(1);
            node.released_at_ms = (*label == "Released Dwarf").then_some(1);
            snapshot.nodes.push(node);
        }
        assert_eq!(
            node_labels(Some(&snapshot))
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            vec!["Sigurd Keyreader", "Tóva Flint", "Sigurd"]
        );
        assert!(node_labels(None).is_empty());
    }

    #[test]
    fn only_assistant_prose_auto_links_dwarf_labels() {
        let labels = vec![("Sigurd Keyreader".into(), NodeId::terminal("sigurd"))];
        for assistant in [false, true] {
            let item = if assistant {
                ChatItem::Assistant {
                    text: "Sigurd Keyreader".into(),
                    streaming: false,
                }
            } else {
                ChatItem::User("Sigurd Keyreader".into())
            };
            let selected = crate::ui::test_util::click_label("Sigurd Keyreader", |ui| {
                item_ui(
                    ui,
                    &item,
                    None,
                    &Cx {
                        names: &any_name,
                        labels: &labels,
                        base: None,
                        voice: Voice::agent(Some("King")),
                    },
                    &mut vec![],
                )
            });
            assert_eq!(selected, assistant.then(|| NodeId::terminal("sigurd")));
        }
    }

    #[test]
    fn spoken_summary_mentions_select_the_node_with_or_without_a_body() {
        let labels = vec![("Sigurd Keyreader".into(), NodeId::terminal("sigurd"))];
        for body in ["", "\n\nThe work is ready."] {
            let item = ChatItem::Assistant {
                text: format!("<say>Sigurd Keyreader</say>{body}"),
                streaming: false,
            };
            let selected = crate::ui::test_util::click_label("Sigurd Keyreader", |ui| {
                item_ui(
                    ui,
                    &item,
                    None,
                    &Cx {
                        names: &any_name,
                        labels: &labels,
                        base: None,
                        voice: Voice::agent(Some("King")),
                    },
                    &mut vec![],
                )
            });
            assert_eq!(selected, Some(NodeId::terminal("sigurd")));
        }
    }

    #[test]
    fn node_names_use_the_label_and_fall_back_to_the_handle() {
        let mut snapshot = crate::model::ClanSnapshot::default();
        snapshot.add_king();
        let king = snapshot.nodes[0].clone();
        for (handle, label) in [("w-tax", "Dvalin Copperkey"), ("w-blank", " ")] {
            let mut node = king.clone();
            node.kind = crate::model::NodeKind::Worker;
            node.id = NodeId::terminal(handle);
            node.label = label.into();
            snapshot.nodes.push(node);
        }
        snapshot.add_king();
        let names = node_names(Some(&snapshot));
        assert_eq!(
            names(&NodeId::terminal("w-tax")).as_deref(),
            Some("Dvalin Copperkey")
        );
        assert_eq!(
            names(&NodeId::terminal("w-blank")),
            Some(NodeId::terminal("w-blank").0)
        );
        assert_eq!(names(&NodeId::terminal("gone")), None);
        assert_eq!(node_names(None)(&NodeId::terminal("w-tax")), None);
    }

    /// The composer and footer controls ask for their actions.
    #[test]
    fn pane_controls_ask_for_their_actions() {
        // The bottom panel takes its height in the second frame, so settle before clicking.
        let click = |labels: &[&str], running: bool| {
            let mut transcript = Transcript::default();
            transcript.running = running;
            let ctx = egui::Context::default();
            let mut state = ChatPanelState::default();
            let mut time = 0.0;
            let mut frame = |events: Vec<egui::Event>| {
                time += 1.0 / 60.0;
                let input = egui::RawInput {
                    events,
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, 900.0),
                    )),
                    ..Default::default()
                };
                let mut actions = Vec::new();
                let mut output = ctx.run_ui(input, |ui| {
                    actions = chat_ui(
                        ui,
                        &mut state,
                        ChatView {
                            transcript: &transcript,
                            state: &SessionState::Ready,
                            node_labels: &[],
                            node_name: &any_name,
                            auto_mode: false,
                            speak_replies: false,
                        },
                    );
                });
                output.textures_delta.clear();
                (actions, output)
            };
            let mut actions = Vec::new();
            for label in labels {
                frame(vec![]);
                let (_, output) = frame(vec![]);
                let at = crate::ui::test_util::text_center(&output, label)
                    .unwrap_or_else(|| panic!("{label:?} is not drawn"));
                let button = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                frame(vec![egui::Event::PointerMoved(at)]);
                frame(vec![button(true)]);
                actions = frame(vec![button(false)]).0;
            }
            actions
        };
        let glyph = |c: char| c.to_string();
        assert_eq!(click(&[&glyph(icons::MIC)], false), [ChatAction::Dictate]);
        assert_eq!(
            click(&[&glyph(icons::COMMAND)], false),
            [ChatAction::OpenPalette]
        );
        assert_eq!(
            click(&["Speak replies off"], false),
            [ChatAction::ToggleSpeakReplies]
        );
        assert_eq!(
            click(&[&glyph(icons::DOTS), "Auto mode"], false),
            [ChatAction::SetAutoMode(true)]
        );
        assert_eq!(click(&[&glyph(icons::STOP)], true), [ChatAction::Interrupt]);
        assert_eq!(
            click(&[&glyph(icons::DOTS), "Compact conversation"], false),
            [ChatAction::Compact]
        );
    }

    #[test]
    fn transcripts_show_the_names_they_are_given() {
        let mut view = TranscriptView::new("fixture.jsonl".into());
        view.loaded = true;
        view.transcript.items.push(ChatItem::Assistant {
            text: "`term:w-tax` waits".into(),
            streaming: false,
        });
        let names =
            |id: &NodeId| (id.as_str() == "term:w-tax").then(|| "Dvalin Copperkey".to_owned());
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                transcript_conversation_with_names(ui, "t", Some(&mut view), false, &names, None);
            });
            output.textures_delta.clear();
            texts = crate::ui::test_util::texts(&output);
        }
        assert!(texts.iter().any(|t| t == "Dvalin Copperkey"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("term:w-tax")), "{texts:?}");
    }

    #[test]
    fn new_chat_stays_visible_and_clickable_beside_narrow_busy_composers() {
        for width in [320.0, 390.0, 900.0] {
            for running in [false, true] {
                let mut transcript = scripted_transcript();
                transcript.running = running;
                transcript.model = Some("claude-opus-4-6-long-model-name".into());
                transcript.context_tokens = Some(150_000);
                transcript.context_window = Some(200_000);
                let ctx = egui::Context::default();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 600.0));
                let mut state = ChatPanelState::default();
                let mut frame = |events| {
                    let mut actions = Vec::new();
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            actions = chat_ui(
                                ui,
                                &mut state,
                                ChatView {
                                    transcript: &transcript,
                                    state: &SessionState::Ready,
                                    node_labels: &[],
                                    node_name: &any_name,
                                    speak_replies: false,
                                    auto_mode: true,
                                },
                            );
                        },
                    );
                    output.textures_delta.clear();
                    (output, actions)
                };
                frame(vec![]);
                let (output, actions) = frame(vec![]);
                assert!(actions.is_empty());
                let at = crate::ui::test_util::visible_text_center(&output, "New chat")
                    .expect("composer button is drawn without opening a menu");
                assert!(
                    screen.contains(at) && at.y > 400.0,
                    "button outside composer: {at:?}"
                );
                let click = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(vec![egui::Event::PointerMoved(at), click(true)]);
                let (_, actions) = frame(vec![click(false)]);
                assert_eq!(actions, vec![ChatAction::NewChat]);
            }
        }
    }

    /// Identity stays in the footer even without dock chrome; the former top row is gone.
    #[test]
    fn identity_and_live_state_stay_below_the_conversation() {
        use crate::ui::test_util::visible_text_center;
        let ctx = egui::Context::default();
        let mut panel = ChatPanelState::default();
        let mut transcript = Transcript::default();
        transcript
            .items
            .push(ChatItem::User("First message".into()));
        for (state, running, label) in [
            (SessionState::Ready, false, "ready"),
            (SessionState::Ready, true, "running"),
            (SessionState::Starting, false, "starting…"),
            (
                SessionState::Unavailable("Session offline".into()),
                false,
                "unavailable",
            ),
            (SessionState::Stopped, false, "stopped"),
            (
                SessionState::Crashed {
                    reason: "test crash".into(),
                    retry_in: std::time::Duration::from_secs(3),
                },
                false,
                "crashed",
            ),
        ] {
            transcript.running = running;
            let mut output = None;
            for _ in 0..3 {
                output = Some(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(390.0, 600.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        chat_ui(
                            ui,
                            &mut panel,
                            ChatView {
                                transcript: &transcript,
                                state: &state,
                                node_labels: &[],
                                node_name: &any_name,
                                auto_mode: false,
                                speak_replies: false,
                            },
                        );
                    },
                ));
                output.as_mut().unwrap().textures_delta.clear();
            }
            let output = output.unwrap();
            let name = visible_text_center(&output, "King").expect("visible footer identity");
            let status = visible_text_center(&output, label).expect("visible live state");
            assert!(name.y > 560.0 && status.y > 560.0);
            assert!(visible_text_center(&output, "First message").unwrap().y < 100.0);
        }
    }

    #[test]
    fn king_menu_keeps_new_chat_compact_and_auto_reachable() {
        for (label, action) in [
            ("New chat", ChatAction::NewChat),
            ("Compact conversation", ChatAction::Compact),
            ("Auto mode", ChatAction::SetAutoMode(true)),
        ] {
            assert_eq!(
                crate::ui::test_util::click_label(label, |ui| {
                    king_menu(ui, &SessionState::Ready, false, false)
                }),
                Some(action)
            );
        }
        assert_eq!(
            crate::ui::test_util::click_label("Compact conversation", |ui| {
                king_menu(ui, &SessionState::Ready, true, false)
            }),
            None
        );
    }
}
