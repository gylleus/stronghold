//! Model classification is necessary but not sufficient for automatic sends.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    Factual,
    #[default]
    Commitment,
}

impl ContentKind {
    pub fn from_args(args: &serde_json::Value) -> Result<Self, String> {
        args.get("content_kind")
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()
            .map(|kind| kind.unwrap_or_default())
            .map_err(|_| "content_kind must be factual or commitment".into())
    }
}

/// A deliberately conservative backstop, not a semantic classifier. Quoted promises
/// and ambiguous wording wait for approval too; the model must still label intent.
pub fn needs_approval(text: &str) -> bool {
    let words: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.iter().any(|word| {
        matches!(
            word.as_str(),
            "will"
                | "ll"
                | "shall"
                | "promise"
                | "commit"
                | "committed"
                | "commitment"
                | "handle"
                | "handling"
                | "approve"
                | "approving"
                | "approved"
                | "accepted"
                | "merge"
                | "merging"
                | "rollback"
                | "revert"
                | "accept"
                | "accepting"
                | "agree"
                | "agreed"
                | "authorize"
                | "authorise"
                | "ska"
                | "godkänner"
                | "fixar"
                | "lgtm"
                | "sgtm"
                | "picking"
                | "monday"
                | "tuesday"
                | "wednesday"
                | "thursday"
                | "friday"
                | "saturday"
                | "sunday"
                | "måndag"
                | "tisdag"
                | "onsdag"
                | "torsdag"
                | "fredag"
                | "lördag"
                | "söndag"
                | "today"
                | "tonight"
                | "idag"
        )
    }) {
        return true;
    }
    if text.contains("+1")
        || words
            .windows(2)
            .any(|w| w[0] == "around" && w[1].chars().next().is_some_and(|c| c.is_ascii_digit()))
    {
        return true;
    }
    if words.windows(2).any(|w| {
        w[0] == "by"
            && (w[1].chars().next().is_some_and(|c| c.is_ascii_digit())
                || [
                    "tomorrow",
                    "next",
                    "this",
                    "end",
                    "eod",
                    "eow",
                    "january",
                    "february",
                    "march",
                    "april",
                    "may",
                    "june",
                    "july",
                    "august",
                    "september",
                    "october",
                    "november",
                    "december",
                ]
                .contains(&w[1].as_str()))
    }) {
        return true;
    }
    let normalized = format!(" {} ", words.join(" "));
    [
        "take it",
        "take this",
        "take on",
        "taking",
        "on it",
        "go ahead",
        "sounds good",
        "happy to",
        "sign off",
        "signed off",
        "roll back",
        "rolling back",
        "count on",
        "i can",
        "we can",
        "can take",
        "can do",
        "going to",
        "kommer att",
        "tar det",
        "rulla tillbaka",
        "looks good",
        "ship it",
        "this week",
        "takes about",
        "take about",
        "pick up",
        "picks up",
        "on this",
        "looking into",
    ]
    .iter()
    .any(|phrase| normalized.contains(&format!(" {phrase} ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_wording_is_held() {
        for date in [
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
            "måndag",
            "tisdag",
            "onsdag",
            "torsdag",
            "fredag",
            "lördag",
            "söndag",
            "today",
            "tonight",
            "this week",
            "idag",
        ] {
            let text = format!("This ships {date}.");
            assert!(needs_approval(&text), "{text}");
        }
    }

    #[test]
    fn commitments_and_ambiguous_wording_are_held() {
        for text in [
            "Karl will take it",
            "I'll handle this",
            "I’ll do it",
            "WE\nWILL ship",
            "We ship by Friday",
            "Approve the change",
            "merge it",
            "rollback now",
            "Take it",
            "Agreed",
            "Approved.",
            "Accepted.",
            "Sounds good!",
            "I'm on it",
            "Karl can take this",
            "We are going to ship",
            "Vi fixar det",
            "The ticket says ‘Karl will do it’",
        ] {
            assert!(needs_approval(text), "{text}");
        }
        for text in [
            "PR #123 is merged: https://github.com/org/repo/pull/123",
            "The ticket is open. It lists 42 affected files.",
            "The recorded decision was to keep the current API.",
            "CI passed. Build 123 is green.",
        ] {
            assert!(!needs_approval(text), "{text}");
        }
    }
}
