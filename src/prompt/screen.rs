use super::*;

/// Shared by sampling and each guarded read; retain blanks within the window.
pub fn screen_window(lines: &[String]) -> &[String] {
    let end = lines
        .iter()
        .rposition(|r| !r.trim().is_empty())
        .map_or(0, |i| i + 1);
    let start = lines
        .get(..end)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, r)| !r.trim().is_empty())
        .nth(119)
        .map_or(0, |(i, _)| i);
    lines.get(start..end).unwrap_or_default()
}

pub fn parse_screen(lines: &[String], agent: Option<&AgentIdentity>) -> Option<PendingPrompt> {
    if lines.iter().all(|r| r.trim().is_empty()) {
        return None;
    }
    Some(
        super::verify::static_prompt(lines, agent)
            .unwrap_or_else(|| screen_only(lines, agent, "No matching structured source")),
    )
}

pub(super) fn screen_only(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    reason: &str,
) -> PendingPrompt {
    let mut p = empty(agent);
    p.rows = lines
        .iter()
        .rev()
        .filter(|r| !r.trim().is_empty())
        .take(40)
        .cloned()
        .collect();
    p.rows.reverse();
    let auth = p.rows.iter().any(|r| {
        let r = r.trim().to_lowercase();
        r == "select login method:"
            || r.starts_with("sign in with chatgpt to use codex")
            || r.starts_with("authentication failed")
    });
    if auth {
        p.kind = Kind::Auth;
        for row in &mut p.rows {
            let r = row.to_lowercase();
            if r.contains("http")
                || r.contains("code:")
                || r.contains("token")
                || r.contains("api key:")
            {
                *row = "[authentication details available in Screen]".into();
            }
        }
    }
    p.answerability = Answerability::ViewOnly(reason.into());
    p.refresh_fingerprint();
    p
}

pub(super) fn empty(agent: Option<&AgentIdentity>) -> PendingPrompt {
    PendingPrompt {
        kind: Kind::Menu,
        question: None,
        rows: vec![],
        options: vec![],
        progress: Progress::default(),
        permission: None,
        plan: None,
        plan_path: None,
        source: TextSource::ScreenOnly,
        answerability: Answerability::ViewOnly("Unverified controls".into()),
        fingerprint: Fingerprint(String::new()),
        input_mode: InputMode::Menu,
        choose_with_cursor: false,
        text: None,
        agent: agent.cloned(),
        fingerprint_rows: vec![],
        expected: None,
        option_rows: vec![],
    }
}
