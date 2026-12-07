//! Ledger maintenance controls and scheduled runs.

use super::{StrongholdApp, now_ms, repaint_once};
use crate::lorekeeper::{
    Settings,
    drain::{self, Drain},
    report::{Report, Watch},
    session::Session,
};
use crate::schedule::{Run, Schedule};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const TARGET: &str = "lorekeeper:report:";
/// The start time of the last drain whose end was announced.
const NOTICED: &str = "drain-notice.json";

pub struct AppLorekeeper {
    pub session: Session,
    pub reports: Watch,
    pub drain: Option<Drain>,
    noticed: Option<i64>,
    /// A drain notice found by a run between ticks, raised at the next tick.
    pending: Option<(String, String)>,
    root: PathBuf,
    schedule: Schedule,
    last: Option<Run>,
    log: PathBuf,
    schedule_path: PathBuf,
    started: Instant,
    last_tick: Instant,
}

impl AppLorekeeper {
    pub fn new(data: &Path) -> Self {
        let log = data.join("lorekeeper/runs.jsonl");
        let root = data.join("lorekeeper");
        let mut app = Self {
            session: Session::new(data),
            reports: Watch::new(root.clone()),
            drain: None,
            noticed: crate::lorekeeper::read_json(&root.join(NOTICED)).unwrap_or_default(),
            pending: None,
            root,
            schedule: Schedule::default(),
            last: Run::load_last(&log),
            log,
            schedule_path: data.join("lorekeeper/schedule.json"),
            started: Instant::now(),
            last_tick: Instant::now(),
        };
        app.reload();
        app
    }

    /// A session runs or starts, or a drain waits to start its next one.
    pub fn busy(&self) -> bool {
        self.session.busy() || self.draining()
    }

    fn draining(&self) -> bool {
        self.drain.as_ref().is_some_and(Drain::active)
    }

    fn reload(&mut self) {
        self.session.reload();
        match drain::load(&self.root) {
            Ok(drain) => self.drain = drain,
            Err(e) => {
                self.drain = None;
                self.session.error = Some(format!("Cannot read the drain: {e:#}"));
            }
        }
    }

    pub fn stop_drain(&mut self) {
        if let Err(e) = drain::stop(&self.root) {
            self.session.error = Some(e.to_string());
        }
        self.reload();
    }

