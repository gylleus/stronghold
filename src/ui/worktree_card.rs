//! Orca's worktree card beside a dwarf's session details.

use eframe::egui::{RichText, Ui};

use super::kit;
use super::tokens::{self, Tone, space, ty};
use crate::orca::spawn::Worktree;

/// Orca's board column for a worktree nobody has moved, so not worth showing.
const DEFAULT_STATUS: &str = "in-progress";

/// The details pane gets a card captioned "From Orca"; the tooltip only the lines that say
/// something, and nothing for a bare card.
pub fn show(ui: &mut Ui, card: &Worktree, compact: bool) {
    if compact {
        if !is_blank(card) {
            lines(ui, card, true);
        }
        return;
    }
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::SM;
        kit::caption(ui, "From Orca");
        if comment(card).is_none() {
            let t = tokens::of(ui);
            kit::text(
                ui,
                "No checkpoint comment yet",
                ty::SMALL,
                t.p.text_tertiary,
            );
        }
        lines(ui, card, false);
    });
}

fn lines(ui: &mut Ui, card: &Worktree, compact: bool) {
    let t = tokens::of(ui);
    if let Some(comment) = comment(card) {
        let text = if compact {
            super::clan_view::preview_line(comment).unwrap_or_default()
        } else {
            comment.to_owned()
        };
        kit::text(ui, &text, ty::LABEL, t.p.text);
    }
    if let Some(status) = board_status(card) {
        ui.horizontal(|ui| {
            kit::pill(ui, Tone::Info, false, &format!("Board: {status}"));
        });
    }
    if let Some(number) = card.linked_pr_number() {
        let mut label = format!("PR #{number}");
        if let Some(state) = card.linked_pr_state() {
            label.push_str(&format!(" · {state}"));
        }
        link(ui, &label, card.linked_pr_url().as_deref());
    }
    if let Some(issue) = card.linear_issue() {
        let label = if issue.title.is_empty() {
            issue.identifier
        } else {
            format!("{} · {}", issue.identifier, issue.title)
        };
        let label = if compact {
            super::clan_view::preview_line(&label).unwrap_or_default()
        } else {
            label
        };
        link(ui, &label, Some(&issue.url));
    }
}

fn comment(card: &Worktree) -> Option<&str> {
    card.comment.as_deref().filter(|s| !s.trim().is_empty())
}

fn board_status(card: &Worktree) -> Option<&str> {
    card.workspace_status
        .as_deref()
        .filter(|s| !s.is_empty() && *s != DEFAULT_STATUS)
}

/// Nothing beyond Orca's defaults: no comment, status, PR or Linear issue.
fn is_blank(card: &Worktree) -> bool {
    comment(card).is_none()
        && board_status(card).is_none()
        && card.linked_pr_number().is_none()
        && card.linear_issue().is_none()
}

fn link(ui: &mut Ui, label: &str, url: Option<&str>) {
    let t = tokens::of(ui);
    if let Some(url) = url.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
        let text = RichText::new(label).font(ty::UI.resolve(ui.ctx()));
        ui.hyperlink_to(text, url);
    } else {
        kit::text(ui, label, ty::UI, t.p.text_secondary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(comment: &str, status: &str) -> Worktree {
        Worktree {
            comment: Some(comment.into()),
            workspace_status: Some(status.into()),
            is_unread: true,
            ..Default::default()
        }
    }

    #[test]
    fn default_status_and_unread_alone_are_blank() {
        assert!(is_blank(&card("  ", "in-progress")));
        assert_eq!(board_status(&card("", "in-progress")), None);
    }

    #[test]
    fn a_comment_or_a_moved_status_is_shown() {
        assert!(!is_blank(&card("PR #201 gates green", "in-progress")));
        let moved = card("", "in-review");
        assert!(!is_blank(&moved));
        assert_eq!(board_status(&moved), Some("in-review"));
    }

    #[test]
    fn a_linked_pr_is_shown() {
        let mut pr = card("", "in-progress");
        pr.linked_pr = Some(serde_json::json!({"number": 901, "state": "open"}));
        assert!(!is_blank(&pr));
    }
}
