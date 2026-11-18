//! The hard rule under the user's ruling: what holds an automatic send whatever its label.

use super::*;

/// Neutralise factual tokens while keeping every surrounding commitment check.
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
    // Capitalised name parts identify the user; lowercase homonyms, initials and particles do not.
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
    // Normalise keycap digits before checking times.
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
    if opinion(&read.opinions) || uncertain(&read.opinions) {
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

/// Separate screens preserve decisions and promises around factual words.
struct Reading {
    /// Bare answers and commands, with factual noun labels removed.
    answers: String,
    /// For the word lists: questions and verified approvals blanked; factual tokens neutralised.
    own: String,
    /// For [`speaks_for`]: third-party questions and verified approvals blanked.
    spoken: String,
    /// Questions retain opinions, except their opening auxiliary and ETA ask.
    opinions: String,
    /// Commitments and approvals that must survive token normalization.
    commits: bool,
    /// A time without a bounded historical or recurring interpretation.
    proposes: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Says,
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
        let (mut other, mut user_seen) = (false, false);
        'reading: for (sentence, asks) in asked_sentences(&text) {
            let sentence_future = future_clause(sentence, &words(sentence));
            let base = sentence.as_ptr() as usize - text.as_ptr() as usize;
            let asked_for = first_person(sentence)
                || tokens(sentence).iter().any(|x| {
                    ["you", "your", "u"].contains(&x.lower.as_str())
                        || ACCEPTS.contains(&x.lower.as_str())
                        || user.contains(&x.lower)
                });
            for (span, kind) in clauses(sentence, asks) {
                let clause = &sentence[span.clone()];
                let t = tokens(clause);
                let w: Vec<String> = t
                    .iter()
                    .map(|x| {
                        if x.tag {
                            String::new()
                        } else {
                            x.lower.clone()
                        }
                    })
                    .collect();
                let at = base + span.start..base + span.end;
                let question = matches!(kind, Kind::Asks | Kind::Short);
                // Keep original command openings even when a following SHA names existing content.
                if !question && let Some(i) = t.iter().position(|x| !(x.tag || filler(x))) {
                    let x = &t[i];
                    let compound = t
                        .get(i + 1)
                        .is_some_and(|x| THINGS.contains(&x.lower.as_str()))
                        && t[i + 1..]
                            .iter()
                            .find(|x| FACT_VERBS.contains(&x.lower.as_str()))
                            .is_some_and(|verb| {
                                noun_phrase(&clause[x.at + x.raw.len()..verb.at], true)
                            });
                    commits |= !compound
                        && (IMPERATIVES.contains(&x.lower.as_str())
                            || COMMAND_VERBS.contains(&x.lower.as_str())
                            || RELEASES.contains(&x.lower.as_str())
                            || action(&x.lower) == Some(true)
                            || ["push", "roll"].contains(&x.lower.as_str()));
                }
                commits |= !question
                    && t.windows(2).any(|p| {
                        sha(p[1].raw)
                            && ["merge", "revert", "deploy", "pick"].contains(&p[0].lower.as_str())
                    });
                let approved = decided && past_approval(clause, &t, approval_users);
                let raw = time_words(clause);
                let protected = decision_or_estimate(&w)
                    || raw.windows(2).any(|p| {
                        ["held", "reserved", "booked"].contains(&p[0].as_str())
                            && clock_token(&p[1])
                    });
                let modal = modal_clause(&w);
                if question {
                    let opener = t.iter().position(|x| !(x.tag || filler(x)));
                    for (i, x) in t.iter().enumerate() {
                        if QUESTION_ASKS.contains(&x.lower.as_str())
                            || (kind == Kind::Asks && x.lower == "should" && Some(i) == opener)
                        {
                            opinions[at.start + x.at..at.start + x.at + x.raw.len()].fill(b' ');
                        }
                    }
                    own[at.clone()].fill(b' ');
                    if third_party(clause, &t, other && !user_seen, &user, user_id) {
                        spoken[at.clone()].fill(b' ');
                    } else {
                        commits |= kind == Kind::Short && commitment_words(clause);
                        proposes |= dated(clause) && (asked_for || !about_thing(&t));
                    }
                } else if approved {
                    own[at.clone()].fill(b' ');
                    spoken[at.clone()].fill(b' ');
                } else {
                    commits |= protected || modal || past_approval(clause, &t, approval_users);
                    let predicate = thing_predicate(clause, &t, &user);
                    let fact =
                        predicate.is_some() && !modal && !protected && !future_clause(clause, &w);
                    commits |= !fact
                        && t.first()
                            .is_some_and(|x| DISCOURSE.contains(&x.lower.as_str()))
                        && t.iter()
                            .find(|x| !(x.tag || filler(x)))
                            .is_some_and(|x| IMPERATIVES.contains(&x.lower.as_str()));
                    if fact {
                        let predicate = predicate.unwrap();
                        for (i, x) in t.iter().enumerate() {
                            let predicate_action = i <= predicate
                                || (i <= predicate + 2
                                    && ["does", "doesn", "did", "didn", "keeps"]
                                        .contains(&t[predicate].lower.as_str()));
                            let dependency = x.lower == "on"
                                && i > 0
                                && [
                                    "depends", "depend", "depended", "relies", "rely", "relied",
                                    "based", "built", "runs", "run",
                                ]
                                .contains(&t[i - 1].lower.as_str())
                                && t.get(i + 1).is_some_and(|x| x.lower == "it");
                            if (DOMAIN_ACTIONS.contains(&x.lower.as_str()) && predicate_action)
                                || dependency
                            {
                                let range = at.start + x.at..at.start + x.at + x.raw.len();
                                for screen in [&mut own, &mut spoken, &mut opinions] {
                                    screen[range.clone()].fill(b'x');
                                }
                                if !PAST.contains(&x.lower.as_str()) {
                                    answers[range].fill(b'x');
                                }
                            }
                        }
                    }
                    let historical = past_governor(clause, &t, &user);
                    let since = t
                        .iter()
                        .find(|x| x.lower == "since")
                        .and_then(|x| since_event(&text[at.start..], x.at));
                    if let Some(since) = since {
                        for x in t
                            .iter()
                            .filter(|x| x.at > since && action(&x.lower).is_some())
                        {
                            for screen in [&mut own, &mut spoken, &mut opinions, &mut answers] {
                                screen[at.start + x.at..at.start + x.at + x.raw.len()].fill(b'x');
                            }
                        }
                    }
                    let time_fact = !protected
                        && !modal
                        && !sentence_future
                        && (since.is_some()
                            || historical
                                .into_iter()
                                .chain(predicate.map(|i| t[i].at))
                                .any(|verb| {
                                    factual_time(
                                        clause,
                                        &w,
                                        verb,
                                        clause.trim()
                                            == text.trim().trim_end_matches(['.', '!', '?']),
                                    )
                                }));
                    let time_fact = time_fact
                        || (!modal && !protected && present_report(clause, &t, &user, user_id));
                    proposes |= !time_fact
                        && (timed_clause(&raw, false)
                            || (0..raw.len()).any(|i| time_at(&raw, i))
                            || (0..w.len()).any(|i| is_date(&w[..=i])));
                    if time_fact {
                        for (i, x) in t.iter().enumerate() {
                            if x.lower.starts_with(|c: char| c.is_ascii_digit())
                                || is_date(&w[..=i])
                                || MONTHS.contains(&x.lower.as_str())
                            {
                                let range = at.start + x.at..at.start + x.at + x.raw.len();
                                own[range.clone()].fill(b'x');
                                spoken[range].fill(b'x');
                            }
                        }
                    }
                    // Perfect conditionals describe a missed past event, not a new promise.
                    for (i, x) in t.iter().enumerate() {
                        if perfect_at(&w, i) {
                            let range = at.start + x.at..at.start + x.at + x.raw.len();
                            opinions[range].fill(b'x');
                        }
                    }
                }
                if proposes {
                    break 'reading;
                }
                other |= (0..t.len()).any(|j| person(&t, j, &user, user_id, true));
                user_seen |= t
                    .iter()
                    .any(|x| user.contains(&x.lower) || (x.tag && x.raw == user_id));
            }
        }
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

fn since_event(clause: &str, at: usize) -> Option<usize> {
    let clause = clause
        .split_once(';')
        .filter(|(_, tail)| {
            tail.trim_end().ends_with('?')
                && tokens(tail).first().is_some_and(|x| {
                    QUESTION_AUX.contains(&x.lower.as_str())
                        || QUESTION_WORDS.contains(&x.lower.as_str())
                })
        })
        .map_or(clause, |(head, _)| head);
    let clause = clause.split(['.', '!', '?', '\n']).next()?;
    let raw = time_words(clause.get(at + "since".len()..)?);
    let stamp = (0..raw.len()).find(|&i| time_at(&raw, i) || is_date(&raw[..=i]))?;
    let prefix = &raw[..stamp];
    let event = prefix.is_empty()
        || prefix.first().is_some_and(|w| {
            DEFINITE.contains(&w.as_str()) || ["today's", "yesterday's"].contains(&w.as_str())
        }) && prefix.iter().all(|w| {
            DEFINITE.contains(&w.as_str())
                || ["today's", "yesterday's"].contains(&w.as_str())
                || THINGS.contains(&w.as_str())
                || EVENTS.contains(&w.as_str())
                || w == "at"
                || w.strip_prefix('v')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        });
    (event
        && raw[stamp + 1..].iter().all(|w| {
            ["utc", "cet", "z"].contains(&w.as_str())
                || EVENTS.contains(&w.as_str())
                || THINGS.contains(&w.as_str())
        })
        && !timed_clause(&time_words(&clause[..at]), false))
    .then_some(at)
}

fn temporal_subject(text: &str) -> &str {
    let text = text.trim();
    text.split_once(' ')
        .filter(|(first, _)| ["during", "at", "on"].contains(first))
        .map_or(text, |(_, rest)| rest)
}

fn past_governor(clause: &str, t: &[Token], user: &[String]) -> Option<usize> {
    t.iter().enumerate().find_map(|(i, x)| {
        let prev = i.checked_sub(1).map_or("", |j| t[j].lower.as_str());
        let perfect = ["has", "have", "had"].contains(&prev);
        if !past_verb(&x.lower) {
            return None;
        }
        let end = if perfect { t[i - 1].at } else { x.at };
        let mut subject = clause[..end].to_owned();
        let subject_words = t[..i].iter().filter(|x| !x.tag).count();
        for x in t[..i].iter().rev().filter(|x| x.at < end) {
            if x.tag {
                continue;
            }
            let noun = if ["and", "then", "also"].contains(&x.lower.as_str()) {
                Some("")
            } else if ["my", "our", "his", "her", "their", "its"].contains(&x.lower.as_str()) {
                Some("its")
            } else if user.contains(&x.lower) {
                Some(if subject_words == 1 { "job" } else { "its" })
            } else if FIRST_PERSON.contains(&x.lower.as_str())
                || SELF.contains(&x.lower.as_str())
                || PROXIES.contains(&x.lower.as_str())
            {
                Some("job")
            } else {
                None
            };
            if let Some(noun) = noun {
                subject.replace_range(x.at..x.at + x.raw.len(), noun);
            }
        }
        let subject = without_mentions(&subject).to_lowercase();
        let subject = temporal_subject(&subject);
        let simple_name = i == 1 && capitalised(t[0].raw) && !NOT_NAMES.contains(&prev);
        (!NOT_PAST_AFTER.contains(&prev)
            && !DETERMINERS.contains(&prev)
            && !MODALS.contains(&prev)
            && !clause[..end].contains('`')
            && (subject.is_empty()
                || noun_phrase(subject, true)
                || simple_name
                || ref_word(prev) && subject_words <= 2))
            .then_some(x.at)
    })
}

fn past_verb(w: &str) -> bool {
    w == "picked" || PAST.contains(&w) && !["ago", "yesterday", "earlier", "igår"].contains(&w)
}

fn sha(hash: &str) -> bool {
    (7..=40).contains(&hash.len())
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && hash.bytes().any(|b| b.is_ascii_digit())
}

fn release_action(w: &[String]) -> bool {
    w.iter()
        .any(|w| RELEASE_ACTIONS.iter().any(|root| w.starts_with(root)))
}

fn future_clause(clause: &str, w: &[String]) -> bool {
    let perfect = (0..w.len()).any(|i| perfect_at(w, i));
    let raw = time_words(clause);
    modal_clause(w)
        || w.iter().any(|x| {
            FUTURE_MARKERS.contains(&x.as_str())
                || (!perfect && PLANNED.contains(&x.as_str()))
                || (perfect && WEEKDAYS.contains(&x.as_str()))
                || (x == "first" && !perfect)
                || (x == "today" && !w.iter().any(|w| w == "since"))
        })
        || raw.iter().enumerate().any(|(i, x)| {
            let quantity = i > 0
                && PAST.contains(&raw[i - 1].as_str())
                && raw.get(i + 2).is_some_and(|w| w == "to")
                && [i + 1, i + 3].iter().all(|&j| {
                    raw.get(j)
                        .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                });
            x == "from"
                && !quantity
                && raw.get(i + 1).is_some_and(|next| {
                    next == "now" || time_at(&raw, i + 1) || is_date(&raw[..i + 2])
                })
        })
        || w.windows(3).any(|p| {
            ["in", "within"].contains(&p[0].as_str()) && DURATIONS.contains(&p[2].as_str())
        })
        || FUTURE_PHRASES.iter().any(|p| has_phrase(w, p))
}

// Positive noun grammar prevents an unknown finite verb from borrowing a host's tense.
fn noun_phrase(clause: &str, labels: bool) -> bool {
    if !labels && clause.contains('`') {
        return false;
    }
    let stripped = clause
        .split('`')
        .enumerate()
        .map(|(i, s)| {
            if i % 2 == 0 {
                s
            } else if s.chars().all(|c| c.is_alphanumeric() || "_-./".contains(c)) {
                " code "
            } else {
                " invalid "
            }
        })
        .collect::<String>();
    let raw = time_words(&stripped);
    let mut w: Vec<&str> = raw.iter().map(|s| s.trim_end_matches(':')).collect();
    if w.first() == Some(&"and") {
        w.remove(0);
    }
    !w.is_empty()
        && w.split(|w| ["after", "before", "on", "in", "of", "for"].contains(w))
            .all(|part| {
                let p = part
                    .iter()
                    .position(|w| {
                        !(DEFINITE.contains(w)
                            || NOMINAL_MODIFIERS.contains(w)
                            || labels && w.ends_with("'s")
                            || w.contains('_')
                            || w.contains(':') && w.starts_with(|c: char| c.is_ascii_digit()))
                    })
                    .map_or(&part[part.len()..], |i| &part[i..]);
                let p = if p.len() == 2
                    && part.first().is_some_and(|w| DEFINITE.contains(w))
                    && p[0].chars().all(char::is_alphabetic)
                    && THINGS.contains(&p[1])
                {
                    &p[1..]
                } else {
                    p
                };
                p.first().is_some_and(|noun| {
                    THINGS.contains(noun)
                        || ref_word(noun)
                        || noun.split_once('-').is_some_and(|(prefix, id)| {
                            !prefix.is_empty()
                                && prefix.chars().all(char::is_alphabetic)
                                && !id.is_empty()
                                && id.chars().all(|c| c.is_ascii_digit())
                        })
                        || EVENTS.contains(noun)
                        || ["slot", "review", "code"].contains(noun)
                }) && p[1..].iter().all(|w| *w == "code" || ref_word(w))
            })
}

fn nominal_subject(clause: &str, user: &[String]) -> bool {
    let t = tokens(clause);
    let clean = without_mentions(clause).to_lowercase();
    let clean = clean
        .trim()
        .trim_start_matches(|c: char| !c.is_alphabetic() && c != '`');
    let clean = clean.strip_prefix("and ").unwrap_or(clean);
    let clean = clean
        .rsplit_once(char::is_whitespace)
        .filter(|(_, last)| ["would", "could", "should"].contains(last))
        .map_or(clean, |(rest, _)| rest);
    !personal(clause, &t, user)
        && !t.iter().any(|x| PROXIES.contains(&x.lower.as_str()))
        && (noun_phrase(clean, true) || ["it", "that", "this"].contains(&clean.trim()))
        && !release_action(&words(clean))
}

fn perfect_at(w: &[String], i: usize) -> bool {
    w.get(i..i + 3).is_some_and(|p| {
        ["would", "could", "should"].contains(&p[0].as_str())
            && p[1] == "have"
            && (p[2] == "been" || past_verb(&p[2]))
    })
}

fn modal_clause(w: &[String]) -> bool {
    w.iter().enumerate().any(|(i, x)| {
        [
            "will", "ll", "would", "can", "could", "shall", "should", "gonna", "must",
        ]
        .contains(&x.as_str())
            && !perfect_at(w, i)
    })
}

/// These meanings survive every subject attribution and every tense.
fn decision_or_estimate(w: &[String]) -> bool {
    w.iter()
        .any(|w| (approval(w) && w != "approvals") || DECISION_WORDS.contains(&w.as_str()))
        || w.iter().enumerate().any(|(i, x)| {
            let tail = &w[i + 1..];
            let next = tail.first().map_or("", String::as_str);
            let value = tail
                .iter()
                .find(|x| !["a", "the"].contains(&x.as_str()))
                .map_or("", String::as_str);
            ((x == "is" || x == "s" && ["a", "the", "fine", "ok", "okay"].contains(&next))
                && VERDICT_NOUNS.contains(&value))
                || (["plan", "choice", "call", "answer"].contains(&x.as_str()) && next == "is")
                || (["take", "takes"].contains(&x.as_str())
                    && ["about", "it", "this"].contains(&next))
                || (["going", "about", "plan", "plans"].contains(&x.as_str()) && next == "to")
        })
        || DECISION_PHRASES
            .iter()
            .chain(APPROVAL_PHRASES.iter())
            .any(|p| has_phrase(w, p))
}

/// A named coworker's current activity remains a report; future or modal plans do not.
fn present_report(clause: &str, t: &[Token], user: &[String], user_id: &str) -> bool {
    let w = words(clause);
    let raw = time_words(clause);
    third_party(clause, t, false, user, user_id)
        && !timed_clause(&raw, false)
        && !w.iter().any(|w| {
            FUTURE.contains(&w.as_str())
                || WEEKDAYS.contains(&w.as_str())
                || ["tomorrow", "tonight", "by", "eod", "eow"].contains(&w.as_str())
        })
        && t.windows(2)
            .any(|p| BE.contains(&p[0].lower.as_str()) && p[1].lower.ends_with("ing"))
}

/// Every timestamp belongs to a bounded predicate or a recurring schedule object.
fn factual_time(clause: &str, w: &[String], predicate: usize, standalone: bool) -> bool {
    let raw = time_words(clause);
    let perfect = (0..w.len()).any(|i| perfect_at(w, i));
    let mut verb = time_words(&clause[..predicate]).len();
    if perfect && raw.get(verb).is_some_and(|w| w == "have") {
        verb += 1;
    }
    if verb >= raw.len() {
        return false;
    }
    let past = perfect || past_verb(&raw[verb]);
    let recurring = standalone
        && !release_action(w)
        && (has_phrase(w, "hours are")
            || w.iter().any(|x| ["daily", "hourly"].contains(&x.as_str()))
            || w.windows(2).any(|p| {
                ["every", "each", "per"].contains(&p[0].as_str())
                    && (DURATIONS.contains(&p[1].as_str())
                        || p[1].chars().all(|c| c.is_ascii_digit()))
            })
            || has_phrase(w, "a day"));
    let stamps: Vec<_> = (0..raw.len())
        .filter(|&i| time_at(&raw, i) || is_date(&raw[..=i]))
        .collect();
    if stamps.is_empty() {
        return past || recurring;
    }
    if stamps.len() > 1
        && (!standalone
            || raw[stamps[0]..]
                .iter()
                .any(|w| !clock_token(w) && !["and", "utc", "cet", "z"].contains(&w.as_str())))
    {
        return false;
    }
    stamps.into_iter().take(1).all(|i| {
        if i < verb && past {
            let prefix = without_mentions(&clause[..predicate]).to_lowercase();
            return noun_phrase(temporal_subject(&prefix), true);
        }
        if i <= verb {
            return false;
        }
        let mut object = &raw[verb + 1..i];
        if object
            .last()
            .is_some_and(|w| ["at", "on", "from", "during"].contains(&w.as_str()))
        {
            object = &object[..object.len() - 1];
        }
        if past && object.first().is_some_and(|w| past_verb(w)) {
            object = &object[1..];
        }
        past && nominal_object(object)
            || recurring
                && !WEEKDAYS.contains(&raw[i].as_str())
                && object.iter().chain(&raw[i + 1..]).all(|w| schedule_word(w))
    })
}

fn clock_token(w: &str) -> bool {
    let parts: Vec<_> = w.trim_end_matches('z').split(':').collect();
    (2..=3).contains(&parts.len())
        && parts.iter().enumerate().all(|(i, p)| {
            (if i == 0 {
                (1..=2).contains(&p.len())
            } else {
                p.len() == 2
            }) && p.bytes().all(|b| b.is_ascii_digit())
        })
}

fn schedule_word(w: &str) -> bool {
    clock_token(w)
        || w == "and"
        || DURATIONS.contains(&w)
        || [
            "daily", "hourly", "every", "each", "per", "a", "utc", "cet", "z",
        ]
        .contains(&w)
        || w.chars().all(|c| c.is_ascii_digit())
}

fn nominal_object(raw: &[String]) -> bool {
    let w: Vec<_> = raw.iter().map(String::as_str).collect();
    match w.as_slice() {
        [] => true,
        [word] if ["it", "this", "that", "them", "complete", "completed"].contains(word) => true,
        [prep, reference] if ["on", "in", "for"].contains(prep) => ref_word(reference),
        [prep, count, unit] if ["after", "before"].contains(prep) => {
            count.chars().all(|c| c.is_ascii_digit()) && COUNTED.contains(unit)
        }
        _ => noun_phrase(&raw.join(" "), false),
    }
}

fn time_words(clause: &str) -> Vec<String> {
    clause
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != ':')
                .to_lowercase()
        })
        .collect()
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
        && !decision_or_estimate(&tail)
        && !answer_needs_approval(&tail.join(" "))
        && !opinion(&tail.join(" "))
        && !tail.iter().any(|w| FACT_VERBS.contains(&w.as_str()))
        && !embedded_command
        && !users.iter().any(|user| personal(clause, rest, user))
        && !tail.iter().any(|w| w == "happy")
        && !modal_clause(&words(clause))
        && !dated(clause)
}

