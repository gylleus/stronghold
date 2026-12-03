//! Keyboard navigation: key → command mapping, node/run order and the shortcut help overlay.

pub mod bindings;

#[cfg(test)]
mod close_tests;
#[cfg(test)]
mod history_tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use eframe::egui::{self, Event, Key};

use crate::model::{ClanSnapshot, EdgeKind, NodeId, NodeKind};
use crate::model::{NO_REPO, RepoIndex};
use crate::ui::kit;
use crate::ui::sidebar::run_rows;
use crate::ui::tokens::{self, height, space, ty};
use crate::ui::widgets::hint;

/// A keyboard command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCommand {
    NextNode,
    PrevNode,
    NextRun,
    PrevRun,
    /// Select the first node of the next repo and focus its region.
    NextRepo,
    PrevRepo,
    /// Select the current node (the first one if none) and open its panel.
    OpenPanel,
    /// Focus the selected terminal's input box.
    FocusInput,
    /// Leave the focused text field, else clear the selection.
    Escape,
    OpenInOrca,
    Fit,
    ToggleHelp,
    ToggleRestingArea,
    /// Ask to close (kill) the selected nodes' sessions.
    CloseSession,
    /// Open (or close) the King's chat.
    ToggleChat,
    ToggleReviews,
    ShowHold,
    ShowFiles,
    ShowBoard,
    /// Nudge the selected agents now (manual whip).
    Whip,
    /// Open the Settings window (⌘,).
    OpenSettings,
    /// Open the Reports window (⌘⇧R).
    OpenReports,
    /// Select the previous node in the selection history (⌘⌫, mouse back).
    HistoryBack,
    /// Select the next node in the selection history (⌘⇧⌫, mouse forward).
    HistoryForward,
    /// ⌘1–⌘9 jumps to an occupied slot, or adds/removes the selected dwarf; slot 0 removes it.
    QueueSlot(u8),
}

impl KeyCommand {
    /// Every command, for checks that each one is reachable from the command palette.
    pub const ALL: [KeyCommand; 34] = [
        KeyCommand::NextNode,
        KeyCommand::PrevNode,
        KeyCommand::NextRun,
        KeyCommand::PrevRun,
        KeyCommand::NextRepo,
        KeyCommand::PrevRepo,
        KeyCommand::OpenPanel,
        KeyCommand::FocusInput,
        KeyCommand::Escape,
        KeyCommand::OpenInOrca,
        KeyCommand::Fit,
        KeyCommand::ToggleHelp,
        KeyCommand::ToggleRestingArea,
        KeyCommand::CloseSession,
        KeyCommand::ToggleChat,
        KeyCommand::ToggleReviews,
        KeyCommand::ShowHold,
        KeyCommand::ShowFiles,
        KeyCommand::ShowBoard,
        KeyCommand::Whip,
        KeyCommand::OpenSettings,
        KeyCommand::OpenReports,
        KeyCommand::HistoryBack,
        KeyCommand::HistoryForward,
        KeyCommand::QueueSlot(0),
        KeyCommand::QueueSlot(1),
        KeyCommand::QueueSlot(2),
        KeyCommand::QueueSlot(3),
        KeyCommand::QueueSlot(4),
        KeyCommand::QueueSlot(5),
        KeyCommand::QueueSlot(6),
        KeyCommand::QueueSlot(7),
        KeyCommand::QueueSlot(8),
        KeyCommand::QueueSlot(9),
    ];
}

/// Gestures and shortcuts handled outside the configurable command bindings.
pub const SHORTCUTS: &[(&str, &str)] = &[
    (
        "⌘K /",
        "Command palette: nodes and actions (> for actions only)",
    ),
    (
        "hold ⌘E",
        "Dictate: speak, release to insert at the cursor (Esc cancels)",
    ),
    ("⌘O", "Open the terminal in Orca"),
    (
        "⌘L / Ctrl+L",
        "Focus the selected dwarf or King input at the end of its draft",
    ),
    ("Enter", "Select node, open its panel"),
    (
        "Esc",
        "Leave the input box, then clear the selection (several: keep one)",
    ),
    (
        "mouse side buttons",
        "Back / forward through selection history",
    ),
    ("drag", "Select the nodes in a box (⇧/⌘ adds)"),
    ("⇧/⌘ click", "Add or remove a node from the selection"),
    ("right-drag", "Pan the hold"),
    ("two-finger swipe", "Pan the hold (trackpad)"),
    (
        "pinch / ⌘ scroll",
        "Zoom the hold (a mouse wheel zooms too)",
    ),
    ("← ↑ ↓ →", "Pan the hold"),
];

/// The command `event` triggers. ⌘brackets, ⌘J, ⌘comma, ⌘digits, Esc and mouse back/forward
/// work in text fields; letter commands come from text events to follow the keyboard layout.
pub fn command_for_event(event: &Event, text_focused: bool) -> Option<KeyCommand> {
    bindings::Bindings::default().command_for_event(event, text_focused)
}

/// Takes this frame's command events out of the input queue (so no widget also sees them)
/// and returns their commands in order.
pub fn take_commands(ctx: &egui::Context) -> Vec<KeyCommand> {
    take_commands_with(ctx, &bindings::Bindings::default())
}

/// Stable focus target shared by selection gestures and the hold canvas.
pub fn hold_focus_id() -> egui::Id {
    egui::Id::new("hold_keyboard_focus")
}

pub fn focus_hold(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.request_focus(hold_focus_id()));
}

pub fn take_commands_with(ctx: &egui::Context, bindings: &bindings::Bindings) -> Vec<KeyCommand> {
    take_commands_with_walk(ctx, bindings, false)
}

