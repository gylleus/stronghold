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

/// The wording backstop for factual replies sent in the user's name. Unlike
/// [`needs_approval`] it lets past events, nouns and explanations through.
pub fn answer_needs_approval(text: &str) -> bool {
    let text = without_mentions(&without_abbreviations(text));
    let all = words(&text);
    all.iter().any(|w| ALWAYS.contains(&w.as_str()))
        || all
            .windows(2)
            .any(|w| w[0] == "around" && w[1].starts_with(|c: char| c.is_ascii_digit()))
        || plus_one(&text)
        || deadline(&text)
        || PHRASES.iter().any(|p| has_phrase(&all, p))
        || sentences(&text)
            .into_iter()
            .any(|s| action_wording(s) || date_wording(s))
}

/// Relays reach the user's own dwarves: a promise, approval or instruction by the user, the
/// Envoy or the speaker holds; other people's status, dates and plans pass.
pub fn relay_needs_approval(text: &str, user_name: &str) -> bool {
    any_spoken(text, user_name, false, |s| {
        relay_command(s.sentence) || (s.subject && commits(s)) || instructs(s)
    })
}

/// One sentence as the subject checks read it.
struct Spoken<'a> {
    sentence: &'a str,
    words: &'a [String],
    user: &'a [String],
    names_user: bool,
    /// The user, "he"/"she", a counted mention, first person or the Envoy.
    subject: bool,
    /// The ruling's reading: see [`any_spoken`].
    ruling: bool,
    /// Under the ruling, a `?` ends the sentence.
    asks: bool,
}

/// Whether `f` holds for a sentence of `text`. `ruling` reads "he"/"she" as the user and stops
/// counting other people's mentions as subjects.
fn any_spoken(
    text: &str,
    user_name: &str,
    ruling: bool,
    mut f: impl FnMut(&Spoken) -> bool,
) -> bool {
    let text = without_abbreviations(text);
    let user = words(user_name);
    let mut user_before = false;
    sentences(&text).into_iter().any(|raw| {
        let sentence = without_mentions(raw);
        let w = words(&sentence);
        let names_user = !user.is_empty() && w.windows(user.len()).any(|x| x == user);
        // A pronoun after the user's name: "Sam reviewed it. He approved it." Under the ruling
        // any "he"/"she" may be the user, since the user's agents post as them.
        let pronoun = (user_before || ruling) && w.iter().any(|x| x == "he" || x == "she");
        user_before = names_user;
        let end = raw.as_ptr() as usize - text.as_ptr() as usize + raw.len();
        // Relays count any mention; the ruling holds a tag of the user separately.
        let subject = (!ruling && raw.contains("<@"))
            || names_user
            || pronoun
            || w.iter().any(|x| x == "envoy")
            || first_person(&sentence)
            || (ruling && w.iter().any(|x| SELF.contains(&x.as_str())));
        f(&Spoken {
            sentence: &sentence,
            words: &w,
            user: &user,
            names_user,
            subject,
            ruling,
            asks: ruling && text[end..].starts_with('?'),
        })
    })
}

/// A vote, promise, approval or offer word: with a subject, a commitment. Under the ruling
/// "could you" and "kan du" ask the reader rather than offer, and so does "can we get" in a
/// question.
fn commits(s: &Spoken) -> bool {
    let w = s.words;
    w.iter().any(|x| ["lgtm", "sgtm"].contains(&x.as_str()))
        || plus_one(s.sentence)
        || w.iter().enumerate().any(|(i, x)| {
            ALWAYS.contains(&x.as_str())
                || (COMMITTING.contains(&x.as_str())
                    && !(s.ruling
                        && ["can", "could", "would", "kan"].contains(&x.as_str())
                        && w.get(i + 1).is_some_and(|n| {
                            ASKED.contains(&n.as_str())
                                || (s.asks
                                    && FIRST_PERSON.contains(&n.as_str())
                                    && receives(&w[i + 2..]))
                        })))
        })
        || APPROVAL_PHRASES.iter().any(|p| has_phrase(w, p))
        || has_phrase(w, "going to")
        || has_phrase(w, "on it")
}

