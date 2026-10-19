//! Orca's worktree card beside a dwarf's session details.

use eframe::egui::{self, RichText, Ui};

use crate::orca::spawn::Worktree;

pub fn show(ui: &mut Ui, card: &Worktree, compact: bool) {
    if let Some(comment) = card.comment.as_deref().filter(|s| !s.trim().is_empty()) {
        let text = if compact {
            super::clan_view::preview_line(comment).unwrap_or_default()
        } else {
            comment.to_owned()
        };
        ui.add(egui::Label::new(RichText::new(text).strong()).wrap());
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(status) = &card.workspace_status {
            ui.label(format!("Board: {status}"));
        }
        if card.is_unread {
            ui.label(RichText::new("● Unread").color(ui.visuals().warn_fg_color));
        }
    });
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

fn link(ui: &mut Ui, label: &str, url: Option<&str>) {
    if let Some(url) = url.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
        ui.hyperlink_to(label, url);
    } else {
        ui.label(label);
    }
}