/// First-person movement owns its bare keys while the hold canvas has focus.
pub fn take_commands_with_walk(
    ctx: &egui::Context,
    bindings: &bindings::Bindings,
    walking: bool,
) -> Vec<KeyCommand> {
    take_commands_filtered(ctx, bindings, walking, false, false)
}

/// On the Board the hold's bare keys do nothing: they would act on a selection out of sight.
pub fn take_commands_on_board(
    ctx: &egui::Context,
    bindings: &bindings::Bindings,
) -> Vec<KeyCommand> {
    take_commands_filtered(ctx, bindings, false, false, true)
}

/// Child windows only consume view switches; their other shortcuts remain local.
pub fn take_view_commands(ctx: &egui::Context, bindings: &bindings::Bindings) -> Vec<KeyCommand> {
    if ctx.memory(|m| m.top_modal_layer().is_some()) || egui::Popup::is_any_open(ctx) {
        return Vec::new();
    }
    let text_focused = ctx.text_edit_focused();
    let mut commands = Vec::new();
    ctx.input_mut(|input| {
        input.events.retain(
            |event| match bindings.command_for_event(event, text_focused) {
                Some(
                    command
                    @ (KeyCommand::ShowHold | KeyCommand::ShowFiles | KeyCommand::ShowBoard),
                ) => {
                    commands.push(command);
                    false
                }
                _ => true,
            },
        )
    });
    commands
}

/// The search palette allows history navigation while keeping all editing and modal keys.
pub fn take_search_history_commands(
    ctx: &egui::Context,
    bindings: &bindings::Bindings,
) -> Vec<KeyCommand> {
    take_commands_filtered(ctx, bindings, false, true, false)
}

fn take_commands_filtered(
    ctx: &egui::Context,
    bindings: &bindings::Bindings,
    walking: bool,
    search_open: bool,
    on_board: bool,
) -> Vec<KeyCommand> {
    // Search explicitly allows history; other modal and popup widgets own their keys.
    if !search_open
        && (ctx.memory(|m| m.top_modal_layer().is_some()) || egui::Popup::is_any_open(ctx))
    {
        return Vec::new();
    }
    let text_focused = search_open || on_board || ctx.text_edit_focused();
    let hold_focused = ctx.memory(|m| m.has_focus(hold_focus_id()));
    let mut commands = Vec::new();
    ctx.input_mut(|i| {
        let events = std::mem::take(&mut i.events);
        let commands_by_event: Vec<_> = events
            .iter()
            .enumerate()
            .map(|(index, event)| {
                bindings
                    .command_for_event(event, text_focused)
                    .filter(|command| {
                        if search_open
                            && !matches!(
                                command,
                                KeyCommand::HistoryBack | KeyCommand::HistoryForward
                            )
                        {
                            return false;
                        }
                        if walking && hold_focused && !text_focused {
                            let reserved = match event {
                                Event::Text(text) => {
                                    matches!(
                                        text.to_ascii_lowercase().as_str(),
                                        "w" | "a" | "s" | "d" | "q" | "e" | " "
                                    )
                                }
                                Event::Key { key, modifiers, .. } => {
                                    !modifiers.command
                                        && !modifiers.ctrl
                                        && !modifiers.alt
                                        && matches!(
                                            key,
                                            Key::W
                                                | Key::A
                                                | Key::S
                                                | Key::D
                                                | Key::Q
                                                | Key::E
                                                | Key::ArrowLeft
                                                | Key::ArrowRight
                                                | Key::Escape
                                                | Key::Space
                                        )
                                }
                                _ => false,
                            };
                            if reserved {
                                return false;
                            }
                        }
                        if *command == KeyCommand::CloseSession && !hold_focused {
                            // Bare deletion keys and x belong to the hold; modified shortcuts
                            // also work from non-editing widgets elsewhere in the window.
                            match event {
                                Event::Text(_) => return false,
                                Event::Key { modifiers, .. } if modifiers.is_none() => {
                                    return false;
                                }
                                _ => {}
                            }
                        }
                        let iso_removal = match event {
                            Event::Text(text) => matches!(text.as_str(), "§" | "°" | "`" | "~"),
                            Event::Key {
                                key,
                                physical_key,
                                modifiers,
                                ..
                            } => {
                                modifiers.is_none()
                                    && (*key == Key::Backtick
                                        || *physical_key == Some(Key::Backtick))
                            }
                            _ => false,
                        };
                        if *command != KeyCommand::QueueSlot(0) || !iso_removal {
                            return true;
                        }
                        match event {
                            Event::Text(_) => {
                                let modifiers =
                                    match index.checked_sub(1).and_then(|j| events.get(j)) {
                                        Some(Event::Key {
                                            key,
                                            physical_key,
                                            modifiers,
                                            pressed: true,
                                            ..
                                        }) => {
                                            if *key != Key::Backtick
                                                && *physical_key != Some(Key::Backtick)
                                            {
                                                return false;
                                            }
                                            *modifiers
                                        }
                                        _ => i.modifiers,
                                    };
                                !(modifiers.alt || modifiers.ctrl || modifiers.command)
                            }
                            // Only text distinguishes § from the ISO key left of Z; dead keys send none.
                            Event::Key { .. } => {
                                !matches!(events.get(index + 1), Some(Event::Text(_)))
                            }
                            _ => true,
                        }
                    })
            })
            .collect();
        let handled_keys: Vec<_> = events
            .iter()
            .zip(&commands_by_event)
            .map(|(event, command)| matches!(event, Event::Key { .. }) && command.is_some())
            .collect();
        for (index, event) in events.into_iter().enumerate() {
            if matches!(event, Event::Text(_))
                && index.checked_sub(1).is_some_and(|i| handled_keys[i])
            {
                continue;
            }
            let command = commands_by_event[index];
            if let Some(command) = command {
                // Consume auto-repeat without toggling the dwarf back into the line.
                if !matches!(
                    (&event, command),
                    (Event::Key { repeat: true, .. }, KeyCommand::QueueSlot(_))
                ) {
                    commands.push(command);
                }
            } else {
                i.events.push(event);
            }
        }
    });
    commands
}

