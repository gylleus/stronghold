use super::{Command, Panel, model};
use crate::{
    messages::KARL,
    ui::{
        icons,
        kit::{self, Kind},
        tokens::{self, Tone, space, ty},
    },
};
use eframe::egui::{self, RichText};

pub(super) fn show(
    ui: &mut egui::Ui,
    panel: &mut Panel,
    dwarf: &str,
    name: &str,
    dead: bool,
    now: i64,
) {
    let name = name.split_whitespace().next().unwrap_or(name);
    let model = panel.model.clone();
    let thread = panel.thread_id(dwarf).and_then(|id| model.thread(id));
    panel.accept_drop(ui, dwarf, dead);
    if let Some(error) = &panel.error {
        kit::text(ui, error, ty::SMALL, tokens::of(ui).p.danger);
    }
    if model.incomplete {
        ui.label("Some messages could not be read. The saved history is unchanged.");
    }
    egui::Panel::bottom(egui::Id::new(("messages-composer", dwarf)))
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, space::MD as i8)))
        .show(ui, |ui| {
            if dead {
                let returned = panel.returned.contains(dwarf);
                kit::hairline(ui);
                ui.add_space(space::LG);
                kit::text(
                    ui,
                    &format!("{name} is {}.", if returned { "back" } else { "gone" }),
                    ty::SMALL,
                    tokens::of(ui).p.text_tertiary,
                );
                ui.horizontal_wrapped(|ui| {
                    if returned {
                        if kit::button(Kind::Secondary, "Open").show(ui).clicked() {
                            panel.follow_saved.clear();
                            panel.outbox.push(Command::OpenRaised(dwarf.into()));
                        }
                        return;
                    }
                    for (label, ask) in [
                        ("Ask the ghost".to_owned(), true),
                        (format!("Bring {name} back"), false),
                    ] {
                        if kit::button(Kind::Secondary, &label).show(ui).clicked() {
                            panel.follow_saved.clear();
                            panel.outbox.push(Command::Grave {
                                dwarf: dwarf.into(),
                                ask,
                            });
                        }
                    }
                });
            } else {
                let key = panel.draft_key(dwarf);
                let parent = panel.reply_target(dwarf);
                let hint =
                    if parent.is_none() {
                        if thread.is_some() {
                            kit::text(
                                ui,
                                &format!("New message to {name}"),
                                ty::SMALL,
                                tokens::of(ui).p.text_secondary,
                            );
                        }
                        format!("New message to {name}…")
                    } else if let Some(thread) = thread {
                        if thread.messages.iter().any(|m| {
                            model.is_open(&m.id) && Some(m.id.as_str()) != parent.as_deref()
                        }) {
                            let title = thread
                                .messages
                                .iter()
                                .find(|m| Some(m.id.as_str()) == parent.as_deref())
                                .map(|m| m.text.lines().next().unwrap_or_default())
                                .unwrap_or_default();
                            format!("Reply to: {title}")
                        } else {
                            "Reply…".into()
                        }
                    } else {
                        format!("New message to {name}…")
                    };
                composer(ui, panel, dwarf, &key, parent, &hint);
            }
        });
    if let Some(d) = model.dwarf(dwarf) {
        status_card(ui, panel, d, now);
        ui.add_space(space::XL);
    }
    if let Some(thread) = thread {
        ui.horizontal(|ui| {
            if kit::button(Kind::Ghost, "Back")
                .icon(icons::ARROW_LEFT)
                .show(ui)
                .clicked()
            {
                panel.back(dwarf);
            }
            if !panel.thread_id(dwarf).is_some_and(|id| model.is_open(id))
                && let Some(next) = model
                    .open
                    .iter()
                    .find(|m| model.latest(m.dwarf()) == model.latest(dwarf))
                && kit::button(Kind::Ghost, "Next").show(ui).clicked()
            {
                panel.open(dwarf, &next.id);
            }
        });
        ui.add_space(space::MD);
        // Bound layout cost even for a long-running thread. Page older history on demand.
        let page_id = ui.id().with(("message-page", &thread.id));
        let mut page = ui.data_mut(|d| d.get_temp::<usize>(page_id)).unwrap_or(0);
        let pages = thread.messages.len().div_ceil(100);
        page = page.min(pages.saturating_sub(1));
        if pages > 1 {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(page + 1 < pages, egui::Button::new("Earlier messages"))
                    .clicked()
                {
                    page += 1;
                }
                if ui
                    .add_enabled(page > 0, egui::Button::new("Newer messages"))
                    .clicked()
                {
                    page = page.saturating_sub(1);
                }
            });
        }
        ui.data_mut(|d| d.insert_temp(page_id, page));
        let end = thread.messages.len().saturating_sub(page * 100);
        egui::ScrollArea::vertical()
            .id_salt(("message-thread", &thread.id, page))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for message in &thread.messages[end.saturating_sub(100)..end] {
                    thread_message(ui, panel, thread, message, name, dead, now);
                }
                if thread.settled_in_chat {
                    kit::text(
                        ui,
                        "Settled in Chat",
                        ty::SMALL,
                        tokens::of(ui).p.text_secondary,
                    );
                    if kit::button(Kind::Ghost, "Open Chat").show(ui).clicked() {
                        panel.set_active(false);
                        panel.outbox.push(Command::Chat);
                    }
                }
                if thread.old {
                    kit::text(
                        ui,
                        "From earlier history",
                        ty::SMALL,
                        tokens::of(ui).p.text_secondary,
                    );
                }
                if thread.unanswered {
                    kit::text(
                        ui,
                        "Closed without an answer",
                        ty::SMALL,
                        tokens::of(ui).p.text_secondary,
                    );
                }
            });
    } else {
        if let Some(d) = model.dwarf(dwarf) {
            ui.add_space(space::LG);
            let groups = [
                (
                    &d.waiting,
                    if dead {
                        "Never answered"
                    } else {
                        "Waiting on you"
                    }
                    .to_owned(),
                ),
                (&d.with, format!("With {name}")),
                (&d.finished, "Finished".to_owned()),
            ];
            let total = groups
                .iter()
                .enumerate()
                .filter(|(g, (ids, _))| *g == 2 || !ids.is_empty())
                .count()
                + d.waiting.len()
                + d.with.len()
                + if panel.finished_open {
                    d.finished.len()
                } else {
                    0
                };
            egui::ScrollArea::vertical()
                .id_salt(("messages-list", dwarf))
                .auto_shrink([false, false])
                .show_rows(ui, 52.0, total, |ui, rows| {
                    for row in rows {
                        let mut index = row;
                        for (g, (ids, label)) in groups.iter().enumerate() {
                            if g != 2 && ids.is_empty() {
                                continue;
                            }
                            let len = if g == 2 && !panel.finished_open {
                                0
                            } else {
                                ids.len()
                            };
                            if index == 0 {
                                ui.allocate_ui(egui::vec2(ui.available_width(), 52.0), |ui| {
                                    ui.add_space(space::MD);
                                    if g == 2 {
                                        if finished_row(ui, ids.len(), panel.finished_open) {
                                            panel.finished_open = !panel.finished_open;
                                        }
                                    } else {
                                        let count = ids.len().to_string();
                                        kit::section_header(
                                            ui,
                                            label,
                                            if dead { None } else { Some(&count) },
                                            |_| {},
                                        );
                                    }
                                });
                                break;
                            }
                            if index <= len {
                                let thread = &model.threads[&ids[index - 1]];
                                let r = thread_row(ui, thread, g, dead, now);
                                if r.clicked() {
                                    panel.open_thread(dwarf, &thread.id);
                                }
                                break;
                            }
                            index -= len + 1;
                        }
                    }
                });
        } else {
            kit::text(
                ui,
                if panel.ready {
                    "No messages yet."
                } else {
                    "Reading messages…"
                },
                ty::BODY,
                tokens::of(ui).p.text_secondary,
            );
        }
    }
    if let Some(path) = panel.enlarged.clone() {
        panel.shown_images.insert(path.clone());
        let mut open = true;
        egui::Window::new(picture_name(&path))
            .id(egui::Id::new("message-picture"))
            .open(&mut open)
            .show(ui.ctx(), |ui| {
                if let Some(image) = panel.images.get(&path) {
                    ui.add(
                        egui::Image::new(image)
                            .max_size(ui.ctx().content_rect().size() * 0.8)
                            .maintain_aspect_ratio(true),
                    );
                }
            });
        if !open {
            panel.enlarged = None;
        }
    }
}

