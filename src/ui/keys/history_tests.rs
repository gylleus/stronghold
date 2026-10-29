use super::*;
use egui::Modifiers;

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn backspace_history_respects_focus_modifiers_and_key_release() {
    for (modifiers, command) in [
        (
            Modifiers::MAC_CMD | Modifiers::COMMAND,
            KeyCommand::HistoryBack,
        ),
        (
            Modifiers::MAC_CMD | Modifiers::COMMAND | Modifiers::SHIFT,
            KeyCommand::HistoryForward,
        ),
    ] {
        let event = key(Key::Backspace, modifiers);
        assert_eq!(command_for_event(&event, false), Some(command));
        assert_eq!(command_for_event(&event, true), None);
        for extra in [Modifiers::ALT, Modifiers::CTRL] {
            assert_eq!(
                command_for_event(&key(Key::Backspace, modifiers | extra), false),
                None
            );
        }
        let mut release = event;
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        assert_eq!(command_for_event(&release, false), None);
    }
}

#[test]
fn routed_history_stops_at_both_ends_and_empty_history() {
    use crate::ui::history::SelectionHistory;
    let back = key(Key::Backspace, Modifiers::MAC_CMD | Modifiers::COMMAND);
    let forward = key(
        Key::Backspace,
        Modifiers::MAC_CMD | Modifiers::COMMAND | Modifiers::SHIFT,
    );
    let ctx = egui::Context::default();
    let mut history = SelectionHistory::default();
    let mut selected = None;
    for entries in [false, true] {
        if entries {
            for name in ["a", "b"] {
                selected = Some(NodeId(name.into()));
                history.record(selected.as_ref());
            }
        }
        for (event, expected) in [
            (forward.clone(), "b"),
            (back.clone(), "a"),
            (back.clone(), "a"),
            (forward.clone(), "b"),
            (forward.clone(), "b"),
        ] {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ui| {
                    let commands = take_commands(ui.ctx());
                    assert_eq!(commands.len(), 1);
                    let target = match commands[0] {
                        KeyCommand::HistoryBack => history.back(selected.as_ref()),
                        KeyCommand::HistoryForward => history.forward(),
                        other => panic!("unexpected command: {other:?}"),
                    };
                    if let Some(target) = target {
                        selected = Some(target);
                    }
                    assert!(ui.input(|i| i.events.is_empty()));
                },
            );
            output.textures_delta.clear();
            assert_eq!(selected, entries.then(|| NodeId(expected.into())));
            assert_eq!(history.current(), selected.as_ref());
        }
    }
}

#[test]
fn search_routes_only_history_and_keeps_editing_and_modal_keys() {
    let ctx = egui::Context::default();
    let bindings = bindings::Bindings::default();
    let mut draft = "search draft".to_owned();
    let id = egui::Id::new("search-test");
    let mut output = ctx.run_ui(Default::default(), |ui| {
        egui::Modal::new(id).show(ui.ctx(), |ui| {
            ui.text_edit_singleline(&mut draft).request_focus();
        });
    });
    output.textures_delta.clear();
    let kept = vec![
        key(Key::Backspace, Modifiers::MAC_CMD | Modifiers::COMMAND),
        key(
            Key::Backspace,
            Modifiers::MAC_CMD | Modifiers::COMMAND | Modifiers::SHIFT,
        ),
        key(Key::Escape, Modifiers::NONE),
        key(Key::Enter, Modifiers::NONE),
        key(Key::Num1, Modifiers::MAC_CMD | Modifiers::COMMAND),
        Event::Text("w".into()),
        key(Key::OpenBracket, Modifiers::MAC_CMD | Modifiers::COMMAND),
        Event::Text("[".into()),
        key(Key::CloseBracket, Modifiers::MAC_CMD | Modifiers::COMMAND),
    ];
    let mut events = kept.clone();
    for button in [egui::PointerButton::Extra1, egui::PointerButton::Extra2] {
        events.push(Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button,
            pressed: true,
            modifiers: Modifiers::NONE,
        });
    }
    let mut output = ctx.run_ui(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ui| {
            assert!(ui.memory(|m| m.top_modal_layer().is_some()));
            let expected = ui.input(|i| i.events[..kept.len()].to_vec());
            assert_eq!(
                take_search_history_commands(ui.ctx(), &bindings),
                [KeyCommand::HistoryBack, KeyCommand::HistoryForward]
            );
            assert_eq!(ui.input(|i| i.events.clone()), expected);
        },
    );
    output.textures_delta.clear();
}

#[test]
fn help_and_button_labels_separate_cycling_from_history() {
    let bindings = bindings::Bindings::default();
    assert_eq!(bindings.label(KeyCommand::HistoryBack), "⌘⌫");
    assert_eq!(bindings.label(KeyCommand::HistoryForward), "⌘⇧⌫");
}

#[test]
fn brackets_cycle_dwarves_instead_of_walking_history() {
    for (bracket, command) in [
        (Key::OpenBracket, KeyCommand::PrevNode),
        (Key::CloseBracket, KeyCommand::NextNode),
    ] {
        for option in [Modifiers::NONE, Modifiers::ALT] {
            for physical in [false, true] {
                for focused in [false, true] {
                    let modifiers = Modifiers::MAC_CMD | Modifiers::COMMAND | option;
                    let event = Event::Key {
                        key: if physical { Key::A } else { bracket },
                        physical_key: physical.then_some(bracket),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    };
                    assert_eq!(command_for_event(&event, focused), Some(command));
                    assert_eq!(
                        command_for_event(&key(bracket, modifiers | Modifiers::SHIFT), focused),
                        None,
                        "shifted brackets no longer walk selection history"
                    );
                }
            }
        }
    }
}

#[test]
fn routed_brackets_follow_hold_order_while_backspace_retraces_selections() {
    use crate::ui::history::SelectionHistory;

    let ctx = egui::Context::default();
    let order: Vec<_> = ["a", "b", "c"].map(|id| NodeId(id.into())).into();
    let mut history = SelectionHistory::default();
    // The previous selection is c, but the previous dwarf in hold order is a.
    for index in [2, 1] {
        history.record(Some(&order[index]));
    }
    let mut selected = Some(order[1].clone());
    let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
    for (event, expected) in [
        (key(Key::OpenBracket, cmd), 0),
        (key(Key::OpenBracket, cmd | Modifiers::ALT), 2),
        (key(Key::CloseBracket, cmd), 0),
        (key(Key::Backspace, cmd), 2),
        (key(Key::Backspace, cmd | Modifiers::SHIFT), 0),
    ] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![event],
                ..Default::default()
            },
            |ui| {
                let commands = take_commands(ui.ctx());
                assert_eq!(commands.len(), 1);
                let target = match commands[0] {
                    KeyCommand::NextNode => step_node(&order, selected.as_ref(), 1),
                    KeyCommand::PrevNode => step_node(&order, selected.as_ref(), -1),
                    KeyCommand::HistoryBack => history.back(selected.as_ref()),
                    KeyCommand::HistoryForward => history.forward(),
                    other => panic!("unexpected command: {other:?}"),
                };
                selected = target;
                history.record(selected.as_ref());
                assert!(ui.input(|i| i.events.is_empty()));
            },
        );
        output.textures_delta.clear();
        assert_eq!(selected.as_ref(), Some(&order[expected]));
    }
}
