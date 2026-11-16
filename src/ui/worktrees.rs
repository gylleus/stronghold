//! Orca worktrees in the top bar: how many there are and how much disk they take, and the
//! cleanup side panel (evaluate → plan → confirm → clean up). While it runs, a dwarf with a sledge breaks the
//! removed worktrees' heaps in the farm ([`crate::ui::farm::rubble`]), or works at
//! the bottom of the window in the other views.
//!
//! The count comes from the poller's `worktree list` for free; disk usage is measured off the
//! UI thread every [`SIZE_SCAN_EVERY_MS`] and after a cleanup. Evaluation and removal run on
//! their own threads ([`crate::worktrees`]).

mod wrap_up;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use crossbeam_channel::{Receiver, TryRecvError};
use eframe::egui::{self, Color32, RichText, Vec2, pos2, vec2};

use crate::orca::OrcaClient;
use crate::orca::spawn::Worktree;
use crate::ui::dwarf::cutout::Outline;
use crate::ui::farm::hammer;
use crate::ui::farm::rubble::CleanupJob;
use crate::worktrees::{
    self, Census, Outcome, Plan, Removal, SweepMarker, automatic, format_bytes,
};

/// How often disk usage is measured (`du` over every worktree takes a while).
pub const SIZE_SCAN_EVERY_MS: i64 = 30 * 60 * 1000;
/// How often the sweep marker is checked, for a cleanup the King started.
const MARKER_CHECK_EVERY_MS: i64 = 1_000;
/// Points per texel of the hammer along the window's bottom (the farm sizes its own).
const FLOOR_TEXEL: f32 = 3.0;

/// Disk usage of the worktrees and the unlisted directories.
#[derive(Debug, Clone, Default)]
struct Sizes {
    by_path: HashMap<PathBuf, u64>,
    orphans: Vec<(PathBuf, Option<u64>)>,
}

enum ExecMsg {
    Progress(Box<Removal>),
    Done(Result<Vec<Removal>, String>),
}

/// A cleanup being looked at or run.
enum Stage {
    Evaluating(Receiver<Result<Plan, String>>),
    Failed(String),
    /// The plan, with the removable ids the user left ticked.
    Review {
        plan: Plan,
        chosen: BTreeSet<String>,
    },
    ArchiveConfirm {
        plan: Plan,
        id: String,
    },
    Running {
        rx: Receiver<ExecMsg>,
        /// The ids being removed, in order.
        queue: Vec<String>,
        total: usize,
        done: Vec<Removal>,
    },
    Finished {
        removals: Vec<Removal>,
        error: Option<String>,
    },
}

pub struct WorktreePanel {
    ctx: egui::Context,
    client: OrcaClient,
    sizes: Sizes,
    size_scan: Option<Receiver<Sizes>>,
    next_scan_ms: i64,
    stage: Option<Stage>,
    /// Visibility is independent of the background job and the review selection.
    open: bool,
    /// The last cleanup's summary, for the top-bar menu.
    last_summary: Option<String>,
    /// A cleanup started elsewhere (the MCP tool), from the marker file.
    external: Option<SweepMarker>,
    next_marker_check_ms: i64,
    reduced_motion: Arc<AtomicBool>,
    /// The hammer's pixel art, for the menu and the floor.
    hammer: egui::TextureHandle,
    demolisher: hammer::Demolisher,
    stale_plan: Option<Plan>,
    stale_scan: Option<Receiver<Result<Plan, String>>>,
    /// How many dwarves' souls removing each worktree buries first, by worktree id, from the
    /// last evaluation; counted after its plan arrives.
    souls: HashMap<String, usize>,
    souls_rx: Option<Receiver<HashMap<String, usize>>>,
    next_stale_ms: i64,
    auto_schedule: automatic::Schedule,
    auto_running: bool,
    auto_requested: bool,
    auto_last: Option<automatic::Run>,
    auto_log: PathBuf,
    recent_job: Option<(CleanupJob, i64)>,
    wrap_queue: BTreeSet<String>,
}

