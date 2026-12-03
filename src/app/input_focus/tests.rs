use super::*;
use crate::model::{ClanSnapshot, NodeKind, NodeState};
use crate::orca::TerminalStatus;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect};

fn dwarf() -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId("term:worker".into()),
        kind: NodeKind::Terminal,
        label: "Worker".into(),
        terminal_handle: Some("worker".into()),
        live: true,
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

fn terminal() -> Terminal {
    Terminal {
        handle: "worker".into(),
        connected: true,
        writable: true,
        ..Default::default()
    }
}

#[test]
fn escape_from_the_hold_deselects_and_escape_from_a_field_only_leaves_the_field() {
    let ctx = egui::Context::default();
    let node = dwarf();
    let mut clan = ui::clan_view::ClanView::new();
    let mut selected = Some(node.id.clone());
    clan.set_selected(selected.as_ref());
    let mut help = false;
    ctx.memory_mut(|m| m.request_focus(ui::terminal::input_id("worker")));
    escape(&ctx, &mut help, &mut selected, &mut clan);
    assert_eq!(selected, Some(node.id));
    escape(&ctx, &mut help, &mut selected, &mut clan);
    assert!(selected.is_none());
    assert!(clan.selection().is_empty());
}

#[test]
fn only_live_writable_unparked_terminal_inputs_are_eligible() {
    let node = dwarf();
    let terminal = terminal();
    let input = Some(ui::terminal::input_id("worker"));
    assert_eq!(terminal_input(&node, Some(&terminal), None), input);
    for excluded in [
        Node {
            kind: NodeKind::Subagent,
            ..node.clone()
        },
        Node {
            live: false,
            ..node.clone()
        },
        Node {
            terminal_handle: None,
            ..node.clone()
        },
        Node {
            parked_at_ms: Some(1),
            ..node.clone()
        },
    ] {
        assert_eq!(terminal_input(&excluded, Some(&terminal), None), None);
    }
    for excluded in [
        None,
        Some(Terminal {
            connected: false,
            ..terminal.clone()
        }),
        Some(Terminal {
            writable: false,
            ..terminal.clone()
        }),
        Some(Terminal {
            handle: "other".into(),
            ..terminal.clone()
        }),
    ] {
        assert_eq!(terminal_input(&node, excluded.as_ref(), None), None);
    }
    let mut screen = ScreenUpdate {
        pending_prompt: None,
        handle: "worker".into(),
        lines: vec![],
        status: Some(TerminalStatus::Exited),
        read_at_ms: 0,
        error: None,
    };
    assert_eq!(terminal_input(&node, Some(&terminal), Some(&screen)), None);
    screen.handle = "previous selection".into();
    assert_eq!(terminal_input(&node, Some(&terminal), Some(&screen)), input);
}

#[test]
fn delayed_focus_is_cancelled_when_selection_changes() {
    let ctx = egui::Context::default();
    let previous = egui::Id::new("previous field");
    for selected in [None, Some(NodeId::king())] {
        ctx.memory_mut(|m| m.request_focus(previous));
        Request::new(Some(dwarf().id)).apply(&ctx, selected.as_ref());
        assert_eq!(ctx.memory(|m| m.focused()), Some(previous));
    }
}

#[test]
fn prompt_reference_requires_a_trusted_source_for_the_current_incarnation() {
    let terminal = Terminal {
        incarnation_id: Some("current".into()),
        ..terminal()
    };
    let mut data = crate::claude::ClaudeData {
        identity_terminals: vec![terminal.clone()],
        ..Default::default()
    };
    let reference =
        |data: &crate::claude::ClaudeData| super::super::prompt_reference(data, &terminal);
    assert!(reference(&data).is_none());
    data.prompt_sources
        .insert("worker".into(), "trusted.jsonl".into());
    assert_eq!(
        reference(&data).unwrap().path,
        std::path::Path::new("trusted.jsonl")
    );
    data.identity_terminals[0].incarnation_id = Some("older".into());
    assert!(reference(&data).is_none());
    data.identity_terminals[0] = terminal.clone();
    data.identity_terminals[0].pty_id = Some("older-pty".into());
    assert!(reference(&data).is_none());
}

/// Drive the real hold and conversation widgets, including both dock drawing orders.
struct Harness {
    ctx: egui::Context,
    snapshot: ClanSnapshot,
    clan: ui::clan_view::ClanView,
    farm: ui::farm::FarmView,
    pending: Option<Request>,
    selected: Option<NodeId>,
    terminal: Terminal,
    input: ui::terminal::InputPanelState,
    chat: ui::chat::ChatPanelState,
    conversation_first: bool,
    positions: Vec<(NodeId, Pos2)>,
    time: f64,
    commands: Vec<ui::keys::KeyCommand>,
}

