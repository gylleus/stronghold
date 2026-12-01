//! Call control said out loud, caught by Stronghold before anything reaches a dwarf or the
//! King: hanging up, stopping the dwarf, and "put me through to <name>".
//!
//! Only short, whole utterances count, so "stop the test run and rebase" still goes to the
//! dwarf.

/// What an utterance on a call means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    HangUp,
    /// Stop the dwarf's turn (a single Esc).
    Stop,
    /// Connect to the dwarf named by these words (already normalized). `sure`: the words ask
    /// to be put through ("put me through to …"), so a name that matches no dwarf is still a
    /// request for one; after "talk to …" or "call …" only an exact name counts.
    Connect {
        name: String,
        sure: bool,
    },
    /// Anything else: goes to the dwarf.
    Say,
}

/// Hang-up and stop phrases count only up to this many words.
const SHORT: usize = 5;
/// "Put me through to …" counts up to this many words.
const CONNECT_MAX: usize = 9;

const HANG_UPS: &[&str] = &[
    "thats all",
    "that is all",
    "thats all for now",
    "hang up",
    "bye",
    "bye bye",
    "goodbye",
    "end call",
    "end the call",
    "back to the king",
    "go back to the king",
    "take me back to the king",
];

const STOPS: &[&str] = &[
    "stop",
    "wait",
    "hold on",
    "stop stop",
    "wait wait",
    "hold on hold on",
];

/// Words around a phrase that don't change it.
const FILLER: &[&str] = &[
    "ok", "okay", "thanks", "thank", "you", "great", "alright", "cool", "please", "so", "now",
    "then",
];

/// Ways to ask for a dwarf, and whether they surely ask to be put through (rather than, say,
/// "call the API again").
const CONNECT_PREFIXES: &[(&str, bool)] = &[
    ("put me through to", true),
    ("put me through with", true),
    ("connect me to", true),
    ("connect me with", true),
    ("transfer me to", true),
    ("let me talk to", true),
    ("let me talk with", true),
    ("let me speak to", true),
    ("let me speak with", true),
    ("i want to talk to", true),
    ("i want to talk with", true),
    ("can i talk to", true),
    ("can i talk with", true),
    ("talk to", false),
    ("talk with", false),
    ("speak to", false),
    ("speak with", false),
    ("switch to", false),
    ("call", false),
];