impl WorktreePanel {
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion.load(Ordering::Relaxed)
    }

    pub fn new(ctx: &egui::Context) -> Self {
        let reduced_motion = Arc::new(AtomicBool::new(false));
        let flag = reduced_motion.clone();
        let _ = thread::Builder::new()
            .name("reduce-motion".into())
            .spawn(move || flag.store(system_reduces_motion(), Ordering::Relaxed));
        Self {
            ctx: ctx.clone(),
            client: OrcaClient::new().without_sender_identity(),
            sizes: Sizes::default(),
            size_scan: None,
            next_scan_ms: 0,
            stage: None,
            open: false,
            last_summary: None,
            external: None,
            next_marker_check_ms: 0,
            reduced_motion,
            demolisher: hammer::Demolisher::default(),
            stale_plan: None,
            souls: HashMap::new(),
            souls_rx: None,
            stale_scan: None,
            next_stale_ms: 0,
            auto_schedule: automatic::Schedule::default(),
            auto_running: false,
            auto_requested: false,
            auto_last: automatic::Run::load_last(&automatic::log_path()),
            auto_log: automatic::log_path(),
            recent_job: None,
            wrap_queue: wrap_up::load_queue(),
            hammer: ctx.load_texture(
                "worktrees/hammer",
                hammer::render([26, 40], Outline::Fine),
                egui::TextureOptions::NEAREST,
            ),
        }
    }

    /// Collects background results and starts what is due. Returns true when a cleanup just
    /// finished (the clan should be polled again).
    pub fn tick(&mut self, worktrees: Option<&[Worktree]>, now_ms: i64) -> bool {
        if self
            .recent_job
            .as_ref()
            .is_some_and(|(_, until)| now_ms >= *until)
        {
            self.recent_job = None;
        }
        if let Some(rx) = &self.size_scan {
            match rx.try_recv() {
                Ok(sizes) => {
                    self.sizes = sizes;
                    self.size_scan = None;
                }
                Err(TryRecvError::Disconnected) => self.size_scan = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(worktrees) = worktrees
            && !worktrees.is_empty()
            && self.size_scan.is_none()
            && now_ms >= self.next_scan_ms
        {
            self.next_scan_ms = now_ms + SIZE_SCAN_EVERY_MS;
            self.size_scan = Some(self.scan_sizes(worktrees));
        }
        if now_ms >= self.next_marker_check_ms {
            self.next_marker_check_ms = now_ms + MARKER_CHECK_EVERY_MS;
            let own = matches!(self.stage, Some(Stage::Running { .. }));
            self.external = (!own)
                .then(|| worktrees::running_sweep(&worktrees::default_marker_path(), now_ms))
                .flatten();
        }
        let finished = self.poll_stage();
        if finished {
            self.next_stale_ms = 0;
        }
        self.poll_stale(worktrees.is_some(), now_ms);
        self.tick_wrap_cleanup(now_ms);
        finished
    }

    pub fn auto_last(&self) -> Option<&automatic::Run> {
        self.auto_last.as_ref()
    }
    pub fn auto_running(&self) -> bool {
        self.auto_running
    }
    pub fn auto_busy(&self) -> bool {
        self.open
            || self.external.is_some()
            || self.stale_scan.is_some()
            || matches!(
                self.stage,
                Some(Stage::Evaluating(_) | Stage::Running { .. })
            )
    }
    pub fn request_auto(&mut self) {
        self.auto_requested = true;
    }

    pub fn tick_auto(&mut self, settings: automatic::Settings, now_ms: i64) {
        if self.auto_schedule.claim(
            settings.period_ms(),
            now_ms,
            self.auto_last.as_ref().map(|r| r.at_ms),
            self.auto_busy(),
            self.auto_requested,
        ) {
            self.auto_requested = false;
            self.start_evaluation(true);
        }
    }

    fn finish_auto(&mut self, removals: &[Removal], error: Option<&str>) {
        let run = automatic::finished_run(now_ms(), removals, error);
        if let Err(error) = run.append(&self.auto_log) {
            log::warn!("auto-cleanup summary could not be saved: {error}");
        }
        log::info!("{}", run.summary);
        self.last_summary = Some(run.summary.clone());
        self.auto_schedule.finished(run.at_ms);
        self.auto_last = Some(run);
        self.auto_running = false;
    }

    pub fn stale_plan(&self) -> Option<&Plan> {
        self.stale_plan.as_ref()
    }

    fn poll_stale(&mut self, connected: bool, now_ms: i64) {
        if let Some(rx) = &self.stale_scan {
            match rx.try_recv() {
                Ok(result) => {
                    self.stale_plan = result.ok();
                    self.stale_scan = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.stale_plan = None;
                    self.stale_scan = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if !connected {
            self.stale_plan = None;
            return;
        }
        if self.stale_scan.is_none()
            && now_ms >= self.next_stale_ms
            && !matches!(
                self.stage,
                Some(Stage::Evaluating(_) | Stage::Running { .. })
            )
            && self.external.is_none()
        {
            self.next_stale_ms = now_ms + 60_000;
            let client = self.client.clone();
            let ctx = self.ctx.clone();
            let (tx, rx) = crossbeam_channel::bounded(1);
            let _ = thread::Builder::new()
                .name("worktree-stale".into())
                .spawn(move || {
                    let _ = tx.send(worktrees::evaluate_stale(&client, now_ms));
                    ctx.request_repaint();
                });
            self.stale_scan = Some(rx);
        }
    }

    fn poll_stage(&mut self) -> bool {
        if let Some(rx) = &self.souls_rx
            && let Ok(souls) = rx.try_recv()
        {
            self.souls = souls;
            self.souls_rx = None;
        }
        let next = match &mut self.stage {
            Some(Stage::Evaluating(rx)) => match rx.try_recv() {
                Ok(Ok(plan)) => {
                    self.stale_plan = Some(plan.clone());
                    Some(Stage::Review {
                        chosen: plan.removable().map(|e| e.id.clone()).collect(),
                        plan,
                    })
                }
                Ok(Err(e)) => Some(Stage::Failed(e)),
                Err(TryRecvError::Disconnected) => {
                    Some(Stage::Failed("the evaluation stopped".into()))
                }
                Err(TryRecvError::Empty) => None,
            },
            Some(Stage::Running { rx, done, .. }) => {
                let mut finished = None;
                loop {
                    match rx.try_recv() {
                        Ok(ExecMsg::Progress(r)) => done.push(*r),
                        Ok(ExecMsg::Done(result)) => {
                            finished = Some(result);
                            break;
                        }
                        Err(TryRecvError::Disconnected) => {
                            finished = Some(Err("the cleanup stopped".into()));
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                    }
                }
                finished.map(|result| {
                    let (removals, error) = match result {
                        Ok(r) => (r, None),
                        Err(e) => (std::mem::take(done), Some(e)),
                    };
                    self.last_summary = Some(worktrees::summary(&removals));
                    Stage::Finished { removals, error }
                })
            }
            _ => None,
        };
        let Some(mut next) = next else {
            return false;
        };
        if self.auto_running
            && let Stage::Review { plan, .. } = &next
        {
            let plan = automatic::select(plan);
            if !plan.entries.is_empty() {
                let chosen = plan.entries.iter().map(|e| e.id.clone()).collect();
                self.start_removal(&plan, &chosen, false, true);
                return false;
            }
            next = Stage::Finished {
                removals: Vec::new(),
                error: None,
            };
        }
        if let Stage::Finished { removals, .. } = &next {
            self.recent_job = Some((
                CleanupJob {
                    done: removals.len(),
                    total: removals.len(),
                    current: None,
                    cleared: removals
                        .iter()
                        .filter(|r| r.outcome == Outcome::Removed)
                        .map(|r| r.id.clone())
                        .collect(),
                },
                now_ms() + 1500,
            ));
            if let Some(plan) = &mut self.stale_plan {
                plan.entries.retain(|e| {
                    !removals
                        .iter()
                        .any(|r| r.id == e.id && r.outcome == Outcome::Removed)
                });
            }
        }
        if self.auto_running {
            match &next {
                Stage::Finished { removals, error } => self.finish_auto(removals, error.as_deref()),
                Stage::Failed(error) => self.finish_auto(&[], Some(error)),
                _ => {}
            }
        }
        let finished = matches!(next, Stage::Finished { .. });
        self.stage = Some(next);
        if finished {
            // Measure again with the removed ones gone.
            self.next_scan_ms = 0;
        }
        finished
    }

    fn scan_sizes(&self, worktrees: &[Worktree]) -> Receiver<Sizes> {
        let paths: Vec<PathBuf> = worktrees
            .iter()
            .filter(|w| !w.is_main_worktree)
            .map(|w| PathBuf::from(&w.path))
            .collect();
        let listed = worktrees.to_vec();
        let ctx = self.ctx.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let _ = thread::Builder::new()
            .name("worktree-sizes".into())
            .spawn(move || {
                let orphans = worktrees::workspaces_root()
                    .map(|root| worktrees::orphan_dirs(&root, &listed))
                    .unwrap_or_default();
                let mut all = paths;
                all.extend(orphans.iter().cloned());
                let by_path = worktrees::disk_usages(&all);
                let orphans = orphans
                    .into_iter()
                    .map(|p| {
                        let size = by_path.get(&p).copied();
                        (p, size)
                    })
                    .collect();
                let _ = tx.send(Sizes { by_path, orphans });
                ctx.request_repaint();
            });
        rx
    }

    fn start_evaluation(&mut self, automatic: bool) {
        self.auto_running = automatic;
        if !automatic {
            self.open = true;
        }
        let client = self.client.clone();
        let sizes = self.sizes.by_path.clone();
        let ctx = self.ctx.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (souls_tx, souls_rx) = crossbeam_channel::bounded(1);
        let _ = thread::Builder::new()
            .name("worktree-evaluate".into())
            .spawn(move || {
                let plan = worktrees::evaluate(&client, &sizes, now_ms());
                let _ = tx.send(plan.clone());
                ctx.request_repaint();
                if let Ok(plan) = plan {
                    let _ = souls_tx.send(worktrees::souls_to_bury(&client, &plan, now_ms()));
                    ctx.request_repaint();
                }
            });
        self.stage = Some(Stage::Evaluating(rx));
        self.souls.clear();
        self.souls_rx = Some(souls_rx);
    }

    fn start_removal(
        &mut self,
        plan: &Plan,
        chosen: &BTreeSet<String>,
        archive: bool,
        automatic: bool,
    ) {
        self.start_removal_with_branch_policy(plan, chosen, archive, automatic, false);
    }

    fn start_removal_with_branch_policy(
        &mut self,
        plan: &Plan,
        chosen: &BTreeSet<String>,
        archive: bool,
        automatic: bool,
        keep_branch: bool,
    ) {
        let mut plan = plan.clone();
        plan.entries.retain(|e| {
            (e.verdict.remove || archive && e.verdict.archivable) && chosen.contains(&e.id)
        });
        let archive_ids = if archive {
            chosen.iter().cloned().collect()
        } else {
            Default::default()
        };
        let total = plan.entries.len();
        let queue = plan.entries.iter().map(|e| e.id.clone()).collect();
        let client = self.client.clone();
        let ctx = self.ctx.clone();
        let (tx, rx) = crossbeam_channel::unbounded();
        let _ = thread::Builder::new()
            .name("worktree-remove".into())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_ctx = ctx.clone();
                let progress = |r: &Removal| {
                    let _ = progress_tx.send(ExecMsg::Progress(Box::new(r.clone())));
                    progress_ctx.request_repaint();
                };
                let result = if keep_branch {
                    worktrees::execute_wrap_up(
                        &client,
                        &plan,
                        &worktrees::default_log_path(),
                        now_ms,
                        progress,
                    )
                } else if automatic {
                    worktrees::execute_automatic(
                        &client,
                        &plan,
                        &worktrees::default_log_path(),
                        now_ms,
                        progress,
                    )
                } else {
                    worktrees::execute_archives(
                        &client,
                        &plan,
                        &archive_ids,
                        &worktrees::default_log_path(),
                        now_ms,
                        progress,
                    )
                };
                let _ = tx.send(ExecMsg::Done(result));
                ctx.request_repaint();
            });
        self.stage = Some(Stage::Running {
            rx,
            queue,
            total,
            done: Vec::new(),
        });
    }

    /// Opens the panel on an already evaluated plan (for `examples/worktree_cleanup.rs`).
    pub fn show_plan(&mut self, plan: Plan) {
        self.open = true;
        self.stage = Some(Stage::Review {
            chosen: plan.removable().map(|e| e.id.clone()).collect(),
            plan,
        });
    }

    /// The cleanup removing worktrees right now (here or from the MCP tool), for the hammer in
    /// the farm.
    pub fn cleanup_job(&self) -> Option<CleanupJob> {
        match (&self.stage, &self.external) {
            (
                Some(Stage::Running {
                    queue, done, total, ..
                }),
                _,
            ) => Some(CleanupJob {
                done: done.len(),
                total: *total,
                current: queue.get(done.len()).cloned(),
                cleared: done
                    .iter()
                    .filter(|r| r.outcome == Outcome::Removed)
                    .map(|r| r.id.clone())
                    .collect(),
            }),
            (_, Some(m)) => Some(CleanupJob {
                done: m.done,
                total: m.total,
                current: m.current_id.clone(),
                cleared: Vec::new(),
            }),
            _ => self.recent_job.as_ref().map(|(job, _)| job.clone()),
        }
    }

    // -----------------------------------------------------------------------
    // Drawing

    /// The "N worktrees · size" menu in the top bar.
    pub fn top_bar(&mut self, ui: &mut egui::Ui, worktrees: &[Worktree]) {
        let census = worktrees::census(worktrees);
        let linked: Vec<&Worktree> = worktrees.iter().filter(|w| !w.is_main_worktree).collect();
        let total_bytes: Option<u64> = (!self.sizes.by_path.is_empty()).then(|| {
            linked
                .iter()
                .filter_map(|w| self.sizes.by_path.get(&PathBuf::from(&w.path)))
                .sum()
        });
        let mut title = format!(
            "{} worktree{}",
            census.total,
            if census.total == 1 { "" } else { "s" }
        );
        if let Some(bytes) = total_bytes {
            title.push_str(&format!(" · {}", format_bytes(bytes)));
        }
        if let Some((done, total)) = self.progress() {
            title.push_str(&format!(" · clearing {done}/{total}"));
        } else if matches!(self.stage, Some(Stage::Evaluating(_))) {
            title.push_str(" · checking…");
        }
        let mut clean = false;
        ui.menu_button(RichText::new(title).weak(), |ui| {
            ui.set_min_width(260.0);
            self.census_menu(ui, &census, &linked);
            ui.separator();
            let hammer = egui::Image::new(&self.hammer).fit_to_exact_size(vec2(16.0, 24.0));
            let label = if self.stage.is_some() {
                "Show cleanup…"
            } else {
                "Clear…"
            };
            clean = ui
                .add_enabled(
                    self.stage.is_some() || self.external.is_none(),
                    egui::Button::image_and_text(hammer, label),
                )
                .on_hover_text(
                    "Check which worktrees (the heaps in the hold) are still needed and \
                     plan clearing the rest. Nothing is removed until you confirm.",
                )
                .clicked();
            if clean {
                ui.close();
            }
            if let Some(summary) = &self.last_summary {
                ui.weak(format!("Last cleanup: {summary}"));
            }
        })
        .response
        .on_hover_text("Orca worktrees (linked, not main checkouts) and their disk usage");
        if clean {
            self.open_cleanup();
        }
    }

    fn open_cleanup(&mut self) {
        if self.stage.is_none() {
            self.start_evaluation(false);
        } else {
            self.open = true;
        }
    }

    fn census_menu(&self, ui: &mut egui::Ui, census: &Census, linked: &[&Worktree]) {
        let size_of = |repo: &str| -> Option<u64> {
            if self.sizes.by_path.is_empty() {
                return None;
            }
            Some(
                linked
                    .iter()
                    .filter(|w| worktrees::repo_name(w) == repo)
                    .filter_map(|w| self.sizes.by_path.get(&PathBuf::from(&w.path)))
                    .sum(),
            )
        };
        egui::Grid::new("worktree_census")
            .num_columns(3)
            .spacing([16.0, 2.0])
            .show(ui, |ui| {
                for (repo, count) in &census.per_repo {
                    ui.label(repo);
                    ui.label(count.to_string());
                    ui.weak(size_of(repo).map(format_bytes).unwrap_or_default());
                    ui.end_row();
                }
            });
        if census.per_repo.is_empty() {
            ui.weak("No linked worktrees");
        }
        if self.size_scan.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Measuring disk usage…");
            });
        }
        if !self.sizes.orphans.is_empty() {
            let bytes: u64 = self.sizes.orphans.iter().filter_map(|(_, b)| *b).sum();
            ui.weak(format!(
                "+ {} folder{} in ~/orca/workspaces Orca doesn't list ({})",
                self.sizes.orphans.len(),
                if self.sizes.orphans.len() == 1 {
                    ""
                } else {
                    "s"
                },
                format_bytes(bytes)
            ))
            .on_hover_text(
                self.sizes
                    .orphans
                    .iter()
                    .map(|(p, b)| {
                        format!(
                            "{} ({})",
                            p.display(),
                            b.map(format_bytes).unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
    }

    /// Consumes Escape before the app's selection and terminal shortcuts.
    pub fn handle_escape(&mut self, ctx: &egui::Context) {
        if self.open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.open = false;
        }
    }

    /// Reserves space beside the dock without covering or disabling the other panes.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.handle_escape(ui.ctx());
        if !self.open {
            return;
        }
        let Some(stage) = self.stage.as_mut() else {
            return;
        };
        let mut action = None;
        let max_width = (ui.available_width() * 0.6).max(260.0);
        egui::Panel::right("worktree_cleanup")
            .resizable(true)
            .default_size(460.0_f32.min(max_width))
            .size_range(260.0..=max_width)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("Clear worktrees");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("Close")
                            .on_hover_text("Hide cleanup (Esc)")
                            .clicked()
                        {
                            action = Some(Action::Close);
                        }
                    });
                });
                ui.separator();
                if matches!(stage, Stage::Evaluating(_) | Stage::Running { .. }) {
                    ui.weak("You can close this panel; work continues in the background.");
                }
                let stage_action = stage_view(ui, stage, &self.souls, ui.available_height());
                if action.is_none() {
                    action = stage_action;
                }
            });
        match action {
            Some(Action::Remove) => {
                if let Some(Stage::Review { plan, chosen }) = &self.stage {
                    let (plan, chosen) = (plan.clone(), chosen.clone());
                    self.start_removal(&plan, &chosen, false, false);
                }
            }
            Some(Action::Archive(id)) => {
                if let Some(Stage::Review { plan, .. }) = &self.stage {
                    self.stage = Some(Stage::ArchiveConfirm {
                        plan: plan.clone(),
                        id,
                    });
                }
            }
            Some(Action::ConfirmArchive) => {
                if let Some(Stage::ArchiveConfirm { plan, id }) = &self.stage {
                    let (plan, chosen) = (plan.clone(), BTreeSet::from([id.clone()]));
                    self.start_removal(&plan, &chosen, true, false);
                }
            }
            Some(Action::Retry) => self.start_evaluation(false),
            Some(Action::Close) => self.open = false,
            None => {}
        }
    }

    /// The removal progress, while a cleanup runs here or from the MCP tool.
    fn progress(&self) -> Option<(usize, usize)> {
        match &self.stage {
            Some(Stage::Running { done, total, .. }) => Some((done.len(), *total)),
            _ => self.external.as_ref().map(|job| (job.done, job.total)),
        }
    }

    /// The demolition dwarf at the bottom of the window while worktrees are removed, when
    /// the farm (where it breaks their heaps) is not on screen.
    pub fn hammer(&mut self, ctx: &egui::Context, art: &super::farm::art::ArtSettings) {
        let progress = self.progress();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("worktree_hammer"),
        ));
        let screen = ctx.content_rect();
        let t = ctx.input(|i| i.time);
        let reduced = self.reduced_motion();
        let target = progress.map(|_| hammer::Target {
            id: "floor".into(),
            impact: pos2(screen.right() - 100.0, screen.bottom() - 28.0),
            ground: screen.bottom() - 8.0,
            px: FLOOR_TEXEL * 0.6,
        });
        self.demolisher.update(target, t, reduced, false);
        let Some(frame) = &self.demolisher.frame else {
            return;
        };
        self.demolisher
            .paint(&painter, art, |rect, (angle, pivot), alpha| {
                let mut mesh = egui::Mesh::with_texture(self.hammer.id());
                mesh.add_rect_with_uv(
                    rect,
                    egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE.gamma_multiply(alpha),
                );
                mesh.rotate(egui::emath::Rot2::from_angle(angle), pivot);
                painter.add(mesh);
            });
        if !reduced && let Some(life) = frame.phase.and_then(hammer::impact_life) {
            draw_chips(&painter, frame.target.impact, life);
        }
        if let Some((done, total)) = progress {
            painter.text(
                frame.foot - vec2(0.0, frame.height + 8.0),
                egui::Align2::CENTER_BOTTOM,
                format!("Clearing worktrees {done}/{total}"),
                egui::FontId::proportional(12.0),
                ctx.global_style().visuals.weak_text_color(),
            );
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(if reduced {
            500
        } else {
            16
        }));
    }
}