/// A run's visible nodes in navigation order; `run_id` is `None` for the trailing group of
/// nodes outside any listed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavGroup {
    pub run_id: Option<String>,
    pub nodes: Vec<NodeId>,
}

/// Visible nodes grouped for navigation: the king first (in a group of its own), then runs
/// in sidebar order, each with its coordinator
/// first, then workers by label; then nodes outside the listed runs with loose terminals
/// last. Every node is followed by its subagents (by label). Hidden nodes are skipped and
/// empty groups dropped.
pub fn nav_groups(snapshot: &ClanSnapshot, hidden: &BTreeSet<NodeId>) -> Vec<NavGroup> {
    let by_id: HashMap<&NodeId, &crate::model::Node> =
        snapshot.nodes.iter().map(|n| (&n.id, n)).collect();
    let mut children: HashMap<&NodeId, Vec<&NodeId>> = HashMap::new();
    for edge in snapshot
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Subagent)
    {
        if by_id.contains_key(&edge.to) {
            children.entry(&edge.from).or_default().push(&edge.to);
        }
    }
    for list in children.values_mut() {
        list.sort_by(|a, b| by_id[a].label.cmp(&by_id[b].label).then(a.cmp(b)));
    }

    let mut visited: HashSet<&NodeId> = HashSet::new();
    let mut visit = |id: &NodeId, out: &mut Vec<NodeId>| {
        let Some((start, _)) = by_id.get_key_value(id) else {
            return;
        };
        let mut stack = vec![*start];
        let mut order = Vec::new();
        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            order.push(id);
            if let Some(kids) = children.get(id) {
                stack.extend(kids.iter().rev());
            }
        }
        out.extend(
            order
                .into_iter()
                .filter(|id| !hidden.contains(*id))
                .cloned(),
        );
    };

    let mut groups = Vec::new();
    let mut king = Vec::new();
    for node in snapshot.nodes.iter().filter(|n| n.kind == NodeKind::King) {
        visit(&node.id, &mut king);
    }
    groups.push(NavGroup {
        run_id: None,
        nodes: king,
    });
    for row in run_rows(snapshot) {
        let mut members: Vec<&crate::model::Node> = snapshot
            .nodes
            .iter()
            .filter(|n| n.run_id.as_deref() == Some(&row.id) && n.kind != NodeKind::Subagent)
            .collect();
        // Coordinator, then attendant, then the rest.
        let rank = |k: NodeKind| match k {
            NodeKind::Coordinator => 0,
            NodeKind::Attendant => 1,
            _ => 2,
        };
        members
            .sort_by(|a, b| (rank(a.kind), &a.label, &a.id).cmp(&(rank(b.kind), &b.label, &b.id)));
        let mut nodes = Vec::new();
        if let Some(coordinator) = snapshot.run(&row.id).and_then(|r| r.coordinator.as_ref()) {
            visit(coordinator, &mut nodes);
        }
        for node in members {
            visit(&node.id, &mut nodes);
        }
        groups.push(NavGroup {
            run_id: Some(row.id),
            nodes,
        });
    }

    let mut rest = Vec::new();
    let others = snapshot
        .nodes
        .iter()
        .filter(|n| n.kind != NodeKind::Subagent);
    let (loose, others): (Vec<_>, Vec<_>) = others.partition(|n| {
        matches!(
            n.kind,
            NodeKind::Terminal | NodeKind::Envoy | NodeKind::Lorekeeper | NodeKind::Inspector
        )
    });
    for node in others.into_iter().chain(loose) {
        visit(&node.id, &mut rest);
    }
    for node in &snapshot.nodes {
        visit(&node.id, &mut rest);
    }
    groups.push(NavGroup {
        run_id: None,
        nodes: rest,
    });
    groups.retain(|g| !g.nodes.is_empty());
    groups
}

/// [`nav_groups`] flattened.
pub fn nav_order(snapshot: &ClanSnapshot, hidden: &BTreeSet<NodeId>) -> Vec<NodeId> {
    nav_groups(snapshot, hidden)
        .into_iter()
        .flat_map(|g| g.nodes)
        .collect()
}

/// The node `delta` steps from `current` in `order`, wrapping; from no (or an unlisted)
/// node, both directions select the first node.
pub fn step_node(order: &[NodeId], current: Option<&NodeId>, delta: isize) -> Option<NodeId> {
    if order.is_empty() {
        return None;
    }
    let len = order.len() as isize;
    let target = match current.and_then(|c| order.iter().position(|id| id == c)) {
        Some(i) => (i as isize + delta).rem_euclid(len),
        None => 0,
    };
    Some(order[target as usize].clone())
}

/// The first node of the run group `delta` runs from `current`'s, wrapping. From a node
/// outside any run (or none), forward goes to the first run and back to the last.
pub fn step_run(groups: &[NavGroup], current: Option<&NodeId>, delta: isize) -> Option<NodeId> {
    let runs: Vec<&NavGroup> = groups.iter().filter(|g| g.run_id.is_some()).collect();
    if runs.is_empty() {
        return None;
    }
    let len = runs.len() as isize;
    let at = current.and_then(|c| runs.iter().position(|g| g.nodes.contains(c)));
    let target = match at {
        Some(i) => (i as isize + delta).rem_euclid(len),
        None if delta >= 0 => 0,
        None => len - 1,
    };
    runs[target as usize].nodes.first().cloned()
}

