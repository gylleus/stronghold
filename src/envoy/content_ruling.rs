//! The hard rule under the user's ruling: what holds an automatic send whatever its label.

use super::*;

/// Commitments, decisions, opinions and times in the user's name, bare answers, tags of the user
/// and disguised text hold. Returns why. Questions and named third parties' plans skip the word
/// lists, as do factual thing subjects; claims of the user's approvals still hold.
pub fn ruling_needs_approval(text: &str, user_name: &str, user_id: &str) -> Option<&'static str> {
    ruling_check(text, user_name, user_id, false)
}

/// Only for callers with a verified user decision: prior approvals may be reported as facts.
pub fn ruling_needs_approval_decided(
    text: &str,
    user_name: &str,
    user_id: &str,
) -> Option<&'static str> {
    ruling_check(text, user_name, user_id, true)
}

fn ruling_check(text: &str, user_name: &str, user_id: &str, decided: bool) -> Option<&'static str> {
    // "Karl Lind": "Karl" or "Lind" alone names the user too, capitalised or uppercase ("CI is
    // green" doesn't name "Sam Green"); initials and particles never do.
    let parts: Vec<&str> = user_name.split_whitespace().collect();
    let words = tokens(text);
    let name_part = |part: &&str| {
        part.chars().count() > 2
            && !part.ends_with('.')
            && !PARTICLES.contains(&part.to_lowercase().as_str())
    };
    let parts: Vec<&str> = if parts.len() > 1 && user_name != crate::user::FALLBACK {
        parts.into_iter().filter(name_part).collect()
    } else {
        Vec::new()
    };
    let approval_users: Vec<_> = std::iter::once(user_name)
        .chain(parts.iter().copied())
        .map(self::words)
        .collect();
    std::iter::once(user_name)
        .chain(parts.into_iter().filter(|part| {
            words.iter().any(|t| {
                (capitalised(t.raw) || t.raw == t.raw.to_uppercase())
                    && t.lower == part.to_lowercase()
            })
        }))
        .find_map(|name| hard_rule(text, name, user_id, decided, &approval_users))
}

fn hard_rule(
    text: &str,
    user_name: &str,
    user_id: &str,
    decided: bool,
    approval_users: &[Vec<String>],
) -> Option<&'static str> {
    // Look-alike letters ("аgreed") and hidden marks defeat the word lists.
    if disguised(text) {
        return Some("answer contains hidden or look-alike characters");
    }
    if !user_id.is_empty()
        && (text.contains(&format!("<@{user_id}>")) || text.contains(&format!("<@{user_id}|")))
    {
        return Some("answer tags the user");
    }
    // Keycaps and variation selectors would hide digits from the time check: "1️⃣5️⃣:0️⃣0️⃣".
    let text = text.replace(['\u{fe0f}', '\u{20e3}'], "");
    // "#12 merged" names a PR, so "merged" is not an opening command.
    let text = pr_refs(&text);
    let read = Reading::new(&text, user_name, user_id, decided, approval_users);
    if read.commits || answer_needs_approval(&read.own) || offered(&text) {
        return Some("answer contains commitment wording");
    }
    if read.proposes || sentences(&read.own).into_iter().any(timed) {
        return Some("answer contains a time that is not in the past");
    }
    if opinion(&read.opinions) || uncertain(&text) {
        return Some("answer contains opinion, uncertainty or promise wording");
    }
    if answers(&read.answers, user_name) {
        return Some("answer is a bare yes, no or vote");
    }
    if speaks_for(&read.spoken, user_name) {
        return Some("answer speaks for the user");
    }
    None
}

/// The message by who speaks in each clause: the user (or no one), a question, or a named third
/// party.
struct Reading {
    /// Bare answers and commands, with factual noun labels removed.
    answers: String,
    /// For the word lists: questions, third parties and factual descriptions blanked.
    own: String,
    /// For [`speaks_for`]: third parties blanked.
    spoken: String,
    /// For [`opinion`]: [`QUESTION_ASKS`] blanked from questions ("Any ETA on #34?"), and
    /// "should" where it opens one ("Should I rebase #12?").
    opinions: String,
    /// A question with no subject has commitment wording: "On it?", "Rolling back #12 now?".
    commits: bool,
    /// A question puts a time or date to anyone but a thing or a third party: "Free at 14:00 to
    /// pair?", "Should we ship Friday?"; "Is the freeze still at 18:00?" asks.
    proposes: bool,
}

/// Who speaks in a clause.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A statement by the user or no one.
    Says,
    /// A question with its subject: "Is the freeze still at 18:00?", "Can we…".
    Asks,
    /// A question with no subject: "Any ETA on #34?", the "OK" of "We'll ship Friday, OK?".
    Short,
    /// An auxiliary with no subject after it, the user's: "Will do", "Can take it".
    Elided,
}

impl Reading {
    fn new(
        text: &str,
        user_name: &str,
        user_id: &str,
        decided: bool,
        approval_users: &[Vec<String>],
    ) -> Self {
        let text = without_abbreviations(text);
        let user = words(user_name);
        let mut own = text.clone().into_bytes();
        let mut spoken = own.clone();
        let mut opinions = own.clone();
        let mut answers = own.clone();
        let (mut proposes, mut commits) = (false, false);
        // Someone else is named before the clause at hand, and the user isn't.
        let (mut other, mut user_seen) = (false, false);
        for (sentence, asks) in asked_sentences(&text) {
            let mut factual = false;
            let sentence_tokens = tokens(sentence);
            let change_question = asks
                && !personal(sentence, &sentence_tokens, &user)
                && subject(&sentence_tokens).is_some_and(|i| ref_word(&sentence_tokens[i].lower));
            let base = sentence.as_ptr() as usize - text.as_ptr() as usize;
            // Someone's time is asked for anywhere in the sentence: "…, for me to join?"
            let asked_for = first_person(sentence)
                || tokens(sentence).iter().any(|x| {
                    let w = x.lower.as_str();
                    ["you", "your", "u"].contains(&w)
                        || ACCEPTS.contains(&w)
                        || user.contains(&x.lower)
                });
            for (span, kind) in clauses(sentence, asks) {
                let clause = &sentence[span.clone()];
                let t = tokens(clause);
                let at = base + span.start..base + span.end;
                let approval_tail = change_question && words(clause) == ["ok", "to", "merge"];
                let question = matches!(kind, Kind::Asks | Kind::Short) || approval_tail;
                let reference = sentence[..span.start].ends_with('(') && commit_reference(&t);
                let approved = past_approval(clause, &t, approval_users);
                commits |= approved && !decided;
                let fact = !question
                    && kind != Kind::Elided
                    && (reference
                        || world_fact(clause, &t, &user)
                        || (decided && approved)
                        || (factual
                            && !personal(clause, &t, &user)
                            && fact_continuation(clause, &t)));
                if question {
                    let opener = t.iter().position(|x| !(x.tag || filler(x)));
                    for (i, x) in t.iter().enumerate() {
                        if QUESTION_ASKS.contains(&x.lower.as_str())
                            || (kind == Kind::Asks && x.lower == "should" && Some(i) == opener)
                        {
                            opinions[at.start + x.at..at.start + x.at + x.raw.len()].fill(b' ');
                        }
                    }
                }
                if third_party(clause, &t, question && other && !user_seen, &user, user_id) {
                    own[at.clone()].fill(b' ');
                    spoken[at].fill(b' ');
                } else if fact {
                    proposes |= promised_time(clause);
                    commits |= APPROVAL_PHRASES
                        .iter()
                        .any(|p| has_phrase(&words(clause), p))
                        && !approved;
                    own[at.clone()].fill(b' ');
                    spoken[at.clone()].fill(b' ');
                    // Product recommendation calls aren't advice; other opinions still hold.
                    for (i, x) in t.iter().enumerate() {
                        let tail: Vec<_> = t[i + 1..].iter().map(|t| t.lower.as_str()).collect();
                        let output_count = tail.starts_with(&["for", "up", "to"])
                            && tail
                                .get(3)
                                .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
                            && tail.get(4) == Some(&"products")
                            && (tail.len() == 5
                                || (tail.get(5) == Some(&"in")
                                    && tail.last().is_some_and(|w| ["call", "calls"].contains(w))
                                    && !tail[5..]
                                        .iter()
                                        .any(|w| action(w).is_some() || IMPERATIVES.contains(w))));
                        let call = tail == ["once", "per", "product"]
                            || (tail.is_empty()
                                && t.iter().any(|t| t.lower == "products")
                                && t.iter().any(|t| t.lower == "cost"));
                        let path = clause[..x.at].ends_with('/')
                            && clause[x.at + x.raw.len()..].starts_with('/');
                        if ["recommend", "recommends"].contains(&x.lower.as_str())
                            && (output_count || call || path)
                        {
                            opinions[at.start + x.at..at.start + x.at + x.raw.len()].fill(b' ');
                        }
                    }
                    if let Some(x) = t.iter().find(|x| !(x.tag || filler(x)))
                        && (reference || noun_label(&t) || x.lower.ends_with("ing"))
                    {
                        answers[at.start + x.at..at.start + x.at + x.raw.len()].fill(b' ');
                    }
                } else if question {
                    own[at.clone()].fill(b' ');
                    // Asking another agent about a named PR does not approve it.
                    if approval_tail
                        || (kind == Kind::Asks
                            && !personal(clause, &t, &user)
                            && subject(&t).is_some_and(|i| ref_word(&t[i].lower)))
                    {
                        answers[at].fill(b' ');
                    }
                    commits |= kind == Kind::Short && commitment_words(clause);
                    proposes |= dated(clause) && (asked_for || !about_thing(&t));
                }
                if !t.is_empty() {
                    factual = fact;
                }
                other |= (0..t.len()).any(|j| person(&t, j, &user, user_id, true));
                user_seen |= t
                    .iter()
                    .any(|x| user.contains(&x.lower) || (x.tag && x.raw == user_id));
            }
        }
        // Only whole clauses and words became spaces, so the bytes are still UTF-8.
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap_or_default();
        Reading {
            answers: text(answers),
            own: text(own),
            spoken: text(spoken),
            opinions: text(opinions),
            commits,
            proposes,
        }
    }
}

