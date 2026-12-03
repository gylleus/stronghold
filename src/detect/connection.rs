//! Connection failures at the end of an agent turn, not mentions in earlier output.

use super::{ComposerState, composer_state, detect_prompt};
use crate::orca::AgentIdentity;

// Keep provider/CLI wording here, shared by sampling and the last-moment send guard.
const CONNECTION: &[&str] = &[
    "enotfound",
    "econnreset",
    "econnrefused",
    "etimedout",
    "eai_again",
    "connection error",
    "connection failed",
    "error connecting",
    "network error",
    "network is unreachable",
    "unable to connect",
    "failed to connect",
    "error sending request for url",
    "stream disconnected before completion",
    "connection closed before",
    "fetch failed",
    "request timed out",
    "api error: 500",
    "api error: 502",
    "api error: 503",
    "api error: 504",
    "api error: 529",
    "last status: 500",
    "last status: 502",
    "last status: 503",
    "last status: 504",
];
const PERMANENT: &[&str] = &[
    "401",
    "403",
    "429",
    "authentication",
    "api key",
    "permission",
    "unauthorized",
    "billing",
    "credit balance",
    "rate limit",
    "quota",
    "usage limit",
    "invalid request",
];

/// The final error block above an empty composer. Return a stable description for the whip.
/// A normal reply after an old error, tool output, prompts and drafts fail closed.
pub fn connection_error(lines: &[String], agent: Option<&AgentIdentity>) -> Option<String> {
    let glyph = match agent? {
        AgentIdentity::Claude => '❯',
        AgentIdentity::Codex => '›',
        _ => return None,
    };
    if detect_prompt(lines, agent).is_some() || composer_state(lines, agent) != ComposerState::Empty
    {
        return None;
    }
    let at = lines
        .iter()
        .rposition(|l| l.trim_start().starts_with(glyph))?;
    let mut block = Vec::new();
    for line in lines[..at].iter().rev().take(super::SCREEN_WINDOW) {
        if turn_summary(line, agent?) {
            continue;
        }
        let cli_error = line.trim_start().starts_with('■');
        // Claude's assistant bullet and shell/tool errors are not CLI failures.
        if line.trim_start().starts_with('⏺') {
            return None;
        }
        let line = line.trim().trim_start_matches(['⎿', '■']).trim();
        if line.is_empty() || line.chars().all(|c| matches!(c, '─' | '━' | ' ')) {
            continue;
        }
        let lower = line.to_lowercase();
        // Retry footers and wrapped details can follow the CLI's actual error heading.
        if lower.starts_with("retry")
            || lower.starts_with("please check your internet")
            || lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("(https://")
            || lower.starts_with("for url (")
            || lower.starts_with("request for url (")
        {
            block.push(lower);
            continue;
        }
        let heading = lower.starts_with("api error")
            || (cli_error && lower.starts_with("error:"))
            || lower.starts_with("connection error")
            || lower.starts_with("connection failed")
            || lower.starts_with("unable to connect")
            || lower.starts_with("stream disconnected")
            || lower.starts_with("error sending request")
            || lower.starts_with("network error")
            || lower.starts_with("exceeded retry limit");
        if !heading {
            return None;
        }
        block.push(lower);
        let text = block.join(" ");
        if text.contains("retrying")
            || text.contains("reconnecting")
            || PERMANENT.iter().any(|p| text.contains(p))
        {
            return None;
        }
        return CONNECTION.iter().any(|p| text.contains(p)).then_some(text);
    }
    None
}

