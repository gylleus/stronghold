//! Terminal panel: the selected node's info, live screen and input box.

mod prompt_card;
mod scrollback;

use std::collections::HashMap;

use eframe::egui;

use crate::actions::{Action, ActionId, ActionResult, Key};
use crate::claude::Usage;
use crate::detect::{PromptKind, detect_prompt};
use crate::model::{Node, NodeId, NodeKind, NodeState};
use crate::orca::{Terminal, TerminalInput, TerminalStatus};
use crate::poller::ScreenUpdate;
use crate::suggest::Suggestion;
use crate::ui::chat::TranscriptView;
use crate::ui::icons;
use crate::ui::kit::{self, Kind};
use crate::ui::styled_view::styled_view;
use crate::ui::term_style::AgentKind;
use crate::ui::tokens::{self, Tone, height, radius, space, ty};

/// Columns the screen font is sized to fit in the panel width.
const TARGET_COLUMNS: f32 = 110.0;
const MIN_FONT_SIZE: f32 = 8.0;
const MAX_FONT_SIZE: f32 = 14.0;
/// Styled lines wrap, so they need not shrink as far as a fixed-column screen.
const STYLED_MIN_FONT_SIZE: f32 = 10.5;

/// A second Interrupt click within this window confirms it.
pub const INTERRUPT_CONFIRM_MS: i64 = 2_000;
/// How long a sent action's confirmation stays visible.
const OK_STATUS_MS: i64 = 4_000;
/// Height of one status line under the composer.
const STATUS_ROW_HEIGHT: f32 = 16.0;
/// The reply box grows to this many lines, then scrolls.
const COMPOSER_MAX_ROWS: usize = 6;

/// What the user did in the panel this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerminalPanelResponse {
    /// The close (×) button was clicked.
    pub close: bool,
    /// "Close…" was clicked: ask to kill the node's session.
    pub close_session: bool,
    /// "Whip" was clicked: nudge the node now.
    pub whip: bool,
    /// "📞 Talk" was clicked: open a voice call with the node.
    pub call: bool,
    /// Actions to run; the caller submits each and reports the id via
    /// [`InputPanelState::submitted`].
    pub requests: Vec<ActionRequest>,
    /// Open a PR through the review queue's browser action.
    pub review: Option<crate::ui::review::ReviewAction>,
    /// A node link in the conversation was clicked.
    pub select: Option<NodeId>,
}

/// What an input action was, for status text and draft handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    /// The draft, with Enter.
    Text,
    /// A reviewed agent suggestion; it must not clear an unrelated draft.
    SuggestedCommand,
    Answer,
    Enter,
    Escape,
    Navigation(Key),
    Interrupt,
    /// Open in Orca.
    Open,
}

impl InputKind {
    fn done_label(self) -> String {
        match self {
            InputKind::Answer => "Sent, waiting for the agent…".into(),
            InputKind::Text | InputKind::SuggestedCommand => "sent".into(),
            InputKind::Enter => "Enter sent".into(),
            InputKind::Escape => "Esc sent".into(),
            InputKind::Navigation(_) => "key sent".into(),
            InputKind::Interrupt => "interrupt sent".into(),
            InputKind::Open => "opened in Orca".into(),
        }
    }

    fn failed_label(self) -> &'static str {
        match self {
            InputKind::Open => "open in Orca failed",
            _ => "send failed",
        }
    }
}

/// An action the panel wants run.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionRequest {
    pub action: Action,
    pub kind: InputKind,
}

impl ActionRequest {
    fn send(handle: &str, kind: InputKind, input: TerminalInput) -> Self {
        Self {
            action: Action::Send {
                handle: handle.to_owned(),
                input,
            },
            kind,
        }
    }

    pub fn open(handle: &str) -> Self {
        Self {
            action: Action::Switch {
                handle: handle.to_owned(),
            },
            kind: InputKind::Open,
        }
    }
}

/// Last action outcome shown under the input box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputStatus {
    Pending(InputKind),
    Ok { kind: InputKind, at_ms: i64 },
    Err { kind: InputKind, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AnswerStatus {
    outcome: crate::prompt::AnswerOutcome,
    fingerprint: crate::prompt::Fingerprint,
    answer: crate::prompt::Answer,
    at_ms: i64,
    active: bool,
}

/// Interrupt needs two clicks on the same terminal within [`INTERRUPT_CONFIRM_MS`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterruptGuard {
    armed: Option<(String, i64)>,
}

impl InterruptGuard {
    /// Registers a click; `true` means "confirmed, send it now".
    pub fn click(&mut self, handle: &str, now_ms: i64) -> bool {
        if self.is_armed(handle, now_ms) {
            self.armed = None;
            true
        } else {
            self.armed = Some((handle.to_owned(), now_ms));
            false
        }
    }

    pub fn is_armed(&self, handle: &str, now_ms: i64) -> bool {
        self.armed.as_ref().is_some_and(|(h, at)| {
            h == handle && (0..=INTERRUPT_CONFIRM_MS).contains(&(now_ms - at))
        })
    }
}

/// A queued action the panel waits on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    handle: String,
    kind: InputKind,
    /// The draft as sent, for [`InputKind::Text`].
    sent_draft: Option<String>,
    queued_ms: i64,
}

/// Input box state kept across frames and selection changes: drafts and statuses per
/// terminal handle, in-flight actions and the interrupt guard.
#[derive(Debug)]
pub struct InputPanelState {
    pub messages: Option<crate::ui::messages::Panel>,
    drafts: HashMap<String, String>,
    statuses: HashMap<String, InputStatus>,
    answers: HashMap<String, AnswerStatus>,
    pending: HashMap<ActionId, Pending>,
    pub interrupt: InterruptGuard,
    /// Show the terminal's live screen instead of the conversation.
    pub show_screen: bool,
    pub show_scrollback: bool,
    pub summary_collapsed: bool,
    scrollback: scrollback::Scrollback,
    /// Bound to the terminal selected when the suggestion was clicked.
    command_review: Option<(String, String)>,
    prompt_text: HashMap<(String, String, u32), String>,
    /// Replies suggested for dwarves' open questions, by terminal handle.
    suggestions: HashMap<String, Suggestion>,
    /// When the question was asked whose reply was already sent, by terminal handle.
    replied: HashMap<String, i64>,
}

impl Default for InputPanelState {
    fn default() -> Self {
        Self {
            messages: None,
            drafts: HashMap::new(),
            statuses: HashMap::new(),
            answers: HashMap::new(),
            pending: HashMap::new(),
            interrupt: InterruptGuard::default(),
            show_screen: false,
            show_scrollback: false,
            summary_collapsed: true,
            scrollback: scrollback::Scrollback::default(),
            command_review: None,
            prompt_text: HashMap::new(),
            suggestions: HashMap::new(),
            replied: HashMap::new(),
        }
    }
}

impl InputPanelState {
    pub fn with_messages() -> Self {
        Self {
            messages: Some(Default::default()),
            ..Self::default()
        }
    }

    pub fn set_suggestions(&mut self, suggestions: HashMap<String, Suggestion>) {
        self.suggestions = suggestions;
    }

    /// The reply suggested for `handle`, until one was sent.
    fn suggestion(&self, handle: &str) -> Option<&str> {
        let s = self.suggestions.get(handle)?;
        (self.replied.get(handle) != Some(&s.at_ms)).then_some(s.text.as_str())
    }

    pub fn review_command(&mut self, handle: String, command: String) {
        self.show_screen = false;
        if let Some(panel) = self.messages.as_mut() {
            panel.set_active(false);
        }
        self.command_review = Some((handle, command));
    }

    pub fn draft(&self, handle: &str) -> &str {
        self.drafts.get(handle).map_or("", String::as_str)
    }

    pub fn draft_mut(&mut self, handle: &str) -> &mut String {
        self.drafts.entry(handle.to_owned()).or_default()
    }

    pub fn status(&self, handle: &str) -> Option<&InputStatus> {
        self.statuses.get(handle)
    }

    /// Whether a text send for `handle` is still in flight.
    pub fn text_pending(&self, handle: &str) -> bool {
        self.text_sends(handle).next().is_some()
    }

    pub fn text_sends<'a>(&'a self, handle: &'a str) -> impl Iterator<Item = (ActionId, i64)> + 'a {
        self.pending.iter().filter_map(move |(id, p)| {
            (p.handle == handle && matches!(p.kind, InputKind::Text | InputKind::SuggestedCommand))
                .then_some((*id, p.queued_ms))
        })
    }

    fn answer_status(&self, handle: &str, now_ms: i64) -> Option<&AnswerStatus> {
        self.answers
            .get(handle)
            .filter(|status| status.active || now_ms - status.at_ms < OK_STATUS_MS)
    }

    /// A successful write only resolves attention after a newer read has no prompt.
    pub fn observe_prompt(&mut self, screen: &ScreenUpdate) -> bool {
        let Some(status) = self.answers.get_mut(&screen.handle) else {
            return false;
        };
        if !status.active || screen.error.is_some() || screen.read_at_ms <= status.at_ms {
            return false;
        }
        if screen.pending_prompt.as_ref().is_some_and(|p| {
            p.fingerprint == status.fingerprint && !prompt_card::selection_observed(status, p)
        }) {
            return false;
        }
        status.active = false;
        screen.pending_prompt.is_none() && status.outcome.complete() && status.outcome.sent > 0
    }

    /// Records that `request` was queued as `id`.
    pub fn submitted(&mut self, id: ActionId, request: &ActionRequest) {
        let handle = request.action.handle().to_owned();
        let sent_draft = match (&request.action, request.kind) {
            (
                Action::Send { .. } | Action::Shell { .. } | Action::CheckedSend { .. },
                InputKind::Text,
            ) => Some(self.draft(&handle).to_owned()),
            _ => None,
        };
        if sent_draft.is_some()
            && let Some(s) = self.suggestions.get(&handle)
        {
            self.replied.insert(handle.clone(), s.at_ms);
        }
        if request.kind == InputKind::Answer {
            self.answers.remove(&handle);
        } else {
            self.statuses
                .insert(handle.clone(), InputStatus::Pending(request.kind));
        }
        self.pending.insert(
            id,
            Pending {
                handle,
                kind: request.kind,
                sent_draft,
                queued_ms: crate::control::server::now_ms(),
            },
        );
    }

    /// Applies a finished action. A successful text send clears the draft unless it was edited
    /// meanwhile; a failure keeps it. Returns `true` for a successful send (the screen is worth
    /// re-reading).
    pub fn on_result(&mut self, result: &ActionResult, now_ms: i64) -> bool {
        let Some(pending) = self.pending.remove(&result.id) else {
            return false;
        };
        if let Action::AnswerPrompt {
            fingerprint,
            answer,
            ..
        } = &result.action
        {
            self.answers.insert(
                pending.handle,
                AnswerStatus {
                    outcome: result.prompt_outcome.clone().unwrap_or(
                        crate::prompt::AnswerOutcome {
                            sent: 0,
                            total: 0,
                            refusal: Some(crate::prompt::Refusal::DeliveryUnknown),
                        },
                    ),
                    fingerprint: fingerprint.clone(),
                    answer: answer.clone(),
                    at_ms: now_ms,
                    active: true,
                },
            );
            return false;
        }
        let status = match &result.outcome {
            Ok(()) => {
                if let Some(sent) = &pending.sent_draft
                    && self.draft(&pending.handle) == sent
                {
                    self.drafts.remove(&pending.handle);
                }
                InputStatus::Ok {
                    kind: pending.kind,
                    at_ms: now_ms,
                }
            }
            Err(message) => InputStatus::Err {
                kind: pending.kind,
                message: message.clone(),
            },
        };
        // Only the newest action's outcome is shown.
        let newer_pending = self
            .pending
            .values()
            .any(|p| p.handle == pending.handle && p.kind != InputKind::Answer);
        if !newer_pending {
            self.statuses.insert(pending.handle.clone(), status);
        }
        result.outcome.is_ok()
            && matches!(result.action, Action::Send { .. } | Action::Shell { .. })
    }
}

/// Why input to `terminal` is disabled, or `None` if it can be sent to.
pub fn input_block_reason(
    terminal: Option<&Terminal>,
    screen: Option<&ScreenUpdate>,
) -> Option<&'static str> {
    let Some(terminal) = terminal else {
        return Some("The terminal is not live in Orca.");
    };
    if !terminal.connected {
        return Some("The terminal is disconnected.");
    }
    if !terminal.writable {
        return Some("Orca reports the terminal as not writable.");
    }
    if screen.is_some_and(|s| s.status == Some(TerminalStatus::Exited)) {
        return Some("The terminal's process has exited.");
    }
    None
}

/// Removes plain Enter presses (no Shift/Alt/Ctrl) from `events`, returning whether there was
/// one. Shift+Enter is left for the text box, which inserts a newline.
pub fn take_submit_enter(events: &mut Vec<egui::Event>) -> bool {
    let before = events.len();
    events.retain(|event| {
        !matches!(
            event,
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.shift && !modifiers.alt && !modifiers.ctrl
        )
    });
    events.len() != before
}

/// Input for the selected node's terminal, from the app.
pub struct PanelInput<'a> {
    pub state: &'a mut InputPanelState,
    /// The same live rows that drive the farm PR badges.
    pub review_rows: &'a [crate::review::view::ReviewRow],
    /// The node's row in `terminal list`, if live.
    pub terminal: Option<&'a Terminal>,
    /// Last sampled prompt kind, used until the selected terminal has a live screen.
    pub sampled_prompt: Option<&'a PromptKind>,
    pub sampled_pending: Option<&'a crate::prompt::PendingPrompt>,
    pub prompt_transcript: Option<&'a crate::prompt::TranscriptRef>,
    /// The agent's conversation read from its session transcript, when it has one (Claude
    /// or Codex agents mapped to a session).
    pub conversation: Option<&'a mut TranscriptView>,
    /// The name of a node in the current snapshot (only those become links), see
    /// [`crate::ui::chat::node_names`].
    pub names: &'a dyn Fn(&NodeId) -> Option<String>,
}

/// The terminal whose screen should be polled for `node`: live terminals only (not dead
/// workers or subagents).
pub fn watch_handle(node: &Node) -> Option<&str> {
    if !node.live || node.kind == NodeKind::Subagent {
        return None;
    }
    node.terminal_handle.as_deref()
}

