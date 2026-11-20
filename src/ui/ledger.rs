//! A read-only Ledger modal. One worker handles searches, file reads and opening the editor.

use std::path::PathBuf;

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::{self, Ui};

use crate::ledger::{
    Entry, Shelf,
    search::{self, Hit, Mode, Results},
};

#[derive(Debug)]
enum Job {
    Search(String, Mode),
    Newest(Shelf),
    Read(Entry),
    Open(Entry),
}

enum Reply {
    Results(Results),
    Read(String),
    Opened,
}

type Outcome = (u64, Result<Reply, String>);

struct Worker {
    tx: Sender<(u64, Job)>,
    rx: Receiver<Outcome>,
}

impl Worker {
    fn start(ctx: egui::Context, root: PathBuf) -> std::io::Result<Self> {
        let (tx, jobs) = unbounded::<(u64, Job)>();
        let (results, rx) = unbounded();
        std::thread::Builder::new()
            .name("ledger-search".into())
            .spawn(move || {
                while let Ok((mut id, mut job)) = jobs.recv() {
                    // Only the newest intent matters when a slow search is still running.
                    while let Ok(next) = jobs.try_recv() {
                        (id, job) = next;
                    }
                    let result = perform(&root, job).map_err(|e| format!("{e:#}"));
                    if results.send((id, result)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self { tx, rx })
    }
}

fn perform(root: &std::path::Path, job: Job) -> anyhow::Result<Reply> {
    match job {
        Job::Search(query, mode) => search::search(root, &query, mode).map(Reply::Results),
        Job::Newest(shelf) => Ok(Reply::Results(search::newest(root, &shelf))),
        Job::Read(entry) => search::read(root, &entry).map(Reply::Read),
        Job::Open(entry) => {
            let path = search::note_path(root, &entry.path)?;
            let status = std::process::Command::new("/usr/bin/open")
                .arg(path)
                .status()?;
            anyhow::ensure!(
                status.success(),
                "Could not open the entry in its default editor"
            );
            Ok(Reply::Opened)
        }
    }
}

/// Existing Lorekeeper controls, supplied by the app without coupling the reader to its session.
#[derive(Default)]
pub struct Maintenance<'a> {
    pub tending: bool,
    pub launch_error: Option<&'a str>,
    pub report: Option<&'a crate::lorekeeper::report::SavedReport>,
}

#[derive(Default)]
pub struct LedgerModal {
    pub open_requested: bool,
    open: bool,
    focus_query: bool,
    previous_focus: Option<egui::Id>,
    cursor: usize,
    scroll_to_cursor: bool,
    search_at: Option<f64>,
    pub tend_requested: bool,
    pub linear_requested: bool,
    query: String,
    mode: Mode,
    worker: Option<Worker>,
    generation: u64,
    busy: bool,
    shelf: Option<Shelf>,
    hits: Vec<Hit>,
    selected: Option<Entry>,
    markdown: Option<String>,
    fallback: Option<String>,
    error: Option<String>,
    searched: Option<String>,
}

impl LedgerModal {
    pub fn close_for_file(&mut self, ctx: &egui::Context) {
        self.open = false;
        self.open_requested = false;
        self.previous_focus = None;
        ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("ledger-query")));
    }

    pub fn is_open(&self) -> bool {
        self.open || self.open_requested
    }

