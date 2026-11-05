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
    super::verify::static_prompt(lines, agent).or_else(|| {
        (auth_template(lines, agent)
            || error_template(lines)
            || crate::detect::detect_prompt(lines, agent).is_some())
        .then(|| screen_only(lines, agent, "No matching structured source"))
    })
}

fn auth_template(lines: &[String], agent: Option<&AgentIdentity>) -> bool {
    let rows: Vec<_> = lines
        .iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .collect();
    let template: &[&str] = match agent {
        Some(AgentIdentity::Claude) => &[
            "Select login method:",
            "1. Claude account with subscription · Individual, Team, or Enterprise",
            "2. Anthropic Console account · API usage billing",
            "3. 3rd-party platform · Amazon Bedrock, Microsoft Foundry, Google Vertex AI",
        ],
        Some(AgentIdentity::Codex) => &[
            "Sign in with ChatGPT to use Codex as part of your paid plan",
            "or connect an API key for usage-based billing",
            "1. Sign in with ChatGPT",
            "Usage included with Plus, Pro, Business, and Enterprise plans",
            "2. Sign in with Device Code",
            "Sign in from another device with a one-time code",
            "3. Provide your own API key",
            "Pay for what you use",
            "Press enter to continue",
        ],
        _ => return false,
    };
    rows.len() >= template.len()
        && rows[rows.len() - template.len()..]
            .iter()
            .zip(template)
            .all(|(row, expected)| row.trim_start_matches(['❯', '>']).trim_start() == *expected)
}

fn error_template(lines: &[String]) -> bool {
    let rows: Vec<_> = lines
        .iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .collect();
    rows.ends_with(&["API Error: 429 usage limit reached", "Try again later"])
        || rows.ends_with(&["Error: request failed", "Try again later"])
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
    let auth = auth_template(lines, agent);
    if auth {
        p.kind = Kind::Auth;
        let count = if agent == Some(&AgentIdentity::Claude) {
            4
        } else {
            9
        };
        for row in p.rows.iter_mut().rev().take(count) {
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
        can_cancel: false,
        choose_with_cursor: false,
        text: None,
        agent: agent.cloned(),
        fingerprint_rows: vec![],
        expected: None,
        option_rows: vec![],
    }
}
