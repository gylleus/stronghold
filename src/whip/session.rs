//! Last-moment checks before automatic text is typed into an agent terminal.

use crate::{
    detect::{ComposerState, claude_session_live, composer_state, detect_prompt},
    orca::{
        AgentIdentity, ReadSource, Terminal, TerminalRead, TerminalStatus, processes::AgentProcess,
    },
};

/// A fresh screen must still be an empty agent composer. A stale preview or identity alone
/// is insufficient: either can survive an agent exiting to its shell.
pub(super) fn accepts_nudge(terminal: &Terminal, screen: &TerminalRead) -> bool {
    let agent = match &terminal.agent_process {
        AgentProcess::Running {
            agent,
            foreground: true,
        } => agent,
        AgentProcess::Running {
            foreground: false, ..
        }
        | AgentProcess::Absent => return false,
        AgentProcess::Unknown => {
            if terminal.orphaned {
                return false;
            }
            let Some(agent) = terminal.effective_identity() else {
                return false;
            };
            agent
        }
    };
    if !terminal.connected
        || !terminal.writable
        || screen.status != Some(TerminalStatus::Running)
        || screen.source != Some(ReadSource::Screen)
        || screen
            .draft
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || detect_prompt(&screen.tail, Some(agent)).is_some()
        || composer_state(&screen.tail, Some(agent)) != ComposerState::Empty
    {
        return false;
    }
    match agent {
        AgentIdentity::Claude => {
            let fresh = Terminal {
                preview: Some(screen.tail.join("\n")),
                ..terminal.clone()
            };
            claude_session_live(&fresh)
        }
        AgentIdentity::Codex => {
            // Reuse the Codex composer detector, then reject a shell or other content below
            // it. Only Codex's footer may follow the composer; history above it is irrelevant.
            let Some(at) = screen
                .tail
                .iter()
                .rposition(|l| l.trim_start().starts_with('›'))
            else {
                return false;
            };
            screen.tail[at + 1..].iter().all(|line| {
                let line = line.trim();
                line.is_empty() || line.contains("context left") || line == "? for shortcuts"
            })
        }
        _ => false,
    }
}