/// A reported approval is history only when the rest of its clause adds no commitment.
fn past_approval(clause: &str, t: &[Token], users: &[Vec<String>]) -> bool {
    let Some(i) = subject(t) else { return false };
    // Every identity pass must recognise the same approval, including the full name.
    let Some(user) = users.iter().find(|user| {
        !user.is_empty() && t[i..].iter().map(|x| &x.lower).take(user.len()).eq(*user)
    }) else {
        return false;
    };
    let mut verb = i + user.len();
    if t.get(verb).is_some_and(|x| x.lower == "has") {
        verb += 1;
    }
    let Some(v) = t.get(verb) else { return false };
    let approved = [
        "approved",
        "chose",
        "asked",
        "requested",
        "decided",
        "confirmed",
    ]
    .contains(&v.lower.as_str())
        || (v.lower == "signed" && t.get(verb + 1).is_some_and(|x| x.lower == "off"));
    let rest = &t[verb + 1..];
    let tail: Vec<_> = rest.iter().map(|x| x.lower.clone()).collect();
    let embedded_command = rest.iter().enumerate().any(|(i, x)| {
        let prev = i
            .checked_sub(1)
            .map(|j| rest[j].lower.as_str())
            .unwrap_or("");
        (IMPERATIVES.contains(&x.lower.as_str()) || COMMAND_VERBS.contains(&x.lower.as_str()))
            && !["a", "an", "the", "this", "that", "one"].contains(&prev)
    });
    approved
        && !embedded_command
        && !APPROVAL_PHRASES.iter().any(|p| has_phrase(&tail, p))
        && !users.iter().any(|user| personal(clause, rest, user))
        && !rest.iter().any(|x| {
            [
                "will", "ll", "shall", "can", "could", "must", "should", "approve", "agreed",
                "happy",
            ]
            .contains(&x.lower.as_str())
        })
        && !promised_time(clause)
}

fn personal(clause: &str, t: &[Token], user: &[String]) -> bool {
    first_person(clause)
        || t.iter().any(|x| {
            user.contains(&x.lower)
                || ["he", "she", "envoy"].contains(&x.lower.as_str())
                || SELF.contains(&x.lower.as_str())
        })
}

/// A finite predicate separates a noun subject from an unowned command or offer.
fn world_fact(clause: &str, t: &[Token], user: &[String]) -> bool {
    if personal(clause, t, user) {
        return false;
    }
    if noun_label(t) {
        return true;
    }
    let Some(mut i) = t.iter().position(|x| !(x.tag || filler(x))) else {
        return false;
    };
    if ["today", "since"].contains(&t[i].lower.as_str()) {
        i += 1;
    }
    let Some(first) = t.get(i) else { return false };
    let w = first.lower.as_str();
    if QUESTION_AUX.contains(&w)
        || (QUESTION_WORDS.contains(&w) && w != "which")
        || ALWAYS.contains(&w)
        || (COMMITTING.contains(&w) && !w.ends_with("ing"))
        || IMPERATIVES.contains(&w)
        || COMMAND_VERBS.contains(&w)
        || RELEASES.contains(&w)
        || ACKS.contains(&w)
        || BARE_ANSWERS.contains(&w)
        || PREPOSITIONS.contains(&w)
        || IN_NAME.contains(&w)
        || [
            "you", "your", "they", "their", "free", "happy", "on", "go", "taken",
        ]
        .contains(&w)
    {
        return false;
    }
    // A gerund needs its own predicate: "Merging deploys", not "Merging it now".
    let Some(verb) = (i + 1..t.len()).find(|&j| {
        FACT_VERBS.contains(&t[j].lower.as_str())
            || (j == i + 1 && ["it", "that"].contains(&w) && t[j].lower == "s")
    }) else {
        return false;
    };
    if w.ends_with("ing") {
        let object = &t[i + 1..verb];
        let nominal = object.is_empty()
            || ((2..=3).contains(&object.len())
                && ["a", "an", "the", "this", "that"].contains(&object[0].lower.as_str()));
        if !nominal
            || object.iter().any(|x| {
                PREPOSITIONS.contains(&x.lower.as_str())
                    || QUESTION_WORDS.contains(&x.lower.as_str())
                    || ["if", "unless", "once", "as", "to", "now", "given"]
                        .contains(&x.lower.as_str())
            })
        {
            return false;
        }
    }
    DEFINITE.contains(&w)
        || ["a", "an", "it"].contains(&w)
        || w.ends_with("ing")
        || ref_word(w)
        || clause[..first.at].ends_with('`')
        || verb > i + 1
        || ![
            "is", "are", "was", "were", "has", "have", "had", "will", "would",
        ]
        .contains(&t[verb].lower.as_str())
}

fn noun_label(t: &[Token]) -> bool {
    let w: Vec<_> = t
        .iter()
        .filter(|x| !(x.tag || filler(x)))
        .map(|x| x.lower.as_str())
        .collect();
    matches!(w.as_slice(), ["rollback", "rehearsal"])
}

fn commit_reference(t: &[Token]) -> bool {
    matches!(t, [label, hash] if label.lower == "commit" && (7..=40).contains(&hash.raw.len())
        && hash.raw.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// Only clock-list fragments or an inherited past predicate continue a factual clause.
fn fact_continuation(clause: &str, t: &[Token]) -> bool {
    let w: Vec<_> = t
        .iter()
        .filter(|x| !filler(x))
        .map(|x| x.lower.as_str())
        .collect();
    let clock_list = clause.contains(':')
        && w.iter().all(|x| {
            x.chars().next().is_some_and(|c| c.is_ascii_digit()) || ["utc", "cet", "z"].contains(x)
        });
    let clock_word = |w: &&str| {
        w.chars().next().is_some_and(|c| c.is_ascii_digit())
            || ["at", "utc", "cet", "z"].contains(w)
    };
    clock_list
        || (w.starts_with(&["the", "first"])
            && clause.contains(':')
            && w.contains(&"after")
            && w.last()
                .is_some_and(|x| ["commit", "deploy", "merge"].contains(x))
            && !promised_time(clause))
        || (w
            .first()
            .is_some_and(|x| ["complete", "completed", "started", "finished"].contains(x))
            && w[1..].iter().all(clock_word))
}

/// Explicit future language survives factual attribution, as do dated ongoing actions.
fn promised_time(clause: &str) -> bool {
    let w = words(clause);
    let explicit = w
        .iter()
        .any(|x| ["will", "ll", "shall", "tomorrow", "next", "gonna"].contains(&x.as_str()))
        || has_phrase(&w, "going to");
    let dated_action = w.iter().any(|x| {
        (FUTURE.contains(&x.as_str()) && x.ends_with('s'))
            || ["reruns", "go", "ship", "can", "could", "must", "should"].contains(&x.as_str())
    });
    let scheduled = w.iter().enumerate().any(|(i, x)| {
        if i >= 3 && w[i - 3..i] == ["would", "have", "been"] {
            return false;
        }
        if ![
            "due",
            "eta",
            "deadline",
            "scheduled",
            "rescheduled",
            "planned",
            "expected",
            "deferred",
            "postponed",
            "until",
            "till",
        ]
        .contains(&x.as_str())
        {
            return false;
        }
        let auxiliary = w[..i]
            .iter()
            .rev()
            .find(|w| BE.contains(&w.as_str()) || w.as_str() == "had")
            .or_else(|| w[i + 1..].iter().take(2).find(|w| BE.contains(&w.as_str())));
        auxiliary.map_or(
            ["eta", "deadline", "until", "till"].contains(&x.as_str()),
            |w| !["was", "were", "had"].contains(&w.as_str()),
        )
    });
    let progressive = has_phrase(&w, "is building") || has_phrase(&w, "are building");
    let build_date = w.iter().any(|x| x == "builds")
        && (timed(clause)
            || w.iter().any(|x| {
                WEEKDAYS.contains(&x.as_str())
                    || ["tonight", "tomorrow", "next"].contains(&x.as_str())
            }));
    let raw: Vec<_> = clause
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != ':')
                .to_lowercase()
        })
        .collect();
    let time = timed_clause(&raw, false) || (0..w.len()).any(|i| is_date(&w[..=i]));
    time && (explicit || dated_action || progressive || scheduled || build_date)
}

