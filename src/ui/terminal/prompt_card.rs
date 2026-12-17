use super::*;
use crate::prompt::{
    Answer, AnswerOutcome, Answerability, InputMode, Kind, OptionRole, PendingPrompt, PromptOption,
    PromptTarget, Refusal, TranscriptRef,
};
use crate::ui::tokens::{Weight, mix};

pub(super) struct Card<'a> {
    /// The dwarf's name, for "<name> is asking".
    pub name: &'a str,
    pub prompt: &'a PendingPrompt,
    pub terminal: Option<&'a Terminal>,
    pub transcript: Option<&'a TranscriptRef>,
    pub screen: Option<&'a ScreenUpdate>,
    pub state: &'a mut InputPanelState,
    pub blocked: Option<&'a str>,
    pub max_height: f32,
    pub now_ms: i64,
    pub requests: &'a mut Vec<ActionRequest>,
}

pub(super) fn outcome_text(outcome: &AnswerOutcome) -> String {
    match &outcome.refusal {
        Some(Refusal::DeliveryUnknown) => {
            "Delivery unknown; check Screen. Nothing will be retried automatically.".into()
        }
        Some(_) if outcome.sent > 0 => format!(
            "{} of {} steps were sent. Check Screen before continuing.",
            outcome.sent, outcome.total
        ),
        Some(Refusal::Changed | Refusal::NoPrompt | Refusal::StateChanged | Refusal::Identity) => {
            "The prompt changed. Nothing was sent.".into()
        }
        Some(reason) => format!(
            "Nothing was sent: {}.",
            match reason {
                Refusal::Read(_) | Refusal::ScreenUnavailable => "the screen could not be verified",
                Refusal::Unsupported => "answer this prompt on the Screen tab",
                Refusal::InvalidAnswer => "this answer is not supported",
                Refusal::EffectNotObserved => "the expected change was not observed",
                Refusal::SendRejected => "the terminal rejected the input",
                _ => "the prompt could not be verified",
            }
        ),
        None => "Sent, waiting for the agent…".into(),
    }
}

pub(super) fn selection_observed(status: &AnswerStatus, prompt: &PendingPrompt) -> bool {
    let Answer::SetSelection {
        options,
        advance: false,
    } = &status.answer
    else {
        return false;
    };
    status.outcome.complete()
        && prompt
            .options
            .iter()
            .filter(|o| o.role == OptionRole::Answer)
            .all(|o| o.selected == options.contains(&o.id))
}

fn waiting_for_read(
    status: Option<&AnswerStatus>,
    prompt: &PendingPrompt,
    screen: Option<&ScreenUpdate>,
) -> bool {
    match status {
        Some(
            status @ AnswerStatus {
                outcome,
                fingerprint,
                at_ms,
                active: true,
                ..
            },
        ) if *fingerprint == prompt.fingerprint => {
            if screen.is_none_or(|s| s.error.is_some() || s.read_at_ms <= *at_ms) {
                return true;
            }
            if outcome.refusal.is_some() {
                return outcome.sent > 0 || outcome.refusal == Some(Refusal::DeliveryUnknown);
            }
            !selection_observed(status, prompt)
        }
        _ => false,
    }
}

pub(super) fn show(ui: &mut egui::Ui, card: Card<'_>) {
    let Card {
        name,
        prompt,
        terminal,
        transcript,
        screen,
        state,
        blocked,
        max_height,
        now_ms,
        requests,
    } = card;
    let target = terminal.and_then(PromptTarget::from_terminal);
    let handle = terminal.map_or("", |t| t.handle.as_str());
    let waiting = state
        .pending
        .values()
        .any(|p| p.handle == handle && p.kind == InputKind::Answer)
        || waiting_for_read(state.answers.get(handle), prompt, screen);
    let enabled = blocked.is_none()
        && target.is_some()
        && !waiting
        && prompt.supported()
        && prompt.input_mode == InputMode::Menu;
    let mut answer = None;
    let view_only = !prompt.supported();
    let prompt_key = (!view_only).then_some(&prompt.fingerprint.0);
    ui.push_id(("prompt_card_controls", handle, prompt_key), |ui| {
        card_frame(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::MD;
            let top = ui.cursor().top();
            head(ui, name, prompt);
            view_only_notice(ui, prompt);
            egui::ScrollArea::vertical()
                .id_salt(("prompt_card", handle, prompt_key))
                .stick_to_bottom(view_only)
                .max_height((max_height - (ui.cursor().top() - top)).max(60.0))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = space::SM;
                    subject(ui, prompt);
                    if view_only {
                        return;
                    }
                    if prompt.input_mode != InputMode::Menu {
                        notice(
                            ui,
                            icons::INFO,
                            Tone::Neutral,
                            "A text editor is already open in the terminal. Continue in Screen.",
                        );
                    } else {
                        answer = options(ui, prompt, handle, state, enabled);
                    }
                });
            let stuck = waiting
                && state.answers.get(handle).is_some_and(|status| {
                    status.outcome.complete() && now_ms - status.at_ms >= 3_000
                });
            if stuck {
                notice(
                    ui,
                    icons::WARNING,
                    Tone::Warning,
                    "The same prompt is still showing. Check Screen before trying again.",
                );
            }
            if waiting {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
            }
            if target.is_none() && prompt.supported() {
                notice(
                    ui,
                    icons::PLUG,
                    Tone::Neutral,
                    "Waiting for Stronghold to reconnect to this dwarf before answering.",
                );
            }
            answer = actions(ui, prompt, handle, state, enabled).or(answer.take());
        });
    });
    if let (Some(answer), Some(target)) = (answer, target) {
        requests.push(ActionRequest {
            action: Action::AnswerPrompt {
                target,
                fingerprint: prompt.fingerprint.clone(),
                transcript: transcript.cloned(),
                answer,
            },
            kind: InputKind::Answer,
        });
    }
}

/// A kit card with a warning-tinted border.
fn card_frame(ui: &egui::Ui) -> egui::Frame {
    let t = tokens::of(ui);
    let border = mix(t.p.border, t.p.warning, if t.dark { 0.35 } else { 0.45 });
    kit::card_frame(ui.ctx()).stroke(egui::Stroke::new(1.0, border))
}

