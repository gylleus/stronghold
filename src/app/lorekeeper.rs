//! Ledger maintenance controls and scheduled runs.

use super::{StrongholdApp, now_ms, repaint_once};
use crate::lorekeeper::{
    Settings,
    report::{SavedReport, Watch},
    session::Session,
};
use crate::schedule::{Run, Schedule};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const TARGET: &str = "lorekeeper:report:";

pub struct AppLorekeeper {
    pub session: Session,
    pub reports: Watch,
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
        Self {
            session: Session::new(data),
            reports: Watch::new(data.join("lorekeeper")),
            schedule: Schedule::default(),
            last: Run::load_last(&log),
            log,
            schedule_path: data.join("lorekeeper/schedule.json"),
            started: Instant::now(),
            last_tick: Instant::now(),
        }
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
        let claimed = schedule.claim(period, now, last, self.session.busy(), manual);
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
        self.session.reload();
        if manual {
            anyhow::ensure!(
                !self.session.busy(),
                "Lorekeeper is already tending the Ledger"
            );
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
            session.start(settings, repaint_once(ctx))
        })
    }

    fn tick(&mut self, settings: &Settings, ctx: &egui::Context) -> Vec<SavedReport> {
        self.session.poll();
        if self.last_tick.elapsed() < Duration::from_secs(2) {
            return Vec::new();
        }
        self.last_tick = Instant::now();
        self.session.reload();
        let reports = self.reports.poll();
        self.last = Run::load_last(&self.log);
        if self.started.elapsed() >= Duration::from_secs(120)
            && let Err(e) = self.run(settings, false, ctx)
        {
            self.session.error = Some(e.to_string());
        }
        reports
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
        for report in self.lorekeeper.tick(self.whip_window.lorekeeper(), ctx) {
            let mut message = report.report.counts();
            if report.report.dry_run {
                message.push_str(" (dry run)");
            }
            if report.report.flagged > 0 {
                message.push_str(&format!(" · {} flagged for you", report.report.flagged));
            }
            self.raise(
                crate::notify::Incoming::new(
                    crate::notify::Source::Lorekeeper,
                    crate::notify::Severity::Info,
                    "Ledger tended",
                    &message,
                )
                .with_target(format!("{TARGET}{}", report.run_id)),
            );
        }
        self.whip_window.lorekeeper_busy = self.lorekeeper.session.busy();
        self.whip_window.lorekeeper_last = self.lorekeeper.last_result();
        self.whip_window.lorekeeper_error = self.lorekeeper.session.error.clone();
    }

    pub(super) fn ledger_modal(&mut self, ctx: &egui::Context, now: i64) {
        let busy = self.lorekeeper.session.busy();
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
                checked: 0,
                kept: 0,
                updated: 0,
                superseded: 0,
                merged: 0,
                deleted: 0,
                flagged: 0,
                dry_run: true,
                items: vec![],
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
