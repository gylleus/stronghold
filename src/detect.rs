//! NeedsInput detection: recognizes permission prompts, choice menus and confirmations on an
//! agent's rendered screen ([`detect_prompt`]) or, more loosely, in a terminal preview
//! ([`detect_in_preview`]).
//!
//! Only the bottom of the screen counts: the active prompt is always drawn there, and anything
//! above the agent's input line (Claude's `❯`, Codex's `›`) is transcript, where old prompts and
//! quoted prompt text are harmless.

use crate::orca::AgentIdentity;

/// What kind of input a waiting terminal asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptKind {
    /// A tool permission or approval: Claude Code's "Do you want to proceed?", plan approval,
    /// Codex's command and edit approvals.
    Permission { options: Vec<String> },
    /// A numbered menu that is not an approval (AskUserQuestion, Codex's model switch menu).
    Choice { options: Vec<String> },
    /// A checkbox menu: selections are toggled before submitting with Enter.
    MultiSelect { options: Vec<String> },
    /// A yes/no or press-enter confirmation (`[y/N]`, "Press enter to confirm").
    Confirm,
    /// A free-text prompt such as a password or passphrase request.
    FreeformQuestion,
}

impl PromptKind {
    pub fn options(&self) -> &[String] {
        match self {
            Self::Permission { options }
            | Self::Choice { options }
            | Self::MultiSelect { options } => options,
            _ => &[],
        }
    }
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

/// Does the bottom of this rendered screen show the agent waiting on a prompt?
///
/// Looks at the last [`SCREEN_WINDOW`] rows (or the whole active dialog when a live menu
/// footer is visible), below the last input line of
/// `agent` (Claude `❯`, Codex `›`, either when unknown). The idle input box alone is never a
/// prompt.
pub fn detect_prompt(lines: &[String], agent: Option<&AgentIdentity>) -> Option<PromptKind> {
    let rows: Vec<&str> = lines.iter().map(|l| l.trim_end()).collect();
    let end = rows.iter().rposition(|l| !is_blank(l))? + 1;
    // Tall AskUserQuestion previews can put every option above SCREEN_WINDOW. Only a
    // live footer near the bottom permits looking further back; a later composer still
    // cuts off answered dialogs and quoted menus.
    let tail: Vec<String> = rows[..end]
        .iter()
        .rev()
        .filter(|l| !is_blank(l))
        .take(TAIL_ROWS)
        .map(|l| l.to_lowercase())
        .collect();
    let start = if contains_any(&tail, MENU_HINTS) {
        0
    } else {
        end.saturating_sub(SCREEN_WINDOW)
    };
    let window = &rows[start..end];
    let from = window
        .iter()
        .rposition(|l| is_input_line(l, agent))
        .map_or(0, |i| i + 1);
    classify(&window[from..])
}

/// Looser check on a terminal preview (recent output, not a laid-out screen): the same markers,
/// without the cut at the input line.
pub fn detect_in_preview(preview: &str) -> Option<PromptKind> {
    let rows: Vec<&str> = preview.lines().map(str::trim_end).collect();
    classify(&rows)
}

/// What the agent's composer on a rendered screen holds. Orca's terminal preview is not a
/// screen tail (a stale banner plus the last redrawn fragment), so only a screen read answers
/// whether typed text would land in an empty composer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerState {
    /// The bare input line (`❯`, `›`): typed text goes to the agent.
    Empty,
    /// The input line holds text the user has not submitted.
    Text,
    /// No input line on the screen: a prompt, a shell, or the agent mid-turn with no composer.
    Absent,
}

/// The composer on the bottom [`SCREEN_WINDOW`] rows of a rendered screen: the last input
/// line of `agent` (Claude `❯`, Codex `›`, either when unknown), empty or holding text, or
/// absent. A spinner row below the input line means the agent is working, so the composer
/// counts as absent.
pub fn composer_state(lines: &[String], agent: Option<&AgentIdentity>) -> ComposerState {
    let rows: Vec<&str> = lines.iter().map(|l| l.trim_end()).collect();
    let Some(end) = rows.iter().rposition(|l| !is_blank(l)).map(|i| i + 1) else {
        return ComposerState::Absent;
    };
    let window = &rows[end.saturating_sub(SCREEN_WINDOW)..end];
    let Some(at) = window.iter().rposition(|l| is_input_line(l, agent)) else {
        return ComposerState::Absent;
    };
    if window[..at].iter().rev().take(3).any(|l| is_spinner_row(l)) {
        return ComposerState::Absent;
    }
    let text = window[at]
        .trim_start()
        .trim_start_matches(['❯', '›'])
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{a0}');
    if text.is_empty() || is_composer_placeholder(text) {
        ComposerState::Empty
    } else {
        ComposerState::Text
    }
}

/// The dim hint an empty composer shows: Codex's "Ask Codex to do anything", Claude's
/// `Try "fix lint errors"` on a fresh session.
fn is_composer_placeholder(text: &str) -> bool {
    text == "Ask Codex to do anything" || (text.starts_with("Try \"") && text.ends_with('"'))
}

fn is_blank(line: &str) -> bool {
    line.chars().all(|c| c.is_whitespace())
}

/// The agent's input line: the idle composer, or an earlier user message in the transcript.
/// Both mean everything above is history.
fn is_input_line(line: &str, agent: Option<&AgentIdentity>) -> bool {
    let glyphs: &[char] = match agent {
        Some(AgentIdentity::Claude) => &['❯'],
        Some(AgentIdentity::Codex) => &['›'],
        _ => &['❯', '›'],
    };
    line.trim_start().starts_with(glyphs) && parse_option(line).is_none()
}

