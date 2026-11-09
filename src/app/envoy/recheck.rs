//! The daily recheck: once a day the app types one `Envoy recheck:` line so the Envoy reviews
//! its open asks and closes the answered or moot ones.

use super::asks::open_asks;
use super::*;
use crate::attention::Entry;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};

pub const FILE: &str = "envoy-recheck.json";

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// The date of the last daily slot done, typed or skipped with no ask open: `YYYY-MM-DD`.
    last_slot: Option<String>,
}

pub(super) struct Recheck {
    path: PathBuf,
    last_slot: Option<Date>,
    pub(super) tz: TimeZone,
    /// The Envoy session was launched with the ask tools the recheck uses.
    pub(super) session_ready: bool,
    pub(super) forwarding: Option<(ActionId, Date)>,
    retry_ms: i64,
}

/// The date of the latest `hour`:00 local at or before `now`.
fn slot(now: i64, tz: &TimeZone, hour: u8) -> Option<Date> {
    let local = Timestamp::from_millisecond(now).ok()?.to_zoned(tz.clone());
    if local.hour() >= i8::try_from(hour.min(23)).ok()? {
        Some(local.date())
    } else {
        local.date().yesterday().ok()
    }
}

impl Recheck {
    pub(super) fn load(path: PathBuf) -> Self {
        let saved: Saved = crate::envoy::inbox::load(&path).unwrap_or_else(|e| {
            log::warn!("{}: {e}", path.display());
            Saved::default()
        });
        Self {
            path,
            last_slot: saved.last_slot.and_then(|d| d.parse().ok()),
            tz: TimeZone::system(),
            session_ready: false,
            forwarding: None,
            retry_ms: 0,
        }
    }

    /// The slot due at `now`: on, past the hour and not done. A slot missed while the app was
    /// closed is due at the next chance.
    fn due(&self, now: i64, settings: &EnvoySettings) -> Option<Date> {
        if !settings.ask_recheck || self.forwarding.is_some() || now < self.retry_ms {
            return None;
        }
        let slot = slot(now, &self.tz, settings.ask_recheck_hour)?;
        self.last_slot
            .is_none_or(|last| slot > last)
            .then_some(slot)
    }

    fn done(&mut self, slot: Date, now: i64) {
        let saved = Saved {
            last_slot: Some(slot.to_string()),
        };
        match crate::envoy::inbox::save(&self.path, &saved) {
            Ok(()) => self.last_slot = Some(slot),
            Err(e) => {
                log::warn!("{}: {e}", self.path.display());
                self.retry_ms = now + 60_000;
            }
        }
    }
}

impl AppEnvoy {
    /// The slot whose recheck line waits to be typed. A due slot with no open ask is done
    /// untyped; with asks it waits for a session that has the ask tools and for every ask's
    /// first thread read, so the Envoy isn't asked about asks the user already answered.
    fn recheck_slot(&mut self, entries: &[Entry], now: i64) -> Option<Date> {
        let slot = self.recheck.due(now, &self.settings)?;
        if open_asks(entries).next().is_none() {
            self.recheck.done(slot, now);
            return None;
        }
        (self.recheck.session_ready && self.first_reads_done(entries)).then_some(slot)
    }

    pub(super) fn recheck_due(&mut self, entries: &[Entry], now: i64) -> bool {
        self.recheck_slot(entries, now).is_some()
    }

    pub(super) fn next_recheck(&mut self, entries: &[Entry], now: i64) -> Option<(Action, Date)> {
        if self.in_flight().is_some() || self.resetting.is_some() || now < self.forward_after_ms {
            return None;
        }
        let slot = self.recheck_slot(entries, now)?;
        let open = open_asks(entries).count();
        let asks = if open == 1 { "ask" } else { "asks" };
        let text = format!(
            "Envoy recheck: {open} open {asks}. Run the daily recheck from your playbook (Keeping asks current): list them with envoy_asks, read each thread with envoy_thread, close the answered or moot ones with envoy_close_ask and a one-line note, and leave the rest open."
        );
        Some((
            Action::Send {
                handle: self.handle.clone()?,
                input: TerminalInput::line(self.handoff(text)),
            },
            slot,
        ))
    }

    pub(super) fn recheck_done(&mut self, result: &ActionResult, now: i64) {
        if self
            .recheck
            .forwarding
            .is_none_or(|(id, _)| id != result.id)
        {
            return;
        }
        let (_, slot) = self.recheck.forwarding.take().expect("matching recheck");
        if result.outcome.is_ok() {
            self.context.forwarded(1, now);
            self.recheck.done(slot, now);
        } else {
            self.recheck.retry_ms = now + 60_000;
        }
    }
}

#[cfg(test)]
mod tests;