fn message_text(ui: &mut egui::Ui, message: &str, text: &str, collapsible: bool) {
    let cut = text
        .char_indices()
        .nth(600)
        .map_or(text.len(), |(i, _)| i)
        .min(
            text.match_indices('\n')
                .nth(5)
                .map_or(text.len(), |(i, _)| i),
        );
    if !collapsible || cut == text.len() {
        dwarf_text(ui, text);
        return;
    }
    let id = ui.id().with(("message-expanded", message));
    let expanded = ui.data_mut(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    dwarf_text(ui, if expanded { text } else { &text[..cut] });
    if kit::button(
        Kind::Ghost,
        if expanded {
            "Show less"
        } else {
            "Read more…"
        },
    )
    .small()
    .show(ui)
    .clicked()
    {
        ui.data_mut(|d| d.insert_temp(id, !expanded));
    }
}

fn composer(
    ui: &mut egui::Ui,
    panel: &mut Panel,
    dwarf: &str,
    key: &str,
    parent: Option<String>,
    hint: &str,
) {
    panel.remember_target(key, parent.clone());
    if hint.starts_with("Reply to:") {
        kit::text(ui, hint, ty::SMALL, tokens::of(ui).p.text_secondary);
    }
    let busy = panel.busy(key);
    let t = tokens::of(ui);
    kit::card_frame(ui.ctx())
        .fill(t.p.panel)
        .inner_margin(egui::Margin::same(space::SM as i8))
        .show(ui, |ui| {
            let mut send = false;
            let pictures = panel.drafts.entry(key.into()).or_default().pictures.clone();
            for path in pictures {
                if picture(ui, panel, &path, true) {
                    panel
                        .drafts
                        .get_mut(key)
                        .unwrap()
                        .pictures
                        .retain(|p| p != &path);
                }
            }
            ui.horizontal(|ui| {
                if kit::icon_button(icons::PAPERCLIP)
                    .show(ui)
                    .on_hover_text("Add picture")
                    .clicked()
                {
                    panel.attach(Command::Pick { key: key.into() });
                }
                let draft = panel.drafts.entry(key.into()).or_default();
                let width = (ui.available_width() - 40.0).max(40.0);
                let response = ui.add_sized(
                    [width, 28.0],
                    egui::TextEdit::multiline(&mut draft.text)
                        .id(super::input_id(key))
                        .hint_text(if hint.starts_with("Reply to:") {
                            "Reply…"
                        } else {
                            hint
                        })
                        .desired_rows(1)
                        .desired_width(width)
                        .frame(egui::Frame::NONE)
                        .vertical_align(egui::Align::Center)
                        .return_key(Some(egui::KeyboardShortcut::new(
                            egui::Modifiers::SHIFT,
                            egui::Key::Enter,
                        ))),
                );
                send = response.has_focus()
                    && ui.input_mut(|i| {
                        // consume_key intentionally ignores extra Shift/Alt modifiers.
                        // Match the event exactly so Shift-Enter only inserts a newline.
                        let mut send = false;
                        i.events.retain(|event| {
                            let submit = matches!(event, egui::Event::Key {
                                key: egui::Key::Enter, pressed: true, modifiers, ..
                            } if !modifiers.shift && !modifiers.alt);
                            send |= submit;
                            !submit
                        });
                        send
                    });
                let viewport = ui.ctx().viewport_id();
                if response.has_focus() {
                    panel
                        .paste_targets
                        .insert(viewport, (response.id, key.to_owned()));
                } else {
                    panel.paste_targets.remove(&viewport);
                }
                let paste = !cfg!(target_os = "macos")
                    && response.has_focus()
                    && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
                let enabled =
                    !busy && (!draft.text.trim().is_empty() || !draft.pictures.is_empty());
                send |= ui
                    .add_enabled_ui(enabled, |ui| {
                        kit::icon_button(icons::ARROW_UP)
                            .show(ui)
                            .on_hover_text("Send (Enter)")
                    })
                    .inner
                    .clicked();
                if paste {
                    panel.remember_target(key, parent.clone());
                    panel.attach(Command::Paste { key: key.into() });
                }
            });
            panel.remember_target(key, parent.clone());
            if send {
                panel.submit(dwarf, key, parent);
            }
            if busy {
                kit::text(ui, "Saving…", ty::SMALL, t.p.text_secondary);
            }
        });
}

fn picture(ui: &mut egui::Ui, panel: &mut Panel, path: &std::path::Path, removable: bool) -> bool {
    panel.shown_images.insert(path.into());
    let mut remove = false;
    ui.horizontal_wrapped(|ui| {
        if let Some(texture) = panel.images.get(path) {
            if ui
                .add(
                    egui::Image::new(texture)
                        .max_size(egui::vec2(96.0, 72.0))
                        .sense(egui::Sense::click()),
                )
                .clicked()
            {
                panel.enlarged = Some(path.into());
            }
        } else if !panel.image_errors.contains_key(path)
            && panel.requested_images.insert(path.into())
        {
            panel.outbox.push(Command::Load(path.into()));
        }
        ui.label(RichText::new(picture_name(path)).small());
        if let Some(error) = panel.image_errors.get(path) {
            ui.label(error);
        }
        if removable {
            remove = kit::icon_button(icons::X)
                .show(ui)
                .on_hover_text("Remove picture")
                .clicked();
        }
    });
    remove
}

fn picture_name(path: &std::path::Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if path
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        "Picture".into()
    } else {
        name.into_owned()
    }
}

