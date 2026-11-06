//! A fact is verified only when its quote came out of a real read of the matching kind in the
//! run's own stream; the helper's prose never decides it.

use super::command::{Class, class_of};
use super::{Fact, Kind};
use crate::prompt::prose as norm;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub name: String,
    pub input: Value,
    pub output: String,
}

#[derive(Debug, Default)]
pub struct Transcript {
    /// Successful main-thread calls, in order.
    pub calls: Vec<Call>,
    pub structured: Option<Value>,
    pub subtype: Option<String>,
    pub cost_usd: Option<f64>,
}

pub fn parse(text: &str) -> Transcript {
    let mut out = Transcript::default();
    let mut pending: HashMap<String, (String, Value)> = HashMap::new();
    for line in text.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if !event["parent_tool_use_id"].is_null() {
            continue;
        }
        match event["type"].as_str() {
            Some("assistant") => {
                for part in event["message"]["content"].as_array().into_iter().flatten() {
                    if part["type"] == "tool_use"
                        && let (Some(id), Some(name)) = (part["id"].as_str(), part["name"].as_str())
                    {
                        pending.insert(id.into(), (name.into(), part["input"].clone()));
                    }
                }
            }
            Some("user") => {
                for part in event["message"]["content"].as_array().into_iter().flatten() {
                    if part["type"] != "tool_result" || part["is_error"] == true {
                        continue;
                    }
                    let Some((name, input)) = part["tool_use_id"]
                        .as_str()
                        .and_then(|id| pending.remove(id))
                    else {
                        continue;
                    };
                    let output = match &part["content"] {
                        Value::String(s) => s.clone(),
                        Value::Array(parts) => parts
                            .iter()
                            .filter_map(|p| p["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                        _ => String::new(),
                    };
                    out.calls.push(Call {
                        name,
                        input,
                        output,
                    });
                }
            }
            Some("result") => {
                out.structured = Some(event["structured_output"].clone()).filter(|v| !v.is_null());
                out.subtype = event["subtype"].as_str().map(str::to_owned);
                out.cost_usd = event["total_cost_usd"].as_f64();
            }
            _ => {}
        }
    }
    out
}

/// Marks each fact verified or not; `roots` are the helper's `--add-dir` roots.
pub fn verify(facts: &mut [Fact], calls: &[Call], roots: &[PathBuf]) {
    let roots: Vec<PathBuf> = roots.iter().filter_map(|r| r.canonicalize().ok()).collect();
    let reads: Vec<Read> = calls
        .iter()
        .filter_map(|call| {
            Some(Read {
                class: class(call, &roots)?,
                call,
                input: norm(&call.input.to_string()),
                inputs: leaves(&call.input).iter().map(|s| norm(s)).collect(),
            })
        })
        .collect();
    for fact in facts {
        fact.verified = verified(fact, &reads);
    }
}

/// A call with what doesn't depend on the fact: its class and normalized input.
struct Read<'a> {
    class: Class,
    call: &'a Call,
    input: String,
    inputs: Vec<String>,
}

fn verified(fact: &Fact, reads: &[Read]) -> bool {
    let quote = norm(&fact.quote);
    if quote.chars().count() < 12
        || quote.chars().filter(|c| c.is_alphanumeric()).count() < 6
        || !numbers_quoted(fact, &quote)
    {
        return false;
    }
    reads.iter().any(
        |Read {
             class,
             call,
             input,
             inputs,
         }| {
            let class = *class;
            if !class.proves(fact.kind) {
                return false;
            }
            if input.contains(&quote) || inputs.iter().any(|s| s.contains(&quote)) {
                return false;
            }
            // Error-shaped replies from outside servers can wrap a caller-chosen string.
            if class.wraps_input()
                && inputs
                    .iter()
                    .any(|s| s.chars().count() >= 12 && quote.contains(s.as_str()))
            {
                return false;
            }
            evidence(class, call, &fact.reference, input, inputs, &quote)
                .is_some_and(|e| e.iter().any(|e| norm(e).contains(&quote)))
        },
    )
}