/// One numbered menu row: `❯ 1. Yes`, `  2. No, and tell Claude …`.
#[derive(Debug, Clone, PartialEq)]
struct MenuOption<'a> {
    cursor: bool,
    number: u32,
    label: &'a str,
}

fn parse_option(line: &str) -> Option<MenuOption<'_>> {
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
fn classify(rows: &[&str]) -> Option<PromptKind> {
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

#[cfg(test)]
mod tests;

/// Lower-cased fragments only Claude Code's live screen shows: the composer and its footer
/// hints, the transcript bullet, the "thinking" spinner and its finished-turn line.
const CLAUDE_SCREEN_MARKERS: &[&str] = &[
    "❯\u{a0}",
    "⏺",
    "esc to interrupt",
    "? for shortcuts",
    "/clear to save",
    "bypass permissions",
    "accept edits",
    "plan mode",
    "auto mode on",
    "don't ask on",
];

/// Glyphs Claude Code puts in front of its terminal title: idle, then the working spinner.
const CLAUDE_TITLE_GLYPHS: &[char] = &['✳', '◐', '◓', '◑', '◒'];

/// Spinner glyphs Claude Code draws in front of its status word while it works.
const CLAUDE_SPINNERS: &[char] = &['✻', '✢', '✳', '✶', '✽', '·', '*'];

/// Is a live Claude Code session in front of this terminal, so text typed into it lands in the
/// agent's composer? `false` for anything else, notably a bare shell left behind when the
/// session exited, where typed text would run as a command. Errs towards `false`.
pub fn claude_session_live(terminal: &crate::orca::Terminal) -> bool {
    claude_session_unavailable(terminal).is_none()
}

/// The failed liveness check, shared with the forwarder's outage notification.
pub fn claude_session_unavailable(terminal: &crate::orca::Terminal) -> Option<&'static str> {
    use crate::orca::processes::AgentProcess;
    match &terminal.agent_process {
        AgentProcess::Absent => return Some("no agent process found in the terminal"),
        AgentProcess::Running {
            foreground: false, ..
        } => return Some("agent process is not in the foreground"),
        _ => {}
    }
    if terminal.effective_identity() != Some(&AgentIdentity::Claude) {
        return Some("not Claude");
    }
    if matches!(terminal.agent_process, AgentProcess::Running { .. }) {
        return (!terminal.connected || !terminal.writable)
            .then_some("terminal is disconnected or not writable");
    }
    if terminal.orphaned {
        return Some("orphaned terminal without live process evidence");
    }
    let rows: Vec<&str> = terminal
        .preview
        .as_deref()
        .unwrap_or_default()
        .lines()
        .map(str::trim_end)
        .filter(|l| !is_blank(l))
        .collect();
    let Some(last) = rows.last() else {
        return Some("empty preview");
    };
    // A bare composer is also a shell prompt; only Claude's title disambiguates it.
    if looks_like_shell_prompt(last) {
        return (!(last.trim() == "❯" && claude_titled(terminal)))
            .then_some("screen ends in a shell prompt");
    }
    let tail = &rows[rows.len().saturating_sub(TAIL_ROWS)..];
    let live = claude_titled(terminal)
        || tail.iter().any(|row| {
            let lower = row.to_lowercase();
            is_spinner_row(row) || CLAUDE_SCREEN_MARKERS.iter().any(|m| lower.contains(m))
        });
    (!live).then_some("no Claude screen markers")
}

/// Claude Code titles its terminal `✳ <topic>` when idle and with a spinner glyph while it
/// works; the shell retitles the terminal at its first prompt once Claude exits.
fn claude_titled(terminal: &crate::orca::Terminal) -> bool {
    terminal
        .title
        .as_deref()
        .and_then(|t| t.trim_start().chars().next())
        .is_some_and(|c| CLAUDE_TITLE_GLYPHS.contains(&c) || ('\u{2800}'..='\u{28ff}').contains(&c))
}

/// Claude's working line: an optional spinner glyph, then one capitalised verb ending in `…`
/// (`✢ Brewing…`, `Flummoxing…  6`). The glyph is often lost in a preview.
fn is_spinner_row(row: &str) -> bool {
    let rest = row
        .trim_start()
        .trim_start_matches(CLAUDE_SPINNERS)
        .trim_start();
    let Some(word) = rest.split_whitespace().next() else {
        return false;
    };
    let Some(verb) = word.strip_suffix('…') else {
        return false;
    };
    verb.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && verb.chars().all(|c| c.is_ascii_alphabetic())
}

/// A shell prompt line: ends in a prompt character (`$`, `%`, `#`, `➜`, a bare `❯`), or in a
/// right-hand git status and duration as powerlevel-style prompts draw (`… main ✔   9m`).
pub(crate) fn looks_like_shell_prompt(line: &str) -> bool {
    let line = line.trim_end();
    // Agent footers can end in a context/token percentage, not a zsh prompt.
    if line
        .split_whitespace()
        .last()
        .and_then(|w| w.strip_suffix('%'))
        .is_some_and(|n| n.parse::<f64>().is_ok())
    {
        return false;
    }
    if line.ends_with(['$', '%', '#', '➜']) || line.trim() == "❯" {
        return true;
    }
    let mut words = line.split_whitespace().rev();
    let duration = words.next().is_some_and(|w| {
        let digits = w.trim_end_matches(['s', 'm', 'h']);
        digits.len() < w.len() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
    });
    duration
        && words
            .next()
            .is_some_and(|w| w == "✔" || w == "✘" || w.ends_with('✔'))
}