    /// Persist the schedule separately from the run history: manual attempts and
    /// reports must not become the schedule's restart anchor.
    fn claim(&mut self, settings: &Settings, manual: bool, now: i64) -> anyhow::Result<bool> {
        let mut schedule = match std::fs::read(&self.schedule_path) {
            Ok(bytes) => serde_json::from_slice::<Schedule>(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.schedule.clone(),
            Err(e) => return Err(e.into()),
        };
        let previous = schedule.clone();
        let period = settings.period_ms();
        let last = self
            .last
            .as_ref()
            .map(|r| r.at_ms)
            .or_else(|| period.map(|p| now.saturating_sub(p)));
        let claimed = schedule.claim(period, now, last, self.busy(), manual);
        if schedule != previous || !self.schedule_path.exists() {
            crate::lorekeeper::write_json(&self.schedule_path, &schedule)?;
        }
        self.schedule = schedule;
        Ok(claimed)
    }

    fn run_with(
        &mut self,
        settings: &Settings,
        manual: bool,
        now: i64,
        launch: impl FnOnce(&mut Session, &Settings) -> anyhow::Result<()>,
    ) -> anyhow::Result<bool> {
        self.reload();
        // A new drain replaces the ended one, so take its notice first.
        if let Some(notice) = self.drain_notice() {
            self.pending = Some(notice);
        }
        if manual {
            anyhow::ensure!(!self.busy(), "Lorekeeper is already tending the Ledger");
        }
        if !self.claim(settings, manual, now)? {
            return Ok(false);
        }
        let run = Run {
            at_ms: now,
            summary: format!(
                "Lorekeeper {} ({})",
                if manual { "requested" } else { "scheduled" },
                if settings.mode == crate::lorekeeper::Mode::DryRun {
                    "dry run"
                } else {
                    "live"
                }
            ),
        };
        run.append(&self.log)?;
        self.last = Some(run);
        launch(&mut self.session, settings)?;
        Ok(true)
    }

    fn run(
        &mut self,
        settings: &Settings,
        manual: bool,
        ctx: &egui::Context,
    ) -> anyhow::Result<bool> {
        self.run_with(settings, manual, now_ms(), |session, settings| {
            let settings = settings.clone();
            session.start(repaint_once(ctx), move |paths| {
                drain::start(paths, &settings)
            })
        })
    }

    /// Returns the drain notice, found before a scheduled run can replace the ended drain.
    fn tick(&mut self, settings: &Settings, ctx: &egui::Context) -> Option<(String, String)> {
        self.session.poll();
        if self.last_tick.elapsed() < Duration::from_secs(2) {
            return None;
        }
        self.last_tick = Instant::now();
        self.reload();
        self.reports.poll();
        let notice = self.pending.take().or_else(|| self.drain_notice());
        self.last = Run::load_last(&self.log);
        if self.started.elapsed() >= Duration::from_secs(120) {
            // The previous session is gone, so its drain moves on to the next batch.
            let result = if !self.session.busy() && self.draining() {
                self.session.start(repaint_once(ctx), drain::resume)
            } else {
                self.run(settings, false, ctx).map(|_| ())
            };
            if let Err(e) = result {
                self.session.error = Some(e.to_string());
            }
        }
        notice
    }

    /// The one notice for a drain that ended once its last session is gone, so a stopped
    /// drain's running session still counts: summed counts, sessions and why it ended, plus the
    /// notice target. A drain that launched no session raises none.
    fn drain_notice(&mut self) -> Option<(String, String)> {
        let drain = self.drain.as_ref()?;
        let ended = drain.ended.as_ref()?;
        if self.session.busy() || self.noticed == Some(drain.started_ms) {
            return None;
        }
        // Another Stronghold on this data dir may have announced it already.
        let saved: Option<i64> =
            crate::lorekeeper::read_json(&self.root.join(NOTICED)).unwrap_or_default();
        self.noticed = Some(drain.started_ms);
        if saved == self.noticed {
            return None;
        }
        if let Err(e) = crate::lorekeeper::write_json(&self.root.join(NOTICED), &self.noticed) {
            log::warn!("Cannot save the drain notice receipt: {e:#}");
        }
        let last = drain.runs.last()?;
        let reports: Vec<_> = drain
            .runs
            .iter()
            .filter_map(|run| {
                crate::lorekeeper::report::read(
                    &self.root.join("reports").join(format!("{run}.json")),
                )
                .ok()
            })
            .collect();
        let total = Report::total(reports.iter().map(|r| &r.report));
        let mut message = total.counts();
        if drain.settings.mode == crate::lorekeeper::Mode::DryRun {
            message.push_str(" (dry run)");
        }
        let plural = if drain.sessions == 1 { "" } else { "s" };
        message.push_str(&format!(
            " · {} session{plural}, {}",
            drain.sessions, ended.reason
        ));
        if total.flagged > 0 {
            message.push_str(&format!(" · {} flagged for you", total.flagged));
        }
        Some((message, format!("{TARGET}{last}")))
    }

    fn last_result(&self) -> Option<Run> {
        if let Some(report) = &self.reports.latest
            && self
                .last
                .as_ref()
                .is_none_or(|last| report.at_ms >= last.at_ms)
        {
            return Some(Run {
                at_ms: report.at_ms,
                summary: format!(
                    "{} ({})",
                    report.report.counts(),
                    if report.report.dry_run {
                        "dry run"
                    } else {
                        "live"
                    }
                ),
            });
        }
        self.last.clone()
    }
}

impl StrongholdApp {
    pub(super) fn control_run_lorekeeper(
        &mut self,
        ctx: &egui::Context,
        dry_run: Option<bool>,
    ) -> Result<serde_json::Value, crate::control::ControlError> {
        let mut settings = self.whip_window.lorekeeper().clone();
        if let Some(dry_run) = dry_run {
            settings.mode = if dry_run {
                crate::lorekeeper::Mode::DryRun
            } else {
                crate::lorekeeper::Mode::Live
            };
        }
        self.lorekeeper.run(&settings, true, ctx).map_err(|e| {
            crate::control::ControlError::new(crate::control::ErrorCode::Refused, e.to_string())
        })?;
        Ok(
            serde_json::json!({"outcome":"starting", "mode":settings.mode, "model":settings.model, "agent":settings.agent}),
        )
    }