/// Every number in the claim is a whole number of the quote, or an aligned part of one for a
/// time or date, or the key its bound ref names (`#N`, a ticket key, a Slack ts). A hash or id
/// in the claim must occur in the quote as a whole word.
fn numbers_quoted(fact: &Fact, quote: &str) -> bool {
    fact.claim.split_whitespace().all(|t| {
        let key = without_thousands(t);
        let key = key
            .trim_start_matches(['(', '[', '{', '"', '\'', '`'])
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '`']);
        names_key(fact, key) || unbacked(t, &[quote]).is_none()
    })
}

/// The first number, hash or id in `text` found in none of `places`, as `numbers_quoted` matches
/// a claim to its quote: a hash or id as a whole word, a number as a whole number or an aligned
/// part of a time or date. `None` when every one is backed.
pub fn unbacked(text: &str, places: &[&str]) -> Option<String> {
    let places: Vec<String> = places.iter().map(|p| without_thousands(p)).collect();
    let quoted: Vec<Run> = places
        .iter()
        .flat_map(|p| runs(p))
        .filter(|q| !q.in_word)
        .collect();
    text.split_whitespace().find_map(|t| {
        // Runs are ASCII digits, so no other numeric character (², ½, ①) could be matched.
        if let Some(digit) = t.chars().find(|c| c.is_numeric() && !c.is_ascii_digit()) {
            return Some(digit.to_string());
        }
        let token = without_thousands(t);
        let (ids, rest) = split_ids(&token);
        let id = ids.into_iter().find(|id| {
            !places
                .iter()
                .any(|p| occurs(p, id, |c| c.is_ascii_alphanumeric()))
        });
        id.map(str::to_owned).or_else(|| {
            runs(&rest)
                .iter()
                .find(|r| {
                    !quoted
                        .iter()
                        .any(|q| q.letter == r.letter && within(q.text, r.text))
                })
                .map(|r| {
                    format!(
                        "{}{}",
                        r.letter.map(String::from).unwrap_or_default(),
                        r.text
                    )
                })
        })
    })
}

/// `text` without thousands separators: a comma with 1 to 3 digits of a whole number before it
/// and exactly three digits after, so `10:31:42,123` and `0.2,500` keep theirs.
fn without_thousands(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let group = |i: usize| {
        let before = (1..=i).take_while(|k| digit(i - k)).count();
        (1..=3).contains(&before)
            && !(before < i && JOINERS.contains(&chars[i - before - 1]))
            && (1..=3).all(|k| digit(i + k))
            && !digit(i + 4)
    };
    chars
        .iter()
        .enumerate()
        .filter(|&(i, &c)| !(c == ',' && group(i)))
        .map(|(_, c)| c)
        .collect()
}

/// The token's hashes and ids, and the rest of the token for the number rule.
fn split_ids(token: &str) -> (Vec<&str>, String) {
    let mut ids = Vec::new();
    let rest = token
        .split_inclusive(|c: char| !c.is_ascii_alphanumeric())
        .map(|piece| {
            let word = piece.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
            if id_word(word) {
                ids.push(word);
                format!(" {}", &piece[word.len()..])
            } else {
                piece.to_owned()
            }
        })
        .collect();
    (ids, rest)
}

/// A hash or id: digits inside a word, or 7+ hex characters with both letters and digits.
fn id_word(word: &str) -> bool {
    word.bytes().any(|b| b.is_ascii_digit())
        && (runs(word).iter().any(|r| r.in_word)
            || word.len() >= 7
                && word.bytes().all(|b| b.is_ascii_hexdigit())
                && word.bytes().any(|b| b.is_ascii_alphabetic()))
}

const JOINERS: [char; 5] = ['.', ':', '-', '/', 'T'];