/// The CLIs render a completed-turn duration between their reply/error and the composer.
/// Match its shape narrowly; a normal reply or a question must still stop the backward scan.
fn turn_summary(line: &str, agent: &AgentIdentity) -> bool {
    let line = line.trim();
    let marked = match agent {
        AgentIdentity::Claude => line.starts_with(super::CLAUDE_SPINNERS),
        AgentIdentity::Codex => line
            .trim_start_matches('─')
            .trim_start()
            .starts_with("Worked for "),
        _ => false,
    };
    if !marked {
        return false;
    }
    let rest = line
        .trim_start_matches(super::CLAUDE_SPINNERS)
        .trim_start_matches('─')
        .trim_start();
    let Some((verb, duration)) = rest.split_once(" for ") else {
        return false;
    };
    let duration = duration.split_whitespace().next().unwrap_or_default();
    let digits = duration.trim_end_matches(['s', 'm', 'h']);
    verb.chars().all(char::is_alphabetic)
        && !digits.is_empty()
        && digits.len() < duration.len()
        && digits.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_cli_duration_and_composer_layouts_preserve_only_current_errors() {
        for (agent, fixture, summary) in [
            (
                AgentIdentity::Claude,
                include_str!("../../tests/fixtures/screens/claude_envoy_dont_ask.txt"),
                "✻ Cooked for",
            ),
            (
                AgentIdentity::Codex,
                include_str!("../../tests/fixtures/screens/spawn_codex_yolo_0162.txt"),
                "Worked for",
            ),
        ] {
            let footer: Vec<String> = fixture
                .lines()
                .skip_while(|l| !l.trim().starts_with(summary))
                .map(str::to_owned)
                .collect();
            let mut lines = vec!["API Error: Connection error".into()];
            lines.extend(footer.clone());
            assert!(
                connection_error(&lines, Some(&agent)).is_some(),
                "{agent:?}"
            );
            lines = vec![
                "API Error: Connection error".into(),
                "Do you want me to continue?".into(),
            ];
            lines.extend(footer);
            assert!(connection_error(&lines, Some(&agent)).is_none());
        }
    }

    #[test]
    fn final_connection_errors_for_both_clis_only() {
        for (agent, glyph) in [(AgentIdentity::Claude, '❯'), (AgentIdentity::Codex, '›')] {
            for error in [
                "API Error: Connection error.",
                "API Error: 503 Service Unavailable",
                "■ exceeded retry limit, last status: 502 Bad Gateway",
                "API Error: getaddrinfo ENOTFOUND api.anthropic.com",
                "■ stream disconnected before completion: error sending request for url (https://api.openai.com/v1/responses)",
                "■ Error: ECONNRESET",
                "Unable to connect to API: fetch failed",
            ] {
                let lines = vec![error.into(), glyph.to_string()];
                assert!(connection_error(&lines, Some(&agent)).is_some(), "{error}");
                for suffix in [
                    "All tests passed.",
                    "Should I continue?",
                    "Permission denied",
                ] {
                    let lines = vec![error.into(), suffix.into(), glyph.to_string()];
                    assert!(connection_error(&lines, Some(&agent)).is_none(), "{suffix}");
                }
                let lines = vec![error.into(), format!("{glyph} Karl's draft")];
                assert!(connection_error(&lines, Some(&agent)).is_none());
            }
        }
    }

    #[test]
    fn task_failures_auth_rate_limits_and_prompts_are_not_recoverable() {
        for text in [
            "API Error: 401 Connection error",
            "API Error: 429 rate limit",
            "API Error: 400 invalid request",
            "API Error: credit balance too low",
            "Tests failed: ENOTFOUND",
            "Error: ENOTFOUND in a task's test process",
            "⏺ API Error: Connection error",
            "⏺ The log contains Connection error",
            "Error: compilation failed",
            "API Error: Connection error · Retrying in 2 seconds (attempt 3/10)",
            "API Error: Connection error\nRetrying in 20 seconds",
            "API Error: Connection error\nDo you want to proceed?\n❯ 1. Yes\n2. No",
        ] {
            let lines = format!("{text}\n❯")
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            assert!(
                connection_error(&lines, Some(&AgentIdentity::Claude)).is_none(),
                "{text}"
            );
        }
    }
}