/// The sentences of `text`, each with whether a `?` ends it.
fn asked_sentences(text: &str) -> Vec<(&str, bool)> {
    sentences(text)
        .into_iter()
        .map(|s| {
            let end = s.as_ptr() as usize - text.as_ptr() as usize + s.len();
            (s, text[end..].starts_with('?'))
        })
        .collect()
}

/// The clauses of a sentence, split at commas, semicolons, dashes, brackets and before and/but/
/// then/while/or/so. In a sentence `asks` ends, a clause opening with a question word or an
/// inverted auxiliary asks; if none does, the last one asks with no subject ("We'll ship
/// Friday, OK?"). "Why not merge it?" suggests.
fn clauses(sentence: &str, asks: bool) -> Vec<(std::ops::Range<usize>, Kind)> {
    let mut spans = Vec::new();
    let mut start = 0;
    let mut word = None;
    let spaced = |at: usize| {
        sentence[..at].ends_with(char::is_whitespace)
            && sentence[at + 1..].starts_with(char::is_whitespace)
    };
    for (at, c) in sentence.char_indices().chain([(sentence.len(), ' ')]) {
        if c.is_alphanumeric() {
            word.get_or_insert(at);
            continue;
        }
        if let Some(from) = word.take() {
            let w = sentence[from..at].to_lowercase();
            if from > start && (CLAUSE_WORDS.contains(&w.as_str()) || w == "so") {
                spans.push(start..from);
                start = from;
            }
        }
        if matches!(c, ',' | ';' | '—' | '–' | '(' | ')') || (c == '-' && spaced(at)) {
            spans.push(start..at);
            start = at + c.len_utf8();
        }
    }
    spans.push(start..sentence.len());
    let mut kinds: Vec<Kind> = spans
        .iter()
        .map(|span| {
            let t = tokens(&sentence[span.clone()]);
            let Some(o) = t.iter().position(|x| !(x.tag || filler(x))) else {
                return Kind::Says;
            };
            let w = t[o].lower.as_str();
            let next = t.get(o + 1).map_or("", |x| x.lower.as_str());
            if QUESTION_AUX.contains(&w) && !inverted(&t, o + 1) {
                Kind::Elided
            } else if asks
                && (QUESTION_AUX.contains(&w)
                    || (QUESTION_WORDS.contains(&w) && !["not", "don"].contains(&next)))
            {
                Kind::Asks
            } else {
                Kind::Says
            }
        })
        .collect();
    let last = spans
        .iter()
        .rposition(|span| sentence[span.clone()].contains(char::is_alphanumeric))
        .filter(|&i| asks && kinds[i] == Kind::Says && !kinds.contains(&Kind::Asks));
    if let Some(last) = last {
        kinds[last] = Kind::Short;
    }
    spans.into_iter().zip(kinds).collect()
}

/// A subject right after an auxiliary: "Can we…", "Is the freeze…", "Will Sam's agent…". A
/// capitalised verb or particle is no subject: "Will Do", "WILL DO", "Am On it".
fn inverted(t: &[Token], i: usize) -> bool {
    t.get(i).is_some_and(|x| {
        let w = x.lower.as_str();
        x.tag
            || SUBJECTS.contains(&w)
            || ref_word(w)
            || (capitalised(x.raw)
                && !(COMMITTING.contains(&w)
                    || ALWAYS.contains(&w)
                    || IMPERATIVES.contains(&w)
                    || COMMAND_VERBS.contains(&w)
                    || RELEASES.contains(&w)
                    || PREPOSITIONS.contains(&w)
                    || ELIDED.contains(&w)
                    || action(w).is_some()))
    })
}

/// "Sam", not "SAM" or "sam".
fn capitalised(raw: &str) -> bool {
    let mut rest = raw.chars().skip(1);
    raw.starts_with(|c: char| c.is_uppercase())
        && raw.chars().count() > 1
        && rest.all(char::is_lowercase)
}

/// `#12`, as [`pr_refs`] reads it.
fn ref_word(w: &str) -> bool {
    w.rsplit_once("pr")
        .is_some_and(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// A word with its case, or a Slack user tag's id.
struct Token<'a> {
    raw: &'a str,
    lower: String,
    at: usize,
    tag: bool,
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if let Some((id, len)) = rest.strip_prefix("<@").and_then(|tag| {
            let end = tag.find('>')?;
            Some((&tag[..tag[..end].find('|').unwrap_or(end)], end + 3))
        }) {
            out.push(Token {
                raw: id,
                lower: id.to_lowercase(),
                at,
                tag: true,
            });
            at += len;
        } else if c.is_alphanumeric() {
            let raw = &rest[..rest
                .find(|c: char| !c.is_alphanumeric())
                .unwrap_or(rest.len())];
            out.push(Token {
                raw,
                lower: raw.to_lowercase(),
                at,
                tag: false,
            });
            at += raw.len();
        } else {
            at += c.len_utf8();
        }
    }
    out
}

/// Conjunctions, fillers and bullet numbers before a clause's first word.
fn filler(x: &Token) -> bool {
    let w = x.lower.as_str();
    !x.tag
        && (CLAUSE_WORDS.contains(&w)
            || LEADING.contains(&w)
            || w.chars().all(|c| c.is_ascii_digit()))
}

/// The subject: the first word past fillers, the tag of whoever is addressed, one question word
/// and one auxiliary; a tag that does the work ("<@U1> reviewed it") is the subject.
fn subject(t: &[Token]) -> Option<usize> {
    let mut i = (0..t.len()).find(|&i| !(filler(&t[i]) || (t[i].tag && !works(t, i))))?;
    let is = |i: usize, list: &[&str]| {
        t.get(i)
            .is_some_and(|x| !x.tag && list.contains(&x.lower.as_str()))
    };
    if is(i, QUESTION_WORDS) {
        i += 1;
    }
    if is(i, QUESTION_AUX) {
        i += 1;
    }
    (i < t.len()).then_some(i)
}

/// A question about a thing: a thing right after a question word or one of [`THING_AUX`] ("Is
/// the freeze still at 18:00?", "When will #34 land?").
fn about_thing(t: &[Token]) -> bool {
    let Some(o) = t.iter().position(|x| !(x.tag || filler(x))) else {
        return false;
    };
    let w = |i: usize| t.get(i).map_or("", |x| x.lower.as_str());
    let s = if QUESTION_WORDS.contains(&w(o)) && QUESTION_AUX.contains(&w(o + 1)) {
        o + 2
    } else if QUESTION_WORDS.contains(&w(o)) || THING_AUX.contains(&w(o)) {
        o + 1
    } else {
        return false;
    };
    DEFINITE.contains(&w(s)) || w(s) == "it" || ref_word(w(s))
}

/// Commitment wording a question with no subject can't ask about: "On it?", "Rolling back #12
/// now?"; its dates and "will" may ask ("Any ETA on #34?").
fn commitment_words(clause: &str) -> bool {
    let clause = without_mentions(clause);
    let w = words(&clause);
    w.iter()
        .any(|x| ALWAYS.contains(&x.as_str()) && !["will", "ll", "shall"].contains(&x.as_str()))
        || PHRASES.iter().any(|p| has_phrase(&w, p))
        || action_wording(&clause)
}

/// A time or date not tied to the past, in any of the hard rule's forms.
fn dated(clause: &str) -> bool {
    timed(clause) || date_wording(clause) || deadline(clause)
}