/// Lowercase words without punctuation (apostrophes dropped: "that's" → "thats").
pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| *c != '\'' && *c != '’')
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn without_filler(normalized: &str) -> String {
    normalized
        .split(' ')
        .filter(|w| !FILLER.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// What `text` means while on a call.
pub fn on_call(text: &str) -> Intent {
    let n = normalize(text);
    if let Some((name, sure)) = connect_request(&n) {
        return Intent::Connect { name, sure };
    }
    if n.split(' ').count() > SHORT {
        return Intent::Say;
    }
    let core = without_filler(&n);
    if HANG_UPS.contains(&core.as_str()) {
        Intent::HangUp
    } else if STOPS.contains(&core.as_str()) {
        Intent::Stop
    } else {
        Intent::Say
    }
}

/// The name in "put me through to <name>", when that is the whole utterance.
pub fn connect_target(normalized: &str) -> Option<String> {
    connect_request(normalized).map(|(name, _)| name)
}

/// The name in "put me through to <name>" and whether the words surely ask for a dwarf.
fn connect_request(normalized: &str) -> Option<(String, bool)> {
    if normalized.split(' ').count() > CONNECT_MAX {
        return None;
    }
    let core = without_filler(normalized);
    let (rest, sure) = CONNECT_PREFIXES.iter().find_map(|(p, sure)| {
        core.strip_prefix(p)
            .and_then(|r| r.strip_prefix(' '))
            .map(|r| (r, *sure))
    })?;
    let rest = rest.strip_prefix("the dwarf ").unwrap_or(rest);
    (!rest.is_empty()).then(|| (rest.to_owned(), sure))
}

/// Titles in dwarf names ("Sir Quill", "Captain Sluice").
const TITLES: &[&str] = &[
    "sir", "master", "captain", "mr", "mister", "lady", "dame", "lord",
];

fn compact(words: &str) -> String {
    words.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The ways a dwarf may be called by name: its full label, the label without its title, and
/// each longer word of a two- or three-word name.
fn name_keys(label: &str) -> Vec<String> {
    let n = normalize(label);
    let words: Vec<&str> = n.split(' ').filter(|w| !w.is_empty()).collect();
    let mut keys = vec![compact(&n)];
    if words.len() >= 2 && TITLES.contains(&words[0]) {
        keys.push(words[1..].concat());
    }
    if (2..=3).contains(&words.len()) {
        keys.extend(
            words
                .iter()
                .filter(|w| w.len() >= 4 && !TITLES.contains(w))
                .map(|w| (*w).to_owned()),
        );
    }
    keys.retain(|k| !k.is_empty());
    keys
}

/// The one candidate whose name `target` (normalized words) says exactly; `None` when no name
/// or more than one matches.
pub fn match_name<'a, T>(target: &str, candidates: &'a [(T, String)]) -> Option<&'a T> {
    let whole = compact(target);
    if whole.is_empty() {
        return None;
    }
    if let Some(found) = match_compact(&whole, candidates) {
        return Some(found);
    }
    // "Sir Quill" may be said for a dwarf whose label has no title.
    let (first, rest) = target.split_once(' ')?;
    TITLES
        .contains(&first)
        .then(|| match_compact(&compact(rest), candidates))
        .flatten()
}

fn match_compact<'a, T>(wanted: &str, candidates: &'a [(T, String)]) -> Option<&'a T> {
    let mut found = candidates
        .iter()
        .filter(|(_, label)| name_keys(label).iter().any(|k| k == wanted));
    let first = found.next()?;
    found.next().is_none().then_some(&first.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hang_up_and_stop_only_as_short_whole_utterances() {
        for t in [
            "That's all.",
            "OK, that's all, thanks!",
            "Hang up",
            "Back to the King.",
            "Bye.",
            "thank you goodbye",
        ] {
            assert_eq!(on_call(t), Intent::HangUp, "{t}");
        }
        for t in ["Stop!", "Wait.", "hold on", "Okay stop."] {
            assert_eq!(on_call(t), Intent::Stop, "{t}");
        }
        for t in [
            "Stop the test run and rebase.",
            "That's all I wanted to change in the filter, now open the PR.",
            "Wait for CI before merging.",
            "Yes, do that.",
            "",
        ] {
            assert_eq!(on_call(t), Intent::Say, "{t}");
        }
    }

    #[test]
    fn connect_phrases() {
        assert_eq!(
            on_call("Put me through to Sir Quill."),
            Intent::Connect {
                name: "sir quill".into(),
                sure: true
            }
        );
        assert_eq!(
            on_call("Call the API again."),
            Intent::Connect {
                name: "the api again".into(),
                sure: false
            },
            "only an exact name makes this a switch"
        );
        assert_eq!(
            connect_target(&normalize("OK, let me talk to Loom reader please")),
            Some("loom reader".into())
        );
        assert_eq!(connect_target(&normalize("talk to")), None);
        assert_eq!(
            connect_target(&normalize(
                "talk to the search team about how the price filter should treat bundles"
            )),
            None,
            "too long to be a request to connect"
        );
        assert_eq!(
            connect_target(&normalize("Can you check the price filter?")),
            None
        );
    }

    #[test]
    fn names_match_exactly_and_uniquely() {
        let dwarves = vec![
            (1, "Master Loomreader".to_owned()),
            (2, "Captain Sluice".to_owned()),
            (3, "Brokk Freshtally".to_owned()),
            (4, "Self-improving A/B research".to_owned()),
            (5, "Sir Quill".to_owned()),
            (6, "Lady Quill".to_owned()),
        ];
        let find = |said: &str| match_name(&normalize(said), &dwarves).copied();
        assert_eq!(find("Loomreader"), Some(1));
        assert_eq!(find("loom reader"), Some(1), "split by the transcriber");
        assert_eq!(find("Master Loomreader"), Some(1));
        assert_eq!(find("Sluice"), Some(2));
        assert_eq!(find("Captain Sluice"), Some(2));
        assert_eq!(find("Brokk"), Some(3));
        assert_eq!(find("Freshtally"), Some(3));
        assert_eq!(find("self improving a b research"), Some(4));
        assert_eq!(find("Sir Quill"), Some(5));
        assert_eq!(find("Quill"), None, "two dwarves are called Quill");
        assert_eq!(find("research"), None, "not a name");
        assert_eq!(find("Sir"), None);
        assert_eq!(find("the one on the price filter"), None);
    }
}