/// The details column for `node`: its label, Close… and attributes. Open in Orca
/// sits in the conversation footer instead.
pub fn details_panel(
    ui: &mut egui::Ui,
    node: &Node,
    card: Option<&crate::orca::spawn::Worktree>,
    screen: Option<&ScreenUpdate>,
    usage: Option<&Usage>,
    now_ms: i64,
    earlier_attempts: &[&Node],
) -> TerminalPanelResponse {
    let mut response = TerminalPanelResponse::default();
    let handle = watch_handle(node);
    let screen = screen.filter(|s| Some(s.handle.as_str()) == handle);

    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            response.close |= kit::icon_button(icons::X)
                .show(ui)
                .on_hover_text("Close (clears selection)")
                .clicked();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                kit::text(ui, &node.label, ty::TITLE, t.p.text);
            });
        });
    });
    ui.horizontal(|ui| {
        if node.kind != NodeKind::Subagent
            && kit::button(Kind::Danger, "Close…")
                .small()
                .show(ui)
                .on_hover_text("Kill this session in Orca (asks first) — x")
                .clicked()
        {
            response.close_session = true;
        }
        if crate::voice::call::callable(node)
            && kit::button(Kind::Secondary, "📞 Talk")
                .small()
                .show(ui)
                .on_hover_text(
                    "Voice call: the talk hotkey speaks to this dwarf, and its replies are read \
                     aloud in its own voice until you hang up",
                )
                .clicked()
        {
            response.call = true;
        }
    });
    ui.add_space(space::XS);
    if !earlier_attempts.is_empty() {
        ui.menu_button(
            format!(
                "{} earlier attempt{}",
                earlier_attempts.len(),
                if earlier_attempts.len() == 1 { "" } else { "s" }
            ),
            |ui| {
                ui.set_max_width(360.0);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (i, attempt) in earlier_attempts.iter().enumerate() {
                            if i > 0 {
                                kit::hairline(ui);
                            }
                            let status = attempt
                                .dispatch_status
                                .as_ref()
                                .map(ToString::to_string)
                                .or_else(|| attempt.worker_state.as_ref().map(ToString::to_string))
                                .unwrap_or_else(|| "ended".into());
                            ui.label(
                                egui::RichText::new(format!(
                                    "Attempt {} · {}",
                                    i + 1,
                                    status.replace('_', " ")
                                ))
                                .strong(),
                            );
                            ui.add(
                                egui::Label::new(
                                    attempt
                                        .preview
                                        .as_deref()
                                        .unwrap_or("No reason was retained for this attempt."),
                                )
                                .wrap(),
                            );
                        }
                    });
            },
        );
        ui.add_space(4.0);
    }
    if let Some(card) = card {
        super::worktree_card::show(ui, card, false);
        ui.add_space(4.0);
    }
    crate::status_summary::show_pane(ui, node, now_ms);
    attributes(ui, node, screen, handle.is_some(), usage, now_ms);
    response
}

/// ⌘O: show the selected terminal's tab in Orca.
const OPEN_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);

pub const FOCUS_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::L);

/// Called before any text edits draw. The caller supplies only an eligible selected terminal.
pub fn focus_input_shortcut(
    ctx: &egui::Context,
    handle: Option<&str>,
    state: &InputPanelState,
) -> bool {
    let Some(handle) = handle else {
        return false;
    };
    focus_text_input_shortcut(
        ctx,
        input_id(handle),
        state.draft(handle),
        state.command_review.is_some(),
    )
}

/// Consume the focus shortcut before widgets edit text, preserving the draft.
pub fn focus_text_input_shortcut(
    ctx: &egui::Context,
    id: egui::Id,
    draft: &str,
    blocked: bool,
) -> bool {
    if blocked
        || ctx.memory(|m| m.top_modal_layer().is_some())
        || egui::Popup::is_any_open(ctx)
        || !ctx.input_mut(|i| i.consume_shortcut(&FOCUS_SHORTCUT))
    {
        return false;
    }
    cursor_to_end(ctx, id, draft);
    ctx.memory_mut(|m| m.request_focus(id));
    true
}

fn cursor_to_end(ctx: &egui::Context, id: egui::Id, draft: &str) {
    let mut edit = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    edit.cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(draft.chars().count()),
        )));
    edit.store(ctx, id);
}

/// Text of the switch to the agent's conversation.
pub const CHAT_TAB: &str = "Chat";
/// Text of the switch to the terminal's live screen.
pub const SCREEN_TAB: &str = "Screen";

/// The conversation or live screen, with a verified prompt above the composer and a
/// compact identity/action footer pinned below every view.
pub fn terminal_panel(
    ui: &mut egui::Ui,
    node: &Node,
    screen: Option<&ScreenUpdate>,
    input: PanelInput<'_>,
    now_ms: i64,
) -> TerminalPanelResponse {
    let mut response = TerminalPanelResponse::default();
    let handle = watch_handle(node);
    // Only an update for this node's terminal counts.
    let screen = screen.filter(|s| Some(s.handle.as_str()) == handle);

    if let Some(handle) = handle
        && ui.input_mut(|i| i.consume_shortcut(&OPEN_SHORTCUT))
    {
        response.requests.push(ActionRequest::open(handle));
    }

    let PanelInput {
        state,
        terminal,
        sampled_prompt,
        sampled_pending,
        prompt_transcript,
        mut conversation,
        names,
        review_rows,
    } = input;
    if let Some(view) = conversation.as_deref_mut() {
        view.speaker = names(&node.id);
    }
    let has_chat = conversation.is_some();
    let header = Header {
        node,
        handle,
        model: conversation
            .as_ref()
            .and_then(|view| view.transcript.model.as_deref()),
        has_chat,
    };
    if messages_node(node)
        && let Some(panel) = state.messages.as_mut()
    {
        panel.select(node.id.as_str());
    }
    if messages_active(state, node) {
        state
            .messages
            .as_mut()
            .unwrap()
            .accept_drop(ui, node.id.as_str(), !node.live);
    } else if let Some(panel) = state.messages.as_mut() {
        panel.paste_targets.remove(&ui.ctx().viewport_id());
    }
    egui::Panel::bottom("terminal_identity")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| pane_footer(ui, &header, state, &mut response));
    if !messages_active(state, node) {
        crate::status_summary::show_chat(ui, node, now_ms, &mut state.summary_collapsed);
    }
    tab_strip(ui, &header, state, review_rows, &mut response);
    ui.add_space(if messages_active(state, node) {
        space::XXL
    } else {
        space::XS
    });

    if messages_active(state, node) {
        if let Some(panel) = state.messages.as_mut() {
            panel.shortcuts_blocked = screen.is_some_and(|s| s.pending_prompt.is_some())
                || sampled_pending.is_some()
                || sampled_prompt.is_some();
            panel.delivery_override_allowed = node.live && node.parked_at_ms.is_none();
        }
        if let Some(pending) = screen
            .filter(|s| s.error.is_none())
            .and_then(|s| s.pending_prompt.as_deref())
        {
            let max_height = ui.available_height() * 0.6;
            prompt_card::show(
                ui,
                prompt_card::Card {
                    name: &node.label,
                    prompt: pending,
                    terminal,
                    transcript: prompt_transcript,
                    screen,
                    state,
                    blocked: input_block_reason(terminal, screen),
                    max_height,
                    now_ms,
                    requests: &mut response.requests,
                },
            );
        } else if sampled_pending.is_some() || sampled_prompt.is_some() {
            notice(
                ui,
                icons::HOURGLASS_HIGH,
                Tone::Warning,
                "Reading the prompt…",
            );
        }
        state.messages.as_mut().unwrap().show(
            ui,
            node.id.as_str(),
            &node.label,
            !node.live,
            now_ms,
        );
        return response;
    }
    let agent = AgentKind::from_identity(node.agent.as_ref());
    let Some(handle) = handle else {
        if conversation.is_some() {
            response.select = crate::ui::chat::transcript_conversation_with_names(
                ui,
                ("agent_conversation", &node.id),
                conversation,
                false,
                names,
                node.worktree_path.as_deref().map(std::path::Path::new),
            );
        } else {
            notice(
                ui,
                icons::TERMINAL_WINDOW,
                Tone::Neutral,
                match node.kind {
                    NodeKind::Subagent => "Subagents have no terminal.",
                    _ => "No live terminal.",
                },
            );
        }
        return response;
    };
    let blocked = input_block_reason(terminal, screen);
    let prompt = match screen.filter(|screen| screen.error.is_none()) {
        Some(screen) => detect_prompt(&screen.lines, node.agent.as_ref()),
        None => sampled_prompt.cloned(),
    };
    let pending = screen
        .filter(|s| s.error.is_none())
        .and_then(|s| s.pending_prompt.as_deref());
    let reading_prompt = screen.is_none_or(|s| s.error.is_some())
        && (sampled_pending.is_some() || sampled_prompt.is_some());
    let prompt_live = pending.is_some() || prompt.is_some() || reading_prompt;
    let needs_input = node.state == NodeState::NeedsInput || prompt_live;
    let composer_blocked =
        blocked.or(prompt_live.then_some("Answer the prompt above before sending a message."));
    let shell_blocked = shell_block_reason(node, prompt.as_ref(), blocked).or(composer_blocked);
    let card_height = ui.available_height() * 0.6;
    let raw_keys = (state.show_screen || !has_chat) && !state.show_scrollback;
    if state
        .command_review
        .as_ref()
        .is_some_and(|(target, _)| target != handle)
    {
        state.command_review = None;
    }
    egui::Panel::bottom("terminal_input")
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(ui.visuals().panel_fill)
                .inner_margin(egui::Margin {
                    top: space::MD as i8,
                    bottom: space::SM as i8,
                    ..Default::default()
                }),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::MD;
            if let Some(pending) = pending.filter(|_| !raw_keys) {
                prompt_card::show(
                    ui,
                    prompt_card::Card {
                        name: &node.label,
                        prompt: pending,
                        terminal,
                        transcript: prompt_transcript,
                        screen,
                        state,
                        blocked,
                        max_height: card_height,
                        now_ms,
                        requests: &mut response.requests,
                    },
                );
            } else if !raw_keys && reading_prompt {
                notice(
                    ui,
                    icons::HOURGLASS_HIGH,
                    Tone::Warning,
                    "Reading the prompt…",
                );
            } else if !raw_keys && prompt.is_some() {
                split_row(
                    ui,
                    &mut *state,
                    |ui, _| {
                        notice(
                            ui,
                            icons::HOURGLASS_HIGH,
                            Tone::Warning,
                            "The agent is waiting at a prompt. Reading the prompt…",
                        );
                    },
                    |ui, state| {
                        if kit::button(Kind::Ghost, "Open Screen")
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            state.show_screen = true;
                            state.show_scrollback = false;
                        }
                    },
                );
            } else if !raw_keys && needs_input {
                notice(
                    ui,
                    icons::CHAT,
                    Tone::Warning,
                    "The agent is waiting on a reply. Use the composer below.",
                );
            }
            input_area(
                ui,
                handle,
                state,
                InputPolicy {
                    blocked,
                    composer_blocked: if raw_keys { blocked } else { composer_blocked },
                    raw_keys,
                    prompt_live,
                },
                now_ms,
                &mut response.requests,
            );
        });
    command_review(
        ui,
        handle,
        &node.label,
        state,
        shell_blocked,
        &mut response.requests,
    );
    route_shell_requests(node, shell_blocked, state, &mut response.requests);
    if !raw_keys {
        response.requests.retain_mut(|request| {
            let inputs = match &request.action {
                Action::Send { input, .. }
                    if matches!(
                        request.kind,
                        InputKind::Text | InputKind::SuggestedCommand | InputKind::Escape
                    ) =>
                {
                    Ok(vec![input.clone()])
                }
                Action::Shell { agent, command, .. } => {
                    crate::agent_input::shell_inputs(agent, command)
                }
                _ => return true,
            };
            match inputs {
                Ok(inputs) => {
                    request.action = Action::CheckedSend {
                        handle: handle.into(),
                        agent: node.agent.clone(),
                        inputs,
                    };
                    true
                }
                Err(message) => {
                    state.statuses.insert(
                        handle.into(),
                        InputStatus::Err {
                            kind: request.kind,
                            message: message.into(),
                        },
                    );
                    false
                }
            }
        });
    }
    let show_chat = conversation.is_some() && !state.show_screen;
    if !show_chat && !state.show_scrollback {
        if conversation.is_none() {
            notice(
                ui,
                icons::INFO,
                Tone::Neutral,
                if node.agent.is_some() {
                    "Session transcript unresolved. Showing Screen until chat is available."
                } else {
                    "This terminal has no conversation. Showing Screen."
                },
            );
        }
        screen_view(ui, "terminal_screen", screen, agent, needs_input);
        return response;
    }
    if state.show_scrollback {
        state.scrollback.show(ui, handle);
        return response;
    }
    let working = node.state == NodeState::Working;
    response.select = crate::ui::chat::transcript_conversation_with_names(
        ui,
        ("agent_conversation", &node.id),
        conversation.as_deref_mut(),
        working,
        names,
        node.worktree_path.as_deref().map(std::path::Path::new),
    );
    if let Some(command) = conversation.and_then(|view| view.suggested_command.take()) {
        state.command_review = Some((handle.to_owned(), command));
        ui.ctx().request_repaint();
    }
    response
}

/// NeedsInput also represents unanswered reports and prose questions at a normal composer.
/// Only a concrete prompt kind blocks shell input; the broad attention state does not.
fn shell_block_reason(
    node: &Node,
    prompt: Option<&PromptKind>,
    terminal_blocked: Option<&'static str>,
) -> Option<&'static str> {
    if terminal_blocked.is_some() {
        return terminal_blocked;
    }
    if let Some(prompt) = prompt {
        return Some(match prompt {
            PromptKind::Permission { .. } => "Agent is showing a permission prompt.",
            PromptKind::Choice { .. } => "Agent is showing a choice prompt.",
            PromptKind::MultiSelect { .. } => "Agent is showing a multi-select prompt.",
            PromptKind::Confirm => "Agent is showing a confirmation prompt.",
            PromptKind::FreeformQuestion => "Agent is showing a text-entry prompt.",
        });
    }
    if node.state == NodeState::Working {
        return Some("Agent is working. Use Esc to interrupt.");
    }
    match node.agent.as_ref() {
        Some(crate::orca::AgentIdentity::Claude | crate::orca::AgentIdentity::Codex) => None,
        Some(_) => {
            Some("Shell mode is supported for Claude Code and Codex. Open this terminal in Orca.")
        }
        None => Some("Agent type is unknown. Open this terminal in Orca to run the command."),
    }
}

/// Transform only explicit user shell submissions; replies and slash commands stay verbatim.
fn route_shell_requests(
    node: &Node,
    blocked: Option<&str>,
    state: &mut InputPanelState,
    requests: &mut Vec<ActionRequest>,
) {
    requests.retain_mut(|request| {
        if !matches!(request.kind, InputKind::Text | InputKind::SuggestedCommand) {
            return true;
        }
        let Action::Send { handle, input } = &request.action else {
            return true;
        };
        let text = input.text.as_deref().unwrap_or_default();
        let result = crate::agent_input::bang_command(text).and_then(|command| {
            let Some(command) = command else {
                return Ok(None);
            };
            if let Some(reason) = blocked {
                return Err(reason);
            }
            let unknown = "Agent type is unknown. Open this terminal in Orca to run the command.";
            let agent = node.agent.as_ref().ok_or(unknown)?;
            crate::agent_input::shell_inputs(agent, command)?;
            Ok(Some(Action::Shell {
                handle: handle.clone(),
                command: command.into(),
                agent: agent.clone(),
            }))
        });
        match result {
            Ok(Some(action)) => {
                request.action = action;
                true
            }
            Ok(None) => true,
            Err(message) => {
                state.statuses.insert(
                    handle.clone(),
                    InputStatus::Err {
                        kind: request.kind,
                        message: message.into(),
                    },
                );
                false
            }
        }
    });
}