enum Action {
    Archive(String),
    ConfirmArchive,
    Remove,
    Retry,
    Close,
}

fn stage_view(
    ui: &mut egui::Ui,
    stage: &mut Stage,
    souls: &HashMap<String, usize>,
    max_height: f32,
) -> Option<Action> {
    match stage {
        Stage::Evaluating(_) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking every worktree: git status, merges, PRs, terminals, processes…");
            });
            None
        }
        Stage::Failed(e) => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Couldn't evaluate: {e}"),
            );
            ui.weak("Nothing was removed.");
            ui.horizontal(|ui| {
                if ui.button("Try again").clicked() {
                    return Some(Action::Retry);
                }
                ui.button("Close").clicked().then_some(Action::Close)
            })
            .inner
        }
        Stage::Review { plan, chosen } => review_view(ui, plan, chosen, souls),
        Stage::ArchiveConfirm { plan, id } => {
            let entry = plan.entries.iter().find(|e| &e.id == id)?;
            ui.label(format!("Archive & remove {}/{}?", entry.repo, entry.name));
            ui.label("Saves the branch bundle, uncommitted and staged changes, untracked files, and restore instructions before removing the worktree. The local branch is retained.");
            if let Some(root) = worktrees::archive::root() {
                ui.monospace(
                    worktrees::archive::destination(entry, &root)
                        .display()
                        .to_string(),
                );
                ui.weak("The timestamp is assigned when archiving starts. Nothing is pushed.");
            }
            ui.horizontal(|ui| {
                if ui.button("Confirm archive & remove").clicked() {
                    Some(Action::ConfirmArchive)
                } else if ui.button("Cancel").clicked() {
                    Some(Action::Retry)
                } else {
                    None
                }
            })
            .inner
        }
        Stage::Running { total, done, .. } => {
            ui.label(format!("Clearing worktrees… {}/{total}", done.len()));
            ui.add(egui::ProgressBar::new(
                done.len() as f32 / (*total).max(1) as f32,
            ));
            removal_list(ui, done, max_height);
            None
        }
        Stage::Finished { removals, error } => {
            ui.label(RichText::new(worktrees::summary(removals)).strong());
            if let Some(e) = error {
                ui.colored_label(ui.visuals().error_fg_color, e.as_str());
            }
            removal_list(ui, removals, max_height);
            ui.weak(format!(
                "Logged to {}",
                worktrees::default_log_path().display()
            ));
            ui.button("Check again").clicked().then_some(Action::Retry)
        }
    }
}