fn head(ui: &mut egui::Ui, name: &str, prompt: &PendingPrompt) {
    let t = tokens::of(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        kit::icon_text(ui, icons::QUESTION, 17.0, t.tone(Tone::Warning));
        kit::text_line(
            ui,
            &format!("{name} is asking"),
            ty::LABEL,
            t.tone_text(Tone::Warning),
        );
        if let (Some(current), Some(total)) = (prompt.progress.current, prompt.progress.total)
            && total > 1
        {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                kit::text_line(
                    ui,
                    &format!("Question {current} of {total}"),
                    ty::SMALL,
                    t.p.text_tertiary,
                );
            });
        }
    });
}

fn view_only_notice(ui: &mut egui::Ui, prompt: &PendingPrompt) {
    let Answerability::ViewOnly(reason) = &prompt.answerability else {
        return;
    };
    let (glyph, tone, text) = match prompt.kind {
        Kind::Auth | Kind::Password => (
            icons::KEY,
            Tone::Warning,
            "This dwarf needs you to sign in. Continue on the Screen tab.",
        ),
        Kind::Error => (
            icons::WARNING_CIRCLE,
            Tone::Danger,
            "This dwarf hit an error. Check the Screen tab to continue.",
        ),
        _ => (
            icons::INFO,
            Tone::Neutral,
            "This dwarf is waiting for an answer. Stronghold can't confirm what it's asking, so answer it on the Screen tab.",
        ),
    };
    notice(ui, glyph, tone, text).on_hover_text(reason);
    if prompt.agent == Some(crate::orca::AgentIdentity::Claude)
        && !matches!(prompt.kind, Kind::Auth | Kind::Password | Kind::Error)
        && crate::detect::detect_prompt(&prompt.rows, prompt.agent.as_ref()).is_some()
    {
        let t = tokens::of(ui);
        kit::text(
            ui,
            "If the prompt hook isn't active, run stronghold install-hook and restart this session.",
            ty::SMALL,
            t.p.text_tertiary,
        );
    }
}

/// Whether the terminal can be driven to `option`: by its digit, or by the cursor.
fn reachable(prompt: &PendingPrompt, option: &PromptOption) -> bool {
    option.key.is_some() || (prompt.choose_with_cursor && option.id <= 9)
}

fn subject(ui: &mut egui::Ui, prompt: &PendingPrompt) {
    let t = tokens::of(ui);
    let strong = ty::BODY.weight(Weight::Semibold);
    if prompt.progress.review {
        kit::text(ui, "Review your answers", strong, t.p.text);
    }
    if let Some(question) = &prompt.question {
        let text = egui::RichText::new(question)
            .font(strong.resolve(ui.ctx()))
            .color(t.p.text);
        crate::ui::file_links::label(ui, text, true);
    }
    if let Some(plan) = &prompt.plan {
        ui.scope(|ui| {
            // Markdown wraps rows at the control height; here a row is one line of text.
            ui.spacing_mut().interact_size.y = ty::UI.line_height.unwrap_or_default();
            crate::ui::chat::markdown_with_base(ui, plan, &|_| false, None);
        });
    }
    if let Some(path) = &prompt.plan_path {
        kit::text(ui, path, ty::SMALL, t.p.text_tertiary);
    }
    if let Some(permission) = prompt.permission.as_ref().filter(|p| !p.rows.is_empty()) {
        well(ui, &permission.rows);
    }
    if !prompt.rows.is_empty() {
        well(ui, &prompt.rows);
    }
}

/// Verbatim terminal rows in a sunken box, paths clickable.
fn well(ui: &mut egui::Ui, rows: &[String]) {
    sunken_frame(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for row in rows {
            crate::ui::file_links::text(ui, row, true);
        }
    });
}

/// The answer rows. A click on a row answers at once (or toggles a multi-select row); "Chat
/// about this" and the submit actions live in the action row.
fn options(
    ui: &mut egui::Ui,
    prompt: &PendingPrompt,
    handle: &str,
    state: &mut InputPanelState,
    enabled: bool,
) -> Option<Answer> {
    if prompt.kind == Kind::Queued {
        return None;
    }
    let multi = prompt.kind == Kind::MultiSelect;
    let mut answer = None;
    for option in prompt.options.iter().filter(|o| o.role != OptionRole::Chat) {
        ui.push_id(option.id, |ui| {
            let enabled = enabled && reachable(prompt, option);
            let text_key = (handle.to_owned(), prompt.fingerprint.0.clone(), option.id);
            if option.role == OptionRole::FreeText {
                let text = state.prompt_text.entry(text_key).or_default();
                if free_text_row(ui, option, text, enabled) && !text.trim().is_empty() {
                    answer = Some(text_answer(prompt, option.id, text));
                }
                return;
            }
            let chip = if multi {
                Chip::Check(option.selected)
            } else {
                Chip::Number
            };
            if option_row(ui, option, chip, enabled).clicked() {
                answer = Some(if multi {
                    Answer::SetSelection {
                        options: prompt
                            .options
                            .iter()
                            .filter(|o| o.role == OptionRole::Answer)
                            .filter(|o| (o.id == option.id) != o.selected)
                            .map(|o| o.id)
                            .collect(),
                        advance: false,
                    }
                } else {
                    Answer::Choose(option.id)
                });
            }
            if prompt.agent == Some(crate::orca::AgentIdentity::Codex)
                && prompt.kind == Kind::Question
                && prompt.progress.current.is_some()
                && option.role == OptionRole::Answer
            {
                let text = state.prompt_text.entry(text_key).or_default();
                answer = note(ui, prompt, option.id, text, enabled).or(answer.take());
            }
        });
    }
    answer
}

/// What leads an option row.
#[derive(Clone, Copy)]
enum Chip {
    /// The option's number.
    Number,
    /// A multi-select checkbox, checked or not.
    Check(bool),
}

