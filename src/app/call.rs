//! The app side of a voice call with a dwarf ([`crate::voice::call`]): opening and hanging up,
//! routing the talk hotkey's transcripts to the dwarf, typing them into its terminal, reading
//! its turns from its session file, and speaking the narrator's words in its voice.
//!
//! Messages go through a runner of their own and Esc through another, so a call never waits
//! behind the app's other terminal actions, and "stop" never waits behind a message.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use super::StrongholdApp;
use crate::actions::{Action, ActionId, ActionRunner, Key, OrcaExecutor};
use crate::chat::ChatSession;
use crate::model::{NodeId, NodeState};
use crate::orca::TerminalInput;
pub(super) use crate::voice::call::callable;
use crate::voice::call::narrator::Narrator;
use crate::voice::call::phrases;
use crate::voice::call::turns::TurnTail;
use crate::voice::call::{Call, CallInfo, CallPhase, Step};
use crate::voice::talk::VoiceTarget;

const CONNECT_SOUND: &str = "/System/Library/Sounds/Tink.aiff";
const SEND_SOUND: &str = "/System/Library/Sounds/Pop.aiff";
const HANG_UP_SOUND: &str = "/System/Library/Sounds/Bottle.aiff";
const SOUND_VOLUME: f32 = 0.35;

/// What a talk target took from the talk machine this frame.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Routed {
    /// Said on the open call.
    Said(String),
    /// "Put me through to <exact name>" at the King's desk.
    Connect(NodeId),
}

struct Line {
    call: Call<Narrator>,
    tail: Option<TurnTail>,
    /// The call said it can't read the dwarf's replies.
    deaf_noted: bool,
}

#[derive(Default)]
pub(super) struct AppCall {
    line: Option<Line>,
    sends: Option<ActionRunner>,
    keys: Option<ActionRunner>,
    /// Messages of the open call being typed in.
    in_flight: Vec<ActionId>,
    pub(super) routed: Vec<Routed>,
    /// The speaker has a dwarf's voice; the King's comes back before he speaks.
    pub(super) dwarf_voice: bool,
}

impl AppCall {
    pub(super) fn is_open(&self) -> bool {
        self.line.is_some()
    }

    /// The dwarf on the line.
    pub(super) fn node(&self) -> Option<&NodeId> {
        self.line.as_ref().map(|l| &l.call.info.node)
    }

    pub(super) fn view(&self, speaking: bool) -> Option<(&str, CallPhase)> {
        let line = self.line.as_ref()?;
        Some((line.call.info.name.as_str(), line.call.phase(speaking)))
    }

    /// The user pressed the talk key: the reply being spoken stays silent.
    pub(super) fn mute(&mut self) {
        if let Some(line) = &mut self.line {
            line.call.mute();
        }
    }

    fn runner<'a>(
        slot: &'a mut Option<ActionRunner>,
        repaint: &Arc<dyn Fn() + Send + Sync>,
    ) -> &'a mut ActionRunner {
        slot.get_or_insert_with(|| {
            let repaint = repaint.clone();
            ActionRunner::spawn(OrcaExecutor::default(), Some(Box::new(move || repaint())))
        })
    }
}

/// The open call as the talk machine's target: it takes every transcript.
pub(super) struct CallTarget<'a> {
    pub(super) routed: &'a mut Vec<Routed>,
}

impl VoiceTarget for CallTarget<'_> {
    fn can_send(&self) -> bool {
        true
    }
    fn is_running(&self) -> bool {
        false
    }
    fn is_up(&self) -> bool {
        true
    }
    fn send_voice(&mut self, text: &str) -> bool {
        self.take_local(text)
    }
    fn interrupt(&mut self) {}
    fn take_local(&mut self, text: &str) -> bool {
        self.routed.push(Routed::Said(text.to_owned()));
        true
    }
}

/// The King's chat, with "put me through to <exact dwarf name>" handled by Stronghold at once
/// (the King takes half a minute; anything fuzzier still goes to him).
pub(super) struct FrontDesk<'a> {
    pub(super) chat: &'a mut ChatSession,
    pub(super) dwarves: &'a [(NodeId, String)],
    pub(super) routed: &'a mut Vec<Routed>,
}

impl VoiceTarget for FrontDesk<'_> {
    fn can_send(&self) -> bool {
        self.chat.can_send()
    }
    fn is_running(&self) -> bool {
        VoiceTarget::is_running(&*self.chat)
    }
    fn is_up(&self) -> bool {
        VoiceTarget::is_up(&*self.chat)
    }
    fn send_voice(&mut self, text: &str) -> bool {
        self.chat.send_voice(text)
    }
    fn interrupt(&mut self) {
        self.chat.interrupt();
    }
    fn take_local(&mut self, text: &str) -> bool {
        let Some(target) = phrases::connect_target(&phrases::normalize(text)) else {
            return false;
        };
        match phrases::match_name(&target, self.dwarves) {
            Some(node) => {
                self.routed.push(Routed::Connect(node.clone()));
                true
            }
            None => false,
        }
    }
}

