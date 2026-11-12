//! The public envelope is app-owned; stored drafts keep their original text for review.

#[derive(Clone, Copy)]
pub enum Attribution {
    Unapproved,
    Approved,
    Automatic,
    Ruling,
}

impl Attribution {
    /// Every footer the app may post.
    pub const ALL: [Self; 4] = [
        Self::Approved,
        Self::Automatic,
        Self::Ruling,
        Self::Unapproved,
    ];

    pub fn footer(self) -> String {
        self.named_footer("Envoy")
    }

    pub fn named_footer(self, name: &str) -> String {
        let suffix = match self {
            Self::Unapproved => "",
            Self::Approved => " · approved by {user}",
            Self::Automatic => " · authorized by {user}'s policy",
            Self::Ruling => " · sent under {user}'s ruling without review",
        };
        let name = name
            .replace(char::is_control, " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(['*', '_', '~', '`'], "")
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let name = if name.is_empty() { "Envoy" } else { &name };
        format!(
            "_— {name}, {}_",
            crate::user::fill(&format!("{{user}}'s AI agent{suffix}"))
        )
    }
}

pub fn render(text: &str, attribution: Attribution, name: &str) -> String {
    let body = body(text);
    if body.is_empty() {
        attribution.named_footer(name)
    } else {
        format!("{body}\n\n{}", attribution.named_footer(name))
    }
}

/// The app-rendered footer, shared by Slack's context block and text fallback.
pub(crate) fn footer(text: &str) -> Option<&str> {
    let line = text.lines().last()?;
    (line.starts_with("_— ") && line.ends_with('_') && is_signature(line)).then_some(line)
}

/// Remove only envelope lines, never quoted signatures or mentions within the body.
pub(crate) fn body(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start_matches(['\r', '\n']);
        let Some((header, rest)) = trimmed.split_once('\n') else {
            break;
        };
        let header = header.trim();
        if header.starts_with("Request from ")
            && header.ends_with(':')
            && rest.starts_with(['\r', '\n'])
        {
            text = rest.trim_start_matches(['\r', '\n']);
        } else {
            break;
        }
    }
    text = text.trim_end();
    loop {
        let (rest, line) = text.rsplit_once('\n').unwrap_or(("", text));
        if !is_signature(line) || inside_code_fence(rest) {
            break;
        }
        text = rest.trim_end();
    }
    text
}

fn inside_code_fence(text: &str) -> bool {
    text.lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count()
        % 2
        != 0
}