    pub(super) fn poll_lorekeeper(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.whip_window.run_lorekeeper)
            && let Err(e) = self.control_run_lorekeeper(ctx, None)
        {
            self.lorekeeper.session.error = Some(e.to_string());
        }
        if std::mem::take(&mut self.whip_window.stop_lorekeeper_drain) {
            self.lorekeeper.stop_drain();
        }
        if let Some((message, target)) = self.lorekeeper.tick(self.whip_window.lorekeeper(), ctx) {
            self.raise(
                crate::notify::Incoming::new(
                    crate::notify::Source::Lorekeeper,
                    crate::notify::Severity::Info,
                    "Ledger tended",
                    &message,
                )
                .with_target(target),
            );
        }
        self.whip_window.lorekeeper_busy = self.lorekeeper.busy();
        self.whip_window.lorekeeper_draining = self.lorekeeper.draining();
        self.whip_window.lorekeeper_drain = self.lorekeeper.drain.as_ref().map(Drain::progress);
        self.whip_window.lorekeeper_last = self.lorekeeper.last_result();
        self.whip_window.lorekeeper_error = self.lorekeeper.session.error.clone();
    }

    pub(super) fn ledger_modal(&mut self, ctx: &egui::Context, now: i64) {
        let busy = self.lorekeeper.busy();
        let error = self.lorekeeper.session.error.as_deref().or(self
            .lorekeeper
            .reports
            .error
            .as_deref());
        if self.ledger_panel.is_open()
            && let Some(snapshot) = &self.snapshot
        {
            self.ledger_panel.usage.set_clan(snapshot);
        }
        self.ledger_panel.show_modal(
            ctx,
            self.ledger.poll(),
            now,
            crate::ui::ledger::Maintenance {
                tending: busy,
                launch_error: error,
                report: self.lorekeeper.reports.latest.as_ref(),
            },
        );
        if std::mem::take(&mut self.ledger_panel.linear_requested) {
            self.open_linear(None);
        }
        if std::mem::take(&mut self.ledger_panel.tend_requested)
            && let Err(e) = self.control_run_lorekeeper(ctx, None)
        {
            self.lorekeeper.session.error = Some(e.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lorekeeper::{Interval, Mode, session::Saved};

    fn busy(data: &Path) {
        crate::lorekeeper::write_json(
            &data.join("lorekeeper/session.json"),
            &Saved {
                run_id: "123".into(),
                handle: Some("term_lorekeeper".into()),
                mode: Mode::DryRun,
                snapshot: data.join("snapshot"),
                started_ms: 10,
            },
        )
        .unwrap();
    }

    #[test]
    fn manual_run_uses_saved_settings_with_schedule_off_and_refuses_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = AppLorekeeper::new(dir.path());
        let settings = Settings {
            model: "saved-model".into(),
            mode: Mode::Live,
            ..Settings::default()
        };
        assert!(
            app.run_with(&settings, true, 10, |_, actual| {
                assert_eq!(actual, &settings);
                busy(dir.path());
                Ok(())
            })
            .unwrap()
        );
        assert!(app.last_result().unwrap().summary.contains("live"));
        let error = app
            .run_with(&settings, true, 11, |_, _| panic!("overlap"))
            .unwrap_err();
        assert!(error.to_string().contains("already tending"));
        assert!(
            !app.run_with(&settings, false, 12, |_, _| panic!("schedule off"))
                .unwrap()
        );
        std::fs::remove_file(dir.path().join("lorekeeper/session.json")).unwrap();
        assert!(
            !app.run_with(&settings, false, i64::MAX, |_, _| panic!("schedule off"))
                .unwrap()
        );
    }

    #[test]
    fn manual_runs_preserve_daily_and_weekly_deadlines_across_restart() {
        for interval in [Interval::Daily, Interval::Weekly] {
            let dir = tempfile::tempdir().unwrap();
            let settings = Settings {
                enabled: true,
                interval,
                ..Settings::default()
            };
            let period = settings.period_ms().unwrap();
            let mut app = AppLorekeeper::new(dir.path());
            assert!(app.run_with(&settings, false, 0, |_, _| Ok(())).unwrap());
            assert!(
                app.run_with(&settings, true, period / 2, |_, _| Ok(()))
                    .unwrap()
            );
            let mut restarted = AppLorekeeper::new(dir.path());
            assert!(
                !restarted
                    .run_with(&settings, false, period - 1, |_, _| panic!("early"))
                    .unwrap()
            );
            busy(dir.path());
            assert!(
                !restarted
                    .run_with(&settings, false, period, |_, _| panic!("busy"))
                    .unwrap()
            );
            std::fs::remove_file(dir.path().join("lorekeeper/session.json")).unwrap();
            assert!(
                restarted
                    .run_with(&settings, false, period + 100, |_, _| Ok(()))
                    .unwrap()
            );
            assert!(
                !restarted
                    .run_with(&settings, false, period + 101, |_, _| panic!(
                        "catch-up burst"
                    ))
                    .unwrap()
            );
        }
    }

    #[test]
    fn an_active_drain_between_sessions_refuses_runs_and_holds_the_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            enabled: true,
            ..Settings::default()
        };
        let mut drain = Drain {
            settings: settings.clone(),
            sessions: 1,
            ..Drain::default()
        };
        let path = dir.path().join("lorekeeper").join(drain::FILE);
        crate::lorekeeper::write_json(&path, &drain).unwrap();
        let mut app = AppLorekeeper::new(dir.path());
        assert!(app.busy());
        assert!(
            app.drain
                .as_ref()
                .unwrap()
                .progress()
                .starts_with("Drain running")
        );
        let error = app
            .run_with(&settings, true, 10, |_, _| panic!("overlap"))
            .unwrap_err();
        assert!(error.to_string().contains("already tending"));
        assert!(
            !app.run_with(&settings, false, i64::MAX, |_, _| panic!("held"))
                .unwrap()
        );
        app.stop_drain();
        assert!(!app.busy());
        assert!(
            app.drain
                .as_ref()
                .unwrap()
                .progress()
                .contains("stopped by you")
        );
        drain.ended = app.drain.as_ref().unwrap().ended.clone();
        assert_eq!(app.drain, Some(drain));
    }