/// An answer row: chip, title, description and preview. Its labels are unselectable, so a click
/// anywhere but a path link answers or toggles it.
fn option_row(
    ui: &mut egui::Ui,
    option: &PromptOption,
    chip: Chip,
    enabled: bool,
) -> egui::Response {
    let t = tokens::of(ui);
    // Faded rather than disabled while it can't answer, so path links still open.
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    ui.scope(|ui| {
        if !enabled {
            ui.multiply_opacity(ui.visuals().disabled_alpha());
        }
        let bg = ui.painter().add(egui::Shape::Noop);
        let row = ui
            .scope_builder(egui::UiBuilder::new().sense(sense), |ui| {
                ui.style_mut().interaction.selectable_labels = false;
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: CHIP_COLUMN as i8,
                        right: 12,
                        top: 8,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 0.0;
                        kit::text(ui, &option.label, ty::LABEL, t.p.text);
                        if !option.description.is_empty() {
                            linked_text(ui, &option.description, ty::SMALL, t.p.text_secondary);
                        }
                        if let Some(preview) = &option.preview {
                            ui.add_space(space::XS);
                            linked_text(ui, preview, ty::MONO_SMALL, t.p.text_secondary);
                        }
                    });
            })
            .response;
        let checked = matches!(chip, Chip::Check(true));
        let hovered = enabled && row.contains_pointer();
        let (fill, stroke) = if checked {
            (t.tone_bg(Tone::Accent), mix(t.p.border, t.p.accent, 0.7))
        } else if hovered {
            (t.p.hover, t.p.border_strong)
        } else {
            (t.p.raised, t.p.border)
        };
        let rect = row.rect;
        ui.painter().set(
            bg,
            egui::epaint::RectShape::new(
                rect,
                radius::MD,
                fill,
                egui::Stroke::new(1.0, stroke),
                egui::StrokeKind::Inside,
            ),
        );
        paint_chip(
            ui,
            egui::pos2(rect.left() + CHIP_COLUMN / 2.0, rect.center().y),
            chip,
            option,
        );
        if row.has_focus() {
            kit::focus_ring(ui, rect, radius::MD);
        }
        row
    })
    .inner
}

/// Width of the chip column on the left of every option.
const CHIP_COLUMN: f32 = 44.0;

fn paint_chip(ui: &egui::Ui, center: egui::Pos2, chip: Chip, option: &PromptOption) {
    let t = tokens::of(ui);
    let painter = ui.painter();
    match chip {
        Chip::Number => {
            let r = egui::Rect::from_center_size(center, egui::Vec2::splat(20.0));
            painter.rect(
                r,
                radius::SM,
                t.p.raised,
                egui::Stroke::new(1.0, t.p.border_strong),
                egui::StrokeKind::Inside,
            );
            let n = kit::galley(
                ui,
                &option.id.to_string(),
                ty::SMALL.weight(Weight::Semibold),
                t.p.text_secondary,
            );
            painter.galley(r.center() - n.size() / 2.0, n, t.p.text);
        }
        Chip::Check(on) => {
            let r = egui::Rect::from_center_size(center, egui::Vec2::splat(16.0));
            if on {
                painter.rect_filled(r, radius::XS, t.p.accent);
                kit::paint_icon(painter, r.center(), icons::CHECK, 12.0, t.p.on_accent);
            } else {
                painter.rect(
                    r,
                    radius::XS,
                    t.p.raised,
                    egui::Stroke::new(1.0, t.p.border_strong),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}

/// Wrapped, unselectable text whose file paths still open on click.
fn linked_text(ui: &mut egui::Ui, text: &str, font: tokens::Font, color: egui::Color32) {
    let job = kit::job(ui.ctx(), text, font, color, ui.available_width());
    let galley = ui.painter().layout_job(job);
    let response = ui.add(egui::Label::new(galley.clone()).selectable(false));
    crate::ui::file_links::overlay(ui, &galley, response.rect.min, response.id);
}

/// The free-text option: chip and title, a field, the description. Not boxed like the other
/// rows: the field is its own frame. Returns whether Enter was pressed in the field.
fn free_text_row(
    ui: &mut egui::Ui,
    option: &PromptOption,
    text: &mut String,
    enabled: bool,
) -> bool {
    let t = tokens::of(ui);
    let id = ui.make_persistent_id("answer");
    let mut submitted = false;
    let block = egui::Frame::new()
        .inner_margin(egui::Margin {
            left: CHIP_COLUMN as i8,
            top: space::XS as i8,
            ..Default::default()
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::XS;
            let title = kit::text(ui, &option.label, ty::LABEL, t.p.text).rect;
            let field = ui.add_enabled(enabled, kit::field(text, "Your answer").id(id));
            submitted = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !option.description.is_empty() {
                linked_text(ui, &option.description, ty::SMALL, t.p.text_tertiary);
            }
            title
        });
    let center = egui::pos2(
        block.response.rect.left() + CHIP_COLUMN / 2.0,
        block.inner.center().y,
    );
    paint_chip(ui, center, Chip::Number, option);
    submitted
}

/// Codex's per-option note: a toggle, then a field and "Send with note".
fn note(
    ui: &mut egui::Ui,
    prompt: &PendingPrompt,
    option: u32,
    text: &mut String,
    enabled: bool,
) -> Option<Answer> {
    let open_id = ui.make_persistent_id("note_open");
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let mut answer = None;
    ui.horizontal(|ui| {
        ui.add_space(CHIP_COLUMN - space::MD);
        let toggle = kit::button(kit::Kind::Ghost, "Add a note")
            .icon(if open {
                icons::CARET_DOWN
            } else {
                icons::CARET_RIGHT
            })
            .small();
        if toggle.show(ui).clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(open_id, open));
        }
    });
    if open {
        ui.horizontal(|ui| {
            ui.add_space(CHIP_COLUMN);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::XS;
                ui.add_enabled(enabled, kit::field(text, "Your answer"));
                let send = kit::button(kit::Kind::Secondary, "Send with note").small();
                if ui
                    .add_enabled(enabled && !text.trim().is_empty(), send)
                    .clicked()
                {
                    answer = Some(text_answer(prompt, option, text));
                }
            });
        });
    }
    answer
}

/// Codex takes free text as a note on the option; Claude as the option's text.
fn text_answer(prompt: &PendingPrompt, option: u32, text: &str) -> Answer {
    if prompt.agent == Some(crate::orca::AgentIdentity::Codex) {
        Answer::WithNote {
            option,
            text: text.to_owned(),
        }
    } else {
        Answer::Text {
            option,
            text: text.to_owned(),
        }
    }
}