fn play(sound: &str) {
    if let Err(e) = crate::notify::play_sound(Path::new(sound), SOUND_VOLUME) {
        log::debug!("call: sound {sound}: {e:#}");
    }
}

impl StrongholdApp {
    /// Callable dwarves and their names, for "put me through to …".
    pub(super) fn callable_dwarves(&self) -> Vec<(NodeId, String)> {
        self.snapshot
            .iter()
            .flat_map(|s| s.agent_nodes())
            .filter(|n| callable(n))
            .map(|n| (n.id.clone(), n.label.clone()))
            .collect()
    }

    /// Opens a call with `id` (hanging up any other). Returns the dwarf's name.
    pub(super) fn open_call(&mut self, id: &NodeId) -> Result<String, String> {
        let node = self
            .snapshot
            .as_ref()
            .and_then(|s| s.node(id))
            .ok_or_else(|| format!("no agent {id}"))?;
        if !callable(node) {
            return Err(format!(
                "{} can't take a call: only live Claude or Codex dwarves can",
                node.label
            ));
        }
        if self.talk.call.node() == Some(id) {
            return Ok(node.label.clone());
        }
        let handle = node.terminal_handle.clone().unwrap_or_default();
        let mission = node.mission.as_ref().map(|m| m.text.clone());
        let voice =
            crate::voice::call::voice_for(&node.label, self.talk.voices(), self.talk.king_voice());
        let info = CallInfo {
            node: id.clone(),
            handle: handle.clone(),
            name: node.label.clone(),
            mission: mission.clone(),
            agent: node.agent.clone(),
            voice,
        };
        if self.talk.call.is_open() {
            self.hang_up(None);
        }
        let repaint = self.talk.repaint();
        let narrator = Narrator::start(&info.name, mission.as_deref(), repaint);
        let tail = self.call_transcript(&handle).map(|p| TurnTail::open(&p));
        let name = info.name.clone();
        log::info!(
            "call: on the line with {name} ({handle}; replies {})",
            if tail.is_some() {
                "readable"
            } else {
                "not found yet"
            }
        );
        self.talk.call.line = Some(Line {
            call: Call::new(info, narrator, Instant::now()),
            tail,
            deaf_noted: false,
        });
        self.talk.call.in_flight.clear();
        play(CONNECT_SOUND);
        self.select_and_focus(id.clone());
        Ok(name)
    }

    /// Ends the call; `notice` is shown in the pill.
    pub(super) fn hang_up(&mut self, notice: Option<String>) {
        let Some(line) = self.talk.call.line.take() else {
            return;
        };
        log::info!("call: hung up with {}", line.call.info.name);
        self.talk.call.in_flight.clear();
        if self.talk.call.dwarf_voice {
            // The dwarf stops mid-sentence; the King never speaks with its voice.
            self.stop_speaking();
        }
        play(HANG_UP_SOUND);
        self.restore_king_voice();
        let text = notice.unwrap_or_else(|| format!("Call with {} ended", line.call.info.name));
        self.talk_info(text);
    }

    fn call_transcript(&self, handle: &str) -> Option<std::path::PathBuf> {
        self.claude_data
            .as_ref()?
            .conversation_path(handle)
            .map(Path::to_path_buf)
    }

    /// Speaks `text` in the voice of the dwarf on the line.
    fn call_speak(&mut self, text: &str) {
        let Some(line) = &self.talk.call.line else {
            return;
        };
        let voice = line.call.info.voice.clone();
        if !self.talk.speak_as(voice.as_deref(), text) {
            return;
        }
        self.talk.call.dwarf_voice = true;
    }

    pub(super) fn restore_king_voice(&mut self) {
        if std::mem::take(&mut self.talk.call.dwarf_voice) {
            self.talk.restore_voice();
        }
    }