    /// All entry points request this overlay; the dock and selection are untouched.
    pub fn show_modal(
        &mut self,
        ctx: &egui::Context,
        shelf: &Shelf,
        now_ms: i64,
        maintenance: Maintenance<'_>,
    ) {
        if std::mem::take(&mut self.open_requested) {
            if !self.open {
                self.previous_focus = ctx.memory(|m| m.focused());
            }
            self.open = true;
            self.focus_query = true;
        }
        if !self.open {
            return;
        }
        let size =
            (ctx.content_rect().size() - egui::vec2(48.0, 48.0)).min(egui::vec2(1000.0, 760.0));
        let modal = egui::Modal::new(egui::Id::new("ledger-modal")).show(ctx, |ui| {
            ui.set_width(size.x.max(240.0));
            ui.set_height(size.y.max(200.0));
            ui.horizontal(|ui| {
                ui.heading("Ledger");
                if ui.button("Linear issues").clicked() {
                    self.linear_requested = true;
                    ui.close();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close  Esc").clicked() {
                        ui.close();
                    }
                    ui.weak("↑↓ move · Enter open");
                });
            });
            self.show(ui, shelf, now_ms, &maintenance);
        });
        if modal.should_close() {
            self.open = false;
            ctx.memory_mut(|m| {
                m.surrender_focus(egui::Id::new("ledger-query"));
                if let Some(id) = self.previous_focus.take() {
                    m.request_focus(id);
                }
            });
        }
    }

    fn maintenance(&mut self, ui: &mut Ui, now_ms: i64, state: &Maintenance<'_>) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!state.tending, egui::Button::new("Tend the Ledger"))
                .clicked()
            {
                self.tend_requested = true;
            }
            if state.tending {
                ui.label("Tending…");
            } else if let Some(error) = state.launch_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            } else if let Some(saved) = state.report {
                let mode = if saved.report.dry_run {
                    " (dry run)"
                } else {
                    ""
                };
                let ago = crate::quota::format_duration(now_ms.saturating_sub(saved.at_ms).max(0));
                ui.label(format!(
                    "Last tended {ago} ago{mode}: {}",
                    saved.report.counts()
                ));
            } else {
                ui.weak("Not tended yet");
            }
        });
        if let Some(saved) = state.report {
            ui.collapsing("Last report details", |ui| {
                crate::ui::file_links::text(
                    ui,
                    &format!("Snapshot: {}", saved.snapshot.display()),
                    false,
                );
                crate::ui::file_links::text(
                    ui,
                    &format!(
                        "Report: {}",
                        crate::claude::hook::data_dir()
                            .join(format!("lorekeeper/reports/{}.json", saved.run_id))
                            .display()
                    ),
                    false,
                );
                let report = &saved.report;
                // Dry-run folds and archives are proposals: nothing reached the manifest.
                if !report.dry_run
                    && report.folded + report.archived > 0
                    && let Some(agents) = crate::paths::agents_dir()
                {
                    let root = crate::lorekeeper::archive::root(&agents);
                    crate::ui::file_links::text(
                        ui,
                        &format!(
                            "Archive manifest: {}",
                            crate::lorekeeper::archive::manifest(&root).display()
                        ),
                        false,
                    );
                }
                let mut items = report
                    .items
                    .iter()
                    .filter(|i| i.action != crate::lorekeeper::report::Action::Keep)
                    .collect::<Vec<_>>();
                items.sort_by_key(|i| i.action != crate::lorekeeper::report::Action::Flag);
                egui::ScrollArea::vertical()
                    .id_salt("lorekeeper_report")
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for item in items {
                            let category = item
                                .category
                                .map(|c| format!(" ({})", c.name()))
                                .unwrap_or_default();
                            ui.label(format!(
                                "{}{category} · {}: {}",
                                item.action.name(),
                                item.path,
                                item.reason
                            ));
                            if let Some(target) = &item.target {
                                ui.weak(format!("→ {target}"));
                            }
                        }
                    });
            });
        }
        ui.separator();
    }

    fn open_entry(&mut self, entry: Entry) {
        self.selected = Some(entry.clone());
        self.markdown = None;
        self.send(Job::Read(entry));
    }

    fn send(&mut self, job: Job) {
        self.generation += 1;
        self.busy = true;
        self.error = None;
        if self
            .worker
            .as_ref()
            .is_none_or(|w| w.tx.send((self.generation, job)).is_err())
        {
            self.busy = false;
            self.error = Some("Ledger worker is unavailable".into());
        }
    }

    fn accept(&mut self, (id, result): Outcome) {
        if id != self.generation {
            return;
        }
        self.busy = false;
        match result {
            Ok(Reply::Results(results)) => {
                self.cursor = 0;
                self.scroll_to_cursor = true;
                self.hits = results.hits;
                self.fallback = results.fallback;
            }
            Ok(Reply::Read(text)) => self.markdown = Some(text),
            Ok(Reply::Opened) => {}
            Err(error) => self.error = Some(error),
        }
    }

    fn run_search(&mut self, shelf: &Shelf) {
        self.search_at = None;
        self.cursor = 0;
        self.selected = None;
        self.markdown = None;
        self.hits.clear();
        self.fallback = None;
        let query = self.query.trim().to_owned();
        self.searched = (!query.is_empty()).then(|| query.clone());
        if query.is_empty() {
            self.shelf = Some(shelf.clone());
            self.send(Job::Newest(shelf.clone()));
        } else {
            self.send(Job::Search(query, self.mode));
        }
    }

    fn show(&mut self, ui: &mut Ui, shelf: &Shelf, now_ms: i64, maintenance: &Maintenance<'_>) {
        if self.worker.is_none() {
            let Some(root) = crate::ledger::default_dir() else {
                ui.label("Ledger folder is unavailable");
                return;
            };
            match Worker::start(ui.ctx().clone(), root) {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    ui.label(format!("Could not start Ledger search: {error}"));
                    return;
                }
            }
        }
        while let Some(reply) = self.worker.as_ref().and_then(|w| w.rx.try_recv().ok()) {
            self.accept(reply);
        }
        let (up, down, enter) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            )
        });
        if up || down {
            // egui schedules spatial focus moves before these navigation keys are consumed.
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        if up {
            self.cursor = self.cursor.saturating_sub(1);
        }
        if down && self.cursor + 1 < self.hits.len() {
            self.cursor += 1;
        }
        let mut submit = false;
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id(egui::Id::new("ledger-query"))
                    .hint_text("Search titles and bodies…")
                    .desired_width((ui.available_width() - 75.0).max(60.0)),
            );
            if std::mem::take(&mut self.focus_query) {
                edit.request_focus();
            }
            if edit.changed() {
                self.search_at = Some(ui.input(|i| i.time) + 0.25);
            }
            submit = ui.button("Search").clicked();
        });
        if enter {
            if self.search_at.is_some() || self.error.is_some() {
                submit = true;
            } else if !self.busy
                && let Some(hit) = self.hits.get(self.cursor)
            {
                self.open_entry(hit.entry.clone());
            }
        }
        if let Some(at) = self.search_at {
            if ui.input(|i| i.time) >= at {
                submit = true;
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Search by:");
            for (mode, label) in [
                (Mode::Auto, "Auto"),
                (Mode::Meaning, "Meaning"),
                (Mode::Text, "Text"),
            ] {
                if ui.selectable_value(&mut self.mode, mode, label).changed() {
                    submit = true;
                }
            }
        });
        if self.mode == Mode::Auto {
            ui.weak("Meaning for questions · text for IDs such as ABC-123 or myr-bas");
        }
        if submit || (self.query.trim().is_empty() && self.shelf.is_none()) {
            self.run_search(shelf);
        }
        ui.collapsing("Ledger maintenance", |ui| {
            self.maintenance(ui, now_ms, maintenance);
        });
        if let Some(error) = &self.fallback {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Ledger server unavailable — showing local plain text matches.",
            )
            .on_hover_text(error);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if self.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading…");
            });
        }
        ui.separator();
        match &self.searched {
            Some(query) => {
                ui.label(format!(
                    "{} results for “{query}” (up to 30)",
                    self.hits.len()
                ));
            }
            None => {
                ui.label(format!("Newest entries · {} in the Ledger", shelf.count));
            }
        }
        let mut pick = None;
        let scroll_to_cursor = std::mem::take(&mut self.scroll_to_cursor) || up || down;
        let height = if self.selected.is_some() {
            ui.available_height() * 0.35
        } else {
            ui.available_height()
        };
        egui::ScrollArea::vertical()
            .id_salt("ledger-results")
            .max_height(height.max(50.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if self.hits.is_empty() && !self.busy && self.error.is_none() {
                    ui.weak("No entries found.");
                }
                for (index, hit) in self.hits.iter().enumerate() {
                    let entry = &hit.entry;
                    let row = ui.selectable_label(index == self.cursor, &entry.title);
                    if index == self.cursor && scroll_to_cursor {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() {
                        self.cursor = index;
                        pick = Some(entry.clone());
                    }
                    let age = if entry.modified_ms == 0 {
                        "age unknown".into()
                    } else {
                        format!(
                            "{} ago",
                            crate::quota::format_duration((now_ms - entry.modified_ms).max(0))
                        )
                    };
                    ui.weak(format!(
                        "{} · {} · {} · {age}",
                        if entry.folder.is_empty() {
                            "Ledger"
                        } else {
                            &entry.folder
                        },
                        entry.kind.as_deref().unwrap_or("entry"),
                        entry_date(entry.modified_ms)
                    ));
                    crate::ui::file_links::text(ui, &hit.snippet, false);
                    ui.separator();
                }
            });
        if let Some(entry) = pick {
            self.open_entry(entry);
        }
        if let Some(entry) = self.selected.clone() {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.heading(&entry.title);
                if ui.button("Read in Files").clicked()
                    && let Some(root) = crate::ledger::default_dir()
                {
                    crate::ui::file_viewer::request_open(
                        ui.ctx(),
                        crate::file_paths::Location {
                            path: root.join(&entry.path),
                            line: None,
                        },
                    );
                }
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Open in default editor"))
                    .clicked()
                {
                    self.send(Job::Open(entry.clone()));
                }
            });
            egui::ScrollArea::vertical()
                .id_salt(("ledger-entry", &entry.path))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(markdown) = &self.markdown {
                        let path = crate::ledger::default_dir().map(|root| root.join(&entry.path));
                        crate::ui::chat::markdown_with_base(
                            ui,
                            markdown,
                            &|_| false,
                            path.as_deref().and_then(std::path::Path::parent),
                        );
                    }
                });
        }
    }
}