struct Run<'a> {
    text: &'a str,
    /// The letter right before it, as in `p95`.
    letter: Option<char>,
    /// Followed by a letter and another digit: part of a hash or id, not a number.
    in_word: bool,
}

/// Maximal digit runs, joined across one `JOINERS` character between digits.
fn runs(text: &str) -> Vec<Run<'_>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let at = |i: usize| chars.get(i).map(|(_, c)| *c);
    let digit = |i: usize| at(i).is_some_and(|c| c.is_ascii_digit());
    let letter = |i: usize| at(i).is_some_and(|c| c.is_ascii_alphabetic());
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !digit(i) {
            i += 1;
            continue;
        }
        let mut j = i;
        while digit(j + 1) || (at(j + 1).is_some_and(|c| JOINERS.contains(&c)) && digit(j + 2)) {
            j += 1;
        }
        let letters = (j + 1..chars.len()).take_while(|k| letter(*k)).count();
        out.push(Run {
            text: &text[chars[i].0..chars[j].0 + 1],
            letter: i.checked_sub(1).filter(|p| letter(*p)).and_then(at),
            in_word: (1..=4).contains(&letters) && digit(j + 1 + letters),
        });
        i = j + 1;
    }
    out
}

/// A bare number must be the whole quoted number; one with joiners (a time, a date) may be an
/// aligned part of a longer one.
fn within(quoted: &str, number: &str) -> bool {
    if !number.contains(JOINERS) {
        return quoted == number;
    }
    quoted.match_indices(number).any(|(at, _)| {
        (at == 0 || quoted[..at].ends_with(JOINERS))
            && (at + number.len() == quoted.len()
                || quoted[at + number.len()..].starts_with(JOINERS))
    })
}

fn names_key(fact: &Fact, token: &str) -> bool {
    match fact.kind {
        Kind::Pr => pr_ref(&fact.reference).is_some_and(|(_, n)| {
            token
                .rsplit_once('#')
                .is_some_and(|(_, k)| k == n.to_string())
        }),
        Kind::Ticket => token.eq_ignore_ascii_case(ticket_key(&fact.reference)),
        Kind::Slack => slack_ts(&fact.reference) == Some(token),
        _ => false,
    }
}

/// Whether `needle` occurs in `hay` with no `inner` character right before or after it.
fn occurs(hay: &str, needle: &str, inner: impl Fn(char) -> bool) -> bool {
    !needle.is_empty()
        && hay.match_indices(needle).any(|(at, _)| {
            !hay[..at].chars().next_back().is_some_and(&inner)
                && !hay[at + needle.len()..].chars().next().is_some_and(&inner)
        })
}

fn class(call: &Call, roots: &[PathBuf]) -> Option<Class> {
    match class_of(&call.name)? {
        Class::File => {
            let path = call.input["file_path"]
                .as_str()
                .or_else(|| call.input["path"].as_str())?;
            let path = Path::new(path).canonicalize().ok()?;
            roots
                .iter()
                .any(|r| path.starts_with(r))
                .then_some(Class::File)
        }
        Class::Lookup => match call.input["op"].as_str()? {
            "git_log" | "git_show" | "git_grep" => Some(Class::Git),
            "gh_file" => Some(Class::GitHubFile),
            "pr_view" | "pr_list" => Some(Class::Pr),
            _ => None,
        },
        class => Some(class),
    }
}

impl Class {
    fn proves(self, kind: Kind) -> bool {
        match kind {
            Kind::Code | Kind::Doc => {
                matches!(self, Class::File | Class::Git | Class::GitHubFile)
            }
            Kind::Pr => self == Class::Pr,
            Kind::Ticket => self == Class::Ticket,
            Kind::Log => self == Class::LogSearch,
            Kind::Metric => self == Class::Metric,
            Kind::Slack => self == Class::Slack,
            Kind::Ledger => self == Class::Ledger,
        }
    }

    /// Outside replies that can echo a caller-chosen string; log hit `_source`s are stored
    /// documents, so not those.
    fn wraps_input(self) -> bool {
        matches!(
            self,
            Class::Ticket | Class::Metric | Class::Slack | Class::Ledger
        )
    }
}