/// Visible nodes per repo in navigation order, repos by name with [`NO_REPO`] last. The king
/// belongs to no repo.
pub fn repo_nav(snapshot: &ClanSnapshot, hidden: &BTreeSet<NodeId>) -> Vec<(String, Vec<NodeId>)> {
    let repos = RepoIndex::new(snapshot);
    let mut groups: BTreeMap<(bool, String), Vec<NodeId>> = BTreeMap::new();
    for id in nav_order(snapshot, hidden) {
        if id == NodeId::king() {
            continue;
        }
        let repo = repos.node(&id).unwrap_or(NO_REPO).to_string();
        groups.entry((repo == NO_REPO, repo)).or_default().push(id);
    }
    groups
        .into_iter()
        .map(|((_, repo), nodes)| (repo, nodes))
        .collect()
}

/// The repo `delta` repos from `current`'s, wrapping, and its first node. From a node outside
/// every repo (or none), forward goes to the first repo and back to the last.
pub fn step_repo(
    groups: &[(String, Vec<NodeId>)],
    current: Option<&NodeId>,
    delta: isize,
) -> Option<(String, NodeId)> {
    if groups.is_empty() {
        return None;
    }
    let len = groups.len() as isize;
    let at = current.and_then(|c| groups.iter().position(|(_, nodes)| nodes.contains(c)));
    let target = match at {
        Some(i) => (i as isize + delta).rem_euclid(len),
        None if delta >= 0 => 0,
        None => len - 1,
    };
    let (repo, nodes) = &groups[target as usize];
    Some((repo.clone(), nodes.first()?.clone()))
}

/// Draws the shortcut list while `open`; closes on its close button.
pub fn help_window(
    ctx: &egui::Context,
    open: &mut bool,
    bindings: &bindings::Bindings,
    talk_hotkey: &str,
) {
    if !*open {
        return;
    }
    let mut close = false;
    egui::Window::new("Keyboard shortcuts")
        .title_bar(false)
        .frame(kit::window_frame(ctx))
        .collapsible(false)
        .resizable(true)
        .default_width(440.0)
        .default_height(560.0)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -48.0))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            close = kit::dialog_header(
                ui,
                "Keyboard shortcuts",
                Some("Change shortcuts in Settings → Keyboard."),
            );
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    kit::dialog_body(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = space::XS;
                        hint(
                            ui,
                            "Cmd shortcuts work in inputs; other keys require leaving the \
                                 input first. Close-session shortcuts never run in inputs.",
                        );
                        ui.add_space(space::MD);
                        kit::card_frame(ui.ctx())
                            .inner_margin(egui::Margin::symmetric(space::LG as i8, space::SM as i8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for definition in bindings::DEFINITIONS {
                                    let keys = bindings.label(definition.command);
                                    shortcut_row(ui, definition.title, &keys);
                                }
                                for (keys, what) in SHORTCUTS {
                                    shortcut_row(ui, what, keys);
                                }
                                shortcut_row(
                                    ui,
                                    "Talk to the King (Voice settings)",
                                    &format!("hold {talk_hotkey}"),
                                );
                            });
                        ui.add_space(space::MD);
                        hint(
                            ui,
                            "Close shortcut, then Enter: close the whole Orca tab; Esc \
                                 cancels. Text inputs keep ⌘⌫ for editing. Plain ⌫ / ⌦ / x \
                                 require hold focus.",
                        );
                        hint(
                            ui,
                            "Selection history: ⌘⌫ goes back and ⌘⇧⌫ goes forward. Text \
                                 inputs keep both for editing.",
                        );
                        hint(
                            ui,
                            "Dwarf cycling: ⌘[ / ⌘] work in text inputs; j/k require leaving \
                                 the input (Esc). Order: top to bottom, left to right; includes \
                                 parked dwarves and subagents.",
                        );
                    });
                });
        });
    if close {
        *open = false;
    }
}

