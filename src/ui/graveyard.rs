//! The Graveyard window: the dead newest first, with search and a repo filter, and the selected
//! dwarf's eulogy, the facts of its life and what can be done with its ghost. Like the Ledger it
//! is a modal over the workspace, so the dock and the selection stay as they were.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{self, RichText, Ui};

use crate::graveyard::manifest::Manifest;
use crate::graveyard::watch::{self, Grave, Plot};
use crate::graveyard::{EulogyState, Graveyard, IndexEntry, Role};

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
    fn start(ctx: egui::Context, root: PathBuf) -> anyhow::Result<Self> {
        let graveyard = Graveyard::open(root)?;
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

/// One dead dwarf's row in the list, laid out once per change to the graveyard.
#[derive(Debug, Clone)]
struct Row {
    ghost_id: String,
    repo: Option<String>,
    text: String,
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
            text: format!("{}\n{}", grave.name(), row_line(grave)),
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
    worker: Option<Worker>,
    generation: u64,
    busy: bool,
    error: Option<String>,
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
            worker: None,
            generation: 0,
            busy: false,
            error: None,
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
                    let button = egui::Button::selectable(selected, row.text.as_str()).truncate();
                    if ui
                        .add_sized([ui.available_width(), row_height], button)
                        .clicked()
                    {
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
                buttons(ui, grave);
            });
    }

    /// Selects `ghost`; picking it again reads it again.
    fn select(&mut self, ghost: String) {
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
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.worker.is_none() {
            match Worker::start(ctx.clone(), root) {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => {
                    self.error = Some(format!("Could not read the graveyard: {e:#}"));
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

/// What can be done with a ghost, each disabled with the control method it needs.
fn buttons(ui: &mut Ui, grave: &Grave) {
    ui.horizontal_wrapped(|ui| {
        for (label, method) in [
            ("Resurrect", "graveyard_summon"),
            ("Séance", "graveyard_summon"),
            ("Consult", "graveyard_consult"),
            (
                if grave.entry.pinned { "Unpin" } else { "Pin" },
                "graveyard_pin",
            ),
            ("Forget…", "graveyard_forget"),
        ] {
            ui.add_enabled(false, egui::Button::new(label))
                .on_disabled_hover_text(format!(
                    "Not available yet: this needs {method}, which isn't in this build."
                ));
        }
    });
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