/// What a call shows about the ref's source, or `None` when the call isn't a read of it.
fn evidence(
    class: Class,
    call: &Call,
    reference: &str,
    input: &str,
    inputs: &[String],
    quote: &str,
) -> Option<Vec<String>> {
    let reference = reference.trim();
    let op = call.input["op"].as_str().unwrap_or_default();
    if class == Class::GitHubFile {
        return github_evidence(call, reference);
    }
    if matches!(class, Class::File | Class::Git)
        && let Some(cited) = branch_ref(reference)
    {
        let lined = code_path(reference).len() < reference.len();
        return cited.and_then(|c| branch_evidence(class, call, op, c, lined, quote));
    }
    if op == "git_log" {
        // A log binds only a branch or commit ref.
        return None;
    }
    if matches!(class, Class::File | Class::Git) && call.name != "Grep" && op != "git_grep" {
        let path = call.input["file_path"]
            .as_str()
            .or_else(|| call.input["path"].as_str())?;
        if !names_file(path, reference) {
            return None;
        }
        if call.name != "Read" {
            return Some(vec![call.output.clone()]);
        }
        let text = call.output.lines().map(|l| {
            l.trim_start()
                .split_once('\t')
                .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .map_or(l, |(_, rest)| rest)
        });
        return Some(vec![text.collect::<Vec<_>>().join("\n")]);
    }
    if call.name == "Grep"
        && call.input["path"]
            .as_str()
            .is_some_and(|p| Path::new(p).is_file() && names_file(p, reference))
    {
        // Grep over one file prints its lines without the path.
        return Some(vec![call.output.clone()]);
    }
    if matches!(class, Class::File | Class::Git) {
        // Grep prints `path:line:text`, git grep `ref:path:line:text`.
        let field = usize::from(op == "git_grep");
        let lines: Vec<String> = call
            .output
            .lines()
            .filter(|l| {
                l.split(':')
                    .nth(field)
                    .is_some_and(|p| names_file(p, reference))
            })
            .map(str::to_owned)
            .collect();
        return (!lines.is_empty()).then_some(lines);
    }
    let (parsed, raw) = json_in(&call.output)?;
    let raw = norm(raw);
    if input.contains(&raw) || inputs.iter().any(|s| s.contains(&raw)) {
        return None;
    }
    match class {
        Class::Pr => {
            let (repo, number) = pr_ref(reference)?;
            if !call.input["repo"]
                .as_str()
                .is_some_and(|r| r.eq_ignore_ascii_case(&repo))
            {
                return None;
            }
            if op == "pr_list" {
                let item = parsed
                    .as_array()?
                    .iter()
                    .find(|i| i["number"].as_u64() == Some(number))?;
                return Some(chunks(item));
            }
            (call.input["number"].as_u64() == Some(number)).then(|| {
                let mut all = chunks(&parsed);
                all.push(call.output.clone());
                all
            })
        }
        Class::LogSearch => {
            let index = reference.split_whitespace().next().unwrap_or_default();
            if index.chars().count() < 4 || !occurs(input, index, char::is_alphanumeric) {
                return None;
            }
            let responses = parsed["responses"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![parsed.clone()]);
            let sources: Vec<String> = responses
                .iter()
                .flat_map(|r| r["hits"]["hits"].as_array().into_iter().flatten())
                .filter(|hit| !hit["_source"].is_null())
                .flat_map(|hit| chunks(&hit["_source"]))
                .collect();
            Some(sources)
        }
        Class::Ticket | Class::Slack => {
            let key = match class {
                Class::Ticket => ticket_key(reference),
                _ => slack_ts(reference)?,
            };
            if key.chars().count() < 4 {
                return None;
            }
            // A single-entity read binds whole, but only to the entity it names.
            let named_in_input = ["id", "issueId", "ts"].iter().any(|k| {
                call.input[*k]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(key))
            });
            // Its own fields, not a parent's or child's identifier.
            let carries_key = parsed.as_object().is_some_and(|o| {
                o.values()
                    .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(key)))
            });
            let get = call.name.starts_with("mcp__linear__get_");
            if named_in_input || get && carries_key {
                return Some(chunks(&parsed));
            }
            // A list binds only the element that carries the key.
            let mut all = Vec::new();
            objects(&parsed, &mut |o| {
                if o.values()
                    .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(key)))
                {
                    all.extend(chunks(&Value::Object(o.clone())));
                }
            });
            (!all.is_empty()).then_some(all)
        }
        Class::Metric | Class::Ledger => {
            let key = match class {
                Class::Metric => reference.split_whitespace().next().unwrap_or_default(),
                _ => reference,
            };
            // An endpoint or note read names its source in the input; a listing in its output.
            let by_input = call.name.ends_with("call_endpoint") || call.name.ends_with("read_note");
            let named = key.chars().count() >= 4
                && if by_input {
                    inputs.iter().any(|s| s.eq_ignore_ascii_case(key))
                } else {
                    let output = call.output.to_lowercase();
                    occurs(&output, &key.to_lowercase(), char::is_alphanumeric)
                };
            named.then(|| chunks(&parsed))
        }
        Class::File | Class::Git | Class::GitHubFile | Class::Lookup | Class::Unverified => None,
    }
}