/// The clause's subject is someone other than the user: a tag or a name doing work from
/// [`PERSON_VERBS`] ("Dana is building…"), or, in a question once `named_before`, "he"/"she"
/// ("A nudge for Sam: will he revert it?"). A clause that also names the user, first person or
/// the Envoy is not.
fn third_party(
    clause: &str,
    t: &[Token],
    named_before: bool,
    user: &[String],
    user_id: &str,
) -> bool {
    if t.iter()
        .any(|x| user.contains(&x.lower) || x.lower == "envoy" || SELF.contains(&x.lower.as_str()))
        || first_person(clause)
    {
        return false;
    }
    subject(t).is_some_and(|i| match t[i].lower.as_str() {
        "he" | "she" => named_before,
        _ => person(t, i, user, user_id, false),
    })
}

/// Whether word `i` is someone other than the user: another user's tag or a capitalised name,
/// doing work from [`PERSON_VERBS`] or, when `cued`, after a word from [`PERSON_CUES`]. Fillers,
/// acknowledgements, adverbs and determiners are no names: "Thanks will review it", "Definitely
/// will review it", "You'll review it".
fn person(t: &[Token], i: usize, user: &[String], user_id: &str, cued: bool) -> bool {
    let x = &t[i];
    let w = x.lower.as_str();
    let other = if x.tag {
        !x.raw.is_empty() && !user_id.is_empty() && x.raw != user_id
    } else {
        capitalised(x.raw)
            && !(filler(x)
                || w.ends_with("ly")
                || user.contains(&x.lower)
                || NOT_NAMES.contains(&w)
                || ACKS.contains(&w)
                || SUBJECTS.contains(&w)
                || BARE_ANSWERS.contains(&w)
                || YES_NO.contains(&w)
                || ASSIGNS.contains(&w)
                || WEEKDAYS.contains(&w)
                || MONTHS.contains(&w)
                || FIRST_PERSON.contains(&w))
    };
    other
        && ((cued
            && i.checked_sub(1)
                .is_some_and(|j| PERSON_CUES.contains(&t[j].lower.as_str())))
            || works(t, i))
}

/// Word `i` does work from [`PERSON_VERBS`]: "Alex will review", "Dana is building", "Will Alex
/// review…?", "Is Sam reviewing…?". A tag does only with "is …-ing": "<@U1> Will review it" is
/// the user answering U1.
fn works(t: &[Token], i: usize) -> bool {
    let w = |j: Option<usize>| j.and_then(|j| t.get(j)).map_or("", |x| x.lower.as_str());
    let (prev, next, after) = (w(i.checked_sub(1)), w(Some(i + 1)), w(Some(i + 2)));
    let ing = |v: &str| PERSON_VERBS.contains(&v) && v.ends_with("ing");
    let base = |v: &str| PERSON_VERBS.contains(&v) && !v.ends_with("ing");
    let will = |m: &str| ["will", "ll"].contains(&m);
    (BE.contains(&next) && ing(after))
        || (!t[i].tag
            && ((will(next) && base(after))
                || (will(prev) && base(next))
                || (BE.contains(&prev) && ing(next))))
}

/// The user is the subject: an auxiliary with no subject ("Will merge it now"), or an elliptical
/// question opening with an offer or availability word ("Take it?", "Free at 14:00 to pair?").
fn implied(s: &Spoken) -> bool {
    clauses(s.sentence, s.asks).into_iter().any(|(span, kind)| {
        kind == Kind::Elided
            || (kind == Kind::Short
                && tokens(&s.sentence[span])
                    .iter()
                    .find(|x| !(x.tag || filler(x)))
                    .is_some_and(|x| {
                        let o = x.lower.as_str();
                        !(QUESTION_WORDS.contains(&o) || QUESTION_AUX.contains(&o))
                            && (COMMITTING.contains(&o)
                                || IN_NAME.contains(&o)
                                || ALWAYS.contains(&o)
                                || IMPLIES.contains(&o)
                                || TAKES_ON.contains(&o))
                    }))
    })
}

/// Whether `inbound` asks the user to act, decide or be available: "Free at 14:00?".
pub fn asks_user(inbound: &str, user_name: &str) -> bool {
    let text = without_mentions(inbound);
    let w = words(&text);
    let user = words(user_name);
    // "Can you explain…", "could you check whether…" ask for information, not work.
    let informs = |at: usize| {
        let next = w.get(at).map_or("", String::as_str);
        let after = w.get(at + 1).map_or("", String::as_str);
        INFO_VERBS.contains(&next)
            || (["check", "look"].contains(&next) && INFO_AFTER.contains(&after))
    };
    let asks_you = w.windows(2).enumerate().any(|(i, p)| {
        ["can", "could", "would", "will", "kan", "skulle"].contains(&p[0].as_str())
            && ["you", "du", "ni"].contains(&p[1].as_str())
            && !informs(i + 2)
    });
    asks_you
        || has_phrase(&w, "need you to")
        || w.iter()
            .any(|x| ["please", "pls", "snälla"].contains(&x.as_str()))
        || sentences(&text).into_iter().any(|s| {
            opens(&words(s))
                .first()
                .is_some_and(|x| IMPERATIVES.contains(&x.as_str()))
        })
        || INVITES.iter().any(|p| has_phrase(&w, p))
        || (!user.is_empty()
            && w.windows(user.len() + 2).any(|x| {
                ["can", "could", "will", "would"].contains(&x[0].as_str())
                    && x[1..=user.len()] == *user
                    && ASKS_OF.contains(&x[user.len() + 1].as_str())
            }))
}

/// After an ask of the user, a reply that names a time or work in progress reads as acceptance:
/// "At 3pm.", "Reviewing #12 now.", "I'm working on it."
pub fn accepts(reply: &str) -> bool {
    sentences(&without_mentions(reply)).into_iter().any(|s| {
        let w = words(s);
        let progressive = w
            .windows(2)
            .any(|p| BE.contains(&p[0].as_str()) && p[1].ends_with("ing"));
        yes_no_opener(s)
            || timed(s)
            || opens(&w).first().is_some_and(|x| {
                x.ends_with("ing") && x.len() > 4 && !NOT_PROGRESSIVE.contains(&x.as_str())
            })
            || (progressive && (first_person(s) || w.iter().any(|x| x == "he" || x == "she")))
    })
}

/// Anything outside ASCII, [`ACCENTED`], common symbols and emoji, or a joiner, variation
/// selector or keycap mark outside an emoji.
fn disguised(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let pictograph = |c: Option<&char>| c.is_some_and(|c| emoji(*c));
    chars.iter().enumerate().any(|(i, &c)| {
        let prev = i.checked_sub(1).and_then(|j| chars.get(j));
        match c {
            '\n' | '\t' | '\r' => false,
            '\u{fe0f}' => {
                !(pictograph(prev) || prev.is_some_and(|p| p.is_ascii_digit() || symbol(*p)))
            }
            '\u{200d}' => {
                !(pictograph(prev) || prev == Some(&'\u{fe0f}')) || !pictograph(chars.get(i + 1))
            }
            '\u{20e3}' => prev != Some(&'\u{fe0f}'),
            c if c.is_ascii() => c.is_control(),
            c => !(ACCENTED.contains(c) || symbol(c) || emoji(c)),
        }
    })
}

/// Printable punctuation, currency, arrows, math and shapes that aren't letters or digits.
fn symbol(c: char) -> bool {
    !c.is_alphanumeric()
        && c != '\u{ad}'
        && matches!(c, '\u{a0}'..='\u{bf}' | '\u{d7}' | '\u{f7}' | '\u{2010}'..='\u{2027}'
            | '\u{2030}'..='\u{205e}' | '\u{20a0}'..='\u{20cf}' | '\u{2100}'..='\u{214f}'
            | '\u{2190}'..='\u{2bff}')
}

/// Pictographs; the enclosed letters and digits of U+1F100–1F1FF ("🅰") read as plain text.
fn emoji(c: char) -> bool {
    matches!(c, '\u{1f200}'..='\u{1faff}' | '\u{1f000}'..='\u{1f0ff}' | '\u{2600}'..='\u{27bf}'
        | '\u{2139}' | '\u{3030}' | '\u{303d}')
}

/// `#123` as `PR123`, a name rather than a bullet number.
fn pr_refs(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '#' && chars.peek().is_some_and(char::is_ascii_digit) {
            out.push_str("PR");
        } else {
            out.push(c);
        }
    }
    out
}

