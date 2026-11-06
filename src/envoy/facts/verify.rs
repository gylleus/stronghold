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
        || !numbers_quoted(&fact.claim, &quote, &fact.reference)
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
        let inputs = leaves(&call.input);
        let echoes = inputs.iter().map(|s| norm(s)).any(|s| s.contains(&quote))
            || norm(&call.input.to_string()).contains(&quote);
        // Error-shaped replies from outside servers can wrap a caller-chosen string.
        let wraps_input = class.external()
            && inputs
                .iter()
                .map(|s| norm(s))
                .any(|s| s.chars().count() >= 12 && quote.contains(&s));
        if echoes || wraps_input {
            return false;
        }
        let Some(evidence) = evidence(class, call, &fact.reference) else {
            return false;
        };
        evidence.iter().any(|e| norm(e).contains(&quote)) && bound(class, call, &fact.reference)
    })
}

/// Every claim token with a digit occurs in the quote or the (bound) ref, thousands separators
/// and trailing punctuation aside.
fn numbers_quoted(claim: &str, quote: &str, reference: &str) -> bool {
    let quote = quote.replace(',', "");
    claim
        .split_whitespace()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .map(|t| {
            t.replace(',', "")
                .trim_start_matches(['(', '[', '{', '"', '\'', '#', '`'])
                .trim_end_matches(['.', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '`'])
                .to_owned()
        })
        .all(|t| t.is_empty() || quote.contains(&t) || reference.contains(&t))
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

    fn external(self) -> bool {
        matches!(
            self,
            Class::Ticket | Class::LogSearch | Class::Metric | Class::Slack | Class::Ledger
        )
    }
}

fn evidence(class: Class, call: &Call, reference: &str) -> Option<Vec<String>> {
    let parsed = json_in(&call.output);
    Some(match class {
        Class::File if call.name == "Read" => vec![
            call.output
                .lines()
                .map(|l| {
                    l.trim_start()
                        .split_once('\t')
                        .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                        .map_or(l, |(_, rest)| rest)
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ],
        Class::File | Class::Git => vec![call.output.clone()],
        Class::Pr if call.input["op"] == "pr_list" => {
            let (_, number) = pr_ref(reference)?;
            let item = parsed?
                .as_array()?
                .iter()
                .find(|i| i["number"].as_u64() == Some(number))?
                .clone();
            let mut all = leaves(&item);
            all.push(item.to_string());
            all
        }
        Class::Pr => {
            let mut all = vec![call.output.clone()];
            all.extend(parsed.iter().flat_map(leaves));
            all
        }
        Class::LogSearch => {
            let parsed = parsed?;
            let responses = parsed["responses"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![parsed.clone()]);
            let mut all = Vec::new();
            for hit in responses
                .iter()
                .flat_map(|r| r["hits"]["hits"].as_array().into_iter().flatten())
            {
                let source = &hit["_source"];
                if !source.is_null() {
                    all.extend(leaves(source));
                    all.push(source.to_string());
                }
            }
            all
        }
        Class::Ticket | Class::Metric | Class::Slack | Class::Ledger => leaves(&parsed?),
        Class::Lookup | Class::Unverified => return None,
    })
}

fn bound(class: Class, call: &Call, reference: &str) -> bool {
    let reference = reference.trim();
    let haystack = format!("{}\n{}", call.input, call.output);
    match class {
        Class::Pr => pr_ref(reference).is_some_and(|(repo, number)| {
            call.input["repo"]
                .as_str()
                .is_some_and(|r| r.eq_ignore_ascii_case(&repo))
                && (call.input["op"] != "pr_view" || call.input["number"].as_u64() == Some(number))
        }),
        Class::File | Class::Git => {
            // A repo prefix the helper guessed may differ; a dir/file tail still names the file.
            let parts: Vec<&str> = code_path(reference)
                .split('/')
                .filter(|p| !p.is_empty())
                .collect();
            (0..parts.len().saturating_sub(1)).any(|k| haystack.contains(&parts[k..].join("/")))
        }
        Class::Slack => reference
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .rfind(|t| t.contains('.') && t.len() >= 4)
            .is_some_and(|ts| call.output.contains(ts)),
        Class::Ticket | Class::LogSearch | Class::Metric | Class::Ledger => {
            let key = match class {
                Class::Ticket => reference.rsplit('/').next().unwrap_or_default(),
                Class::Ledger => reference,
                _ => reference.split_whitespace().next().unwrap_or_default(),
            };
            key.chars().count() >= 4 && haystack.to_lowercase().contains(&key.to_lowercase())
        }
        Class::Lookup | Class::Unverified => false,
    }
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

/// The JSON value in `text`: all of it, or from its first `{` or `[` (tools prefix a label).
fn json_in(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok().or_else(|| {
        let start = text.find(['{', '['])?;
        serde_json::Deserializer::from_str(&text[start..])
            .into_iter::<Value>()
            .next()?
            .ok()
    })
}

#[cfg(test)]
#[path = "verify_tests.rs"]
mod tests;
