//! A fact is verified only when its quote came out of a real read of the matching kind in the
//! run's own stream; the helper's prose never decides it.

use super::command::{Class, class_of};
use super::{Fact, Kind};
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
    for fact in facts {
        fact.verified = verified(fact, calls, roots);
    }
}

fn verified(fact: &Fact, calls: &[Call], roots: &[PathBuf]) -> bool {
    let quote = norm(&fact.quote);
    if quote.chars().count() < 12
        || quote.chars().filter(|c| c.is_alphanumeric()).count() < 6
        || !numbers_quoted(fact, &quote)
    {
        return false;
    }
    calls.iter().any(|call| {
        let Some(class) = class(call, roots) else {
            return false;
        };
        if !class.proves(fact.kind) {
            return false;
        }
        let input = norm(&call.input.to_string());
        let inputs: Vec<String> = leaves(&call.input).iter().map(|s| norm(s)).collect();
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
        evidence(class, call, &fact.reference, &input, &inputs)
            .is_some_and(|e| e.iter().any(|e| norm(e).contains(&quote)))
    })
}

/// Every claim token with a digit occurs in the quote, not inside a longer number, or is the
/// key its bound ref names (`#N`, a ticket key, a Slack ts).
fn numbers_quoted(fact: &Fact, quote: &str) -> bool {
    let quote = quote.replace(',', "");
    fact.claim
        .split_whitespace()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .map(|t| {
            t.replace(',', "")
                .trim_start_matches(['(', '[', '{', '"', '\'', '`'])
                .trim_end_matches(['.', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '`'])
                .to_owned()
        })
        .all(|t| {
            t.is_empty()
                || occurs(&quote, t.trim_start_matches('#'), |c| c.is_ascii_digit())
                || names_key(fact, &t)
        })
}

fn names_key(fact: &Fact, token: &str) -> bool {
    match fact.kind {
        Kind::Pr => pr_ref(&fact.reference)
            .is_some_and(|(_, n)| token.rsplit('#').next() == Some(n.to_string().as_str())),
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
                .filter_map(|r| r.canonicalize().ok())
                .any(|r| path.starts_with(r))
                .then_some(Class::File)
        }
        Class::Lookup => match call.input["op"].as_str()? {
            "git_log" | "git_show" | "git_grep" => Some(Class::Git),
            "pr_view" | "pr_list" => Some(Class::Pr),
            _ => None,
        },
        class => Some(class),
    }
}

impl Class {
    fn proves(self, kind: Kind) -> bool {
        match kind {
            Kind::Code | Kind::Doc => matches!(self, Class::File | Class::Git),
            Kind::Pr => self == Class::Pr,
            Kind::Ticket => self == Class::Ticket,
            Kind::Log => self == Class::LogSearch,
            Kind::Metric => self == Class::Metric,
            Kind::Slack => self == Class::Slack,
            Kind::Ledger => self == Class::Ledger,
        }
    }

    /// Hit sources are stored documents, so a phrase query can't put its text there.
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
) -> Option<Vec<String>> {
    let reference = reference.trim();
    let op = call.input["op"].as_str().unwrap_or_default();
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
            if inputs.iter().any(|s| s.eq_ignore_ascii_case(key)) {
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
            let named = key.chars().count() >= 4
                && (inputs.iter().any(|s| s.eq_ignore_ascii_case(key))
                    || occurs(
                        &call.output.to_lowercase(),
                        &key.to_lowercase(),
                        char::is_alphanumeric,
                    ));
            named.then(|| chunks(&parsed))
        }
        Class::File | Class::Git | Class::Lookup | Class::Unverified => None,
    }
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

fn norm(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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
    let start = if serde_json::from_str::<Value>(text).is_ok() {
        0
    } else {
        text.find(['{', '['])?
    };
    let raw = &text[start..];
    serde_json::from_str(raw).ok().map(|v| (v, raw))
}

#[cfg(test)]
#[path = "verify_tests.rs"]
mod tests;
