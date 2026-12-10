//! Pylon watch: a scheduled, read-only sweep of the open Pylon support issues assigned to
//! {user} or their team. It flags the issues that need a reply, owe follow-up work, have
//! stalled, or that no dwarf, PR or Linear ticket covers, and tells {user} only when that
//! changes. It never replies, never changes an issue and never messages anyone.
//!
//! Pylon is read through {user}'s logged-in Ego Lite browser ([`fetch`]), so no API token
//! exists. Everything after the fetch is plain code over [`Issue`]s.

pub mod coverage;
pub mod fetch;
pub mod flags;
pub mod sweep;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use coverage::{Dwarf, Lookup};
use fetch::FetchError;
use sweep::{State, Verdict};

/// The bot's folder in the data dir: settings, state, run log and one file per sweep.
pub const DIR: &str = "bots/pylon-watch";
/// The attention node Pylon watch reports on; it has no terminal.
pub const NODE_ID: &str = "bot:pylon-watch";
pub const LABEL: &str = "Pylon watch";

/// `<data dir>/bots/pylon-watch`.
pub fn dir(data: &Path) -> PathBuf {
    data.join(DIR)
}

/// One open Pylon issue as the fetch script returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    #[serde(default)]
    pub title: String,
    /// The customer's account name.
    #[serde(default)]
    pub customer: String,
    /// Pylon's state: `new`, `waiting_on_you`, `waiting_on_customer`, `on_hold` or `closed`.
    pub state: String,
    /// Last activity of any kind: a message, a state or assignee change.
    pub updated_ms: i64,
    /// The latest messages, oldest first.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// Tickets Pylon links to the issue (Linear identifiers or URLs).
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    /// Assigned to {user} in Pylon.
    #[serde(default)]
    pub mine: bool,
    /// The Pylon team the issue is on.
    #[serde(default)]
    pub team: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub at_ms: i64,
    pub side: Side,
}

/// Who wrote a message: the customer's side, {user}'s side, or an internal note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Customer,
    Us,
    Internal,
}

impl Issue {
    /// The ball is with us: the customer waits on a reply or on work.
    pub fn on_us(&self) -> bool {
        matches!(self.state.as_str(), "new" | "waiting_on_you")
    }

    /// Pylon watch looks at {user}'s issues and the unassigned issues of the teams in
    /// [`Settings::teams`].
    pub fn in_scope(&self, settings: &Settings) -> bool {
        self.mine
            || self.team.as_deref().is_some_and(|team| {
                settings
                    .teams
                    .iter()
                    .any(|t| t.trim().eq_ignore_ascii_case(team))
            })
    }

    /// The latest message that isn't an internal note.
    pub fn last_external(&self) -> Option<&Message> {
        self.messages
            .iter()
            .rev()
            .find(|m| m.side != Side::Internal)
    }
}

/// What the sweep runs on and how patient it is; `settings.json` in [`DIR`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// Local times on weekdays, `HH:MM`.
    pub times: Vec<String>,
    /// Working days without any movement before an issue counts as stalled.
    pub stall_days: u32,
    /// Working days an issue may wait on us without movement before it counts as stalled.
    pub waiting_days: u32,
    /// Hours before issues still flagged are reported again.
    pub remind_hours: u32,
    /// The GitHub owner whose open PRs count as covering an issue.
    pub github_owner: String,
    /// Pylon teams whose unassigned issues count too, besides the ones assigned to {user}.
    pub teams: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            times: vec!["08:30".into(), "13:30".into()],
            stall_days: 3,
            waiting_days: 2,
            remind_hours: 24,
            github_owner: "depict-org".into(),
            teams: Vec::new(),
        }
    }
}

impl Settings {
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// The `(hour, minute)` of each valid time, sorted.
    pub fn slots(&self) -> Vec<(i8, i8)> {
        let mut slots: Vec<_> = self
            .times
            .iter()
            .filter_map(|t| {
                let (h, m) = t.trim().split_once(':')?;
                let (h, m) = (h.parse::<i8>().ok()?, m.parse::<i8>().ok()?);
                ((0..24).contains(&h) && (0..60).contains(&m)).then_some((h, m))
            })
            .collect();
        slots.sort_unstable();
        slots.dedup();
        slots
    }
}

