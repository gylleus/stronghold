use super::{Command, Panel, model};
use crate::{
    messages::{KARL, Stage, State},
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
    let model = panel.model.clone();
    let thread = panel.thread.as_deref().and_then(|id| model.thread(id));
    if !dead
        && ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|pos| ui.max_rect().contains(pos))
    {
        let key = thread.map_or_else(|| format!("new:{dwarf}"), |t| t.id.clone());
        for file in ui.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)) {
            panel.outbox.push(Command::Attach {
                key: key.clone(),
                path: file.path().to_path_buf(),
            });
        }
    }
    if let Some(error) = &panel.error {
        kit::text(ui, error, ty::SMALL, tokens::of(ui).p.danger);
    }
    if model.incomplete {
        ui.label("Some messages could not be read. The saved history is unchanged.");
    }
    if dead {
        ui.horizontal_wrapped(|ui| {
            kit::text(
                ui,
                &format!("{name} is gone. This is the history."),
                ty::SMALL,
                tokens::of(ui).p.text_secondary,
            );
            if kit::button(Kind::Secondary, "Ask ghost or bring back…")
                .show(ui)
                .clicked()
            {
                panel.outbox.push(Command::Grave(dwarf.into()));
            }
        });
    }
    egui::Panel::bottom(egui::Id::new(("messages-composer", dwarf)))
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, space::MD as i8)))
        .show(ui, |ui| {
            if !dead {
                let key = thread.map_or_else(|| format!("new:{dwarf}"), |t| t.id.clone());
                let parent = thread.map(|t| {
                    t.waiting
                        .as_deref()
                        .unwrap_or(&t.messages.last().unwrap().id)
                        .to_owned()
                });
                composer(
                    ui,
                    panel,
                    dwarf,
                    &key,
                    parent,
                    &if thread.is_some() {
                        "Reply…".into()
                    } else {
                        format!("New message to {name}…")
                    },
                );
            }
        });
    if let Some(thread) = thread {
        ui.horizontal(|ui| {
            if kit::button(Kind::Ghost, "Back")
                .icon(icons::ARROW_LEFT)
                .show(ui)
                .clicked()
            {
                panel.thread = None;
            }
            if thread.state != State::WaitsOnKarl
                && let Some(next) = model
                    .dwarf(dwarf)
                    .and_then(|d| d.waiting.iter().find(|id| *id != &thread.id))
                && kit::button(Kind::Ghost, "Next").show(ui).clicked()
            {
                panel.thread = Some(next.clone());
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
                    ui.add_space(space::MD);
                    let t = tokens::of(ui);
                    ui.horizontal(|ui| {
                        kit::text(
                            ui,
                            if message.from == KARL { KARL } else { name },
                            ty::LABEL,
                            t.p.text,
                        );
                        kit::text(
                            ui,
                            &model::age(now, message.at_ms),
                            ty::SMALL,
                            t.p.text_tertiary,
                        );
                    });
                    let choices = (!dead && thread.waiting.as_deref() == Some(&message.id))
                        .then(|| model.choices.get(&message.id))
                        .flatten();
                    kit::text(
                        ui,
                        choices.map_or(&message.text, |c| &c.question),
                        ty::BODY,
                        t.p.text,
                    );
                    if let Some(choices) = choices {
                        for (i, option) in choices.options.iter().enumerate() {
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
                            let enabled = !panel.pending.contains_key(&thread.id);
                            let shortcut = enabled
                                && !ui.ctx().text_edit_focused()
                                && !egui::Popup::is_any_open(ui.ctx())
                                && ui.input_mut(|input| {
                                    input.consume_key(egui::Modifiers::NONE, key)
                                });
                            let recommended = option.to_lowercase().contains("recommended");
                            let clicked = ui
                                .add_enabled_ui(enabled, |ui| {
                                    kit::button(
                                        if recommended {
                                            Kind::Primary
                                        } else {
                                            Kind::Secondary
                                        },
                                        option,
                                    )
                                    .show(ui)
                                })
                                .inner
                                .clicked();
                            if clicked || shortcut {
                                panel.drafts.entry(thread.id.clone()).or_default().text =
                                    option.clone();
                                panel.submit(dwarf, &thread.id, Some(message.id.clone()));
                            }
                        }
                    }
                    if let Some(url) = &message.url {
                        ui.hyperlink(url);
                    }
                    for path in &message.attachments {
                        picture(ui, panel, path, false);
                    }
                    if message.from == KARL {
                        let delivery = model.deliveries.get(&message.id);
                        let line = model
                            .delivery_lines
                            .get(&message.id)
                            .map(|s| s.replace("{dwarf}", name))
                            .unwrap_or_else(|| "Saved. Waiting to deliver.".into());
                        kit::text(ui, &line, ty::SMALL, t.p.text_secondary);
                        if delivery.is_some_and(|d| d.stage == Stage::Unverified)
                            && kit::button(Kind::Ghost, "Answer in Chat")
                                .show(ui)
                                .clicked()
                        {
                            panel.outbox.push(Command::Chat {
                                dwarf: dwarf.into(),
                                text: message.text.clone(),
                            });
                        }
                    }
                    if !dead && thread.waiting.as_deref() == Some(&message.id) {
                        if message.kind == "todo" {
                            ui.horizontal_wrapped(|ui| {
                                if kit::button(Kind::Primary, "Done").show(ui).clicked() {
                                    panel.drafts.entry(thread.id.clone()).or_default().text =
                                        "Done".into();
                                    panel.submit(dwarf, &thread.id, Some(message.id.clone()));
                                }
                                if let Some(command) = &message.action
                                    && message.action_type.as_deref() == Some("command")
                                    && kit::button(Kind::Secondary, "Run in terminal")
                                        .show(ui)
                                        .clicked()
                                {
                                    panel.outbox.push(Command::Run {
                                        dwarf: dwarf.into(),
                                        command: command.clone(),
                                    });
                                }
                            });
                        }
                    }
                }
                if thread.settled_in_chat {
                    kit::text(
                        ui,
                        "Settled in Chat",
                        ty::SMALL,
                        tokens::of(ui).p.text_secondary,
                    );
                    if kit::button(Kind::Ghost, "Open Chat").show(ui).clicked() {
                        panel.outbox.push(Command::Chat {
                            dwarf: dwarf.into(),
                            text: String::new(),
                        });
                    }
                }
            });
    } else {
        if let Some(d) = model.dwarf(dwarf) {
            if let Some(status) = d.statuses.last() {
                let response = kit::card_frame(ui.ctx())
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.style_mut().interaction.selectable_labels = false;
                        kit::caption(ui, "STATUS");
                        kit::text(ui, &status.text, ty::BODY, tokens::of(ui).p.text);
                        kit::text(
                            ui,
                            &format!(
                                "{}  {}",
                                model::age(now, status.at_ms),
                                if panel.statuses_open { "⌃" } else { "⌄" }
                            ),
                            ty::SMALL,
                            tokens::of(ui).p.text_tertiary,
                        );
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
                        .show_rows(ui, 48.0, d.statuses.len().saturating_sub(1), |ui, rows| {
                            for i in rows {
                                let s = &d.statuses[d.statuses.len() - 2 - i];
                                kit::text(ui, &s.text, ty::UI, tokens::of(ui).p.text_secondary);
                                kit::text(
                                    ui,
                                    &model::age(now, s.at_ms),
                                    ty::SMALL,
                                    tokens::of(ui).p.text_tertiary,
                                );
                            }
                        });
                }
            }
            ui.add_space(space::LG);
            let groups = [
                (&d.waiting, "Waiting on you".to_owned()),
                (&d.with, format!("With {name}")),
                (&d.finished, "Finished".to_owned()),
            ];
            let total = 3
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
                            let len = if g == 2 && !panel.finished_open {
                                0
                            } else {
                                ids.len()
                            };
                            if index == 0 {
                                ui.allocate_ui(egui::vec2(ui.available_width(), 52.0), |ui| {
                                    ui.add_space(space::MD);
                                    if g == 2 {
                                        if kit::button(
                                            Kind::Ghost,
                                            &format!(
                                                "{} Finished · {}",
                                                if panel.finished_open { "⌄" } else { "›" },
                                                ids.len()
                                            ),
                                        )
                                        .show(ui)
                                        .clicked()
                                        {
                                            panel.finished_open = !panel.finished_open;
                                        }
                                    } else {
                                        kit::section_header(
                                            ui,
                                            label,
                                            Some(&ids.len().to_string()),
                                            |_| {},
                                        );
                                    }
                                });
                                break;
                            }
                            if index <= len {
                                let thread = &model.threads[&ids[index - 1]];
                                let r = kit::row(
                                    ui,
                                    kit::Row {
                                        title: &thread.title,
                                        subtitle: Some(&thread.preview),
                                        selected: false,
                                        hovered: false,
                                        height: 52.0,
                                    },
                                    |ui| {
                                        kit::dot(
                                            ui,
                                            if g == 0 {
                                                Tone::Warning
                                            } else if g == 1 {
                                                Tone::Info
                                            } else {
                                                Tone::Success
                                            },
                                        );
                                    },
                                    |ui| {
                                        kit::text_line(
                                            ui,
                                            "›",
                                            ty::UI,
                                            tokens::of(ui).p.text_tertiary,
                                        );
                                        kit::text_line(
                                            ui,
                                            &model::age(now, thread.messages.last().unwrap().at_ms),
                                            ty::SMALL,
                                            tokens::of(ui).p.text_tertiary,
                                        );
                                    },
                                );
                                if r.clicked() {
                                    panel.thread = Some(thread.id.clone());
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
        let mut open = true;
        egui::Window::new(path.file_name().unwrap_or_default().to_string_lossy())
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

fn composer(
    ui: &mut egui::Ui,
    panel: &mut Panel,
    dwarf: &str,
    key: &str,
    parent: Option<String>,
    hint: &str,
) {
    let busy = panel.pending.contains_key(key);
    let t = tokens::of(ui);
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        let draft = panel.drafts.entry(key.into()).or_default();
        let response = ui.add(
            egui::TextEdit::multiline(&mut draft.text)
                .hint_text(hint)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .frame(egui::Frame::NONE),
        );
        let send_key = response.has_focus()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        panel.paste_target = response.has_focus().then(|| (response.id, key.to_owned()));
        let paste = !cfg!(target_os = "macos")
            && response.has_focus()
            && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
        if paste {
            panel.outbox.push(Command::Paste { key: key.into() });
        }
        let pictures = draft.pictures.clone();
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
            if kit::icon_button(icons::PLUS)
                .show(ui)
                .on_hover_text("Add picture")
                .clicked()
            {
                panel.outbox.push(Command::Pick { key: key.into() });
            }
            let draft = &panel.drafts[key];
            let enabled = !busy && (!draft.text.trim().is_empty() || !draft.pictures.is_empty());
            if ui
                .add_enabled_ui(enabled, |ui| kit::button(Kind::Primary, "Send").show(ui))
                .inner
                .clicked()
                || send_key
            {
                panel.submit(dwarf, key, parent);
            }
            if busy {
                kit::text(ui, "Saving…", ty::SMALL, t.p.text_secondary);
            }
        });
    });
}

fn picture(ui: &mut egui::Ui, panel: &mut Panel, path: &std::path::Path, removable: bool) -> bool {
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
        } else if panel.requested_images.insert(path.into()) {
            panel.outbox.push(Command::Load(path.into()));
        }
        ui.label(RichText::new(path.file_name().unwrap_or_default().to_string_lossy()).small());
        if let Some(error) = panel.image_errors.get(path) {
            ui.label(error);
        }
        if removable {
            remove = kit::button(Kind::Ghost, "Remove")
                .small()
                .show(ui)
                .clicked();
        }
    });
    remove
}