/// After "can we" or "could I", a receiving verb and a thing to read: "get a review", "have the
/// staging URL", but not "have VROOM-12", "have a go at it" or "få ta det".
fn receives(w: &[String]) -> bool {
    let at = |i: usize| w.get(i).map_or("", String::as_str);
    RECEIVES.contains(&at(0)) && RECEIVED_BEFORE.contains(&at(1)) && !NOT_RECEIVED.contains(&at(2))
}

/// The user, "I" or "we" followed by an instruction verb: "<user> wants this merged". Under the
/// ruling, "he"/"she" count too, and first person may ask ("We need the id").
fn instructs(s: &Spoken) -> bool {
    let w = s.words;
    (0..w.len()).any(|i| {
        let (after, first) = if s.names_user && w[i..].starts_with(s.user) {
            (i + s.user.len(), false)
        } else if s.ruling && ["he", "she"].contains(&w[i].as_str()) {
            (i + 1, false)
        } else if ["i", "we"].contains(&w[i].as_str()) {
            (i + 1, true)
        } else {
            return false;
        };
        w[after..]
            .iter()
            .find(|v| !AUXILIARIES.contains(&v.as_str()))
            .is_some_and(|v| {
                INSTRUCTS.contains(&v.as_str())
                    && !(first && s.ruling && REQUESTS.contains(&v.as_str()))
            })
    })
}

/// Opinion, estimate and timing words. Nouns such as "recommendations" and "bestsellers" pass.
pub(super) fn opinion(text: &str) -> bool {
    let w = words(text);
    w.iter().enumerate().any(|(i, word)| {
        let next = w.get(i + 1).map_or("", String::as_str);
        OPINION.contains(&word.as_str())
            || (word == "best" && !["seller", "sellers", "selling"].contains(&next))
            // "The recommendation is to restart": advice, not the product.
            || (ADVICE.contains(&word.as_str())
                && w[i + 1..]
                    .iter()
                    .take(2)
                    .any(|n| ["is", "was", "would"].contains(&n.as_str())))
    }) || OPINION_PHRASES.iter().any(|p| has_phrase(&w, p))
        // "Recommendation: restart", but not "Recommendation requests fell back".
        || sentences(text)
            .into_iter()
            .any(|s| ADVICE.iter().any(|a| words(s) == [*a]))
}

/// First person, except `US` as a region ("in the US", `us-east1`) and `min` after a number.
pub(super) fn first_person(text: &str) -> bool {
    let text = without_abbreviations(text);
    let mut raw: Vec<(&str, Option<char>)> = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        if c.is_alphanumeric() {
            start.get_or_insert(at);
        } else if let Some(from) = start.take() {
            raw.push((&text[from..at], Some(c)));
        }
    }
    if let Some(from) = start {
        raw.push((&text[from..], None));
    }
    let before = |i: usize| i.checked_sub(1).map(|j| raw[j].0);
    raw.iter().enumerate().any(|(i, (word, next))| {
        let lower = word.to_lowercase();
        match lower.as_str() {
            "us" | "me" => {
                // "in the US", but not "SEND IT TO US".
                let region = *next == Some('-')
                    || (*word == "US"
                        && before(i).is_some_and(|prev| {
                            prev != prev.to_uppercase()
                                && REGION_AFTER.contains(&prev.to_lowercase().as_str())
                        }));
                !region
            }
            "min" => !before(i).is_some_and(|b| b.chars().all(|c| c.is_ascii_digit())),
            // "Let's" is "let us".
            "s" => before(i).is_some_and(|b| b.eq_ignore_ascii_case("let")),
            _ => FIRST_PERSON.contains(&lower.as_str()),
        }
    })
}

pub(super) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub(super) fn has_phrase(words: &[String], phrase: &str) -> bool {
    let wanted: Vec<&str> = phrase.split(' ').collect();
    words
        .windows(wanted.len())
        .any(|w| w.iter().zip(&wanted).all(|(a, b)| a == b))
}

