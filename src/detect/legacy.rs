use super::PromptKind;
use crate::orca::AgentIdentity;

pub(crate) fn detect_legacy(lines: &[String], agent: Option<&AgentIdentity>) -> Option<PromptKind> {
    let rows: Vec<_> = lines.iter().map(|r| r.trim_end()).collect();
    let end = rows.iter().rposition(|r| !is_blank(r))? + 1;
    let tail: Vec<_> = rows[..end]
        .iter()
        .rev()
        .filter(|r| !is_blank(r))
        .take(TAIL_ROWS)
        .map(|r| r.to_lowercase())
        .collect();
    let start = if contains_any(&tail, MENU_HINTS) {
        0
    } else {
        end.saturating_sub(SCREEN_WINDOW)
    };
    let window = &rows[start..end];
    let from = window
        .iter()
        .rposition(|r| is_input_line(r, agent))
        .map_or(0, |i| i + 1);
    legacy_region(&window[from..])
}

pub(crate) fn parse_preview(text: &str) -> Option<PromptKind> {
    legacy_region(&text.lines().collect::<Vec<_>>())
}

/// Default detection window after trailing blanks are dropped; live menu footers extend it.
pub const SCREEN_WINDOW: usize = 30;

/// Non-blank rows at the bottom searched for a prompt that has no numbered menu.
const TAIL_ROWS: usize = 8;

/// Rows above a menu's first option searched for the question that makes it a permission.
const QUESTION_ROWS_ABOVE_MENU: usize = 12;

/// Most non-option rows (option descriptions, separators) allowed between two options.
const MAX_OPTION_GAP: usize = 4;

/// Lower-cased fragments that only appear in a permission or approval dialog.
const PERMISSION_MARKERS: &[&str] = &[
    // Claude Code tool permissions.
    "do you want to proceed?",
    "do you want to make this edit",
    "do you want to create",
    "do you want to allow",
    "do you want to overwrite",
    "tab to amend",
    // Claude Code plan approval.
    "would you like to proceed?",
    // Codex approvals.
    "would you like to run the following command",
    "would you like to make the following edits",
    "allow command?",
];

/// Lower-cased footer hints of a selection menu.
const CHOICE_HINTS: &[&str] = &[
    "enter to select",
    "↑/↓ to navigate",
    "space to select",
    "space to toggle",
];
const MULTI_SELECT_HINTS: &[&str] = &["space to select", "space to toggle"];

/// Lower-cased hints that make a numbered list a live menu even without a visible cursor.
const MENU_HINTS: &[&str] = &[
    "enter to select",
    "space to select",
    "space to toggle",
    "↑/↓ to navigate",
    "press enter to confirm",
    "enter to confirm",
    "esc to cancel",
    "esc to go back",
];

/// Lower-cased hints of a confirmation without a menu.
const CONFIRM_HINTS: &[&str] = &["press enter to confirm", "press enter to continue"];

/// Lower-cased endings of a yes/no question line (after trailing `:`, `?` and spaces).
const CONFIRM_SUFFIXES: &[&str] = &[
    "[y/n]",
    "(y/n)",
    "[yes/no]",
    "(yes/no)",
    "(yes/no/[fingerprint])",
];

/// Glyphs that mark the selected option of a menu.
const CURSORS: &[char] = &['❯', '›', '▶', '>'];

pub(crate) fn is_blank(line: &str) -> bool {
    line.chars().all(|c| c.is_whitespace())
}

/// Legacy input-line heuristic. Structured parsing handles unnumbered modal cursors
/// and the Codex notes editor separately, since they reuse these glyphs.
pub(crate) fn is_input_line(line: &str, agent: Option<&AgentIdentity>) -> bool {
    let glyphs: &[char] = match agent {
        Some(AgentIdentity::Claude) => &['❯'],
        Some(AgentIdentity::Codex) => &['›'],
        _ => &['❯', '›'],
    };
    line.trim_start().starts_with(glyphs) && parse_option(line).is_none()
}

/// One numbered menu row: `❯ 1. Yes`, `  2. No, and tell Claude …`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MenuOption<'a> {
    pub(crate) cursor: bool,
    pub(crate) number: u32,
    pub(crate) label: &'a str,
}

pub(crate) fn parse_option(line: &str) -> Option<MenuOption<'_>> {
    let mut rest = line.trim_start();
    let mut cursor = false;
    if let Some(stripped) = rest.strip_prefix(CURSORS) {
        cursor = true;
        rest = stripped.trim_start();
    }
    // Accept checkbox prefixes as well as checkboxes in the numbered label.
    rest = strip_checkbox(rest).unwrap_or(rest);
    let digits = rest.find(|c: char| !c.is_ascii_digit())?;
    if digits == 0 || digits > 2 {
        return None;
    }
    let number = rest[..digits].parse().ok()?;
    let after = rest[digits..].strip_prefix(['.', ')'])?;
    if !after.starts_with(char::is_whitespace) {
        return None;
    }
    // Codex puts an option's description on the same row, after a run of spaces.
    let label = after.trim().split("  ").next().unwrap_or("").trim();
    if label.is_empty() {
        return None;
    }
    Some(MenuOption {
        cursor,
        number,
        label,
    })
}

fn strip_checkbox(text: &str) -> Option<&str> {
    ["[ ]", "[x]", "[X]", "[✓]", "[✔]", "☐", "☑", "☒"]
        .iter()
        .find_map(|mark| text.strip_prefix(mark))
        .map(str::trim_start)
}

