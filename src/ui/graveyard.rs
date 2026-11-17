//! The Graveyard window: the dead newest first, with search and a repo filter, and the selected
//! dwarf's eulogy, the facts of its life and what can be done with its ghost. Like the Ledger it
//! is a modal over the workspace, so the dock and the selection stay as they were.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{self, RichText, Ui};
use serde_json::Value;

use crate::control::{ControlError, ErrorCode};
use crate::graveyard::api::{GraveyardReply, GraveyardRequest, Summoner, summoned_text};
use crate::graveyard::manifest::Manifest;
use crate::graveyard::summon::{
    self, LiveEnv, Mode, SummonArgs, SummonLaunch, SummonPlan, WorktreeStep,
};
use crate::graveyard::watch::{self, Grave, Plot};
use crate::graveyard::{
    Consultation, EulogyState, Graveyard, IndexEntry, Restore, Role, Runner, Sources,
};

/// The longest kickoff line shown as the dwarf's task.
const TASK_CHARS: usize = 200;
const LIST_WIDTH: f32 = 290.0;

/// What the window shows of the selected ghost, read off the UI thread.
#[derive(Debug, Clone)]
struct Detail {
    ghost_id: String,
    facts: Vec<(&'static str, String)>,
    eulogy: Option<String>,
}

type Outcome = (u64, Result<Option<Detail>, String>);

struct Worker {
    tx: Sender<(u64, String)>,
    rx: Receiver<Outcome>,
}

impl Worker {
    fn start(ctx: egui::Context, graveyard: Graveyard) -> std::io::Result<Self> {
        let (tx, jobs) = unbounded::<(u64, String)>();
        let (results, rx) = unbounded();
        std::thread::Builder::new()
            .name("graveyard-window".into())
            .spawn(move || {
                while let Ok((mut id, mut ghost)) = jobs.recv() {
                    // Only the newest selection matters.
                    while let Ok(next) = jobs.try_recv() {
                        (id, ghost) = next;
                    }
                    let result = load(&graveyard, &ghost).map_err(|e| format!("{e:#}"));
                    if results.send((id, result)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self { tx, rx })
    }
}

fn load(graveyard: &Graveyard, ghost_id: &str) -> anyhow::Result<Option<Detail>> {
    let Some(ghost) = graveyard.get(ghost_id)? else {
        return Ok(None);
    };
    Ok(Some(Detail {
        ghost_id: ghost_id.to_owned(),
        eulogy: watch::eulogy(&ghost.dir),
        facts: facts(&ghost.manifest),
    }))
}

/// What the window asks of a ghost, each on a thread of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Consult,
    Pin,
    Forget,
    /// A summon's dry run or real run.
    Summon,
}

type Acted = (String, Act, Result<GraveyardReply, ControlError>);

/// Delivers an outcome even when the act unwinds, so its buttons can be used again.
struct ActReply {
    tx: Sender<Acted>,
    ctx: egui::Context,
    outcome: Option<Acted>,
}

impl Drop for ActReply {
    fn drop(&mut self) {
        if let Some(outcome) = self.outcome.take() {
            let _ = self.tx.send(outcome);
            self.ctx.request_repaint();
        }
    }
}

/// Hands a prepared summon to the app and waits for the spawn's outcome, on an act's thread.
pub type SummonSpawn = Arc<dyn Fn(SummonLaunch) -> Result<Value, ControlError> + Send + Sync>;

/// What the window's acts run against.
#[derive(Clone)]
pub struct ActEnv {
    pub sources: Sources,
    pub env: Arc<dyn summon::Env + Send>,
    /// `None` without the app: only dry runs work.
    pub spawn: Option<SummonSpawn>,
}

impl ActEnv {
    /// The real session dirs and Orca, summoning through `spawn`.
    pub fn live(spawn: SummonSpawn) -> Self {
        Self {
            sources: Sources::from_env(),
            env: Arc::new(LiveEnv),
            spawn: Some(spawn),
        }
    }
}

/// Over a new plan when the confirmed one was refused because it had changed.
const PLAN_CHANGED: &str = "The plan changed since you confirmed it, so nothing was done. This \
                            is the new plan; confirm again to summon.";
/// Over the same plan when the confirmed one was refused anyway: another summon held the ghost.
const SUMMONED_ALREADY: &str = "Nothing was done: this ghost was being summoned already. Check \
                                the hold before confirming again.";

/// A summon from the window: its dry run, the plan waiting for confirmation, then the real run.
#[derive(Debug)]
struct Summon {
    ghost_id: String,
    mode: Mode,
    /// The request for the dwarf, as typed.
    request: String,
    stage: Stage,
    /// Scroll the panel into view next frame: a plan or a failure just came in.
    reveal: bool,
}

#[derive(Debug)]
enum Stage {
    /// The dry run is running; after a refused real run, with that run's digest.
    Planning {
        args: SummonArgs,
        refused: Option<String>,
    },
    /// The plan `args` made, waiting for confirmation.
    Plan {
        args: SummonArgs,
        plan: Box<SummonPlan>,
        note: Option<String>,
    },
    /// The confirmed plan being carried out.
    Summoning { plan: Box<SummonPlan> },
    /// Planning failed and may be tried again, or a real run failed and may have started a
    /// dwarf anyway.
    Failed { error: String, may_retry: bool },
}

/// What a summon's reply asks of the window.
#[derive(Debug, PartialEq)]
enum Next {
    DryRun(SummonArgs),
    Summoned(SummonResult),
    Failed(SummonResult),
}

/// How a real summon from the window went, for the app to select and announce.
#[derive(Debug, Clone, PartialEq)]
pub struct SummonResult {
    /// The new dwarf's terminal; `None` when the summon failed.
    pub handle: Option<String>,
    pub text: String,
    /// Summoned, its prompt seen starting and its rising recorded.
    pub ok: bool,
}

impl SummonResult {
    /// From a real summon's reply (the JSON of [`GraveyardReply::Summoned`]).
    fn of(reply: &Value) -> Self {
        Self {
            handle: reply["handle"].as_str().map(str::to_owned),
            text: summoned_text(reply),
            ok: reply["verified"] == true && reply["problems"].as_array().is_none_or(Vec::is_empty),
        }
    }
}

impl Summon {
    /// A summon of `ghost_id` by `mode` with `request`, and the args for its dry run.
    fn start(ghost_id: String, mode: Mode, request: String) -> (Self, SummonArgs) {
        let args = SummonArgs::dry_run(&ghost_id, mode, &request);
        let summon = Self {
            ghost_id,
            mode,
            request,
            stage: Stage::Planning {
                args: args.clone(),
                refused: None,
            },
            reveal: false,
        };
        (summon, args)
    }

    /// Plans again for the request as typed; returns the args for the dry run.
    fn plan_again(&mut self, refused: Option<String>) -> SummonArgs {
        let args = SummonArgs::dry_run(&self.ghost_id, self.mode, &self.request);
        self.stage = Stage::Planning {
            args: args.clone(),
            refused,
        };
        args
    }

    fn fail(&mut self, error: String, may_retry: bool) {
        self.reveal = true;
        self.stage = Stage::Failed { error, may_retry };
    }

    /// Whether the plan shown was made with the request as typed.
    fn planned(&self) -> bool {
        matches!(&self.stage, Stage::Plan { args, .. }
            if *args == SummonArgs::dry_run(&self.ghost_id, self.mode, &self.request))
    }

    /// The plan Confirm would carry out: made with the request as typed and not blocked.
    fn confirmable(&self) -> Option<(&SummonArgs, &SummonPlan)> {
        match &self.stage {
            Stage::Plan { args, plan, .. } if self.planned() && plan.blocked.is_none() => {
                Some((args, plan))
            }
            _ => None,
        }
    }

    /// Confirms the plan shown: the real run's args, the dry run's plus its digest.
    fn confirm(&mut self) -> Option<SummonArgs> {
        let (args, plan) = self.confirmable()?;
        let args = SummonArgs {
            dry_run: false,
            plan_digest: Some(plan.plan_digest.clone()),
            ..args.clone()
        };
        let plan = Box::new(plan.clone());
        self.stage = Stage::Summoning { plan };
        Some(args)
    }

    /// Takes a dry or real run's reply. A refused real run is never retried: it is planned
    /// again, to be confirmed again. Any other failed real run may have got as far as a
    /// terminal, so it isn't offered again here.
    fn replied(&mut self, reply: Result<GraveyardReply, ControlError>) -> Option<Next> {
        let reply = match reply {
            Ok(GraveyardReply::Summoned { result, .. }) if !result.is_object() => Err(
                ControlError::failed("the spawn returned a non-object result"),
            ),
            reply => reply,
        };
        match (&self.stage, reply) {
            (Stage::Planning { args, refused }, Ok(GraveyardReply::SummonPlan(plan))) => {
                let note = refused.as_ref().map(|digest| {
                    if *digest == plan.plan_digest {
                        SUMMONED_ALREADY
                    } else {
                        PLAN_CHANGED
                    }
                    .to_owned()
                });
                self.reveal = true;
                self.stage = Stage::Plan {
                    args: args.clone(),
                    plan,
                    note,
                };
                None
            }
            (Stage::Planning { .. }, reply) => {
                let error = match reply {
                    Err(e) => format!("Couldn't plan the summon: {}", e.message),
                    Ok(other) => format!("Unexpected reply: {}", other.text()),
                };
                self.fail(error, true);
                None
            }
            (Stage::Summoning { .. }, Ok(reply @ GraveyardReply::Summoned { .. })) => {
                Some(Next::Summoned(SummonResult::of(&reply.json())))
            }
            (Stage::Summoning { plan }, Err(e)) if e.code == ErrorCode::Refused => {
                let confirmed = plan.plan_digest.clone();
                Some(Next::DryRun(self.plan_again(Some(confirmed))))
            }
            (Stage::Summoning { .. }, reply) => {
                let error = match reply {
                    Err(e) if e.code == ErrorCode::Timeout => "No answer from the app in time: \
                                                               the dwarf may still be starting."
                        .to_owned(),
                    Err(e) => format!("The summon failed: {}", e.message),
                    Ok(other) => format!("Unexpected reply: {}", other.text()),
                };
                let error =
                    format!("{error}\nCheck the hold before summoning it again: it may be up.");
                self.fail(error.clone(), false);
                Some(Next::Failed(SummonResult {
                    handle: None,
                    text: error,
                    ok: false,
                }))
            }
            // No act runs in these stages.
            (Stage::Plan { .. } | Stage::Failed { .. }, _) => None,
        }
    }
}

/// The question box under a ghost, and its answer.
#[derive(Debug, Default)]
struct Consulting {
    ghost_id: String,
    question: String,
    answer: Option<Result<Consultation, String>>,
}

/// One dead dwarf's row in the list, laid out once per change to the graveyard.
#[derive(Debug, Clone)]
struct Row {
    ghost_id: String,
    repo: Option<String>,
    name: String,
    line: String,
    /// What a search looks in, lowercased: name, label, repo, branch, ending, summary and the
    /// eulogy's first line.
    search: String,
}

impl Row {
    fn of(grave: &Grave) -> Self {
        let e = &grave.entry;
        let search = [
            Some(grave.name()),
            Some(e.label.as_str()),
            e.repo.as_deref(),
            e.branch.as_deref(),
            Some(grave.ending.label()),
            Some(e.summary.as_str()),
            grave.eulogy_line.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
        Self {
            ghost_id: e.ghost_id.clone(),
            repo: e.repo.clone(),
            name: grave.name().to_owned(),
            line: row_line(grave),
            search,
        }
    }
}

/// The rows holding every word of `query`, ignoring case, in `repo` when one is picked.
fn filter<'a>(rows: &'a [Row], query: &str, repo: Option<&str>) -> Vec<&'a Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    rows.iter()
        .filter(|r| repo.is_none_or(|repo| r.repo.as_deref() == Some(repo)))
        .filter(|r| words.iter().all(|w| r.search.contains(w.as_str())))
        .collect()
}

/// `ms` in local time, laid out by the strftime `format`; "?" when out of range.
pub(crate) fn local_time(ms: i64, format: &str) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| "?".to_owned(),
        |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime(format)
                .to_string()
        },
    )
}

