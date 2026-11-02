use super::*;
use egui::{Modifiers, TextEdit};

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
fn command_delete_routes_from_hold_and_side_widgets_but_bare_delete_requires_hold() {
    for hold in [true, false] {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let button = ui.button("Side panel control");
            ui.memory_mut(|m| m.interested_in_focus(hold_focus_id(), ui.layer_id()));
            if hold {
                focus_hold(&ctx);
            } else {
                button.request_focus();
            }
        });
        output.textures_delta.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    key(Key::Backspace, Modifiers::NONE),
                    key(Key::Delete, Modifiers::MAC_CMD | Modifiers::COMMAND),
                ],
                ..Default::default()
            },
            |ui| {
                let commands = take_commands(&ctx);
                assert_eq!(
                    commands,
                    vec![KeyCommand::CloseSession; if hold { 2 } else { 1 }]
                );
                assert_eq!(
                    ui.input(|i| i.events.clone()),
                    if hold {
                        vec![]
                    } else {
                        vec![key(Key::Backspace, Modifiers::NONE)]
                    }
                );
            },
        );
        output.textures_delta.clear();
    }
}

#[test]
fn command_backspace_edits_the_line_in_single_and_multiline_inputs() {
    for shift in [Modifiers::NONE, Modifiers::SHIFT] {
        for multiline in [false, true] {
            let ctx = egui::Context::default();
            let mut draft = if multiline {
                "keep this\ndelete this"
            } else {
                "delete this"
            }
            .to_owned();
            let id = egui::Id::new("typing");
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.add(edit(&mut draft, multiline, id)).request_focus();
            });
            output.textures_delta.clear();
            let event = key(
                Key::Backspace,
                Modifiers::MAC_CMD | Modifiers::COMMAND | shift,
            );
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![event.clone()],
                    ..Default::default()
                },
                |ui| {
                    assert!(ctx.text_edit_focused());
                    assert!(take_commands(&ctx).is_empty());
                    assert_eq!(ui.input(|i| i.events.clone()), std::slice::from_ref(&event));
                    ui.add(edit(&mut draft, multiline, id));
                },
            );
            output.textures_delta.clear();
            assert_eq!(draft, if multiline { "keep this\n" } else { "" });
        }
    }
}

#[test]
fn close_shortcut_is_advertised_and_conflicts_are_rejected() {
    let bindings = bindings::Bindings::default();
    let label = bindings.label(KeyCommand::CloseSession);
    assert!(label.starts_with('⌘'));
    assert_eq!(
        crate::ui::commands::shortcut(
            crate::ui::commands::ActionId::CloseSelected,
            &Default::default()
        ),
        Some(label)
    );
    let mut settings = bindings::Settings::default();
    settings
        .overrides
        .insert("next_node".into(), "Cmd+Backspace".into());
    assert!(
        settings
            .compile(crate::voice::settings::DEFAULT_TALK_HOTKEY)
            .is_err()
    );
}

fn edit(draft: &mut String, multiline: bool, id: egui::Id) -> TextEdit<'_> {
    if multiline {
        TextEdit::multiline(draft)
    } else {
        TextEdit::singleline(draft)
    }
    .id(id)
}

#[test]
fn popup_keeps_its_keys_and_global_close_returns_after_dismissal() {
    let ctx = egui::Context::default();
    egui::Popup::open_id(&ctx, egui::Id::new("context_menu"));
    let events = vec![
        key(Key::Escape, Modifiers::NONE),
        key(Key::Delete, Modifiers::MAC_CMD | Modifiers::COMMAND),
    ];
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: events.clone(),
            ..Default::default()
        },
        |ui| {
            assert!(take_commands(&ctx).is_empty());
            assert_eq!(ui.input(|i| i.events.clone()), events);
            egui::Popup::close_all(&ctx);
        },
    );
    output.textures_delta.clear();
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: vec![key(Key::Delete, Modifiers::MAC_CMD | Modifiers::COMMAND)],
            ..Default::default()
        },
        |_| {
            assert_eq!(take_commands(&ctx), [KeyCommand::CloseSession]);
        },
    );
    output.textures_delta.clear();
}
