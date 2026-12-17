//! `epitaph.md`: the facts of a dwarf's life and death, rendered from its manifest with no
//! model, so the same manifest always gives the same text.

use std::fmt::Write as _;

use super::manifest::{Agent, Manifest, Role};
use crate::finish::FinishOutcome;

/// Longest kickoff or last message kept, in characters.
pub const MAX_QUOTE: usize = 1500;

/// The name in a kickoff such as "You are Sir Embalmer, a dwarf in …", wherever it appears.
pub fn name_from_kickoff(kickoff: &str) -> Option<String> {
    const INTRO: &str = "You are ";
    kickoff.match_indices(", a dwarf").find_map(|(end, _)| {
        let before = &kickoff[..end];
        let name = before[before.rfind(INTRO)? + INTRO.len()..].trim();
        plausible_name(name).then(|| name.to_owned())
    })
}

/// Capitalised words, with a full stop only after a title such as "Mr.".
pub(super) fn plausible_name(name: &str) -> bool {
    const TITLES: [&str; 7] = ["Mr.", "Mrs.", "Ms.", "Dr.", "St.", "Jr.", "Sr."];
    (2..=60).contains(&name.chars().count())
        && name.starts_with(|c: char| c.is_uppercase())
        && name
            .chars()
            .all(|c| c.is_alphabetic() || " .'-".contains(c))
        && name
            .split_whitespace()
            .all(|word| !word.contains('.') || TITLES.contains(&word))
}

/// Local `YYYY-MM-DD HH:MM`.
pub fn local_time(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| ms.to_string())
}

fn local_ts(ts: &str) -> String {
    super::capture::ts_ms(ts).map_or_else(|| ts.to_owned(), local_time)
}