/// Rev spellings a cited ref may use for origin's default branch, the only branch git lookups
/// read; `git_grep` prints the long form.
const DEFAULT_REVS: [&str; 6] = [
    "origin/main",
    "origin/master",
    "origin/HEAD",
    "refs/remotes/origin/main",
    "refs/remotes/origin/master",
    "refs/remotes/origin/HEAD",
];

/// A ref naming a branch, `<repo>@<rev>:<path>[:line]`, or a commit, `<repo>@<default rev>`, as
/// `(repo, rev, path)` with an empty path for a commit; `Some(None)` for any other `<repo>@…`
/// ref, which no read verifies.
fn branch_ref(reference: &str) -> Option<Option<(&str, &str, &str)>> {
    let (repo, rest) = code_path(reference).split_once('@')?;
    match rest.split_once(':') {
        Some((_, "")) => Some(None),
        Some((rev, path)) => Some(Some((repo, rev, path))),
        None if DEFAULT_REVS.contains(&rest) => Some(Some((repo, rest, ""))),
        // A path with `@` in a folder name (`node_modules/@scope/…`) has a `/` before it.
        None if !repo.contains('/') => Some(None),
        None => None,
    }
}

/// Only a default-branch read of the ref's repo and exact path shows its file, and only a log
/// of that path (none, for a commit ref) its commits; a Read of a checkout never does. A log
/// binds one commit line at a time, the one whose sha the quote holds, and never a `:line`.
fn branch_evidence(
    class: Class,
    call: &Call,
    op: &str,
    (repo, rev, path): (&str, &str, &str),
    lined: bool,
    quote: &str,
) -> Option<Vec<String>> {
    let name = |r: &'_ str| {
        r.trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(r)
            .to_owned()
    };
    // A relative `owner/name` is the GitHub form, never a clone.
    let same_repo = (!repo.contains('/') || repo.starts_with('/'))
        && call.input["repo"]
            .as_str()
            .is_some_and(|r| name(r) == name(repo));
    if class != Class::Git || !DEFAULT_REVS.contains(&rev) || !same_repo {
        return None;
    }
    let input_path = call.input["path"].as_str().unwrap_or_default();
    if op == "git_log" {
        if lined || input_path != path {
            return None;
        }
        let lines = commit_lines(&call.output, quote);
        return (!lines.is_empty()).then_some(lines);
    }
    if op == "git_grep" {
        let lines: Vec<String> = call
            .output
            .lines()
            .filter(|l| l.split(':').nth(1) == Some(path))
            .map(str::to_owned)
            .collect();
        return (!lines.is_empty()).then_some(lines);
    }
    (input_path == path).then(|| vec![call.output.clone()])
}