    #[test]
    fn an_ended_drain_raises_one_summed_notice_once_its_last_session_is_gone() {
        use crate::lorekeeper::report::{Action, Item};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("lorekeeper");
        let item = |path, action| Item::new(path, action, "Checked");
        for (run, report) in [
            (
                "1",
                Report {
                    checked: 1,
                    kept: 1,
                    dry_run: true,
                    items: vec![item("repo/a.md", Action::Keep)],
                    ..Report::default()
                },
            ),
            (
                "2",
                Report {
                    checked: 2,
                    flagged: 1,
                    archived: 1,
                    dry_run: true,
                    items: vec![
                        item("repo/b.md", Action::Flag),
                        Item {
                            category: Some(crate::lorekeeper::archive::Category::Closed),
                            ..item("repo/c.md", Action::Archive)
                        },
                    ],
                    ..Report::default()
                },
            ),
        ] {
            let saved = Saved {
                run_id: run.into(),
                handle: Some("term_lorekeeper".into()),
                mode: Mode::DryRun,
                snapshot: dir.path().join("snapshot"),
                started_ms: 0,
            };
            crate::lorekeeper::report::persist(&root.join("reports"), &saved, "t", report).unwrap();
        }
        let mut drain = Drain {
            started_ms: 5,
            sessions: 2,
            runs: vec!["1".into(), "2".into()],
            ..Drain::default()
        };
        let path = root.join(drain::FILE);
        crate::lorekeeper::write_json(&path, &drain).unwrap();
        let mut app = AppLorekeeper::new(dir.path());
        assert_eq!(app.drain_notice(), None, "still running");
        drain.ended = Some(drain::Ended {
            at_ms: 6,
            reason: "stopped by you".into(),
        });
        crate::lorekeeper::write_json(&path, &drain).unwrap();
        busy(dir.path());
        app.reload();
        assert_eq!(app.drain_notice(), None, "its last session still runs");
        std::fs::remove_file(root.join("session.json")).unwrap();
        app.reload();
        let (message, target) = app.drain_notice().unwrap();
        assert!(message.starts_with("3 checked · 1 kept"), "{message}");
        assert!(
            message
                .ends_with("1 archived (dry run) · 2 sessions, stopped by you · 1 flagged for you"),
            "{message}"
        );
        assert_eq!(target, format!("{TARGET}2"));
        assert_eq!(app.drain_notice(), None);
        assert_eq!(AppLorekeeper::new(dir.path()).drain_notice(), None);
        let mut other = AppLorekeeper::new(dir.path());
        other.noticed = None;
        assert_eq!(other.drain_notice(), None, "another instance announced it");
        let empty = Drain {
            started_ms: 7,
            ended: drain.ended.clone(),
            ..Drain::default()
        };
        crate::lorekeeper::write_json(&path, &empty).unwrap();
        app.reload();
        assert_eq!(app.drain_notice(), None, "a drain that found nothing due");
        let one = Drain {
            started_ms: 8,
            sessions: 1,
            runs: vec!["1".into()],
            ..empty
        };
        crate::lorekeeper::write_json(&path, &one).unwrap();
        // The tick that first reads the ended drain returns its notice, ahead of any run.
        app.last_tick = Instant::now() - Duration::from_secs(3);
        let (message, _) = app
            .tick(&Settings::default(), &egui::Context::default())
            .unwrap();
        assert!(
            message.contains(" · 1 session, stopped by you"),
            "{message}"
        );
        let manual = Drain {
            started_ms: 9,
            ..one
        };
        crate::lorekeeper::write_json(&path, &manual).unwrap();
        let next = Drain {
            started_ms: 10,
            ..Drain::default()
        };
        let starts_next =
            |_: &mut Session, _: &Settings| crate::lorekeeper::write_json(&path, &next);
        assert!(
            app.run_with(&Settings::default(), true, 10, starts_next)
                .unwrap()
        );
        app.last_tick = Instant::now() - Duration::from_secs(3);
        let ctx = egui::Context::default();
        assert!(
            app.tick(&Settings::default(), &ctx).is_some(),
            "a run between ticks"
        );
    }