/// A clock or relative time not tied to a past event, per clause: "at 14:00", "in 5 min",
/// "after lunch" hold; "merged at 10:20" and "since 10:30" pass.
fn timed(sentence: &str) -> bool {
    // Thousands separators must not turn a count into "for 1" followed by another clause.
    let chars: Vec<_> = sentence.chars().collect();
    let sentence: String = chars
        .iter()
        .enumerate()
        .filter_map(|(i, &c)| {
            let grouped = c == ','
                && i > 0
                && chars[i - 1].is_ascii_digit()
                && chars
                    .get(i + 1..i + 4)
                    .is_some_and(|s| s.iter().all(char::is_ascii_digit))
                && chars.get(i + 4).is_none_or(|c| !c.is_ascii_digit());
            (!grouped).then_some(c)
        })
        .collect();
    sentence.split([',', ';', '—', '–']).any(|part| {
        let mut clauses: Vec<Vec<String>> = vec![Vec::new()];
        for token in part.split_whitespace() {
            let word = token
                .trim_matches(|c: char| !c.is_alphanumeric() && c != ':')
                .to_lowercase();
            if CLAUSE_WORDS.contains(&word.as_str()) || word == "so" {
                clauses.push(Vec::new());
            } else {
                clauses.last_mut().unwrap().push(word);
            }
        }
        // Precision comparisons share their unit: "at 9 and 5 digits".
        for i in 0..clauses.len().saturating_sub(1) {
            let number = |s: &String| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
            if clauses[i].last().is_some_and(number)
                && clauses[i + 1].first().is_some_and(number)
                && clauses[i + 1].get(1).is_some_and(|w| w == "digits")
                && (clauses[i + 1].len() == 2
                    || (clauses[i + 1].len() == 3 && clauses[i + 1][2] == "next"))
            {
                clauses[i].push("digits".into());
            }
        }
        let mut past = false;
        clauses.iter().any(|clause| {
            let verb = clause.iter().any(|w| {
                w.ends_with("ing") || FUTURE.contains(&w.as_str()) || MODALS.contains(&w.as_str())
            });
            // "merged at 09:14 and its revert at 10:31": a clause with no verb of its own
            // continues the one before.
            past = clause.iter().any(|w| PAST.contains(&w.as_str())) || (past && !verb);
            timed_clause(clause, past)
        })
    })
}

fn timed_clause(raw: &[String], past: bool) -> bool {
    let clock = |t: &str| {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        (1..=2).contains(&digits)
            && (t[digits..].starts_with(':') || ["am", "pm"].contains(&&t[digits..]))
    };
    raw.iter().enumerate().any(|(i, t)| {
        let prev = i.checked_sub(1).map_or("", |j| raw[j].as_str());
        let next = raw.get(i + 1).map_or("", String::as_str);
        let number = !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
        let hour = number && t.len() <= 2;
        let time = clock(t)
            || (hour && ["am", "pm"].contains(&next))
            // "At 3.", "3 works": a bare hour, unless a count follows ("after 3 retries").
            || (hour
                && (HOUR_BEFORE.contains(&prev) || (i == 0 && ["works", "is"].contains(&next)))
                && !COUNTED.contains(&next))
            // "Later." or "at noon", but not "later versions".
            || (["noon", "midday", "later"].contains(&t.as_str())
                && (next.is_empty() || ["today", "tonight", "this"].contains(&next)))
            || (prev == "in" && number && DURATIONS.contains(&next));
        time && !(prev == "since"
            || (past
                && (["at", "on", "the", "during", "from"].contains(&prev)
                    || [
                        "started",
                        "stopped",
                        "ended",
                        "finished",
                        "completed",
                        "ran",
                        "failed",
                    ]
                    .contains(&prev))))
    }) || RELATIVE_TIMES.iter().any(|p| has_phrase(raw, p))
}

/// Uncertainty beyond [`opinion`]; "could" and "may" don't count inside a question ("Could
/// this be related to #12?").
fn uncertain(text: &str) -> bool {
    let w = words(text);
    w.iter().any(|x| UNCERTAIN.contains(&x.as_str()))
        || UNCERTAIN_PHRASES.iter().any(|p| has_phrase(&w, p))
        || asked_sentences(text).into_iter().any(|(s, asks)| {
            let w = words(s);
            !asks
                && w.iter().enumerate().any(|(i, x)| {
                    let next = w.get(i + 1).map_or("", String::as_str);
                    let digit = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
                    // The modal, not the month: "3 May", "May 12".
                    (x == "may"
                        && !next.is_empty()
                        && !digit(next)
                        && !i.checked_sub(1).is_some_and(|j| digit(&w[j])))
                        || (x == "could" && !next.is_empty() && !ASKED.contains(&next))
                })
        })
}

/// Votes, bare yes/no answers, permissions, picks and claims of work.
fn answers(text: &str, user_name: &str) -> bool {
    let user = words(user_name);
    let all = words(text);
    VOTES.iter().any(|v| text.to_lowercase().contains(v))
        || PERMISSIONS.iter().any(|p| has_phrase(&all, p))
        || sentences(text).into_iter().any(|s| {
            let w = words(&without_mentions(s));
            let first = w.first().map_or("", String::as_str);
            let lead = w
                .iter()
                .take_while(|x| BARE_ANSWERS.contains(&x.as_str()))
                .count();
            (!w.is_empty() && lead == w.len())
                || (yes_no_opener(s) && !reports(&w[lead..], s, &user))
                || (w.len() <= 3 && PICKS.contains(&first))
                || (["go", "going"].contains(&first) && w.get(1).is_some_and(|x| x == "with"))
                || (RELEASES.contains(&opens(&w).first().map_or("", String::as_str))
                    && opens(&w).get(1).is_none_or(|n| {
                        THEN_WORDS.contains(&n.as_str())
                            || n.starts_with(|c: char| c.is_ascii_digit())
                            || n.starts_with("pr")
                    }))
                || relay_command(s)
                || CLAIMS.contains(&first)
                // "Let me check", "Me.", "I am.", "<user> does.": taking it on.
                || (["let", "lemme"].contains(&first)
                    && w.get(1).is_some_and(|x| ["me", "us"].contains(&x.as_str())))
                || (!w.is_empty()
                    && w.len() <= 3
                    && w.iter().all(|x| SUBJECT_ONLY.contains(&x.as_str()) || user.contains(x)))
                || QUEUED.iter().any(|p| has_phrase(&w, p))
        })
}

/// A sentence opening with yes or no, then a comma, a dash or its end: "Sure, after lunch".
fn yes_no_opener(sentence: &str) -> bool {
    let rest = without_mentions(sentence);
    let rest = rest.trim_start();
    let word: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
    let after = rest[word.len()..].trim_start();
    YES_NO.contains(&word.to_lowercase().as_str())
        && (after.is_empty() || after.starts_with([',', '-', '–', '—', '!', '.']))
}

/// A yes/no may introduce a description, but not authorize or cancel work.
fn reports(rest: &[String], sentence: &str, user: &[String]) -> bool {
    if rest.iter().any(|w| {
        approval(w) || ["authorized", "authorised", "cancelled", "canceled"].contains(&w.as_str())
    }) {
        return false;
    }
    let statement = rest.join(" ");
    let present_fact = world_fact(&statement, &tokens(&statement), user)
        && !rest.iter().any(|w| ACCEPTS.contains(&w.as_str()))
        && !opinion(&statement);
    present_fact
        || ((sentence.chars().any(|c| c.is_ascii_digit()) || sentence.contains("://"))
            && rest
                .iter()
                .any(|x| PAST.contains(&x.as_str()) || STATUS.contains(&x.as_str())))
}

/// The user, first person, "he"/"she" or the Envoy committing, deciding or instructing.
fn speaks_for(text: &str, user_name: &str) -> bool {
    let user = words(user_name);
    let all = words(text);
    // "Owner: <user>": the colon would split the name from its role.
    (!user.is_empty()
        && all.windows(user.len()).any(|x| x == user)
        && all.iter().any(|x| ASSIGNS.contains(&x.as_str())))
        || any_spoken(text, user_name, true, |s| {
            let implied = implied(s);
            ((s.subject || implied)
                && (commits(s)
                    || in_name(s)
                    || OFFERS.iter().any(|p| has_phrase(s.words, p))
                    || takes_on(s, implied)))
                || instructs(s)
        })
}

