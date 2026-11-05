use super::*;
use crate::prompt::{
    Answer, AnswerOutcome, Answerability, InputMode, Kind, OptionRole, PendingPrompt, PromptTarget,
    Refusal, TranscriptRef,
};

pub(super) struct Card<'a> {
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
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let top = ui.cursor().top();
            view_only_notice(ui, prompt);
            egui::ScrollArea::vertical()
                .id_salt(("prompt_card", handle, prompt_key))
                .stick_to_bottom(view_only)
                .max_height((max_height - (ui.cursor().top() - top)).max(60.0))
                .show(ui, |ui| {
                    subject(ui, prompt);
                    if view_only {
                        return;
                    }
                    if prompt.input_mode != InputMode::Menu {
                        ui.weak(
                            "A text editor is already open in the terminal. Continue in Screen.",
                        );
                    } else {
                        answer = options(ui, prompt, handle, state, enabled);
                    }
                });
            ui.horizontal_wrapped(|ui| {
                if can_cancel(prompt)
                    && ui
                        .add_enabled(enabled, egui::Button::new("Cancel"))
                        .clicked()
                {
                    answer = Some(Answer::Cancel);
                }
                if ui.button("Open Screen").clicked() {
                    state.show_screen = true;
                    state.show_scrollback = false;
                }
            });
            let stuck = waiting
                && state.answers.get(handle).is_some_and(|status| {
                    status.outcome.complete() && now_ms - status.at_ms >= 3_000
                });
            if stuck {
                ui.weak("The same prompt is still showing. Check Screen before trying again.");
            }
            if waiting {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
            }
            if target.is_none() && prompt.supported() {
                ui.weak("Waiting for Stronghold to reconnect to this dwarf before answering.");
            }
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

fn view_only_notice(ui: &mut egui::Ui, prompt: &PendingPrompt) {
    if let Answerability::ViewOnly(reason) = &prompt.answerability {
        ui.label(match prompt.kind {
                Kind::Auth | Kind::Password => "This dwarf needs you to sign in. Continue on the Screen tab.",
                Kind::Error => "This dwarf hit an error. Check the Screen tab to continue.",
                _ => "This dwarf is waiting for an answer. Stronghold can't confirm what it's asking, so answer it on the Screen tab.",
            }).on_hover_text(reason);
        if prompt.agent == Some(crate::orca::AgentIdentity::Claude)
            && !matches!(prompt.kind, Kind::Auth | Kind::Password | Kind::Error)
            && crate::detect::detect_prompt(&prompt.rows, prompt.agent.as_ref()).is_some()
        {
            ui.small("If the prompt hook isn't active, run stronghold install-hook and restart this session.");
        }
    }
}

fn can_cancel(prompt: &PendingPrompt) -> bool {
    prompt.supported() && prompt.input_mode == InputMode::Menu && prompt.can_cancel
}

fn subject(ui: &mut egui::Ui, prompt: &PendingPrompt) {
    if let (Some(current), Some(total)) = (prompt.progress.current, prompt.progress.total)
        && total > 1
    {
        ui.weak(format!("Question {current} of {total}"));
    }
    if prompt.progress.review {
        ui.strong("Review your answers");
    }
    if let Some(question) = &prompt.question {
        ui.add(egui::Label::new(egui::RichText::new(question).strong()).wrap());
    }
    if let Some(plan) = &prompt.plan {
        crate::ui::chat::markdown_with_base(ui, plan, &|_| false, None);
    }
    if let Some(path) = &prompt.plan_path {
        ui.weak(path);
    }
    if let Some(permission) = &prompt.permission {
        for row in &permission.rows {
            monospace(ui, row);
        }
    }
    if !prompt.rows.is_empty() {
        egui::Frame::new()
            .inner_margin(8.0)
            .fill(ui.visuals().faint_bg_color)
            .show(ui, |ui| {
                for row in &prompt.rows {
                    monospace(ui, row);
                }
            });
    }
}