fn command_review(
    ui: &mut egui::Ui,
    handle: &str,
    label: &str,
    state: &mut InputPanelState,
    blocked: Option<&str>,
    requests: &mut Vec<ActionRequest>,
) {
    let Some((target, command)) = &state.command_review else {
        return;
    };
    if target != handle {
        return;
    }
    let blocked = blocked.or_else(|| {
        state
            .text_pending(handle)
            .then_some("Terminal input is still being sent.")
    });
    let mut run = false;
    let mut cancel = false;
    let t = tokens::of(ui);
    let modal = egui::Modal::new(egui::Id::new(("shell_command_review", handle)))
        .frame(egui::Frame::window(ui.style()))
        .show(ui.ctx(), |ui| {
            ui.set_max_width(560.0);
            ui.spacing_mut().item_spacing.y = space::MD;
            kit::text(ui, &format!("Run in {label}?"), ty::TITLE, t.p.text);
            kit::text(
                ui,
                "This command came from agent text. Review it before running.",
                ty::UI,
                t.p.text_secondary,
            );
            kit::code_block(ui, None, &format!("! {command}"));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                run = ui
                    .add_enabled(blocked.is_none(), kit::button(Kind::Primary, "Run command"))
                    .clicked();
                cancel = kit::button(Kind::Secondary, "Cancel").show(ui).clicked();
            });
            if let Some(reason) = blocked {
                status_row(ui, Lead::Icon(icons::LOCK, Tone::Neutral), reason);
            }
        });
    if run {
        requests.push(ActionRequest::send(
            handle,
            InputKind::SuggestedCommand,
            TerminalInput::line(format!("! {command}")),
        ));
    }
    if run || cancel || modal.should_close() {
        state.command_review = None;
    }
}

#[derive(Clone, Copy)]
struct Header<'a> {
    node: &'a Node,
    handle: Option<&'a str>,
    model: Option<&'a str>,
    has_chat: bool,
}

/// A single footer row: the name, coloured live status and controls remain visible while
/// the conversation scrolls. Metadata lives in the name's tooltip and the overflow menu.
fn pane_footer(
    ui: &mut egui::Ui,
    header: &Header<'_>,
    state: &mut InputPanelState,
    response: &mut TerminalPanelResponse,
) {
    let Header { node, handle, .. } = *header;
    let t = tokens::of(ui);
    let in_graveyard = messages_node(node) && !node.live;
    let tone = if in_graveyard {
        Tone::Neutral
    } else {
        kit::state_tone(node.state)
    };
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height::MD),
        egui::Sense::hover(),
    );
    let mut trailing = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    trailing.spacing_mut().item_spacing.x = space::XS;
    response.close |= kit::icon_button(icons::X)
        .show(&mut trailing)
        .on_hover_text("Close (clears selection)")
        .clicked();
    overflow_menu(&mut trailing, header, state, response);
    open_in_orca(&mut trailing, node, handle, rect.width() < 600.0, response);
    kit::pill(
        &mut trailing,
        tone,
        true,
        if in_graveyard {
            "in the graveyard"
        } else {
            state_label(node.state)
        },
    );
    let name_rect = rect.with_max_x((trailing.min_rect().left() - space::SM).max(rect.left()));
    let mut identity = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    identity.set_clip_rect(name_rect.intersect(ui.clip_rect()));
    kit::text_line(&mut identity, &node.label, ty::UI, t.p.text)
        .on_hover_text(session_details(header).join("\n"));
}

fn session_details(header: &Header<'_>) -> Vec<String> {
    let node = header.node;
    let mut details = vec![node.label.clone()];
    if let Some(repo) = node
        .worktree_path
        .as_deref()
        .and_then(crate::model::repo_of)
    {
        details.push(repo);
    }
    if let Some(branch) = &node.branch {
        details.push(branch.clone());
    }
    if let Some(model) = header.model.filter(|m| !m.trim().is_empty()) {
        details.push(model.to_owned());
    }
    details
}

/// Review in Orca and Open in Orca: not for the King or subagents, which have no terminal of
/// their own.
fn has_orca_actions(node: &Node) -> bool {
    !matches!(node.kind, NodeKind::King | NodeKind::Subagent)
}

fn open_in_orca(
    ui: &mut egui::Ui,
    node: &Node,
    handle: Option<&str>,
    compact: bool,
    response: &mut TerminalPanelResponse,
) {
    if !has_orca_actions(node) {
        return;
    }
    let open = ui
        .add_enabled(
            handle.is_some(),
            kit::button(Kind::Ghost, if compact { "" } else { "Open in Orca" })
                .icon(icons::ARROW_SQUARE_OUT)
                .small(),
        )
        .on_hover_text(format!(
            "Open in Orca: show this terminal’s tab ({})",
            ui.ctx().format_shortcut(&OPEN_SHORTCUT)
        ))
        .on_disabled_hover_text("No live terminal.");
    if open.clicked()
        && let Some(handle) = handle
    {
        response.requests.push(ActionRequest::open(handle));
    }
}

/// The `···` menu: Review in Orca and the Scrollback view. Scrollback keeps the selected tab
/// for the return to live content.
fn overflow_menu(
    ui: &mut egui::Ui,
    header: &Header<'_>,
    state: &mut InputPanelState,
    response: &mut TerminalPanelResponse,
) {
    let Header {
        node,
        handle,
        has_chat,
        ..
    } = *header;
    let review = has_orca_actions(node);
    let current = if state.show_scrollback {
        "Scrollback"
    } else if state.show_screen || !has_chat {
        SCREEN_TAB
    } else {
        CHAT_TAB
    };
    let button = kit::icon_button(icons::DOTS)
        .show(ui)
        .on_hover_text(format!("More · view: {current}"));
    egui::Popup::menu(&button).show(|ui| {
        for detail in session_details(header) {
            ui.label(detail);
        }
        ui.separator();
        if review {
            ui.add_enabled_ui(handle.is_some(), |ui| {
                if let Some(action) = crate::ui::review::node_orca_menu(ui, &node.id) {
                    response.review = Some(action);
                }
            });
        }
        if handle.is_some()
            && ui
                .selectable_label(state.show_scrollback, "Scrollback")
                .on_hover_text("Earlier terminal output retained by Orca")
                .clicked()
        {
            state.show_scrollback = true;
            if let Some(panel) = state.messages.as_mut() {
                panel.set_active(false);
            }
            ui.close();
        }
    });
}

fn messages_node(node: &Node) -> bool {
    !matches!(
        node.kind,
        NodeKind::King | NodeKind::Envoy | NodeKind::Subagent
    )
}
fn messages_active(state: &InputPanelState, node: &Node) -> bool {
    messages_node(node) && state.messages.as_ref().is_some_and(|p| p.active)
}

/// Chat and Screen as underline tabs, a disabled one greyed out; the dwarf's PR links sit at
/// the strip's right end.
fn tab_strip(
    ui: &mut egui::Ui,
    header: &Header<'_>,
    state: &mut InputPanelState,
    review_rows: &[crate::review::view::ReviewRow],
    response: &mut TerminalPanelResponse,
) {
    let Header {
        node,
        handle,
        has_chat,
        ..
    } = *header;
    let t = tokens::of(ui);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height::TAB_BAR),
        egui::Sense::hover(),
    );
    let mut strip = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Max)),
    );
    strip.spacing_mut().item_spacing.x = space::XL + 2.0;
    let messages = messages_active(state, node);
    if messages_node(node)
        && let Some(panel) = state.messages.as_mut()
    {
        let unread = panel.unread(node.id.as_str());
        if kit::tabs(
            &mut strip,
            &[("Messages", None)],
            if messages { 0 } else { 1 },
        )
        .is_some()
        {
            panel.set_active(true);
            panel.mark_seen(node.id.as_str());
        }
        if unread {
            kit::dot(&mut strip, Tone::Accent);
        }
    }
    let chat = !messages && has_chat && !state.show_screen && !state.show_scrollback;
    let screen = !messages && (state.show_screen || !has_chat) && !state.show_scrollback;
    for (label, enabled, on, show_screen) in [
        (CHAT_TAB, has_chat, chat, false),
        (SCREEN_TAB, handle.is_some(), screen, true),
    ] {
        // kit::tabs has no disabled item: one tab per call, greyed by a disabled scope.
        let clicked = strip
            .add_enabled_ui(enabled, |ui| {
                kit::tabs(ui, &[(label, None)], if on { 0 } else { 1 })
            })
            .inner
            .is_some();
        if clicked {
            if let Some(panel) = state.messages.as_mut() {
                panel.set_active(false);
            }
            state.show_screen = show_screen;
            state.show_scrollback = false;
        }
    }
    let has_prs = review_rows
        .iter()
        .any(|row| row.agent.as_ref().is_some_and(|agent| agent.id == node.id));
    if has_prs {
        let links = egui::Rect::from_min_max(
            egui::pos2(strip.min_rect().right() + space::LG, rect.top()),
            rect.max,
        );
        // Right to left in the whole space: the links size themselves to the width they get.
        let mut links = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(links)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        response.review = crate::ui::review::agent_pr_buttons(&mut links, &node.id, review_rows)
            .or(response.review.take());
    }
    ui.painter()
        .hline(rect.x_range(), rect.bottom() + 0.5, t.hairline());
}

/// Lays `left` from the left edge and `right` flush right on one row, or, when they don't
/// fit, `left` wrapped across the width and `right` on its own row. Both get `shared`; each
/// closure may run twice (a sizing pass first), so it should only record what was clicked.
fn split_row<T>(
    ui: &mut egui::Ui,
    shared: &mut T,
    mut left: impl FnMut(&mut egui::Ui, &mut T),
    mut right: impl FnMut(&mut egui::Ui, &mut T),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        let ltr = egui::Layout::left_to_right(egui::Align::Center);
        // Its own layer, never under the pointer: the probe's disabled copies must not show
        // their tooltips over the real buttons.
        let layer = egui::LayerId::new(egui::Order::Background, ui.id().with("split_row_probe"));
        let mut width = |f: &mut dyn FnMut(&mut egui::Ui, &mut T)| {
            let mut probe = ui.new_child(
                egui::UiBuilder::new()
                    .layer_id(layer)
                    .layout(ltr)
                    .sizing_pass()
                    .invisible(),
            );
            f(&mut probe, shared);
            probe.min_rect().width()
        };
        let right_w = width(&mut right);
        let fits = width(&mut left) + space::LG + right_w <= ui.available_width();
        if !fits {
            ui.horizontal_wrapped(|ui| left(ui, shared));
        }
        let (row, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height::MD),
            egui::Sense::hover(),
        );
        if fits {
            left(
                &mut ui.new_child(egui::UiBuilder::new().max_rect(row).layout(ltr)),
                shared,
            );
        }
        let flush = egui::Rect::from_min_max(egui::pos2(row.right() - right_w, row.top()), row.max);
        right(
            &mut ui.new_child(egui::UiBuilder::new().max_rect(flush).layout(ltr)),
            shared,
        );
    });
}

/// An icon in `tone` and a line of secondary text: notes and waits, never raw coloured text.
fn notice(ui: &mut egui::Ui, glyph: char, tone: Tone, text: &str) -> egui::Response {
    let t = tokens::of(ui);
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = ty::UI.line_height.unwrap_or_default();
        ui.spacing_mut().item_spacing.x = space::SM;
        ui.horizontal_top(|ui| {
            kit::icon_text(ui, glyph, 16.0, t.tone(tone));
            kit::text(ui, text, ty::UI, t.p.text_secondary)
        })
        .inner
    })
    .inner
}

/// What leads a [`status_row`].
enum Lead {
    Icon(char, Tone),
    Spinner,
}

/// One line of action status: a toned icon or a spinner, then small secondary text.
fn status_row(ui: &mut egui::Ui, lead: Lead, text: &str) -> egui::Response {
    let t = tokens::of(ui);
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = STATUS_ROW_HEIGHT;
        ui.spacing_mut().item_spacing.x = space::SM;
        ui.horizontal(|ui| {
            match lead {
                Lead::Icon(glyph, tone) => {
                    kit::icon_text(ui, glyph, 14.0, t.tone(tone));
                }
                Lead::Spinner => {
                    ui.add(egui::Spinner::new().size(12.0).color(t.p.text_tertiary));
                }
            }
            kit::text_line(ui, text, ty::SMALL, t.p.text_secondary)
        })
        .inner
    })
    .inner
}

/// Widget id of `handle`'s input box, so other code can focus it.
pub fn input_id(handle: &str) -> egui::Id {
    egui::Id::new(("terminal_input", handle))
}

fn raw_key_button(
    ui: &mut egui::Ui,
    handle: &str,
    label: &str,
    key: Key,
    enabled: bool,
    requests: &mut Vec<ActionRequest>,
) {
    let button = kit::button(Kind::Ghost, label)
        .small()
        .min_width(height::SM);
    if ui.add_enabled(enabled, button).clicked() {
        requests.push(ActionRequest::send(
            handle,
            InputKind::Navigation(key),
            TerminalInput::key(key),
        ));
    }
}

/// Bare letters and Ctrl chords, for the prompts the other keys can't answer.
fn keys_menu(ui: &mut egui::Ui, handle: &str, enabled: bool, requests: &mut Vec<ActionRequest>) {
    let t = tokens::of(ui);
    let button = ui.add_enabled(
        enabled,
        kit::button(Kind::Ghost, "Keys…")
            .icon(icons::KEYBOARD)
            .small(),
    );
    egui::Popup::menu(&button).show(|ui| {
        ui.set_max_width(360.0);
        let keys =
            |ui: &mut egui::Ui, requests: &mut Vec<ActionRequest>, keys: &[(String, Key)]| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(space::XXS, space::XXS);
                    for (label, key) in keys {
                        raw_key_button(ui, handle, label, *key, true, requests);
                    }
                });
            };
        kit::caption(ui, "Bare letters (without Enter)");
        for letters in ['a'..='z', 'A'..='Z'] {
            let letters: Vec<_> = letters.map(|l| (l.to_string(), Key::Letter(l))).collect();
            keys(ui, requests, &letters);
        }
        ui.add_space(space::XS);
        kit::caption(ui, "Ctrl chords");
        let chords: Vec<_> = ('a'..='z')
            .filter(|&l| l != 'c')
            .map(|l| (format!("Ctrl-{}", l.to_ascii_uppercase()), Key::Ctrl(l)))
            .collect();
        keys(ui, requests, &chords);
        kit::text_line(
            ui,
            "Ctrl-C: use Interrupt (click twice)",
            ty::SMALL,
            t.p.text_tertiary,
        );
    });
}

#[derive(Default)]
struct InputPolicy<'a> {
    blocked: Option<&'a str>,
    composer_blocked: Option<&'a str>,
    raw_keys: bool,
    prompt_live: bool,
}