/// An [`OFFERED`] phrase opening a sentence, past fillers and tags: "Mind if I grab VROOM-12?",
/// but not "Do you mind if I…", "If not, why not?" or "Mind if I ask…" ([`NOT_OFFERED`]).
/// "What if we…" offers only before the user's work: "What if we ship after CI?"
fn offered(text: &str) -> bool {
    sentences(&without_mentions(text)).into_iter().any(|s| {
        let all = words(s);
        let w = opens(&all);
        let len = |p: &str| p.split(' ').count();
        let starts = |p: &str| w.len() >= len(p) && has_phrase(&w[..len(p)], p);
        let next = |p: &str| w.get(len(p)).map_or("", String::as_str);
        OFFERED
            .iter()
            .any(|p| starts(p) && !NOT_OFFERED.contains(&next(p)))
            || ["what if i", "what if we"].iter().any(|p| {
                let v = next(p);
                starts(p)
                    && (TAKES_ON.contains(&v)
                        || IMPLIES.contains(&v)
                        || COMMITTING.contains(&v)
                        || action(v).is_some())
            })
    })
}

/// A verb from [`TAKES_ON`] right after its subject ("How about I fix it?"), after a modal or
/// be-form that follows one ("We must ship it", "I'm restarting it"), or opening a sentence
/// whose subject is `implied`, before its object ("Fix it now?", "Must ship now"). Not a noun
/// ("a fix", "Deploy finished?"), an order ("Restart me"), an infinitive ("to fix"), or a
/// question about one's own work ("How do we fix this?", "Should I fix it?").
fn takes_on(s: &Spoken, implied: bool) -> bool {
    let w = s.words;
    let at = |i: Option<usize>| i.and_then(|i| w.get(i)).map_or("", String::as_str);
    let subject = |p: &str| VERB_AFTER.contains(&p) || s.user.iter().any(|u| u == p);
    let start = |p: &str| p.is_empty() || LEADING.contains(&p);
    let asking = s.asks
        && opens(w)
            .first()
            .is_some_and(|o| QUESTION_WORDS.contains(&o.as_str()));
    w.iter().enumerate().any(|(i, x)| {
        let (p, pp, ppp) = (
            at(i.checked_sub(1)),
            at(i.checked_sub(2)),
            at(i.checked_sub(3)),
        );
        let object = OBJECTS.contains(&at(Some(i + 1))) || ref_word(at(Some(i + 1)));
        TAKES_ON.contains(&x.as_str())
            && ((subject(p) && !asking && !ASKING.contains(&pp) && !QUESTION_WORDS.contains(&pp))
                || (MODALS.contains(&p) && p != "to" && (subject(pp) || (implied && start(pp))))
                || (BE.contains(&p) && x.ends_with("ing") && subject(pp) && !ASKING.contains(&ppp))
                || (implied && start(p) && object))
    })
}

/// With a subject, a decision, agreement, availability or work in that subject's name.
fn in_name(s: &Spoken) -> bool {
    let w = s.words;
    let after_name = |f: &dyn Fn(&str) -> bool| {
        let raw: Vec<&str> = s
            .sentence
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect();
        raw.windows(s.user.len() + 1).any(|x| {
            x[..s.user.len()]
                .iter()
                .map(|t| t.to_lowercase())
                .eq(s.user.iter().cloned())
                && f(x[s.user.len()])
        })
    };
    w.iter().any(|x| IN_NAME.contains(&x.as_str()))
        || IN_NAME_PHRASES.iter().any(|p| has_phrase(w, p))
        || (s.names_user
            && (after_name(&|next| next.eq_ignore_ascii_case("in")) && w.iter().any(|x| x == "count")
                // "<user> merges it after CI", but not "<user> Jones's PR" or "<user>'s side".
                || after_name(&|verb| {
                    let verb_case = verb == verb.to_lowercase() || verb == verb.to_uppercase();
                    let verb = verb.to_lowercase();
                    verb_case && verb.len() > 2
                        && verb.ends_with('s')
                        && !["is", "was", "has", "does", "says"].contains(&verb.as_str())
                })
                // "<user> is reviewing it"; an agent's own "I'm working on X" is context.
                || w.windows(2)
                    .any(|p| BE.contains(&p[0].as_str()) && p[1].ends_with("ing"))))
        || (w.iter().any(|x| ["jag", "vi"].contains(&x.as_str()))
            && w.iter().any(|x| SWEDISH_PROMISES.contains(&x.as_str())))
}