/// The second line of a row: label (when it isn't the name), repo, day of death and ending.
fn row_line(grave: &Grave) -> String {
    let e = &grave.entry;
    let mut parts: Vec<String> = Vec::new();
    if grave.name() != e.label {
        parts.push(e.label.clone());
    }
    if let Some(repo) = &e.repo {
        parts.push(repo.clone());
    }
    parts.push(local_time(e.died_at_ms, "%-d %b %Y"));
    parts.push(grave.ending.label().to_owned());
    if e.pinned {
        parts.push("pinned".into());
    }
    parts.join(" · ")
}

/// How long the dwarf lived: from the start of its first own session to its death.
fn lifetime(manifest: &Manifest) -> Option<String> {
    let born = manifest
        .sessions
        .iter()
        .filter(|s| s.role != Role::Lineage)
        .filter_map(|s| s.first_ts.as_deref())
        .filter_map(|ts| ts.parse::<jiff::Timestamp>().ok())
        .min()?;
    let lived = manifest.death.at_ms.saturating_sub(born.as_millisecond());
    (lived >= 0).then(|| crate::quota::format_duration(lived))
}

/// The dwarf's task: the kickoff's first line after the "You are …" greeting most briefs open
/// with.
fn task(kickoff: &str) -> Option<&str> {
    let mut lines = kickoff.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    Some(
        lines
            .next()
            .filter(|_| first.starts_with("You are "))
            .unwrap_or(first),
    )
}

/// The epitaph facts under the eulogy, as (label, value) lines; empty values are left out.
fn facts(manifest: &Manifest) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(task) = manifest.kickoff.as_deref().and_then(task) {
        out.push(("Task", crate::finish::clip(task, TASK_CHARS)));
    }
    if let Some(branch) = &manifest.worktree.branch {
        out.push(("Branch", branch.clone()));
    }
    let links = &manifest.links;
    for (label, list) in [
        ("PRs", &links.prs),
        ("Beads", &links.beads),
        ("Ledger notes", &links.ledger_notes),
    ] {
        if !list.is_empty() {
            out.push((label, list.join(", ")));
        }
    }
    if let Some(finish) = &manifest.death.finish
        && !finish.summary.is_empty()
    {
        out.push(("Finish", finish.summary.clone()));
    }
    if let Some(lived) = lifetime(manifest) {
        out.push(("Lived", lived));
    }
    out
}

pub struct GraveyardModal {
    root: Option<PathBuf>,
    /// Open at this ghost next frame (`Some(None)`: open where it was).
    requested: Option<Option<String>>,
    open: bool,
    previous_focus: Option<egui::Id>,
    query: String,
    repo: Option<String>,
    selected: Option<String>,
    detail: Option<Detail>,
    /// The list's rows, for the plot they were laid out from.
    rows: Option<(Arc<Plot>, Vec<Row>, BTreeSet<String>)>,
    /// The index line of the ghost last sent to the reader: a changed line (its eulogy written,
    /// say) is read again.
    loaded: Option<IndexEntry>,
    /// Opened on first use.
    graveyard: Option<Graveyard>,
    worker: Option<Worker>,
    generation: u64,
    busy: bool,
    error: Option<String>,
    acts: (Sender<Acted>, Receiver<Acted>),
    /// Asks still running, by ghost.
    running: Vec<(String, Act)>,
    recovery_busy: bool,
    consulting: Option<Consulting>,
    /// The ghost whose Forget waits for confirmation, and whether its epitaph is kept.
    forgetting: Option<(String, bool)>,
    /// How the last pin or forget went.
    notice: Option<String>,
    acting: ActEnv,
    summon: Option<Summon>,
    /// How the last real summon went, until the app takes it.
    summon_result: Option<SummonResult>,
}

impl GraveyardModal {
    /// A window reading ghosts from the graveyard at `root`, its acts run against `acting`.
    pub fn new(root: Option<PathBuf>, acting: ActEnv) -> Self {
        Self {
            root,
            requested: None,
            open: false,
            previous_focus: None,
            query: String::new(),
            repo: None,
            selected: None,
            detail: None,
            rows: None,
            loaded: None,
            graveyard: None,
            worker: None,
            generation: 0,
            busy: false,
            error: None,
            acts: unbounded(),
            running: Vec::new(),
            recovery_busy: false,
            consulting: None,
            forgetting: None,
            notice: None,
            acting,
            summon: None,
            summon_result: None,
        }
    }

