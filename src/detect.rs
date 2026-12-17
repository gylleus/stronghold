//! NeedsInput detection: recognizes permission prompts, choice menus and confirmations on an
//! agent's rendered screen ([`detect_prompt`]) or, more loosely, in a terminal preview
//! ([`detect_in_preview`]).
//!
//! The legacy projection bounds history using a composer heuristic. Structured prompt
//! parsing additionally recognizes modals and notes editors that reuse composer glyphs.

mod connection;
mod legacy;
use crate::orca::AgentIdentity;
pub use connection::connection_error;
pub(crate) use legacy::parse_option;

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

pub use legacy::SCREEN_WINDOW;
use legacy::{is_blank, is_input_line};
const TAIL_ROWS: usize = 8;

/// Legacy state projection of the structured screen parser.
pub fn detect_prompt(lines: &[String], agent: Option<&AgentIdentity>) -> Option<PromptKind> {
    legacy::detect_legacy(lines, agent)
}

/// Preview text skips the input-line cut used for full screens.
pub fn detect_in_preview(preview: &str) -> Option<PromptKind> {
    legacy::parse_preview(preview)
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
/// absent. A spinner row above the input line means the agent is working, so the composer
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
    // Codex leaves its empty placeholder visible during work, sometimes with a tip
    // or an animation between the live status line and the composer.
    if agent == Some(&AgentIdentity::Codex)
        && window[..at]
            .iter()
            .rev()
            .take(TAIL_ROWS)
            .any(|row| row.trim_start().starts_with('•') && row.contains("esc to interrupt)"))
    {
        return ComposerState::Absent;
    }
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
pub(crate) fn is_spinner_row(row: &str) -> bool {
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