fn quote(text: &str) -> String {
    text.lines()
        .map(|l| {
            if l.is_empty() {
                ">".to_owned()
            } else {
                format!("> {l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A part of the epitaph, so a reader can leave some out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Head,
    Kickoff,
    Ended,
    Links,
    LastWords,
    Summon,
}

pub fn render(m: &Manifest) -> String {
    sections(m).into_iter().map(|(_, text)| text).collect()
}

/// The epitaph's sections in order, each with its heading; joined, they are [`render`]'s text.
pub fn sections(m: &Manifest) -> Vec<(Section, String)> {
    let mut parts = Vec::new();
    let mut out = String::new();
    let title = m.name.as_deref().unwrap_or(&m.label);
    let _ = writeln!(out, "# {title}\n");

    let mut place = vec![format!("**{}**", m.label)];
    place.extend(m.repo.clone());
    if let Some(branch) = &m.worktree.branch {
        let head = m.worktree.head.as_deref().map(|h| format!(" at `{h}`"));
        place.push(format!("`{branch}`{}", head.unwrap_or_default()));
    }
    let _ = writeln!(out, "{}\n", place.join(" · "));

    let own = || m.sessions.iter().filter(|s| s.role != Role::Lineage);
    let born = own().filter_map(|s| s.first_ts.as_deref()).min();
    let last = own().filter_map(|s| s.last_ts.as_deref()).max();
    let mut facts = Vec::new();
    if let Some(path) = &m.worktree.path {
        facts.push(format!("Worktree: `{path}`"));
    }
    if let Some(archive) = &m.worktree.archive {
        facts.push(format!("Archive: `{archive}`"));
    }
    if let Some(born) = born {
        facts.push(format!("Born: {}", local_ts(born)));
    }
    if let Some(last) = last {
        facts.push(format!("Last active: {}", local_ts(last)));
    }
    facts.push(format!(
        "Died: {} ({})",
        local_time(m.death.at_ms),
        m.death.cause.label()
    ));
    let mut agent = vec![m.agent.as_str().to_owned()];
    agent.extend(m.model.clone());
    agent.extend(m.effort.as_ref().map(|e| format!("effort {e}")));
    facts.push(format!("Agent: {}", agent.join(", ")));
    facts.push(format!("Ghost: `{}`", m.ghost_id));
    if let Some(previous) = &m.previous_ghost {
        facts.push(format!("Risen from: `{previous}`"));
    }
    for fact in facts {
        let _ = writeln!(out, "- {fact}");
    }

    parts.push((Section::Head, std::mem::take(&mut out)));
    if let Some(kickoff) = &m.kickoff {
        let _ = writeln!(out, "\n## Kickoff\n\n{}", quote(kickoff));
    }

    parts.push((Section::Kickoff, std::mem::take(&mut out)));
    let _ = writeln!(out, "\n## How it ended\n");
    if let Some(finish) = &m.death.finish {
        let pr = finish.pr_url.as_ref().map(|u| format!(" ({u})"));
        let _ = writeln!(
            out,
            "- {}: {}{}",
            finish.outcome.map_or("Ended", FinishOutcome::verb),
            finish.summary,
            pr.unwrap_or_default()
        );
    } else {
        let _ = writeln!(
            out,
            "- Cause: {}. No finish was recorded.",
            m.death.cause.label()
        );
    }
    if let Some(note) = &m.death.note {
        let _ = writeln!(out, "- Note: {}", note.replace('\n', " "));
    }
    if let Some(status) = &m.death.last_status {
        let _ = writeln!(out, "- Last status: {}", status.replace('\n', " / "));
    }
    let recent = &m.reports[m.reports.len().saturating_sub(3)..];
    if !recent.is_empty() {
        let _ = writeln!(out, "- Last reports:");
        for r in recent {
            let url = r.url.as_ref().map(|u| format!(" ({u})"));
            let _ = writeln!(
                out,
                "  - {} {}: {}{}",
                local_time(r.at_ms),
                r.kind,
                r.summary.replace('\n', " "),
                url.unwrap_or_default()
            );
        }
    }

    parts.push((Section::Ended, std::mem::take(&mut out)));
    let links = [
        ("PRs", &m.links.prs),
        ("Beads", &m.links.beads),
        ("Ledger notes", &m.links.ledger_notes),
    ];
    if links.iter().any(|(_, l)| !l.is_empty()) {
        let _ = writeln!(out, "\n## Links\n");
        for (name, list) in links.iter().filter(|(_, l)| !l.is_empty()) {
            let _ = writeln!(out, "- {name}: {}", list.join(", "));
        }
    }

    parts.push((Section::Links, std::mem::take(&mut out)));
    if let Some(words) = &m.last_words {
        let _ = writeln!(out, "\n## Last words\n\n{}", quote(words));
    }

    parts.push((Section::LastWords, std::mem::take(&mut out)));
    let _ = writeln!(out, "\n## How to summon\n");
    let main = m.main_session().filter(|_| m.soul_kept);
    let command = main.and_then(|main| match main.agent {
        Agent::Claude => Some(format!("claude --resume {} --fork-session", main.id)),
        Agent::Codex => Some(format!("codex fork {} --no-daemon", main.id)),
        Agent::Unknown => None,
    });
    match main.zip(command) {
        Some((main, command)) => {
            let cwd = main.cwd.as_deref().or(m.worktree.path.as_deref());
            let cd = cwd.map(|c| format!("cd {}\n", crate::spawn::shell_quote(c)));
            let _ = writeln!(
                out,
                "Resurrect it as a new session; the ghost stays as it is. If the original \
                 session file is gone, restore the soul from this ghost first.\n\n\
                 ```sh\n{}{command}\n```",
                cd.unwrap_or_default()
            );
        }
        None => {
            let _ = writeln!(
                out,
                "No soul is kept, so it can only come back by séance: a fresh dwarf briefed \
                 from this epitaph."
            );
        }
    }
    parts.push((Section::Summon, out));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_comes_from_a_dwarf_kickoff_only() {
        assert_eq!(
            name_from_kickoff("Hi. You are Sir Testwell, a dwarf in the clan."),
            Some("Sir Testwell".into())
        );
        assert_eq!(
            name_from_kickoff("You are a worker. You are Sir Testwell, a dwarf of the hold."),
            Some("Sir Testwell".into())
        );
        assert_eq!(
            name_from_kickoff("You are Mr. Gravekeeper, a dwarf."),
            Some("Mr. Gravekeeper".into())
        );
        assert_eq!(
            name_from_kickoff("You are the coordinator. Ask Sir Bob, a dwarf of the hold."),
            None
        );
        assert_eq!(
            name_from_kickoff("You are Bob. Ask Sir Bob, a dwarf."),
            None
        );
        assert_eq!(name_from_kickoff("You are in a dwarf hold"), None);
        assert_eq!(name_from_kickoff("You are x/y, a dwarf"), None);
    }
}