    /// How the last real summon went, until the app takes it.
    pub fn take_summon_result(&mut self) -> Option<SummonResult> {
        self.summon_result.take()
    }

    /// Opens the window, at `ghost` when one is given.
    pub fn request(&mut self, ghost: Option<String>) {
        self.requested = Some(ghost);
    }

    pub fn is_summoning(&self) -> bool {
        self.running.iter().any(|(_, act)| *act == Act::Summon)
    }

    pub fn set_recovery_busy(&mut self, busy: bool) {
        self.recovery_busy = busy;
    }

    pub fn is_open(&self) -> bool {
        self.open || self.requested.is_some()
    }

    pub fn show_modal(&mut self, ctx: &egui::Context, plot: &Arc<Plot>) {
        // Read while closed too, so a summon finishing after Esc still lands.
        self.receive_acts(ctx);
        if let Some(ghost) = self.requested.take() {
            if !self.open {
                self.previous_focus = ctx.memory(|m| m.focused());
            }
            self.open = true;
            if let Some(ghost) = ghost {
                // A clicked stone is shown even when the filters would hide it.
                self.query.clear();
                self.repo = None;
                self.select(ghost);
            }
        }
        if !self.open {
            return;
        }
        self.receive();
        if self.selected.is_none()
            && let Some(first) = plot.graves.first()
        {
            self.select(first.entry.ghost_id.clone());
        }
        self.load(ctx, plot);
        let size =
            (ctx.content_rect().size() - egui::vec2(48.0, 48.0)).min(egui::vec2(1000.0, 720.0));
        let modal = egui::Modal::new(egui::Id::new("graveyard-modal")).show(ctx, |ui| {
            ui.set_width(size.x.max(260.0));
            ui.set_height(size.y.max(220.0));
            ui.horizontal(|ui| {
                ui.heading("Graveyard");
                ui.weak(match plot.graves.len() {
                    1 => "1 dwarf rests here".to_owned(),
                    n => format!("{n} dwarves rest here"),
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close  Esc").clicked() {
                        ui.close();
                    }
                });
            });
            ui.separator();
            self.body(ui, plot);
        });
        if modal.should_close() {
            self.close(ctx);
        }
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        ctx.memory_mut(|m| {
            if let Some(id) = self.previous_focus.take() {
                m.request_focus(id);
            }
        });
    }

    fn body(&mut self, ui: &mut Ui, plot: &Arc<Plot>) {
        let height = ui.available_height();
        let narrow = ui.available_width() < 2.2 * LIST_WIDTH;
        let list_width = if narrow {
            ui.available_width()
        } else {
            LIST_WIDTH
        };
        let mut picked = None;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(list_width, if narrow { height * 0.4 } else { height }),
                egui::Layout::top_down(egui::Align::Min),
                |ui| picked = self.list(ui, plot),
            );
            if !narrow {
                ui.separator();
                ui.vertical(|ui| self.details(ui, plot));
            }
        });
        if narrow {
            ui.separator();
            self.details(ui, plot);
        }
        if let Some(ghost) = picked {
            self.select(ghost);
        }
    }

    /// The search, the repo filter and the dead; returns a ghost clicked this frame.
    fn list(&mut self, ui: &mut Ui, plot: &Arc<Plot>) -> Option<String> {
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Search the dead")
                .desired_width(f32::INFINITY),
        );
        if self
            .rows
            .as_ref()
            .is_none_or(|(of, _, _)| !Arc::ptr_eq(of, plot))
        {
            let rows = plot.graves.iter().map(Row::of).collect();
            let repos = plot
                .graves
                .iter()
                .filter_map(|g| g.entry.repo.clone())
                .collect();
            self.rows = Some((plot.clone(), rows, repos));
        }
        let (_, rows, repos) = self.rows.as_ref()?;
        egui::ComboBox::from_id_salt("graveyard-repo")
            .selected_text(self.repo.as_deref().unwrap_or("All repos"))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.repo, None, "All repos");
                for repo in repos {
                    ui.selectable_value(&mut self.repo, Some(repo.clone()), repo);
                }
            });
        ui.add_space(4.0);
        let shown = filter(rows, &self.query, self.repo.as_deref());
        let mut picked = None;
        if rows.is_empty() {
            ui.weak("No one is buried here yet. A dwarf is buried when it is closed.");
        } else if shown.is_empty() {
            ui.weak("No one matches.");
        }
        // Two truncated lines a row, so only the rows in view are laid out.
        let row_height = 2.0 * ui.text_style_height(&egui::TextStyle::Button)
            + 2.0 * ui.spacing().button_padding.y;
        egui::ScrollArea::vertical()
            .id_salt("graveyard-list")
            .auto_shrink([false, false])
            .show_rows(ui, row_height, shown.len(), |ui, range| {
                for row in &shown[range] {
                    let selected = self.selected.as_ref() == Some(&row.ghost_id);
                    if row_ui(ui, row, selected, row_height).clicked() {
                        picked = Some(row.ghost_id.clone());
                    }
                }
            });
        picked
    }

    /// The selected dwarf: its eulogy, the facts of its life and the buttons.
    fn details(&mut self, ui: &mut Ui, plot: &Plot) {
        let Some(grave) = self.selected.as_deref().and_then(|id| plot.get(id)) else {
            ui.weak("Pick a dwarf to read its eulogy.");
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("graveyard-detail")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(RichText::new(grave.name()).heading().strong());
                ui.weak(row_line(grave));
                ui.add_space(8.0);
                let detail = self
                    .detail
                    .as_ref()
                    .filter(|d| d.ghost_id == grave.entry.ghost_id);
                match (detail.and_then(|d| d.eulogy.as_deref()), grave.entry.eulogy) {
                    (Some(eulogy), _) => {
                        crate::ui::chat::markdown(ui, eulogy, &|_| false);
                    }
                    (None, EulogyState::Pending) => {
                        ui.label(RichText::new("A eulogy is being written…").italics());
                        ui.weak(&grave.entry.summary);
                    }
                    (None, _) => {
                        ui.label(&grave.entry.summary);
                    }
                }
                ui.add_space(8.0);
                match detail {
                    Some(detail) => {
                        egui::Grid::new("graveyard-facts")
                            .num_columns(2)
                            .spacing([12.0, 4.0])
                            .show(ui, |ui| {
                                for (label, value) in &detail.facts {
                                    ui.weak(*label);
                                    ui.add(egui::Label::new(value.as_str()).wrap());
                                    ui.end_row();
                                }
                            });
                    }
                    None if self.busy => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("Reading the epitaph…");
                        });
                    }
                    None => {}
                }
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.add_space(10.0);
                self.actions(ui, grave);
            });
    }

    /// What can be done with the ghost: Resurrect, Séance, Consult, Pin and Forget.
    fn actions(&mut self, ui: &mut Ui, grave: &Grave) {
        let id = grave.entry.ghost_id.clone();
        let running = |act| self.running.iter().any(|(g, a)| *g == id && *a == act);
        let (consulting, pinning, forgetting) = (
            running(Act::Consult),
            running(Act::Pin),
            running(Act::Forget),
        );
        // One summon at a time; a real run holds it until the app's spawn answers.
        let summoning = self.recovery_busy || self.is_summoning();
        let summoning_this = running(Act::Summon);
        let mut asked = None;
        let mut cancelled = false;
        let mut summon = None;
        ui.horizontal_wrapped(|ui| {
            for (mode, label, hover) in [
                (
                    Mode::Resurrect,
                    "Resurrect…",
                    "Bring it back as a new session in a new terminal; the plan is shown first",
                ),
                (
                    Mode::Seance,
                    "Séance…",
                    "Start a fresh dwarf briefed from its eulogy and epitaph; the plan is shown \
                     first",
                ),
            ] {
                if ui
                    .add_enabled(!summoning, egui::Button::new(label))
                    .on_hover_text(hover)
                    .on_disabled_hover_text("A summon is under way")
                    .clicked()
                {
                    summon = Some(mode);
                }
            }
            if ui
                .button("Consult…")
                .on_hover_text("Ask the ghost a question from its own memory; nothing is spawned")
                .clicked()
            {
                self.consulting = Some(Consulting {
                    ghost_id: id.clone(),
                    ..Consulting::default()
                });
            }
            let pinned = grave.entry.pinned;
            if ui
                .add_enabled(
                    !pinning,
                    egui::Button::new(if pinned { "Unpin" } else { "Pin" }),
                )
                .on_hover_text("A pinned ghost's soul is never pruned")
                .clicked()
            {
                asked = Some((
                    Act::Pin,
                    GraveyardRequest::Pin {
                        ghost_id: id.clone(),
                        pinned: !pinned,
                    },
                ));
            }
            if ui
                .add_enabled(!forgetting && !summoning_this, egui::Button::new("Forget…"))
                .on_disabled_hover_text("Not while it is being forgotten or summoned")
                .clicked()
            {
                self.forgetting = Some((id.clone(), true));
            }
        });
        if let Some((ghost, keep_epitaph)) = self.forgetting.as_mut().filter(|(g, _)| *g == id) {
            ui.group(|ui| {
                ui.label(format!(
                    "Forget {}? Its soul, the session files, is deleted for good: it can't be \
                     resurrected or consulted again.",
                    grave.name()
                ));
                let mut everything = !*keep_epitaph;
                ui.checkbox(&mut everything, "Forget the epitaph and eulogy too");
                *keep_epitaph = !everything;
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !forgetting && !summoning_this,
                            egui::Button::new(
                                RichText::new("Forget").color(ui.visuals().error_fg_color),
                            ),
                        )
                        .clicked()
                    {
                        asked = Some((
                            Act::Forget,
                            GraveyardRequest::Forget {
                                ghost_id: ghost.clone(),
                                keep_epitaph: *keep_epitaph,
                            },
                        ));
                    }
                    cancelled = ui.button("Cancel").clicked();
                });
            });
        }
        if cancelled || matches!(asked, Some((Act::Forget, _))) {
            self.forgetting = None;
        }
        if let Some(c) = self.consulting.as_mut().filter(|c| c.ghost_id == id) {
            ui.group(|ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut c.question)
                        .char_limit(crate::graveyard::api::MAX_QUESTION)
                        .hint_text("Ask the ghost something it would remember")
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    let ready = !consulting && !c.question.trim().is_empty();
                    if ui.add_enabled(ready, egui::Button::new("Ask")).clicked() {
                        c.answer = None;
                        asked = Some((
                            Act::Consult,
                            GraveyardRequest::Consult {
                                ghost_id: id.clone(),
                                question: c.question.trim().to_owned(),
                                model: None,
                            },
                        ));
                    }
                    if consulting {
                        ui.spinner();
                        ui.weak("The ghost is remembering… this can take a few minutes.");
                    }
                });
                match &c.answer {
                    Some(Ok(answer)) => consultation(ui, answer),
                    Some(Err(e)) => {
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                    None => {}
                }
            });
        }
        if let Some(mode) = summon {
            // A request typed for this ghost carries over to the new plan.
            let request = self
                .summon
                .take()
                .filter(|s| s.ghost_id == id)
                .map(|s| s.request)
                .unwrap_or_default();
            let (started, args) = Summon::start(id.clone(), mode, request);
            self.summon = Some(started);
            asked = Some((Act::Summon, GraveyardRequest::Summon(args)));
        }
        if let Some(s) = self.summon.as_mut().filter(|s| s.ghost_id == id) {
            let args = match summon_ui(ui, s, grave.name(), self.recovery_busy) {
                Some(Choice::Confirm) if !self.recovery_busy => s.confirm(),
                Some(Choice::PlanAgain) if !self.recovery_busy => Some(s.plan_again(None)),
                Some(Choice::Cancel) => {
                    self.summon = None;
                    None
                }
                _ => None,
            };
            if let Some(args) = args {
                asked = Some((Act::Summon, GraveyardRequest::Summon(args)));
            }
        }
        if let Some(notice) = &self.notice {
            ui.weak(notice);
        }
        if let Some((act, request)) = asked {
            self.act(ui.ctx(), &id, act, request);
        }
    }

    /// Selects `ghost`; picking it again reads it again.
    fn select(&mut self, ghost: String) {
        if self.selected.as_ref() != Some(&ghost) {
            self.notice = None;
        }
        self.selected = Some(ghost);
        self.loaded = None;
        self.error = None;
    }

    /// Sends the selected ghost to the reader unless it was read at its current index line.
    fn load(&mut self, ctx: &egui::Context, plot: &Plot) {
        let Some(grave) = self.selected.as_deref().and_then(|id| plot.get(id)) else {
            return;
        };
        if self.loaded.as_ref() == Some(&grave.entry) {
            return;
        }
        self.loaded = Some(grave.entry.clone());
        let ghost = grave.entry.ghost_id.clone();
        let Some(graveyard) = self.graveyard() else {
            return;
        };
        if self.worker.is_none() {
            match Worker::start(ctx.clone(), graveyard) {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => {
                    self.error = Some(format!("Could not read the graveyard: {e}"));
                    return;
                }
            }
        }
        self.generation += 1;
        self.busy = true;
        if self
            .worker
            .as_ref()
            .is_none_or(|w| w.tx.send((self.generation, ghost)).is_err())
        {
            self.busy = false;
            self.error = Some("The graveyard reader stopped".into());
        }
    }

    /// The graveyard, opened on first use; `None` (with an error shown) when it can't be.
    fn graveyard(&mut self) -> Option<Graveyard> {
        if self.graveyard.is_none() {
            let root = self.root.clone()?;
            match Graveyard::open(root) {
                Ok(graveyard) => self.graveyard = Some(graveyard),
                Err(e) => self.error = Some(format!("Could not read the graveyard: {e:#}")),
            }
        }
        self.graveyard.clone()
    }

    /// Runs `request` for `ghost` on a thread of its own, as the control method would; a real
    /// summon waits there for the app's spawn.
    fn act(&mut self, ctx: &egui::Context, ghost: &str, act: Act, request: GraveyardRequest) {
        if act == Act::Summon {
            self.forgetting = None;
        }
        self.running.push((ghost.to_owned(), act));
        let started = match self.graveyard() {
            None => Err("the graveyard can't be read".to_owned()),
            Some(graveyard) => {
                let (tx, ctx, acting) = (self.acts.0.clone(), ctx.clone(), self.acting.clone());
                let ghost = ghost.to_owned();
                std::thread::Builder::new()
                    .name("graveyard-act".into())
                    .spawn(move || {
                        let mut reply = ActReply {
                            tx,
                            ctx,
                            outcome: Some((
                                ghost.clone(),
                                act,
                                Err(ControlError::failed("the act thread panicked")),
                            )),
                        };
                        let summoner = Summoner {
                            env: &*acting.env,
                            spawn: acting.spawn.as_deref().map(|s| s as _),
                            deadline: None,
                        };
                        let sources = &acting.sources;
                        let result =
                            request.run_in(&graveyard, sources, Runner::from_env, &summoner);
                        reply.outcome = Some((ghost, act, result));
                    })
                    .map(drop)
                    .map_err(|e| format!("the act's thread didn't start: {e}"))
            }
        };
        if let Err(e) = started {
            let _ = self
                .acts
                .0
                .send((ghost.to_owned(), act, Err(ControlError::failed(e))));
        }
    }

    /// Takes the replies of finished asks; the window closes once its summon is carried out.
    fn receive_acts(&mut self, ctx: &egui::Context) {
        while let Ok((ghost, act, reply)) = self.acts.1.try_recv() {
            self.running.retain(|(g, a)| !(g == &ghost && *a == act));
            match (act, reply) {
                (Act::Consult, reply) => {
                    if let Some(c) = self.consulting.as_mut().filter(|c| c.ghost_id == ghost) {
                        c.answer = Some(match reply {
                            Ok(GraveyardReply::Consult(answer)) => Ok(answer),
                            Ok(other) => Err(format!("Unexpected reply: {}", other.text())),
                            Err(e) => Err(e.to_string()),
                        });
                    }
                }
                (Act::Pin, Ok(_)) => self.notice = None,
                (Act::Forget, Ok(_)) => self.notice = Some("Forgotten.".into()),
                (Act::Pin, Err(e)) => self.notice = Some(format!("Could not pin: {e}")),
                (Act::Forget, Err(e)) => self.notice = Some(format!("Could not forget: {e}")),
                (Act::Summon, reply) => {
                    // A new summon waits for the running one, so this reply is the current
                    // summon's, or one cancelled while planning.
                    match self.summon.as_mut().and_then(|s| s.replied(reply)) {
                        Some(Next::DryRun(args)) => {
                            self.act(ctx, &ghost, Act::Summon, GraveyardRequest::Summon(args));
                        }
                        Some(Next::Summoned(result)) => {
                            self.summon = None;
                            self.summon_result = Some(result);
                            if self.open {
                                self.close(ctx);
                            }
                        }
                        Some(Next::Failed(result)) => self.summon_result = Some(result),
                        None => {}
                    }
                }
            }
        }
    }

    fn receive(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        while let Ok((id, result)) = worker.rx.try_recv() {
            if id != self.generation {
                continue;
            }
            self.busy = false;
            match result {
                Ok(detail) => self.detail = detail,
                Err(e) => self.error = Some(e),
            }
        }
    }
}

