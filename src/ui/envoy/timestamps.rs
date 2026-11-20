use eframe::egui::{self, Ui};
use jiff::{Timestamp, tz::TimeZone};

use crate::envoy::{drafts::Draft, inbox::timestamp_us, requests::Request};

pub(super) fn slack_ms(ts: &str) -> Option<i64> {
    timestamp_us(ts).map(|us| us / 1000)
}

pub(super) fn request_times(request: &Request, drafts: &[Draft]) -> (Option<i64>, Option<i64>) {
    let created = request
        .turns
        .iter()
        .map(|turn| turn.created_ms)
        .chain(
            request
                .adopted_ms
                .and_then(|_| request.thread.as_ref().and_then(|t| slack_ms(&t.ts))),
        )
        .min()
        .or_else(|| request.thread.as_ref().and_then(|t| slack_ms(&t.ts)))
        .or(request.adopted_ms);
    let activity = request
        .turns
        .iter()
        .map(|turn| turn.created_ms)
        .chain(request.deliveries.iter().filter_map(|delivery| {
            delivery
                .event
                .as_ref()
                .and_then(|event| slack_ms(&event.ts))
        }))
        .chain(drafts.iter().filter_map(|draft| {
            draft
                .request
                .as_ref()
                .filter(|link| link.id == request.id)
                .map(|_| draft.updated_ms)
        }))
        .max();
    (created, activity)
}

pub(super) fn header(
    ui: &mut Ui,
    title: impl Into<String>,
    created: Option<i64>,
    updated: Option<i64>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(title.into());
        age(ui, created, updated);
    });
}

/// How long ago something was created and updated, absolute times on hover.
pub(super) fn age(ui: &mut Ui, created: Option<i64>, updated: Option<i64>) {
    let (label, tooltip) = display_text(created, updated);
    ui.label(egui::RichText::new(label).small().weak())
        .on_hover_text(tooltip);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(60));
}

pub(super) fn display_text(created: Option<i64>, updated: Option<i64>) -> (String, String) {
    timestamp_text(
        created,
        updated,
        crate::control::server::now_ms(),
        &TimeZone::system(),
    )
}

/// Day heading: "Today", "Yesterday", the local date, or "Time unknown".
pub(super) fn day(ms: Option<i64>) -> String {
    day_label(ms, crate::control::server::now_ms(), &TimeZone::system())
}

fn day_label(ms: Option<i64>, now: i64, zone: &TimeZone) -> String {
    let date = |ms| {
        Timestamp::from_millisecond(ms)
            .ok()
            .map(|t| t.to_zoned(zone.clone()).date())
    };
    let (Some(day), Some(today)) = (ms.and_then(date), date(now)) else {
        return "Time unknown".into();
    };
    if day == today {
        "Today".into()
    } else if today.yesterday().is_ok_and(|yesterday| yesterday == day) {
        "Yesterday".into()
    } else if day.year() == today.year() {
        day.strftime("%b %-d").to_string()
    } else {
        day.strftime("%b %-d %Y").to_string()
    }
}

fn timestamp_text(
    created: Option<i64>,
    updated: Option<i64>,
    now: i64,
    zone: &TimeZone,
) -> (String, String) {
    let Some(created) = created.and_then(|ms| Timestamp::from_millisecond(ms).ok()) else {
        return ("Time unknown".into(), "Creation time unavailable".into());
    };
    let absolute = |time: Timestamp| {
        time.to_zoned(zone.clone())
            .strftime("%Y-%m-%d %H:%M:%S %:z")
            .to_string()
    };
    let mut label = compact(created, now, zone);
    let mut tooltip = format!("Created: {}", absolute(created));
    if let Some(updated) = updated
        .and_then(|ms| Timestamp::from_millisecond(ms).ok())
        .filter(|updated| *updated > created)
    {
        label.push_str(&format!(" · updated {}", compact(updated, now, zone)));
        tooltip.push_str(&format!("\nLast activity: {}", absolute(updated)));
    }
    (label, tooltip)
}