fn is_signature(line: &str) -> bool {
    let trimmed = line.trim().trim_matches(['_', '*']);
    let line = if let Some(named) = trimmed.strip_prefix("— ") {
        match named.rsplit_once(", ") {
            Some((name, rest))
                if !name.trim().is_empty()
                    && rest.starts_with(&crate::user::fill("{user}'s AI agent")) =>
            {
                rest
            }
            _ => line,
        }
    } else {
        line
    };
    // Restrict the vocabulary so a sentence about the agent is not swallowed.
    let words = line
        .replace('’', "'")
        .replace(
            ['_', '*', '~', '—', '–', '-', '🤖', ',', '·', '(', ')', '.'],
            " ",
        )
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let user = crate::user::name().replace('’', "'").to_lowercase();
    let Some(suffix) = words.strip_prefix(&format!("{user}'s ai agent")) else {
        return false;
    };
    let suffix = suffix.trim();
    let suffix = suffix
        .strip_prefix("the envoy")
        .or_else(|| suffix.strip_prefix("envoy"))
        .unwrap_or(suffix)
        .trim();
    suffix.is_empty()
        || suffix == format!("approved by {user}")
        || suffix == format!("authorized by {user}'s approval policy")
        || suffix == format!("authorized by {user}'s policy")
        || suffix == format!("sent under {user}'s ruling without review")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_labels_distinguish_manual_policy_and_no_approval() {
        assert_eq!(
            Attribution::Approved.footer(),
            crate::user::fill("_— Envoy, {user}'s AI agent · approved by {user}_")
        );
        assert_eq!(
            Attribution::Automatic.footer(),
            crate::user::fill("_— Envoy, {user}'s AI agent · authorized by {user}'s policy_")
        );
        assert_eq!(
            Attribution::Unapproved.footer(),
            crate::user::fill("_— Envoy, {user}'s AI agent_")
        );
        assert_eq!(
            Attribution::Ruling.footer(),
            crate::user::fill(
                "_— Envoy, {user}'s AI agent · sent under {user}'s ruling without review_"
            )
        );
    }

    #[test]
    fn deduplicates_legacy_and_formatted_signatures_for_every_approval_state() {
        let variants = [
            "— {user}'s AI agent",
            "– {user}’s AI agent (the Envoy)",
            "-- {user}'s AI agent (Envoy), approved by {user}.",
            "— {user}'s AI agent (the Envoy), authorized by {user}'s approval policy.",
            "_{user}'s AI agent_",
            "_— Envoy, {user}'s AI agent · approved by {user}_",
            "*🤖 {user}'s AI agent · authorized by {user}'s policy*",
            "— {user}'s AI agent (the Envoy), approved by {user}.",
            "_— Envoy, {user}'s AI agent · sent under {user}'s ruling without review_",
        ];
        for attribution in Attribution::ALL {
            for variant in variants {
                let variant = crate::user::fill(variant);
                let input = format!("Review #209.\n\n{variant}\n\n{variant}  \n");
                let expected = format!("Review #209.\n\n{}", attribution.footer());
                assert_eq!(render(&input, attribution, "Envoy"), expected);
                assert_eq!(render(&expected, attribution, "Envoy"), expected);
            }
        }
    }

    #[test]
    fn strips_only_leading_request_preambles_and_trailing_signature_lines() {
        let input = crate::user::fill(
            "Request from Osprey (on {user}'s instruction):\r\n\r\nRequest from dwarf:\n\nReview abc012def <https://example.com|PR>.\n\n— {user}'s AI agent",
        );
        assert_eq!(body(&input), "Review abc012def <https://example.com|PR>.");
        for text in [
            "A quote:\n> — {user}'s AI agent",
            "Literal:\n```\n— {user}'s AI agent\n```",
            "Literal:\n```\n— {user}'s AI agent",
            "{user}'s AI agent reviewed #209.",
            "Inline — {user}'s AI agent",
            "Keep this:\n\nRequest from a customer:\n\nPlease help.",
            "Request from a customer:\nPlease help.",
            "— Someone else's AI agent",
        ] {
            let text = crate::user::fill(text);
            assert_eq!(body(&text), text);
        }
    }

    #[test]
    fn signature_only_body_has_exactly_one_footer() {
        let input = crate::user::fill("— {user}'s AI agent");
        assert_eq!(
            render(&input, Attribution::Unapproved, "Envoy"),
            Attribution::Unapproved.footer()
        );
        assert_eq!(
            render("", Attribution::Approved, "Envoy"),
            Attribution::Approved.footer()
        );
    }

    #[test]
    fn named_footer_replaces_old_identity_and_preserves_body_for_every_approval_state() {
        for attribution in Attribution::ALL {
            let input = crate::user::fill(
                "Review abc012def.\n\n— Captain Flake, {user}'s AI agent\n\n_🤖 {user}'s AI agent_",
            );
            let output = render(&input, attribution, "Mr. Rollout");
            let expected = attribution.named_footer("Mr. Rollout");
            assert_eq!(output, format!("Review abc012def.\n\n{expected}"));
            assert_eq!(footer(&output), Some(expected.as_str()));
            assert_eq!(render(&output, attribution, "Mr. Rollout"), output);
        }
        for input in [
            "> — Mr. Rollout, {user}'s AI agent",
            "```\n— Mr. Rollout, {user}'s AI agent\n```",
            "— Mr. Rollout, {user}'s AI agent reviewed #209.",
        ] {
            let input = crate::user::fill(input);
            assert_eq!(body(&input), input);
        }
    }

    #[test]
    fn footer_names_cannot_insert_slack_mentions_or_extra_lines() {
        let output = render(
            "Ready",
            Attribution::Approved,
            "Mr. <@U123>\n*Rollout*, Jr.",
        );
        assert!(output.contains("Mr. &lt;@U123&gt; Rollout, Jr."));
        assert_eq!(output.lines().count(), 3);
        assert!(footer(&output).is_some());
        assert_eq!(body(&output), "Ready");
    }
}