fn personal(clause: &str, t: &[Token], user: &[String]) -> bool {
    first_person(clause)
        || t.iter().any(|x| {
            user.contains(&x.lower)
                || ["he", "she", "envoy"].contains(&x.lower.as_str())
                || SELF.contains(&x.lower.as_str())
        })
}

fn thing_predicate(clause: &str, t: &[Token], user: &[String]) -> Option<usize> {
    if personal(clause, t, user) || t.iter().any(|x| PROXIES.contains(&x.lower.as_str())) {
        return None;
    }
    let first = t.iter().position(|x| !(x.tag || filler(x)))?;
    let verb = (first + 1..t.len()).find(|&i| {
        FACT_VERBS.contains(&t[i].lower.as_str()) || PAST.contains(&t[i].lower.as_str())
    })?;
    let subject = &clause[..t[verb].at];
    let gerund = t[first].lower.ends_with("ing")
        && action(&t[first].lower).is_some()
        && nominal_object(&time_words(
            &clause[t[first].at + t[first].raw.len()..t[verb].at],
        ));
    (nominal_subject(subject, user) || gerund).then_some(verb)
}

fn asked_sentences(text: &str) -> Vec<(&str, bool)> {
    sentences(text)
        .into_iter()
        .map(|s| {
            let end = s.as_ptr() as usize - text.as_ptr() as usize + s.len();
            (s, text[end..].starts_with('?'))
        })
        .collect()
}

