//! The app side of the King's chat: owns the chat session and draws it in the conversation column.

use eframe::egui;

use super::{StrongholdApp, repaint_once};
use crate::chat::settings::{KingSettings, resolve_model_from_env};
use crate::chat::{ChatConfig, ChatSession, STATUS_REPORT_PROMPT};
use crate::model::{ClanSnapshot, NodeId};
use crate::traffic::{AgentMessage, MessageKind, Traffic};
use crate::ui::chat::{
    ChatAction, ChatPanelState, ChatView, chat_ui, king_menu, king_strip, node_labels, node_names,
};

/// The user writing (or speaking) to the King in the chat.
pub(super) fn user_to_king() -> AgentMessage {
    AgentMessage::new("user", "king", MessageKind::Instruction)
}

pub(super) struct AppChat {
    session: ChatSession,
    panel: ChatPanelState,
    /// Carried out on the next poll, which can reach the whole app.
    requests: Vec<Request>,
    /// A copy of the app's voice setting, refreshed each poll.
    speak_replies: bool,
    /// The poll has no `Ui`; background loads need the context.
    ctx: egui::Context,
}

/// Pane actions only the app can carry out.
enum Request {
    Dictate,
    OpenPalette,
    ToggleSpeakReplies,
}

impl AppChat {
    /// Spawns the chat's `claude` process (or notes that it is missing) with the saved model.
    pub(super) fn start(ctx: &egui::Context, king: &KingSettings) -> Self {
        Self {
            session: ChatSession::spawn(ChatConfig::from_env(king), Some(repaint_once(ctx))),
            panel: ChatPanelState::default(),
            requests: Vec::new(),
            speak_replies: false,
            ctx: ctx.clone(),
        }
    }

    /// Draws the chat and runs what the user did; returns a node whose link was clicked. What
    /// The user sends flies to the King on `traffic`.
    pub(super) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: Option<&ClanSnapshot>,
        traffic: &Traffic,
    ) -> Option<NodeId> {
        let node_name = node_names(snapshot);
        let node_labels = node_labels(snapshot);
        let view = ChatView {
            transcript: &self.session.transcript,
            state: &self.session.state,
            node_labels: &node_labels,
            node_name: &node_name,
            auto_mode: self.session.auto_mode(),
            speak_replies: self.speak_replies,
        };
        let mut select = None;
        for action in chat_ui(ui, &mut self.panel, view) {
            match action {
                // The King has no interactive terminal: review by editing his draft.
                ChatAction::ReviewCommand(command) => {
                    if !self.panel.draft.is_empty() {
                        self.panel.draft.push('\n');
                    }
                    self.panel.draft.push_str(&format!("! {command}"));
                    self.panel.focus_input = true;
                }
                ChatAction::Send(text) => {
                    if self.session.send(&text) {
                        traffic.push(user_to_king());
                    }
                }
                ChatAction::SelectNode(id) => select = Some(id),
                action => self.run(action),
            }
        }
        if !self.requests.is_empty() {
            ui.ctx().request_repaint();
        }
        select
    }

    /// Runs a session action from the pane or from the dock's King strip and menu. Sending,
    /// reviewing a command and selecting a node are the pane's own, in [`AppChat::ui`].
    fn run(&mut self, action: ChatAction) {
        match action {
            ChatAction::Interrupt => self.session.interrupt(),
            ChatAction::Decide {
                request_id,
                decision,
            } => self.session.decide(&request_id, decision),
            ChatAction::NewChat => self.session.new_chat(),
            ChatAction::Compact => {
                self.session.compact();
            }
            ChatAction::Retry => self.session.retry(),
            ChatAction::SetAutoMode(on) => self.session.set_auto_mode(on),
            ChatAction::Dictate => self.requests.push(Request::Dictate),
            ChatAction::OpenPalette => self.requests.push(Request::OpenPalette),
            ChatAction::ToggleSpeakReplies => self.requests.push(Request::ToggleSpeakReplies),
            ChatAction::ReviewCommand(_) | ChatAction::Send(_) | ChatAction::SelectNode(_) => {}
        }
    }

    /// Whether a dock tab strip carries the header's controls this frame.
    pub(super) fn set_docked(&mut self, docked: bool) {
        self.panel.docked = docked;
    }

    /// The King's state pill and New chat in `area` of the dock's tab strip.
    pub(super) fn strip(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let transcript = &self.session.transcript;
        if let Some(action) = king_strip(
            ui,
            area,
            &self.session.state,
            transcript.running,
            transcript.model.as_deref(),
        ) {
            self.run(action);
        }
    }

    /// The King's items in the dock's `···` menu; true when one was picked.
    pub(super) fn menu(&mut self, ui: &mut egui::Ui) -> bool {
        let running = self.session.transcript.running;
        let auto_mode = self.session.auto_mode();
        let picked = king_menu(ui, &self.session.state, running, auto_mode, true);
        picked.map(|action| self.run(action)).is_some()
    }
}