    /// Runs the call for this frame: what was said, message results, the dwarf's turns, the
    /// narrator. Call after the talk machine's tick.
    pub(super) fn call_logic(&mut self) {
        let now = Instant::now();
        for routed in std::mem::take(&mut self.talk.call.routed) {
            match routed {
                Routed::Connect(id) => self.connect(&id, None),
                Routed::Said(text) => {
                    let Some(line) = &mut self.talk.call.line else {
                        continue;
                    };
                    let step = line.call.utterance(&text, now);
                    self.call_step(step, Some(&text));
                }
            }
        }
        let results: Vec<_> = self
            .talk
            .call
            .sends
            .as_ref()
            .map(ActionRunner::poll)
            .unwrap_or_default();
        for result in results {
            let Some(at) = self
                .talk
                .call
                .in_flight
                .iter()
                .position(|id| *id == result.id)
            else {
                continue;
            };
            self.talk.call.in_flight.remove(at);
            self.poller
                .send(crate::poller::PollerCommand::RefreshScreen);
            let step = self
                .talk
                .call
                .line
                .as_mut()
                .and_then(|l| l.call.sent(&result.outcome, now));
            if let Some(step) = step {
                self.call_step(step, None);
            }
        }
        if let Some(keys) = &self.talk.call.keys {
            for result in keys.poll() {
                if let Err(e) = result.outcome {
                    log::warn!("call: Esc not delivered: {e}");
                }
            }
        }
        let Some(node_id) = self.talk.call.node().cloned() else {
            return;
        };
        let node = self.snapshot.as_ref().and_then(|s| s.node(&node_id));
        let Some(node) = node.filter(|n| callable(n)) else {
            let name = self
                .talk
                .call
                .line
                .as_ref()
                .map(|l| l.call.info.name.clone())
                .unwrap_or_default();
            self.hang_up(Some(format!("{name} left; the call ended")));
            return;
        };
        let needs_ok = node.state == NodeState::NeedsInput;
        let handle = node.terminal_handle.clone().unwrap_or_default();
        let path = self.call_transcript(&handle);
        let mut steps = Vec::new();
        if let Some(line) = &mut self.talk.call.line {
            if let Some(path) = &path
                && line.tail.as_ref().map(TurnTail::path) != Some(path.as_path())
            {
                // Found late, or the session changed (a new conversation in the same terminal).
                line.tail = Some(TurnTail::open(path));
            }
            if line.tail.is_none()
                && !line.deaf_noted
                && now.duration_since(line.call.opened()) > std::time::Duration::from_secs(5)
            {
                line.deaf_noted = true;
                log::warn!(
                    "call: no session file for {}; replies won't be read aloud",
                    line.call.info.name
                );
                steps.push(Step::Speak(
                    "My replies will only show on screen this time; I can't read them out.".into(),
                ));
            }
            let events = line.tail.as_mut().map(|t| t.poll(now)).unwrap_or_default();
            for event in events {
                line.call.turn(event, now);
            }
            steps.extend(line.call.set_needs_ok(needs_ok));
            steps.extend(line.call.tick(now));
        }
        for step in steps {
            self.call_step(step, None);
        }
    }

    /// Does what the call asked; `said` is the utterance that led to it.
    fn call_step(&mut self, step: Step, said: Option<&str>) {
        match step {
            Step::Send(text) => {
                let Some(line) = &self.talk.call.line else {
                    return;
                };
                let action = Action::CheckedSend {
                    handle: line.call.info.handle.clone(),
                    agent: line.call.info.agent.clone(),
                    inputs: vec![TerminalInput::line(text)],
                };
                let node = line.call.info.node.clone();
                let handle = line.call.info.handle.clone();
                self.wake_for_message(&node.0);
                self.traffic.push(crate::traffic::AgentMessage::new(
                    "user",
                    handle,
                    crate::traffic::MessageKind::Instruction,
                ));
                let repaint = self.talk.repaint();
                let id = AppCall::runner(&mut self.talk.call.sends, &repaint).submit(action);
                self.talk.call.in_flight.push(id);
                play(SEND_SOUND);
            }
            Step::Stop => {
                let Some(line) = &self.talk.call.line else {
                    return;
                };
                let action = Action::Send {
                    handle: line.call.info.handle.clone(),
                    input: TerminalInput::key(Key::Escape),
                };
                log::info!("call: stopping {}", line.call.info.name);
                let repaint = self.talk.repaint();
                AppCall::runner(&mut self.talk.call.keys, &repaint).submit(action);
            }
            Step::HangUp => self.hang_up(None),
            Step::Connect(name) => {
                let dwarves = self.callable_dwarves();
                match phrases::match_name(&name, &dwarves).cloned() {
                    Some(id) => self.connect(&id, None),
                    None => {
                        // Not an exact name: the King finds the dwarf.
                        let text = said.unwrap_or(&name).to_owned();
                        self.hang_up(Some("Back with the King".into()));
                        self.send_to_king_by_voice(&text);
                    }
                }
            }
            Step::Speak(text) => self.call_speak(&text),
        }
    }

    /// Opens a call from the desk or a switch; failures show in the pill.
    pub(super) fn connect(&mut self, id: &NodeId, from_king: Option<&str>) {
        match self.open_call(id) {
            Ok(name) => {
                if let Some(note) = from_king {
                    log::info!("call: the King put the user through to {name}: {note}");
                }
            }
            Err(error) => self.talk_error(error),
        }
    }
}
