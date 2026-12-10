//! Who is already on a Pylon issue: a live dwarf, an open PR or an open Linear ticket that
//! names it. Names count only in Pylon's own forms (`Pylon #N`, `Pylon N`, `pylon-N`,
//! `issueNumber=N`), never a bare `#N`, which collides with PR numbers in other repos.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::process::Command;

/// The Pylon issue numbers `text` names.
pub fn refs(text: &str) -> BTreeSet<u64> {
    let lower = text.to_ascii_lowercase();
    let mut found = BTreeSet::new();
    for (key, seps) in [("pylon", " #-_:"), ("issuenumber=", "")] {
        let mut rest = lower.as_str();
        while let Some(at) = rest.find(key) {
            let after = &rest[at + key.len()..];
            let digits = after.trim_start_matches(|c: char| seps.contains(c));
            let number: String = digits.chars().take_while(char::is_ascii_digit).collect();
            let joined = after.len() != digits.len() || seps.is_empty();
            if joined && let Ok(n) = number.parse() {
                found.insert(n);
            }
            rest = after;
        }
    }
    found
}

/// What a live dwarf says about itself, for matching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dwarf {
    pub label: String,
    /// Label, branch, mission and status, joined.
    pub text: String,
    /// Working on it: not stalled, done or failed, and printed something within a day. A
    /// session that died can still look busy, so a silent dwarf owns nothing.
    pub active: bool,
}

/// The dwarves that name issue `number`: `(active, silent)`, as `dwarf <label>`.
pub fn dwarves(dwarves: &[Dwarf], number: u64) -> (Vec<String>, Vec<String>) {
    let (active, silent): (Vec<&Dwarf>, Vec<&Dwarf>) = dwarves
        .iter()
        .filter(|d| refs(&d.text).contains(&number))
        .partition(|d| d.active);
    let name = |d: &&Dwarf| format!("dwarf {}", d.label);
    (
        active.iter().map(name).collect(),
        silent.iter().map(name).collect(),
    )
}

/// Looks an issue up in GitHub and Linear.
pub trait Lookup {
    /// Open PRs naming issue `number`, as `owner/repo#N`.
    fn prs(&mut self, number: u64) -> Result<Vec<String>, String>;
    /// Open Linear tickets naming issue `number`, as their identifiers.
    fn linear(&mut self, number: u64) -> Result<Vec<String>, String>;
}

/// `gh search prs` in `owner` and `orca linear search`, both read-only.
pub struct Cli {
    pub owner: String,
}

impl Lookup for Cli {
    fn prs(&mut self, number: u64) -> Result<Vec<String>, String> {
        let out = run(Command::new("gh").args([
            "search",
            "prs",
            &format!("\"Pylon #{number}\""),
            "--owner",
            &self.owner,
            "--state",
            "open",
            "--limit",
            "20",
            "--json",
            "title,body,url,number,repository",
        ]))?;
        Ok(matching_prs(&out, number))
    }

    fn linear(&mut self, number: u64) -> Result<Vec<String>, String> {
        let out = run(Command::new("orca").args([
            "linear",
            "search",
            &format!("Pylon #{number}"),
            "--limit",
            "20",
            "--json",
        ]))?;
        Ok(matching_tickets(&out, number))
    }
}

fn run(command: &mut Command) -> Result<Value, String> {
    let output = command
        .env("PATH", crate::login_path::path())
        .output()
        .map_err(|e| format!("starting {:?}: {e}", command.get_program()))?;
    if !output.status.success() {
        return Err(format!(
            "{:?} failed: {}",
            command.get_program(),
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or_default()
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| format!("reading its JSON: {e}"))
}

fn matching_prs(found: &Value, number: u64) -> Vec<String> {
    found
        .as_array()
        .into_iter()
        .flatten()
        .filter(|pr| {
            let text = format!(
                "{} {}",
                pr["title"].as_str().unwrap_or_default(),
                pr["body"].as_str().unwrap_or_default()
            );
            refs(&text).contains(&number)
        })
        .filter_map(|pr| {
            let repo = pr["repository"]["nameWithOwner"].as_str()?;
            Some(format!("{repo}#{}", pr["number"].as_u64()?))
        })
        .collect()
}

fn matching_tickets(found: &Value, number: u64) -> Vec<String> {
    found["result"]["issues"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| refs(t["title"].as_str().unwrap_or_default()).contains(&number))
        .filter(|t| {
            !matches!(
                t["state"]["type"].as_str(),
                Some("completed" | "canceled" | "duplicate")
            )
        })
        .filter_map(|t| t["identifier"].as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_pylon_forms_name_an_issue() {
        let text = "Fix Pylon #4005 and pylon 3802, branch fix/pylon-3310, \
                    app.usepylon.com/issues?issueNumber=3120; gitops#3803 and #3799 are PRs";
        assert_eq!(refs(text), BTreeSet::from([3120, 3310, 3802, 4005]));
        assert!(refs("pylon triage sweep").is_empty());
        assert!(refs("Pylon#12").contains(&12));
    }

    #[test]
    fn dwarves_prs_and_tickets_count_when_they_name_the_issue() {
        let crew = [
            Dwarf {
                label: "Tarn".into(),
                text: "Tarn · gylleus/pylon-4005-nn07 · NN07 recs".into(),
                active: true,
            },
            Dwarf {
                label: "Brokk".into(),
                text: "Brokk · fixes gitops#4005".into(),
                active: true,
            },
            Dwarf {
                label: "Hedda".into(),
                text: "Hedda · Pylon #4005 catalogue fix".into(),
                active: false,
            },
        ];
        assert_eq!(
            dwarves(&crew, 4005),
            (vec!["dwarf Tarn".into()], vec!["dwarf Hedda".into()])
        );

        let prs = json!([
            {"title": "Catalogue fix (Pylon #3802)", "body": "", "number": 12,
             "repository": {"nameWithOwner": "depict-org/foundation-db"}},
            {"title": "Unrelated", "body": "see #3802", "number": 13,
             "repository": {"nameWithOwner": "depict-org/gitops"}}
        ]);
        assert_eq!(
            matching_prs(&prs, 3802),
            vec!["depict-org/foundation-db#12"]
        );

        let tickets = json!({"result": {"issues": [
            {"identifier": "VROOM-1", "title": "Pylon #3802 catalogue", "state": {"type": "started"}},
            {"identifier": "VROOM-2", "title": "Pylon #3802 old", "state": {"type": "completed"}},
            {"identifier": "VROOM-3", "title": "Pylon #38021", "state": {"type": "started"}}
        ]}});
        assert_eq!(matching_tickets(&tickets, 3802), vec!["VROOM-1"]);
    }
}
