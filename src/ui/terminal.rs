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
use crate::ui::chat::TranscriptView;
use crate::ui::clan_view::state_color;
use crate::ui::styled_view::styled_view;
use crate::ui::term_style::AgentKind;

/// Columns the screen font is sized to fit in the panel width.
const TARGET_COLUMNS: f32 = 110.0;
const MIN_FONT_SIZE: f32 = 8.0;
const MAX_FONT_SIZE: f32 = 14.0;
/// Styled lines wrap, so they need not shrink as far as a fixed-column screen.
const STYLED_MIN_FONT_SIZE: f32 = 10.5;

/// A second Interrupt click within this window confirms it.
pub const INTERRUPT_CONFIRM_MS: i64 = 2_000;
/// How long "sent ✓" stays visible.
const OK_STATUS_MS: i64 = 4_000;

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
            InputKind::Text | InputKind::SuggestedCommand => "sent ✓".into(),
            InputKind::Enter => "Enter sent ✓".into(),
            InputKind::Escape => "Esc sent ✓".into(),
            InputKind::Navigation(_) => "key sent ✓".into(),
            InputKind::Interrupt => "interrupt sent ✓".into(),
            InputKind::Open => "opened in Orca ✓".into(),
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
#[derive(Debug, Default)]
pub struct InputPanelState {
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
}

impl InputPanelState {
    pub fn review_command(&mut self, handle: String, command: String) {
        self.show_screen = false;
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
    /// Whether a node id names a node in the current snapshot (only those become links).
    pub is_node: &'a dyn Fn(&NodeId) -> bool,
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
/// sits in the conversation header instead.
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

    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if ui
                .button("×")
                .on_hover_text("Close (clears selection)")
                .clicked()
            {
                response.close = true;
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&node.label).strong()).wrap());
            });
        });
    });
    ui.horizontal(|ui| {
        if node.kind != NodeKind::Subagent
            && ui
                .button(egui::RichText::new("Close…").color(ui.visuals().error_fg_color))
                .on_hover_text("Kill this session in Orca (asks first) — x")
                .clicked()
        {
            response.close_session = true;
        }
        if crate::voice::call::callable(node)
            && ui
                .button("📞 Talk")
                .on_hover_text(
                    "Voice call: the talk hotkey speaks to this dwarf, and its replies are read \
                     aloud in its own voice until you hang up",
                )
                .clicked()
        {
            response.call = true;
        }
    });
    ui.add_space(4.0);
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
                                ui.separator();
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
    header(ui, node, screen, handle.is_some(), usage, now_ms);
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
    let mut edit = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    edit.cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(draft.chars().count()),
        )));
    edit.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
    true
}

/// Below this width the conversation's Orca actions sit under its title.
const ACTIONS_INLINE_MIN_WIDTH: f32 = 420.0;

/// Text of the switch to the agent's conversation.
pub const CHAT_TAB: &str = "Chat";
/// Text of the switch to the terminal's live screen.
pub const SCREEN_TAB: &str = "Screen";