/// `git log` lines (`<sha> <date> <subject>`) whose own sha the quote holds.
fn commit_lines(output: &str, quote: &str) -> Vec<String> {
    output
        .lines()
        .filter(|line| {
            line.split_whitespace().next().is_some_and(|sha| {
                (7..=64).contains(&sha.len())
                    && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                    && occurs(quote, sha, |c| c.is_ascii_alphanumeric())
            })
        })
        .map(str::to_owned)
        .collect()
}

/// A `gh_file` read binds only the ref its header line names; the header itself isn't evidence.
fn github_evidence(call: &Call, reference: &str) -> Option<Vec<String>> {
    let (header, body) = call.output.split_once('\n')?;
    let (repo, rest) = header.split_once('@')?;
    let (cited_repo, cited_rest) = code_path(reference).split_once('@')?;
    (repo.eq_ignore_ascii_case(cited_repo) && rest == cited_rest).then(|| vec![body.to_owned()])
}

/// Whether `path` is the file `reference` cites: the same path, or ending in a dir/file tail of
/// it (a repo prefix the helper guessed may differ).
fn names_file(path: &str, reference: &str) -> bool {
    let cited = code_path(reference);
    if path == cited {
        return true;
    }
    let parts: Vec<&str> = cited.split('/').filter(|p| !p.is_empty()).collect();
    (0..parts.len().saturating_sub(1)).any(|k| {
        let tail = parts[k..].join("/");
        path == tail || path.ends_with(&format!("/{tail}"))
    })
}

fn ticket_key(reference: &str) -> &str {
    reference.trim().rsplit('/').next().unwrap_or_default()
}

fn slack_ts(reference: &str) -> Option<&str> {
    reference
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .rfind(|t| t.contains('.') && t.len() >= 4)
}

/// `owner/repo#N` or a GitHub pull URL.
fn pr_ref(reference: &str) -> Option<(String, u64)> {
    let reference = reference
        .trim()
        .trim_start_matches("https://github.com/")
        .replace("/pull/", "#");
    let (repo, number) = reference.split_once('#')?;
    let number = number
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    repo.contains('/').then(|| (repo.to_owned(), number))
}

/// The path of `path:line`, `path:12-30` or `path#L12`.
fn code_path(reference: &str) -> &str {
    let reference = reference.trim();
    let reference = reference.split("#L").next().unwrap_or(reference);
    match reference.rsplit_once(':') {
        Some((path, line))
            if !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit() || b == b'-') =>
        {
            path
        }
        _ => reference,
    }
}

fn leaves(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => stack.extend(a),
            Value::Object(o) => stack.extend(o.values()),
            _ => {}
        }
    }
    out
}

/// String values plus every object as compact JSON, so numbers can be quoted too.
fn chunks(value: &Value) -> Vec<String> {
    let mut out = leaves(value);
    objects(value, &mut |o| {
        out.push(serde_json::to_string(o).unwrap_or_default())
    });
    out
}

fn objects(value: &Value, each: &mut impl FnMut(&serde_json::Map<String, Value>)) {
    match value {
        Value::Object(o) => {
            each(o);
            o.values().for_each(|v| objects(v, each));
        }
        Value::Array(a) => a.iter().for_each(|v| objects(v, each)),
        _ => {}
    }
}

/// The JSON that makes up `text`, whole or after a label line, and its raw text.
fn json_in(text: &str) -> Option<(Value, &str)> {
    let parse = |raw: &str| serde_json::from_str(raw).ok();
    parse(text).map(|v| (v, text)).or_else(|| {
        let raw = &text[text.find(['{', '['])?..];
        parse(raw).map(|v| (v, raw))
    })
}

#[cfg(test)]
#[path = "verify_tests.rs"]
mod tests;