fn status_card(ui: &mut egui::Ui, panel: &mut Panel, d: &model::Dwarf, now: i64) {
    if let Some(status) = d.statuses.last() {
        let response = kit::card_frame(ui.ctx())
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.style_mut().interaction.selectable_labels = false;
                ui.horizontal(|ui| {
                    kit::icon_text(ui, icons::SPARKLE, 16.0, tokens::of(ui).p.accent_text);
                    kit::text(
                        ui,
                        &format!("Status · {}", model::age(now, status.at_ms)),
                        ty::SMALL,
                        tokens::of(ui).p.text_tertiary,
                    );
                    kit::icon_text(
                        ui,
                        if panel.statuses_open {
                            icons::CARET_DOWN
                        } else {
                            icons::ARROW_RIGHT
                        },
                        16.0,
                        tokens::of(ui).p.accent_text,
                    );
                });
                kit::text(ui, &status.text, ty::BODY, tokens::of(ui).p.text);
            })
            .response;
        if ui
            .interact(
                response.rect,
                ui.id().with("status-history"),
                egui::Sense::click(),
            )
            .clicked()
        {
            panel.statuses_open = !panel.statuses_open;
        }
        if panel.statuses_open {
            egui::ScrollArea::vertical()
                .id_salt("statuses")
                .max_height(160.0)
                .show_rows(ui, 28.0, d.statuses.len().saturating_sub(1), |ui, rows| {
                    for i in rows {
                        let s = &d.statuses[d.statuses.len() - 2 - i];
                        status_history_row(ui, &s.text, &model::age(now, s.at_ms));
                    }
                });
        }
    }
}