fn compact(time: Timestamp, now: i64, zone: &TimeZone) -> String {
    let age = now.saturating_sub(time.as_millisecond());
    match age {
        0..60_000 => "just now".into(),
        60_000..3_600_000 => format!("{} min ago", age / 60_000),
        3_600_000..86_400_000 => format!("{} h ago", age / 3_600_000),
        _ => {
            let local = time.to_zoned(zone.clone());
            let same_year = Timestamp::from_millisecond(now)
                .is_ok_and(|now| now.to_zoned(zone.clone()).year() == local.year());
            local
                .strftime(if same_year {
                    "%b %-d %H:%M"
                } else {
                    "%b %-d %Y %H:%M"
                })
                .to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: &str) -> i64 {
        value.parse::<Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn recent_boundaries_and_future_clock_skew() {
        let now = ms("2026-11-12T12:00:00Z");
        for (age, expected) in [
            (0, "just now"),
            (59_999, "just now"),
            (60_000, "1 min ago"),
            (300_000, "5 min ago"),
            (3_599_999, "59 min ago"),
            (3_600_000, "1 h ago"),
            (7_200_000, "2 h ago"),
            (86_399_999, "23 h ago"),
            (86_400_000, "Nov 11 12:00"),
            (-60_000, "Nov 12 12:01"),
        ] {
            assert_eq!(
                timestamp_text(Some(now - age), None, now, &TimeZone::UTC).0,
                expected
            );
        }
    }

    #[test]
    fn absolute_time_uses_local_zone_and_includes_year_and_offset_in_tooltip() {
        let zone = TimeZone::get("Europe/Stockholm").unwrap();
        let now = ms("2026-11-12T12:00:00Z");
        assert_eq!(
            timestamp_text(Some(ms("2026-11-10T13:32:00Z")), None, now, &zone),
            (
                "Nov 10 14:32".into(),
                "Created: 2026-11-10 14:32:00 +01:00".into()
            )
        );
        let summer = timestamp_text(Some(ms("2025-07-10T13:32:00Z")), None, now, &zone);
        assert_eq!(summer.0, "Jul 10 2025 15:32");
        assert!(summer.1.ends_with("+02:00"));
    }

    #[test]
    fn days_are_local_today_yesterday_or_a_date() {
        let zone = TimeZone::get("Europe/Stockholm").unwrap();
        let now = ms("2026-11-12T12:00:00Z");
        for (at, expected) in [
            ("2026-11-12T00:30:00Z", "Today"),
            ("2026-11-11T22:59:00Z", "Yesterday"),
            ("2026-11-11T23:00:00Z", "Today"),
            ("2026-11-10T22:59:00Z", "Nov 10"),
            ("2025-11-12T12:00:00Z", "Nov 12 2025"),
        ] {
            assert_eq!(day_label(Some(ms(at)), now, &zone), expected, "{at}");
        }
        assert_eq!(day_label(None, now, &zone), "Time unknown");
    }

    #[test]
    fn activity_requires_a_newer_valid_timestamp() {
        let now = ms("2026-11-12T12:00:00Z");
        let created = now - 7_200_000;
        let (label, tooltip) =
            timestamp_text(Some(created), Some(now - 300_000), now, &TimeZone::UTC);
        assert_eq!(label, "2 h ago · updated 5 min ago");
        assert_eq!(
            tooltip,
            "Created: 2026-11-12 10:00:00 +00:00\nLast activity: 2026-11-12 11:55:00 +00:00"
        );
        for updated in [None, Some(created), Some(created - 1), Some(i64::MAX)] {
            assert_eq!(
                timestamp_text(Some(created), updated, now, &TimeZone::UTC).0,
                "2 h ago"
            );
        }
        for created in [None, Some(i64::MAX)] {
            assert_eq!(
                timestamp_text(created, None, now, &TimeZone::UTC).0,
                "Time unknown"
            );
        }
        assert_eq!(slack_ms("invalid"), None);
        assert_eq!(slack_ms("1794486720.123456"), Some(1_794_486_720_123));
    }
}