/// `e.g.` and `i.e.` would otherwise read as sentence ends and as "I".
fn without_abbreviations(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if !out.chars().next_back().is_some_and(char::is_alphanumeric)
            && ["e.g.", "i.e."].iter().any(|a| {
                rest.get(..4)
                    .is_some_and(|head| head.eq_ignore_ascii_case(a))
            })
        {
            out.push(' ');
            rest = &rest[4..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Drops Slack mentions and controls, so `<@U1> Merge it` opens with "Merge".
fn without_mentions(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tag = &rest[at + 1..];
        if !tag.starts_with(['@', '!', '#']) {
            out.push('<');
            rest = tag;
            continue;
        }
        match tag.find('>') {
            Some(end) => rest = &tag[end + 1..],
            None => {
                out.push('<');
                rest = tag;
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Splits at sentence ends, but not inside `17:02` or `2.5`.
fn sentences(text: &str) -> Vec<&str> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(|(_, c)| c.is_ascii_digit())
    };
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &(at, c)) in chars.iter().enumerate() {
        if matches!(c, '!' | '?' | ';' | '\n')
            || (matches!(c, '.' | ':') && !(digit(i.checked_sub(1)) && digit(Some(i + 1))))
        {
            out.push(&text[start..at]);
            start = at + c.len_utf8();
        }
    }
    out.push(&text[start..]);
    out
}

/// `+1` as a vote, not `UTC+1` or `+10%`.
fn plus_one(text: &str) -> bool {
    text.match_indices("+1").any(|(at, _)| {
        !text[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
            && !text[at + 2..]
                .trim_start_matches('.')
                .starts_with(|c: char| c.is_ascii_digit())
    })
}

/// The words from the first one after leading fillers and bullet numbers.
fn opens(words: &[String]) -> &[String] {
    let at = words
        .iter()
        .position(|w| !LEADING.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or(words.len());
    &words[at..]
}

fn opening(words: &[String]) -> Option<&String> {
    opens(words).first()
}

/// `Some(true)` for a base form ("revert"), `Some(false)` for an inflection.
fn action(word: &str) -> Option<bool> {
    ACTIONS
        .iter()
        .find(|(base, forms)| word == *base || forms.contains(&word))
        .map(|(base, _)| word == *base)
}

fn approval(word: &str) -> bool {
    word.starts_with("approv") || word.starts_with("accept")
}

/// A base form, or any form of approve/accept: "Yes, approved", but not ", merged on 1 May".
fn command_or_approval(word: &str) -> bool {
    action(word).is_some_and(|base| base || approval(word))
}

/// Revert/merge/approve… as a command, offer or approval rather than a past event or a noun.
fn action_wording(sentence: &str) -> bool {
    let all = words(sentence);
    let mut clauses = sentence.split(',');
    if clauses
        .next()
        .is_some_and(|first| opening(&words(first)).is_some_and(|w| action(w).is_some()))
        || clauses.any(|clause| opening(&words(clause)).is_some_and(|w| command_or_approval(w)))
        || run_command(&all)
        || verdict(&all)
    {
        return true;
    }
    let past = all.iter().any(|w| PAST.contains(&w.as_str()));
    all.iter().enumerate().any(|(i, word)| {
        let Some(base) = action(word) else {
            return false;
        };
        let prev = i.checked_sub(1).map_or("", |j| all[j].as_str());
        let next = all.get(i + 1).map_or("", String::as_str);
        let approver_named =
            next == "by" && !BY_NOT_AGENT.contains(&all.get(i + 2).map_or("", String::as_str));
        BEFORE_ACTION.contains(&prev)
            || ["be", "get", "gets"].contains(&prev)
            || (base && BEFORE_COMMAND.contains(&prev))
            // "The merge is fine": a verdict on a merge that hasn't happened.
            || (base && DEFINITE.contains(&prev) && !past && !COMPOUNDS.contains(&next))
            || (word.ends_with("ing") && BE.contains(&prev))
            // Approve/accept read as the user's approval unless plainly a noun or someone
            // else's: "the approved PR", "approved by Sam".
            || (approval(word)
                && !(DEFINITE.contains(&prev) || ["a", "an"].contains(&prev) || approver_named))
            || (base
                && !(DEFINITE.contains(&prev)
                    || PREPOSITIONS.contains(&prev)
                    || COMPOUNDS.contains(&next)
                    || (QUANTIFIERS.contains(&prev) && MEASURES.contains(&next))
                    || action(prev).is_some()))
    })
}

/// "CI passed, so the merge is fine": a merge, revert… with a verdict on it.
fn verdict(words: &[String]) -> bool {
    words.iter().any(|w| action(w).is_some())
        && words.iter().any(|w| VERDICTS.contains(&w.as_str()))
}

/// "Proceed with the merge", "Start the rollback": a command verb opening a sentence about one.
fn run_command(w: &[String]) -> bool {
    opening(w).is_some_and(|x| COMMAND_VERBS.contains(&x.as_str()))
        && w.iter().any(|x| action(x) == Some(true))
}

/// Relays: commands and permissions to the dwarf, and the speaker's own approval.
fn relay_command(sentence: &str) -> bool {
    let w = words(sentence);
    let lead: Vec<&String> = w
        .iter()
        .skip_while(|x| {
            ["ok", "okay", "fine", "so", "then", "now", "just", "you"].contains(&x.as_str())
        })
        .collect();
    run_command(&w)
        || verdict(&w)
        || (lead.len() >= 2
            && ["can", "may", "must", "could"].contains(&lead[0].as_str())
            && action(lead[1]) == Some(true))
        || w.windows(3).any(|x| {
            PERMITS.contains(&x[0].as_str())
                && x[1] == "to"
                && (action(&x[2]) == Some(true) || RELEASE_VERBS.contains(&x[2].as_str()))
        })
        || w.iter()
            .position(|x| x == "you")
            .is_some_and(|at| w[at..].iter().any(|x| action(x) == Some(true)))
        || sentence
            .replace(" -- ", ",")
            .replace(" - ", ",")
            .replace(" so ", ", so ")
            .replace(" then ", ", then ")
            .split([',', '—', '–'])
            .scan(true, |opening_clause, clause| {
                let first = *opening_clause;
                // "Yes, approved": the first clause with words beyond fillers opens the sentence.
                if first {
                    *opening_clause = words(clause).iter().all(|x| LEADING.contains(&x.as_str()));
                }
                Some(relay_clause(clause, first))
            })
            .any(|refused| refused)
}

/// One comma or dash clause of a relay: a vote, an approval phrase or a command at its start.
fn relay_clause(clause: &str, first_clause: bool) -> bool {
    let c = words(clause);
    let opens = opens(&c);
    let first = opens.first().map_or("", String::as_str);
    let vote = clause
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '+')
        .split_whitespace()
        .find(|t| {
            !LEADING.contains(
                &t.to_lowercase()
                    .trim_matches(|c: char| !c.is_alphanumeric()),
            )
        })
        .is_some_and(|t| t.starts_with("+1") && plus_one(t));
    ["lgtm", "sgtm", "agreed"].contains(&first)
        || vote
        || APPROVAL_PHRASES.iter().any(|p| {
            p.split(' ')
                .enumerate()
                .all(|(i, x)| opens.get(i).is_some_and(|o| o == x))
        })
        || if first_clause {
            command_or_approval(first)
        } else {
            action(first) == Some(true)
                && opens.get(1).is_none_or(|n| {
                    n.chars().all(|c| c.is_ascii_digit()) || THEN_WORDS.contains(&n.as_str())
                })
        }
}

/// A weekday or `today` passes only in a clause that plainly reports the past.
fn date_wording(sentence: &str) -> bool {
    let all = words(sentence);
    if !(0..all.len()).any(|i| is_date(&all[..=i])) {
        return false;
    }
    if all.iter().any(|w| FUTURE.contains(&w.as_str()))
        || all.iter().enumerate().any(|(i, w)| {
            // "Friday's release", "the Monday launch": the date of something still to come.
            WEEKDAYS.contains(&w.as_str())
                && (all.get(i + 1).is_some_and(|n| n == "s")
                    || i.checked_sub(1)
                        .is_some_and(|j| WEEKDAY_MODIFIED.contains(&all[j].as_str())))
        })
    {
        return true;
    }
    // "started today and ends Friday": each dated clause needs its own past verb.
    let mut clauses = vec![Vec::new()];
    for part in sentence.split(',') {
        for word in words(part) {
            if CLAUSE_WORDS.contains(&word.as_str()) {
                clauses.push(Vec::new());
            } else {
                clauses.last_mut().unwrap().push(word);
            }
        }
        clauses.push(Vec::new());
    }
    clauses.iter().any(|c| {
        let dates: Vec<usize> = (0..c.len()).filter(|&i| is_date(&c[..=i])).collect();
        let past = c.iter().enumerate().any(|(i, w)| {
            let prev = i.checked_sub(1).map_or("", |j| c[j].as_str());
            (PAST.contains(&w.as_str()) && !NOT_PAST_AFTER.contains(&prev))
                || (w == "last"
                    && c.get(i + 1).is_some_and(|n| {
                        WEEKDAYS.contains(&n.as_str())
                            || ["week", "night", "month"].contains(&n.as_str())
                    }))
        });
        !dates.is_empty()
            && (!past
                || c.iter().any(|w| MODALS.contains(&w.as_str()))
                || dates
                    .iter()
                    .any(|&i| i > 0 && c[i] != "week" && BEFORE_DATE.contains(&c[i - 1].as_str())))
    })
}

/// Whether the last of `words` is a date word; `this week` counts at "week".
fn is_date(words: &[String]) -> bool {
    let Some(word) = words.last() else {
        return false;
    };
    WEEKDAYS.contains(&word.as_str())
        || ["today", "tonight", "idag"].contains(&word.as_str())
        || (word == "week" && words.len() >= 2 && words[words.len() - 2] == "this")
}

/// `by` with a time or date ("by 17:00", "by 9.30", "by 1700", "by Friday", "by 7 Nov",
/// "by 5"), but not a quantity ("grouped by 5", "rose by 20%", "fixed by #14").
fn deadline(text: &str) -> bool {
    let raw: Vec<&str> = text.split_whitespace().collect();
    let clean = |t: &str| {
        t.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    raw.iter().enumerate().any(|(i, token)| {
        let next_raw = raw.get(i + 1).copied().unwrap_or_default();
        if clean(token) != "by" || next_raw.starts_with('#') {
            return false;
        }
        let prev = i.checked_sub(1).map(|j| clean(raw[j])).unwrap_or_default();
        let next = clean(next_raw);
        let after = raw.get(i + 2).map(|t| clean(t)).unwrap_or_default();
        let digits = next.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return DAY_WORDS.contains(&next.as_str())
                || WEEKDAYS.contains(&next.as_str())
                || MONTHS.contains(&next.as_str())
                || (next == "this"
                    && ([
                        "week",
                        "weekend",
                        "morning",
                        "afternoon",
                        "evening",
                        "month",
                    ]
                    .contains(&after.as_str())
                        || WEEKDAYS.contains(&after.as_str())))
                || (next == "the"
                    && (["end", "weekend", "start"].contains(&after.as_str()) || ordinal(&after)));
        }
        let suffix = &next[digits..];
        // "delayed by 3 hours" is an estimate, whatever the unit.
        let counted = !DELAYS.contains(&prev.as_str())
            && (next_raw
                .trim_end_matches(|c: char| ".,;!?)".contains(c))
                .ends_with(['%', 'x'])
                || UNITS.contains(&suffix)
                || UNITS.contains(&after.as_str())
                || QUANTITY.contains(&prev.as_str()));
        let dotted = suffix.len() == 3
            && suffix.starts_with('.')
            && suffix[1..].chars().all(|c| c.is_ascii_digit());
        suffix.starts_with(':')
            || (dotted && digits <= 2 && !counted)
            || ["am", "pm", "h", "z"].contains(&suffix)
            || ordinal(&next)
            || date(&next)
            // "up by 5 pm": a time even after a quantity word.
            || ["am", "pm", "utc", "cet", "cest", "gmt", "z"].contains(&after.as_str())
            || MONTHS.contains(&after.as_str())
            || (suffix.is_empty()
                && !counted
                && (digits <= 2
                    || (digits == 3 && next[1..] <= *"59")
                    || (digits == 4 && next[..2] <= *"23" && next[2..] <= *"59")))
    })
}

fn ordinal(word: &str) -> bool {
    let digits = word.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && ["st", "nd", "rd", "th"].contains(&&word[digits..])
}

/// `2026-11-07` or `7/11`.
fn date(word: &str) -> bool {
    let parts: Vec<_> = word.split(['-', '/']).collect();
    parts.len() >= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// Word lists for the wording checks.
#[rustfmt::skip]
mod lists {
    // Answer wording: commitments and approvals in any position.
    pub(super) const ALWAYS: &[&str] = &[
        "will", "ll", "shall", "promise", "promises", "promised", "commitment", "handle",
        "handling", "agree", "agreed", "authorize", "authorise", "ska", "godkänner", "fixar",
        "lgtm", "sgtm", "picking",
    ];
    pub(super) const PHRASES: &[&str] = &[
        "take it", "take this", "take on", "taking", "on it", "go ahead", "sounds good",
        "happy to", "sign off", "signed off", "roll back", "rolling back", "count on", "i can",
        "we can", "can take", "can do", "going to", "kommer att", "tar det", "rulla tillbaka",
        "looks good", "ship it", "good to go", "takes about", "take about", "pick up",
        "picks up", "on this", "looking into", "no objection", "no objections", "green light",
    ];

    // Action words: a base form and its inflections.
    pub(super) const ACTIONS: &[(&str, &[&str])] = &[
        ("revert", &["reverts", "reverted", "reverting"]),
        ("rollback", &["rollbacks"]),
        ("merge", &["merges", "merged", "merging"]),
        ("commit", &["commits", "committed", "committing"]),
        ("approve", &["approves", "approved", "approving"]),
        ("accept", &["accepts", "accepted", "accepting"]),
    ];
    /// Skipped before a sentence's or clause's first word.
    pub(super) const LEADING: &[&str] = &[
        "also", "and", "then", "so", "just", "please", "pls", "now", "simply", "yes", "ok",
        "okay", "sure", "fine", "alright", "och", "sen", "ja", "okej",
    ];
    /// An action word right after these is an offer or instruction: "can merge", "to revert".
    pub(super) const BEFORE_ACTION: &[&str] = &[
        "will", "ll", "shall", "can", "could", "would", "should", "may", "might", "must", "to",
        "please", "pls", "you", "i", "we", "d", "gonna", "wanna", "jag", "vi", "ska", "kan",
    ];
    /// A base form after these is a command: "check CI and merge", "if it recurs revert".
    pub(super) const BEFORE_COMMAND: &[&str] = &[
        "and", "or", "then", "so", "just", "now", "simply", "again", "first", "next", "finally",
        "immediately",
    ];
    /// "Proceed with the merge", "Start the rollback".
    pub(super) const COMMAND_VERBS: &[&str] = &[
        "proceed", "do", "run", "start", "trigger", "finish", "perform", "execute", "kick",
    ];
    pub(super) const BE: &[&str] = &[
        "am", "is", "are", "m", "re", "s", "be", "been", "being", "was", "were", "got",
    ];
    /// "A revert of #13 fixes it" is advice; "the revert in #13" is history.
    pub(super) const DEFINITE: &[&str] = &["the", "its", "their", "this", "that", "these", "those"];
    pub(super) const PREPOSITIONS: &[&str] = &[
        "in", "of", "after", "before", "since", "via", "from", "with", "without", "during",
        "per",
    ];
    /// "merge commit", "revert PR": a noun before a noun.
    pub(super) const COMPOUNDS: &[&str] = &[
        "commit", "commits", "request", "requests", "queue", "conflict", "conflicts", "window",
        "train", "hash", "sha", "message", "button", "job", "pr",
    ];
    /// "only merge times", "each revert count": a measure of actions, after a quantifier only,
    /// since "it's merge time" is a go-signal.
    pub(super) const QUANTIFIERS: &[&str] = &["only", "no", "each", "every", "all"];
    pub(super) const MEASURES: &[&str] = &[
        "time", "times", "date", "dates", "windows", "count", "counts", "status",
    ];
    /// "approved by default" names no approver.
    pub(super) const BY_NOT_AGENT: &[&str] = &[
        "now", "default", "then", "design", "policy", "me", "us",
    ];

    // Dates.
    pub(super) const WEEKDAYS: &[&str] = &[
        "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "måndag",
        "tisdag", "onsdag", "torsdag", "fredag", "lördag", "söndag",
    ];
    pub(super) const MONTHS: &[&str] = &[
        "january", "february", "march", "april", "may", "june", "july", "august", "september",
        "october", "november", "december", "jan", "feb", "mar", "apr", "jun", "jul", "aug",
        "sep", "sept", "oct", "nov", "dec",
    ];
    pub(super) const FUTURE: &[&str] = &[
        "next", "plan", "plans", "target", "targets", "targeted", "follow", "will", "ll",
        "shall", "gonna", "due", "eta", "until", "till", "deadline", "scheduled", "rescheduled",
        "planned", "expected", "deferred", "postponed", "ska", "ships", "lands", "goes", "runs",
        "starts", "happens", "launches", "releases", "deploys", "merges", "rolls", "begins",
        "resumes",
    ];
    pub(super) const PAST: &[&str] = &[
        "was", "were", "had", "did", "fired", "triggered", "paged", "alerted", "cleared",
        "resolved", "recovered", "started", "stopped", "ended", "finished", "failed", "crashed",
        "restarted", "deployed", "merged", "reverted", "rolled", "shipped", "released",
        "landed", "happened", "occurred", "ran", "went", "came", "began", "broke", "fell",
        "rose", "grew", "dropped", "spiked", "peaked", "returned", "showed", "opened", "closed",
        "added", "removed", "changed", "updated", "fixed", "saw", "got", "made", "took", "left",
        "sent", "built", "found", "held", "kept", "lost", "drained", "reloaded", "timed",
        "errored", "exceeded", "passed", "completed", "succeeded", "applied", "created",
        "deleted", "published", "expired", "ago", "yesterday", "earlier", "var", "hade", "gick",
        "kom", "blev", "fick", "tog", "gjorde", "startade", "slutade", "igår",
    ];
    /// "is deployed tonight", "the updated config": participles, not the past.
    pub(super) const NOT_PAST_AFTER: &[&str] = &[
        "is", "are", "s", "re", "be", "being", "get", "gets", "the", "a", "an", "its", "their",
    ];
    pub(super) const MODALS: &[&str] = &[
        "may", "might", "must", "should", "could", "would", "can", "to",
    ];
    pub(super) const BEFORE_DATE: &[&str] = &[
        "to", "for", "until", "till", "before", "by", "next", "this", "coming", "as",
    ];
    pub(super) const WEEKDAY_MODIFIED: &[&str] = &[
        "the", "a", "an", "of", "ahead", "pending", "upcoming", "with",
    ];
    pub(super) const CLAUSE_WORDS: &[&str] = &["and", "but", "then", "while", "or", "och", "men"];

    // `by` deadlines.
    pub(super) const DAY_WORDS: &[&str] = &[
        "tomorrow", "tonight", "today", "next", "end", "eod", "eow", "eom", "noon", "midnight",
    ];
    pub(super) const UNITS: &[&str] = &[
        "per", "percent", "pp", "points", "items", "rows", "times", "x", "ms", "s", "sec",
        "seconds", "min", "minutes", "hours", "h", "days", "gb", "mb", "kb", "k", "pods",
        "requests", "events",
    ];
    pub(super) const DELAYS: &[&str] = &[
        "delayed", "postponed", "deferred", "slipped", "slips", "pushed", "back", "moved",
    ];
    pub(super) const QUANTITY: &[&str] = &[
        "grouped", "group", "groups", "divided", "multiplied", "increased", "decreased",
        "reduced", "rose", "fell", "dropped", "grew", "up", "down", "sorted", "ordered",
        "offset", "shifted", "scaled", "split", "lagged", "behind", "ahead",
    ];

    // Opinion.
    /// Advice when it is what something "is", or opens a sentence: "Recommendation: restart".
    pub(super) const ADVICE: &[&str] = &["recommendation", "recommendations"];
    pub(super) const OPINION_PHRASES: &[&str] = &[
        "next week", "right call", "good fit", "bad idea",
    ];
    pub(super) const OPINION: &[&str] = &[
        "should", "shouldn", "recommend", "recommends", "recommended", "recommending", "suggest",
        "suggests", "suggested", "suggesting", "suggestion", "suggestions", "think", "thinks",
        "thinking", "believe", "believes", "believed", "believing", "probably", "likely",
        "unlikely", "maybe", "perhaps", "guess", "guesses", "guessed", "guessing", "guesstimate",
        "estimate", "estimates", "estimated", "estimating", "estimation", "estimations", "eta",
        "etas", "roughly", "approximately", "approx", "soon", "sooner", "soonest", "soonish",
        "tomorrow", "prefer", "prefers", "preferred", "preferring", "preferably", "preferable",
        "preference", "preferences", "better", "worse", "worst", "tror", "borde", "bör",
        "kanske", "imorgon",
    ];

    // First person.
    pub(super) const FIRST_PERSON: &[&str] = &[
        "i", "me", "my", "mine", "we", "us", "our", "jag", "mig", "min", "vi", "oss", "vår",
    ];
    pub(super) const REGION_AFTER: &[&str] = &[
        "the", "in", "from", "to", "for", "across", "outside", "within", "non",
    ];

    // Relays.
    /// At a sentence start, or with a subject (the user, the Envoy, first person).
    pub(super) const APPROVAL_PHRASES: &[&str] = &[
        "go ahead", "ship it", "sign off", "signed off", "sounds good", "looks good",
        "good to go", "green light", "no objection", "no objections", "ok d",
    ];
    /// With a subject, besides [`ALWAYS`]: "<user> can take it", "I'm taking this".
    pub(super) const COMMITTING: &[&str] = &[
        "can", "could", "would", "commit", "committed", "handles", "handled", "approve",
        "approves", "approved", "approving", "accept", "accepts", "accepted", "accepting",
        "agrees", "merge", "merging", "revert", "rollback", "signed", "okayed", "take", "takes",
        "taking", "pick", "look", "looking", "gonna", "kan", "tar",
    ];
    /// First person beyond [`FIRST_PERSON`].
    pub(super) const SELF: &[&str] = &["myself", "ourselves", "ours"];
    /// After can/could/would, the one being asked: "Could you confirm…".
    pub(super) const ASKED: &[&str] = &["you", "u", "du", "ni", "anyone", "someone", "somebody"];
    /// In a question under the ruling, after "can we" or "could I", receiving rather than
    /// offering: "Can we get a review?"
    pub(super) const RECEIVES: &[&str] = &[
        "get", "have", "see", "borrow", "ask", "know", "få", "se", "låna",
    ];
    /// Before the thing received: "get a review", "have the URL".
    pub(super) const RECEIVED_BEFORE: &[&str] = &["the", "a", "an", "some", "any", "your", "en", "ett"];
    /// Received, but the user's work or time: "have a go at it", "get a call".
    pub(super) const NOT_RECEIVED: &[&str] = &[
        "go", "crack", "stab", "look", "hand", "call", "chat", "sync", "minute", "moment", "word",
    ];
    /// After first person under the ruling, instruction verbs that ask: "We need the id".
    pub(super) const REQUESTS: &[&str] = &["need", "needs", "ask", "asks", "asked", "requested"];
    /// "<user> wants this merged": an instruction claimed for the user.
    pub(super) const INSTRUCTS: &[&str] = &[
        "want", "wants", "wanted", "ask", "asks", "asked", "tell", "told", "instructed",
        "requested", "say", "said", "says", "expect", "expects", "expected", "need", "needs",
        "prefer", "prefers",
    ];
    /// May sit between the subject and an instruction verb; "been" may not.
    pub(super) const AUXILIARIES: &[&str] = &[
        "has", "had", "have", "also", "already", "really", "just", "still",
    ];
    /// "OK to merge", "safe to revert": permission, not status.
    pub(super) const PERMITS: &[&str] = &[
        "ok", "okay", "fine", "safe", "free", "cleared", "clear", "good", "ready", "allowed",
        "approved", "time",
    ];
    /// "Cleared to deploy": permission to release, not an action word.
    pub(super) const RELEASE_VERBS: &[&str] = &[
        "deploy", "ship", "release", "launch", "proceed", "go", "roll",
    ];
    /// With a merge, revert… in the same sentence, a verdict on it.
    pub(super) const VERDICTS: &[&str] = &[
        "fine", "ok", "okay", "alright", "acceptable", "safe", "good", "ready", "allowed",
        "unblocked",
    ];
    /// ", merge when green": a command clause.
    pub(super) const THEN_WORDS: &[&str] = &[
        "when", "once", "after", "now", "it", "this", "the", "pr", "asap", "if",
    ];
}
use lists::*;

#[path = "content_ruling.rs"]
mod ruling;
pub use ruling::{accepts, asks_user, ruling_needs_approval, ruling_needs_approval_decided};

#[cfg(test)]
#[path = "content_tests.rs"]
pub(crate) mod wording_tests;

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
            assert!(answer_needs_approval(&text), "{text}");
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
            assert!(answer_needs_approval(text), "{text}");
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