/// The composer and terminal actions; raw keys require the Screen view.
fn input_area(
    ui: &mut egui::Ui,
    handle: &str,
    state: &mut InputPanelState,
    policy: InputPolicy<'_>,
    now_ms: i64,
    requests: &mut Vec<ActionRequest>,
) {
    let t = tokens::of(ui);
    let enabled = policy.blocked.is_none();
    let composer_enabled = policy.composer_blocked.is_none();
    let disabled_text = policy.composer_blocked.unwrap_or_default();
    let edit_id = input_id(handle);
    let text_pending = state.text_pending(handle);
    let can_send = composer_enabled && !text_pending && !state.draft(handle).trim().is_empty();

    // Enter sends; take it before the text box sees it (Shift+Enter still inserts a newline).
    let enter_pressed =
        ui.memory(|m| m.has_focus(edit_id)) && ui.input_mut(|i| take_submit_enter(&mut i.events));
    let mut send_text = enter_pressed && can_send;

    // Tab fills an empty draft with the suggestion; after Enter, so one frame can't do both.
    let suggestion = state
        .suggestion(handle)
        .filter(|_| composer_enabled && !text_pending && state.draft(handle).is_empty())
        .map(str::to_owned);
    if let Some(text) = &suggestion
        && ui.memory(|m| m.has_focus(edit_id))
        && ui.input_mut(|i| kit::take_accept_tab(&mut i.events))
    {
        state.draft_mut(handle).clone_from(text);
        cursor_to_end(ui.ctx(), edit_id, text);
    }

    composer_field(
        ui,
        edit_id,
        state.draft_mut(handle),
        policy.composer_blocked,
        suggestion.as_deref(),
    );
    // An empty field shows the reason as its hint; a draft hides it.
    if let Some(reason) = policy
        .composer_blocked
        .filter(|_| !state.draft(handle).is_empty())
    {
        status_row(ui, Lead::Icon(icons::LOCK, Tone::Neutral), reason).on_hover_text(reason);
    }

    let armed = state.interrupt.is_armed(handle, now_ms);
    let mut interrupt_clicked = false;
    split_row(
        ui,
        requests,
        |ui, requests| {
            send_text |= ui
                .add_enabled(can_send, kit::button(Kind::Primary, "Send").small())
                .on_hover_text("Send the text followed by Enter")
                .on_disabled_hover_text(if composer_enabled {
                    "Type something first."
                } else {
                    disabled_text
                })
                .clicked();
            let mut key = |ui: &mut egui::Ui, label: &str, hover: &str, kind, input| {
                if ui
                    .add_enabled(enabled, kit::button(Kind::Ghost, label).small())
                    .on_hover_text(hover)
                    .on_disabled_hover_text(disabled_text)
                    .clicked()
                {
                    requests.push(ActionRequest::send(handle, kind, input));
                }
            };
            if policy.raw_keys {
                key(
                    ui,
                    "⏎",
                    "Send a bare Enter (accept the default choice)",
                    InputKind::Enter,
                    TerminalInput::enter_key(),
                );
            }
            if policy.raw_keys || !policy.prompt_live {
                key(
                    ui,
                    "Esc",
                    "Send the Escape key",
                    InputKind::Escape,
                    TerminalInput::key(Key::Escape),
                );
            }
            if policy.raw_keys {
                raw_key_button(ui, handle, "Shift-Tab", Key::ShiftTab, enabled, requests);
                keys_menu(ui, handle, enabled, requests);
            }
        },
        |ui, _| {
            let (label, hover) = if armed {
                ("Confirm interrupt", "Click again to send Ctrl-C")
            } else {
                ("Interrupt", "Send Ctrl-C (click twice within 2 s)")
            };
            let fill = ui.painter().add(egui::Shape::Noop);
            let interrupt = ui
                .add_enabled(
                    enabled,
                    kit::button(Kind::Danger, label).icon(icons::STOP).small(),
                )
                .on_hover_text(hover)
                .on_disabled_hover_text(disabled_text);
            if armed {
                ui.painter().set(
                    fill,
                    egui::epaint::RectShape::filled(
                        interrupt.rect,
                        radius::SM,
                        t.tone_bg(Tone::Danger),
                    ),
                );
            }
            interrupt_clicked |= interrupt.clicked();
        },
    );
    if armed {
        // Repaint when the confirm window closes so the button resets.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(
                u64::try_from(INTERRUPT_CONFIRM_MS).unwrap_or(0),
            ));
    }
    if policy.raw_keys {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::XXS;
            for digit in 1..=9 {
                raw_key_button(
                    ui,
                    handle,
                    &digit.to_string(),
                    Key::Digit(digit),
                    enabled,
                    requests,
                );
            }
            for (label, key) in [
                ("↑", Key::Up),
                ("↓", Key::Down),
                ("←", Key::Left),
                ("→", Key::Right),
                ("Space", Key::Space),
                ("Tab", Key::Tab),
                ("y", Key::Letter('y')),
                ("n", Key::Letter('n')),
            ] {
                raw_key_button(ui, handle, label, key, enabled, requests);
            }
        });
    }
    if interrupt_clicked && state.interrupt.click(handle, now_ms) {
        requests.push(ActionRequest::send(
            handle,
            InputKind::Interrupt,
            TerminalInput::interrupt_key(),
        ));
    }
    if send_text {
        let text = state
            .draft(handle)
            .trim_end_matches(['\n', '\r'])
            .to_owned();
        requests.push(ActionRequest::send(
            handle,
            InputKind::Text,
            TerminalInput::line(text),
        ));
    }

    if state
        .pending
        .values()
        .any(|p| p.handle == handle && p.kind == InputKind::Answer)
    {
        status_row(ui, Lead::Spinner, "Sending answer…");
    } else if let Some(status) = state.answer_status(handle, now_ms) {
        if !status.active && status.outcome.complete() {
            status_row(ui, Lead::Icon(icons::CHECK_CIRCLE, Tone::Success), "Sent.");
        } else if status.outcome.complete() {
            // Not a spinner: this can last until the next screen read, and a spinner repaints
            // every frame.
            status_row(
                ui,
                Lead::Icon(icons::HOURGLASS_HIGH, Tone::Info),
                &prompt_card::outcome_text(&status.outcome),
            );
        } else {
            let text = prompt_card::outcome_text(&status.outcome);
            status_row(ui, Lead::Icon(icons::WARNING, Tone::Warning), &text).on_hover_text(&text);
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
    status_line(ui, state.status(handle), now_ms);
}

/// The reply box: a lock and the reason while replies are blocked, the focus shortcut as a
/// kbd chip otherwise. It stays editable either way, so a draft survives a prompt. A suggested
/// reply takes the hint's place, its Tab chip the shortcut's.
fn composer_field(
    ui: &mut egui::Ui,
    id: egui::Id,
    draft: &mut String,
    blocked: Option<&str>,
    suggestion: Option<&str>,
) {
    let focus_hint = ui.ctx().format_shortcut(&FOCUS_SHORTCUT);
    // The text faces fall back to the icon font, so the lock draws inline.
    let placeholder = match blocked {
        Some(reason) => format!("{}  {reason}", icons::LOCK),
        None => "Reply, ! command or /command…".to_owned(),
    };
    let empty = draft.is_empty();
    let focused = ui.memory(|m| m.has_focus(id));
    let mut area = kit::text_area(draft, &placeholder, 1..=COMPOSER_MAX_ROWS)
        .id(id)
        .suggestion(suggestion);
    if suggestion.is_some() && !focused {
        // Tab only takes it from inside the field.
        area = area.kbd(&focus_hint);
    }
    let response = ui.add(area).on_hover_text(format!(
        "{focus_hint}: focus at the end of your draft. Enter sends; Shift+Enter adds a line."
    ));
    // Only over the placeholder: typed text would run under it.
    if empty && blocked.is_none() && suggestion.is_none() && !response.has_focus() {
        // A child Ui: drawing over the field must not move the parent's cursor.
        let mut chip = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(response.rect.shrink2(egui::vec2(space::MD, 0.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        kit::kbd(&mut chip, &focus_hint);
    }
}

/// The last input action's outcome, one row tall even when empty so the panel holds still.
fn status_line(ui: &mut egui::Ui, status: Option<&InputStatus>, now_ms: i64) {
    match status {
        Some(InputStatus::Pending(_)) => {
            status_row(ui, Lead::Spinner, "sending…");
        }
        Some(InputStatus::Ok { kind, at_ms }) if now_ms - at_ms < OK_STATUS_MS => {
            status_row(
                ui,
                Lead::Icon(icons::CHECK_CIRCLE, Tone::Success),
                &kind.done_label(),
            );
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        Some(InputStatus::Err { kind, message }) => {
            let text = format!("{}: {message}", kind.failed_label());
            status_row(ui, Lead::Icon(icons::WARNING_CIRCLE, Tone::Danger), &text)
                .on_hover_text(text);
        }
        _ => {
            ui.allocate_exact_size(egui::vec2(0.0, STATUS_ROW_HEIGHT), egui::Sense::hover());
        }
    }
}

/// The details column's attribute grid: kind, state, agent, repo, run, worktree and more.
fn attributes(
    ui: &mut egui::Ui,
    node: &Node,
    screen: Option<&ScreenUpdate>,
    has_screen: bool,
    usage: Option<&Usage>,
    now_ms: i64,
) {
    let t = tokens::of(ui);
    let key = |ui: &mut egui::Ui, s: &str| {
        kit::text_line(ui, s, ty::SMALL, t.p.text_tertiary);
    };
    egui::Grid::new("terminal_panel_header")
        .num_columns(2)
        .spacing([space::MD, space::XS])
        .show(ui, |ui| {
            key(ui, "kind");
            ui.label(crate::ui::icons::with_icon(
                ui,
                crate::ui::icons::kind_icon(node.kind),
                kind_label(node.kind),
                egui::TextStyle::Body,
                None,
            ));
            ui.end_row();

            key(ui, "state");
            ui.horizontal(|ui| {
                kit::pill(
                    ui,
                    kit::state_tone(node.state),
                    true,
                    state_label(node.state),
                );
            });
            ui.end_row();

            if let Some(agent) = &node.agent {
                key(ui, "agent");
                ui.label(agent.as_str());
                ui.end_row();
            }
            if let Some(repo) = node
                .worktree_path
                .as_deref()
                .and_then(crate::model::repo_of)
            {
                key(ui, "repo");
                ui.label(repo);
                ui.end_row();
            }
            if let Some(run) = &node.run_id {
                key(ui, "run");
                ui.add(egui::Label::new(run.as_str()).truncate());
                ui.end_row();
            }
            if let Some(task) = &node.task_id {
                key(ui, "task");
                ui.add(egui::Label::new(task.as_str()).truncate());
                ui.end_row();
            }
            if let Some(branch) = &node.branch {
                key(ui, "branch");
                ui.add(egui::Label::new(branch.as_str()).truncate());
                ui.end_row();
            }
            if let Some(worktree) = &node.worktree_path {
                key(ui, "worktree");
                crate::ui::file_links::label(ui, worktree.as_str(), true)
                    .on_hover_text(worktree.as_str());
                ui.end_row();
            }
            if let Some(handle) = &node.terminal_handle {
                key(ui, "terminal");
                ui.add(egui::Label::new(handle.as_str()).truncate());
                ui.end_row();
            }
            if let Some(usage) = usage {
                key(ui, "tokens");
                ui.label(usage.label()).on_hover_text(usage.detail());
                ui.end_row();
            }
            if has_screen {
                key(ui, "screen");
                match screen {
                    None => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(12.0).color(t.p.text_tertiary));
                            ui.label("reading…");
                        });
                    }
                    Some(s) => {
                        let mut text = format!("{} old", format_screen_age(now_ms - s.read_at_ms));
                        if s.status == Some(TerminalStatus::Exited) {
                            text.push_str(" · exited");
                        }
                        ui.horizontal(|ui| {
                            ui.label(text);
                            if let Some(err) = &s.error {
                                status_row(
                                    ui,
                                    Lead::Icon(icons::WARNING_CIRCLE, Tone::Danger),
                                    err,
                                );
                            }
                        });
                    }
                }
                ui.end_row();
            }
        });
}

fn screen_view(
    ui: &mut egui::Ui,
    id_salt: &str,
    screen: Option<&ScreenUpdate>,
    agent: AgentKind,
    raw: bool,
) {
    let Some(screen) = screen else {
        notice(
            ui,
            icons::HOURGLASS_HIGH,
            Tone::Neutral,
            "Waiting for the live screen…",
        );
        return;
    };
    if let Some(error) = &screen.error {
        notice(ui, icons::WARNING, Tone::Warning, error);
    }
    let font_size = screen_font(ui, ui.available_width())
        .size
        .max(STYLED_MIN_FONT_SIZE);
    sunken_frame(ui).show(ui, |ui| {
        if raw {
            egui::ScrollArea::both()
                .id_salt((id_salt, &screen.handle, "raw"))
                .auto_shrink(false)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &screen.lines {
                        ui.add(
                            egui::Label::new(egui::RichText::new(line).monospace().size(font_size))
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(true),
                        );
                    }
                });
        } else {
            styled_view(ui, id_salt, &screen.lines, agent, font_size);
        }
    });
}

/// Terminal text sits in a sunken, hairline box: the Screen view and the card's verbatim rows.
fn sunken_frame(ui: &egui::Ui) -> egui::Frame {
    let t = tokens::of(ui);
    egui::Frame::new()
        .fill(t.p.sunken)
        .stroke(t.hairline())
        .corner_radius(radius::MD)
        .inner_margin(egui::Margin::symmetric(10, 8))
}

/// Monospace font sized so [`TARGET_COLUMNS`] fit in `width`, clamped to a readable range.
fn screen_font(ui: &egui::Ui, width: f32) -> egui::FontId {
    let probe = egui::FontId::monospace(10.0);
    let char_width_at_10 = ui.ctx().fonts_mut(|f| f.glyph_width(&probe, 'M'));
    let size = fit_font_size(width, char_width_at_10 / 10.0);
    egui::FontId::monospace(size)
}

/// Font size at which `TARGET_COLUMNS` characters of `char_width_per_pt` fill `width`.
pub fn fit_font_size(width: f32, char_width_per_pt: f32) -> f32 {
    if char_width_per_pt <= 0.0 || !width.is_finite() {
        return MAX_FONT_SIZE;
    }
    (width / (TARGET_COLUMNS * char_width_per_pt)).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
}

/// Age with one decimal under a minute (`"0.4s"`), coarser after.
pub fn format_screen_age(age_ms: i64) -> String {
    let age_ms = age_ms.max(0);
    if age_ms < 60_000 {
        format!("{:.1}s", age_ms as f64 / 1000.0)
    } else {
        crate::ui::clan_view::format_age(age_ms)
    }
}

fn kind_label(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Coordinator => "coordinator",
        NodeKind::Attendant => "attendant",
        NodeKind::Worker => "worker",
        NodeKind::Terminal => "terminal",
        NodeKind::Envoy => "envoy",
        NodeKind::Lorekeeper => "lorekeeper",
        NodeKind::Inspector => "inspector",
        NodeKind::Subagent => "subagent",
        NodeKind::King => "king",
    }
}