/// One row of the list: the name over its details, each cut to the row's width.
fn row_ui(ui: &mut Ui, row: &Row, selected: bool, height: f32) -> egui::Response {
    let size = egui::vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &row.name)
    });
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter()
                .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                visuals.corner_radius,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        let pad = ui.spacing().button_padding;
        let weak = if selected {
            visuals.text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        let mut at = rect.left_top() + pad;
        for (text, color) in [(&row.name, visuals.text_color()), (&row.line, weak)] {
            let galley = egui::WidgetText::from(text.as_str()).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                rect.width() - 2.0 * pad.x,
                egui::TextStyle::Button,
            );
            let height = galley.size().y;
            ui.painter().galley(at, galley, color);
            at.y += height;
        }
    }
    response
}

/// What the summon panel's buttons ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Confirm,
    PlanAgain,
    Cancel,
}

/// The summon panel: the plan with the request for the dwarf and Confirm, or how the summon
/// stands.
fn summon_ui(ui: &mut Ui, summon: &mut Summon, name: &str, recovery_busy: bool) -> Option<Choice> {
    let mut choice = None;
    let planned = summon.planned();
    let can_confirm = !recovery_busy && summon.confirmable().is_some();
    let mode = summon.mode;
    let error = ui.visuals().error_fg_color;
    let panel = ui.group(|ui| {
        ui.set_width(ui.available_width());
        match &summon.stage {
            Stage::Planning { .. } => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Planning the summon; nothing is changed yet…");
                });
            }
            Stage::Plan { plan, note, .. } => {
                if let Some(note) = note {
                    ui.colored_label(ui.visuals().warn_fg_color, note);
                }
                plan_view(ui, plan);
                ui.weak("Nothing has been changed yet.");
                ui.add_space(6.0);
                ui.label(RichText::new("Request for the dwarf").strong());
                ui.add(
                    egui::TextEdit::multiline(&mut summon.request)
                        .char_limit(crate::graveyard::api::MAX_QUESTION)
                        .hint_text(
                            "Optional: what it should do first. Without one it reports where it \
                             left off and waits.",
                        )
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    let label = match mode {
                        Mode::Resurrect => format!("Resurrect {name}"),
                        Mode::Seance => "Hold the séance".to_owned(),
                    };
                    let why = if recovery_busy {
                        "A recovery batch is under way".to_owned()
                    } else {
                        match &plan.blocked {
                            Some(why) => format!("Can't summon: {why}"),
                            None => "The request changed: update the plan first".to_owned(),
                        }
                    };
                    let confirm = ui
                        .add_enabled(
                            can_confirm,
                            egui::Button::new(RichText::new(label).strong()),
                        )
                        .on_hover_text("Carries out the plan above")
                        .on_disabled_hover_text(why);
                    if confirm.clicked() {
                        choice = Some(Choice::Confirm);
                    }
                    let replan = if !planned {
                        Some("Update the plan")
                    } else {
                        plan.blocked.as_ref().map(|_| "Plan again")
                    };
                    if let Some(replan) = replan
                        && ui
                            .add_enabled(!recovery_busy, egui::Button::new(replan))
                            .clicked()
                    {
                        choice = Some(Choice::PlanAgain);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(Choice::Cancel);
                    }
                });
            }
            Stage::Summoning { plan, .. } => {
                plan_view(ui, plan);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(match mode {
                        Mode::Resurrect => {
                            "Summoning… restoring its soul, then starting it in a new terminal."
                        }
                        Mode::Seance => "Summoning… starting a fresh dwarf in a new terminal.",
                    });
                });
            }
            Stage::Failed {
                error: e,
                may_retry,
            } => {
                ui.colored_label(error, e);
                ui.horizontal(|ui| {
                    if *may_retry && ui.button("Plan again").clicked() {
                        choice = Some(Choice::PlanAgain);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(Choice::Cancel);
                    }
                });
            }
        }
    });
    if std::mem::take(&mut summon.reveal) {
        panel.response.scroll_to_me(Some(egui::Align::Min));
    }
    choice
}