/// Recovery also requires the same terminal incarnation and a still-current connection
/// error. This guard runs on the fresh screen immediately before typing `continue`.
pub(super) fn accepts_network_resume(
    observed: &Terminal,
    terminal: &Terminal,
    screen: &TerminalRead,
) -> bool {
    observed.handle == terminal.handle
        && observed.pty_id == terminal.pty_id
        && observed.incarnation_id == terminal.incarnation_id
        && !screen.limited
        && accepts_nudge(terminal, screen)
        && crate::detect::connection_error(&screen.tail, terminal.effective_identity()).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recovery_rechecks_error_draft_prompt_process_and_incarnation() {
        for (agent, glyph) in [(AgentIdentity::Claude, "❯"), (AgentIdentity::Codex, "›")] {
            let terminal = Terminal {
                handle: "t".into(),
                pty_id: Some("pty".into()),
                connected: true,
                writable: true,
                agent_process: AgentProcess::Running {
                    agent,
                    foreground: true,
                },
                ..Default::default()
            };
            let screen: TerminalRead = serde_json::from_value(json!({
                "status":"running", "source":"screen", "tail":["API Error: Connection error", glyph]
            }))
            .unwrap();
            assert!(accepts_network_resume(&terminal, &terminal, &screen));
            for change in 0..7 {
                let mut live = terminal.clone();
                let mut read = screen.clone();
                match change {
                    0 => read.tail = vec!["Finished the task.".into(), glyph.into()],
                    1 => read.draft = Some("Karl is typing".into()),
                    2 => {
                        read.tail = vec![
                            "Do you want to proceed?".into(),
                            "❯ 1. Yes".into(),
                            "2. No".into(),
                        ]
                    }
                    3 => live.agent_process = AgentProcess::Absent,
                    4 => live.incarnation_id = Some("replacement".into()),
                    5 => read.limited = true,
                    _ => read.source = Some(ReadSource::ScreenUnavailable),
                }
                assert!(
                    !accepts_network_resume(&terminal, &live, &read),
                    "change {change}"
                );
            }
        }
    }

    #[test]
    fn mapped_identity_can_nudge_only_a_live_empty_composer() {
        for (agent, footer) in [
            (AgentIdentity::Claude, "❯\n⏵⏵ auto mode on"),
            (AgentIdentity::Codex, "›\n80% context left"),
        ] {
            let mut terminal = Terminal {
                connected: true,
                writable: true,
                session_identity: Some(agent),
                ..Default::default()
            };
            let screen: TerminalRead = serde_json::from_value(json!({"status":"running", "source":"screen", "tail":footer.lines().collect::<Vec<_>>()})).unwrap();
            assert!(accepts_nudge(&terminal, &screen));
            terminal.agent_process = AgentProcess::Absent;
            assert!(!accepts_nudge(&terminal, &screen));
        }
    }

    #[test]
    fn process_evidence_overrules_stale_identity_for_both_agents() {
        for (agent, composer) in [(AgentIdentity::Claude, "❯"), (AgentIdentity::Codex, "›")] {
            let mut terminal = Terminal {
                connected: true,
                writable: true,
                orphaned: true,
                agent_process: AgentProcess::Running {
                    agent: agent.clone(),
                    foreground: true,
                },
                ..Default::default()
            };
            let screen: TerminalRead = serde_json::from_value(json!({
                "status":"running", "source":"screen", "tail":[composer]
            }))
            .unwrap();
            assert!(accepts_nudge(&terminal, &screen));
            terminal.agent_identity = Some(agent.clone());
            terminal.agent_process = AgentProcess::Absent;
            assert!(!accepts_nudge(&terminal, &screen));
            terminal.agent_process = AgentProcess::Running {
                agent,
                foreground: false,
            };
            assert!(!accepts_nudge(&terminal, &screen));
        }
    }

    #[test]
    fn only_live_empty_claude_and_codex_composers_accept_text() {
        for (agent, text, expected) in [
            (AgentIdentity::Claude, "❯\n  ? for shortcuts", true),
            (AgentIdentity::Codex, "›\n  80% context left", true),
            (
                AgentIdentity::Codex,
                "› Ask Codex to do anything\n  ? for shortcuts",
                true,
            ),
            (AgentIdentity::Claude, "❯ old request\n~/repo %", false),
            (AgentIdentity::Codex, "›\n80% context left\n~/repo %", false),
            (AgentIdentity::Codex, "›\n80% context left\n❯", false),
            (
                AgentIdentity::Claude,
                "❯ user draft\n? for shortcuts",
                false,
            ),
            (
                AgentIdentity::Codex,
                "› user draft\n80% context left",
                false,
            ),
        ] {
            let terminal = Terminal {
                connected: true,
                writable: true,
                agent_identity: Some(agent),
                // Stale evidence must not overrule the newly read screen.
                title: Some("✳ Old session".into()),
                preview: Some("›\n❯\n? for shortcuts".into()),
                ..Default::default()
            };
            let screen: TerminalRead = serde_json::from_value(json!({
                "handle":"test", "status":"running", "source":"screen", "tail":text.lines().collect::<Vec<_>>()
            }))
            .unwrap();
            assert_eq!(accepts_nudge(&terminal, &screen), expected, "{text}");
            assert!(!accepts_nudge(
                &Terminal {
                    orphaned: true,
                    ..terminal.clone()
                },
                &screen
            ));
            assert!(!accepts_nudge(
                &Terminal {
                    connected: false,
                    ..terminal.clone()
                },
                &screen
            ));
            assert!(!accepts_nudge(
                &terminal,
                &TerminalRead {
                    draft: Some("unsent".into()),
                    ..screen
                }
            ));
        }
    }
}
