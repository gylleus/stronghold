//! Orca's worktree card beside a dwarf's session details.

use eframe::egui::{self, RichText, Ui};

use crate::orca::spawn::Worktree;

/// Orca's board column for a worktree nobody has moved, so not worth showing.
const DEFAULT_STATUS: &str = "in-progress";

/// The details pane gets a teal "From Orca" frame; the tooltip only the lines that say
/// something, and nothing for a bare card.
pub fn show(ui: &mut Ui, card: &Worktree, compact: bool) {
    if compact {
        if !is_blank(card) {
            lines(ui, card, true);
        }
        return;
    }
    let teal = super::widgets::orca_color(ui.visuals().dark_mode);
    egui::Frame::group(ui.style())
        .fill(teal.gamma_multiply(0.10))
        .stroke(egui::Stroke::new(1.0, teal.gamma_multiply(0.6)))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("FROM ORCA").small().strong().color(teal));
            if comment(card).is_none() {
                ui.label(RichText::new("No checkpoint comment yet").italics().weak());
            }
            lines(ui, card, false);
        });
}

fn lines(ui: &mut Ui, card: &Worktree, compact: bool) {
    let teal = super::widgets::orca_color(ui.visuals().dark_mode);
    if let Some(comment) = comment(card) {
        let text = if compact {
            super::clan_view::preview_line(comment).unwrap_or_default()
        } else {
            comment.to_owned()
        };
        let color = ui.visuals().strong_text_color();
        ui.add(egui::Label::new(RichText::new(text).strong().color(color)).wrap());
    }
    if let Some(status) = board_status(card) {
        ui.horizontal(|ui| {
            super::widgets::state_pill(ui, teal, &format!("Board: {status}"));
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
    if let Some(url) = url.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
        ui.hyperlink_to(label, url);
    } else {
        ui.label(label);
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
