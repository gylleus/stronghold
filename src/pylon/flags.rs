//! What an issue needs, from its own data: a reply, follow-up work, or a push because it
//! stalled. Coverage by dwarves, PRs and Linear is added by the sweep.

use super::{Issue, Settings, Side};
use jiff::{Timestamp, civil::Weekday, tz::TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "flag")]
pub enum Flag {
    /// The customer's message from `since_ms` has no answer from us.
    NeedsReply { since_ms: i64 },
    /// We answered, but the issue still waits on us: we owe work, or it can close.
    FollowUp { since_ms: i64 },
    /// No movement for `days` working days; `on_us` when it waits on us, else it waits on
    /// the customer or is on hold (a candidate to nudge or close).
    Stalled { days: u32, on_us: bool },
    /// The issue is on us and no dwarf, PR or Linear ticket covers it.
    Uncovered,
}

/// Weekdays after `from_ms`'s date, up to and including `to_ms`'s, in `tz`.
pub fn working_days(from_ms: i64, to_ms: i64, tz: &TimeZone) -> u32 {
    let date = |ms| {
        Timestamp::from_millisecond(ms)
            .ok()
            .map(|t| t.to_zoned(tz.clone()).date())
    };
    let (Some(mut day), Some(end)) = (date(from_ms), date(to_ms)) else {
        return 0;
    };
    let mut days = 0;
    while day < end {
        let Ok(next) = day.tomorrow() else { break };
        day = next;
        days += u32::from(!matches!(
            day.weekday(),
            Weekday::Saturday | Weekday::Sunday
        ));
    }
    days
}

/// The flags `issue` earns at `now_ms` from its messages, state and age.
pub fn flags(issue: &Issue, settings: &Settings, now_ms: i64, tz: &TimeZone) -> Vec<Flag> {
    let mut flags = Vec::new();
    match issue.last_external() {
        Some(m) if m.side == Side::Customer => flags.push(Flag::NeedsReply { since_ms: m.at_ms }),
        Some(m) if issue.on_us() => flags.push(Flag::FollowUp { since_ms: m.at_ms }),
        None if issue.on_us() => flags.push(Flag::NeedsReply {
            since_ms: issue.updated_ms,
        }),
        _ => {}
    }
    let idle = working_days(issue.updated_ms, now_ms, tz);
    let patience = if issue.on_us() {
        settings.waiting_days
    } else {
        settings.stall_days
    };
    if issue.state != "closed" && idle >= patience.max(1) {
        flags.push(Flag::Stalled {
            days: idle,
            on_us: issue.on_us(),
        });
    }
    flags
}

/// The latest scheduled sweep at or before `now_ms` within the past week: weekdays at the
/// settings' times in `tz`. A sweep is due when the last one ran before it, so a Mac that
/// slept through a slot sweeps once when it wakes.
pub fn last_slot(settings: &Settings, now_ms: i64, tz: &TimeZone) -> Option<i64> {
    let now = Timestamp::from_millisecond(now_ms)
        .ok()?
        .to_zoned(tz.clone());
    let slots = settings.slots();
    let mut date = now.date();
    for _ in 0..8 {
        if !matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday) {
            for (hour, minute) in slots.iter().rev() {
                let at = date
                    .at(*hour, *minute, 0, 0)
                    .to_zoned(tz.clone())
                    .ok()?
                    .timestamp()
                    .as_millisecond();
                if at <= now_ms {
                    return Some(at);
                }
            }
        }
        date = date.yesterday().ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pylon::Message;

    /// Monday 2026-12-07 10:00 UTC.
    const MONDAY: i64 = 1_796_637_600_000;
    const DAY: i64 = 86_400_000;

    fn issue(state: &str, updated_ms: i64, messages: &[(i64, Side)]) -> Issue {
        Issue {
            number: 1,
            title: String::new(),
            customer: "Acme".into(),
            state: state.into(),
            updated_ms,
            messages: messages
                .iter()
                .map(|(at_ms, side)| Message {
                    at_ms: *at_ms,
                    side: *side,
                })
                .collect(),
            links: vec![],
            url: None,
            mine: true,
            team: None,
        }
    }

    #[test]
    fn working_days_skip_weekends() {
        let utc = TimeZone::UTC;
        assert_eq!(working_days(MONDAY, MONDAY + 4 * DAY, &utc), 4);
        // Friday to the next Monday is one working day.
        assert_eq!(working_days(MONDAY + 4 * DAY, MONDAY + 7 * DAY, &utc), 1);
        assert_eq!(working_days(MONDAY, MONDAY, &utc), 0);
        assert_eq!(working_days(MONDAY + DAY, MONDAY, &utc), 0);
    }

    #[test]
    fn the_last_customer_message_needs_a_reply_and_ours_on_an_open_issue_owes_work() {
        let (utc, s) = (TimeZone::UTC, Settings::default());
        let now = MONDAY + DAY;
        let asked = issue(
            "waiting_on_you",
            MONDAY,
            &[(MONDAY - DAY, Side::Us), (MONDAY, Side::Customer)],
        );
        assert_eq!(
            flags(&asked, &s, now, &utc),
            vec![Flag::NeedsReply { since_ms: MONDAY }]
        );
        let answered = issue(
            "waiting_on_you",
            MONDAY,
            &[
                (MONDAY - DAY, Side::Customer),
                (MONDAY, Side::Us),
                (now, Side::Internal),
            ],
        );
        assert_eq!(
            flags(&answered, &s, now, &utc),
            vec![Flag::FollowUp { since_ms: MONDAY }]
        );
        let theirs = issue("waiting_on_customer", MONDAY, &[(MONDAY, Side::Us)]);
        assert!(flags(&theirs, &s, now, &utc).is_empty());
    }

    #[test]
    fn issues_stall_sooner_when_they_wait_on_us() {
        let (utc, s) = (TimeZone::UTC, Settings::default());
        let theirs = issue("waiting_on_customer", MONDAY, &[(MONDAY, Side::Us)]);
        assert!(flags(&theirs, &s, MONDAY + 2 * DAY, &utc).is_empty());
        assert_eq!(
            flags(&theirs, &s, MONDAY + 3 * DAY, &utc),
            vec![Flag::Stalled {
                days: 3,
                on_us: false
            }]
        );
        let ours = issue("waiting_on_you", MONDAY, &[(MONDAY, Side::Us)]);
        assert!(
            flags(&ours, &s, MONDAY + 2 * DAY, &utc).contains(&Flag::Stalled {
                days: 2,
                on_us: true
            })
        );
    }

    #[test]
    fn the_last_slot_is_the_latest_weekday_time_already_past() {
        let utc = TimeZone::UTC;
        let s = Settings::default();
        let at =
            |day: i64, h: i64, m: i64| MONDAY - 10 * 3_600_000 + day * DAY + (h * 60 + m) * 60_000;
        assert_eq!(last_slot(&s, at(0, 9, 0), &utc), Some(at(0, 8, 30)));
        assert_eq!(last_slot(&s, at(0, 13, 30), &utc), Some(at(0, 13, 30)));
        // Before Monday's first slot, the last one was Friday afternoon.
        assert_eq!(last_slot(&s, at(0, 7, 0), &utc), Some(at(-3, 13, 30)));
        // The weekend has no slots.
        assert_eq!(last_slot(&s, at(5, 12, 0), &utc), Some(at(4, 13, 30)));
        let none = Settings {
            times: vec!["25:00".into()],
            ..s
        };
        assert_eq!(last_slot(&none, at(0, 9, 0), &utc), None);
    }
}