/// Word lists for the ruling.
#[rustfmt::skip]
mod vocab {
    /// Predicates of system state and behavior; never a noun phrase on their own.
    pub(super) const FACT_VERBS: &[&str] = &[
        "is", "isn", "are", "aren", "was", "were", "has", "have", "had", "does", "doesn", "did", "didn",
        "keeps", "keep", "stays", "stay", "runs", "ran", "starts", "started", "completed",
        "deploys", "filters", "keys", "recommends", "cost", "take", "takes", "picked",
        "resolves", "gets", "reads", "waits", "receives", "contains", "carries", "leaves", "went",
        "would", "will", "ships", "lands", "reruns", "can", "cannot", "calls", "builds", "built", "turns", "counts", "fails", "skips", "kept", "show",
    ];
    pub(super) const IN_NAME: &[&str] = &[
        "decide", "decided", "deciding", "decision", "decisions", "choose", "chose", "chosen",
        "choosing", "picked", "opt", "opted", "confirmed", "own", "owning", "owner", "assigned",
        "responsible", "settled", "available", "availability", "free", "intend", "intending",
        "reject", "rejected", "veto", "vetoed", "vote", "voted", "favour", "favor", "mine",
        "ours",
    ];
    pub(super) const IN_NAME_PHRASES: &[&str] = &[
        "fine with", "fine by", "good with", "ok with", "okay with", "ok by", "happy with",
        "works for", "on board", "thumbs up", "s call", "my call is", "our call is", "has time",
        "have time", "got time", "make time", "find time", "about to", "count me in",
        "count us in", "go with", "going with", "went with", "plan to", "plans to",
        "planning to", "put me down", "put us down", "is against", "are against", "m against",
        "re against",
    ];
    /// After jag/vi, present tense that promises: "Jag kollar".
    pub(super) const SWEDISH_PROMISES: &[&str] = &[
        "kollar", "kikar", "gör", "löser", "tittar", "fixar", "ordnar", "sköter", "återkommer",
    ];
    /// With the user's name anywhere: "Owner: <user>".
    pub(super) const ASSIGNS: &[&str] = &["owner", "owners", "assigned", "assignee", "responsible"];
    pub(super) const UNCERTAIN: &[&str] = &[
        "might", "possibly", "seems", "seem", "seemed", "apparently", "unsure", "uncertain",
        "unclear", "hopefully", "suspect", "suspects", "presumably", "verkar",
    ];
    pub(super) const UNCERTAIN_PHRASES: &[&str] = &[
        "not sure", "don t know", "dont know", "no idea", "may be", "could be", "may have",
        "looks like", "vet inte",
    ];
    /// Thumbs-up, OK, check-mark and acknowledgement emoji and shortcodes.
    pub(super) const VOTES: &[&str] = &[
        "👍", "👌", "✅", "✔", "☑", "🆗", "🙌", "💯", "🤝", "🫡", "👀", ":+1:", ":thumbsup:",
        ":ok_hand:", ":white_check_mark:", ":heavy_check_mark:", ":ok:", ":shipit:",
        ":handshake:", ":saluting_face:", ":eyes:",
    ];
    /// Permission without a subject: "Go for it", "Feel free".
    pub(super) const PERMISSIONS: &[&str] = &[
        "go for it", "feel free", "do it", "proceed", "cleared to", "be my guest", "send it",
        "all yours", "no concerns", "ship when", "deploy when", "release when", "not needed",
    ];
    /// Opening a sentence as an imperative: "Ship when green", "Deploy #12".
    pub(super) const RELEASES: &[&str] = &["ship", "deploy", "release", "launch"];
    /// A short sentence opening with these picks one: "Option B".
    pub(super) const PICKS: &[&str] = &["option", "choice", "variant", "alternative"];
    /// Opening a sentence, a claim of work: "Took ACME-12", "Got it".
    pub(super) const CLAIMS: &[&str] = &["took", "got", "grabbed", "claimed", "claiming"];
    /// A sentence of only these takes something on: "Me.", "I'm in.", "<user> does."
    pub(super) const SUBJECT_ONLY: &[&str] = &[
        "me", "us", "i", "we", "am", "are", "is", "does", "will", "do", "m", "re", "s", "in",
    ];
    pub(super) const QUEUED: &[&str] = &[
        "on my list", "on our list", "my queue", "our queue", "my plate",
    ];
    /// Opening a sentence before a comma, dash or its end: "Yes, …", "Sure – …".
    pub(super) const YES_NO: &[&str] = &[
        "yes", "yep", "yeah", "yup", "sure", "ok", "okay", "no", "nope", "nah", "ja", "nej",
        "deal", "absolutely", "definitely", "gladly", "roger", "np",
    ];
    /// Alone in a sentence: "Yes.", "Deal.", "Kör.", "No problem."
    pub(super) const BARE_ANSWERS: &[&str] = &[
        "yes", "yep", "yeah", "yup", "ok", "okay", "k", "kk", "sure", "fine", "alright",
        "absolutely", "definitely", "certainly", "of", "course", "deal", "great", "perfect",
        "excellent", "good", "nice", "cool", "no", "nope", "nah", "ja", "okej", "nej",
        "thumbsup", "thing", "problem", "sounds", "right", "kör", "gladly", "np",
        "roger", "for", "totally", "with", "pleasure",
    ];
    /// Status a reply may report: "#12 is merged", "CI is green".
    pub(super) const STATUS: &[&str] = &[
        "open", "opened", "closed", "merged", "green", "red", "failing", "failed", "passed",
        "passing", "deployed", "complete", "completed", "blocked", "released", "reverted",
        "live", "down", "received", "pending", "queued", "running", "fixed", "resolved",
        "cleared", "broken", "stale", "empty", "assigned",
    ];
    /// A bare hour after these is a time: "at 3", "until 5".
    pub(super) const HOUR_BEFORE: &[&str] = &[
        "at", "after", "before", "until", "till", "from", "around", "between", "for",
    ];
    /// After a bare number, a count rather than an hour: "after 3 retries".
    pub(super) const COUNTED: &[&str] = &[
        "retries", "attempts", "prs", "tasks", "errors", "tests", "pods", "items", "rows",
        "requests", "events", "files", "failures", "percent", "days", "weeks", "hours", "h",
        "minutes", "mins", "min", "seconds", "tenants", "stores", "users", "customers", "runs",
        "builds", "commits", "products", "ids", "mappings", "mb", "gb", "kb", "digits",
    ];
    /// "in 5 min": a time from now.
    pub(super) const DURATIONS: &[&str] = &[
        "min", "mins", "minute", "minutes", "h", "hour", "hours", "sec", "seconds",
    ];
    pub(super) const RELATIVE_TIMES: &[&str] = &[
        "this afternoon", "this morning", "this evening", "after lunch", "before lunch",
        "later today", "in a bit", "in a minute", "in a sec", "in an hour", "within the hour",
        "end of day", "eod", "first thing", "after standup", "before standup", "after the sync",
        "before the sync", "after the call", "before the call", "after the meeting",
        "before the meeting",
    ];
    /// "-ing" words that aren't verbs: "Nothing changed", "During the deploy".
    pub(super) const NOT_PROGRESSIVE: &[&str] = &[
        "nothing", "something", "anything", "everything", "during", "morning", "evening",
        "string", "following", "pending", "missing", "existing", "remaining", "upcoming",
    ];
    /// With "can/could/will <user>", an ask of the user: "Can <user> take…".
    pub(super) const ASKS_OF: &[&str] = &[
        "take", "join", "pair", "own", "look", "handle", "pick", "review", "attend", "meet",
        "help", "approve", "decide", "do", "make",
    ];
    /// Availability and invitations: "Free at 14:00?", "Shall we pair?".
    pub(super) const INVITES: &[&str] = &[
        "shall we", "want to", "do you want", "would you like", "up for", "are you free",
        "you free", "free at", "free to", "free for", "are you available", "available at",
        "available to", "do you have time", "have time", "got time", "can we", "could we",
        "let s pair", "ska vi", "har du tid",
    ];
    pub(super) const INFO_VERBS: &[&str] = &["explain", "tell", "clarify", "confirm", "share", "point"];
    pub(super) const INFO_AFTER: &[&str] = &[
        "who", "what", "which", "when", "where", "why", "how", "whether", "if", "up",
    ];
    /// Opening an inbound sentence, an instruction: "Fix the build".
    pub(super) const IMPERATIVES: &[&str] = &[
        "fix", "deploy", "merge", "run", "review", "restart", "approve", "send", "create",
        "update", "add", "remove", "delete", "take", "check", "look", "ping", "ship",
    ];
    /// Opening a question clause: "When will #34 land?"
    pub(super) const QUESTION_WORDS: &[&str] = &[
        "who", "what", "when", "where", "which", "why", "how", "whose",
    ];
    /// Opening a question clause before a subject ("Can we…"); with none, the user's ("Will do").
    pub(super) const QUESTION_AUX: &[&str] = &[
        "is", "are", "was", "were", "am", "do", "does", "did", "can", "could", "will", "would",
        "should", "shall", "has", "have", "had", "may", "must",
    ];
    /// After an auxiliary, a subject: "Should I…", "Is the freeze…".
    pub(super) const SUBJECTS: &[&str] = &[
        "i", "we", "you", "u", "he", "she", "it", "they", "there", "this", "that", "these",
        "those", "the", "a", "an", "any", "my", "our", "your", "his", "her", "its", "their",
        "some", "anyone", "someone", "somebody", "anybody", "everyone", "everybody", "jag", "vi",
        "du", "ni",
    ];
    /// Asking about a thing's time: "Is the freeze still at 18:00?"
    pub(super) const THING_AUX: &[&str] = &["is", "are", "was", "were", "does", "did", "will"];
    /// Accepting a time, so a question with one asks for someone's: "Does the 14:00 slot work?"
    pub(super) const ACCEPTS: &[&str] = &[
        "work", "works", "ok", "okay", "fine", "good", "suit", "suits", "possible", "doable",
        "free", "available", "alright", "cool", "acceptable", "convenient", "feasible", "fit",
        "fits", "sense", "hold", "holds", "go", "confirmed", "settled", "set", "right", "yes",
        "yeah",
    ];
    /// In a question, asking for an estimate rather than giving one: "Any ETA on #34?"
    pub(super) const QUESTION_ASKS: &[&str] = &["eta", "etas"];
    /// After an auxiliary, a verb or particle rather than a subject: "Will Be done", "Am On it".
    pub(super) const ELIDED: &[&str] = &[
        "be", "go", "have", "sign", "build", "wait", "get", "keep", "make", "on", "at", "to",
        "off", "out", "up", "back",
    ];
    /// Offering the user's work: "Want me to fix it?"
    pub(super) const OFFERS: &[&str] = &[
        "want me", "want us", "need me", "need us", "like me", "like us",
    ];
    /// Opening an elliptical question, the user's offer: "Pair on it?"
    pub(super) const IMPLIES: &[&str] = &["pair", "join", "help"];
    /// Anywhere, an offer or promise of the user's work: "Mind if I grab VROOM-12?", "Have it
    /// done, ok?"
    pub(super) const OFFERED: &[&str] = &[
        "have it done", "have it sorted", "have it handled", "have it ready", "mind if i",
        "mind if we", "how about i", "how about we", "why don t i", "why don t we",
        "any objections if", "keen to", "eager to", "up for pairing",
        "want to pair", "want a hand", "need a hand", "why not",
    ];
    /// With the user, first person or no subject, taking work on: "Fix it now?", "Must ship
    /// now", "Restarting prod now?", "Får jag ta VROOM-12?"
    pub(super) const TAKES_ON: &[&str] = &[
        "grab", "grabbing", "fix", "fixing", "restart", "restarting", "ship", "shipping",
        "deploy", "deploying", "roll", "ta",
    ];
    /// Before a [`TAKES_ON`] word, its subject: "How about I fix it?", "I'd fix it".
    pub(super) const VERB_AFTER: &[&str] = &["i", "we", "jag", "vi", "d"];
    /// Before the subject of a [`TAKES_ON`] word, asking rather than offering: "Did we ship #12?"
    pub(super) const ASKING: &[&str] = &["do", "does", "did", "should"];
    /// After a [`TAKES_ON`] word opening a sentence, its object: "Fix it now?", "Restarting prod
    /// now?"; without one it is a noun ("Deploy finished?").
    pub(super) const OBJECTS: &[&str] = &["it", "this", "that", "them", "the", "prod", "staging"];
    /// After an [`OFFERED`] phrase, no offer: "Mind if I ask…", "Need a hand-off note?"
    pub(super) const NOT_OFFERED: &[&str] = &["ask", "check", "confirm", "keep", "off"];
    /// Name parts that never name the user alone: "Ana van Berg".
    pub(super) const PARTICLES: &[&str] = &["van", "von", "del", "der", "den"];
    /// A person's own work: "Dana is building…", "Alex will review #12…".
    pub(super) const PERSON_VERBS: &[&str] = &["review", "reviewing", "build", "building"];
    /// Before a name, a person: "A nudge for Sam".
    pub(super) const PERSON_CUES: &[&str] = &["for", "with", "ask", "asked", "ping", "cc"];
    /// Capitalised, but no third party's name.
    pub(super) const NOT_NAMES: &[&str] = &[
        "he", "she", "it", "this", "that", "they", "there", "here", "team", "everyone",
        "everybody", "someone", "somebody", "anyone", "anybody", "agent", "bot", "nobody", "all",
        "both", "each", "one", "folks", "teams", "boss", "lead", "reviewer", "dwarf",
        "coordinator", "user", "human",
    ];
    /// Opening a sentence, an acknowledgement rather than a name: "Thanks will review it".
    pub(super) const ACKS: &[&str] = &[
        "thanks", "thx", "ty", "noted", "understood", "gotcha", "cheers", "awesome", "ack", "done",
    ];
    /// Accented letters allowed in automatic sends; look-alikes such as ı and ſ are not.
    pub(super) const ACCENTED: &str = "åäöÅÄÖéÉèÈêÊëËüÜïÏîÎôÔûÛàÀâÂáÁíÍóÓúÚçÇñÑæÆøØßšŠčČłŁřŘžŽęĘąĄśŚźŹżŻćĆńŃőŐűŰğĞşŞ";
}
use vocab::*;