impl Harness {
    fn new(conversation_first: bool) -> Self {
        let mut snapshot = ClanSnapshot::default();
        snapshot.nodes.push(dwarf());
        snapshot.add_king();
        let mut clan = ui::clan_view::ClanView::new();
        clan.sync(&snapshot);
        Self {
            ctx: Default::default(),
            snapshot,
            clan,
            farm: ui::farm::FarmView::new(),
            pending: None,
            selected: None,
            terminal: terminal(),
            input: Default::default(),
            chat: Default::default(),
            conversation_first,
            positions: vec![],
            time: 0.0,
            commands: vec![],
        }
    }

    fn available(&self) -> Option<egui::Id> {
        if self.clan.selection().len() > 1 {
            return None;
        }
        let id = self.selected.as_ref()?;
        if *id == NodeId::king() {
            return Some(ui::chat::input_id());
        }
        terminal_input(self.snapshot.node(id)?, Some(&self.terminal), None)
    }

    fn conversation(&mut self, ui: &mut egui::Ui) {
        if self.selected.as_ref() == Some(&NodeId::king()) {
            ui::chat::chat_ui(
                ui,
                &mut self.chat,
                ui::chat::ChatView {
                    transcript: &Default::default(),
                    state: &crate::chat::SessionState::Ready,
                    node_labels: &[],
                    node_name: &|_| None,
                    auto_mode: false,
                    speak_replies: false,
                },
            );
        } else if let Some(node) = self.selected.as_ref().and_then(|id| self.snapshot.node(id)) {
            ui::terminal::terminal_panel(
                ui,
                node,
                None,
                ui::terminal::PanelInput {
                    state: &mut self.input,
                    terminal: Some(&self.terminal),
                    sampled_prompt: None,
                    sampled_pending: None,
                    prompt_transcript: None,
                    conversation: None,
                    names: &|_| None,
                    review_rows: &[],
                },
                0,
            );
        }
    }

    fn hold(&mut self, ui: &mut egui::Ui) {
        let scene = ui::farm::layout::layout(
            &ui::farm::layout::FarmInput {
                attention: &[],
                snapshot: &self.snapshot,
                hidden: &Default::default(),
                pr_ready: &Default::default(),
                building: &Default::default(),
                now_ms: 0,
            },
            ui.available_rect_before_wrap(),
        );
        self.positions = scene
            .dwarves
            .iter()
            .map(|d| (d.id.clone(), d.pos))
            .collect();
        let response = self.farm.show(ui, &self.snapshot, &mut self.clan);
        if let Some(id) = response.clicked {
            let modifiers = ui.input(|i| i.modifiers);
            self.clan
                .click_node(&id, ui::clan_view::is_additive(modifiers));
            self.selected = self.clan.selected();
            self.pending = Some(Request::new(self.selected.clone()));
        }
    }

    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.time += 1.0 / 60.0;
        let ctx = self.ctx.clone();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 900.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                if let Some(request) = &self.pending {
                    request.apply(ui.ctx(), self.selected.as_ref());
                }
                self.commands = ui::keys::take_commands(ui.ctx());
                ui.input_mut(|i| i.modifiers = modifiers);
                ui.columns(2, |columns| {
                    if self.conversation_first {
                        self.conversation(&mut columns[1]);
                    }
                    self.hold(&mut columns[0]);
                    if !self.conversation_first {
                        self.conversation(&mut columns[1]);
                    }
                });
                if let Some(request) = self.pending.take() {
                    request.apply(ui.ctx(), self.selected.as_ref());
                }
            },
        );
        output.textures_delta.clear();
    }

    fn gesture(&mut self, id: &NodeId, modifiers: Modifiers, button: PointerButton, drag: bool) {
        self.frame(vec![], Modifiers::NONE);
        let at = self
            .positions
            .iter()
            .find(|(node, _)| node == id)
            .unwrap()
            .1;
        let end = if drag {
            at + egui::vec2(80.0, 50.0)
        } else {
            at
        };
        self.frame(vec![Event::PointerMoved(at)], modifiers);
        self.frame(
            vec![Event::PointerButton {
                pos: at,
                button,
                pressed: true,
                modifiers,
            }],
            modifiers,
        );
        if drag {
            self.frame(vec![Event::PointerMoved(end)], modifiers);
        }
        self.frame(
            vec![Event::PointerButton {
                pos: end,
                button,
                pressed: false,
                modifiers,
            }],
            modifiers,
        );
    }
}

#[test]
fn selecting_a_dwarf_leaves_delete_available() {
    for conversation_first in [false, true] {
        let mut h = Harness::new(conversation_first);
        for id in [dwarf().id, NodeId::king(), dwarf().id] {
            h.gesture(&id, Modifiers::NONE, PointerButton::Primary, false);
            h.frame(vec![], Modifiers::NONE);
            assert_eq!(h.selected.as_ref(), Some(&id));
            assert!(
                !h.ctx.text_edit_focused(),
                "selecting a dwarf must not start editing"
            );
            assert_eq!(
                h.ctx.memory(|m| m.focused()),
                Some(ui::keys::hold_focus_id())
            );
            // Starting to edit is explicit; selecting again must leave that editor.
            h.ctx
                .memory_mut(|m| m.request_focus(h.available().unwrap()));
            h.frame(vec![Event::Text("draft".into())], Modifiers::NONE);
            assert!(h.ctx.text_edit_focused());
            h.gesture(&id, Modifiers::NONE, PointerButton::Primary, false);
            h.frame(vec![], Modifiers::NONE);
            assert!(!h.ctx.text_edit_focused());
        }
    }
}