fn entry_date(modified_ms: i64) -> String {
    if modified_ms == 0 {
        return "date unknown".into();
    }
    jiff::Timestamp::from_millisecond(modified_ms)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_else(|_| "date unknown".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(name: &str) -> Hit {
        Hit {
            entry: Entry {
                path: format!("stronghold/{name}.md").into(),
                title: name.into(),
                folder: "stronghold".into(),
                kind: Some("finding".into()),
                modified_ms: 1_792_022_400_000,
            },
            snippet: "A fixture entry".into(),
        }
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn frame(
        ctx: &egui::Context,
        pane: &mut LedgerModal,
        events: Vec<egui::Event>,
        time: f64,
    ) -> Vec<(String, egui::Pos2)> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 900.0),
                )),
                events,
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                pane.show_modal(
                    ui.ctx(),
                    &Shelf::default(),
                    1_792_022_400_000,
                    Maintenance::default(),
                );
                // Background navigation must not receive the modal's Enter/arrows/Escape.
                assert!(crate::ui::keys::take_commands(ui.ctx()).is_empty());
            },
        );
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    let label = text.galley.text();
                    if label.starts_with("Entry ") && shape.clip_rect.contains(text.pos) {
                        return Some((label.to_owned(), text.pos));
                    }
                }
                None
            })
            .collect()
    }

    #[test]
    fn modal_focus_keyboard_and_session_state() {
        let ctx = egui::Context::default();
        let (tx, jobs) = unbounded();
        let (_replies, rx) = unbounded();
        let mut pane = LedgerModal {
            open_requested: true,
            worker: Some(Worker { tx, rx }),
            shelf: Some(Shelf::default()),
            hits: vec![hit("One"), hit("Two")],
            ..Default::default()
        };
        frame(&ctx, &mut pane, vec![], 0.0);
        frame(&ctx, &mut pane, vec![], 0.1);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(egui::Id::new("ledger-query"))
        );
        frame(&ctx, &mut pane, vec![key(egui::Key::ArrowDown)], 0.2);
        assert_eq!(pane.cursor, 1);
        frame(&ctx, &mut pane, vec![key(egui::Key::Enter)], 0.3);
        assert!(matches!(jobs.try_recv().unwrap().1, Job::Read(entry) if entry.title == "Two"));
        pane.accept((pane.generation, Ok(Reply::Read("# Two\nBody".into()))));
        frame(&ctx, &mut pane, vec![key(egui::Key::Escape)], 0.4);
        assert!(!pane.is_open());
        for n in 5..15 {
            frame(&ctx, &mut pane, vec![], n as f64 / 10.0);
        }
        pane.open_requested = true;
        frame(&ctx, &mut pane, vec![], 1.5);
        assert_eq!(pane.cursor, 1);
        assert_eq!(pane.selected.as_ref().unwrap().title, "Two");
        assert_eq!(pane.markdown.as_deref(), Some("# Two\nBody"));
        assert!(
            jobs.is_empty(),
            "reopening must not reset the search or entry"
        );
        frame(&ctx, &mut pane, vec![key(egui::Key::ArrowUp)], 1.6);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(egui::Id::new("ledger-query"))
        );
        assert_eq!(pane.cursor, 0);
        frame(
            &ctx,
            &mut pane,
            vec![egui::Event::Text("needle".into())],
            1.7,
        );
        frame(&ctx, &mut pane, vec![key(egui::Key::Enter)], 1.8);
        assert!(
            matches!(jobs.try_recv().unwrap().1, Job::Search(query, Mode::Text) if query == "needle")
        );
        assert!(pane.selected.is_none());
        frame(&ctx, &mut pane, vec![key(egui::Key::Escape)], 1.9);
        pane.open_requested = true;
        frame(&ctx, &mut pane, vec![], 2.0);
        assert_eq!(pane.query, "needle");
    }

    #[test]
    fn closing_and_reopening_keeps_the_results_scroll_position() {
        let ctx = egui::Context::default();
        let (tx, _jobs) = unbounded();
        let (_replies, rx) = unbounded();
        let mut pane = LedgerModal {
            open_requested: true,
            worker: Some(Worker { tx, rx }),
            shelf: Some(Shelf::default()),
            hits: (0..30).map(|n| hit(&format!("Entry {n:02}"))).collect(),
            ..Default::default()
        };
        frame(&ctx, &mut pane, vec![], 0.0);
        let initial = frame(&ctx, &mut pane, vec![], 0.1);
        assert_eq!(initial[0].0, "Entry 00");
        frame(
            &ctx,
            &mut pane,
            vec![
                egui::Event::PointerMoved(egui::pos2(500.0, 350.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    delta: egui::vec2(0.0, -500.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            0.2,
        );
        for n in 3..20 {
            frame(&ctx, &mut pane, vec![], n as f64 / 10.0);
        }
        let scrolled = frame(&ctx, &mut pane, vec![], 2.0);
        assert!(!scrolled.is_empty());
        assert_ne!(scrolled[0].0, "Entry 00");
        frame(&ctx, &mut pane, vec![key(egui::Key::Escape)], 2.1);
        for n in 22..30 {
            frame(&ctx, &mut pane, vec![], n as f64 / 10.0);
        }
        pane.open_requested = true;
        frame(&ctx, &mut pane, vec![], 3.0);
        let reopened = frame(&ctx, &mut pane, vec![], 3.1);
        assert_eq!(reopened, scrolled);
    }

    #[test]
    fn an_old_search_cannot_replace_the_current_query() {
        let mut pane = LedgerModal {
            generation: 2,
            busy: true,
            ..Default::default()
        };
        pane.accept((1, Err("stale failure".into())));
        assert!(pane.busy);
        assert!(pane.error.is_none());
        pane.accept((2, Ok(Reply::Results(Results::default()))));
        assert!(!pane.busy);
    }
}

#[cfg(test)]
mod lorekeeper_tests {
    use super::*;
    use crate::ui::test_util::{after_clicks, click_label};

    #[test]
    fn linear_button_requests_the_pane_and_closes_the_modal() {
        let (tx, _jobs) = unbounded();
        let (_results, rx) = unbounded();
        let mut pane = LedgerModal {
            open_requested: true,
            worker: Some(Worker { tx, rx }),
            shelf: Some(Shelf::default()),
            ..Default::default()
        };
        click_label("Linear issues", |ui| {
            pane.show_modal(ui.ctx(), &Shelf::default(), 0, Maintenance::default());
        });
        assert!(pane.linear_requested);
        assert!(!pane.is_open());
    }

    fn texts(output: &egui::FullOutput) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        output.shapes.iter().for_each(|c| walk(&c.shape, &mut out));
        out
    }

    #[test]
    fn report_details_show_archive_categories_fold_targets_and_the_live_manifest() {
        use crate::lorekeeper::report::{Action, Item, Report, SavedReport};
        let item = |path: &str, action| Item {
            path: path.into(),
            action,
            reason: "Checked".into(),
            target: None,
            category: None,
            draft: None,
        };
        let report = Report {
            checked: 2,
            folded: 1,
            archived: 1,
            items: vec![
                Item {
                    target: Some("repo/core.md".into()),
                    ..item("repo/fold.md", Action::Fold)
                },
                Item {
                    category: Some(crate::lorekeeper::archive::Category::Closed),
                    ..item("repo/old.md", Action::Archive)
                },
            ],
            ..Report::default()
        };
        for dry_run in [false, true] {
            let saved = SavedReport {
                at_ms: 0,
                run_id: "1".into(),
                terminal: "t".into(),
                snapshot: "/snapshot".into(),
                report: Report {
                    dry_run,
                    ..report.clone()
                },
            };
            let mut pane = LedgerModal::default();
            let output = after_clicks(&["Last report details"], |ui| {
                pane.maintenance(
                    ui,
                    0,
                    &Maintenance {
                        report: Some(&saved),
                        ..Default::default()
                    },
                )
            });
            let texts = texts(&output);
            for expected in [
                "fold · repo/fold.md: Checked",
                "→ repo/core.md",
                "archive (closed) · repo/old.md: Checked",
            ] {
                assert!(texts.iter().any(|t| t == expected), "{expected}: {texts:?}");
            }
            assert!(
                texts
                    .iter()
                    .any(|t| t.contains("1 folded into 0 new core · 1 archived"))
            );
            assert!(
                texts
                    .iter()
                    .any(|t| t.starts_with("Report: ") && t.ends_with("lorekeeper/reports/1.json"))
            );
            assert_eq!(
                texts.iter().any(|t| t.starts_with("Archive manifest: ")
                    && t.ends_with("ledger-forgotten/manifest.jsonl")),
                !dry_run
            );
        }
    }

    #[test]
    fn tend_button_raises_one_request_and_is_disabled_during_a_run() {
        let (tx, _jobs) = unbounded();
        let (_results, rx) = unbounded();
        let mut pane = LedgerModal {
            worker: Some(Worker { tx, rx }),
            ..Default::default()
        };
        for busy in [false, true] {
            pane.tend_requested = false;
            click_label("Tend the Ledger", |ui| {
                pane.maintenance(
                    ui,
                    0,
                    &Maintenance {
                        tending: busy,
                        ..Default::default()
                    },
                )
            });
            assert_eq!(pane.tend_requested, !busy);
        }
    }
}