fn state_label(state: NodeState) -> &'static str {
    match state {
        NodeState::Working => "working",
        NodeState::Idle => "idle",
        NodeState::NeedsInput => "needs input",
        NodeState::Stalled => "stalled",
        NodeState::Done => "done",
        NodeState::Failed => "failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NodeId;

    fn focus_key(modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key: egui::Key::L,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// One composer for "t1" over frames, focused from the start.
    struct Composer {
        ctx: egui::Context,
        state: InputPanelState,
        requests: Vec<ActionRequest>,
        policy_blocked: Option<&'static str>,
    }

    impl Composer {
        fn new(suggestion: &str) -> Self {
            let mut c = Self {
                ctx: egui::Context::default(),
                state: InputPanelState::default(),
                requests: vec![],
                policy_blocked: None,
            };
            c.suggest(suggestion, 1);
            c.ctx.memory_mut(|m| m.request_focus(input_id("t1")));
            c.frame(vec![]);
            c
        }

        fn suggest(&mut self, text: &str, at_ms: i64) {
            let suggestion = Suggestion {
                text: text.into(),
                at_ms,
            };
            self.state
                .set_suggestions([("t1".to_owned(), suggestion)].into());
        }

        /// The texts drawn.
        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<String> {
            let Self {
                ctx,
                state,
                requests,
                policy_blocked,
            } = self;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let policy = InputPolicy {
                    composer_blocked: *policy_blocked,
                    ..Default::default()
                };
                input_area(ui, "t1", state, policy, 0, requests);
            });
            output.textures_delta.clear();
            crate::ui::test_util::texts(&output)
        }
    }

    #[test]
    fn tab_fills_an_empty_draft_with_the_suggestion_and_sends_nothing() {
        let mut c = Composer::new("yes, merge it");
        let texts = c.frame(vec![]);
        assert!(texts.iter().any(|t| t == "yes, merge it"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Tab"), "{texts:?}");
        c.frame(vec![key(egui::Key::Tab, egui::Modifiers::NONE)]);
        assert_eq!(c.state.draft("t1"), "yes, merge it");
        assert!(c.requests.is_empty());
        // Still in the field, with the cursor at the end.
        c.frame(vec![egui::Event::Text("!".into())]);
        assert_eq!(c.state.draft("t1"), "yes, merge it!");
    }

    #[test]
    fn enter_on_an_untaken_suggestion_sends_nothing() {
        let mut c = Composer::new("yes, merge it");
        c.frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        // Both in one frame: Tab still takes it, but the Enter was for the empty draft.
        c.frame(vec![
            key(egui::Key::Tab, egui::Modifiers::NONE),
            key(egui::Key::Enter, egui::Modifiers::NONE),
        ]);
        assert!(c.requests.is_empty());
        assert_eq!(c.state.draft("t1"), "yes, merge it");
    }

    #[test]
    fn a_typed_draft_a_blocked_composer_and_shift_tab_leave_the_suggestion_alone() {
        let mut c = Composer::new("yes, merge it");
        c.state.draft_mut("t1").push_str("wait");
        let texts = c.frame(vec![key(egui::Key::Tab, egui::Modifiers::NONE)]);
        assert_eq!(c.state.draft("t1"), "wait");
        assert!(!texts.iter().any(|t| t == "yes, merge it"), "{texts:?}");

        let mut c = Composer::new("yes, merge it");
        c.policy_blocked = Some("Answer the prompt above before sending a message.");
        let texts = c.frame(vec![key(egui::Key::Tab, egui::Modifiers::NONE)]);
        assert_eq!(c.state.draft("t1"), "");
        assert!(!texts.iter().any(|t| t == "yes, merge it"), "{texts:?}");

        let mut c = Composer::new("yes, merge it");
        c.frame(vec![key(egui::Key::Tab, egui::Modifiers::SHIFT)]);
        assert_eq!(c.state.draft("t1"), "");
    }

    #[test]
    fn a_sent_reply_retires_its_suggestion_until_the_next_question() {
        let mut c = Composer::new("yes, merge it");
        let request = ActionRequest::send("t1", InputKind::Text, TerminalInput::line("no"));
        c.state.submitted(1, &request);
        assert_eq!(c.state.suggestion("t1"), None);
        c.suggest("yes, merge it", 1);
        assert_eq!(c.state.suggestion("t1"), None, "the same question");
        c.suggest("push it", 2);
        assert_eq!(c.state.suggestion("t1"), Some("push it"));
    }

    /// The Chat tab shows node references by the names the app passes in.
    #[test]
    fn chat_tab_names_node_references() {
        let node = node(NodeKind::Worker, false, None);
        let mut view = TranscriptView::new("fixture.jsonl".into());
        view.loaded = true;
        view.transcript
            .items
            .push(crate::chat::ChatItem::Assistant {
                text: "`term:w-tax` waits".into(),
                streaming: false,
            });
        let names =
            |id: &NodeId| (id.as_str() == "term:w-tax").then(|| "Dvalin Copperkey".to_owned());
        let mut state = InputPanelState::default();
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                terminal_panel(
                    ui,
                    &node,
                    None,
                    PanelInput {
                        state: &mut state,
                        review_rows: &[],
                        terminal: None,
                        sampled_prompt: None,
                        sampled_pending: None,
                        prompt_transcript: None,
                        conversation: Some(&mut view),
                        names: &names,
                    },
                    0,
                );
            });
            output.textures_delta.clear();
            texts = crate::ui::test_util::texts(&output);
        }
        assert!(texts.iter().any(|t| t == "Dvalin Copperkey"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("term:w-tax")), "{texts:?}");
    }

    #[test]
    fn chat_sends_are_checked_even_without_a_screen_and_screen_input_stays_raw() {
        let mut node = node(NodeKind::Worker, true, Some("t1"));
        node.agent = Some(crate::orca::AgentIdentity::Claude);
        let terminal = Terminal {
            handle: "t1".into(),
            connected: true,
            writable: true,
            ..Default::default()
        };
        for show_screen in [false, true] {
            for (button, text, suggestion) in [
                ("Send", "hello", false),
                ("Send", "/model", false),
                ("Send", "!pwd", false),
                ("Run command", "pwd", true),
                ("Esc", "draft", false),
            ] {
                let mut state = InputPanelState {
                    show_screen,
                    ..Default::default()
                };
                state.draft_mut("t1").push_str(text);
                if suggestion {
                    state.command_review = Some(("t1".into(), text.into()));
                }
                let mut view = loaded_view(1);
                let response = click_settled_panel(button, |ui| {
                    terminal_panel(
                        ui,
                        &node,
                        None,
                        PanelInput {
                            state: &mut state,
                            review_rows: &[],
                            terminal: Some(&terminal),
                            sampled_prompt: None,
                            sampled_pending: None,
                            prompt_transcript: None,
                            conversation: Some(&mut view),
                            names: &|_| None,
                        },
                        0,
                    )
                });
                assert_eq!(response.requests.len(), 1, "{button}: {text}");
                let request = &response.requests[0];
                if show_screen {
                    assert!(matches!(
                        request.action,
                        Action::Send { .. } | Action::Shell { .. }
                    ));
                } else {
                    assert!(matches!(request.action, Action::CheckedSend { .. }));
                    state.submitted(1, request);
                    assert!(!state.on_result(
                        &ActionResult {
                            id: 1,
                            action: request.action.clone(),
                            outcome: Err("A prompt appeared. Nothing was sent.".into()),
                            note: None,
                            prompt_outcome: None
                        },
                        1
                    ));
                    assert_eq!(state.draft("t1"), text);
                }
            }
        }
    }

    #[test]
    fn an_arriving_prompt_keeps_typing_in_the_draft_and_enter_out_of_shortcuts() {
        let ctx = egui::Context::default();
        let mut state = InputPanelState::default();
        let mut render = |prompt_live: bool, events| {
            let mut commands = vec![];
            let mut requests = vec![];
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    commands = crate::ui::keys::take_commands(ui.ctx());
                    input_area(
                        ui,
                        "t1",
                        &mut state,
                        InputPolicy {
                            blocked: None,
                            composer_blocked: prompt_live.then_some("Answer the prompt above."),
                            raw_keys: false,
                            prompt_live,
                        },
                        0,
                        &mut requests,
                    );
                },
            );
            output.textures_delta.clear();
            assert!(requests.is_empty());
            commands
        };
        render(false, vec![]);
        ctx.memory_mut(|m| m.request_focus(input_id("t1")));
        assert!(render(false, vec![egui::Event::Text("draft".into())]).is_empty());
        render(true, vec![]);
        assert!(
            render(true, vec![egui::Event::Text("j".into())]).is_empty(),
            "typing escaped to hold navigation"
        );
        assert!(
            render(
                true,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE
                }]
            )
            .is_empty()
        );
        assert_eq!(state.draft("t1"), "draftj");
        assert!(ctx.memory(|m| m.has_focus(input_id("t1"))));
    }

    #[test]
    fn focus_shortcut_moves_from_another_field_to_the_end_of_the_draft() {
        for modifiers in [
            egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND,
            egui::Modifiers {
                command: true,
                ctrl: true,
                ..Default::default()
            },
        ] {
            let ctx = egui::Context::default();
            let mut state = InputPanelState::default();
            *state.draft_mut("t1") = "å draft 🦀".into();
            *state.draft_mut("other") = "untouched".into();
            let mut other_text = "another field".to_owned();
            let other_id = egui::Id::new("another field");
            let mut requests = vec![];
            for frame in 0..3 {
                let events = match frame {
                    1 => vec![focus_key(modifiers)],
                    2 => vec![egui::Event::Text("!".into())],
                    _ => vec![],
                };
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        if frame == 0 {
                            ui.memory_mut(|m| m.request_focus(other_id));
                        }
                        if frame == 1 {
                            let mut edit =
                                egui::TextEdit::load_state(ui.ctx(), input_id("t1")).unwrap();
                            edit.cursor
                                .set_char_range(Some(egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(0),
                                    egui::text::CCursor::new(2),
                                )));
                            edit.store(ui.ctx(), input_id("t1"));
                        }
                        assert_eq!(
                            focus_input_shortcut(ui.ctx(), Some("t1"), &state),
                            frame == 1
                        );
                        ui.add(egui::TextEdit::singleline(&mut other_text).id(other_id));
                        input_area(
                            ui,
                            "t1",
                            &mut state,
                            InputPolicy {
                                blocked: None,
                                composer_blocked: None,
                                raw_keys: true,
                                prompt_live: false,
                            },
                            0,
                            &mut requests,
                        );
                    },
                );
                output.textures_delta.clear();
            }
            assert!(ctx.memory(|m| m.has_focus(input_id("t1"))));
            assert_eq!(state.draft("t1"), "å draft 🦀!");
            assert_eq!(state.draft("other"), "untouched");
            assert_eq!(other_text, "another field");
            assert!(requests.is_empty());
        }
    }

    #[test]
    fn focus_shortcut_leaves_keys_alone_without_a_terminal_or_during_modals() {
        for (handle, review, modal) in [
            (None, false, false),
            (Some("t1"), true, false),
            (Some("t1"), false, true),
        ] {
            let ctx = egui::Context::default();
            let mut state = InputPanelState::default();
            if review {
                state.command_review = Some(("t1".into(), "pwd".into()));
            }
            for frame in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events: vec![focus_key(egui::Modifiers::COMMAND)],
                        ..Default::default()
                    },
                    |ui| {
                        if frame == 1 {
                            assert!(!focus_input_shortcut(ui.ctx(), handle, &state));
                            assert!(!ui.memory(|m| m.has_focus(input_id("t1"))));
                            assert!(ui.input_mut(|i| i.consume_shortcut(&FOCUS_SHORTCUT)));
                        }
                        if modal {
                            egui::Modal::new(egui::Id::new("another modal")).show(ui.ctx(), |ui| {
                                ui.label("A dialog");
                            });
                        }
                    },
                );
                output.textures_delta.clear();
            }
        }
    }

    // Bottom panels need a few frames to settle before locating their input buttons.
    fn click_settled_panel(
        label: &str,
        mut draw: impl FnMut(&mut egui::Ui) -> TerminalPanelResponse,
    ) -> TerminalPanelResponse {
        let ctx = egui::Context::default();
        let mut events = Vec::new();
        let mut response = TerminalPanelResponse::default();
        for i in 0..8 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    time: Some(i as f64 / 60.0),
                    events: std::mem::take(&mut events),
                    ..Default::default()
                },
                |ui| response = draw(ui),
            );
            output.textures_delta.clear();
            if (4..7).contains(&i) {
                let at =
                    crate::ui::test_util::text_center(&output, label).expect("button is visible");
                events = if i == 4 {
                    vec![egui::Event::PointerMoved(at)]
                } else {
                    vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: i == 5,
                        modifiers: egui::Modifiers::NONE,
                    }]
                };
            }
        }
        response
    }

    #[test]
    fn shell_submission_distinguishes_composers_from_modal_prompts() {
        use crate::orca::AgentIdentity::{Claude, Codex};
        let cases = [
            (
                Claude,
                include_str!("../../tests/fixtures/screens/claude_idle_prose_question.txt"),
                NodeState::NeedsInput,
                None,
            ),
            (
                Codex,
                include_str!("../../tests/fixtures/screens/codex_idle.txt"),
                NodeState::NeedsInput,
                None,
            ),
            (
                Claude,
                include_str!("../../tests/fixtures/screens/claude_permission_bash_synthetic.txt"),
                NodeState::NeedsInput,
                Some("Agent is showing a permission prompt."),
            ),
            // A live modal must also block before the sampled node state catches up.
            (
                Codex,
                include_str!("../../tests/fixtures/screens/codex_approval_command_synthetic.txt"),
                NodeState::Idle,
                Some("Agent is showing a permission prompt."),
            ),
            (
                Claude,
                include_str!("../../tests/fixtures/screens/claude_choice_ask_user_question.txt"),
                NodeState::NeedsInput,
                Some("Agent is showing a choice prompt."),
            ),
            (
                Codex,
                include_str!("../../tests/fixtures/screens/codex_model_switch_synthetic.txt"),
                NodeState::NeedsInput,
                Some("Agent is showing a choice prompt."),
            ),
            (
                Claude,
                include_str!("../../tests/fixtures/screens/spawn_claude_trust_synthetic.txt"),
                NodeState::NeedsInput,
                Some("Agent is showing a permission prompt."),
            ),
            (
                Claude,
                include_str!("../../tests/fixtures/screens/claude_working_synthetic.txt"),
                NodeState::Working,
                Some("Agent is working. Use Esc to interrupt."),
            ),
            (
                Codex,
                include_str!("../../tests/fixtures/screens/codex_working_synthetic.txt"),
                NodeState::Working,
                Some("Agent is working. Use Esc to interrupt."),
            ),
        ];
        for (agent, text, node_state, expected) in cases {
            let mut node = node(NodeKind::Worker, true, Some("t1"));
            node.agent = Some(agent.clone());
            node.state = node_state;
            let screen = ScreenUpdate {
                pending_prompt: None,
                handle: "t1".into(),
                lines: text.lines().map(String::from).collect(),
                status: Some(TerminalStatus::Running),
                read_at_ms: 0,
                error: None,
            };
            let prompt = detect_prompt(&screen.lines, node.agent.as_ref());
            assert_eq!(
                shell_block_reason(&node, prompt.as_ref(), None),
                expected,
                "{agent:?}"
            );
            let terminal = Terminal {
                handle: "t1".into(),
                connected: true,
                writable: true,
                ..Default::default()
            };
            for suggestion in [true, false] {
                let mut state = InputPanelState::default();
                let button = if suggestion {
                    state.command_review = Some(("t1".into(), "pwd".into()));
                    "Run command"
                } else {
                    *state.draft_mut("t1") = "! pwd".into();
                    "Send"
                };
                let response = click_settled_panel(button, |ui| {
                    terminal_panel(
                        ui,
                        &node,
                        Some(&screen),
                        PanelInput {
                            review_rows: &[],
                            state: &mut state,
                            terminal: Some(&terminal),
                            sampled_prompt: None,
                            sampled_pending: None,
                            prompt_transcript: None,
                            conversation: None,
                            names: &|_| None,
                        },
                        0,
                    )
                });
                if let Some(reason) = expected {
                    assert!(response.requests.is_empty(), "{agent:?}: {reason}");
                    if !suggestion {
                        assert!(
                            matches!(state.status("t1"), Some(InputStatus::Err { message, .. }) if message == reason)
                        );
                        assert_eq!(state.draft("t1"), "! pwd");
                    }
                } else {
                    assert_eq!(
                        response.requests.len(),
                        1,
                        "{agent:?} composer must allow shell commands (suggestion: {suggestion})"
                    );
                    assert!(matches!(response.requests[0].action, Action::Shell { .. }));
                }
            }
        }
    }

    #[test]
    fn sampled_prompt_blocks_until_a_fresh_composer_screen_replaces_it() {
        let mut node = node(NodeKind::Worker, true, Some("t1"));
        node.agent = Some(crate::orca::AgentIdentity::Claude);
        node.state = NodeState::NeedsInput;
        let terminal = Terminal {
            handle: "t1".into(),
            connected: true,
            writable: true,
            ..Default::default()
        };
        let prompt = PromptKind::Permission { options: vec![] };
        let screen = ScreenUpdate {
            pending_prompt: None,
            handle: "t1".into(),
            lines: vec!["❯".into()],
            status: None,
            read_at_ms: 0,
            error: None,
        };
        let failed_screen = ScreenUpdate {
            pending_prompt: None,
            lines: vec![],
            error: Some("screen unavailable".into()),
            ..screen.clone()
        };
        for (current_screen, enabled) in [
            (None, false),
            (Some(&screen), true),
            (Some(&failed_screen), false),
        ] {
            let mut state = InputPanelState {
                command_review: Some(("t1".into(), "pwd".into())),
                ..Default::default()
            };
            let response = click_settled_panel("Run command", |ui| {
                terminal_panel(
                    ui,
                    &node,
                    current_screen,
                    PanelInput {
                        review_rows: &[],
                        state: &mut state,
                        terminal: Some(&terminal),
                        sampled_prompt: Some(&prompt),
                        sampled_pending: None,
                        prompt_transcript: None,
                        conversation: None,
                        names: &|_| None,
                    },
                    0,
                )
            });
            assert_eq!(response.requests.len(), usize::from(enabled));
        }
    }

    #[test]
    fn shell_block_reasons_cover_known_prompt_kinds_and_terminal_failures() {
        let mut node = node(NodeKind::Worker, true, Some("t1"));
        node.agent = Some(crate::orca::AgentIdentity::Claude);
        node.state = NodeState::NeedsInput;
        for (prompt, reason) in [
            (
                PromptKind::MultiSelect { options: vec![] },
                "Agent is showing a multi-select prompt.",
            ),
            (
                PromptKind::Confirm,
                "Agent is showing a confirmation prompt.",
            ),
            (
                PromptKind::FreeformQuestion,
                "Agent is showing a text-entry prompt.",
            ),
        ] {
            assert_eq!(shell_block_reason(&node, Some(&prompt), None), Some(reason));
        }
        let terminal = Terminal {
            connected: true,
            writable: false,
            ..Default::default()
        };
        assert_eq!(
            shell_block_reason(&node, None, input_block_reason(Some(&terminal), None)),
            Some("Orca reports the terminal as not writable.")
        );
    }

    #[test]
    fn bang_routing_uses_native_agent_and_preserves_normal_slash_input() {
        for agent in [
            crate::orca::AgentIdentity::Claude,
            crate::orca::AgentIdentity::Codex,
        ] {
            let mut node = node(NodeKind::Worker, true, Some("t1"));
            node.agent = Some(agent.clone());
            for text in ["!pwd", "! pwd", "/model", "hello"] {
                let mut state = InputPanelState::default();
                let original =
                    ActionRequest::send("t1", InputKind::Text, TerminalInput::line(text));
                let mut requests = vec![original.clone()];
                route_shell_requests(&node, None, &mut state, &mut requests);
                if text.starts_with('!') {
                    assert_eq!(
                        requests[0].action,
                        Action::Shell {
                            handle: "t1".into(),
                            command: "pwd".into(),
                            agent: agent.clone()
                        }
                    );
                } else {
                    assert_eq!(requests, vec![original]);
                }
            }
        }
    }

    #[test]
    fn shell_does_not_enter_menus_busy_agents_or_unknown_terminals() {
        for (agent, busy, needs_input, text) in [
            (None, false, false, "! pwd"),
            (
                Some(crate::orca::AgentIdentity::Claude),
                true,
                false,
                "! pwd",
            ),
            (
                Some(crate::orca::AgentIdentity::Claude),
                false,
                true,
                "! pwd",
            ),
            (Some(crate::orca::AgentIdentity::Codex), false, false, "!"),
        ] {
            let mut node = node(NodeKind::Worker, true, Some("t1"));
            node.agent = agent;
            if busy {
                node.state = NodeState::Working;
            }
            let mut state = InputPanelState::default();
            *state.draft_mut("t1") = text.into();
            let mut requests = vec![ActionRequest::send(
                "t1",
                InputKind::Text,
                TerminalInput::line(text),
            )];
            let prompt = needs_input.then_some(PromptKind::Confirm);
            let blocked = shell_block_reason(&node, prompt.as_ref(), None);
            route_shell_requests(&node, blocked, &mut state, &mut requests);
            assert!(requests.is_empty());
            assert!(matches!(state.status("t1"), Some(InputStatus::Err { .. })));
            assert_eq!(state.draft("t1"), text);
        }
    }

    #[test]
    fn suggestion_requires_confirmation_and_keeps_the_draft() {
        let mut state = InputPanelState::default();
        *state.draft_mut("t1") = "unfinished reply".into();
        state.command_review = Some(("t1".into(), "pwd".into()));
        let mut requests = Vec::new();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            command_review(ui, "t1", "Dwarf", &mut state, None, &mut requests)
        });
        output.textures_delta.clear();
        assert!(requests.is_empty(), "rendering a suggestion never sends it");
        crate::ui::test_util::click_label("Cancel", |ui| {
            command_review(ui, "t1", "Dwarf", &mut state, None, &mut requests)
        });
        assert!(requests.is_empty());
        assert!(state.command_review.is_none());
        state.command_review = Some(("t1".into(), "pwd".into()));
        crate::ui::test_util::click_label("Run command", |ui| {
            command_review(ui, "t1", "Dwarf", &mut state, None, &mut requests)
        });
        assert_eq!(requests.len(), 1);
        let mut node = node(NodeKind::Worker, true, Some("t1"));
        node.agent = Some(crate::orca::AgentIdentity::Claude);
        route_shell_requests(&node, None, &mut state, &mut requests);
        state.submitted(1, &requests[0]);
        assert!(state.text_pending("t1"));
        assert!(state.on_result(
            &ActionResult {
                prompt_outcome: None,
                id: 1,
                action: requests[0].action.clone(),
                outcome: Ok(()),
                note: None
            },
            0
        ));
        assert_eq!(state.draft("t1"), "unfinished reply");
    }

    #[test]
    fn confirmation_cannot_send_to_a_different_or_disabled_terminal() {
        let mut state = InputPanelState {
            command_review: Some(("t1".into(), "pwd".into())),
            ..Default::default()
        };
        let mut requests = Vec::new();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            command_review(ui, "t2", "Other", &mut state, None, &mut requests)
        });
        output.textures_delta.clear();
        assert!(requests.is_empty());
        crate::ui::test_util::click_label("Run command", |ui| {
            command_review(
                ui,
                "t1",
                "Dwarf",
                &mut state,
                Some("The terminal is disconnected."),
                &mut requests,
            )
        });
        assert!(requests.is_empty());
    }

    fn node(kind: NodeKind, live: bool, handle: Option<&str>) -> Node {
        Node {
            status_summary: None,
            mission: None,
            id: NodeId("n".into()),
            kind,
            label: "n".into(),
            terminal_handle: handle.map(Into::into),
            live,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            state: NodeState::Idle,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        }
    }

    /// Clicks `label` in `node`'s conversation.
    fn click_in_chat(node: &Node, label: &str) -> TerminalPanelResponse {
        let mut state = InputPanelState::default();
        crate::ui::test_util::click_label(label, |ui| {
            let input = PanelInput {
                review_rows: &[],
                state: &mut state,
                terminal: None,
                sampled_prompt: None,
                sampled_pending: None,
                prompt_transcript: None,
                conversation: None,
                names: &|_| None,
            };
            terminal_panel(ui, node, None, input, 0)
        })
    }

    #[test]
    fn agent_and_envoy_menus_show_the_transcript_model() {
        for kind in [
            NodeKind::Envoy,
            NodeKind::Worker,
            NodeKind::Coordinator,
            NodeKind::Terminal,
        ] {
            let mut state = InputPanelState::default();
            let mut view = crate::ui::chat::TranscriptView::new(Default::default());
            view.loaded = true;
            for record in crate::chat::history::parse_line(
                r#"{"type":"assistant","timestamp":"2026-10-08T11:52:00Z","message":{"id":"m","model":"claude-test-model","content":[{"type":"text","text":"Hello"}]}}"#,
            ) {
                view.transcript.apply_history(&record);
            }
            crate::ui::test_util::click_labels(
                &[&icons::DOTS.to_string(), "claude-test-model"],
                |ui| {
                    terminal_panel(
                        ui,
                        &node(kind, false, None),
                        None,
                        PanelInput {
                            review_rows: &[],
                            state: &mut state,
                            terminal: None,
                            sampled_prompt: None,
                            sampled_pending: None,
                            prompt_transcript: None,
                            conversation: Some(&mut view),
                            names: &|_| None,
                        },
                        0,
                    )
                },
            );
        }
    }

    #[test]
    fn p12_open_screen_from_the_prompt_card_on_messages() {
        let dwarf = node(NodeKind::Worker, true, Some("t1"));
        let value: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/prompts/claude-bash.json"
            ))
            .unwrap(),
        )
        .unwrap();
        let rows: Vec<String> = serde_json::from_value(value["tail"].clone()).unwrap();
        let prompt =
            crate::prompt::resolve(&rows, Some(&crate::orca::AgentIdentity::Claude), &[]).unwrap();
        let screen = ScreenUpdate {
            handle: "t1".into(),
            lines: rows,
            pending_prompt: Some(Box::new(prompt)),
            status: None,
            read_at_ms: 0,
            error: None,
        };
        let mut state = InputPanelState::with_messages();
        state.messages.as_mut().unwrap().ready = true;
        crate::ui::test_util::click_label("Open Screen", |ui| {
            terminal_panel(
                ui,
                &dwarf,
                Some(&screen),
                PanelInput {
                    review_rows: &[],
                    state: &mut state,
                    terminal: None,
                    sampled_prompt: None,
                    sampled_pending: None,
                    prompt_transcript: None,
                    conversation: None,
                    names: &|_| None,
                },
                0,
            )
        });
        assert!(state.show_screen);
        assert!(!state.messages.as_ref().unwrap().active);
    }

    #[test]
    fn messages_is_first_and_default_only_for_dwarves() {
        use crate::ui::test_util::texts;
        for kind in [NodeKind::Worker, NodeKind::Envoy, NodeKind::King] {
            let dwarf = node(kind, true, Some("messages-fixture"));
            let mut state = InputPanelState::with_messages();
            state.messages.as_mut().unwrap().ready = true;
            let output = frame(|ui| {
                terminal_panel(
                    ui,
                    &dwarf,
                    None,
                    PanelInput {
                        review_rows: &[],
                        state: &mut state,
                        terminal: None,
                        sampled_prompt: None,
                        sampled_pending: None,
                        prompt_transcript: None,
                        conversation: None,
                        names: &|_| None,
                    },
                    0,
                );
            });
            let labels = texts(&output);
            if kind == NodeKind::Worker {
                assert!(
                    labels.iter().position(|s| s == "Messages").unwrap()
                        < labels.iter().position(|s| s == "Chat").unwrap()
                );
                assert!(labels.iter().any(|s| s == "No messages yet."));
                crate::ui::test_util::click_label("Screen", |ui| {
                    terminal_panel(
                        ui,
                        &dwarf,
                        None,
                        PanelInput {
                            review_rows: &[],
                            state: &mut state,
                            terminal: None,
                            sampled_prompt: None,
                            sampled_pending: None,
                            prompt_transcript: None,
                            conversation: None,
                            names: &|_| None,
                        },
                        0,
                    )
                });
                assert!(!state.messages.as_ref().unwrap().active);
                state.messages.as_mut().unwrap().select("term:another");
                assert!(!state.messages.as_ref().unwrap().active);
            } else {
                assert!(!labels.iter().any(|s| s == "Messages"));
            }
        }
    }

    #[test]
    fn progress_summary_is_one_collapsed_row_above_the_conversation() {
        use crate::ui::test_util::text_center;
        assert!(InputPanelState::default().summary_collapsed);
        let mut dwarf = node(NodeKind::Terminal, true, Some("t1"));
        dwarf.status_summary = Some(crate::status_summary::Summary {
            text: "Gating after rebase; waiting on CI. Next: report merge-ready.".into(),
            updated_at_ms: 1,
            source: "auto".into(),
        });
        let output = chat_frame(&dwarf);
        let row = text_center(&output, "Gating after rebase; waiting on CI.").unwrap();
        assert!(row.y < text_center(&output, CHAT_TAB).unwrap().y);
        assert!(text_center(&output, "now").is_some());
        assert!(text_center(&output, "Status · updated 0 min ago · auto").is_none());
    }

    #[test]
    fn pane_footer_keeps_close_without_a_whip_button() {
        for kind in [NodeKind::Worker, NodeKind::Coordinator, NodeKind::Terminal] {
            for live in [true, false] {
                let output = chat_frame(&node(kind, live, Some("t1")));
                assert!(crate::ui::test_util::text_center(&output, "Whip").is_none());
            }
        }
        let response = click_in_chat(
            &node(NodeKind::Worker, true, Some("t1")),
            &icons::X.to_string(),
        );
        assert!(response.close);
        assert!(!response.whip);
        assert!(response.requests.is_empty());
    }

    #[test]
    fn open_in_orca_button_asks_to_switch_to_the_terminal() {
        let response = click_in_chat(&node(NodeKind::Worker, true, Some("t1")), "Open in Orca");
        assert_eq!(response.requests, vec![ActionRequest::open("t1")]);
        assert!(!response.whip);
        // Disabled without a live terminal.
        let response = click_in_chat(&node(NodeKind::Worker, false, Some("t1")), "Open in Orca");
        assert!(response.requests.is_empty());
    }

    #[test]
    fn narrow_conversation_keeps_open_in_orca_in_the_footer() {
        let node = node(NodeKind::Worker, true, Some("t1"));
        let mut state = InputPanelState::default();
        let response =
            crate::ui::test_util::click_label(&icons::ARROW_SQUARE_OUT.to_string(), |ui| {
                ui.set_max_width(390.0);
                let input = PanelInput {
                    review_rows: &[],
                    state: &mut state,
                    terminal: None,
                    sampled_prompt: None,
                    sampled_pending: None,
                    prompt_transcript: None,
                    conversation: None,
                    names: &|_| None,
                };
                terminal_panel(ui, &node, None, input, 0)
            });
        assert_eq!(response.requests, vec![ActionRequest::open("t1")]);
    }

    #[test]
    fn footer_identity_and_state_remain_visible_in_each_view() {
        use crate::ui::test_util::visible_text_center;
        for width in [320.0, 390.0, 900.0] {
            let ctx = egui::Context::default();
            let mut dwarf = node(NodeKind::Worker, true, Some("t1"));
            dwarf.label = "Tova Cinderhall".into();
            let mut input = InputPanelState::with_messages();
            input.messages.as_mut().unwrap().ready = true;
            let mut view = loaded_view(20);
            for state in [
                NodeState::Working,
                NodeState::NeedsInput,
                NodeState::Idle,
                NodeState::Failed,
                NodeState::Done,
                NodeState::Stalled,
            ] {
                dwarf.state = state;
                for messages in [true, false] {
                    input.messages.as_mut().unwrap().set_active(messages);
                    for show_screen in [false, true] {
                        input.show_screen = show_screen;
                        let mut output = None;
                        for _ in 0..3 {
                            output = Some(ctx.run_ui(
                                egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(width, 600.0),
                                    )),
                                    ..Default::default()
                                },
                                |ui| {
                                    terminal_panel(
                                        ui,
                                        &dwarf,
                                        None,
                                        PanelInput {
                                            state: &mut input,
                                            review_rows: &[],
                                            terminal: None,
                                            sampled_prompt: None,
                                            sampled_pending: None,
                                            prompt_transcript: None,
                                            conversation: Some(&mut view),
                                            names: &|_| None,
                                        },
                                        0,
                                    );
                                },
                            ));
                            output.as_mut().unwrap().textures_delta.clear();
                        }
                        let output = output.unwrap();
                        let name =
                            visible_text_center(&output, "Tova Cinderhall").expect("name visible");
                        let status = visible_text_center(&output, state_label(state))
                            .expect("status visible");
                        let menu = visible_text_center(&output, &icons::DOTS.to_string())
                            .expect("menu visible");
                        assert!(name.y > 560.0 && status.y > 560.0 && menu.y > 560.0);
                        assert!(name.x < status.x && status.x < menu.x && menu.x < width);
                        assert!(visible_text_center(&output, CHAT_TAB).unwrap().y < 50.0);
                    }
                }
            }
        }
    }

    /// Shapes of one headless frame of `draw`.
    fn frame(draw: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
        let mut draw = draw;
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| draw(ui));
        output.textures_delta.clear();
        output
    }

    /// A conversation of `turns` prompts and replies, loaded as from a transcript.
    fn loaded_view(turns: usize) -> TranscriptView {
        use crate::chat::history::{HistoryChunk, HistoryRecord};
        use crate::chat::protocol::parse_line;
        let mut records = Vec::new();
        for i in 0..turns {
            records.push(HistoryRecord::Prompt(format!("question {i}")));
            let reply = format!(
                r#"{{"type":"assistant","message":{{"id":"m{i}","content":[{{"type":"text","text":"answer {i}"}}]}}}}"#
            );
            records.push(HistoryRecord::Message(parse_line(&reply).unwrap()));
        }
        let path = std::path::PathBuf::from("/s.jsonl");
        let mut view = TranscriptView::new(path.clone());
        assert!(view.apply(&HistoryChunk {
            path,
            reset: false,
            start: 0,
            end: 10,
            records,
        }));
        view
    }

    #[test]
    fn earlier_attempt_chip_opens_retained_reasons() {
        let ctx = egui::Context::default();
        let node = node(NodeKind::Worker, true, Some("current"));
        let mut attempt = node.clone();
        attempt.preview = Some("Provider quota exhausted".into());
        attempt.dispatch_status = Some(crate::orca::DispatchStatus::Failed);
        let mut events = Vec::new();
        let mut texts = Vec::new();
        for i in 0..8 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, 600.0),
                    )),
                    time: Some(i as f64 / 60.0),
                    events: std::mem::take(&mut events),
                    ..Default::default()
                },
                |ui| {
                    details_panel(ui, &node, None, None, None, 0, &[&attempt]);
                },
            );
            output.textures_delta.clear();
            if (2..5).contains(&i) {
                let at = crate::ui::test_util::text_center(&output, "1 earlier attempt").unwrap();
                events = if i == 2 {
                    vec![egui::Event::PointerMoved(at)]
                } else {
                    vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: i == 3,
                        modifiers: egui::Modifiers::NONE,
                    }]
                };
            }
            texts.clear();
            for clipped in &output.shapes {
                collect_texts(&clipped.shape, &mut texts);
            }
            if i == 2 {
                assert!(!texts.iter().any(|s| s.contains("Provider quota exhausted")));
            }
        }
        assert!(texts.iter().any(|s| s.contains("Provider quota exhausted")));
    }

    /// Texts drawn in frames of the agent pane for `node` with a conversation and a screen;
    /// `click` is clicked in the last frame when given.
    fn agent_pane(
        node: &Node,
        state: &mut InputPanelState,
        view: &mut TranscriptView,
        click: Option<&str>,
    ) -> Vec<String> {
        let ctx = egui::Context::default();
        let screen = ScreenUpdate {
            pending_prompt: None,
            handle: "t1".into(),
            lines: vec!["screen row".into()],
            status: None,
            read_at_ms: 0,
            error: None,
        };
        let mut texts = Vec::new();
        let mut events = Vec::new();
        for i in 0..12 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 900.0),
                )),
                time: Some(i as f64 / 60.0),
                events: std::mem::take(&mut events),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let input = PanelInput {
                    review_rows: &[],
                    state: &mut *state,
                    terminal: None,
                    sampled_prompt: None,
                    sampled_pending: None,
                    prompt_transcript: None,
                    conversation: Some(&mut *view),
                    names: &|_| None,
                };
                terminal_panel(ui, node, Some(&screen), input, 0);
            });
            output.textures_delta.clear();
            let label = if i < 6 { None } else { click };
            let phase = i % 6;
            if let Some(label) = label
                && (2..5).contains(&phase)
            {
                let at = crate::ui::test_util::text_center(&output, label)
                    .unwrap_or_else(|| panic!("{label} is visible"));
                events = match phase {
                    2 => vec![egui::Event::PointerMoved(at)],
                    _ => vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: phase == 3,
                        modifiers: egui::Modifiers::NONE,
                    }],
                };
            }
            texts = Vec::new();
            for clipped in &output.shapes {
                collect_texts(&clipped.shape, &mut texts);
            }
        }
        texts
    }

    fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_texts(s, out)),
            _ => {}
        }
    }

    /// With a transcript, the pane shows the conversation at its newest message rather than
    /// the screen; the switch shows the screen instead.
    #[test]
    fn agent_pane_shows_the_whole_conversation_and_can_switch_to_the_screen() {
        let node = node(NodeKind::Worker, true, Some("t1"));
        let mut state = InputPanelState::default();
        let mut view = loaded_view(500);
        let texts = agent_pane(&node, &mut state, &mut view, None);
        let has = |t: &str| texts.iter().any(|x| x == t);
        assert!(
            has(&icons::DOTS.to_string()) && has(CHAT_TAB) && has(SCREEN_TAB),
            "{texts:?}"
        );
        assert!(has("answer 499"), "the newest reply is in view: {texts:?}");
        assert!(!has("question 0"), "only rows in view are drawn");
        assert!(!has("screen row"), "{texts:?}");
        assert!(view.list.following());

        let texts = agent_pane(&node, &mut state, &mut view, Some(SCREEN_TAB));
        assert!(state.show_screen);
        let texts = if texts.iter().any(|t| t == "screen row") {
            texts
        } else {
            agent_pane(&node, &mut state, &mut view, None)
        };
        assert!(texts.iter().any(|t| t == "screen row"), "{texts:?}");
        let texts = agent_pane(&node, &mut state, &mut view, Some(CHAT_TAB));
        assert!(!state.show_screen);
        assert!(!texts.iter().any(|t| t == "screen row"));
        assert!(texts.iter().any(|t| t == "answer 499"));
    }

    #[test]
    fn prompt_blocks_chat_send_and_enter_without_exposing_blind_keys() {
        let raw: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/prompts/claude-second.json"
        ))
        .unwrap();
        let lines: Vec<String> = serde_json::from_value(raw["tail"].clone()).unwrap();
        let sources: Vec<crate::prompt::ExpectedPrompt> = serde_json::from_str(include_str!(
            "../../tests/fixtures/prompts/structured-sources.json"
        ))
        .unwrap();
        let agent = crate::orca::AgentIdentity::Claude;
        let pending = sources
            .iter()
            .find_map(|source| crate::prompt::verify(&lines, Some(&agent), source).ok())
            .unwrap();
        let mut node = node(NodeKind::Worker, true, Some("t1"));
        node.agent = Some(agent.clone());
        node.label = "Tova Cinderhall".into();
        let terminal = Terminal {
            handle: "t1".into(),
            connected: true,
            writable: true,
            agent_identity: Some(agent),
            incarnation_id: Some("incarnation".into()),
            ..Default::default()
        };
        let screen = ScreenUpdate {
            pending_prompt: Some(Box::new(pending)),
            handle: "t1".into(),
            lines,
            status: Some(TerminalStatus::Running),
            read_at_ms: 0,
            error: None,
        };
        let mut state = InputPanelState::default();
        state
            .draft_mut("t1")
            .push_str("this must not select an option");
        let mut view = loaded_view(1);
        let trusted = crate::prompt::TranscriptRef {
            path: "trusted-session.jsonl".into(),
        };
        let mut draw = |ui: &mut egui::Ui| {
            terminal_panel(
                ui,
                &node,
                Some(&screen),
                PanelInput {
                    state: &mut state,
                    terminal: Some(&terminal),
                    review_rows: &[],
                    sampled_prompt: None,
                    sampled_pending: None,
                    prompt_transcript: Some(&trusted),
                    conversation: Some(&mut view),
                    names: &|_| None,
                },
                0,
            )
        };
        let response = click_settled_panel("Send", &mut draw);
        assert!(response.requests.is_empty());
        let response = click_settled_panel("Amber (warm)", &mut draw);
        assert!(
            matches!(&response.requests[0].action, Action::AnswerPrompt { transcript: Some(reference), .. } if reference == &trusted)
        );
        let ctx = egui::Context::default();
        for frame in 0..8 {
            ctx.memory_mut(|m| m.request_focus(input_id("t1")));
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 1000.0),
                    )),
                    events: vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| {
                    assert!(draw(ui).requests.is_empty());
                },
            );
            output.textures_delta.clear();
            if frame < 4 {
                continue;
            }
            for label in [
                "⏎",
                "Esc",
                "Keys…",
                "Shift-Tab",
                "↑",
                "↓",
                "Space",
                "Tab",
                "y",
                "n",
                // Not "1": option rows carry number chips; "9" still catches the digit row.
                "9",
            ] {
                assert!(
                    crate::ui::test_util::text_center(&output, label).is_none_or(|pos| matches!(
                        label,
                        "y" | "n"
                    ) && pos.y
                        < 100.0),
                    "blind key {label}"
                );
            }
            assert!(crate::ui::test_util::text_center(&output, "Interrupt").is_some());
        }
        assert_eq!(state.draft("t1"), "this must not select an option");
        state.show_screen = true;
        let ctx = egui::Context::default();
        for frame in 0..5 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let response = terminal_panel(
                    ui,
                    &node,
                    Some(&screen),
                    PanelInput {
                        state: &mut state,
                        terminal: Some(&terminal),
                        review_rows: &[],
                        sampled_prompt: None,
                        sampled_pending: None,
                        prompt_transcript: Some(&trusted),
                        conversation: Some(&mut view),
                        names: &|_| None,
                    },
                    0,
                );
                assert!(response.requests.is_empty());
            });
            output.textures_delta.clear();
            if frame >= 3 {
                for label in [
                    "Open Screen",
                    "Cancel",
                    "Amber (warm)",
                    "Blue (cool)",
                    "Send answer",
                ] {
                    assert!(
                        crate::ui::test_util::text_center(&output, label).is_none(),
                        "Screen still has card control: {label}"
                    );
                }
                assert!(crate::ui::test_util::text_center(&output, "Keys…").is_some());
            }
        }
    }

    #[test]
    fn overflow_menu_holds_review_and_scrollback_and_keeps_draft_and_tab() {
        let node = node(NodeKind::Worker, true, Some("t1"));
        let dots = icons::DOTS.to_string();
        for show_screen in [false, true] {
            let ctx = egui::Context::default();
            let mut state = InputPanelState {
                show_screen,
                ..Default::default()
            };
            state.draft_mut("t1").push_str("keep this draft");
            let mut draw = |events| {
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
                        let header = Header {
                            node: &node,
                            handle: Some("t1"),
                            model: None,
                            has_chat: true,
                        };
                        overflow_menu(ui, &header, &mut state, &mut Default::default());
                    },
                );
                output.textures_delta.clear();
                output
            };
            for label in [dots.as_str(), "Scrollback"] {
                draw(vec![]);
                draw(vec![]);
                let output = draw(vec![]);
                if label == "Scrollback" {
                    assert!(egui::Popup::is_any_open(&ctx));
                    assert!(crate::ui::test_util::text_center(&output, "Review in Orca").is_some());
                    assert!(crate::ui::test_util::text_center(&output, CHAT_TAB).is_none());
                    assert!(crate::ui::test_util::text_center(&output, SCREEN_TAB).is_none());
                }
                let pos = crate::ui::test_util::text_center(&output, label).unwrap();
                draw(vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    draw(vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }]);
                }
            }
            assert!(state.show_scrollback);
            assert_eq!(state.show_screen, show_screen);
            assert_eq!(state.draft("t1"), "keep this draft");
            assert!(!egui::Popup::is_any_open(&ctx));
        }
    }

    /// A prose wait stays in chat with its composer available.
    #[test]
    fn agent_pane_shows_prose_wait_without_the_live_screen() {
        let mut node = node(NodeKind::Worker, true, Some("t1"));
        node.state = NodeState::NeedsInput;
        let mut state = InputPanelState::default();
        let mut view = loaded_view(50);
        let texts = agent_pane(&node, &mut state, &mut view, None);
        assert!(!texts.iter().any(|t| t == "screen row"), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("waiting on a reply")));
        assert!(texts.iter().any(|t| t == "answer 49"), "{texts:?}");
    }

    #[test]
    fn transcript_view_takes_chunks_in_order_only() {
        use crate::chat::history::{HistoryChunk, HistoryRecord};
        let path = std::path::PathBuf::from("/s.jsonl");
        let chunk = |start, end, reset, text: &str| HistoryChunk {
            path: path.clone(),
            reset,
            start,
            end,
            records: vec![HistoryRecord::Prompt(text.into())],
        };
        let mut view = TranscriptView::new(path.clone());
        assert!(!view.loaded);
        assert!(view.apply(&chunk(0, 10, false, "a")));
        assert!(view.loaded);
        assert!(!view.apply(&chunk(0, 10, false, "a")), "a stale repeat");
        assert!(view.apply(&chunk(10, 20, false, "b")));
        let other = HistoryChunk {
            path: "/other.jsonl".into(),
            ..chunk(20, 30, false, "c")
        };
        assert!(!view.apply(&other), "another file");
        assert_eq!(view.transcript.items.len(), 2);
        assert!(view.apply(&chunk(0, 5, true, "new")), "a rewritten file");
        assert_eq!(
            view.transcript.items,
            vec![crate::chat::ChatItem::User("new".into())]
        );
    }

    fn chat_frame(node: &Node) -> egui::FullOutput {
        let mut state = InputPanelState::default();
        frame(|ui| {
            let input = PanelInput {
                review_rows: &[],
                state: &mut state,
                terminal: None,
                sampled_prompt: None,
                sampled_pending: None,
                prompt_transcript: None,
                conversation: None,
                names: &|_| None,
            };
            terminal_panel(ui, node, None, input, 0);
        })
    }

    #[test]
    fn agent_actions_are_in_the_conversation_attributes_in_the_details() {
        use crate::ui::test_util::text_center;
        let node = node(NodeKind::Worker, true, Some("t1"));
        let details = frame(|ui| {
            details_panel(ui, &node, None, None, None, 0, &[]);
        });
        for label in ["kind", "terminal", "Close…"] {
            assert!(text_center(&details, label).is_some(), "{label} in details");
        }
        for label in ["Whip", "Open in Orca"] {
            assert!(
                text_center(&details, label).is_none(),
                "{label} not in details"
            );
        }
        let conversation = chat_frame(&node);
        for label in [
            "Open in Orca",
            &icons::DOTS.to_string(),
            &icons::X.to_string(),
        ] {
            assert!(
                text_center(&conversation, label).is_some(),
                "{label} in chat"
            );
        }
        // Review in Orca sits in the closed ··· menu.
        for label in ["Whip", "Review in Orca", "Scrollback", "kind", "terminal"] {
            assert!(
                text_center(&conversation, label).is_none(),
                "{label} not in chat"
            );
        }
    }

    #[test]
    fn no_agent_actions_for_subagents() {
        use crate::ui::test_util::text_center;
        let conversation = chat_frame(&node(NodeKind::Subagent, true, Some("t1")));
        for label in ["Whip", "Open in Orca"] {
            assert!(text_center(&conversation, label).is_none(), "{label}");
        }
    }

    #[test]
    fn watch_handle_only_for_live_terminals() {
        assert_eq!(
            watch_handle(&node(NodeKind::Terminal, true, Some("t1"))),
            Some("t1")
        );
        assert_eq!(
            watch_handle(&node(NodeKind::Worker, true, Some("t2"))),
            Some("t2")
        );
        assert_eq!(
            watch_handle(&node(NodeKind::Worker, false, Some("t3"))),
            None
        );
        assert_eq!(
            watch_handle(&node(NodeKind::Subagent, true, Some("t4"))),
            None
        );
        assert_eq!(watch_handle(&node(NodeKind::Terminal, true, None)), None);
    }

    fn text_request(handle: &str, text: &str) -> ActionRequest {
        ActionRequest::send(handle, InputKind::Text, TerminalInput::line(text))
    }

    fn result(id: ActionId, request: &ActionRequest, outcome: Result<(), &str>) -> ActionResult {
        ActionResult {
            prompt_outcome: None,
            id,
            action: request.action.clone(),
            outcome: outcome.map_err(str::to_owned),
            note: None,
        }
    }

    #[test]
    fn drafts_are_kept_per_handle() {
        let mut state = InputPanelState::default();
        state.draft_mut("t1").push_str("hello");
        state.draft_mut("t2").push_str("other");
        assert_eq!(state.draft("t1"), "hello");
        assert_eq!(state.draft("t2"), "other");
        assert_eq!(state.draft("t3"), "");
    }

    #[test]
    fn successful_send_clears_draft_and_requests_refresh() {
        let mut state = InputPanelState::default();
        state.draft_mut("t1").push_str("yes");
        let req = text_request("t1", "yes");
        state.submitted(7, &req);
        assert!(state.text_pending("t1"));
        assert_eq!(
            state.status("t1"),
            Some(&InputStatus::Pending(InputKind::Text))
        );
        assert!(state.on_result(&result(7, &req, Ok(())), 1_000));
        assert_eq!(state.draft("t1"), "");
        assert!(!state.text_pending("t1"));
        assert_eq!(
            state.status("t1"),
            Some(&InputStatus::Ok {
                kind: InputKind::Text,
                at_ms: 1_000
            })
        );
    }

    #[test]
    fn failed_send_keeps_draft_and_shows_error() {
        let mut state = InputPanelState::default();
        state.draft_mut("t1").push_str("yes");
        let req = text_request("t1", "yes");
        state.submitted(1, &req);
        assert!(!state.on_result(&result(1, &req, Err("boom")), 0));
        assert_eq!(state.draft("t1"), "yes");
        assert_eq!(
            state.status("t1"),
            Some(&InputStatus::Err {
                kind: InputKind::Text,
                message: "boom".into()
            })
        );
    }

    #[test]
    fn draft_edited_while_sending_is_kept() {
        let mut state = InputPanelState::default();
        state.draft_mut("t1").push_str("yes");
        let req = text_request("t1", "yes");
        state.submitted(1, &req);
        state.draft_mut("t1").push_str(" and more");
        state.on_result(&result(1, &req, Ok(())), 0);
        assert_eq!(state.draft("t1"), "yes and more");
    }

    #[test]
    fn key_sends_leave_draft_and_open_does_not_refresh() {
        let mut state = InputPanelState::default();
        state.draft_mut("t1").push_str("draft");
        let esc = ActionRequest::send("t1", InputKind::Escape, TerminalInput::key(Key::Escape));
        state.submitted(1, &esc);
        assert!(!state.text_pending("t1"));
        assert!(state.on_result(&result(1, &esc, Ok(())), 0));
        assert_eq!(state.draft("t1"), "draft");

        let open = ActionRequest::open("t1");
        state.submitted(2, &open);
        assert!(!state.on_result(&result(2, &open, Ok(())), 0));
        // Unknown ids are ignored.
        assert!(!state.on_result(&result(99, &open, Ok(())), 0));
    }

    #[test]
    fn older_result_does_not_hide_newer_pending_status() {
        let mut state = InputPanelState::default();
        let first = ActionRequest::send("t1", InputKind::Enter, TerminalInput::enter_key());
        let second = ActionRequest::send(
            "t1",
            InputKind::Navigation(Key::Digit(2)),
            TerminalInput::key(Key::Digit(2)),
        );
        state.submitted(1, &first);
        state.submitted(2, &second);
        state.on_result(&result(1, &first, Ok(())), 0);
        assert_eq!(
            state.status("t1"),
            Some(&InputStatus::Pending(InputKind::Navigation(Key::Digit(2))))
        );
    }

    #[test]
    fn interrupt_needs_second_click_within_window() {
        let mut guard = InterruptGuard::default();
        assert!(!guard.click("t1", 0));
        assert!(guard.is_armed("t1", 1_000));
        assert!(!guard.is_armed("t2", 1_000));
        assert!(guard.click("t1", 1_500));
        assert!(!guard.is_armed("t1", 1_500));

        // Too slow: the second click re-arms instead.
        assert!(!guard.click("t1", 10_000));
        assert!(!guard.click("t1", 10_000 + INTERRUPT_CONFIRM_MS + 1));
        assert!(guard.click("t1", 12_100));

        // A click on another terminal doesn't confirm.
        assert!(!guard.click("t1", 20_000));
        assert!(!guard.click("t2", 20_100));
        assert!(!guard.is_armed("t1", 20_100));
    }

    #[test]
    fn plain_enter_submits_shift_enter_does_not() {
        let key = |modifiers| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let mut events = vec![key(egui::Modifiers::SHIFT)];
        assert!(!take_submit_enter(&mut events));
        assert_eq!(events.len(), 1);

        let mut events = vec![key(egui::Modifiers::NONE), egui::Event::Text("x".into())];
        assert!(take_submit_enter(&mut events));
        assert_eq!(events, vec![egui::Event::Text("x".into())]);

        let mut events = vec![key(egui::Modifiers::COMMAND)];
        assert!(take_submit_enter(&mut events));
    }

    #[test]
    fn input_blocked_unless_live_and_writable() {
        let live = Terminal {
            handle: "t1".into(),
            connected: true,
            writable: true,
            ..Terminal::default()
        };
        assert_eq!(input_block_reason(Some(&live), None), None);
        assert!(input_block_reason(None, None).is_some());
        let read_only = Terminal {
            writable: false,
            ..live.clone()
        };
        assert!(input_block_reason(Some(&read_only), None).is_some());
        let disconnected = Terminal {
            connected: false,
            ..live.clone()
        };
        assert!(input_block_reason(Some(&disconnected), None).is_some());
        let exited = ScreenUpdate {
            pending_prompt: None,
            handle: "t1".into(),
            lines: vec![],
            status: Some(TerminalStatus::Exited),
            read_at_ms: 0,
            error: None,
        };
        assert!(input_block_reason(Some(&live), Some(&exited)).is_some());
    }

    #[test]
    fn font_fits_target_columns_within_bounds() {
        // 0.6 pt of width per pt of size: 660 px fits 110 columns at 10 pt.
        assert!((fit_font_size(660.0, 0.6) - 10.0).abs() < 1e-4);
        assert_eq!(fit_font_size(100.0, 0.6), MIN_FONT_SIZE);
        assert_eq!(fit_font_size(5000.0, 0.6), MAX_FONT_SIZE);
        assert_eq!(fit_font_size(500.0, 0.0), MAX_FONT_SIZE);
    }

    #[test]
    fn screen_age_formatting() {
        assert_eq!(format_screen_age(400), "0.4s");
        assert_eq!(format_screen_age(-20), "0.0s");
        assert_eq!(format_screen_age(12_345), "12.3s");
        assert_eq!(format_screen_age(120_000), "2m");
    }

    #[test]
    fn node_states_take_distinct_tones() {
        for (state, tone) in [
            (NodeState::Working, Tone::Info),
            (NodeState::Idle, Tone::Neutral),
            (NodeState::NeedsInput, Tone::Attention),
            (NodeState::Stalled, Tone::Stalled),
            (NodeState::Failed, Tone::Danger),
            (NodeState::Done, Tone::Success),
        ] {
            assert_eq!(kit::state_tone(state), tone, "{state:?}");
        }
    }

    #[test]
    fn a_disabled_tab_does_not_switch_the_view() {
        // A dead worker with a transcript has no live screen.
        let node = node(NodeKind::Worker, false, Some("t1"));
        let mut state = InputPanelState::default();
        agent_pane(&node, &mut state, &mut loaded_view(1), Some(SCREEN_TAB));
        assert!(!state.show_screen);
    }

    #[test]
    fn a_blocked_composer_names_the_reason_in_the_field_or_under_a_draft() {
        let reason = "Answer the prompt above before sending a message.";
        for draft in ["", "half a reply"] {
            let mut state = InputPanelState::default();
            *state.draft_mut("t1") = draft.into();
            let output = frame(|ui| {
                input_area(
                    ui,
                    "t1",
                    &mut state,
                    InputPolicy {
                        composer_blocked: Some(reason),
                        prompt_live: true,
                        ..Default::default()
                    },
                    0,
                    &mut vec![],
                );
            });
            let texts = crate::ui::test_util::texts(&output);
            let hint = format!("{}  {reason}", icons::LOCK);
            assert_eq!(texts.contains(&hint), draft.is_empty(), "{texts:?}");
            assert_eq!(
                texts.iter().any(|t| t == reason),
                !draft.is_empty(),
                "{texts:?}"
            );
        }
    }

    #[test]
    fn an_armed_interrupt_is_filled_with_the_danger_tint() {
        for armed in [false, true] {
            let mut state = InputPanelState::default();
            if armed {
                state.interrupt.click("t1", 0);
            }
            let mut tint = egui::Color32::PLACEHOLDER;
            let output = frame(|ui| {
                tint = tokens::of(ui).tone_bg(Tone::Danger);
                input_area(ui, "t1", &mut state, InputPolicy::default(), 0, &mut vec![]);
            });
            let label = if armed {
                "Confirm interrupt"
            } else {
                "Interrupt"
            };
            let at = crate::ui::test_util::text_center(&output, label).unwrap();
            let filled = crate::ui::test_util::shapes(&output).into_iter().any(|shape| {
                matches!(shape, egui::Shape::Rect(r) if r.fill == tint && r.rect.contains(at))
            });
            assert_eq!(filled, armed);
        }
    }

    /// The sizing pass's disabled copies must not show their tooltips over the real buttons.
    #[test]
    fn hovering_an_enabled_send_shows_only_its_own_tooltip() {
        let ctx = egui::Context::default();
        let mut state = InputPanelState::default();
        *state.draft_mut("t1") = "hi".into();
        let mut at = None;
        let mut moved = false;
        for i in 0..20 {
            // Move once, then rest: the tooltip waits for a still pointer.
            let events = match at {
                Some(pos) if !moved => {
                    moved = true;
                    vec![egui::Event::PointerMoved(pos)]
                }
                _ => vec![],
            };
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, 400.0),
                    )),
                    time: Some(f64::from(i) / 10.0),
                    events,
                    ..Default::default()
                },
                |ui| {
                    input_area(ui, "t1", &mut state, InputPolicy::default(), 0, &mut vec![]);
                },
            );
            output.textures_delta.clear();
            at = at.or_else(|| crate::ui::test_util::text_center(&output, "Send"));
            if i == 19 {
                let texts = crate::ui::test_util::texts(&output);
                assert!(
                    texts.iter().any(|t| t == "Send the text followed by Enter"),
                    "{texts:?}"
                );
                assert!(
                    !texts.iter().any(|t| t == "Type something first."),
                    "{texts:?}"
                );
            }
        }
    }

    #[test]
    fn a_dwarfs_pr_link_sits_in_the_tab_strip_uncollapsed() {
        use crate::review::view::{AgentRef, ReviewRow, ReviewSection};
        let node = node(NodeKind::Worker, true, Some("t1"));
        let row = ReviewRow {
            section: ReviewSection::NeedsLook,
            reason: None,
            fetched_at_ms: Some(0),
            marker_sha: None,
            url: "https://github.com/acme/api/pull/255".into(),
            repo: "acme/api".into(),
            number: 255,
            title: "Round tax per order".into(),
            summary: None,
            agent: Some(AgentRef {
                id: node.id.clone(),
                label: node.label.clone(),
                live: true,
            }),
            agent_handle: None,
            source: "tool",
            marked_ms: 0,
            review_hold_released: false,
            state: None,
            ci: None,
            head_sha: None,
            marker: None,
            marker_on_head: None,
            review_decision: None,
            error: None,
            updated_since_review: false,
        };
        let mut state = InputPanelState::default();
        let output = frame(|ui| {
            let input = PanelInput {
                review_rows: std::slice::from_ref(&row),
                state: &mut state,
                terminal: None,
                sampled_prompt: None,
                sampled_pending: None,
                prompt_transcript: None,
                conversation: None,
                names: &|_| None,
            };
            terminal_panel(ui, &node, None, input, 0);
        });
        let texts = crate::ui::test_util::texts(&output);
        assert!(texts.iter().any(|t| t.starts_with("api#255")), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("PRs")), "{texts:?}");
    }
}
