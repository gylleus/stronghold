//! The app's mail filter: which messages never reach the Envoy and why. The first matching rule
//! decides: skipped mail is never ingested, shown mail is typed, filtered mail is only listed.

use super::parse::{Mailbox, ParsedMessage};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoiseConfig {
    /// Addresses or `@domain`s always shown, lowercased.
    pub allow: Vec<String>,
    /// Addresses or `@domain`s always filtered, unless allowed or a colleague.
    pub mute: Vec<String>,
    /// `@domain`s whose people are colleagues.
    pub home_domains: Vec<String>,
    /// The user's addresses; mail from them is never an event.
    pub own: Vec<String>,
}

impl NoiseConfig {
    /// The account address, first in `own`, sets the home domain; an alias elsewhere doesn't.
    pub fn new(own: &[String], allow: Vec<String>, mute: Vec<String>) -> Self {
        let clean = |list: &[String]| -> Vec<String> {
            list.iter()
                .map(|a| a.trim().to_ascii_lowercase())
                .filter(|a| !a.is_empty())
                .collect()
        };
        let own = clean(own);
        let home_domains = own
            .first()
            .and_then(|a| Some(format!("@{}", a.rsplit_once('@')?.1)))
            .into_iter()
            .collect();
        Self {
            allow: clean(&allow),
            mute: clean(&mute),
            home_domains,
            own,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Skip,
    /// The user's own mail: never an event, but it marks the thread as theirs.
    Own,
    Filter(String),
    Show,
}

const CATEGORIES: [(&str, &str); 4] = [
    ("CATEGORY_PROMOTIONS", "Promotions"),
    ("CATEGORY_SOCIAL", "Social"),
    ("CATEGORY_UPDATES", "Updates"),
    ("CATEGORY_FORUMS", "Forums"),
];

pub fn classify(m: &ParsedMessage, config: &NoiseConfig) -> Verdict {
    if super::JUNK.iter().any(|l| m.has_label(l)) {
        return Verdict::Skip;
    }
    if m.has_label("SENT") || config.own.contains(&m.from.address) {
        return Verdict::Own;
    }
    if listed(&m.from, &config.allow) {
        return Verdict::Show;
    }
    let local = local_part(&m.from.address);
    let colleague = config
        .home_domains
        .iter()
        .any(|d| m.from.address.ends_with(d.as_str()));
    if colleague && !no_reply(local) && !m.list_id {
        return Verdict::Show;
    }
    let reason = if let Some((_, tab)) = CATEGORIES.iter().find(|(l, _)| m.has_label(l)) {
        format!("{tab} tab")
    } else if m.list_id || m.list_unsubscribe {
        "mailing list".into()
    } else if let Some(p) = m
        .precedence
        .as_deref()
        .filter(|p| matches!(*p, "bulk" | "list" | "junk"))
    {
        format!("Precedence: {p}")
    } else if m
        .auto_submitted
        .as_deref()
        .is_some_and(|a| a.split(';').next().unwrap_or_default().trim() != "no")
    {
        "automatic message".into()
    } else if no_reply(local) {
        "no-reply sender".into()
    } else if m.calendar {
        "calendar notification".into()
    } else if listed(&m.from, &config.mute) {
        "muted sender".into()
    } else {
        return Verdict::Show;
    };
    Verdict::Filter(reason)
}

fn listed(from: &Mailbox, list: &[String]) -> bool {
    list.iter().any(|entry| {
        if entry.starts_with('@') {
            from.address.ends_with(entry.as_str())
        } else {
            from.address == *entry
        }
    })
}

/// The local part without a `+tag`.
fn local_part(address: &str) -> &str {
    let local = address.rsplit_once('@').map_or(address, |(l, _)| l);
    local.split('+').next().unwrap_or(local)
}

fn no_reply(local: &str) -> bool {
    [
        "noreply",
        "no-reply",
        "no_reply",
        "donotreply",
        "do-not-reply",
        "do_not_reply",
    ]
    .iter()
    .any(|p| local.contains(p))
        || ["notification", "mailer-daemon", "bounce"]
            .iter()
            .any(|p| local.starts_with(p))
}

#[cfg(test)]
#[path = "noise_tests.rs"]
mod tests;
