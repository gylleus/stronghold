//! Native shell input for agent TUIs. Never execute a command in Stronghold's own shell.

use crate::orca::{AgentIdentity, TerminalInput};

/// A leading bang opts into shell mode. Keep the command intact, including interior newlines.
pub fn bang_command(text: &str) -> Result<Option<&str>, &'static str> {
    let Some(command) = text.trim_start().strip_prefix('!') else {
        return Ok(None);
    };
    let command = command.trim();
    if command.is_empty() {
        return Err("Type a shell command after !.");
    }
    if command
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("Shell commands cannot contain terminal control characters.");
    }
    Ok(Some(command))
}

/// Claude consumes the bang key to switch modes; Codex consumes the prefix on submission.
pub fn shell_inputs(
    agent: &AgentIdentity,
    command: &str,
) -> Result<Vec<TerminalInput>, &'static str> {
    match agent {
        AgentIdentity::Claude => Ok(vec![
            TerminalInput {
                text: Some("!".into()),
                enter: false,
                interrupt: false,
            },
            TerminalInput::line(command),
        ]),
        AgentIdentity::Codex => Ok(vec![TerminalInput::line(format!("! {command}"))]),
        _ => Err("Shell mode is supported for Claude Code and Codex. Open this terminal in Orca."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_bang_forms_without_rewriting_shell_syntax() {
        for input in ["!pwd", "! pwd", "  ! pwd  "] {
            assert_eq!(bang_command(input), Ok(Some("pwd")));
        }
        assert_eq!(
            bang_command("! printf '%s' 'å !'\nls"),
            Ok(Some("printf '%s' 'å !'\nls"))
        );
        for input in ["hello!", "run ! pwd", "/help", ""] {
            assert_eq!(bang_command(input), Ok(None));
        }
        for input in ["!", "! \n", "!pwd\u{1b}", "!pwd\rwhoami", "!pwd\0"] {
            assert!(bang_command(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn claude_gets_a_raw_mode_key_then_command_codex_gets_the_whole_line() {
        let claude = shell_inputs(&AgentIdentity::Claude, "echo hi").unwrap();
        assert_eq!(claude[0].text.as_deref(), Some("!"));
        assert!(!claude[0].enter);
        assert_eq!(claude[1], TerminalInput::line("echo hi"));
        assert_eq!(
            shell_inputs(&AgentIdentity::Codex, "echo hi").unwrap(),
            vec![TerminalInput::line("! echo hi")]
        );
    }
}
