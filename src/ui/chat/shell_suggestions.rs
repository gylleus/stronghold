//! Conservative extraction: code spans, complete code blocks and standalone bang lines.
//! Prose without clear command boundaries is left alone.

use eframe::egui::{self, Margin, Ui};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use super::ChatAction;
use crate::agent_input::bang_command;
use crate::ui::icons;
use crate::ui::kit::{self, Kind};
use crate::ui::tokens::{self, Tone, radius, space, ty};

pub(super) fn commands(text: &str) -> Vec<String> {
    let mut commands = Vec::new();
    let mut code = None::<String>;
    let mut paragraph = None::<String>;
    let mut in_link = false;
    let mut add = |text: &str| {
        if let Ok(Some(command)) = bang_command(text)
            && !command.ends_with('\\')
            && !commands.iter().any(|s| s == command)
        {
            commands.push(command.to_owned());
        }
    };
    for event in Parser::new(text) {
        match event {
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                in_link = true;
                paragraph = None;
            }
            Event::Html(_) | Event::InlineHtml(_) => paragraph = None,
            Event::End(TagEnd::Link | TagEnd::Image) => in_link = false,
            Event::Start(Tag::CodeBlock(_)) => code = Some(String::new()),
            Event::End(TagEnd::CodeBlock) => {
                if let Some(text) = code.take() {
                    // Multiple bang lines are separate commands. Mixed scripts are ambiguous.
                    let lines: Vec<_> = text.lines().filter(|s| !s.trim().is_empty()).collect();
                    if lines.iter().all(|s| {
                        matches!(bang_command(s), Ok(Some(_))) && !s.trim_end().ends_with('\\')
                    }) {
                        for line in lines {
                            add(line);
                        }
                    }
                }
            }
            Event::Start(Tag::Paragraph) => paragraph = Some(String::new()),
            Event::End(TagEnd::Paragraph) => {
                if let Some(text) = paragraph.take().filter(|s| !s.contains('\n')) {
                    add(&text);
                }
            }
            Event::Code(text) if !in_link => {
                if !text.contains('\n') {
                    add(&text);
                }
                // Don't mistake a larger paragraph containing code for another command.
                paragraph = None;
            }
            Event::Text(text) if !in_link => {
                if let Some(code) = &mut code {
                    code.push_str(&text);
                } else if let Some(paragraph) = &mut paragraph {
                    paragraph.push_str(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(paragraph) = &mut paragraph {
                    paragraph.push('\n');
                }
            }
            _ => {}
        }
    }
    commands
}

pub(super) fn show(ui: &mut Ui, text: &str, actions: &mut Vec<ChatAction>) {
    for (index, command) in commands(text).into_iter().enumerate() {
        ui.push_id(("shell_suggestion", index), |ui| {
            let t = tokens::of(ui);
            ui.add_space(space::SM);
            egui::Frame::new()
                .fill(t.tone_bg(Tone::Accent))
                .corner_radius(radius::MD)
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = space::SM;
                    kit::text(ui, &format!("! {command}"), ty::MONO, t.p.text);
                    if ui
                        .add(
                            kit::button(Kind::Secondary, "Review command…")
                                .icon(icons::TERMINAL_WINDOW)
                                .small(),
                        )
                        .on_hover_text("Review this agent suggestion before running it")
                        .clicked()
                    {
                        actions.push(ChatAction::ReviewCommand(command.clone()));
                    }
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_delimited_suggestions_and_preserves_shell_punctuation() {
        assert_eq!(
            commands("Run `! gh auth login`, then `!printf '%s' 'å!'`."),
            ["gh auth login", "printf '%s' 'å!'"]
        );
        assert_eq!(
            commands("```sh\n! pwd\n!git status\n```\n\n! pwd"),
            ["pwd", "git status"]
        );
        assert_eq!(
            commands("- `! cargo test`\n\n> ! git diff"),
            ["cargo test", "git diff"]
        );
    }

    #[test]
    fn leaves_ambiguous_or_noncommand_text_inert() {
        for text in [
            "Wow!",
            "run ! gh auth login",
            "`!`",
            "![image](https://example.com)",
            "[`! rm file`](https://example.com)",
            "```sh\n! echo \\\nhello\n```",
            "! command\nmore prose",
            "`!pwd\u{1b}`",
        ] {
            assert!(commands(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn card_is_highlighted_and_click_only_requests_review() {
        let mut actions = Vec::new();
        crate::ui::test_util::click_label("Review command…", |ui| {
            show(ui, "Run `! gh auth login`", &mut actions)
        });
        assert_eq!(actions, [ChatAction::ReviewCommand("gh auth login".into())]);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            show(ui, "`! pwd`", &mut Vec::new())
        });
        output.textures_delta.clear();
        assert!(crate::ui::test_util::text_center(&output, "! pwd").is_some());
        let tint = tokens::Tokens::new(tokens::Direction::Forge, true).tone_bg(Tone::Accent);
        assert!(
            crate::ui::test_util::shapes(&output)
                .into_iter()
                .any(|s| matches!(s, egui::Shape::Rect(r) if r.fill == tint)),
            "the card is tinted"
        );
    }
}