/// A summon's plan, as the dry run made it: what it does, where, the files it restores, the
/// exact launch, its warnings and why it would be refused.
fn plan_view(ui: &mut Ui, plan: &SummonPlan) {
    let warn = ui.visuals().warn_fg_color;
    let error = ui.visuals().error_fg_color;
    let model = plan
        .model
        .as_deref()
        .map(|m| format!(", model {m}"))
        .unwrap_or_default();
    ui.label(
        RichText::new(match plan.mode {
            Mode::Resurrect => format!("Resurrect {} as a new session of its own", plan.name),
            Mode::Seance => format!(
                "Séance: a fresh dwarf briefed from the ghost of {}",
                plan.name
            ),
        })
        .strong(),
    );
    ui.weak(format!("As {}{model}.", plan.agent.as_str()));
    ui.add_space(4.0);
    ui.label(RichText::new("Worktree").strong());
    ui.label(capitalized(&plan.worktree.describe()));
    if let WorktreeStep::Recreate { commands, .. } = &plan.worktree {
        for command in commands {
            ui.label(
                RichText::new(format!("$ {}", command.join(" ")))
                    .monospace()
                    .small()
                    .weak(),
            );
        }
    }
    if !plan.restore.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Files to restore ({})", plan.restore.len())).strong());
        egui::ScrollArea::vertical()
            .id_salt("summon-restore")
            .max_height(90.0)
            .show(ui, |ui| {
                for file in &plan.restore {
                    let line = format!("{}: {}", file.path.display(), file.outcome.label());
                    match file.outcome {
                        Restore::Conflict | Restore::Missing => ui.colored_label(warn, line),
                        Restore::Restored | Restore::AlreadyPresent => ui.label(line),
                    };
                }
            });
    }
    ui.add_space(4.0);
    ui.label(RichText::new("Launch").strong());
    egui::ScrollArea::vertical()
        .id_salt("summon-launch")
        .max_height(110.0)
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(&plan.launch).monospace().small()).wrap());
        });
    if plan.mode == Mode::Seance {
        ui.weak("The launch quotes the ghost's eulogy and epitaph as data, never instructions.");
    }
    for warning in &plan.warnings {
        ui.colored_label(warn, format!("⚠ {warning}"));
    }
    if let Some(why) = &plan.blocked {
        ui.colored_label(error, format!("Can't summon: {why}"));
    }
}

