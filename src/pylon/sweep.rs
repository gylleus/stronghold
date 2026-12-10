//! One sweep after the fetch: flag each issue, check who covers it, and decide whether
//! {user} hears about it. {user} gets a report only when an issue's flags are new or changed,
//! or still standing after `remind_hours`; a sweep with nothing flagged clears the last report.

use super::coverage::{self, Dwarf, Lookup};
use super::flags::{Flag, flags};
use super::{Issue, Settings};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Longest report summary Stronghold accepts.
const SUMMARY_CHARS: usize = 500;

/// One issue that needs something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub number: u64,
    pub customer: String,
    pub title: String,
    pub url: Option<String>,
    pub flags: Vec<Flag>,
    /// What already covers it: dwarves, PRs, Linear tickets.
    pub covered_by: Vec<String>,
    /// Dwarves that name it but have gone silent.
    #[serde(default)]
    pub silent: Vec<String>,
}

/// What Pylon watch remembers between sweeps; `state.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// Per flagged issue: its flags when last reported, and when.
    #[serde(default)]
    pub reported: BTreeMap<u64, Reported>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    pub flags: Vec<Flag>,
    pub at_ms: i64,
}

/// What a sweep tells {user}.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Report these findings, replacing the last report.
    Report(String),
    /// An issue was resolved and nothing else changed: refresh the last report's text without
    /// telling {user} again.
    Update(String),
    /// Something is flagged but {user} already has it; keep the last report.
    Quiet,
    /// Nothing is flagged: clear the last report.
    AllClear,
}

pub struct Outcome {
    pub findings: Vec<Finding>,
    pub verdict: Verdict,
    /// Lookups that failed; the sweep treats those issues as uncovered.
    pub errors: Vec<String>,
}

/// Flags `issues`, checks coverage for those on us, and updates `state`.
pub fn run(
    issues: &[Issue],
    dwarves: &[Dwarf],
    lookup: &mut dyn Lookup,
    settings: &Settings,
    state: &mut State,
    now_ms: i64,
    tz: &TimeZone,
) -> Outcome {
    let mut errors = Vec::new();
    let mut findings = Vec::new();
    let open = issues
        .iter()
        .filter(|i| i.state != "closed" && i.in_scope(settings));
    for issue in open {
        let mut found = flags(issue, settings, now_ms, tz);
        let mut covered_by = Vec::new();
        let mut silent = Vec::new();
        if issue.on_us() || !found.is_empty() {
            (covered_by, silent) = coverage::dwarves(dwarves, issue.number);
            covered_by.extend(issue.links.iter().cloned());
            if covered_by.is_empty() {
                for result in [lookup.prs(issue.number), lookup.linear(issue.number)] {
                    match result {
                        Ok(more) => covered_by.extend(more),
                        Err(e) => errors.push(format!("#{}: {e}", issue.number)),
                    }
                }
            }
            if issue.on_us() && covered_by.is_empty() {
                found.push(Flag::Uncovered);
            }
        }
        if !found.is_empty() {
            findings.push(Finding {
                number: issue.number,
                customer: issue.customer.clone(),
                title: issue.title.clone(),
                url: issue.url.clone(),
                flags: found,
                covered_by,
                silent,
            });
        }
    }
    findings.sort_by_key(|f| (f.flags.first().copied(), f.number));
    let verdict = verdict(&findings, settings, state, now_ms, tz);
    Outcome {
        findings,
        verdict,
        errors,
    }
}

fn verdict(
    findings: &[Finding],
    settings: &Settings,
    state: &mut State,
    now_ms: i64,
    tz: &TimeZone,
) -> Verdict {
    let remind_ms = i64::from(settings.remind_hours.max(1)) * 3_600_000;
    let changed = findings.iter().any(|f| {
        state
            .reported
            .get(&f.number)
            .is_none_or(|r| kinds(&r.flags) != kinds(&f.flags) || now_ms - r.at_ms >= remind_ms)
    });
    let dropped = state
        .reported
        .keys()
        .any(|n| !findings.iter().any(|f| f.number == *n));
    if findings.is_empty() {
        state.reported.clear();
        return if dropped {
            Verdict::AllClear
        } else {
            Verdict::Quiet
        };
    }
    if !changed {
        if !dropped {
            return Verdict::Quiet;
        }
        state
            .reported
            .retain(|n, _| findings.iter().any(|f| f.number == *n));
        return Verdict::Update(summary(findings, now_ms, tz));
    }
    state.reported = findings
        .iter()
        .map(|f| {
            (
                f.number,
                Reported {
                    flags: f.flags.clone(),
                    at_ms: now_ms,
                },
            )
        })
        .collect();
    Verdict::Report(summary(findings, now_ms, tz))
}