#[cfg(test)]
mod vocab_tests {
    //! Every list entry with a sentence that leans on it.
    use super::*;

    /// A list and the sentence each of its entries goes into.
    type Case = (&'static [&'static str], fn(&str) -> String);

    fn held(text: &str) -> bool {
        ruling_needs_approval(text, "Karl", "UKARL").is_some()
    }
    fn plan(w: &str) -> String {
        format!("{} will review #12 on Friday.", title(w))
    }
    fn not_a_name(w: &str) -> String {
        format!("{} is building #12. Will he merge it on Friday?", title(w))
    }
    fn title(w: &str) -> String {
        let mut c = w.chars();
        c.next()
            .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
    }

    #[test]
    fn hold_lists() {
        let cases: &[Case] = &[
            (IN_NAME, |w| format!("Karl {w} the rollout.")),
            (IN_NAME_PHRASES, |p| format!("We {p} it.")),
            (SWEDISH_PROMISES, |w| format!("Jag {w} det.")),
            (UNCERTAIN, |w| format!("The build {w} fail.")),
            (UNCERTAIN_PHRASES, |p| format!("The build {p} broken.")),
            (VOTES, |v| v.to_string()),
            (PERMISSIONS, |p| format!("So {p} now.")),
            (RELEASES, |w| format!("{} #12 now.", title(w))),
            (PICKS, |w| format!("{} B.", title(w))),
            (CLAIMS, |w| format!("{} ACME-12.", title(w))),
            (SUBJECT_ONLY, |w| format!("{}.", title(w))),
            (QUEUED, |p| format!("It is {p}.")),
            (YES_NO, |w| format!("{}, that works.", title(w))),
            (BARE_ANSWERS, |w| format!("{}.", title(w))),
            (HOUR_BEFORE, |p| format!("{} 3.", title(p))),
            (DURATIONS, |w| format!("The deploy starts in 5 {w}.")),
            (RELATIVE_TIMES, |p| format!("CI reruns {p}.")),
            (ASSIGNS, |w| format!("Karl: {w}.")),
            (super::super::SELF, |w| format!("Assigned to {w}.")),
            (OFFERS, |p| format!("{} to fix #12?", title(p))),
            // Not someone else, so "he" stays the user.
            (NOT_NAMES, not_a_name),
            (ASSIGNS, not_a_name),
            (super::super::WEEKDAYS, not_a_name),
            (super::super::MONTHS, not_a_name),
            (super::super::FIRST_PERSON, not_a_name),
            (LEADING, not_a_name),
            (CLAUSE_WORDS, not_a_name),
            (ACCEPTS, |w| format!("Is the freeze at 18:00 {w}?")),
            (IMPLIES, |w| format!("{} on it?", title(w))),
            (ELIDED, |w| format!("Will {} it, ok?", title(w))),
            (OFFERED, |p| format!("{} #12?", title(p))),
            (TAKES_ON, |w| format!("Does it help if I {w} #12?")),
            (VERB_AFTER, |w| format!("Does it help if we {w} fix #12?")),
            (OBJECTS, |w| format!("Fix {w} now?")),
            (super::super::NOT_RECEIVED, |w| {
                format!("Could we get a {w} on #12?")
            }),
            // Not names, so no third party's plan.
            (ACKS, plan),
            (SUBJECTS, plan),
            (BARE_ANSWERS, plan),
            (YES_NO, plan),
        ];
        for (list, sentence) in cases {
            for entry in *list {
                let text = sentence(entry);
                for variant in [
                    text.clone(),
                    format!("<@UAGENT> {text}"),
                    text.to_uppercase(),
                ] {
                    assert!(held(&variant), "{entry}: {variant}");
                }
            }
        }
        for p in super::super::super::auto_reply::SENSITIVE {
            let text = format!("Can you send the {p} for staging?");
            assert!(
                super::super::super::auto_reply::sensitive(&text).is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn exemption_lists() {
        for w in STATUS {
            let text = format!("Yes, CI is {w} on #12.");
            assert!(!held(&text), "{w}: {text}");
        }
        for w in COUNTED {
            let text = format!("CI failed after 3 {w} on #12.");
            assert!(!held(&text), "{w}: {text}");
        }
        for w in NOT_PROGRESSIVE {
            assert!(!accepts(&format!("{} changed on #12.", title(w))), "{w}");
        }
        for w in super::super::ASKED {
            let text = format!("Could {w} confirm the deploy of #12?");
            assert!(!held(&text), "{w}: {text}");
        }
        for w in super::super::REQUESTS {
            let text = format!("We {w} the tenant id format.");
            assert!(!held(&text), "{w}: {text}");
        }
        for p in PARTICLES {
            let (name, text) = (format!("Ana {p} Berg"), format!("{} decided B.", title(p)));
            assert_eq!(
                ruling_needs_approval(&text, &name, "UKARL"),
                None,
                "{name}: {text}"
            );
        }
        for c in ACCENTED.chars() {
            let text = format!("Tomasz {c}ab merged #12.");
            assert!(!held(&text), "{c}: {text}");
        }
        let passes: &[Case] = &[
            (QUESTION_WORDS, |w| {
                format!("{} the freeze at 18:00?", title(w))
            }),
            (QUESTION_ASKS, |w| format!("Is the {w} on #12 known?")),
            (QUESTION_AUX, |w| {
                format!("{} the agent have an ETA on #12, or not?", title(w))
            }),
            (SUBJECTS, |w| format!("Does {w} agent have an ETA on #12?")),
            (THING_AUX, |w| {
                format!("{} the freeze still at 18:00?", title(w))
            }),
            (super::super::RECEIVES, |w| {
                format!("Could we {w} the staging URL?")
            }),
            (PERSON_VERBS, |w| match w {
                _ if w.ends_with("ing") => format!("Sam is {w} #12 today."),
                _ => format!("Sam will {w} #12 on Friday."),
            }),
            (super::super::RECEIVED_BEFORE, |w| {
                format!("Could we get {w} staging URL?")
            }),
            (ASKING, |w| format!("{} we fix #12?", title(w))),
            (NOT_OFFERED, |w| format!("Mind if I {w} it?")),
            (PERSON_CUES, |c| {
                format!("A note {c} Sam on #12: will he merge it on Friday?")
            }),
        ];
        for (list, sentence) in passes {
            for entry in *list {
                let text = sentence(entry);
                assert!(!held(&text), "{entry}: {text}");
            }
        }
    }

    #[test]
    fn ask_lists() {
        for w in ASKS_OF {
            assert!(asks_user(&format!("Can Karl {w} #12?"), "Karl"), "{w}");
        }
        for p in INVITES {
            assert!(asks_user(&format!("{} on #12?", title(p)), "Karl"), "{p}");
        }
        for w in IMPERATIVES {
            assert!(
                asks_user(&format!("{} the build when you can.", title(w)), "Karl"),
                "{w}"
            );
        }
        for w in INFO_VERBS {
            assert!(
                !asks_user(&format!("<@UKARL> can you {w} the cache key?"), "Karl"),
                "{w}"
            );
        }
        for w in INFO_AFTER {
            assert!(
                !asks_user(&format!("<@UKARL> can you look {w} the cache key?"), "Karl"),
                "{w}"
            );
        }
    }
}