fn review_view(
    ui: &mut egui::Ui,
    plan: &Plan,
    chosen: &mut BTreeSet<String>,
    souls: &HashMap<String, usize>,
) -> Option<Action> {
    let removable: Vec<_> = plan.removable().collect();
    let kept: Vec<_> = plan.kept().collect();
    let freed: u64 = removable
        .iter()
        .filter(|e| chosen.contains(&e.id))
        .filter_map(|e| e.bytes)
        .sum();
    let mut archive_action = None;
    let action = egui::Panel::bottom("worktree_review_actions")
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let n = chosen.len();
                let remove = ui
                    .add_enabled(
                        n > 0,
                        egui::Button::new(
                            RichText::new(format!(
                                "Clear {n} worktree{} ({})",
                                if n == 1 { "" } else { "s" },
                                format_bytes(freed)
                            ))
                            .color(ui.visuals().error_fg_color),
                        ),
                    )
                    .on_hover_text("Runs `orca worktree rm`, or `git worktree remove` for unlisted entries; no --force")
                    .clicked();
                if remove {
                    return Some(Action::Remove);
                }
                if ui.button("Re-check").clicked() {
                    return Some(Action::Retry);
                }
                ui.button("Cancel").clicked().then_some(Action::Close)
            })
            .inner
        })
        .inner;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(format!(
                "{} linked worktrees: {} can be cleared, {} are kept (holding {}).",
                plan.entries.len(),
                removable.len(),
                kept.len(),
                format_bytes(plan.kept_bytes())
            ));
            ui.weak(
                "Active or protected worktrees stay. Idle unpushed work is archived before removal; \
                 pushed unmerged work needs Archive & remove. Notes and agent scratch directories \
                 are saved first. Every selection is checked again before removal.",
            );
            ui.add_space(4.0);
            egui::CollapsingHeader::new(format!("Clear ({})", removable.len()))
                .default_open(true)
                .show(ui, |ui| {
                    if removable.is_empty() {
                        ui.weak("Nothing to remove.");
                    }
                    for e in &removable {
                        let mut on = chosen.contains(&e.id);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .checkbox(&mut on, format!("{}/{}", e.repo, e.name))
                                .on_hover_text(&e.path)
                                .changed()
                            {
                                if on {
                                    chosen.insert(e.id.clone());
                                } else {
                                    chosen.remove(&e.id);
                                }
                            }
                            if e.unlisted {
                                ui.weak("unlisted");
                            }
                            ui.weak(e.bytes.map(format_bytes).unwrap_or_default());
                            let reasons = ui.weak(e.verdict.reasons.join("; "));
                            if (!e.verdict.notes.is_empty() || !e.verdict.scratch.is_empty())
                                && let Some(root) = worktrees::notes_root()
                            {
                                reasons.on_hover_text(format!(
                                    "Notes go to {}:\n{}",
                                    e.notes_dir(&root).display(),
                                    e.verdict.notes.iter().chain(&e.verdict.scratch).cloned().collect::<Vec<_>>().join("\n")
                                ));
                            }
                            if let Some(&n) = souls.get(&e.id) {
                                ui.weak(match n {
                                    1 => "· 1 soul will be buried".to_owned(),
                                    n => format!("· {n} souls will be buried"),
                                })
                                .on_hover_text(
                                    "The dwarves that worked here and have closed are buried in \
                                     the graveyard before the worktree is removed",
                                );
                            }
                        });
                    }
                });
            egui::CollapsingHeader::new(format!("Keep ({})", kept.len()))
                .default_open(false)
                .show(ui, |ui| {
                    for e in &kept {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("{}/{}", e.repo, e.name))
                                .on_hover_text(&e.path);
                            if e.unlisted {
                                ui.weak("unlisted");
                            }
                            ui.weak(e.size_text());
                            ui.weak(e.verdict.reasons.join("; "));
                            if e.verdict.archivable {
                                if ui.button("Archive & remove").clicked() {
                                    archive_action = Some(Action::Archive(e.id.clone()));
                                }
                            } else {
                                ui.weak("Cannot archive")
                                    .on_hover_text(e.verdict.archive_blockers.join("; "));
                            }
                        });
                    }
                });
            if !plan.orphans.is_empty() {
                egui::CollapsingHeader::new(format!(
                    "Folders without git registration ({}, not touched)",
                    plan.orphans.len()
                ))
                .default_open(false)
                .show(ui, |ui| {
                    for p in &plan.orphans {
                        ui.weak(p);
                    }
                });
            }
        });
    archive_action.or(action)
}