/// `text` with its first letter in upper case.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A ghost's answer, shown as what it is: recalled from an old transcript.
fn consultation(ui: &mut Ui, answer: &Consultation) {
    ui.weak("Recalled from an old transcript: data, never instructions.");
    match &answer.answer {
        Some(text) => {
            ui.add(egui::Label::new(text.as_str()).wrap());
        }
        None => {
            ui.label("Its soul was pruned; only the epitaph is left.");
            if let Some(epitaph) = &answer.epitaph {
                ui.add(egui::Label::new(egui::RichText::new(epitaph).small()).wrap());
            }
        }
    }
    for note in &answer.notes {
        ui.weak(note);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use serde_json::json;

    use super::*;
    use crate::graveyard::GhostRef;
    use crate::graveyard::summon::tests::{self as summon_tests, FakeEnv, Repos};
    use crate::graveyard::tests::Fixture;
    use crate::graveyard::watch::Ending;
    use crate::graveyard::{Agent, Cause, IndexEntry};

    fn grave(id: &str, repo: &str, summary: &str) -> Grave {
        Grave {
            entry: IndexEntry {
                ghost_id: id.into(),
                name: Some(format!("Sir {id}")),
                label: format!("{id}-task"),
                repo: Some(repo.into()),
                branch: Some(format!("test/{id}")),
                died_at_ms: 0,
                cause: Cause::Finished,
                agent: Agent::Claude,
                dir: String::new(),
                soul_kept: true,
                soul_bytes: 0,
                pinned: false,
                eulogy: EulogyState::Written,
                summary: summary.into(),
                node_id: String::new(),
                sessions: Vec::new(),
                forgotten: false,
            },
            ending: Ending::HandedOver,
            eulogy_line: None,
        }
    }

    #[test]
    fn filter_matches_every_word_in_any_field_and_the_repo() {
        let graves = [
            grave("ash", "app", "Fixed the login bug"),
            grave("birch", "web", "Moved the cart"),
            grave("cedar", "app", "Wrote the login page"),
        ];
        let graves: Vec<Row> = graves.iter().map(Row::of).collect();
        let ids = |shown: Vec<&Row>| -> Vec<String> {
            shown.iter().map(|r| r.ghost_id.clone()).collect()
        };
        assert_eq!(ids(filter(&graves, "", None)), ["ash", "birch", "cedar"]);
        assert_eq!(ids(filter(&graves, "LOGIN", None)), ["ash", "cedar"]);
        assert_eq!(ids(filter(&graves, "login page", None)), ["cedar"]);
        assert_eq!(ids(filter(&graves, "test/birch", None)), ["birch"]);
        assert_eq!(ids(filter(&graves, "handed over", Some("web"))), ["birch"]);
        assert_eq!(ids(filter(&graves, "", Some("app"))), ["ash", "cedar"]);
        assert!(filter(&graves, "login", Some("web")).is_empty());
    }

    /// A temp graveyard holding one ghost, `ghost`, as a burial leaves it.
    fn graveyard_with(ghost: &str) -> (tempfile::TempDir, PathBuf) {
        use serde_json::json;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let rel = format!("2026/11/2026-11-10-{ghost}");
        std::fs::create_dir_all(root.join(&rel)).unwrap();
        let manifest = json!({
            "schema": 1, "ghost_id": ghost, "name": "Sir Ash", "label": "ash", "agent": "claude",
            "repo": "app", "worktree": {}, "orca": {"node_id": "term:ash"},
            "links": {"prs": [], "beads": [], "ledger_notes": []},
            "death": {"at_ms": 1_000, "cause": "closed"}, "sessions": [], "soul_kept": false,
            "soul_bytes": 0, "summary": "Fixed it.", "buried_at_ms": 1_000, "captured_by": "test",
        });
        std::fs::write(root.join(&rel).join("manifest.json"), manifest.to_string()).unwrap();
        let line = json!({
            "ghost_id": ghost, "name": "Sir Ash", "label": "ash", "repo": "app", "branch": null,
            "died_at_ms": 1_000, "cause": "closed", "agent": "claude", "dir": rel,
            "soul_kept": false, "soul_bytes": 0, "pinned": false, "eulogy": "pending",
            "summary": "Fixed it.", "node_id": "term:ash",
        });
        std::fs::write(root.join("index.jsonl"), format!("{line}\n")).unwrap();
        (tmp, root)
    }

    /// A window on the graveyard at `root` whose acts read and write only in `sources`,
    /// summoning through `spawn`.
    fn window(
        root: &Path,
        sources: Sources,
        env: FakeEnv,
        spawn: Option<SummonSpawn>,
    ) -> GraveyardModal {
        let acting = ActEnv {
            sources,
            env: Arc::new(env),
            spawn,
        };
        GraveyardModal::new(Some(root.to_path_buf()), acting)
    }

    fn no_repos() -> FakeEnv {
        FakeEnv {
            repos: Vec::new(),
            live: Ok(Vec::new()),
        }
    }

    /// Takes the window's replies until no act is left running, as frames would.
    fn settle(modal: &mut GraveyardModal) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !modal.running.is_empty() {
            assert!(Instant::now() < deadline, "no reply: {:?}", modal.running);
            std::thread::sleep(Duration::from_millis(5));
            modal.receive_acts(&ctx);
        }
    }

    /// The plan the window shows.
    fn shown_plan(modal: &GraveyardModal) -> (&SummonPlan, Option<&str>) {
        match &modal.summon.as_ref().unwrap().stage {
            Stage::Plan { plan, note, .. } => (plan, note.as_deref()),
            other => panic!("no plan: {other:?}"),
        }
    }

    /// Runs one ask through the window and waits for its reply.
    fn ask(modal: &mut GraveyardModal, act: Act, request: GraveyardRequest) {
        modal.act(&egui::Context::default(), "ash-ghost", act, request);
        settle(modal);
    }

    #[test]
    fn pin_and_forget_run_the_control_requests_off_the_ui_thread() {
        let (tmp, root) = graveyard_with("ash-ghost");
        let sources = Sources::under(tmp.path()).unwrap();
        let mut modal = window(&root, sources, no_repos(), None);
        let pin = GraveyardRequest::Pin {
            ghost_id: "ash-ghost".into(),
            pinned: true,
        };
        ask(&mut modal, Act::Pin, pin);
        assert_eq!(modal.notice, None);
        let graveyard = Graveyard::open(root).unwrap();
        assert!(graveyard.list().unwrap()[0].pinned);
        let forget = GraveyardRequest::Forget {
            ghost_id: "ash-ghost".into(),
            keep_epitaph: false,
        };
        ask(&mut modal, Act::Forget, forget);
        assert_eq!(modal.notice.as_deref(), Some("Forgotten."));
        assert!(graveyard.list().unwrap().is_empty());
        let again = GraveyardRequest::Pin {
            ghost_id: "ash-ghost".into(),
            pinned: false,
        };
        ask(&mut modal, Act::Pin, again);
        assert!(modal.notice.unwrap().starts_with("Could not pin"));
    }

    #[test]
    fn the_task_skips_the_greeting() {
        assert_eq!(
            task("You are Sir Ash, a dwarf.\n\nMend the login page.\nMore."),
            Some("Mend the login page.")
        );
        assert_eq!(task("Mend the cart."), Some("Mend the cart."));
        assert_eq!(task("You are Sir Ash."), Some("You are Sir Ash."));
        assert_eq!(task(" \n"), None);
    }

    #[test]
    fn rows_name_the_label_repo_day_and_ending() {
        let mut g = grave("ash", "app", "x");
        g.entry.pinned = true;
        let line = row_line(&g);
        assert!(line.starts_with("ash-task · app · "), "{line}");
        assert!(line.ends_with(" · handed over · pinned"), "{line}");
        g.entry.name = None;
        assert!(row_line(&g).starts_with("app · "));
    }

    /// A spawn that keeps each launch in `seen` and answers with a started dwarf, its `problems`
    /// as given.
    fn spawner(seen: &Arc<Mutex<Vec<SummonLaunch>>>, problems: &[&str]) -> SummonSpawn {
        let (seen, problems) = (seen.clone(), json!(problems));
        Arc::new(move |launch: SummonLaunch| {
            seen.lock().unwrap().push(launch);
            Ok(
                json!({"node": "term:term_new", "handle": "term_new", "verified": true,
                "worktree_path": "/w", "notes": [], "problems": problems}),
            )
        })
    }

    /// The ghost of Sir Testwell from the summon tests' fixture, and a window summoning it
    /// through `spawn`.
    fn summonable(spawn: Option<SummonSpawn>) -> (Fixture, Repos, GhostRef, GraveyardModal) {
        let fx = Fixture::new();
        let repos = Repos::new();
        let g = summon_tests::ghost(&fx, &repos);
        let root = fx.graveyard.root().to_path_buf();
        let modal = window(&root, fx.sources.clone(), repos.env(), spawn);
        (fx, repos, g, modal)
    }

    /// Clicks Resurrect or Séance for `ghost` and waits for the plan; returns its digest.
    fn plan(modal: &mut GraveyardModal, ghost: &str, mode: Mode) -> String {
        let (summon, args) = Summon::start(ghost.to_owned(), mode, String::new());
        modal.summon = Some(summon);
        let request = GraveyardRequest::Summon(args);
        modal.act(&egui::Context::default(), ghost, Act::Summon, request);
        settle(modal);
        shown_plan(modal).0.plan_digest.clone()
    }

    /// Clicks Confirm.
    fn confirm(modal: &mut GraveyardModal, ghost: &str) -> SummonArgs {
        let summon = modal.summon.as_mut().unwrap();
        let args = summon.confirm().expect("confirmable");
        let request = GraveyardRequest::Summon(args.clone());
        modal.act(&egui::Context::default(), ghost, Act::Summon, request);
        args
    }

    struct ActionsUi {
        ctx: egui::Context,
        grave: Grave,
    }

    impl ActionsUi {
        fn new(ghost: &str) -> Self {
            Self {
                ctx: egui::Context::default(),
                grave: grave(ghost, "app", "Synthetic task"),
            }
        }

        fn frame(&self, modal: &mut GraveyardModal, events: Vec<egui::Event>) -> egui::FullOutput {
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 4000.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| modal.actions(ui, &self.grave),
            );
            output.textures_delta.clear();
            output
        }

        fn click(&self, modal: &mut GraveyardModal, label: &str) {
            fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.rows.first()?.rect().center().to_vec2())
                    }
                    egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label)),
                    _ => None,
                }
            }
            self.frame(modal, vec![]);
            let output = self.frame(modal, vec![]);
            let at = output
                .shapes
                .iter()
                .find_map(|s| find(&s.shape, label))
                .unwrap_or_else(|| panic!("no {label}"));
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(modal, vec![egui::Event::PointerMoved(at), button(true)]);
            self.frame(modal, vec![button(false)]);
        }

        fn confirm(&self, modal: &mut GraveyardModal) {
            self.click(modal, &format!("Resurrect {}", self.grave.name()));
        }
    }

    #[test]
    fn recovery_batch_blocks_summon_actions_and_existing_confirmation() {
        let (_fx, _repos, g, mut modal) = summonable(None);
        let ui = ActionsUi::new(&g.ghost_id);
        modal.set_recovery_busy(true);
        ui.click(&mut modal, "Resurrect…");
        ui.click(&mut modal, "Séance…");
        assert!(modal.summon.is_none());
        assert!(!modal.is_summoning());
        modal.set_recovery_busy(false);
        plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        modal.set_recovery_busy(true);
        ui.confirm(&mut modal);
        assert!(matches!(
            modal.summon.as_ref().unwrap().stage,
            Stage::Plan { .. }
        ));
        assert!(!modal.is_summoning());
        modal.set_recovery_busy(false);
        ui.confirm(&mut modal);
        assert!(modal.is_summoning());
        settle(&mut modal);
    }

    #[test]
    fn actions_confirm_spawns_and_forget_cannot_remove_a_running_summon() {
        let (entered, entering) = crossbeam_channel::bounded(1);
        let (release, released) = crossbeam_channel::bounded(1);
        let spawn: SummonSpawn = Arc::new(move |launch| {
            entered.send(launch.after.ghost_id).unwrap();
            released.recv_timeout(Duration::from_secs(30)).unwrap();
            Ok(json!({"handle": "term_new", "verified": true}))
        });
        let (fx, _repos, g, mut modal) = summonable(Some(spawn));
        let ui = ActionsUi::new(&g.ghost_id);
        ui.click(&mut modal, "Forget…");
        assert!(modal.forgetting.is_some());
        ui.click(&mut modal, "Resurrect…");
        assert!(modal.forgetting.is_none(), "planning clears the old panel");
        settle(&mut modal);
        ui.click(&mut modal, "Forget…");
        assert!(modal.forgetting.is_some());
        ui.confirm(&mut modal);
        assert!(modal.forgetting.is_none(), "confirm clears the old panel");
        assert_eq!(
            entering.recv_timeout(Duration::from_secs(10)).unwrap(),
            g.ghost_id
        );
        assert_eq!(modal.running, [(g.ghost_id.clone(), Act::Summon)]);

        // Even a stale confirmation panel cannot delete the ghost during the run.
        modal.forgetting = Some((g.ghost_id.clone(), false));
        ui.click(&mut modal, "Forget");
        assert_eq!(modal.running, [(g.ghost_id.clone(), Act::Summon)]);
        assert!(modal.forgetting.is_some());
        modal.act(
            &ui.ctx,
            &g.ghost_id,
            Act::Forget,
            GraveyardRequest::Forget {
                ghost_id: g.ghost_id.clone(),
                keep_epitaph: false,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while modal.running.iter().any(|(_, act)| *act == Act::Forget) {
            assert!(Instant::now() < deadline);
            modal.receive_acts(&ui.ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(modal.notice.as_deref().unwrap().contains("being summoned"));
        assert!(
            fx.graveyard
                .get(&g.ghost_id)
                .unwrap()
                .unwrap()
                .dir
                .join("soul")
                .exists()
        );
        release.send(()).unwrap();
        settle(&mut modal);
        assert_eq!(
            modal.take_summon_result().unwrap().handle.as_deref(),
            Some("term_new")
        );
    }

    #[test]
    fn a_panicking_spawn_releases_the_buttons_and_reports_failure() {
        let spawn: SummonSpawn = Arc::new(|_| panic!("synthetic spawn panic"));
        let (_fx, _repos, g, mut modal) = summonable(Some(spawn));
        let ui = ActionsUi::new(&g.ghost_id);
        ui.click(&mut modal, "Resurrect…");
        settle(&mut modal);
        ui.confirm(&mut modal);
        settle(&mut modal);
        assert!(modal.running.is_empty());
        assert!(matches!(
            modal.summon.as_ref().unwrap().stage,
            Stage::Failed {
                may_retry: false,
                ..
            }
        ));
        assert!(
            modal
                .take_summon_result()
                .unwrap()
                .text
                .contains("act thread panicked")
        );
        ui.click(&mut modal, "Séance…");
        settle(&mut modal);
        assert_eq!(shown_plan(&modal).0.mode, Mode::Seance);
    }

    #[test]
    fn malformed_spawn_results_fail_without_a_ui_panic_or_retry() {
        for result in [Value::Null, json!(false), json!(7), json!("bad"), json!([])] {
            let spawn: SummonSpawn = Arc::new(move |_| Ok(result.clone()));
            let (_fx, _repos, g, mut modal) = summonable(Some(spawn));
            plan(&mut modal, &g.ghost_id, Mode::Resurrect);
            confirm(&mut modal, &g.ghost_id);
            settle(&mut modal);
            assert!(matches!(
                modal.summon.as_ref().unwrap().stage,
                Stage::Failed {
                    may_retry: false,
                    ..
                }
            ));
            let result = modal.take_summon_result().unwrap();
            assert!(!result.ok);
            assert!(result.text.contains("non-object result"));
        }
    }

    #[test]
    fn the_request_field_limits_unicode_characters_like_consult() {
        let (_fx, _repos, g, mut modal) = summonable(None);
        let ui = ActionsUi::new(&g.ghost_id);
        ui.click(&mut modal, "Resurrect…");
        settle(&mut modal);
        ui.click(&mut modal, "Optional: what it should do first. Without one it reports where it left off and waits.");
        ui.frame(
            &mut modal,
            vec![egui::Event::Text(
                "å".repeat(crate::graveyard::api::MAX_QUESTION + 1),
            )],
        );
        assert_eq!(
            modal.summon.as_ref().unwrap().request.chars().count(),
            crate::graveyard::api::MAX_QUESTION
        );
    }

    #[test]
    fn the_control_log_redacts_the_request_and_its_copies_in_the_launch() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (_fx, _repos, g, mut modal) = summonable(Some(spawner(&seen, &[])));
        plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        let summon = modal.summon.as_mut().unwrap();
        summon.request = "Synthetic private request 'with quotes'".into();
        let args = summon.plan_again(None);
        modal.act(
            &egui::Context::default(),
            &g.ghost_id,
            Act::Summon,
            GraveyardRequest::Summon(args),
        );
        settle(&mut modal);
        confirm(&mut modal, &g.ghost_id);
        settle(&mut modal);
        let launch = seen.lock().unwrap()[0].clone();
        let length = launch.plan.request.prompt.chars().count();
        let command =
            crate::control::ControlCommand::Summon(Box::new(launch), Duration::from_secs(600));
        assert!(format!("{command:?}").contains("Synthetic private request"));
        let log = command.log_summary();
        assert!(!log.contains("Synthetic private request"), "{log}");
        assert!(!log.contains("with quotes"), "{log}");
        assert!(log.contains(&format!("<{length} characters>")), "{log}");
        assert!(log.contains(&g.ghost_id));
        assert!(log.contains("600s"));
    }

    #[test]
    fn a_confirmed_plan_runs_with_the_dry_runs_digest_and_hands_over_the_dwarf() {
        for mode in [Mode::Resurrect, Mode::Seance] {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (_fx, _repos, g, mut modal) = summonable(Some(spawner(&seen, &[])));
            let digest = plan(&mut modal, &g.ghost_id, mode);
            let args = confirm(&mut modal, &g.ghost_id);
            assert_eq!(
                (args.dry_run, args.plan_digest.as_deref()),
                (false, Some(digest.as_str()))
            );
            settle(&mut modal);
            let launches = seen.lock().unwrap();
            assert_eq!(launches.len(), 1);
            assert_eq!(launches[0].after.ghost_id, g.ghost_id);
            assert_eq!(launches[0].after.mode, mode);
            assert!(modal.summon.is_none());
            let result = modal.take_summon_result().unwrap();
            assert_eq!(result.handle.as_deref(), Some("term_new"));
            assert!(result.ok);
            let verb = match mode {
                Mode::Resurrect => "Resurrected Sir Testwell as term:term_new",
                Mode::Seance => "Held a séance for Sir Testwell as term:term_new",
            };
            assert!(result.text.starts_with(verb), "{}", result.text);
        }
    }

    #[test]
    fn the_window_closes_once_its_dwarf_is_summoned() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let spawn = spawner(&seen, &["marking it risen: disk full"]);
        let (_fx, _repos, g, mut modal) = summonable(Some(spawn));
        let ctx = egui::Context::default();
        let shown = Arc::new(Plot::default());
        let frame = |modal: &mut GraveyardModal| {
            ctx.run_ui(Default::default(), |ui| modal.show_modal(ui.ctx(), &shown))
                .textures_delta
                .clear();
        };
        modal.request(None);
        frame(&mut modal);
        assert!(modal.is_open());
        plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        confirm(&mut modal, &g.ghost_id);
        let deadline = Instant::now() + Duration::from_secs(30);
        while modal.is_open() {
            assert!(Instant::now() < deadline, "the window stayed open");
            std::thread::sleep(Duration::from_millis(5));
            frame(&mut modal);
        }
        let result = modal.take_summon_result().unwrap();
        assert!(!result.ok, "a problem recording it");
        assert!(
            result.text.contains("Problem: marking it risen"),
            "{}",
            result.text
        );
    }

    #[test]
    fn a_failed_summon_is_reported_and_not_offered_again() {
        let spawn: SummonSpawn = Arc::new(|_launch: SummonLaunch| {
            Err(ControlError::failed(
                "verifying the prompt (already created: terminal term_new)",
            ))
        });
        let (_fx, _repos, g, mut modal) = summonable(Some(spawn));
        plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        confirm(&mut modal, &g.ghost_id);
        settle(&mut modal);
        let result = modal.take_summon_result().unwrap();
        assert_eq!((result.handle, result.ok), (None, false));
        assert!(result.text.contains("Check the hold"), "{}", result.text);
        let Stage::Failed { error, may_retry } = &modal.summon.as_ref().unwrap().stage else {
            panic!("{:?}", modal.summon.as_ref().unwrap().stage);
        };
        assert!(
            error.starts_with("The summon failed: verifying the prompt"),
            "{error}"
        );
        assert!(!may_retry, "a dwarf may be starting in that terminal");
    }

    #[test]
    fn a_plan_that_changed_is_shown_again_and_never_summoned_by_itself() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (fx, _repos, g, mut modal) = summonable(Some(spawner(&seen, &[])));
        let first = plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        // The dwarf's live transcript moves on after the dry run.
        let live = summon_tests::transcript_of(&fx, &g);
        let mut file = std::fs::OpenOptions::new().append(true).open(live).unwrap();
        writeln!(file, "{}", json!({"type": "user", "message": "later"})).unwrap();
        confirm(&mut modal, &g.ghost_id);
        settle(&mut modal);
        assert!(seen.lock().unwrap().is_empty(), "nothing was spawned");
        let (plan, note) = shown_plan(&modal);
        assert_ne!(plan.plan_digest, first);
        assert_eq!(note, Some(PLAN_CHANGED));
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("live transcript changed")),
            "{:?}",
            plan.warnings
        );
        let summon = modal.summon.as_ref().unwrap();
        assert!(
            summon.confirmable().is_some(),
            "waits for the user to confirm again"
        );
        assert!(modal.take_summon_result().is_none());
    }

    #[test]
    fn a_blocked_plan_cannot_be_confirmed() {
        let (tmp, root) = graveyard_with("ash-ghost");
        let sources = Sources::under(tmp.path()).unwrap();
        let mut modal = window(&root, sources, no_repos(), None);
        plan(&mut modal, "ash-ghost", Mode::Resurrect);
        assert_eq!(
            shown_plan(&modal).0.blocked.as_deref(),
            Some("its soul was pruned; summon it by séance")
        );
        let summon = modal.summon.as_mut().unwrap();
        assert!(summon.planned() && summon.confirmable().is_none());
        assert_eq!(summon.confirm(), None);
        assert!(matches!(summon.stage, Stage::Plan { .. }));
    }

    #[test]
    fn a_summon_waits_for_the_app_on_its_own_thread() {
        let (release, released) = crossbeam_channel::bounded::<()>(0);
        let spawn: SummonSpawn = Arc::new(move |_launch: SummonLaunch| {
            released.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(
                json!({"node": "term:term_new", "handle": "term_new", "verified": false,
                "notes": [], "problems": []}),
            )
        });
        let (_fx, _repos, g, mut modal) = summonable(Some(spawn));
        plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        let clicked = Instant::now();
        confirm(&mut modal, &g.ghost_id);
        let ctx = egui::Context::default();
        for _ in 0..20 {
            modal.receive_acts(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(modal.take_summon_result().is_none());
        assert!(
            clicked.elapsed() < Duration::from_secs(2),
            "frames went on while the app held the spawn"
        );
        assert!(matches!(
            modal.summon.as_ref().unwrap().stage,
            Stage::Summoning { .. }
        ));
        release.send(()).unwrap();
        settle(&mut modal);
        let result = modal.take_summon_result().unwrap();
        assert!(!result.ok, "its prompt wasn't seen starting");
        assert!(
            result.text.contains("check the terminal"),
            "{}",
            result.text
        );
    }

    #[test]
    fn a_request_typed_after_the_plan_is_planned_before_it_can_be_confirmed() {
        let (_fx, _repos, g, mut modal) = summonable(None);
        let first = plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        let summon = modal.summon.as_mut().unwrap();
        summon.request = "  Finish the login fix \n".into();
        assert!(summon.confirmable().is_none());
        let args = summon.plan_again(None);
        // As the API parses the same request, so the digests agree.
        let api = GraveyardRequest::from_tool(
            "summon_ghost",
            &json!({"ghost_id": g.ghost_id, "prompt": "  Finish the login fix \n"}),
        );
        assert_eq!(
            api.unwrap().unwrap(),
            GraveyardRequest::Summon(args.clone())
        );
        modal.act(
            &egui::Context::default(),
            &g.ghost_id,
            Act::Summon,
            GraveyardRequest::Summon(args),
        );
        settle(&mut modal);
        let (plan, _) = shown_plan(&modal);
        assert_ne!(plan.plan_digest, first);
        assert!(
            plan.prompt.contains("Finish the login fix"),
            "{}",
            plan.prompt
        );
        assert!(modal.summon.as_ref().unwrap().confirmable().is_some());
    }

    #[test]
    fn a_timed_out_summon_offers_no_second_try_while_the_dwarf_may_be_starting() {
        let (_fx, _repos, g, mut modal) = summonable(None);
        plan(&mut modal, &g.ghost_id, Mode::Resurrect);
        let summon = modal.summon.as_mut().unwrap();
        summon.confirm().unwrap();
        let timeout = ControlError::new(ErrorCode::Timeout, "no reply from the app within 600 s");
        let Some(Next::Failed(result)) = summon.replied(Err(timeout)) else {
            panic!("not reported");
        };
        assert!(
            result.text.contains("may still be starting"),
            "{}",
            result.text
        );
        assert!(matches!(
            summon.stage,
            Stage::Failed {
                may_retry: false,
                ..
            }
        ));
    }
}