/// What a shortcut does on the left, its keys in a chip on the right.
fn shortcut_row(ui: &mut egui::Ui, what: &str, keys: &str) {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(height::MD);
        kit::text_line(ui, what, ty::UI, t.p.text);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            kit::kbd(ui, keys);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Edge, Node, NodeState, RunSummary};
    use eframe::egui::Modifiers;

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn text(s: &str) -> Event {
        Event::Text(s.to_string())
    }

    #[test]
    fn child_window_view_shortcuts_leave_other_input_events_untouched() {
        let ctx = egui::Context::default();
        let key = |key, modifiers| Event::Key {
            key,
            modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        };
        let copy = key(Key::C, egui::Modifiers::COMMAND);
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    key(Key::H, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT),
                    Event::Text("hello".into()),
                    copy.clone(),
                ],
                ..Default::default()
            },
            |ui| {
                assert_eq!(
                    take_view_commands(ui.ctx(), &bindings::Bindings::default()),
                    [KeyCommand::ShowHold]
                );
                assert_eq!(
                    ui.input(|i| i.events.clone()),
                    [Event::Text("hello".into()), copy.clone()]
                );
            },
        );
        output.textures_delta.clear();
    }

    #[test]
    fn on_the_board_bare_keys_never_reach_the_hold() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![
                text("w"),
                text("o"),
                key(Key::Delete, Modifiers::NONE),
                key(Key::J, Modifiers::COMMAND),
            ],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            assert_eq!(
                take_commands_on_board(ui.ctx(), &bindings::Bindings::default()),
                [KeyCommand::ToggleChat]
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn walking_reserves_w_without_whipping_and_keeps_modified_commands() {
        for walking in [false, true] {
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.interact(
                    ui.max_rect(),
                    hold_focus_id(),
                    egui::Sense::focusable_noninteractive(),
                );
                focus_hold(ui.ctx());
            });
            output.textures_delta.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![
                        key(Key::W, Modifiers::NONE),
                        text("w"),
                        key(Key::J, Modifiers::COMMAND),
                    ],
                    ..Default::default()
                },
                |ui| {
                    ui.interact(
                        ui.max_rect(),
                        hold_focus_id(),
                        egui::Sense::focusable_noninteractive(),
                    );
                    let commands =
                        take_commands_with_walk(ui.ctx(), &bindings::Bindings::default(), walking);
                    assert_eq!(commands.contains(&KeyCommand::Whip), !walking);
                    assert!(commands.contains(&KeyCommand::ToggleChat));
                    if walking {
                        assert!(ui.input(|i| i.key_down(Key::W)));
                    }
                },
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    fn cmd_brackets_cycle_from_focused_inputs_without_changing_draft() {
        for multiline in [false, true] {
            for (k, command) in [
                (Key::OpenBracket, KeyCommand::PrevNode),
                (Key::CloseBracket, KeyCommand::NextNode),
            ] {
                let ctx = egui::Context::default();
                let id = egui::Id::new("bracket-cycle-input");
                let mut draft = String::from("unfinished draft");
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let edit = if multiline {
                        egui::TextEdit::multiline(&mut draft)
                    } else {
                        egui::TextEdit::singleline(&mut draft)
                    };
                    ui.add(edit.id(id)).request_focus();
                });
                output.textures_delta.clear();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events: vec![key(k, Modifiers::COMMAND)],
                        ..Default::default()
                    },
                    |ui| {
                        assert!(ui.ctx().text_edit_focused());
                        assert_eq!(take_commands(ui.ctx()), [command]);
                        assert!(ui.input(|i| i.events.is_empty()));
                        let edit = if multiline {
                            egui::TextEdit::multiline(&mut draft)
                        } else {
                            egui::TextEdit::singleline(&mut draft)
                        };
                        ui.add(edit.id(id));
                    },
                );
                output.textures_delta.clear();
                assert_eq!(draft, "unfinished draft");
            }
        }
    }

    #[test]
    fn bracket_cycling_requires_command_and_a_key_press() {
        for (key_code, command) in [
            (Key::CloseBracket, KeyCommand::NextNode),
            (Key::OpenBracket, KeyCommand::PrevNode),
        ] {
            let event = key(key_code, Modifiers::COMMAND);
            for focused in [false, true] {
                assert_eq!(command_for_event(&event, focused), Some(command));
                for modifiers in [
                    Modifiers::NONE,
                    Modifiers::ALT,
                    Modifiers::CTRL,
                    Modifiers::COMMAND | Modifiers::CTRL,
                ] {
                    assert_eq!(command_for_event(&key(key_code, modifiers), focused), None);
                }
            }
            let mut release = event;
            if let Event::Key { pressed, .. } = &mut release {
                *pressed = false;
            }
            assert_eq!(command_for_event(&release, false), None);
        }
        for key_code in [Key::ArrowUp, Key::ArrowDown] {
            assert_eq!(
                command_for_event(&key(key_code, Modifiers::ALT), false),
                None
            );
        }
    }

    #[test]
    fn plain_navigation_keys_remain_text_in_focused_inputs() {
        fn edit(draft: &mut String, multiline: bool, id: egui::Id) -> egui::TextEdit<'_> {
            if multiline {
                egui::TextEdit::multiline(draft)
            } else {
                egui::TextEdit::singleline(draft)
            }
            .id(id)
        }
        for multiline in [false, true] {
            let ctx = egui::Context::default();
            let id = egui::Id::new("cycling-input");
            let mut draft = String::from("draft");
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.add(edit(&mut draft, multiline, id)).request_focus();
            });
            output.textures_delta.clear();
            for event in [
                key(Key::ArrowDown, Modifiers::ALT),
                key(Key::ArrowUp, Modifiers::ALT),
                text("j"),
                text("k"),
                text("["),
                text("]"),
            ] {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events: vec![event.clone()],
                        ..Default::default()
                    },
                    |ui| {
                        assert!(ui.ctx().text_edit_focused());
                        assert!(take_commands(ui.ctx()).is_empty());
                        assert!(ui.input(|i| i.events.contains(&event)));
                        ui.add(edit(&mut draft, multiline, id));
                    },
                );
                output.textures_delta.clear();
            }
            assert!(draft.contains('j') && draft.contains('k'));
            ctx.memory_mut(|m| m.surrender_focus(id));
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![key(Key::CloseBracket, Modifiers::COMMAND)],
                    ..Default::default()
                },
                |ui| {
                    assert_eq!(take_commands(ui.ctx()), [KeyCommand::NextNode]);
                    assert!(ui.input(|i| i.events.is_empty()));
                },
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    fn key_mapping() {
        use KeyCommand::*;
        let cases = [
            ("j", NextNode),
            ("k", PrevNode),
            ("J", NextRun),
            ("K", PrevRun),
            ("]", NextRepo),
            ("[", PrevRepo),
            ("i", FocusInput),
            ("o", OpenInOrca),
            ("f", Fit),
            ("z", ToggleRestingArea),
            ("?", ToggleHelp),
            ("x", CloseSession),
            ("w", Whip),
        ];
        for (s, command) in cases {
            assert_eq!(command_for_event(&text(s), false), Some(command), "{s}");
            assert_eq!(command_for_event(&text(s), true), None, "{s}");
        }
        let bindings = bindings::Bindings::default();
        assert_eq!(bindings.label(Whip), "w");
        assert!(bindings.label(NextNode).contains(']'));
        assert_eq!(command_for_event(&text("X"), false), None);
        assert_eq!(command_for_event(&text("jj"), false), None);
        for focused in [false, true] {
            assert_eq!(
                command_for_event(&key(Key::J, Modifiers::COMMAND), focused),
                Some(ToggleChat),
                "Cmd+J works in text fields too"
            );
        }
        for focused in [false, true] {
            assert_eq!(
                command_for_event(&key(Key::Comma, Modifiers::COMMAND), focused),
                Some(OpenSettings),
                "Cmd+, works in text fields too"
            );
        }
        assert_eq!(
            command_for_event(&key(Key::Comma, Modifiers::NONE), false),
            None
        );
        assert_eq!(
            command_for_event(&key(Key::J, Modifiers::NONE), false),
            None
        );
        assert_eq!(
            command_for_event(&key(Key::Enter, Modifiers::NONE), false),
            Some(OpenPanel)
        );
        assert_eq!(
            command_for_event(&key(Key::Enter, Modifiers::NONE), true),
            None
        );
        assert_eq!(
            command_for_event(&key(Key::Enter, Modifiers::SHIFT), false),
            None
        );
        for focused in [false, true] {
            assert_eq!(
                command_for_event(&key(Key::Escape, Modifiers::NONE), focused),
                Some(Escape)
            );
        }
        for k in [Key::Delete, Key::Backspace] {
            for m in [Modifiers::NONE, Modifiers::COMMAND] {
                let expected = if k == Key::Backspace && m.command {
                    HistoryBack
                } else {
                    CloseSession
                };
                assert_eq!(command_for_event(&key(k, m), false), Some(expected));
                // Backspace in the input box still edits text.
                assert_eq!(command_for_event(&key(k, m), true), None);
            }
            assert_eq!(command_for_event(&key(k, Modifiers::SHIFT), false), None);
        }
        // Letter keys act through their text events, not the key events.
        assert_eq!(
            command_for_event(&key(Key::J, Modifiers::NONE), false),
            None
        );
        for focused in [false, true] {
            assert_eq!(
                command_for_event(&key(Key::OpenBracket, Modifiers::COMMAND), focused),
                Some(PrevNode),
                "Cmd+[ works in text fields too"
            );
            assert_eq!(
                command_for_event(&key(Key::CloseBracket, Modifiers::COMMAND), focused),
                Some(NextNode)
            );
        }
        // Where [ is typed with Option (e.g. Swedish), Cmd+Option+[ and the key in ['s place.
        let alt_cmd = Modifiers::COMMAND | Modifiers::ALT;
        assert_eq!(
            command_for_event(&key(Key::OpenBracket, alt_cmd), false),
            Some(PrevNode)
        );
        let by_position = Event::Key {
            key: Key::A,
            physical_key: Some(Key::CloseBracket),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        assert_eq!(command_for_event(&by_position, false), Some(NextNode));
        let shifted = Modifiers::COMMAND | Modifiers::SHIFT;
        assert_eq!(
            command_for_event(&key(Key::OpenBracket, shifted), false),
            None
        );
        assert_eq!(
            command_for_event(&key(Key::OpenBracket, Modifiers::NONE), false),
            None
        );
        for focused in [false, true] {
            assert_eq!(
                command_for_event(&key(Key::CloseBracket, shifted), focused),
                None
            );
            assert_eq!(
                command_for_event(&key(Key::OpenBracket, shifted | Modifiers::ALT), focused),
                None
            );
        }
        let mouse = |button, pressed| Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(
            command_for_event(&mouse(egui::PointerButton::Extra1, true), true),
            Some(HistoryBack)
        );
        assert_eq!(
            command_for_event(&mouse(egui::PointerButton::Extra2, true), false),
            Some(HistoryForward)
        );
        assert_eq!(
            command_for_event(&mouse(egui::PointerButton::Extra1, false), false),
            None
        );
        assert_eq!(
            command_for_event(&mouse(egui::PointerButton::Primary, true), false),
            None
        );
        let release = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(command_for_event(&release, false), None);
    }

    #[test]
    fn queue_digits_require_command_and_work_with_text_focus() {
        let keys = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ];
        for (slot, k) in keys.into_iter().enumerate() {
            for focused in [false, true] {
                assert_eq!(
                    command_for_event(&key(k, Modifiers::COMMAND), focused),
                    Some(KeyCommand::QueueSlot(slot as u8 + 1))
                );
                for m in [
                    Modifiers::NONE,
                    Modifiers::SHIFT,
                    Modifiers::ALT,
                    Modifiers::CTRL,
                    Modifiers::COMMAND | Modifiers::SHIFT,
                    Modifiers::COMMAND | Modifiers::ALT,
                ] {
                    assert_eq!(command_for_event(&key(k, m), focused), None);
                }
                assert_eq!(
                    command_for_event(&Event::Text((slot + 1).to_string()), focused),
                    None
                );
            }
            let release = Event::Key {
                key: k,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            };
            assert_eq!(command_for_event(&release, false), None);
            assert_eq!(command_for_event(&release, true), None);
        }
        assert_eq!(
            command_for_event(&key(Key::Num0, Modifiers::COMMAND), true),
            None
        );
    }

    #[test]
    fn audience_removal_accepts_swedish_us_and_physical_keys() {
        for text in ["§", "°", "`", "~"] {
            assert_eq!(
                command_for_event(&Event::Text(text.into()), false),
                Some(KeyCommand::QueueSlot(0))
            );
            assert_eq!(command_for_event(&Event::Text(text.into()), true), None);
        }
        for k in [Key::Num0, Key::Quote] {
            assert_eq!(command_for_event(&key(k, Modifiers::NONE), false), None);
        }
        for text in ["0", "'", "<", ">"] {
            assert_eq!(command_for_event(&Event::Text(text.into()), false), None);
        }
        for physical in [None, Some(Key::Backtick)] {
            let event = |pressed, modifiers| Event::Key {
                key: Key::Backtick,
                physical_key: physical,
                pressed,
                repeat: false,
                modifiers,
            };
            assert_eq!(
                command_for_event(&event(true, Modifiers::NONE), false),
                Some(KeyCommand::QueueSlot(0))
            );
            assert_eq!(command_for_event(&event(true, Modifiers::NONE), true), None);
            assert_eq!(
                command_for_event(&event(false, Modifiers::NONE), false),
                None
            );
            for modifiers in [
                Modifiers::SHIFT,
                Modifiers::ALT,
                Modifiers::CTRL,
                Modifiers::COMMAND,
            ] {
                assert_eq!(command_for_event(&event(true, modifiers), false), None);
                assert_eq!(command_for_event(&event(true, modifiers), true), None);
            }
        }
        let physical = Event::Key {
            key: Key::A,
            physical_key: Some(Key::Backtick),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(
            command_for_event(&physical, false),
            Some(KeyCommand::QueueSlot(0))
        );
    }

    #[test]
    fn audience_shortcuts_are_consumed_before_focused_text_edits_and_do_not_repeat() {
        for multiline in [false, true] {
            for slot in 1..=9 {
                let ctx = egui::Context::default();
                let id = egui::Id::new("audience-input");
                let mut draft = String::new();
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut draft).id(id))
                        .request_focus();
                });
                output.textures_delta.clear();
                let k = [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                    Key::Num8,
                    Key::Num9,
                ][slot as usize - 1];
                for (modifiers, repeat) in [
                    (Modifiers::COMMAND, false),
                    (Modifiers::COMMAND, true),
                    (Modifiers::NONE, false),
                ] {
                    let mut event = key(k, modifiers);
                    if let Event::Key { repeat: r, .. } = &mut event {
                        *r = repeat;
                    }
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            events: vec![event, Event::Text(slot.to_string())],
                            ..Default::default()
                        },
                        |ui| {
                            assert!(ui.ctx().text_edit_focused());
                            assert_eq!(
                                take_commands(ui.ctx()),
                                if modifiers.command && !repeat {
                                    vec![KeyCommand::QueueSlot(slot)]
                                } else {
                                    vec![]
                                }
                            );
                            let edit = if multiline {
                                egui::TextEdit::multiline(&mut draft)
                            } else {
                                egui::TextEdit::singleline(&mut draft)
                            };
                            ui.add(edit.id(id));
                        },
                    );
                    output.textures_delta.clear();
                    assert_eq!(
                        draft,
                        if modifiers.command {
                            String::new()
                        } else {
                            slot.to_string()
                        }
                    );
                    assert_eq!(ctx.memory(|m| m.focused()), Some(id));
                }
            }
        }
    }

    #[test]
    fn audience_removal_disambiguates_iso_text_and_modifiers() {
        for (text, modifiers, expected) in [
            ("<", Modifiers::NONE, false),
            (">", Modifiers::NONE, false),
            ("§", Modifiers::NONE, true),
            ("°", Modifiers::SHIFT, true),
            ("`", Modifiers::NONE, true),
            ("~", Modifiers::SHIFT, true),
            ("§", Modifiers::ALT, false),
            ("`", Modifiers::COMMAND, false),
        ] {
            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                events: vec![key(Key::Backtick, modifiers), Event::Text(text.into())],
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                // Modifier release may arrive in the same frame as the text.
                ui.input_mut(|i| i.modifiers = Modifiers::NONE);
                assert_eq!(
                    take_commands(ui.ctx()),
                    if expected {
                        vec![KeyCommand::QueueSlot(0)]
                    } else {
                        vec![]
                    },
                    "{text}"
                )
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn composed_grave_from_another_key_does_not_remove() {
        for text in ["`", "~"] {
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![key(Key::Space, Modifiers::NONE), Event::Text(text.into())],
                    ..Default::default()
                },
                |ui| assert!(take_commands(ui.ctx()).is_empty()),
            );
            output.textures_delta.clear();
        }
    }

    fn node(id: &str, kind: NodeKind, run: Option<&str>, label: &str) -> Node {
        Node {
            status_summary: None,
            mission: None,
            id: NodeId(id.to_string()),
            kind,
            label: label.to_string(),
            terminal_handle: None,
            live: true,
            run_id: run.map(str::to_string),
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            state: NodeState::Working,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        }
    }

    fn id(s: &str) -> NodeId {
        NodeId(s.to_string())
    }

    fn run(run_id: &str, coordinator: &str) -> RunSummary {
        RunSummary {
            id: run_id.into(),
            objective: None,
            coordinator: Some(id(coordinator)),
            task_counts: None,
        }
    }

    /// Run `old` (idle) and run `new` (recently active, listed first in the sidebar), a loose
    /// terminal listed before everything, and subagents under a worker and a loose terminal.
    fn snapshot() -> ClanSnapshot {
        let mut s = ClanSnapshot::default();
        s.runs = vec![run("old", "c_old"), run("new", "c_new")];
        let mut c_new = node("c_new", NodeKind::Coordinator, Some("new"), "coord");
        c_new.last_output_ms = Some(9_000);
        let mut c_old = node("c_old", NodeKind::Coordinator, Some("old"), "coord");
        c_old.last_output_ms = Some(1_000);
        s.nodes = vec![
            node("loose", NodeKind::Terminal, None, "shell"),
            node("w_old", NodeKind::Worker, Some("old"), "only"),
            node("w_b", NodeKind::Worker, Some("new"), "beta"),
            c_old,
            node("w_a", NodeKind::Worker, Some("new"), "alpha"),
            c_new,
            node("sub_2", NodeKind::Subagent, Some("new"), "z-sub"),
            node("sub_1", NodeKind::Subagent, Some("new"), "a-sub"),
            node("sub_nested", NodeKind::Subagent, Some("new"), "nested"),
            node("sub_loose", NodeKind::Subagent, None, "loose-sub"),
        ];
        let sub = |from: &str, to: &str| Edge {
            from: id(from),
            to: id(to),
            kind: EdgeKind::Subagent,
        };
        s.edges = vec![
            sub("w_b", "sub_2"),
            sub("w_b", "sub_1"),
            sub("sub_1", "sub_nested"),
            sub("loose", "sub_loose"),
        ];
        s
    }

    fn strs(ids: &[NodeId]) -> Vec<&str> {
        ids.iter().map(NodeId::as_str).collect()
    }

    #[test]
    fn repo_nav_groups_by_repo_and_steps_wrap() {
        let mut s = snapshot();
        for n in &mut s.nodes {
            let repo = match n.run_id.as_deref() {
                Some("new") => Some("/u/orca/workspaces/shop/x"),
                Some("old") => Some("/u/orca/workspaces/infra/y"),
                _ => None,
            };
            n.worktree_path = repo.map(str::to_string);
        }
        s.add_king();
        let groups = repo_nav(&s, &BTreeSet::new());
        let names: Vec<&str> = groups.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(names, ["infra", "shop", NO_REPO]);
        assert_eq!(strs(&groups[1].1)[0], "c_new");
        assert!(groups.iter().all(|(_, ids)| !ids.contains(&NodeId::king())));

        let step = |current: Option<&str>, delta| {
            step_repo(&groups, current.map(id).as_ref(), delta).map(|(r, n)| (r, n.0))
        };
        assert_eq!(step(None, 1), Some(("infra".into(), "c_old".into())));
        assert_eq!(step(None, -1), Some((NO_REPO.into(), "loose".into())));
        assert_eq!(step(Some("w_a"), 1), Some((NO_REPO.into(), "loose".into())));
        assert_eq!(
            step(Some("loose"), 1),
            Some(("infra".into(), "c_old".into()))
        );
        assert_eq!(
            step(Some("c_old"), -1),
            Some((NO_REPO.into(), "loose".into()))
        );
        assert_eq!(step_repo(&[], None, 1), None);
    }

    #[test]
    fn nav_order_runs_coordinator_workers_subagents_then_loose() {
        let s = snapshot();
        let order = nav_order(&s, &BTreeSet::new());
        assert_eq!(
            strs(&order),
            [
                "c_new",
                "w_a",
                "w_b",
                "sub_1",
                "sub_nested",
                "sub_2",
                "c_old",
                "w_old",
                "loose",
                "sub_loose",
            ]
        );
        let groups = nav_groups(&s, &BTreeSet::new());
        let runs: Vec<Option<&str>> = groups.iter().map(|g| g.run_id.as_deref()).collect();
        assert_eq!(runs, [Some("new"), Some("old"), None]);
    }

    #[test]
    fn nav_order_skips_hidden_nodes_but_keeps_their_visible_subagents() {
        let s = snapshot();
        let hidden: BTreeSet<NodeId> = [id("w_b"), id("c_old"), id("w_old"), id("loose")].into();
        let groups = nav_groups(&s, &hidden);
        assert_eq!(
            strs(&nav_order(&s, &hidden)),
            ["c_new", "w_a", "sub_1", "sub_nested", "sub_2", "sub_loose"]
        );
        // Run `old` has no visible node left and drops out.
        let runs: Vec<Option<&str>> = groups.iter().map(|g| g.run_id.as_deref()).collect();
        assert_eq!(runs, [Some("new"), None]);
    }

    #[test]
    fn king_comes_first_and_runs_still_step() {
        let mut s = snapshot();
        s.add_king();
        let order = nav_order(&s, &BTreeSet::new());
        assert_eq!(order.first(), Some(&NodeId::king()));
        assert_eq!(order.len(), 11);
        let groups = nav_groups(&s, &BTreeSet::new());
        let runs: Vec<Option<&str>> = groups.iter().map(|g| g.run_id.as_deref()).collect();
        assert_eq!(runs, [None, Some("new"), Some("old"), None]);
        assert_eq!(step_run(&groups, None, 1), Some(id("c_new")));
        assert_eq!(
            step_node(&order, Some(&id("sub_loose")), 1),
            Some(NodeId::king())
        );
    }

    #[test]
    fn nav_order_of_empty_snapshot() {
        let s = ClanSnapshot::default();
        assert!(nav_order(&s, &BTreeSet::new()).is_empty());
        assert_eq!(step_node(&[], None, 1), None);
        assert_eq!(step_run(&[], None, 1), None);
    }

    #[test]
    fn step_node_wraps() {
        let order = [id("a"), id("b"), id("c")];
        assert_eq!(step_node(&order, None, 1), Some(id("a")));
        assert_eq!(step_node(&order, None, -1), Some(id("a")));
        assert_eq!(step_node(&order, Some(&id("a")), 1), Some(id("b")));
        assert_eq!(step_node(&order, Some(&id("c")), 1), Some(id("a")));
        assert_eq!(step_node(&order, Some(&id("a")), -1), Some(id("c")));
        assert_eq!(step_node(&order, Some(&id("zz")), 1), Some(id("a")));
        assert_eq!(step_node(&order, Some(&id("zz")), -1), Some(id("a")));
    }

    #[test]
    fn step_run_jumps_to_first_node_of_next_run() {
        let s = snapshot();
        let groups = nav_groups(&s, &BTreeSet::new());
        assert_eq!(step_run(&groups, None, 1), Some(id("c_new")));
        assert_eq!(step_run(&groups, None, -1), Some(id("c_old")));
        assert_eq!(step_run(&groups, Some(&id("sub_2")), 1), Some(id("c_old")));
        assert_eq!(step_run(&groups, Some(&id("w_old")), 1), Some(id("c_new")));
        assert_eq!(step_run(&groups, Some(&id("w_a")), -1), Some(id("c_old")));
        assert_eq!(step_run(&groups, Some(&id("loose")), 1), Some(id("c_new")));
    }
}
