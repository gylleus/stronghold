//! Pylon watch in the app: sweeps at the weekday times in its settings (and once on wake when
//! a time passed while the Mac slept), or when asked, off the UI thread. It puts up one report
//! for the issues that need {user} and a second one when Pylon can't be read.

use super::{StrongholdApp, now_ms, repaint_once};
use crate::attention::BotChange;
use crate::control::{ControlError, ErrorCode};
use crate::model::NodeState;
use crate::pylon::{self, Settings, Swept, coverage, sweep::Verdict};
use eframe::egui;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The report about Pylon access: signed out, or sweeps failing.
const ACCESS_NODE_ID: &str = "bot:pylon-watch:access";
/// Give the clan's data time to load before the first sweep.
const START_DELAY: Duration = Duration::from_secs(120);
const TICK: Duration = Duration::from_secs(30);
const DAY_MS: i64 = 86_400_000;

pub struct AppPylon {
    dir: PathBuf,
    started: Instant,
    last_tick: Option<Instant>,
    last_run_ms: Option<i64>,
    running: Option<mpsc::Receiver<Swept>>,
    run_now: bool,
    /// Failed sweeps in a row; {user} hears from the second.
    failures: u32,
}

impl AppPylon {
    pub fn new(data: &std::path::Path) -> Self {
        let dir = pylon::dir(data);
        Self {
            last_run_ms: crate::schedule::Run::load_last(&dir.join("runs.jsonl")).map(|r| r.at_ms),
            dir,
            started: Instant::now(),
            last_tick: None,
            running: None,
            run_now: false,
            failures: 0,
        }
    }

    fn due(&self, settings: &Settings, now: i64) -> bool {
        if self.run_now {
            return true;
        }
        if !settings.enabled || self.started.elapsed() < START_DELAY {
            return false;
        }
        let tz = jiff::tz::TimeZone::system();
        pylon::flags::last_slot(settings, now, &tz)
            .is_some_and(|slot| self.last_run_ms.is_none_or(|last| last < slot))
    }
}

impl StrongholdApp {
    pub(super) fn control_run_pylon_watch(&mut self) -> Result<Value, ControlError> {
        if self.pylon.running.is_some() {
            return Err(ControlError::new(
                ErrorCode::Refused,
                "A Pylon watch sweep is already running",
            ));
        }
        self.pylon.run_now = true;
        Ok(json!({"outcome": "starting"}))
    }

    pub(super) fn poll_pylon(&mut self, ctx: &egui::Context) {
        if let Some(swept) = self.pylon.running.as_ref().and_then(|r| r.try_recv().ok()) {
            self.pylon.running = None;
            self.pylon.last_run_ms = Some(now_ms());
            self.pylon_swept(swept);
        }
        if self.pylon.running.is_some()
            || (!self.pylon.run_now && self.pylon.last_tick.is_some_and(|t| t.elapsed() < TICK))
        {
            return;
        }
        self.pylon.last_tick = Some(Instant::now());
        let settings = Settings::load(&self.pylon.dir);
        let now = now_ms();
        if !self.pylon.due(&settings, now) {
            return;
        }
        self.pylon.run_now = false;
        let dwarves = self.pylon_dwarves();
        let dir = self.pylon.dir.clone();
        let owner = settings.github_owner;
        let wake = repaint_once(ctx);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut lookup = coverage::Cli { owner };
            let swept = pylon::sweep_once(&dir, &dwarves, now, pylon::fetch::fetch, &mut lookup);
            let _ = tx.send(swept);
            wake();
        });
        self.pylon.running = Some(rx);
    }

    /// What every live dwarf says about itself, to match issue numbers against.
    fn pylon_dwarves(&self) -> Vec<coverage::Dwarf> {
        let Some(snapshot) = &self.snapshot else {
            return vec![];
        };
        let now = now_ms();
        snapshot
            .agent_nodes()
            .filter(|n| n.live)
            .map(|n| coverage::Dwarf {
                active: !n.is_parked()
                    && !matches!(
                        n.state,
                        NodeState::Stalled | NodeState::Done | NodeState::Failed
                    )
                    && n.last_output_ms.is_some_and(|at| now - at < DAY_MS),
                label: n.label.clone(),
                text: [
                    Some(n.label.as_str()),
                    n.branch.as_deref(),
                    n.mission.as_ref().map(|m| m.text.as_str()),
                    n.status_summary.as_ref().map(|s| s.text.as_str()),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            })
            .collect()
    }

    fn pylon_swept(&mut self, swept: Swept) {
        let access = match &swept {
            Swept::Done { .. } => {
                self.pylon.failures = 0;
                Some(BotChange::Clear)
            }
            Swept::SignedOut => {
                self.pylon.failures = 0;
                Some(replace(
                    ACCESS_NODE_ID,
                    &crate::user::fill(
                        "Pylon watch can't read Pylon: Ego Lite is signed out. Sign in at \
                         app.usepylon.com in Ego Lite; the next sweep picks it up.",
                    ),
                    Some("https://app.usepylon.com"),
                ))
            }
            Swept::Failed(error) => {
                self.pylon.failures += 1;
                log::warn!("pylon watch: {error}");
                (self.pylon.failures >= 2).then(|| {
                    let text: String = format!(
                        "Pylon watch failed {} sweeps in a row: {error}",
                        self.pylon.failures
                    )
                    .chars()
                    .take(500)
                    .collect();
                    replace(
                        ACCESS_NODE_ID,
                        &text,
                        Some(&self.pylon.dir.join("runs.jsonl").to_string_lossy()),
                    )
                })
            }
        };
        let findings = match swept {
            Swept::Done { verdict, file, .. } => match verdict {
                Verdict::Report(text) => Some(replace(
                    pylon::NODE_ID,
                    &text,
                    Some(&file.to_string_lossy()),
                )),
                Verdict::Update(text) => Some(BotChange::Refresh(text)),
                Verdict::AllClear => Some(BotChange::Clear),
                Verdict::Quiet => None,
            },
            _ => None,
        };
        for (node_id, change) in [(ACCESS_NODE_ID, access), (pylon::NODE_ID, findings)] {
            let Some(change) = change else { continue };
            let headline = match &change {
                BotChange::Replace(report) => report.summary.lines().next().map(str::to_owned),
                _ => None,
            };
            match self.attention.change_bot_report(node_id, change) {
                Ok(posted) => {
                    self.overlays_changed = true;
                    if posted && let Some(headline) = headline {
                        self.raise(crate::notify::Incoming::new(
                            crate::notify::Source::Bot,
                            crate::notify::Severity::Warn,
                            pylon::LABEL,
                            &headline,
                        ));
                    }
                }
                Err(e) => log::warn!("pylon watch: saving its report: {e}"),
            }
        }
    }
}

/// Puts up a todo from Pylon watch: no terminal, so it has no origin.
fn replace(node_id: &str, summary: &str, url: Option<&str>) -> BotChange {
    let now = now_ms();
    BotChange::Replace(Box::new(crate::agent_reports::Report {
        id: format!("{node_id}:{now}"),
        at_ms: now,
        kind: "todo".into(),
        summary: summary.into(),
        url: url.map(str::to_owned),
        action: None,
        action_type: None,
        snoozed_until_ms: None,
        origin: Default::default(),
        node_id: node_id.into(),
        label: pylon::LABEL.into(),
        acknowledged: false,
        from_ask: false,
        agent_inputs: Vec::new(),
        envoy: None,
    }))
}