/// An inverted auxiliary owns its question; otherwise the last clause is an elided ask.
fn clauses(sentence: &str, asks: bool) -> Vec<(std::ops::Range<usize>, Kind)> {
    let mut spans = Vec::new();
    let mut start = 0;
    let mut word = None;
    let clock_join = |left: &str, right: &str| {
        let clean = |w: &str| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != ':')
                .to_lowercase()
        };
        right.starts_with(char::is_whitespace)
            && left
                .split_whitespace()
                .rev()
                .take(2)
                .map(clean)
                .find(|w| !["utc", "cet", "z"].contains(&w.as_str()))
                .is_some_and(|w| clock_token(&w))
            && right
                .split_whitespace()
                .next()
                .is_some_and(|w| clock_token(&clean(w)))
    };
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
            if from > start
                && (CLAUSE_WORDS.contains(&w.as_str()) || DISCOURSE.contains(&w.as_str()))
                && !(w == "and" && clock_join(&sentence[..from], &sentence[at..]))
            {
                spans.push(start..from);
                start = from;
            }
        }
        if (matches!(c, ',' | ';' | '—' | '–' | '(' | ')')
            && !(c == ','
                && (grouped_comma(sentence, at)
                    || clock_join(&sentence[..at], &sentence[at + 1..]))))
            || (c == '-' && spaced(at))
        {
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

/// A capitalised verb after an auxiliary is still no subject: "Will Do".
fn inverted(t: &[Token], i: usize) -> bool {
    t.get(i).is_some_and(|x| {
        let w = x.lower.as_str();
        x.tag
            || SUBJECTS.contains(&w)
            || ref_word(w)
            || ((capitalised(x.raw)
                || (x.raw.len() > 1
                    && x.raw.chars().all(char::is_uppercase)
                    && t.get(i + 1).is_some_and(|next| {
                        action(&next.lower).is_some()
                            || PERSON_VERBS.contains(&next.lower.as_str())
                            || IMPERATIVES.contains(&next.lower.as_str())
                    })))
                && !(filler(x)
                    || THEN_WORDS.contains(&w)
                    || w.ends_with("ly")
                    || IN_NAME.contains(&w)
                    || TAKES_ON.contains(&w)
                    || IMPLIES.contains(&w)
                    || COMMITTING.contains(&w)
                    || ALWAYS.contains(&w)
                    || IMPERATIVES.contains(&w)
                    || COMMAND_VERBS.contains(&w)
                    || RELEASES.contains(&w)
                    || PREPOSITIONS.contains(&w)
                    || ELIDED.contains(&w)
                    || action(w).is_some()))
    })
}

fn capitalised(raw: &str) -> bool {
    let mut rest = raw.chars().skip(1);
    raw.starts_with(|c: char| c.is_uppercase())
        && raw.chars().count() > 1
        && rest.all(char::is_lowercase)
}

/// `#12`, as [`pr_refs`] reads it.
fn ref_word(w: &str) -> bool {
    w.strip_prefix("pr")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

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
            || DISCOURSE.contains(&w)
            || LEADING.contains(&w)
            || w.chars().all(|c| c.is_ascii_digit()))
}