fn dwarf_text(ui: &mut egui::Ui, text: &str) {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let t = tokens::of(ui);
    kit::text(
        ui,
        first,
        ty::BODY.weight(tokens::Weight::Semibold),
        t.p.text,
    );
    if !rest.is_empty() {
        kit::text(ui, rest, ty::BODY, t.p.text);
    }
}

fn thread_message(
    ui: &mut egui::Ui,
    panel: &mut Panel,
    thread: &model::Thread,
    message: &crate::messages::Message,
    name: &str,
    dead: bool,
    now: i64,
) {
    let model = panel.model.clone();
    let t = tokens::of(ui);
    ui.add_space(space::XL);
    if message.from == KARL {
        let parent_choices = message
            .reply_to
            .as_ref()
            .and_then(|id| model.choices.get(id));
        super::karl_bubble(ui, &model::age(now, message.at_ms), |ui| {
            kit::text(
                ui,
                super::choices::display_reply(&message.text, parent_choices),
                ty::BODY,
                t.p.text,
            );
            for path in &message.attachments {
                picture(ui, panel, path, false);
            }
            let line = model
                .delivery_lines
                .get(&message.id)
                .map(|s| s.replace("{dwarf}", name))
                .unwrap_or_else(|| "Saved. Waiting to deliver.".into());
            kit::text(ui, &line, ty::SMALL, t.p.text_tertiary);
            if !dead
                && panel.delivery_override_allowed
                && model
                    .deliveries
                    .get(&message.id)
                    .is_some_and(|d| d.can_send_anyway())
                && ui
                    .add_enabled_ui(!panel.approving.contains(&message.id), |ui| {
                        kit::button(Kind::Secondary, "Send anyway").show(ui)
                    })
                    .inner
                    .clicked()
            {
                panel.approving.insert(message.id.clone());
                panel.outbox.push(Command::SendAnyway(message.id.clone()));
            }
        });
        return;
    }
    kit::text(
        ui,
        &format!("{name} {}", model::age(now, message.at_ms)),
        ty::SMALL,
        t.p.text_tertiary,
    );
    let choices = model.choices.get(&message.id);
    let text = choices.map_or(message.text.as_str(), |c| c.question.as_str());
    let command = message
        .action
        .as_deref()
        .filter(|_| message.action_type.as_deref() == Some("command"));
    let text = command
        .and_then(|c| text.strip_suffix(c))
        .unwrap_or(text)
        .trim_end();
    message_text(ui, &message.id, text, choices.is_none());
    let waiting = !dead && model.is_open(&message.id);
    let has_draft = panel
        .drafts
        .get(&message.id)
        .is_some_and(|d| !d.text.is_empty() || !d.pictures.is_empty());
    if !dead
        && (waiting || has_draft)
        && panel.thread_id(&thread.dwarf) != Some(message.id.as_str())
        && kit::button(
            Kind::Ghost,
            if has_draft {
                "Continue reply"
            } else {
                "Reply to this"
            },
        )
        .small()
        .show(ui)
        .clicked()
    {
        panel.open(&thread.dwarf, &message.id);
    }

    if waiting && let Some(choices) = choices {
        ui.add_space(space::SM);
        ui.horizontal_wrapped(|ui| {
            for (i, option) in choices.options.iter().enumerate() {
                let (answer, recommended) = super::choices::clean(option);
                let key = [
                    egui::Key::Num1,
                    egui::Key::Num2,
                    egui::Key::Num3,
                    egui::Key::Num4,
                    egui::Key::Num5,
                    egui::Key::Num6,
                    egui::Key::Num7,
                    egui::Key::Num8,
                    egui::Key::Num9,
                ][i];
                let enabled = !panel.busy(&message.id);
                let shortcut = enabled
                    && !panel.shortcuts_blocked
                    && !panel.frame_blocks_shortcuts
                    && panel.thread_id(&thread.dwarf) == Some(message.id.as_str())
                    && !ui.ctx().text_edit_focused()
                    && !egui::Popup::is_any_open(ui.ctx())
                    && ui.ctx().memory(|m| m.top_modal_layer().is_none())
                    && ui.input_mut(|input| {
                        let mut pressed = false;
                        input.events.retain(|event| {
                            let matches = matches!(event, egui::Event::Key { key: k, pressed: true, modifiers, .. }
                                if *k == key && *modifiers == egui::Modifiers::NONE);
                            pressed |= matches;
                            !matches
                        });
                        pressed
                    });
                let mut job = kit::job(ui.ctx(), answer, ty::LABEL, t.p.text, f32::INFINITY);
                if recommended {
                    job.append(
                        " recommended",
                        0.0,
                        egui::TextFormat {
                            font_id: ty::SMALL.resolve(ui.ctx()),
                            color: t.p.accent_text,
                            ..Default::default()
                        },
                    );
                }
                let clicked = ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(job)
                            .wrap()
                            .fill(if recommended {
                                t.tone_bg(Tone::Accent)
                            } else {
                                t.p.raised
                            })
                            .stroke(egui::Stroke::new(
                                1.0,
                                if recommended { t.p.accent } else { t.p.border },
                            ))
                            .corner_radius(tokens::radius::MD),
                    )
                    .clicked();
                if clicked || shortcut {
                    panel.answer(&thread.dwarf, &message.id, answer);
                }
            }
        });
    }
    if let Some(url) = &message.url {
        agent_link(ui, panel, &thread.dwarf, url);
    }
    if let Some(action) = &message.action {
        if command.is_some() {
            command_box(ui, action);
        } else if !message.text.contains(action) && message.url.as_ref() != Some(action) {
            if message.action_type.as_deref() == Some("link") {
                agent_link(ui, panel, &thread.dwarf, action);
            } else {
                kit::text(ui, action, ty::SMALL, t.p.text_secondary);
            }
        }
    }
    for path in &message.attachments {
        picture(ui, panel, path, false);
    }
    if waiting && message.kind == "todo" {
        ui.horizontal_wrapped(|ui| {
            if kit::button(Kind::Primary, "Done").show(ui).clicked() {
                panel.answer(&thread.dwarf, &message.id, "Done");
            }
            if let Some(command) = command
                && kit::button(Kind::Secondary, "Run in terminal")
                    .show(ui)
                    .clicked()
            {
                panel.set_active(false);
                panel.outbox.push(Command::Run {
                    dwarf: thread.dwarf.clone(),
                    command: command.into(),
                });
            }
        });
    }
}