/// The conversation column for `node`: a one-line title, then its conversation (the whole
/// session, from its transcript) or live screen, with a verified prompt above the composer.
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
        is_node,
        review_rows,
    } = input;
    let has_chat = conversation.is_some();
    // A narrow pane gives the actions their own row, so the title keeps its room.
    let actions_below = ui.available_width() < ACTIONS_INLINE_MIN_WIDTH;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new("×")
                        .min_size(egui::Vec2::splat(ui.spacing().interact_size.y)),
                )
                .on_hover_text("Close (clears selection)")
                .clicked()
            {
                response.close = true;
            }
            if handle.is_some() {
                view_menu(ui, state, has_chat);
            }
            if !actions_below {
                agent_actions(ui, node, handle, &mut response);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let color = state_color(node.state, ui.visuals().dark_mode);
                crate::ui::widgets::state_pill(ui, color, state_label(node.state));
                crate::ui::chat::model_label(
                    ui,
                    conversation
                        .as_ref()
                        .and_then(|view| view.transcript.model.as_deref()),
                );
                let has_prs = review_rows
                    .iter()
                    .any(|row| row.agent.as_ref().is_some_and(|agent| agent.id == node.id));
                let name_width = if has_prs && !actions_below {
                    ui.available_width() * 0.4
                } else {
                    ui.available_width()
                };
                ui.allocate_ui_with_layout(
                    egui::vec2(name_width, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&node.label).strong()).truncate(),
                        )
                    },
                )
                .inner
                .on_hover_text(&node.label);
                if !actions_below {
                    response.review =
                        crate::ui::review::agent_pr_buttons(ui, &node.id, review_rows)
                            .or(response.review.take());
                }
            });
        });
    });
    crate::status_summary::show_chat(ui, node, now_ms, &mut state.summary_collapsed);
    if actions_below {
        if review_rows
            .iter()
            .any(|row| row.agent.as_ref().is_some_and(|agent| agent.id == node.id))
        {
            ui.horizontal(|ui| {
                response.review = crate::ui::review::agent_pr_buttons(ui, &node.id, review_rows)
                    .or(response.review.take());
            });
        }
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                agent_actions(ui, node, handle, &mut response);
            });
        });
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled_ui(has_chat, |ui| {
                ui.selectable_label(
                    has_chat && !state.show_screen && !state.show_scrollback,
                    CHAT_TAB,
                )
            })
            .inner
            .clicked()
        {
            state.show_screen = false;
            state.show_scrollback = false;
        }
        if ui
            .add_enabled_ui(handle.is_some(), |ui| {
                ui.selectable_label(
                    (state.show_screen || !has_chat) && !state.show_scrollback,
                    SCREEN_TAB,
                )
            })
            .inner
            .clicked()
        {
            state.show_screen = true;
            state.show_scrollback = false;
        }
    });
    ui.separator();

    let agent = AgentKind::from_identity(node.agent.as_ref());
    let Some(handle) = handle else {
        if conversation.is_some() {
            response.select = crate::ui::chat::transcript_conversation(
                ui,
                ("agent_conversation", &node.id),
                conversation,
                false,
                is_node,
                node.worktree_path.as_deref().map(std::path::Path::new),
            );
        } else {
            ui.weak(match node.kind {
                NodeKind::Subagent => "Subagents have no terminal.",
                _ => "No live terminal.",
            });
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
        .show(ui, |ui| {
            if let Some(pending) = pending.filter(|_| !raw_keys) {
                prompt_card::show(
                    ui,
                    prompt_card::Card {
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
                ui.weak("Reading the prompt…");
            } else if !raw_keys && prompt.is_some() {
                ui.weak("The agent is waiting at a prompt. Reading the prompt…");
                if ui.button("Open Screen").clicked() {
                    state.show_screen = true;
                    state.show_scrollback = false;
                }
            } else if !raw_keys && needs_input {
                ui.weak("The agent is waiting on a reply. Use the composer below.");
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
            ui.weak(if node.agent.is_some() {
                "Session transcript unresolved. Showing Screen until chat is available."
            } else {
                "This terminal has no conversation. Showing Screen."
            });
        }
        screen_view(ui, "terminal_screen", screen, agent, needs_input);
        return response;
    }
    if state.show_scrollback {
        state.scrollback.show(ui, handle);
        return response;
    }
    let working = node.state == NodeState::Working;
    response.select = crate::ui::chat::transcript_conversation(
        ui,
        ("agent_conversation", &node.id),
        conversation.as_deref_mut(),
        working,
        is_node,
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
    let modal =
        egui::Modal::new(egui::Id::new(("shell_command_review", handle))).show(ui.ctx(), |ui| {
            ui.set_max_width(560.0);
            ui.heading(format!("Run in {label}?"));
            ui.label("This command came from agent text. Review it before running.");
            ui.add(
                egui::Label::new(egui::RichText::new(format!("! {command}")).monospace()).wrap(),
            );
            ui.horizontal(|ui| {
                run = ui
                    .add_enabled(blocked.is_none(), egui::Button::new("Run command"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
            if let Some(reason) = blocked {
                ui.weak(reason);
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

/// Scrollback preserves the selected tab for the return to live content.
fn view_menu(ui: &mut egui::Ui, state: &mut InputPanelState, has_chat: bool) {
    let current = if state.show_scrollback {
        "Scrollback"
    } else if state.show_screen || !has_chat {
        SCREEN_TAB
    } else {
        CHAT_TAB
    };
    egui::containers::menu::MenuButton::from_button(
        egui::Button::new("⋯").min_size(egui::Vec2::splat(ui.spacing().interact_size.y)),
    )
    .ui(ui, |ui| {
        if ui
            .checkbox(&mut (current == "Scrollback"), "Scrollback")
            .on_hover_text("Earlier terminal output retained by Orca")
            .clicked()
        {
            state.show_scrollback = true;
            ui.close();
        }
    })
    .0
    .on_hover_text(format!("View: {current}"));
}

/// Orca actions for `node`, in a right-to-left header. Hidden for the King and subagents,
/// which have no terminal of their own.
fn agent_actions(
    ui: &mut egui::Ui,
    node: &Node,
    handle: Option<&str>,
    response: &mut TerminalPanelResponse,
) {
    if matches!(node.kind, NodeKind::King | NodeKind::Subagent) {
        return;
    }
    ui.add_enabled_ui(handle.is_some(), |ui| {
        if let Some(action) = crate::ui::review::node_orca_menu(ui, &node.id) {
            response.review = Some(action);
        }
    });
    let open = ui
        .add_enabled(
            handle.is_some(),
            crate::ui::widgets::orca_button(ui, handle.is_some()),
        )
        .on_hover_text(format!(
            "Show this terminal's tab in Orca ({})",
            ui.ctx().format_shortcut(&OPEN_SHORTCUT)
        ))
        .on_disabled_hover_text("No live terminal.");
    if open.clicked()
        && let Some(handle) = handle
    {
        response.requests.push(ActionRequest::open(handle));
    }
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
    if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
        requests.push(ActionRequest::send(
            handle,
            InputKind::Navigation(key),
            TerminalInput::key(key),
        ));
    }
}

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
    let enabled = policy.blocked.is_none();
    let composer_enabled = policy.composer_blocked.is_none();
    let disabled_text = policy.composer_blocked.unwrap_or_default();
    let edit_id = input_id(handle);
    let text_pending = state.text_pending(handle);
    let can_send = composer_enabled && !text_pending && !state.draft(handle).trim().is_empty();

    ui.add_space(4.0);
    // Enter sends; take it before the text box sees it (Shift+Enter still inserts a newline).
    let enter_pressed =
        ui.memory(|m| m.has_focus(edit_id)) && ui.input_mut(|i| take_submit_enter(&mut i.events));
    let mut send_text = enter_pressed && can_send;

    ui.scope(|ui| {
        let focus_hint = ui.ctx().format_shortcut(&FOCUS_SHORTCUT);
        let response = ui
            .add(
                egui::TextEdit::multiline(state.draft_mut(handle))
                    .id(edit_id)
                    .hint_text(format!("Reply, ! command or /command…  {focus_hint} focuses"))
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            )
            .on_disabled_hover_text(disabled_text)
            .on_hover_text(format!("{focus_hint}: focus at the end of your draft. Enter sends; Shift+Enter adds a line."));
        crate::ui::widgets::focus_ring(ui, &response);
    });

    ui.horizontal_wrapped(|ui| {
        let send = ui
            .add_enabled(
                can_send,
                crate::ui::widgets::primary_button(ui, can_send, "Send"),
            )
            .on_hover_text("Send the text followed by Enter")
            .on_disabled_hover_text(if composer_enabled {
                "Type something first."
            } else {
                disabled_text
            });
        send_text |= send.clicked();

        let key_button = |ui: &mut egui::Ui, label: &str, hover: &str| {
            ui.add_enabled(enabled, egui::Button::new(label))
                .on_hover_text(hover)
                .on_disabled_hover_text(disabled_text)
                .clicked()
        };
        if policy.raw_keys && key_button(ui, "⏎", "Send a bare Enter (accept the default choice)")
        {
            requests.push(ActionRequest::send(
                handle,
                InputKind::Enter,
                TerminalInput::enter_key(),
            ));
        }
        if (policy.raw_keys || !policy.prompt_live) && key_button(ui, "Esc", "Send the Escape key")
        {
            requests.push(ActionRequest::send(
                handle,
                InputKind::Escape,
                TerminalInput::key(Key::Escape),
            ));
        }

        if policy.raw_keys {
            raw_key_button(ui, handle, "Shift-Tab", Key::ShiftTab, enabled, requests);
            ui.add_enabled_ui(enabled, |ui| {
                ui.menu_button("Keys…", |ui| {
                    ui.label("Bare letters (without Enter)");
                    for letters in ['a'..='z', 'A'..='Z'] {
                        ui.horizontal_wrapped(|ui| {
                            for letter in letters {
                                raw_key_button(
                                    ui,
                                    handle,
                                    &letter.to_string(),
                                    Key::Letter(letter),
                                    true,
                                    requests,
                                );
                            }
                        });
                    }
                    ui.separator();
                    ui.label("Ctrl chords");
                    ui.horizontal_wrapped(|ui| {
                        for letter in 'a'..='z' {
                            if letter != 'c' {
                                raw_key_button(
                                    ui,
                                    handle,
                                    &format!("Ctrl-{}", letter.to_ascii_uppercase()),
                                    Key::Ctrl(letter),
                                    true,
                                    requests,
                                );
                            }
                        }
                    });
                    ui.weak("Ctrl-C: use Interrupt (click twice)");
                });
            });

            ui.horizontal_wrapped(|ui| {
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
        let armed = state.interrupt.is_armed(handle, now_ms);
        let (label, hover) = if armed {
            ("Confirm interrupt", "Click again to send Ctrl-C")
        } else {
            ("Interrupt", "Send Ctrl-C (click twice within 2 s)")
        };
        let mut button = egui::Button::new(label);
        if armed {
            button = button.fill(ui.visuals().error_fg_color.gamma_multiply(0.35));
            // Repaint when the confirm window closes so the button resets.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(
                    u64::try_from(INTERRUPT_CONFIRM_MS).unwrap_or(0),
                ));
        }
        let interrupt = ui
            .add_enabled(enabled, button)
            .on_hover_text(hover)
            .on_disabled_hover_text(disabled_text);
        if interrupt.clicked() && state.interrupt.click(handle, now_ms) {
            requests.push(ActionRequest::send(
                handle,
                InputKind::Interrupt,
                TerminalInput::interrupt_key(),
            ));
        }
    });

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

    if let Some(reason) = policy.composer_blocked {
        ui.weak(reason);
    }
    if state
        .pending
        .values()
        .any(|p| p.handle == handle && p.kind == InputKind::Answer)
    {
        ui.weak("Sending answer…");
    } else if let Some(status) = state.answer_status(handle, now_ms) {
        ui.label(if !status.active && status.outcome.complete() {
            "Sent.".to_owned()
        } else {
            prompt_card::outcome_text(&status.outcome)
        });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
    status_line(ui, state.status(handle), now_ms);
    ui.add_space(2.0);
}

fn status_line(ui: &mut egui::Ui, status: Option<&InputStatus>, now_ms: i64) {
    match status {
        Some(InputStatus::Pending(_)) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("sending…");
            });
        }
        Some(InputStatus::Ok { kind, at_ms }) if now_ms - at_ms < OK_STATUS_MS => {
            let color = state_color(NodeState::Done, ui.visuals().dark_mode);
            ui.colored_label(color, kind.done_label());
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        Some(InputStatus::Err { kind, message }) => {
            let text = format!("{}: {message}", kind.failed_label());
            ui.add(
                egui::Label::new(egui::RichText::new(&text).color(ui.visuals().error_fg_color))
                    .truncate(),
            )
            .on_hover_text(text);
        }
        _ => {
            // Keep the panel height steady.
            ui.label("");
        }
    }
}

fn header(
    ui: &mut egui::Ui,
    node: &Node,
    screen: Option<&ScreenUpdate>,
    has_screen: bool,
    usage: Option<&Usage>,
    now_ms: i64,
) {
    egui::Grid::new("terminal_panel_header")
        .num_columns(2)
        .spacing([8.0, 2.0])
        .show(ui, |ui| {
            ui.weak("kind");
            ui.label(crate::ui::icons::with_icon(
                ui,
                crate::ui::icons::kind_icon(node.kind),
                kind_label(node.kind),
                egui::TextStyle::Body,
                None,
            ));
            ui.end_row();

            ui.weak("state");
            let color = state_color(node.state, ui.visuals().dark_mode);
            ui.horizontal(|ui| {
                crate::ui::widgets::state_pill(ui, color, state_label(node.state));
            });
            ui.end_row();

            if let Some(agent) = &node.agent {
                ui.weak("agent");
                ui.label(agent.as_str());
                ui.end_row();
            }
            if let Some(repo) = node
                .worktree_path
                .as_deref()
                .and_then(crate::model::repo_of)
            {
                ui.weak("repo");
                ui.label(repo);
                ui.end_row();
            }
            if let Some(run) = &node.run_id {
                ui.weak("run");
                ui.add(egui::Label::new(run.as_str()).truncate());
                ui.end_row();
            }
            if let Some(task) = &node.task_id {
                ui.weak("task");
                ui.add(egui::Label::new(task.as_str()).truncate());
                ui.end_row();
            }
            if let Some(branch) = &node.branch {
                ui.weak("branch");
                ui.add(egui::Label::new(branch.as_str()).truncate());
                ui.end_row();
            }
            if let Some(worktree) = &node.worktree_path {
                ui.weak("worktree");
                crate::ui::file_links::label(ui, worktree.as_str(), true)
                    .on_hover_text(worktree.as_str());
                ui.end_row();
            }
            if let Some(handle) = &node.terminal_handle {
                ui.weak("terminal");
                ui.add(egui::Label::new(handle.as_str()).truncate());
                ui.end_row();
            }
            if let Some(usage) = usage {
                ui.weak("tokens");
                ui.label(usage.label()).on_hover_text(usage.detail());
                ui.end_row();
            }
            if has_screen {
                ui.weak("screen");
                match screen {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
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
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(err).color(ui.visuals().error_fg_color),
                                    )
                                    .truncate(),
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
        ui.weak("Waiting for the live screen…");
        return;
    };
    if let Some(error) = &screen.error {
        ui.colored_label(ui.visuals().warn_fg_color, error);
    }
    let font_size = screen_font(ui, ui.available_width())
        .size
        .max(STYLED_MIN_FONT_SIZE);
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            if raw {
                egui::ScrollArea::both()
                    .id_salt((id_salt, &screen.handle, "raw"))
                    .auto_shrink(false)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &screen.lines {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(line).monospace().size(font_size),
                                )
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
                            is_node: &|_| false,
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
                            is_node: &|_| false,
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
                        is_node: &|_| false,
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
                is_node: &|_| false,
            };
            terminal_panel(ui, node, None, input, 0)
        })
    }

    #[test]
    fn agent_and_envoy_headers_show_the_transcript_model() {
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
            crate::ui::test_util::click_label("claude-test-model", |ui| {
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
                        is_node: &|_| false,
                    },
                    0,
                )
            });
        }
    }

    #[test]
    fn progress_summary_and_age_are_visible_above_the_conversation() {
        let mut dwarf = node(NodeKind::Terminal, true, Some("t1"));
        dwarf.status_summary = Some(crate::status_summary::Summary {
            text: "Gating after rebase; waiting on CI.".into(),
            updated_at_ms: 1,
            source: "auto".into(),
        });
        let output = chat_frame(&dwarf);
        assert!(
            crate::ui::test_util::text_center(&output, "Gating after rebase; waiting on CI.")
                .is_some()
        );
        assert!(crate::ui::test_util::text_center(&output, "updated 0 min ago · auto").is_some());
    }

    #[test]
    fn pane_header_has_no_whip_button() {
        for kind in [NodeKind::Worker, NodeKind::Coordinator, NodeKind::Terminal] {
            for live in [true, false] {
                let output = chat_frame(&node(kind, live, Some("t1")));
                assert!(crate::ui::test_util::text_center(&output, "Whip").is_none());
            }
        }
        let response = click_in_chat(&node(NodeKind::Worker, true, Some("t1")), "×");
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
    fn narrow_conversation_keeps_the_actions_on_their_own_row() {
        let node = node(NodeKind::Worker, true, Some("t1"));
        let mut state = InputPanelState::default();
        let response = crate::ui::test_util::click_label("Open in Orca", |ui| {
            ui.set_max_width(ACTIONS_INLINE_MIN_WIDTH - 1.0);
            let input = PanelInput {
                review_rows: &[],
                state: &mut state,
                terminal: None,
                sampled_prompt: None,
                sampled_pending: None,
                prompt_transcript: None,
                conversation: None,
                is_node: &|_| false,
            };
            terminal_panel(ui, &node, None, input, 0)
        });
        assert_eq!(response.requests, vec![ActionRequest::open("t1")]);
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
                    is_node: &|_| false,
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
        assert!(has("⋯") && has(CHAT_TAB) && has(SCREEN_TAB), "{texts:?}");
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
                    is_node: &|_| false,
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
                "1",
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
                        is_node: &|_| false,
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
    fn view_menu_contains_only_scrollback_and_preserves_draft_and_tab() {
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
                    |ui| view_menu(ui, &mut state, true),
                );
                output.textures_delta.clear();
                output
            };
            for label in ["⋯", "Scrollback"] {
                draw(vec![]);
                draw(vec![]);
                let output = draw(vec![]);
                if label == "Scrollback" {
                    assert!(egui::Popup::is_any_open(&ctx));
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
                is_node: &|_| false,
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
        for label in ["Open in Orca", "Review in Orca", "⋯", "×"] {
            assert!(
                text_center(&conversation, label).is_some(),
                "{label} in chat"
            );
        }
        for label in ["Whip", "Scrollback", "kind", "terminal"] {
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
}