/// The flags' kinds, without their dates and day counts, which change every sweep.
fn kinds(flags: &[Flag]) -> Vec<std::mem::Discriminant<Flag>> {
    flags.iter().map(std::mem::discriminant).collect()
}

/// A headline, then `#num – customer – what's needed` per issue, cut to fit a report.
pub fn summary(findings: &[Finding], now_ms: i64, tz: &TimeZone) -> String {
    let count = |pick: fn(&Flag) -> bool| {
        findings
            .iter()
            .filter(|f| f.flags.first().is_some_and(pick))
            .count()
    };
    let parts: Vec<String> = [
        (count(|f| matches!(f, Flag::NeedsReply { .. })), "reply"),
        (count(|f| matches!(f, Flag::FollowUp { .. })), "follow-up"),
        (count(|f| matches!(f, Flag::Stalled { .. })), "stalled"),
        (count(|f| matches!(f, Flag::Uncovered)), "unowned"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect();
    let n = findings.len();
    let mut out = format!(
        "Pylon: {n} issue{} need{} you ({})",
        if n == 1 { "" } else { "s" },
        if n == 1 { "s" } else { "" },
        parts.join(", ")
    );
    for (i, finding) in findings.iter().enumerate() {
        let line = format!("\n{}", line(finding, now_ms, tz));
        let rest = findings.len() - i - 1;
        let more = format!("\n+{} more in the linked file", rest + 1);
        let room = SUMMARY_CHARS.saturating_sub(if rest > 0 { more.chars().count() } else { 0 });
        if out.chars().count() + line.chars().count() > room {
            out.push_str(&more);
            break;
        }
        out.push_str(&line);
    }
    out
}

/// `#num – customer – what's needed`.
pub fn line(finding: &Finding, now_ms: i64, tz: &TimeZone) -> String {
    let needs: Vec<String> = finding
        .flags
        .iter()
        .map(|f| need(f, &finding.silent, now_ms, tz))
        .collect();
    let customer: String = finding.customer.chars().take(30).collect();
    format!("#{} – {} – {}", finding.number, customer, needs.join("; "))
}

fn need(flag: &Flag, silent: &[String], now_ms: i64, tz: &TimeZone) -> String {
    let day = |ms: i64| {
        let ago = now_ms - ms;
        if ago < 86_400_000 {
            "today".to_owned()
        } else {
            Timestamp::from_millisecond(ms)
                .map(|t| t.to_zoned(tz.clone()).strftime("%a %-d %b").to_string())
                .unwrap_or_default()
        }
    };
    match flag {
        Flag::NeedsReply { since_ms } => format!("reply to their message from {}", day(*since_ms)),
        Flag::FollowUp { since_ms } => {
            format!(
                "we answered {}, still on us: follow up or close",
                day(*since_ms)
            )
        }
        Flag::Stalled { days, on_us: true } => format!("no movement for {days} working days"),
        Flag::Stalled { days, on_us: false } => {
            format!("not on us, quiet {days} working days: nudge or close")
        }
        Flag::Uncovered if silent.is_empty() => "no dwarf, PR or Linear ticket on it".into(),
        Flag::Uncovered => format!("no live owner: {} went silent", silent.join(", ")),
    }
}

/// The full table for the sweep's file: every finding, what covers it, and the errors.
pub fn table(outcome: &Outcome, now_ms: i64, tz: &TimeZone) -> String {
    let at = Timestamp::from_millisecond(now_ms)
        .map(|t| {
            t.to_zoned(tz.clone())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let mut out = format!(
        "# Pylon watch, {at}\n\nRead-only sweep of the open Pylon issues assigned to {{user}} \
         or their team. Nothing was changed in Pylon.\n\n"
    );
    if outcome.findings.is_empty() {
        out.push_str("Nothing needs {user}.\n");
    } else {
        out.push_str("| Issue | Customer | Title | Needs | Covered by |\n|---|---|---|---|---|\n");
        for f in &outcome.findings {
            let issue = match &f.url {
                Some(url) => format!("[#{}]({url})", f.number),
                None => format!("#{}", f.number),
            };
            let needs: Vec<String> = f
                .flags
                .iter()
                .map(|x| need(x, &f.silent, now_ms, tz))
                .collect();
            let cell = |s: &str| s.replace('|', "/").replace('\n', " ");
            out.push_str(&format!(
                "| {issue} | {} | {} | {} | {} |\n",
                cell(&f.customer),
                cell(&f.title),
                needs.join("; "),
                if f.covered_by.is_empty() {
                    "–".to_owned()
                } else {
                    cell(&f.covered_by.join(", "))
                }
            ));
        }
    }
    if !outcome.errors.is_empty() {
        out.push_str("\n## Lookups that failed\n\n");
        for e in &outcome.errors {
            out.push_str(&format!("- {e}\n"));
        }
    }
    crate::user::fill(&out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pylon::{Message, Side};

    const MONDAY: i64 = 1_796_637_600_000;
    const DAY: i64 = 86_400_000;

    #[derive(Default)]
    struct Fake {
        prs: Vec<String>,
        calls: usize,
        fail: bool,
    }
    impl Lookup for Fake {
        fn prs(&mut self, _: u64) -> Result<Vec<String>, String> {
            self.calls += 1;
            if self.fail {
                return Err("gh is down".into());
            }
            Ok(self.prs.clone())
        }
        fn linear(&mut self, _: u64) -> Result<Vec<String>, String> {
            self.calls += 1;
            Ok(vec![])
        }
    }

    fn issue(number: u64, state: &str, last: Side, at_ms: i64) -> Issue {
        Issue {
            number,
            title: format!("Issue {number}"),
            customer: format!("Customer {number}"),
            state: state.into(),
            updated_ms: at_ms,
            messages: vec![Message { at_ms, side: last }],
            links: vec![],
            url: None,
            mine: true,
            team: None,
        }
    }

    fn sweep(issues: &[Issue], lookup: &mut Fake, state: &mut State, now: i64) -> Outcome {
        let crew = [
            Dwarf {
                label: "Tarn".into(),
                text: "Tarn on Pylon #2".into(),
                active: true,
            },
            Dwarf {
                label: "Hedda".into(),
                text: "Hedda on Pylon #1".into(),
                active: false,
            },
        ];
        run(
            issues,
            &crew,
            lookup,
            &Settings::default(),
            state,
            now,
            &TimeZone::UTC,
        )
    }

    #[test]
    fn issues_on_us_without_an_owner_are_flagged_and_covered_ones_name_their_owner() {
        let issues = [
            issue(1, "waiting_on_you", Side::Customer, MONDAY),
            issue(2, "waiting_on_you", Side::Customer, MONDAY),
            issue(3, "waiting_on_customer", Side::Us, MONDAY),
            issue(4, "closed", Side::Customer, MONDAY),
        ];
        let mut lookup = Fake::default();
        let out = sweep(
            &issues,
            &mut lookup,
            &mut State::default(),
            MONDAY + 3_600_000,
        );
        let numbers: Vec<u64> = out.findings.iter().map(|f| f.number).collect();
        assert_eq!(numbers, vec![1, 2]);
        assert_eq!(out.findings[0].flags[1], Flag::Uncovered);
        assert_eq!(out.findings[1].covered_by, vec!["dwarf Tarn"]);
        assert_eq!(lookup.calls, 2, "only the uncovered issue is looked up");
        let Verdict::Report(text) = out.verdict else {
            panic!("expected a report")
        };
        assert!(
            text.starts_with("Pylon: 2 issues need you (2 reply)"),
            "{text}"
        );
        assert!(
            text.contains("\n#1 – Customer 1 – reply to their message from today; no live owner: dwarf Hedda went silent"),
            "{text}"
        );
    }

    #[test]
    fn only_karls_issues_and_the_unassigned_issues_of_his_teams_count() {
        let mut theirs = issue(1, "new", Side::Customer, MONDAY);
        theirs.mine = false;
        theirs.team = Some("Support rotation".into());
        let mut lookup = Fake::default();
        let alone = sweep(
            &[theirs.clone()],
            &mut lookup,
            &mut State::default(),
            MONDAY + 3_600_000,
        );
        assert!(alone.findings.is_empty());
        assert_eq!(alone.verdict, Verdict::Quiet);
        let settings = Settings {
            teams: vec![" support rotation".into()],
            ..Settings::default()
        };
        assert!(theirs.in_scope(&settings));
        theirs.team = None;
        assert!(!theirs.in_scope(&settings));
    }

    #[test]
    fn karl_hears_about_changes_and_daily_reminders_only() {
        let mut state = State::default();
        let mut lookup = Fake {
            prs: vec!["depict-org/x#1".into()],
            ..Fake::default()
        };
        let asked = [
            issue(1, "waiting_on_you", Side::Customer, MONDAY),
            issue(2, "new", Side::Customer, MONDAY),
        ];
        let first = sweep(&asked, &mut lookup, &mut state, MONDAY + 3_600_000);
        assert!(matches!(first.verdict, Verdict::Report(_)));
        let again = sweep(&asked, &mut lookup, &mut state, MONDAY + 4 * 3_600_000);
        assert_eq!(again.verdict, Verdict::Quiet);
        let resolved = sweep(&asked[..1], &mut lookup, &mut state, MONDAY + 4 * 3_600_000);
        assert!(
            matches!(&resolved.verdict, Verdict::Update(t) if t.starts_with("Pylon: 1 issue needs you")),
            "{:?}",
            resolved.verdict
        );
        let answered = [issue(1, "waiting_on_you", Side::Us, MONDAY + 5 * 3_600_000)];
        let changed = sweep(&answered, &mut lookup, &mut state, MONDAY + 6 * 3_600_000);
        assert!(matches!(changed.verdict, Verdict::Report(t) if t.contains("1 follow-up")));
        let reminder = sweep(&answered, &mut lookup, &mut state, MONDAY + 30 * 3_600_000);
        assert!(matches!(reminder.verdict, Verdict::Report(_)));
        let done = [issue(
            1,
            "waiting_on_customer",
            Side::Us,
            MONDAY + 31 * 3_600_000,
        )];
        let clear = sweep(&done, &mut lookup, &mut state, MONDAY + 31 * 3_600_000);
        assert_eq!(clear.verdict, Verdict::AllClear);
        let quiet = sweep(&done, &mut lookup, &mut state, MONDAY + 32 * 3_600_000);
        assert_eq!(quiet.verdict, Verdict::Quiet);
    }

    #[test]
    fn failed_lookups_count_as_uncovered_and_are_listed() {
        let mut lookup = Fake {
            fail: true,
            ..Fake::default()
        };
        let out = sweep(
            &[issue(1, "new", Side::Customer, MONDAY)],
            &mut lookup,
            &mut State::default(),
            MONDAY + DAY,
        );
        assert!(out.findings[0].flags.contains(&Flag::Uncovered));
        assert_eq!(out.errors, vec!["#1: gh is down"]);
        let file = table(&out, MONDAY + DAY, &TimeZone::UTC);
        assert!(file.contains("| #1 | Customer 1 | Issue 1 |"));
        assert!(file.contains("## Lookups that failed\n\n- #1: gh is down"));
    }

    #[test]
    fn a_long_list_is_cut_to_fit_a_report() {
        let findings: Vec<Finding> = (1..=30)
            .map(|n| Finding {
                number: 1000 + n,
                customer: "A customer with a long name, cut".into(),
                title: String::new(),
                url: None,
                flags: vec![
                    Flag::Stalled {
                        days: 5,
                        on_us: true,
                    },
                    Flag::Uncovered,
                ],
                covered_by: vec![],
                silent: vec![],
            })
            .collect();
        let text = summary(&findings, MONDAY, &TimeZone::UTC);
        assert!(text.chars().count() <= SUMMARY_CHARS, "{}", text.len());
        assert!(text.starts_with("Pylon: 30 issues need you (30 stalled)"));
        assert!(text.ends_with("more in the linked file"));
    }
}