    #[test]
    fn corrupt_schedule_refuses_launch_without_overwriting_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = AppLorekeeper::new(dir.path());
        std::fs::create_dir_all(dir.path().join("lorekeeper")).unwrap();
        std::fs::write(&app.schedule_path, "broken").unwrap();
        assert!(
            app.run_with(&Settings::default(), true, 0, |_, _| panic!(
                "invalid schedule"
            ))
            .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(&app.schedule_path).unwrap(),
            "broken"
        );
    }

    #[test]
    fn last_result_survives_restart_and_a_newer_failure_wins_over_an_old_report() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("lorekeeper");
        let saved = Saved {
            run_id: "123".into(),
            handle: Some("term_lorekeeper".into()),
            mode: Mode::DryRun,
            snapshot: dir.path().join("snapshot"),
            started_ms: 0,
        };
        let report = crate::lorekeeper::report::persist(
            &root.join("reports"),
            &saved,
            "term_lorekeeper",
            crate::lorekeeper::report::Report {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut app = AppLorekeeper::new(dir.path());
        app.reports.poll();
        let last = app.last_result().unwrap();
        assert_eq!(last.at_ms, report.at_ms);
        assert!(last.summary.contains("0 checked"));
        assert!(last.summary.contains("dry run"));
        let failure = Run {
            at_ms: report.at_ms + 1,
            summary: "Lorekeeper failed: snapshot unavailable".into(),
        };
        failure.append(&root.join("runs.jsonl")).unwrap();
        let mut app = AppLorekeeper::new(dir.path());
        app.reports.poll();
        assert_eq!(app.last_result(), Some(failure));
    }
}