/// A working tag owns its verb; an addressee tag does not.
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

/// An inverted thing subject can ask about its own schedule.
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

/// An elided question may ask a time, but cannot disclaim action wording.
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

/// User, first-person and Envoy references prevent third-party attribution.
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

/// A name needs a work predicate or person cue; capitalised fillers are not names.
fn person(t: &[Token], i: usize, user: &[String], user_id: &str, cued: bool) -> bool {
    let x = &t[i];
    let w = x.lower.as_str();
    let other = if x.tag {
        !x.raw.is_empty() && !user_id.is_empty() && x.raw != user_id
    } else {
        (capitalised(x.raw) || (x.raw.len() > 1 && x.raw.chars().all(char::is_uppercase)))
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
            || works(t, i)
            || (!x.tag
                && t.get(i + 1).is_some_and(|n| {
                    (capitalised(n.raw) || n.raw.chars().all(char::is_uppercase))
                        && !user.contains(&n.lower)
                        && !NOT_NAMES.contains(&n.lower.as_str())
                        && !ASSIGNS.contains(&n.lower.as_str())
                        && !SUBJECTS.contains(&n.lower.as_str())
                })
                && works(t, i + 1)))
}

/// A tag owns only an explicit progressive verb; otherwise it is the addressee.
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

/// Subjectless auxiliaries and elliptical offers belong to the user.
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