fn command_box(ui: &mut egui::Ui, command: &str) {
    let t = tokens::of(ui);
    egui::Frame::new()
        .fill(t.p.sunken)
        .stroke(t.hairline())
        .corner_radius(tokens::radius::MD)
        .inner_margin(egui::Margin::same(space::MD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::icon_button(icons::COPY)
                        .show(ui)
                        .on_hover_text("Copy command")
                        .clicked()
                    {
                        ui.ctx().copy_text(command.into());
                    }
                    let width = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, ty::MONO.line_height.unwrap_or(19.0)),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            kit::text(ui, command, ty::MONO, t.p.text);
                        },
                    );
                });
            });
        });
}

fn truncated(
    ui: &egui::Ui,
    text: &str,
    font: tokens::Font,
    color: egui::Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = kit::job(ui.ctx(), text, font, color, width);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

fn thread_row(
    ui: &mut egui::Ui,
    thread: &model::Thread,
    group: usize,
    dead: bool,
    now: i64,
) -> egui::Response {
    let t = tokens::of(ui);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), egui::Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, tokens::radius::SM, t.p.hover);
    }
    let time = kit::galley(
        ui,
        &model::age(now, thread.messages.last().unwrap().at_ms),
        ty::SMALL,
        t.p.text_tertiary,
    );
    let x = rect.left() + space::XXXL;
    let width = rect.width() - space::XXXL - time.size().x - space::XL;
    let title = truncated(ui, &thread.title, ty::LABEL, t.p.text, width);
    let preview = if dead && group == 0 {
        "Never answered"
    } else {
        &thread.preview
    };
    let y = if preview.is_empty() {
        rect.center().y - title.size().y / 2.0
    } else {
        rect.top() + space::MD
    };
    let center = y + title.size().y / 2.0;
    ui.painter().galley(egui::pos2(x, y), title, t.p.text);
    ui.painter().galley(
        egui::pos2(rect.right() - time.size().x, center - time.size().y / 2.0),
        time,
        t.p.text_tertiary,
    );
    let glyph = if group == 2 {
        icons::CHECK
    } else if thread.messages[0].kind == "todo" {
        icons::KEY
    } else {
        icons::QUESTION
    };
    ui.painter().text(
        egui::pos2(rect.left() + 8.0, center),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::new(16.0, icons::regular_family(ui.ctx())),
        if group == 0 && !dead {
            t.p.accent_text
        } else {
            t.p.text_tertiary
        },
    );
    if !preview.is_empty() {
        let galley = truncated(
            ui,
            preview,
            ty::SMALL,
            t.p.text_tertiary,
            rect.width() - space::XXXL,
        );
        ui.painter()
            .galley(egui::pos2(x, y + 20.0), galley, t.p.text_tertiary);
    }
    response
}