impl AppChat {
    pub(super) fn draft(&self) -> &str {
        &self.panel.draft
    }

    /// The input box's text, for dictation to insert into.
    pub(super) fn draft_mut(&mut self) -> &mut String {
        &mut self.panel.draft
    }

    /// The session, for talking to the King (voice messages and his reply text).
    pub(super) fn session_mut(&mut self) -> &mut ChatSession {
        &mut self.session
    }
}

impl AppChat {
    /// Read-only: the control API and MCP report it, nothing outside the header sets it.
    /// The King's chat process state.
    pub(super) fn state(&self) -> &crate::chat::SessionState {
        &self.session.state
    }

    pub(super) fn auto_mode(&self) -> bool {
        self.session.auto_mode()
    }

    /// The model the chat header shows.
    pub(super) fn running_model(&self) -> Option<&str> {
        self.session.transcript.model.as_deref()
    }

    /// Applies saved King settings: restarts his process (same conversation) when the
    /// effective model (`STRONGHOLD_CHAT_MODEL` still wins) or the effort changed.
    pub(super) fn apply_king_settings(&mut self, king: &KingSettings) {
        let model = resolve_model_from_env(king).model().map(str::to_owned);
        let effort = king.normalized().effort;
        if self.session.set_model(model, effort) {
            log::info!("chat: restarting the King with new settings");
        }
    }

    pub(super) fn set_auto_mode(&mut self, on: bool) {
        self.session.set_auto_mode(on);
    }
}

impl StrongholdApp {
    pub(super) fn poll_chat(&mut self) {
        self.chat
            .session
            .set_quota_context(crate::chat::config::quota_context(
                &self.quotas,
                self.whip_window.spawn(),
                super::now_ms(),
            ));
        self.chat.session.poll();
        for message in self.chat.session.take_ledger_calls() {
            self.traffic.push(message);
        }
        for request in std::mem::take(&mut self.chat.requests) {
            match request {
                // A dictation already running keeps its destination.
                Request::Dictate if self.dictation.machine().is_recording() => {}
                Request::Dictate => {
                    // Focused, so the text lands at the cursor.
                    self.chat.panel.focus_input = true;
                    self.start_dictation();
                }
                Request::OpenPalette => {
                    let ctx = self.chat.ctx.clone();
                    self.search.open();
                    self.load_quick_commands(&ctx);
                }
                Request::ToggleSpeakReplies => self.toggle_speak_replies(),
            }
        }
        self.chat.speak_replies = self.speak_replies();
    }

    /// Cmd+J: hide the conversation pane when it shows the King's chat, else show his chat
    /// with the cursor in it. A chat tabbed behind another pane comes to the front instead.
    pub(super) fn toggle_chat(&mut self) {
        use crate::ui::dock::Pane;
        let behind =
            self.panes.contains(Pane::Conversation) && !self.panes.is_visible(Pane::Conversation);
        if self.shows_chat() && !behind {
            self.hide_conversation();
        } else {
            self.open_chat();
        }
    }

    /// Selects the King, brings the conversation pane forward and focuses the chat's input.
    pub(super) fn open_chat(&mut self) {
        self.hold_focus_request = None;
        self.chat_hidden = false;
        self.select_king();
        self.bring_forward = Some(crate::ui::dock::Pane::Conversation);
        self.chat.panel.focus_input = true;
    }

    /// Whether the conversation column shows the King's chat now.
    pub(super) fn shows_chat(&self) -> bool {
        use crate::ui::columns::{Picked, shows_chat};
        let picked = if self.clan.selection().len() > 1 {
            Picked::Other
        } else if self.king_selected() {
            Picked::King
        } else if self.selected_node().is_some() {
            Picked::Other
        } else {
            Picked::Nothing
        };
        shows_chat(picked, self.chat_hidden)
    }

    /// Whether the chat can take a message now.
    pub(super) fn chat_ready(&self) -> bool {
        self.chat.session.can_send()
    }

    /// Whether the King is working on a chat turn.
    pub(super) fn king_thinking(&self) -> bool {
        self.chat.session.is_thinking()
    }

    /// Opens the chat and sends the Status report prompt, as its button's `ChatAction::Send`
    /// does.
    pub(super) fn status_report(&mut self) {
        self.open_chat();
        self.chat.session.send(STATUS_REPORT_PROMPT);
        self.farm.pulse(crate::ui::farm::Pulse::StatusReport);
    }
}