/// A time or work in progress accepts an ask of the user.
pub fn accepts(reply: &str) -> bool {
    let parsed = pr_refs(reply);
    let read = Reading::new(&parsed, &crate::user::name(), "", false, &[]);
    read.proposes
        || sentences(&read.own).into_iter().any(timed)
        || sentences(&without_mentions(reply)).into_iter().any(|s| {
            let w = words(s);
            let progressive = w
                .windows(2)
                .any(|p| BE.contains(&p[0].as_str()) && p[1].ends_with("ing"));
            yes_no_opener(s)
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
            out.push_str(" PR");
        } else {
            out.push(c);
        }
    }
    out
}

fn grouped_comma(text: &str, at: usize) -> bool {
    let b = text.as_bytes();
    at > 0
        && b[at - 1].is_ascii_digit()
        && b.get(at + 1..at + 4)
            .is_some_and(|s| s.iter().all(u8::is_ascii_digit))
        && b.get(at + 4).is_none_or(|c| !c.is_ascii_digit())
}

/// The baseline temporal screen, also used by relays.
fn timed(sentence: &str) -> bool {
    // Thousands separators must not turn a count into "for 1" followed by another clause.
    let sentence: String = sentence
        .char_indices()
        .filter_map(|(at, c)| (!(c == ',' && grouped_comma(sentence, at))).then_some(c))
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

fn time_at(raw: &[String], i: usize) -> bool {
    let t = &raw[i];
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    let clock = (1..=2).contains(&digits)
        && (t[digits..].starts_with(':') || ["am", "pm"].contains(&&t[digits..]));
    let prev = i.checked_sub(1).map_or("", |j| raw[j].as_str());
    let next = raw.get(i + 1).map_or("", String::as_str);
    let number = !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
    let hour = number && t.len() <= 2;
    clock
        || (hour && ["am", "pm"].contains(&next))
        || (hour
            && (HOUR_BEFORE.contains(&prev) || (i == 0 && ["works", "is"].contains(&next)))
            && !COUNTED.contains(&next))
        || (["noon", "midday", "later"].contains(&t.as_str())
            && (next.is_empty() || ["today", "tonight", "this"].contains(&next)))
        || (["in", "within"].contains(&prev)
            && (number || ["a", "an"].contains(&t.as_str()))
            && DURATIONS.contains(&next))
}

fn timed_clause(raw: &[String], past: bool) -> bool {
    raw.iter().enumerate().any(|(i, _)| {
        let prev = i.checked_sub(1).map_or("", |j| raw[j].as_str());
        time_at(raw, i)
            && !(prev == "since"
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

/// Questions can ask possibilities without asserting uncertainty.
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
    if decision_or_estimate(rest)
        || modal_clause(rest)
        || rest.iter().any(|w| {
            [
                "plan",
                "decision",
                "rollout",
                "merge",
                "deployment",
                "happening",
                "cancelled",
                "canceled",
            ]
            .contains(&w.as_str())
        })
    {
        return false;
    }
    let statement = rest.join(" ");
    let present_fact = thing_predicate(&statement, &tokens(&statement), user).is_some()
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

/// Offers need an opening phrase or the user's work after "what if".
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

/// Work verbs take ownership after an explicit or elided subject, modal or be-form.
/// Noun labels, imperative requests and questions about the work do not take ownership.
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
        raw.windows(s.user.len() + 1).enumerate().any(|(i, x)| {
            x[..s.user.len()]
                .iter()
                .map(|t| t.to_lowercase())
                .eq(s.user.iter().cloned())
                && !raw
                    .get(i + s.user.len() + 1)
                    .is_some_and(|x| x.eq_ignore_ascii_case("s"))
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

#[rustfmt::skip]
mod vocab {
    pub(super) const DETERMINERS: &[&str] = &[
        "a", "an", "the", "this", "that", "these", "those", "my", "our", "his", "her", "its", "their", "your", "some", "any", "each", "every", "all", "both", "either", "neither", "no", "another", "enough", "several", "few", "many", "much", "more", "most", "less", "least", "fewer",
    ];
    pub(super) const NOMINAL_MODIFIERS: &[&str] = &[
        "a", "an", "first", "last", "previous", "prior", "scheduled", "planned",
        "eligible", "total", "active", "stored", "current",
    ];
    pub(super) const DECISION_PHRASES: &[&str] = &[
        "right move", "way forward", "good to merge", "is safe to", "is ready to",
        "green light", "on board", "fine with",
    ];
    pub(super) const FUTURE_PHRASES: &[&str] = &["set for", "this afternoon", "this evening", "goes ahead", "is on"];
    pub(super) const RELEASE_ACTIONS: &[&str] = &["merge", "deploy", "ship", "release", "rollout", "rollback", "revert"];
    pub(super) const FUTURE_MARKERS: &[&str] = &[
        "by", "until", "till", "due", "target", "next", "tomorrow", "tonight", "later",
        "eod", "eow", "starting", "starts", "once", "if", "provided", "unless", "when",
    ];
    pub(super) const PLANNED: &[&str] = &["scheduled", "planned", "rescheduled", "expected", "postponed"];
    pub(super) const DECISION_WORDS: &[&str] = &[
        "agree", "agreed", "agreement", "authorized", "authorised", "decided", "decision",
        "deal", "settled", "consensus", "chosen", "verdict", "eta", "estimate",
    ];
    pub(super) const VERDICT_NOUNS: &[&str] = &["plan", "choice", "call", "answer", "fix", "one", "go", "yes", "fine", "ok", "okay"];
    pub(super) const EVENTS: &[&str] = &["tick", "event", "run", "pass", "commit", "merge", "deploy", "restart", "build", "release"];
    pub(super) const DISCOURSE: &[&str] = &["so", "hence", "therefore", "provided", "because", "although", "if", "unless"];
    pub(super) const THINGS: &[&str] = &[
        "system", "service", "worker", "cache", "ci", "job", "pass", "router", "adapter", "bridge",
        "database", "sql", "config", "store", "calls", "requests", "request", "call", "facade",
        "catalog", "products", "product", "tick", "count", "hours", "mappings", "records",
        "entries", "entrypoint", "library", "code", "change", "queries", "query", "lookups",
        "lookup", "gate", "guard", "mirror", "batch", "batches", "pr", "build", "run",
        "export", "migration", "rollout", "notes", "logs",
    ];
    pub(super) const PROXIES: &[&str] = &[
        "team", "teams", "clan", "group", "owner", "boss", "reviewer", "dwarf", "dwarves",
        "agent", "agents", "somebody", "someone", "anybody", "anyone", "people", "person",
        "my", "our", "his", "her", "their", "lady", "sir", "master", "mr",
    ];
    pub(super) const DOMAIN_ACTIONS: &[&str] = &[
        "merge", "merges", "merged", "merging", "deploy", "deploys", "deployed", "deploying",
        "roll", "rolls", "rolled", "rolling", "rollback", "revert", "reverts", "reverted",
        "run", "runs", "running", "ran", "keep", "keeps", "kept", "stay", "stays", "stayed",
        "pick", "picks", "picked", "commit", "commits", "committing", "committed",
        "ship", "ships", "shipped", "start", "starts", "started",
        "turn", "turns", "take", "takes",
    ];
    /// Predicates of system state and behavior; never a noun phrase on their own.
    pub(super) const FACT_VERBS: &[&str] = &[
        "is", "isn", "are", "aren", "was", "were", "has", "have", "had", "does", "doesn", "did", "didn",
        "keeps", "keep", "stays", "stay", "runs", "ran", "starts", "started", "completed",
        "deploys", "filters", "keys", "recommends", "cost", "take", "takes", "picked",
        "resolves", "gets", "reads", "waits", "receives", "contains", "carries", "leaves", "went",
        "ships", "lands", "reruns", "cannot", "calls", "builds", "built", "turns", "counts", "fails", "skips", "kept", "show", "makes", "creates", "deletes", "depends", "depend", "depended", "relies", "rely", "relied", "based",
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
        "min", "mins", "minute", "minutes", "h", "hour", "hours", "sec", "second", "seconds", "day", "days", "week", "weeks", "month", "months",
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
    fn reference_tokens_are_unambiguous() {
        assert!(!super::ref_word("apr2026"));
        assert!(!super::ref_word("webpr27"));
        assert!(super::ref_word("pr27"));
        let text = super::pr_refs("web#27 and #31, apr2026");
        assert_eq!(
            super::tokens(&text)
                .iter()
                .filter(|t| super::ref_word(&t.lower))
                .count(),
            2
        );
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
            let (name, text) = (format!("Ana {p} Berg"), format!("{} wants B.", title(p)));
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
                _ => format!("Will Sam {w} #12 on Friday?"),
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