fn status_history_row(ui: &mut egui::Ui, text: &str, age: &str) {
    let t = tokens::of(ui);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
    let time = kit::galley(ui, age, ty::SMALL, t.p.text_tertiary);
    let text = truncated(
        ui,
        text,
        ty::SMALL,
        t.p.text_secondary,
        rect.width() - time.size().x - 44.0,
    );
    ui.painter().galley(
        egui::pos2(rect.left() + 14.0, rect.center().y - text.size().y / 2.0),
        text,
        t.p.text_secondary,
    );
    ui.painter().galley(
        egui::pos2(
            rect.right() - 14.0 - time.size().x,
            rect.center().y - time.size().y / 2.0,
        ),
        time,
        t.p.text_tertiary,
    );
}

fn finished_row(ui: &mut egui::Ui, count: usize, open: bool) -> bool {
    let t = tokens::of(ui);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
    let glyph = if open {
        icons::CARET_DOWN
    } else {
        icons::ARROW_RIGHT
    };
    ui.painter().text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::new(16.0, icons::regular_family(ui.ctx())),
        t.p.text_tertiary,
    );
    let text = kit::galley(
        ui,
        &format!("Finished {count}"),
        ty::LABEL,
        t.p.text_secondary,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + space::XXXL,
            rect.center().y - text.size().y / 2.0,
        ),
        text,
        t.p.text_secondary,
    );
    response.clicked()
}

fn agent_link(ui: &mut egui::Ui, panel: &mut Panel, dwarf: &str, url: &str) {
    if ui.link(url).clicked() {
        panel.outbox.push(Command::OpenLink {
            dwarf: dwarf.into(),
            url: url.into(),
        });
    }
}