#[test]
fn additive_selection_returns_to_hold_without_editing() {
    for modifiers in [Modifiers::SHIFT, Modifiers::COMMAND] {
        let mut h = Harness::new(false);
        h.gesture(&dwarf().id, Modifiers::NONE, PointerButton::Primary, false);
        h.ctx
            .memory_mut(|m| m.request_focus(h.available().unwrap()));
        h.frame(vec![], Modifiers::NONE);
        h.gesture(&NodeId::king(), modifiers, PointerButton::Primary, false);
        h.frame(vec![], Modifiers::NONE);
        assert_eq!(h.clan.selection().len(), 2);
        assert!(!h.ctx.text_edit_focused());
        assert_eq!(
            h.ctx.memory(|m| m.focused()),
            Some(ui::keys::hold_focus_id())
        );
    }
}

#[test]
fn selection_request_leaves_old_chat_and_terminal_inputs_and_enables_delete() {
    for conversation_first in [false, true] {
        for previous in [NodeId::king(), dwarf().id] {
            let mut h = Harness::new(conversation_first);
            h.gesture(&previous, Modifiers::NONE, PointerButton::Primary, false);
            h.ctx
                .memory_mut(|m| m.request_focus(h.available().unwrap()));
            h.frame(vec![Event::Text("unfinished".into())], Modifiers::NONE);
            assert!(h.ctx.text_edit_focused());
            // Navigation, palette and attention selection enqueue the same request.
            h.selected = Some(dwarf().id);
            h.clan.set_selected(h.selected.as_ref());
            h.pending = Some(Request::new(h.selected.clone()));
            h.frame(vec![], Modifiers::NONE);
            for modifiers in [Modifiers::NONE, Modifiers::MAC_CMD] {
                h.frame(
                    vec![Event::Key {
                        key: egui::Key::Backspace,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    modifiers,
                );
                assert_eq!(h.commands, [ui::keys::KeyCommand::CloseSession]);
            }
            let draft = if previous == NodeId::king() {
                &h.chat.draft
            } else {
                h.input.draft_mut("worker")
            };
            assert_eq!(draft, "unfinished");
        }
    }
}

#[test]
fn cmd_l_routes_to_selected_king_or_dwarf_even_from_a_text_field() {
    for viewport in [
        egui::ViewportId::ROOT,
        ui::dock::Pane::Conversation.viewport_id(),
    ] {
        for king in [false, true] {
            for text_focused in [false, true] {
                let mut h = Harness::new(false);
                let selected = if king { NodeId::king() } else { dwarf().id };
                h.clan.set_selected(Some(&selected));
                h.selected = Some(selected);
                h.chat.draft = "King draft 🦀".into();
                *h.input.draft_mut("worker") = "Dwarf draft 🦀".into();
                let target = h.available().unwrap();
                let other = egui::Id::new("other text field");
                let mut other_text = "unchanged".to_owned();
                for frame in 0..3 {
                    let ctx = h.ctx.clone();
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            viewport_id: viewport,
                            viewports: [
                                (egui::ViewportId::ROOT, Default::default()),
                                (viewport, Default::default()),
                            ]
                            .into_iter()
                            .collect(),
                            screen_rect: Some(Rect::from_min_size(
                                Pos2::ZERO,
                                egui::vec2(760.0, 900.0),
                            )),
                            events: match frame {
                                1 => vec![Event::Key {
                                    key: egui::Key::L,
                                    physical_key: None,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: Modifiers::MAC_CMD | Modifiers::COMMAND,
                                }],
                                2 => vec![Event::Text("!".into())],
                                _ => vec![],
                            },
                            ..Default::default()
                        },
                        |ui| {
                            if frame == 0 {
                                ui.memory_mut(|m| {
                                    m.request_focus(if text_focused {
                                        other
                                    } else {
                                        ui::keys::hold_focus_id()
                                    })
                                });
                            }
                            assert_eq!(
                                focus_shortcut(
                                    ui.ctx(),
                                    h.available(),
                                    Some("worker"),
                                    &h.input,
                                    &h.chat.draft
                                ),
                                frame == 1,
                            );
                            ui.add(egui::TextEdit::singleline(&mut other_text).id(other));
                            h.conversation(ui);
                        },
                    );
                    output.textures_delta.clear();
                }
                assert!(h.ctx.memory(|m| m.has_focus(target)));
                assert_eq!(other_text, "unchanged");
                assert_eq!(
                    h.chat.draft,
                    if king {
                        "King draft 🦀!"
                    } else {
                        "King draft 🦀"
                    }
                );
                assert_eq!(
                    h.input.draft("worker"),
                    if king {
                        "Dwarf draft 🦀"
                    } else {
                        "Dwarf draft 🦀!"
                    }
                );
            }
        }
    }
}