/// What one sweep came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Swept {
    /// The sweep ran; `file` holds its full table.
    Done {
        verdict: Verdict,
        file: PathBuf,
        flagged: usize,
    },
    /// Ego Lite isn't signed in to Pylon.
    SignedOut,
    /// Pylon couldn't be read.
    Failed(String),
}

/// One sweep: fetch, flag, check coverage, then save the state and the sweep's file and log
/// the run. Slow (a browser and a lookup per uncovered issue), so it runs off the UI thread.
pub fn sweep_once(
    dir: &Path,
    dwarves: &[Dwarf],
    now_ms: i64,
    fetch: impl FnOnce() -> Result<Vec<Issue>, FetchError>,
    lookup: &mut dyn Lookup,
) -> Swept {
    let settings = Settings::load(dir);
    let tz = jiff::tz::TimeZone::system();
    let swept = match fetch() {
        Err(FetchError::SignedOut) => Swept::SignedOut,
        Err(FetchError::Failed(e)) => Swept::Failed(e),
        Ok(issues) => {
            let state_path = dir.join("state.json");
            let mut state: State = crate::envoy::inbox::load(&state_path).unwrap_or_default();
            let outcome = sweep::run(&issues, dwarves, lookup, &settings, &mut state, now_ms, &tz);
            let file = dir.join("sweeps").join(format!("{now_ms}.md"));
            let saved = std::fs::create_dir_all(dir.join("sweeps"))
                .and_then(|()| std::fs::write(&file, sweep::table(&outcome, now_ms, &tz)))
                .and_then(|()| crate::envoy::inbox::save(&state_path, &state));
            match saved {
                Ok(()) => Swept::Done {
                    flagged: outcome.findings.len(),
                    verdict: outcome.verdict,
                    file,
                },
                Err(e) => Swept::Failed(format!("saving the sweep: {e}")),
            }
        }
    };
    let summary = match &swept {
        Swept::Done { flagged, .. } => format!("{flagged} flagged"),
        Swept::SignedOut => "signed out of Pylon".into(),
        Swept::Failed(e) => format!("failed: {e}"),
    };
    let run = crate::schedule::Run {
        at_ms: now_ms,
        summary,
    };
    if let Err(e) = run.append(&dir.join("runs.jsonl")) {
        log::warn!("pylon watch: logging the run: {e}");
    }
    swept
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoLookup;
    impl Lookup for NoLookup {
        fn prs(&mut self, _: u64) -> Result<Vec<String>, String> {
            Ok(vec![])
        }
        fn linear(&mut self, _: u64) -> Result<Vec<String>, String> {
            Ok(vec![])
        }
    }

    #[test]
    fn a_sweep_saves_its_file_and_state_and_logs_every_run() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_796_637_600_000;
        let issue = Issue {
            number: 7,
            title: "Recs empty".into(),
            customer: "Acme".into(),
            state: "new".into(),
            updated_ms: now,
            messages: vec![Message {
                at_ms: now,
                side: Side::Customer,
            }],
            links: vec![],
            url: None,
            mine: true,
            team: None,
        };
        let swept = sweep_once(dir.path(), &[], now, || Ok(vec![issue]), &mut NoLookup);
        let Swept::Done {
            verdict: Verdict::Report(text),
            file,
            flagged: 1,
        } = swept
        else {
            panic!("expected a report, got {swept:?}");
        };
        assert!(text.contains("#7 – Acme – reply to their message from today"));
        assert!(
            std::fs::read_to_string(file)
                .unwrap()
                .contains("| #7 | Acme | Recs empty |")
        );
        let state: State = crate::envoy::inbox::load(&dir.path().join("state.json")).unwrap();
        assert!(state.reported.contains_key(&7));

        let later = now + 60_000;
        let out = sweep_once(
            dir.path(),
            &[],
            later,
            || Err(FetchError::SignedOut),
            &mut NoLookup,
        );
        assert_eq!(out, Swept::SignedOut);
        let last = crate::schedule::Run::load_last(&dir.path().join("runs.jsonl")).unwrap();
        assert_eq!(
            (last.at_ms, last.summary.as_str()),
            (later, "signed out of Pylon")
        );
    }
}