fn options(
    ui: &mut egui::Ui,
    prompt: &PendingPrompt,
    handle: &str,
    state: &mut InputPanelState,
    enabled: bool,
) -> Option<Answer> {
    if prompt.kind == Kind::Queued {
        return ui
            .add_enabled(enabled, egui::Button::new("Open queued question"))
            .clicked()
            .then_some(Answer::OpenQueued);
    }
    let mut answer = None;
    for option in &prompt.options {
        ui.push_id(option.id, |ui| {
            let enabled =
                enabled && (option.key.is_some() || (prompt.choose_with_cursor && option.id <= 9));
            let text_key = (handle.to_owned(), prompt.fingerprint.0.clone(), option.id);
            match option.role {
                OptionRole::FreeText => {
                    ui.label(&option.label);
                    let text = state.prompt_text.entry(text_key).or_default();
                    answer = text_option(ui, prompt, option.id, text, enabled, "Send answer")
                        .or(answer.take());
                }
                OptionRole::Answer if prompt.kind == Kind::MultiSelect => {
                    let mut checked = option.selected;
                    let changed = ui
                        .scope(|ui| {
                            let widgets = &mut ui.visuals_mut().widgets;
                            for visuals in [
                                &mut widgets.inactive,
                                &mut widgets.hovered,
                                &mut widgets.active,
                                &mut widgets.noninteractive,
                            ] {
                                visuals.corner_radius = egui::CornerRadius::same(2);
                            }
                            ui.add_enabled(
                                enabled,
                                egui::Checkbox::new(&mut checked, &option.label),
                            )
                            .changed()
                        })
                        .inner;
                    if changed {
                        let options = prompt
                            .options
                            .iter()
                            .filter(|o| o.role == OptionRole::Answer)
                            .filter(|o| {
                                if o.id == option.id {
                                    checked
                                } else {
                                    o.selected
                                }
                            })
                            .map(|o| o.id)
                            .collect();
                        answer = Some(Answer::SetSelection {
                            options,
                            advance: false,
                        });
                    }
                }
                _ => {
                    if ui
                        .add_enabled(enabled, egui::Button::new(&option.label).wrap())
                        .clicked()
                    {
                        answer = Some(if option.role == OptionRole::Chat {
                            Answer::ChatAboutThis
                        } else {
                            Answer::Choose(option.id)
                        });
                    }
                    if prompt.agent == Some(crate::orca::AgentIdentity::Codex)
                        && prompt.kind == Kind::Question
                        && prompt.progress.current.is_some()
                        && option.role == OptionRole::Answer
                    {
                        ui.collapsing("Add a note", |ui| {
                            let text = state.prompt_text.entry(text_key).or_default();
                            answer =
                                text_option(ui, prompt, option.id, text, enabled, "Send with note")
                                    .or(answer.take());
                        });
                    }
                }
            }
            if !option.description.is_empty() {
                ui.add(egui::Label::new(&option.description).wrap());
            }
            if let Some(preview) = &option.preview {
                monospace(ui, preview);
            }
            ui.add_space(4.0);
        });
    }
    if prompt.kind == Kind::MultiSelect
        && ui
            .add_enabled(enabled, egui::Button::new("Submit selections"))
            .clicked()
    {
        answer = Some(Answer::SetSelection {
            options: prompt
                .options
                .iter()
                .filter(|o| o.selected && o.role == OptionRole::Answer)
                .map(|o| o.id)
                .collect(),
            advance: true,
        });
    }
    answer
}

fn text_option(
    ui: &mut egui::Ui,
    prompt: &PendingPrompt,
    option: u32,
    text: &mut String,
    enabled: bool,
    label: &str,
) -> Option<Answer> {
    ui.add_enabled(
        enabled,
        egui::TextEdit::singleline(text)
            .hint_text("Your answer")
            .desired_width(f32::INFINITY),
    );
    if !ui
        .add_enabled(enabled && !text.trim().is_empty(), egui::Button::new(label))
        .clicked()
    {
        return None;
    }
    Some(if prompt.agent == Some(crate::orca::AgentIdentity::Codex) {
        Answer::WithNote {
            option,
            text: text.clone(),
        }
    } else {
        Answer::Text {
            option,
            text: text.clone(),
        }
    })
}

fn monospace(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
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
}