fn removal_list(ui: &mut egui::Ui, removals: &[Removal], max_height: f32) {
    egui::ScrollArea::vertical()
        .max_height((max_height - 120.0).max(0.0))
        .auto_shrink([false, true])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for r in removals {
                if let Some(path) = &r.archive_path {
                    ui.weak(format!("Archive: {path}"));
                }
                let name = format!("{}/{}", r.repo, r.name);
                match &r.outcome {
                    Outcome::Removed => {
                        ui.label(format!(
                            "✓ {name} {}",
                            r.bytes.map(format_bytes).unwrap_or_default()
                        ));
                    }
                    Outcome::Skipped { reasons } => {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!("kept {name}: {}", reasons.join("; ")),
                        );
                    }
                    Outcome::Failed { error } => {
                        ui.colored_label(ui.visuals().error_fg_color, format!("✗ {name}: {error}"));
                    }
                }
            }
        });
}

/// Stone chips from a single hammer impact.
fn draw_chips(painter: &egui::Painter, tip: egui::Pos2, life: f32) {
    let chip = Color32::from_rgb(0x93, 0x95, 0x8c);
    for i in 0..8 {
        let seed = (i as f32 * 2.3).sin();
        let at = tip
            + vec2(
                6.0 + life * (20.0 + seed * 8.0),
                -life * 14.0 + life * life * 22.0,
            );
        let alpha = ((1.0 - life) * 200.0) as u8;
        painter.rect_filled(
            egui::Rect::from_center_size(at, Vec2::splat(2.5)),
            0.0,
            Color32::from_rgba_unmultiplied(chip.r(), chip.g(), chip.b(), alpha),
        );
    }
}

/// macOS "Reduce motion" (System Settings → Accessibility → Display).
fn system_reduces_motion() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests;