/// What the action row's buttons asked for.
#[derive(Default)]
struct Clicked {
    answer: Option<Answer>,
    open_screen: bool,
}

/// The card's actions, bottom-left: one primary (submit, queued, free-text send, or Open
/// Screen when there is nothing to answer here), then Chat about this; Cancel and Open Screen
/// on the right.
fn actions(
    ui: &mut egui::Ui,
    prompt: &PendingPrompt,
    handle: &str,
    state: &mut InputPanelState,
    enabled: bool,
) -> Option<Answer> {
    let answerable = prompt.supported() && prompt.input_mode == InputMode::Menu;
    let multi = answerable && prompt.kind == Kind::MultiSelect;
    let queued = answerable && prompt.kind == Kind::Queued;
    let listed = |role| {
        prompt
            .options
            .iter()
            .filter(move |o| answerable && !queued && o.role == role)
    };
    // The free-text option to send: the first with text, else the first.
    let text_of = |o: &PromptOption| {
        state
            .prompt_text
            .get(&(handle.to_owned(), prompt.fingerprint.0.clone(), o.id))
            .map_or("", String::as_str)
    };
    let free_texts: Vec<_> = listed(OptionRole::FreeText)
        .map(|o| (o, text_of(o)))
        .collect();
    let free = free_texts
        .iter()
        .find(|(_, text)| !text.trim().is_empty())
        .or(free_texts.first())
        .copied();
    let chat = listed(OptionRole::Chat).next();
    let mut clicked = Clicked::default();
    split_row(
        ui,
        &mut clicked,
        |ui, clicked| {
            if multi
                && ui
                    .add_enabled(
                        enabled,
                        kit::button(kit::Kind::Primary, "Submit selections"),
                    )
                    .clicked()
            {
                clicked.answer = Some(Answer::SetSelection {
                    options: prompt
                        .options
                        .iter()
                        .filter(|o| o.selected && o.role == OptionRole::Answer)
                        .map(|o| o.id)
                        .collect(),
                    advance: true,
                });
            }
            if queued
                && ui
                    .add_enabled(
                        enabled,
                        kit::button(kit::Kind::Primary, "Open queued question"),
                    )
                    .clicked()
            {
                clicked.answer = Some(Answer::OpenQueued);
            }
            if let Some((option, text)) = free {
                let can = enabled && reachable(prompt, option) && !text.trim().is_empty();
                let button = if multi {
                    kit::button(kit::Kind::Secondary, "Send answer")
                } else {
                    kit::button(kit::Kind::Primary, "Send answer").kbd("↵")
                };
                if ui
                    .add_enabled(can, button)
                    .on_disabled_hover_text(if enabled {
                        "Type an answer first."
                    } else {
                        "Answering is paused; see the note above."
                    })
                    .clicked()
                {
                    clicked.answer = Some(text_answer(prompt, option.id, text));
                }
            }
            if !answerable {
                clicked.open_screen |= kit::button(kit::Kind::Primary, "Open Screen")
                    .icon(icons::TERMINAL_WINDOW)
                    .show(ui)
                    .clicked();
            }
            if let Some(chat) = chat {
                let mut response = ui.add_enabled(
                    enabled && reachable(prompt, chat),
                    kit::button(kit::Kind::Secondary, &chat.label).icon(icons::CHAT),
                );
                if !chat.description.is_empty() {
                    response = response.on_hover_text(&chat.description);
                }
                if response.clicked() {
                    clicked.answer = Some(Answer::ChatAboutThis);
                }
            }
        },
        |ui, clicked| {
            if answerable
                && prompt.can_cancel
                && ui
                    .add_enabled(enabled, kit::button(kit::Kind::Ghost, "Cancel").small())
                    .clicked()
            {
                clicked.answer = Some(Answer::Cancel);
            }
            if answerable {
                clicked.open_screen |= kit::button(kit::Kind::Ghost, "Open Screen")
                    .small()
                    .show(ui)
                    .clicked();
            }
        },
    );
    if clicked.open_screen {
        if let Some(panel) = state.messages.as_mut() {
            panel.set_active(false);
        }
        state.show_screen = true;
        state.show_scrollback = false;
    }
    clicked.answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::AgentIdentity;
    use crate::prompt::TextSource;
    use crate::ui::test_util::{click_label, text_center};

    fn fixture(name: &str) -> (PendingPrompt, ScreenUpdate) {
        let path = format!(
            "{}/tests/fixtures/prompts/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let rows: Vec<String> = serde_json::from_value(value["tail"].clone()).unwrap();
        let sources: Vec<crate::prompt::ExpectedPrompt> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/prompts/structured-sources.json"
        ))
        .unwrap();
        let agent = if name.starts_with("codex") {
            AgentIdentity::Codex
        } else {
            AgentIdentity::Claude
        };
        let prompt = sources
            .iter()
            .find_map(|source| crate::prompt::verify(&rows, Some(&agent), source).ok())
            .or_else(|| crate::prompt::resolve(&rows, Some(&agent), &[]))
            .unwrap();
        let screen = ScreenUpdate {
            pending_prompt: Some(Box::new(prompt.clone())),
            handle: "t1".into(),
            lines: rows,
            status: Some(TerminalStatus::Running),
            read_at_ms: 10,
            error: None,
        };
        (prompt, screen)
    }

    fn terminal() -> Terminal {
        Terminal {
            handle: "t1".into(),
            agent_identity: Some(AgentIdentity::Claude),
            incarnation_id: Some("incarnation".into()),
            connected: true,
            writable: true,
            ..Default::default()
        }
    }

    #[test]
    fn escape_from_the_hold_during_a_prompt_produces_only_the_selection_command() {
        let (prompt, screen) = fixture("claude-second");
        let terminal = terminal();
        let ctx = egui::Context::default();
        let mut state = InputPanelState::default();
        let mut requests = vec![];
        crate::ui::keys::focus_hold(&ctx);
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                assert_eq!(
                    crate::ui::keys::take_commands(ui.ctx()),
                    vec![crate::ui::keys::KeyCommand::Escape]
                );
                show(
                    ui,
                    Card {
                        name: "Dwarf",
                        prompt: &prompt,
                        terminal: Some(&terminal),
                        transcript: None,
                        screen: Some(&screen),
                        state: &mut state,
                        blocked: None,
                        max_height: 700.0,
                        now_ms: 0,
                        requests: &mut requests,
                    },
                );
            },
        );
        output.textures_delta.clear();
        assert!(requests.is_empty());
    }

    #[test]
    fn releasing_a_click_on_a_replacement_prompt_sends_nothing() {
        for label in ["Amber (warm)", "Cancel"] {
            let (mut prompt, screen) = fixture("claude-second");
            let terminal = terminal();
            let ctx = egui::Context::default();
            let mut state = InputPanelState::default();
            let mut render = |prompt: &PendingPrompt, events| {
                let mut requests = vec![];
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        show(
                            ui,
                            Card {
                                name: "Dwarf",
                                prompt,
                                terminal: Some(&terminal),
                                transcript: None,
                                screen: Some(&screen),
                                state: &mut state,
                                blocked: None,
                                max_height: 700.0,
                                now_ms: 10,
                                requests: &mut requests,
                            },
                        )
                    },
                );
                output.textures_delta.clear();
                (output, requests)
            };
            for _ in 0..3 {
                render(&prompt, vec![]);
            }
            let pos = text_center(&render(&prompt, vec![]).0, label).unwrap();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            render(&prompt, vec![egui::Event::PointerMoved(pos)]);
            assert!(render(&prompt, vec![button(true)]).1.is_empty());
            prompt.fingerprint.0.push_str("replacement");
            prompt.options[0].label = "Destroy files".into();
            assert!(
                render(&prompt, vec![button(false)]).1.is_empty(),
                "{label} answered the replacement prompt"
            );
        }
    }

    #[test]
    fn view_only_copy_is_plain_and_hook_advice_is_conditional_and_claude_only() {
        for (agent, kind, expected, hook_hint) in [
            (
                AgentIdentity::Claude,
                Kind::Question,
                "This dwarf is waiting for an answer. Stronghold can't confirm what it's asking, so answer it on the Screen tab.",
                true,
            ),
            (
                AgentIdentity::Codex,
                Kind::Question,
                "This dwarf is waiting for an answer. Stronghold can't confirm what it's asking, so answer it on the Screen tab.",
                false,
            ),
            (
                AgentIdentity::Claude,
                Kind::Auth,
                "This dwarf needs you to sign in. Continue on the Screen tab.",
                false,
            ),
            (
                AgentIdentity::Codex,
                Kind::Error,
                "This dwarf hit an error. Check the Screen tab to continue.",
                false,
            ),
        ] {
            let (mut prompt, screen) = fixture("claude-second");
            prompt.source = TextSource::ScreenOnly;
            prompt.answerability = Answerability::ViewOnly("Unverified controls".into());
            prompt.agent = Some(agent);
            prompt.kind = kind;
            prompt.question = None;
            prompt.options.clear();
            prompt.rows = screen.lines;
            let ctx = egui::Context::default();
            let mut state = InputPanelState::default();
            let terminal = terminal();
            for _ in 0..3 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    show(
                        ui,
                        Card {
                            name: "Dwarf",
                            prompt: &prompt,
                            terminal: Some(&terminal),
                            transcript: None,
                            screen: None,
                            state: &mut state,
                            blocked: None,
                            max_height: 400.0,
                            now_ms: 0,
                            requests: &mut vec![],
                        },
                    )
                });
                output.textures_delta.clear();
                assert!(text_center(&output, expected).is_some());
                assert!(text_center(&output, "Unverified controls").is_none());
                assert_eq!(text_center(&output, "If the prompt hook isn't active, run stronghold install-hook and restart this session.").is_some(), hook_hint);
                assert!(text_center(&output, "Question 1 of 1").is_none());
            }
        }
    }

    #[test]
    fn view_only_starts_at_live_rows_and_follows_updates_until_scrolled_up() {
        let (mut prompt, _) = fixture("claude-second");
        prompt.source = TextSource::ScreenOnly;
        prompt.answerability = Answerability::ViewOnly("No matching structured source".into());
        prompt.options.clear();
        prompt.question = None;
        prompt.rows = (0..40).map(|i| format!("Native row {i}")).collect();
        let terminal = terminal();
        let ctx = egui::Context::default();
        let mut state = InputPanelState::default();
        let mut frame = 0;
        let mut render = |prompt: &PendingPrompt, events| {
            frame += 1;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, 600.0),
                    )),
                    time: Some(frame as f64 / 10.0),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show(
                        ui,
                        Card {
                            name: "Dwarf",
                            prompt,
                            terminal: Some(&terminal),
                            transcript: None,
                            screen: None,
                            state: &mut state,
                            blocked: None,
                            max_height: 160.0,
                            now_ms: 10,
                            requests: &mut vec![],
                        },
                    )
                },
            );
            output.textures_delta.clear();
            output
        };
        fn visible(output: &egui::FullOutput, label: &str) -> bool {
            output.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => shape
                    .clip_rect
                    .contains(text.pos + text.galley.rect.center().to_vec2()),
                _ => false,
            })
        }
        for _ in 0..4 {
            render(&prompt, vec![]);
        }
        let output = render(&prompt, vec![]);
        assert!(
            visible(&output, "Native row 39"),
            "live bottom row must be visible"
        );
        assert!(!visible(&output, "Native row 0"));
        assert!(text_center(&output, "This dwarf is waiting for an answer. Stronghold can't confirm what it's asking, so answer it on the Screen tab.").is_some());
        assert!(text_center(&output, "No matching structured source").is_none());
        prompt.rows.push("New live row".into());
        prompt.fingerprint.0.push('x');
        for _ in 0..4 {
            render(&prompt, vec![]);
        }
        let output = render(&prompt, vec![]);
        assert!(visible(&output, "New live row"));
        let pos = text_center(&output, "New live row").unwrap();
        render(
            &prompt,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 400.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                },
            ],
        );
        for _ in 0..8 {
            render(&prompt, vec![]);
        }
        assert!(!visible(&render(&prompt, vec![]), "New live row"));
        prompt.rows.push("Newest live row".into());
        prompt.fingerprint.0.push('y');
        for _ in 0..4 {
            render(&prompt, vec![]);
        }
        assert!(
            !visible(&render(&prompt, vec![]), "Newest live row"),
            "updates must preserve the user's scroll position"
        );
    }

    #[test]
    fn option_click_is_a_guarded_answer_with_the_exact_card_token() {
        let (prompt, screen) = fixture("claude-second");
        assert!(prompt.supported());
        let terminal = terminal();
        let reference = TranscriptRef {
            path: "session.jsonl".into(),
        };
        let mut state = InputPanelState::default();
        let requests = click_label(&prompt.options[0].label, |ui| {
            let mut requests = vec![];
            show(
                ui,
                Card {
                    name: "Dwarf",
                    prompt: &prompt,
                    terminal: Some(&terminal),
                    transcript: Some(&reference),
                    screen: Some(&screen),
                    state: &mut state,
                    blocked: None,
                    max_height: 700.0,
                    now_ms: 10,
                    requests: &mut requests,
                },
            );
            requests
        });
        assert_eq!(
            requests,
            vec![ActionRequest {
                kind: InputKind::Answer,
                action: Action::AnswerPrompt {
                    target: PromptTarget::from_terminal(&terminal).unwrap(),
                    fingerprint: prompt.fingerprint.clone(),
                    transcript: Some(reference),
                    answer: Answer::Choose(prompt.options[0].id)
                }
            }]
        );
    }

    #[test]
    fn pending_answer_disables_a_second_click() {
        let (prompt, screen) = fixture("claude-second");
        let terminal = terminal();
        let mut state = InputPanelState::default();
        let request = ActionRequest {
            kind: InputKind::Answer,
            action: Action::AnswerPrompt {
                target: PromptTarget::from_terminal(&terminal).unwrap(),
                fingerprint: prompt.fingerprint.clone(),
                transcript: None,
                answer: Answer::Choose(1),
            },
        };
        state.submitted(1, &request);
        let requests = click_label(&prompt.options[0].label, |ui| {
            let mut requests = vec![];
            show(
                ui,
                Card {
                    name: "Dwarf",
                    prompt: &prompt,
                    terminal: Some(&terminal),
                    transcript: None,
                    screen: Some(&screen),
                    state: &mut state,
                    blocked: None,
                    max_height: 700.0,
                    now_ms: 10,
                    requests: &mut requests,
                },
            );
            requests
        });
        assert!(requests.is_empty());
    }

    #[test]
    fn opening_orca_does_not_release_the_answer_guard_or_erase_feedback() {
        for refusal in [None, Some(Refusal::DeliveryUnknown)] {
            let (prompt, mut screen) = fixture("claude-second");
            let terminal = terminal();
            let mut state = InputPanelState::default();
            let request = ActionRequest {
                kind: InputKind::Answer,
                action: Action::AnswerPrompt {
                    target: PromptTarget::from_terminal(&terminal).unwrap(),
                    fingerprint: prompt.fingerprint.clone(),
                    transcript: None,
                    answer: Answer::Choose(1),
                },
            };
            state.submitted(1, &request);
            state.on_result(
                &ActionResult {
                    id: 1,
                    action: request.action,
                    outcome: Ok(()),
                    note: None,
                    prompt_outcome: Some(AnswerOutcome {
                        sent: 1,
                        total: 1,
                        refusal: refusal.clone(),
                    }),
                },
                20,
            );
            let open = ActionRequest::open("t1");
            state.submitted(2, &open);
            state.on_result(
                &ActionResult {
                    id: 2,
                    action: open.action,
                    outcome: Ok(()),
                    note: None,
                    prompt_outcome: None,
                },
                21,
            );
            screen.read_at_ms = 30;
            assert!(waiting_for_read(
                state.answers.get("t1"),
                &prompt,
                Some(&screen)
            ));
            screen.pending_prompt = None;
            assert_eq!(state.observe_prompt(&screen), refusal.is_none());
            assert!(!waiting_for_read(
                state.answers.get("t1"),
                &prompt,
                Some(&screen)
            ));
            assert!(state.answer_status("t1", 20 + OK_STATUS_MS - 1).is_some());
            assert!(state.answer_status("t1", 20 + OK_STATUS_MS).is_none());
        }
    }

    #[test]
    fn an_answer_does_not_swallow_an_earlier_action_error() {
        let (prompt, _) = fixture("claude-second");
        let mut state = InputPanelState::default();
        let open = ActionRequest::open("t1");
        state.submitted(1, &open);
        let answer = ActionRequest {
            kind: InputKind::Answer,
            action: Action::AnswerPrompt {
                target: PromptTarget::from_terminal(&terminal()).unwrap(),
                fingerprint: prompt.fingerprint,
                transcript: None,
                answer: Answer::Choose(1),
            },
        };
        state.submitted(2, &answer);
        state.on_result(
            &ActionResult {
                id: 1,
                action: open.action,
                outcome: Err("Orca unavailable".into()),
                note: None,
                prompt_outcome: None,
            },
            20,
        );
        assert!(matches!(state.status("t1"), Some(InputStatus::Err { .. })));
        state.on_result(
            &ActionResult {
                id: 2,
                action: answer.action,
                outcome: Err("unknown".into()),
                note: None,
                prompt_outcome: Some(AnswerOutcome {
                    sent: 0,
                    total: 1,
                    refusal: Some(Refusal::DeliveryUnknown),
                }),
            },
            21,
        );
        let ctx = egui::Context::default();
        let mut render = || {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                input_area(
                    ui,
                    "t1",
                    &mut state,
                    InputPolicy {
                        blocked: None,
                        composer_blocked: None,
                        raw_keys: true,
                        prompt_live: true,
                    },
                    22,
                    &mut vec![],
                );
            })
        };
        render().textures_delta.clear();
        let mut output = render();
        output.textures_delta.clear();
        assert!(
            text_center(
                &output,
                "Delivery unknown; check Screen. Nothing will be retried automatically."
            )
            .is_some()
        );
        assert!(text_center(&output, "open in Orca failed: Orca unavailable").is_some());
    }

    #[test]
    fn multi_select_submit_text_and_queue_use_semantic_answers() {
        for (name, label, expected) in [
            (
                "claude-multi",
                "Search",
                Answer::SetSelection {
                    options: vec![1],
                    advance: false,
                },
            ),
            (
                "claude-multi",
                "Submit selections",
                Answer::SetSelection {
                    options: vec![],
                    advance: true,
                },
            ),
            (
                "claude-second",
                "Send answer",
                Answer::Text {
                    option: 3,
                    text: "Custom".into(),
                },
            ),
            (
                "codex-progress",
                "Send answer",
                Answer::WithNote {
                    option: 3,
                    text: "Custom".into(),
                },
            ),
            (
                "codex-async-isolated",
                "Open queued question",
                Answer::OpenQueued,
            ),
        ] {
            let (prompt, screen) = fixture(name);
            let terminal = terminal();
            let mut state = InputPanelState::default();
            state.prompt_text.insert(
                ("t1".into(), prompt.fingerprint.0.clone(), 3),
                "Custom".into(),
            );
            let requests = click_label(label, |ui| {
                let mut requests = vec![];
                show(
                    ui,
                    Card {
                        name: "Dwarf",
                        prompt: &prompt,
                        terminal: Some(&terminal),
                        transcript: None,
                        screen: Some(&screen),
                        state: &mut state,
                        blocked: None,
                        max_height: 700.0,
                        now_ms: 10,
                        requests: &mut requests,
                    },
                );
                requests
            });
            assert_eq!(
                requests,
                vec![ActionRequest {
                    kind: InputKind::Answer,
                    action: Action::AnswerPrompt {
                        target: PromptTarget::from_terminal(&terminal).unwrap(),
                        fingerprint: prompt.fingerprint.clone(),
                        transcript: None,
                        answer: expected
                    }
                }],
                "{name}"
            );
        }
    }

    #[test]
    fn question_precedes_options_and_screen_only_has_no_answer_controls() {
        let (mut prompt, screen) = fixture("claude-second");
        let terminal = terminal();
        let mut state = InputPanelState::default();
        let ctx = egui::Context::default();
        let mut render = |prompt: &PendingPrompt| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    show(
                        ui,
                        Card {
                            name: "Dwarf",
                            prompt,
                            terminal: Some(&terminal),
                            transcript: None,
                            screen: Some(&screen),
                            state: &mut state,
                            blocked: None,
                            max_height: 700.0,
                            now_ms: 10,
                            requests: &mut vec![],
                        },
                    );
                },
            );
            output.textures_delta.clear();
            output
        };
        render(&prompt);
        let output = render(&prompt);
        let question = text_center(&output, prompt.question.as_ref().unwrap()).unwrap();
        let option = text_center(&output, &prompt.options[0].label).unwrap();
        assert!(question.y < option.y);
        prompt.source = TextSource::ScreenOnly;
        prompt.answerability = Answerability::ViewOnly("Unknown native layout".into());
        prompt.question = None;
        prompt.options.clear();
        prompt.rows = vec!["verbatim native row".into()];
        let output = render(&prompt);
        assert!(text_center(&output, "verbatim native row").is_some());
        assert!(text_center(&output, "Open Screen").is_some());
        for label in ["Cancel", "Send answer", "Submit selections", "Blue (cool)"] {
            assert!(text_center(&output, label).is_none());
        }
    }

    #[test]
    fn accepted_write_waits_for_a_new_screen_and_does_not_clear_attention_early() {
        let (prompt, mut screen) = fixture("claude-second");
        let mut state = InputPanelState::default();
        state.answers.insert(
            "t1".into(),
            AnswerStatus {
                outcome: AnswerOutcome {
                    sent: 1,
                    total: 1,
                    refusal: None,
                },
                fingerprint: prompt.fingerprint.clone(),
                answer: Answer::Choose(1),
                at_ms: 20,
                active: true,
            },
        );
        assert!(waiting_for_read(
            state.answers.get("t1"),
            &prompt,
            Some(&screen)
        ));
        assert!(!state.observe_prompt(&screen));
        screen.read_at_ms = 30;
        assert!(!state.observe_prompt(&screen));
        assert!(waiting_for_read(
            state.answers.get("t1"),
            &prompt,
            Some(&screen)
        ));
        screen.pending_prompt = None;
        assert!(state.observe_prompt(&screen));
        assert!(!state.answers.get("t1").unwrap().active);
    }

    #[test]
    fn zero_write_refusal_keeps_attention_and_has_plain_feedback() {
        let (prompt, mut screen) = fixture("claude-second");
        let outcome = AnswerOutcome {
            sent: 0,
            total: 1,
            refusal: Some(Refusal::Changed),
        };
        let mut state = InputPanelState::default();
        state.answers.insert(
            "t1".into(),
            AnswerStatus {
                outcome: outcome.clone(),
                fingerprint: prompt.fingerprint,
                answer: Answer::Choose(1),
                at_ms: 0,
                active: true,
            },
        );
        screen.pending_prompt = None;
        assert!(!state.observe_prompt(&screen));
        assert_eq!(
            outcome_text(&outcome),
            "The prompt changed. Nothing was sent."
        );
        assert!(
            outcome_text(&AnswerOutcome {
                sent: 2,
                total: 3,
                refusal: Some(Refusal::Changed)
            })
            .starts_with("2 of 3 steps were sent")
        );
        assert!(
            outcome_text(&AnswerOutcome {
                sent: 0,
                total: 1,
                refusal: Some(Refusal::DeliveryUnknown)
            })
            .starts_with("Delivery unknown; check Screen")
        );
    }

    #[test]
    fn every_outcome_releases_its_status_after_a_new_prompt_read() {
        for refusal in [
            Refusal::Changed,
            Refusal::DeliveryUnknown,
            Refusal::StateChanged,
        ] {
            for sent in [0, 2] {
                let (prompt, mut screen) = fixture("claude-second");
                let mut state = InputPanelState::default();
                state.answers.insert(
                    "t1".into(),
                    AnswerStatus {
                        outcome: AnswerOutcome {
                            sent,
                            total: 3,
                            refusal: Some(refusal.clone()),
                        },
                        fingerprint: prompt.fingerprint.clone(),
                        answer: Answer::Choose(1),
                        at_ms: 0,
                        active: true,
                    },
                );
                screen.pending_prompt = None;
                assert!(!state.observe_prompt(&screen));
                assert!(!state.answers.get("t1").unwrap().active);
                screen.pending_prompt = Some(Box::new(prompt.clone()));
                assert!(!waiting_for_read(
                    state.answers.get("t1"),
                    &prompt,
                    Some(&screen)
                ));
            }
        }
    }

    #[test]
    fn checkbox_receipt_uses_screen_state_even_when_token_is_unchanged() {
        let (mut prompt, mut screen) = fixture("claude-multi");
        assert_eq!(prompt.kind, Kind::MultiSelect);
        let option = prompt
            .options
            .iter()
            .find(|o| o.role == OptionRole::Answer)
            .unwrap()
            .id;
        let status = AnswerStatus {
            outcome: AnswerOutcome {
                sent: 1,
                total: 1,
                refusal: None,
            },
            fingerprint: prompt.fingerprint.clone(),
            answer: Answer::SetSelection {
                options: vec![option],
                advance: false,
            },
            at_ms: 20,
            active: true,
        };
        screen.read_at_ms = 30;
        for o in &mut prompt.options {
            o.selected = false;
        }
        assert!(waiting_for_read(Some(&status), &prompt, Some(&screen)));
        prompt
            .options
            .iter_mut()
            .find(|o| o.id == option)
            .unwrap()
            .selected = true;
        assert!(!waiting_for_read(Some(&status), &prompt, Some(&screen)));
        let mut state = InputPanelState::default();
        state.answers.insert("t1".into(), status);
        screen.pending_prompt = Some(Box::new(prompt));
        assert!(
            !state.observe_prompt(&screen),
            "a checkbox does not resolve attention"
        );
        assert!(!state.answers["t1"].active);
        assert!(state.answer_status("t1", 20 + OK_STATUS_MS).is_none());
    }

    /// One frame of the card and the composer for `prompt`, as the pane draws them.
    fn card_and_composer(
        ctx: &egui::Context,
        state: &mut InputPanelState,
        prompt: &PendingPrompt,
        screen: &ScreenUpdate,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Vec<ActionRequest>) {
        let terminal = terminal();
        let mut requests = vec![];
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                show(
                    ui,
                    Card {
                        name: "Dwarf",
                        prompt,
                        terminal: Some(&terminal),
                        transcript: None,
                        screen: Some(screen),
                        state: &mut *state,
                        blocked: None,
                        max_height: 700.0,
                        now_ms: 10,
                        requests: &mut requests,
                    },
                );
                input_area(
                    ui,
                    "t1",
                    &mut *state,
                    InputPolicy {
                        composer_blocked: Some("Answer the prompt above."),
                        prompt_live: true,
                        ..Default::default()
                    },
                    10,
                    &mut requests,
                );
            },
        );
        output.textures_delta.clear();
        (output, requests)
    }

    fn enter() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn enter_in_the_answer_field_sends_it_and_never_reaches_the_composer() {
        for replaced in [false, true] {
            let (mut prompt, screen) = fixture("claude-second");
            let ctx = egui::Context::default();
            let mut state = InputPanelState::default();
            *state.draft_mut("t1") = "draft".into();
            for _ in 0..3 {
                card_and_composer(&ctx, &mut state, &prompt, &screen, vec![]);
            }
            let (output, _) = card_and_composer(&ctx, &mut state, &prompt, &screen, vec![]);
            let at = text_center(&output, "Your answer").unwrap();
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            card_and_composer(
                &ctx,
                &mut state,
                &prompt,
                &screen,
                vec![egui::Event::PointerMoved(at), press(true)],
            );
            card_and_composer(&ctx, &mut state, &prompt, &screen, vec![press(false)]);
            let typed = vec![egui::Event::Text("Teal".into())];
            assert!(
                card_and_composer(&ctx, &mut state, &prompt, &screen, typed)
                    .1
                    .is_empty()
            );
            if replaced {
                prompt.fingerprint.0.push_str("replacement");
            }
            let (_, requests) =
                card_and_composer(&ctx, &mut state, &prompt, &screen, vec![enter()]);
            let answers: Vec<_> = requests
                .iter()
                .map(|r| match &r.action {
                    Action::AnswerPrompt { answer, .. } => answer.clone(),
                    other => panic!("only answers: {other:?}"),
                })
                .collect();
            if replaced {
                assert!(answers.is_empty(), "the replacement prompt got {answers:?}");
            } else {
                assert_eq!(
                    answers,
                    vec![Answer::Text {
                        option: 3,
                        text: "Teal".into()
                    }]
                );
            }
            assert_eq!(state.draft("t1"), "draft");
        }
    }

    #[test]
    fn a_click_anywhere_on_an_option_row_answers_but_a_path_link_does_not() {
        let (mut prompt, screen) = fixture("claude-second");
        prompt.options[1].description = "/tmp/stronghold-prompt-card/plan.md".into();
        let terminal = terminal();
        for (label, expected) in [
            (
                prompt.options[0].description.clone(),
                vec![Answer::Choose(prompt.options[0].id)],
            ),
            (prompt.options[1].description.clone(), vec![]),
            ("Chat about this".to_owned(), vec![Answer::ChatAboutThis]),
        ] {
            let mut state = InputPanelState::default();
            let requests = click_label(&label, |ui| {
                let mut requests = vec![];
                show(
                    ui,
                    Card {
                        name: "Dwarf",
                        prompt: &prompt,
                        terminal: Some(&terminal),
                        transcript: None,
                        screen: Some(&screen),
                        state: &mut state,
                        blocked: None,
                        max_height: 700.0,
                        now_ms: 10,
                        requests: &mut requests,
                    },
                );
                requests
            });
            let answers: Vec<_> = requests
                .into_iter()
                .filter_map(|r| match r.action {
                    Action::AnswerPrompt { answer, .. } => Some(answer),
                    _ => None,
                })
                .collect();
            assert_eq!(answers, expected, "{label}");
        }
    }
}
