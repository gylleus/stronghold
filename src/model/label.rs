//! Display labels for farm nodes.

use crate::orca::{Task, Terminal, Worker};

/// Objective-derived labels longer than this are cut and end in `…`.
pub const MAX_LABEL_CHARS: usize = 40;

/// Drops leading status glyphs Claude and Codex put in terminal titles (`✳ `, `⠂ `, `· `).
pub fn strip_spinner(title: &str) -> &str {
    title
        .trim_start_matches(|c: char| {
            c.is_whitespace() || !(c.is_alphanumeric() || c.is_ascii_punctuation())
        })
        .trim_end()
}

/// First line of `text`, cut to [`MAX_LABEL_CHARS`] characters.
pub fn truncate_label(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() <= MAX_LABEL_CHARS {
        return line.to_string();
    }
    let cut: String = line.chars().take(MAX_LABEL_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Title without spinner, else branch name, else a neutral name.
pub fn terminal_label(terminal: &Terminal) -> String {
    let title = terminal.title.as_deref().map(strip_spinner);
    let text = title
        .and_then(display_label)
        .or(terminal.branch_name().and_then(display_label))
        .unwrap_or("Dwarf");
    text.trim().to_string()
}

/// The task's display name or title, else the worktree's chosen name, else the terminal's
/// label, else the dispatch id.
pub fn worker_label(
    task: Option<&Task>,
    worktree_name: Option<&str>,
    terminal: Option<&Terminal>,
    worker: &Worker,
) -> String {
    let task_text = task.and_then(|t| {
        t.display_name
            .as_deref()
            .or(t.task_title.as_deref())
            .filter(|s| !s.trim().is_empty())
    });
    match (task_text.or(worktree_name), terminal) {
        (Some(text), _) => text.trim().to_string(),
        (None, Some(t)) => terminal_label(t),
        (None, None) => worker
            .task_id
            .as_deref()
            .unwrap_or(&worker.dispatch_id)
            .trim()
            .to_string(),
    }
}

/// A report's offline name: worktree display name, branch, task title, then a neutral name.
pub fn report_label(worktree: Option<&str>, branch: Option<&str>, task: Option<&str>) -> String {
    [worktree, branch, task]
        .into_iter()
        .flatten()
        .find_map(display_label)
        .unwrap_or("Dwarf")
        .to_owned()
}

/// Handles remain routing identities, never display names.
pub fn display_label(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty() && !text.starts_with("term_") && !text.starts_with("term:")).then_some(text)
}
