//! The Graveyard window: the dead newest first, with search and a repo filter, and the selected
//! dwarf's eulogy, the facts of its life and what can be done with its ghost. Like the Ledger it
//! is a modal over the workspace, so the dock and the selection stay as they were.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{self, RichText, Ui};

use crate::graveyard::api::{GraveyardReply, GraveyardRequest, Summoner};
use crate::graveyard::manifest::Manifest;
use crate::graveyard::summon::LiveEnv;
use crate::graveyard::watch::{self, Grave, Plot};
use crate::graveyard::{Consultation, EulogyState, Graveyard, IndexEntry, Role, Runner, Sources};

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
}

type Acted = (String, Act, Result<GraveyardReply, String>);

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
    consulting: Option<Consulting>,
    /// The ghost whose Forget waits for confirmation, and whether its epitaph is kept.
    forgetting: Option<(String, bool)>,
    /// How the last pin or forget went.
    notice: Option<String>,
}

impl GraveyardModal {
    /// A window reading ghosts from the graveyard at `root`.
    pub fn new(root: Option<PathBuf>) -> Self {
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
            consulting: None,
            forgetting: None,
            notice: None,
        }
    }

    /// Opens the window, at `ghost` when one is given.
    pub fn request(&mut self, ghost: Option<String>) {
        self.requested = Some(ghost);
    }

    pub fn is_open(&self) -> bool {
        self.open || self.requested.is_some()
    }

    pub fn show_modal(&mut self, ctx: &egui::Context, plot: &Arc<Plot>) {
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
            self.open = false;
            ctx.memory_mut(|m| {
                if let Some(id) = self.previous_focus.take() {
                    m.request_focus(id);
                }
            });
        }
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

    /// What can be done with the ghost: Consult, Pin and Forget, and, once summoning exists,
    /// Resurrect and Séance.
    fn actions(&mut self, ui: &mut Ui, grave: &Grave) {
        let id = grave.entry.ghost_id.clone();
        let running = |act| self.running.iter().any(|(g, a)| *g == id && *a == act);
        let (consulting, pinning, forgetting) = (
            running(Act::Consult),
            running(Act::Pin),
            running(Act::Forget),
        );
        let mut asked = None;
        let mut cancelled = false;
        ui.horizontal_wrapped(|ui| {
            for label in ["Resurrect", "Séance"] {
                ui.add_enabled(false, egui::Button::new(label))
                    .on_disabled_hover_text(
                        "Not available yet: this needs graveyard_summon, which isn't in this build.",
                    );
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
                .add_enabled(!forgetting, egui::Button::new("Forget…"))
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
                        .button(RichText::new("Forget").color(ui.visuals().error_fg_color))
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

    /// Runs `request` for `ghost` on a thread of its own, as the control method would.
    fn act(&mut self, ctx: &egui::Context, ghost: &str, act: Act, request: GraveyardRequest) {
        let Some(graveyard) = self.graveyard() else {
            return;
        };
        let (tx, ctx, ghost) = (self.acts.0.clone(), ctx.clone(), ghost.to_owned());
        self.running.push((ghost.clone(), act));
        let started = std::thread::Builder::new()
            .name("graveyard-act".into())
            .spawn(move || {
                let summoner = Summoner {
                    env: &LiveEnv,
                    spawn: None,
                    deadline: None,
                };
                let reply = request
                    .run_in(
                        &graveyard,
                        &Sources::from_env(),
                        Runner::from_env,
                        &summoner,
                    )
                    .map_err(|e| e.to_string());
                let _ = tx.send((ghost, act, reply));
                ctx.request_repaint();
            });
        if let Err(e) = started {
            self.running.pop();
            self.notice = Some(format!("Could not start: {e}"));
        }
    }

    /// Takes the replies of finished asks.
    fn receive_acts(&mut self) {
        while let Ok((ghost, act, reply)) = self.acts.1.try_recv() {
            self.running.retain(|(g, a)| !(g == &ghost && *a == act));
            match (act, reply) {
                (Act::Consult, reply) => {
                    if let Some(c) = self.consulting.as_mut().filter(|c| c.ghost_id == ghost) {
                        c.answer = Some(match reply {
                            Ok(GraveyardReply::Consult(answer)) => Ok(answer),
                            Ok(other) => Err(format!("Unexpected reply: {}", other.text())),
                            Err(e) => Err(e),
                        });
                    }
                }
                (Act::Pin, Ok(_)) => self.notice = None,
                (Act::Forget, Ok(_)) => self.notice = Some("Forgotten.".into()),
                (Act::Pin, Err(e)) => self.notice = Some(format!("Could not pin: {e}")),
                (Act::Forget, Err(e)) => self.notice = Some(format!("Could not forget: {e}")),
            }
        }
    }

    fn receive(&mut self) {
        self.receive_acts();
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
    use super::*;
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

    /// Runs one ask through the window and waits for its reply.
    fn ask(modal: &mut GraveyardModal, act: Act, request: GraveyardRequest) {
        modal.act(&egui::Context::default(), "ash-ghost", act, request);
        let reply = modal
            .acts
            .1
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        modal.acts.0.send(reply).unwrap();
        modal.receive_acts();
        assert!(modal.running.is_empty());
    }

    #[test]
    fn pin_and_forget_run_the_control_requests_off_the_ui_thread() {
        let (_tmp, root) = graveyard_with("ash-ghost");
        let mut modal = GraveyardModal::new(Some(root.clone()));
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
}