fn has_checkbox(line: &str) -> bool {
    let rest = line.trim_start().trim_start_matches(CURSORS).trim_start();
    strip_checkbox(rest).is_some()
        || parse_option(line).is_some_and(|o| strip_checkbox(o.label).is_some())
}

/// A numbered menu: options `1..n` in order, at most [`MAX_OPTION_GAP`] rows apart.
struct Menu {
    /// Row of option 1.
    first_row: usize,
    options: Vec<String>,
}

/// The last live menu in `rows`: anchored on the selected option, or on the last option when a
/// menu hint is shown.
fn find_menu(rows: &[&str], lower: &[String]) -> Option<Menu> {
    let parsed: Vec<Option<MenuOption>> = rows.iter().map(|l| parse_option(l)).collect();
    let anchor = parsed
        .iter()
        .rposition(|o| o.as_ref().is_some_and(|o| o.cursor))
        .or_else(|| {
            contains_any(lower, MENU_HINTS)
                .then(|| parsed.iter().rposition(Option::is_some))
                .flatten()
        })?;
    let number_at = |row: usize| parsed[row].as_ref().map(|o| o.number);

    // Walk back to option 1.
    let mut first_row = anchor;
    let mut number = number_at(anchor)?;
    while number > 1 {
        let lo = first_row.saturating_sub(MAX_OPTION_GAP + 1);
        first_row = (lo..first_row)
            .rev()
            .find(|&r| number_at(r) == Some(number - 1))?;
        number -= 1;
    }
    if number != 1 {
        return None;
    }

    // Collect forward while the numbering continues.
    let mut options = Vec::new();
    let mut row = first_row;
    let mut next = 1;
    loop {
        let label = parsed[row].as_ref()?.label;
        let rest = rows[row]
            .trim_start()
            .trim_start_matches(CURSORS)
            .trim_start();
        let label = if let Some(without_box) = strip_checkbox(rest) {
            format!("{} {label}", rest[..rest.len() - without_box.len()].trim())
        } else {
            label.to_string()
        };
        options.push(label);
        next += 1;
        let hi = (row + MAX_OPTION_GAP + 2).min(rows.len());
        match (row + 1..hi).find(|&r| number_at(r) == Some(next)) {
            Some(r) => row = r,
            None => break,
        }
    }
    (options.len() >= 2).then_some(Menu { first_row, options })
}

fn contains_any(lower: &[String], markers: &[&str]) -> bool {
    lower.iter().any(|l| markers.iter().any(|m| l.contains(m)))
}

/// A yes/no menu such as Claude's "1. Yes / 2. Yes, and don't ask again / 3. No".
fn is_approval_menu(options: &[String]) -> bool {
    let starts = |o: &String, word: &str| {
        let o = o.to_lowercase();
        o == word || o.starts_with(&format!("{word},")) || o.starts_with(&format!("{word} "))
    };
    options.first().is_some_and(|o| starts(o, "yes")) && options.iter().any(|o| starts(o, "no"))
}

fn ends_with_confirm(lower: &str) -> bool {
    let trimmed = lower.trim_end_matches(|c: char| c == ':' || c == '?' || c.is_whitespace());
    CONFIRM_SUFFIXES.iter().any(|s| trimmed.ends_with(s))
}

fn is_freeform(lower: &str) -> bool {
    let trimmed = lower.trim();
    trimmed.ends_with(':') && (trimmed.contains("password") || trimmed.contains("passphrase"))
}

/// Classifies the active region of a screen (or a preview).
fn legacy_region(rows: &[&str]) -> Option<PromptKind> {
    let lower: Vec<String> = rows.iter().map(|l| l.to_lowercase()).collect();
    if let Some(menu) = find_menu(rows, &lower) {
        let question =
            &lower[menu.first_row.saturating_sub(QUESTION_ROWS_ABOVE_MENU)..menu.first_row];
        let menu_rows = &lower[menu.first_row..];
        let approval = is_approval_menu(&menu.options) && !contains_any(menu_rows, CHOICE_HINTS);
        return Some(
            if contains_any(menu_rows, MULTI_SELECT_HINTS)
                || rows[menu.first_row..].iter().any(|l| has_checkbox(l))
            {
                PromptKind::MultiSelect {
                    options: menu.options,
                }
            } else if approval || contains_any(question, PERMISSION_MARKERS) {
                PromptKind::Permission {
                    options: menu.options,
                }
            } else {
                PromptKind::Choice {
                    options: menu.options,
                }
            },
        );
    }

    let mut tail: Vec<String> = lower
        .iter()
        .rev()
        .filter(|l| !is_blank(l))
        .take(TAIL_ROWS)
        .cloned()
        .collect();
    tail.reverse();
    if contains_any(&tail, PERMISSION_MARKERS) {
        return Some(PromptKind::Permission {
            options: Vec::new(),
        });
    }
    if contains_any(&tail, CHOICE_HINTS) {
        // An incomplete menu must not renumber a visible suffix (e.g. 4/5) as 1/2.
        // The UI keeps raw screen and key controls available when options are unknown.
        let options = Vec::new();
        return Some(if contains_any(&tail, MULTI_SELECT_HINTS) {
            PromptKind::MultiSelect { options }
        } else {
            PromptKind::Choice { options }
        });
    }
    let last_two = &tail[tail.len().saturating_sub(2)..];
    if last_two.iter().any(|l| ends_with_confirm(l)) || contains_any(&tail, CONFIRM_HINTS) {
        return Some(PromptKind::Confirm);
    }
    if tail.last().is_some_and(|l| is_freeform(l)) {
        return Some(PromptKind::FreeformQuestion);
    }
    None
}
