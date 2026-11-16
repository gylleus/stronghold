//! "New dwarf…" dialog: pick where (a worktree, a new worktree, or a run as its worker), the
//! agent and an initial prompt; see the planned `orca` commands; launch and watch each step.

use std::sync::mpsc::{Receiver, TryRecvError};

use eframe::egui::{self, Color32, RichText};

use crate::clan::ClanData;
use crate::orca::spawn::WorkerPlacement;
use crate::spawn::exec::JobId;
use crate::spawn::{
    Agent, Catalog, LiveAgent, ModeName, SpawnEvent, SpawnOutcome, SpawnPlan, SpawnRequest,
    SpawnTarget, StepStatus, build_plan, exec::SpawnFailure, name_conflict, new_worktree_of,
};

/// Longest run objective or terminal label shown in a picker.
const LABEL_CHARS: usize = 70;

/// Where a worker runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkerPlace {
    #[default]
    NewWorktree,
    Worktree,
    Terminal,
}

impl WorkerPlace {
    const ALL: [WorkerPlace; 3] = [
        WorkerPlace::NewWorktree,
        WorkerPlace::Worktree,
        WorkerPlace::Terminal,
    ];

    fn label(self) -> &'static str {
        match self {
            WorkerPlace::NewWorktree => "New worktree",
            WorkerPlace::Worktree => "Existing worktree",
            WorkerPlace::Terminal => "Existing terminal",
        }
    }
}

/// A run the dialog offers for worker mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunChoice {
    pub id: String,
    pub label: String,
    pub coordinator: Option<String>,
}

/// A live terminal the dialog offers for a worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalChoice {
    pub handle: String,
    pub label: String,
    pub worktree_id: Option<String>,
    pub worktree_path: Option<String>,
}

/// The clan facts the dialog needs besides Orca's repo and worktree lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpawnClan {
    pub runs: Vec<RunChoice>,
    pub terminals: Vec<TerminalChoice>,
    /// Live agents, named when a new worktree's name is taken.
    pub agents: Vec<LiveAgent>,
}

impl SpawnClan {
    pub fn from_data(data: Option<&ClanData>) -> Self {
        let Some(data) = data else {
            return Self::default();
        };
        let runs = data
            .runs
            .iter()
            .filter(|r| !r.legacy)
            .map(|r| RunChoice {
                id: r.id.clone(),
                label: shorten(&format!(
                    "{} · {}",
                    r.id,
                    r.objective.as_deref().unwrap_or("(no objective)")
                )),
                coordinator: r.coordinator_handle.clone(),
            })
            .collect();
        let terminals = data
            .terminals
            .iter()
            .filter(|t| t.connected && !t.orphaned && t.agent_identity.is_some())
            .map(|t| TerminalChoice {
                handle: t.handle.clone(),
                label: shorten(&format!(
                    "{} · {}",
                    t.title.as_deref().unwrap_or(&t.handle),
                    t.branch_name().unwrap_or("?")
                )),
                worktree_id: t.worktree_id.clone(),
                worktree_path: t.worktree_path.clone(),
            })
            .collect();
        Self {
            runs,
            terminals,
            agents: Vec::new(),
        }
    }

    /// Adds the snapshot's live agents.
    pub fn with_agents(mut self, snapshot: Option<&crate::model::ClanSnapshot>) -> Self {
        self.agents = snapshot.map(LiveAgent::from_snapshot).unwrap_or_default();
        self
    }
}

fn shorten(s: &str) -> String {
    if s.chars().count() <= LABEL_CHARS {
        return s.to_string();
    }
    let cut: String = s.chars().take(LABEL_CHARS - 1).collect();
    format!("{cut}…")
}

/// What the form holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpawnForm {
    pub mode: ModeName,
    pub repo_id: Option<String>,
    pub worktree_id: Option<String>,
    pub name: String,
    pub base_branch: String,
    pub linear_issue: String,
    pub run_id: Option<String>,
    pub place: WorkerPlace,
    pub terminal: Option<String>,
    pub title: String,
    /// None follows the saved, quota-aware default.
    pub agent: Option<Agent>,
    pub coordinator: bool,
    pub spawn_settings: crate::spawn::SpawnSettings,
    pub quotas: crate::quota::Quotas,
    pub model: String,
    pub effort: Option<String>,
    pub prompt: String,
    pub label: String,
    pub link: String,
    /// Let Orca suffix a taken new worktree name instead of refusing it.
    pub allow_suffix: bool,
    /// The saved default model and effort of new dwarves, used when `model` is blank.
    pub dwarves: crate::spawn::DwarfSettings,
}

impl SpawnForm {
    pub fn defaults(&self) -> crate::spawn::settings::SpawnDefaults {
        self.spawn_settings.defaults(
            &self.quotas,
            &self.dwarves,
            self.agent,
            Some(self.model.trim().to_owned()).filter(|m| !m.is_empty()),
            self.effort.clone(),
            self.coordinator && self.mode != ModeName::Worker,
        )
    }

    /// The request the form describes, or what is missing.
    pub fn request(&self, catalog: &Catalog, clan: &SpawnClan) -> Result<SpawnRequest, String> {
        let worktree = || {
            let id = self.worktree_id.as_deref().ok_or("pick a worktree")?;
            catalog
                .worktree(id)
                .ok_or_else(|| "the picked worktree is gone; pick again".to_string())
        };
        let repo = || {
            let id = self.repo_id.as_deref().ok_or("pick a repo")?;
            catalog
                .repo(id)
                .map(|r| r.id.clone())
                .ok_or_else(|| "the picked repo is gone; pick again".to_string())
        };
        let target = match self.mode {
            ModeName::Worktree => {
                let wt = worktree()?;
                SpawnTarget::Worktree {
                    worktree_id: wt.id.clone(),
                    path: wt.path.clone(),
                }
            }
            ModeName::NewWorktree => SpawnTarget::NewWorktree {
                repo_id: repo()?,
                name: self.name.clone(),
                base_branch: Some(self.base_branch.clone()).filter(|b| !b.trim().is_empty()),
            },
            ModeName::Worker => {
                let run_id = self.run_id.as_deref().ok_or("pick a run")?;
                let run = clan
                    .runs
                    .iter()
                    .find(|r| r.id == run_id)
                    .ok_or("the picked run is gone; pick again")?;
                let (placement, path) = match self.place {
                    WorkerPlace::NewWorktree => (
                        WorkerPlacement::NewWorktree {
                            repo_id: repo()?,
                            name: self.name.clone(),
                        },
                        None,
                    ),
                    WorkerPlace::Worktree => {
                        let wt = worktree()?;
                        (
                            WorkerPlacement::Worktree {
                                worktree_id: wt.id.clone(),
                            },
                            Some(wt.path.clone()),
                        )
                    }
                    WorkerPlace::Terminal => {
                        let handle = self.terminal.as_deref().ok_or("pick a terminal")?;
                        let t = clan
                            .terminals
                            .iter()
                            .find(|t| t.handle == handle)
                            .ok_or("the picked terminal is gone; pick again")?;
                        (
                            WorkerPlacement::Terminal {
                                worktree_id: t.worktree_id.clone().unwrap_or_default(),
                                handle: t.handle.clone(),
                            },
                            t.worktree_path.clone(),
                        )
                    }
                };
                SpawnTarget::Worker {
                    run_id: run.id.clone(),
                    coordinator: run.coordinator.clone().unwrap_or_default(),
                    placement,
                    title: Some(self.title.clone()).filter(|t| !t.trim().is_empty()),
                    path,
                }
            }
        };
        let defaults = self.defaults();
        Ok(SpawnRequest {
            target,
            agent: defaults.agent,
            model: defaults.model,
            effort: defaults.effort,
            prompt: if self.link.trim().is_empty() || self.prompt.contains(self.link.trim()) {
                self.prompt.clone()
            } else {
                format!("{}\n\nSource link: {}", self.prompt, self.link.trim())
            },
            label: Some(self.label.trim().to_owned()).filter(|s| !s.is_empty()),
            linear_issue: Some(self.linear_issue.trim().to_owned()).filter(|s| !s.is_empty()),
            resume: None,
        })
    }

    /// The plan the form describes, or what is missing.
    pub fn plan(&self, catalog: &Catalog, clan: &SpawnClan) -> Result<SpawnPlan, String> {
        let request = self.request(catalog, clan)?;
        let plan = build_plan(&request).map_err(|e| e.0)?;
        if !self.allow_suffix
            && let Some((repo_id, name)) = new_worktree_of(&plan.request)
            && let Some(conflict) = name_conflict(catalog, repo_id, name, &[])
        {
            return Err(conflict.message(&clan.agents));
        }
        Ok(plan)
    }
}

/// Orca's repo and worktree lists as the dialog has them.
#[derive(Debug, Default)]
enum CatalogState {
    #[default]
    Unloaded,
    Loading(Receiver<Result<Catalog, String>>),
    Ready(Catalog),
    Failed(String),
}

/// A launched plan and how far it got.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnJobView {
    pub job: JobId,
    pub plan: SpawnPlan,
    pub statuses: Vec<StepStatus>,
    pub result: Option<Result<SpawnOutcome, SpawnFailure>>,
}

impl SpawnJobView {
    pub fn new(job: JobId, plan: SpawnPlan) -> Self {
        let statuses = vec![StepStatus::Pending; plan.steps.len()];
        Self {
            job,
            plan,
            statuses,
            result: None,
        }
    }

    pub fn running(&self) -> bool {
        self.result.is_none()
    }

    /// Applies one of this job's events.
    pub fn apply(&mut self, event: &SpawnEvent) {
        match event {
            SpawnEvent::Planned { plan, .. } => {
                if self.plan.steps != plan.steps {
                    *self = Self::new(self.job, (**plan).clone());
                }
            }
            SpawnEvent::Step { index, status, .. } => {
                if let Some(slot) = self.statuses.get_mut(*index) {
                    *slot = status.clone();
                }
            }
            SpawnEvent::Done { result, .. } => self.result = Some(result.clone()),
        }
    }
}

/// The dialog's state.
#[derive(Debug, Default)]
pub struct SpawnDialog {
    pub open: bool,
    pub form: SpawnForm,
    catalog: CatalogState,
    /// A sidebar repo name to preselect once the lists are loaded.
    wanted_repo: Option<String>,
    job: Option<SpawnJobView>,
    prompts: Vec<String>,
    history_index: Option<usize>,
    history_draft: String,
    kickoff: Option<crate::spawn::kickoff::Kickoff>,
    resolve_kickoff_repo: bool,
    kickoff_template: String,
    generated_prompt: String,
}

impl SpawnDialog {
    pub fn memory(&self) -> crate::persist::SpawnMemory {
        crate::persist::SpawnMemory {
            repo_id: self.form.repo_id.clone(),
            worktree_id: self.form.worktree_id.clone(),
            mode: self.form.mode.as_str().into(),
            agent: self.form.agent.map(|agent| agent.as_str().into()),
            prompts: self.prompts.clone(),
        }
    }

    pub fn restore(&mut self, memory: crate::persist::SpawnMemory) {
        self.form.repo_id = memory.repo_id;
        self.form.worktree_id = memory.worktree_id;
        self.form.mode = ModeName::parse(&memory.mode).unwrap_or_default();
        self.form.agent = memory.agent.as_deref().and_then(Agent::parse);
        self.prompts = memory
            .prompts
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .take(10)
            .collect();
    }

    /// Opens a draft for review. No runner is called and no launch key is synthesized.
    pub fn open_kickoff(&mut self, kickoff: crate::spawn::kickoff::Kickoff) {
        self.open(kickoff.repo.as_deref());
        // A source must resolve its own location, never silently inherit an unrelated repo.
        self.form.repo_id = None;
        self.form.worktree_id = None;
        self.form.run_id = None;
        self.form.terminal = None;
        self.form.name = kickoff.worktree_name();
        self.form.title = kickoff.label.clone();
        self.form.label = kickoff.label.clone();
        self.form.linear_issue = kickoff.linear_issue.clone();
        self.form.link = kickoff.link.clone();
        self.form.base_branch.clear();
        self.form.allow_suffix = false;
        self.kickoff_template = crate::playbook::Playbook::locate()
            .and_then(|p| p.read(crate::playbook::KICKOFF))
            .unwrap_or_else(|_| include_str!("../../playbook/KICKOFF-TEMPLATE.md").into());
        self.form.prompt = kickoff.prompt(&self.kickoff_template, None);
        self.generated_prompt = self.form.prompt.clone();
        self.kickoff = Some(kickoff);
        self.resolve_kickoff_repo = true;
        self.history_index = None;
    }

    fn refresh_kickoff(&mut self) {
        if self.form.prompt != self.generated_prompt {
            return; // Preserve the user's edits.
        }
        if let Some(kickoff) = &self.kickoff {
            let mut kickoff = kickoff.clone();
            kickoff.label = self.form.label.clone();
            kickoff.linear_issue = self.form.linear_issue.clone();
            kickoff.link = self.form.link.clone();
            let repo = self
                .catalog()
                .and_then(|c| c.repo(self.form.repo_id.as_deref()?));
            self.form.prompt = kickoff.prompt(&self.kickoff_template, repo);
            self.generated_prompt = self.form.prompt.clone();
        }
    }

    fn recall_prompt(&mut self, older: bool) {
        if self.prompts.is_empty() {
            return;
        }
        let next = match (older, self.history_index) {
            (true, None) => {
                self.history_draft = self.form.prompt.clone();
                Some(0)
            }
            (true, Some(i)) => Some((i + 1).min(self.prompts.len() - 1)),
            (false, Some(0)) => None,
            (false, Some(i)) => Some(i - 1),
            (false, None) => return,
        };
        self.form.prompt =
            next.map_or_else(|| self.history_draft.clone(), |i| self.prompts[i].clone());
        self.history_index = next;
        self.kickoff = None;
    }

    fn prompt_field(&mut self, ui: &mut egui::Ui) -> bool {
        let id = ui.make_persistent_id("spawn_prompt");
        let focused = ui.memory(|m| m.has_focus(id));
        let browsing = self.history_index.is_some();
        let up = focused
            && (self.form.prompt.is_empty() || browsing)
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
        let down = focused
            && browsing
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
        ui.horizontal(|ui| {
            ui.label("Initial prompt");
            let clicked = ui.add_enabled(!self.prompts.is_empty(), egui::Button::new("↑ Recent prompt"))
                .on_hover_text("Last 10 launches, newest first. ↑ in an empty prompt recalls; ↓ returns to your draft.").clicked();
            if up || clicked { self.recall_prompt(true); }
            if down { self.recall_prompt(false); }
            if let Some(i) = self.history_index { ui.weak(format!("{} / {}", i + 1, self.prompts.len())); }
        });
        let before = self.form.prompt.clone();
        let submit = prompt_field(ui, &mut self.form.prompt);
        if self.form.prompt != before {
            self.history_index = None;
        }
        submit
    }

    /// Opens the dialog, preselecting the repo the sidebar calls `repo` (if any), and reloads
    /// Orca's lists.
    pub fn open(&mut self, repo: Option<&str>) {
        self.open = true;
        if !self.job.as_ref().is_some_and(SpawnJobView::running) {
            self.job = None;
        }
        if !matches!(self.catalog, CatalogState::Loading(_)) {
            self.catalog = CatalogState::Unloaded;
        }
        self.wanted_repo = repo.map(str::to_owned);
        self.resolve_kickoff_repo = false;
    }

    /// Sets the lists directly (tests, or a caller that already has them).
    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = CatalogState::Ready(catalog);
        self.apply_wanted_repo();
        self.refresh_kickoff();
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        match &self.catalog {
            CatalogState::Ready(c) => Some(c),
            _ => None,
        }
    }

    pub fn job(&self) -> Option<&SpawnJobView> {
        self.job.as_ref()
    }

    /// The app launched `plan` as `job`.
    pub fn started(&mut self, job: JobId, plan: SpawnPlan) {
        let prompt = plan.request.prompt.clone();
        if !prompt.trim().is_empty() {
            self.prompts.insert(0, prompt);
            self.prompts.truncate(10);
        }
        self.form.prompt.clear();
        self.form.name.clear();
        self.form.label.clear();
        self.form.title.clear();
        self.form.linear_issue.clear();
        self.form.link.clear();
        self.history_index = None;
        self.history_draft.clear();
        self.kickoff = None;
        self.generated_prompt.clear();
        self.job = Some(SpawnJobView::new(job, plan));
    }

    /// Applies a runner event if it belongs to the dialog's job.
    pub fn on_event(&mut self, event: &SpawnEvent) {
        if let Some(job) = &mut self.job
            && job.job == event.job()
        {
            job.apply(event);
        }
    }

    fn apply_wanted_repo(&mut self) {
        let CatalogState::Ready(catalog) = &self.catalog else {
            return;
        };
        let repo = if std::mem::take(&mut self.resolve_kickoff_repo) {
            self.kickoff.as_ref().and_then(|k| k.repo_in(catalog))
        } else {
            self.wanted_repo
                .as_deref()
                .and_then(|name| catalog.find_repo(name))
        };
        if let Some(repo) = repo {
            let id = repo.id.clone();
            let main = catalog.worktrees_of(&id).first().map(|w| w.id.clone());
            self.form.repo_id = Some(id);
            self.form.worktree_id = main;
        }
        self.wanted_repo = None;
    }

    fn poll_catalog(&mut self, ctx: &egui::Context) {
        match &self.catalog {
            CatalogState::Unloaded => {
                let ctx = ctx.clone();
                let rx = Catalog::fetch_async(Some(Box::new(move || ctx.request_repaint())));
                self.catalog = CatalogState::Loading(rx);
            }
            CatalogState::Loading(rx) => match rx.try_recv() {
                Ok(Ok(catalog)) => self.set_catalog(catalog),
                Ok(Err(e)) => self.catalog = CatalogState::Failed(e),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.catalog = CatalogState::Failed("the listing thread stopped".into());
                }
            },
            CatalogState::Ready(_) | CatalogState::Failed(_) => {}
        }
    }

    /// Draws the dialog; returns the plan to launch when the user pressed Launch (or ⌘↩).
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        clan: &SpawnClan,
        dwarves: &crate::spawn::DwarfSettings,
    ) -> Option<SpawnPlan> {
        if !self.open {
            return None;
        }
        self.form.dwarves = dwarves.clone();
        self.poll_catalog(ctx);
        let mut open = true;
        let mut launch = None;
        let form_height = (ctx.content_rect().height() * 0.55).max(240.0);
        egui::Window::new("New dwarf")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(620.0)
            .default_height(form_height + 90.0)
            .show(ctx, |ui| launch = self.contents(ui, clan, form_height));
        if !open {
            self.open = false;
        }
        launch
    }

    /// The form and planned commands scroll within `form_height`; the launch row, progress and
    /// result stay visible below them.
    fn contents(
        &mut self,
        ui: &mut egui::Ui,
        clan: &SpawnClan,
        form_height: f32,
    ) -> Option<SpawnPlan> {
        let catalog = match &self.catalog {
            CatalogState::Ready(c) => c.clone(),
            CatalogState::Failed(e) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("Orca: {e}"));
                if ui.button("Retry").clicked() {
                    self.catalog = CatalogState::Unloaded;
                }
                return None;
            }
            _ => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading Orca's repos and worktrees…");
                });
                return None;
            }
        };
        let running = self.job.as_ref().is_some_and(SpawnJobView::running);
        let mut launch = false;
        let mut plan = Err(String::new());
        egui::ScrollArea::vertical()
            .max_height(form_height.min((ui.available_height() - 60.0).max(120.0)))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add_enabled_ui(!running, |ui| {
                    self.quota_line(ui);
                    if self.kickoff.is_some() {
                        ui.weak("Review the kickoff and replace FILL IN before launching. Pick a worktree if the source has no known repo.");
                    }
                    self.form_fields(ui, &catalog, clan);
                    self.refresh_kickoff();
                    launch = self.prompt_field(ui);
                });
                plan = if self.form.prompt.trim().is_empty() {
                    Err("write a prompt".into())
                } else {
                    self.form.plan(&catalog, clan)
                };
                ui.add_space(4.0);
                planned_commands(ui, &plan);
            });
        ui.separator();
        ui.horizontal(|ui| {
            let ready = plan.is_ok() && !running;
            let button = ui
                .add_enabled(
                    ready,
                    crate::ui::widgets::primary_button(ui, ready, "Launch"),
                )
                .on_hover_text("⌘↩ in the prompt also launches");
            launch |= button.clicked();
            launch &= ready;
            if let Err(e) = &plan
                && !running
            {
                ui.label(RichText::new(e).weak());
            }
        });
        if let Some(job) = &self.job {
            job_view(ui, job);
        }
        if launch { plan.ok() } else { None }
    }

    fn quota_line(&mut self, ui: &mut egui::Ui) {
        let now = crate::control::server::now_ms();
        ui.label(self.form.quotas.summary(now));
        let warn = self
            .form
            .quotas
            .claude_weekly()
            .is_some_and(|w| w.used_percent >= crate::quota::WARN_PERCENT)
            || self.form.spawn_settings.quota_active(&self.form.quotas);
        if warn {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, "Claude weekly quota is high.");
                if ui.button("Use Codex").clicked() {
                    self.form.agent = Some(Agent::Codex);
                    self.form.model.clear();
                    self.form.effort = None;
                }
            });
        }
        if let Some(note) = self.form.defaults().quota_note {
            ui.weak(note);
        }
        ui.separator();
    }

    fn form_fields(&mut self, ui: &mut egui::Ui, catalog: &Catalog, clan: &SpawnClan) {
        let form = &mut self.form;
        ui.horizontal(|ui| {
            ui.label("Mode");
            for mode in ModeName::ALL {
                ui.radio_value(&mut form.mode, mode, mode.label());
            }
        });
        if form.mode != ModeName::Worker {
            ui.checkbox(
                &mut form.coordinator,
                "Coordinator (plans and delegates work)",
            );
        }
        egui::Grid::new("spawn_form")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                match form.mode {
                    ModeName::Worktree => {
                        ui.label("Worktree");
                        worktree_picker(ui, catalog, form);
                        ui.end_row();
                    }
                    ModeName::NewWorktree => {
                        new_worktree_fields(ui, catalog, form);
                    }
                    ModeName::Worker => {
                        ui.label("Run");
                        run_picker(ui, clan, form);
                        ui.end_row();
                        ui.label("Worker in");
                        ui.horizontal(|ui| {
                            for place in WorkerPlace::ALL {
                                ui.radio_value(&mut form.place, place, place.label());
                            }
                        });
                        ui.end_row();
                        match form.place {
                            WorkerPlace::NewWorktree => {
                                ui.label("Repo");
                                repo_picker(ui, catalog, form);
                                ui.end_row();
                                ui.label("Name");
                                ui.add(
                                    egui::TextEdit::singleline(&mut form.name)
                                        .hint_text("new worktree name"),
                                );
                                ui.end_row();
                                ui.label("");
                                suffix_checkbox(ui, form);
                                ui.end_row();
                            }
                            WorkerPlace::Worktree => {
                                ui.label("Worktree");
                                worktree_picker(ui, catalog, form);
                                ui.end_row();
                            }
                            WorkerPlace::Terminal => {
                                ui.label("Terminal");
                                terminal_picker(ui, clan, form);
                                ui.end_row();
                            }
                        }
                        ui.label("Task title");
                        ui.add(
                            egui::TextEdit::singleline(&mut form.title)
                                .hint_text("defaults to the prompt's first line"),
                        );
                        ui.end_row();
                    }
                }
                ui.label("Label");
                ui.add(
                    egui::TextEdit::singleline(&mut form.label)
                        .hint_text("optional dwarf label")
                        .desired_width(480.0),
                );
                ui.end_row();
                ui.label("Source link");
                ui.add(
                    egui::TextEdit::singleline(&mut form.link)
                        .hint_text("optional source URL")
                        .desired_width(480.0),
                );
                ui.end_row();
                ui.label("Linear issue");
                ui.add(
                    egui::TextEdit::singleline(&mut form.linear_issue)
                        .hint_text("optional: VROOM-123 or Linear URL"),
                );
                ui.end_row();
                ui.label("Agent");
                let previous_agent = form.agent;
                ui.horizontal(|ui| {
                    let default = form.spawn_settings.defaults(
                        &form.quotas,
                        &form.dwarves,
                        None,
                        Some(form.model.trim().to_owned()).filter(|m| !m.is_empty()),
                        None,
                        form.coordinator && form.mode != ModeName::Worker,
                    );
                    ui.radio_value(
                        &mut form.agent,
                        None,
                        format!("Default ({})", default.agent.label()),
                    );
                    for agent in Agent::ALL {
                        ui.radio_value(&mut form.agent, Some(agent), agent.label());
                    }
                });
                ui.end_row();
                if previous_agent != form.agent {
                    form.model.clear();
                    form.effort = None;
                }
                ui.label("Model");
                let model_locked =
                    form.mode == ModeName::Worker && form.place == WorkerPlace::Terminal;
                let agent = form.defaults().agent;
                ui.add_enabled_ui(!model_locked, |ui| {
                    let mut model = (!form.model.trim().is_empty()).then(|| form.model.clone());
                    let before = (model.clone(), form.effort.clone());
                    if agent == Agent::Codex {
                        crate::ui::codex_model::picker(ui, "spawn", &mut model, &mut form.effort);
                    } else {
                        crate::ui::settings::king::spawn_model_picker(
                            ui,
                            &mut model,
                            &mut form.effort,
                        );
                    }
                    if before != (model.clone(), form.effort.clone())
                        && (model.is_some() || form.effort.is_some())
                    {
                        form.agent = Some(agent);
                    }
                    form.model = model.unwrap_or_default();
                });

                ui.end_row();
            });
    }
}

fn planned_commands(ui: &mut egui::Ui, plan: &Result<SpawnPlan, String>) {
    egui::CollapsingHeader::new("Planned commands")
        .default_open(true)
        .show(ui, |ui| match plan {
            Ok(plan) => {
                for (i, line) in plan.display_lines().iter().enumerate() {
                    ui.label(
                        RichText::new(format!("{}. {line}", i + 1))
                            .monospace()
                            .small(),
                    );
                }
            }
            Err(e) => {
                ui.label(RichText::new(e).italics().weak());
            }
        });
}

fn new_worktree_fields(ui: &mut egui::Ui, catalog: &Catalog, form: &mut SpawnForm) {
    ui.label("Repo");
    repo_picker(ui, catalog, form);
    ui.end_row();
    ui.label("Name");
    ui.add(egui::TextEdit::singleline(&mut form.name).hint_text("e.g. fix-checkout-flake"));
    ui.end_row();
    ui.label("");
    suffix_checkbox(ui, form);
    ui.end_row();
    let base = form
        .repo_id
        .as_deref()
        .and_then(|id| catalog.repo(id))
        .and_then(|r| r.worktree_base_ref.clone())
        .unwrap_or_else(|| "repo default".into());
    ui.label("Base ref");
    ui.add(egui::TextEdit::singleline(&mut form.base_branch).hint_text(base));
    ui.end_row();
}

fn suffix_checkbox(ui: &mut egui::Ui, form: &mut SpawnForm) {
    ui.checkbox(
        &mut form.allow_suffix,
        "Allow a suffixed name (name-2) if taken",
    )
    .on_hover_text(
        "Off: a name whose worktree or branch exists is refused, so the same work isn't \
             started twice. On: Orca picks the next free name.",
    );
}

fn repo_picker(ui: &mut egui::Ui, catalog: &Catalog, form: &mut SpawnForm) {
    let selected = form
        .repo_id
        .as_deref()
        .and_then(|id| catalog.repo(id))
        .map_or("pick a repo", |r| r.name());
    egui::ComboBox::from_id_salt("spawn_repo")
        .selected_text(selected)
        .width(300.0)
        .show_ui(ui, |ui| {
            for group in catalog.groups() {
                let id = group.repo.id.clone();
                if ui
                    .selectable_label(form.repo_id.as_ref() == Some(&id), group.repo.name())
                    .on_hover_text(&group.repo.path)
                    .clicked()
                {
                    form.repo_id = Some(id);
                }
            }
        });
}

/// Worktrees grouped by repo, the picked repo's group first.
fn worktree_picker(ui: &mut egui::Ui, catalog: &Catalog, form: &mut SpawnForm) {
    let selected = form
        .worktree_id
        .as_deref()
        .and_then(|id| catalog.worktree(id))
        .map_or_else(
            || "pick a worktree".to_string(),
            |w| {
                let repo = w
                    .repo()
                    .and_then(|r| catalog.repo(r))
                    .map_or("?", |r| r.name());
                format!("{repo} / {}", w.name())
            },
        );
    let mut groups = catalog.groups();
    if let Some(repo) = &form.repo_id {
        groups.sort_by_key(|g| &g.repo.id != repo);
    }
    egui::ComboBox::from_id_salt("spawn_worktree")
        .selected_text(selected)
        .width(360.0)
        .height(420.0)
        .show_ui(ui, |ui| {
            for group in groups.iter().filter(|g| !g.worktrees.is_empty()) {
                ui.label(RichText::new(group.repo.name()).strong());
                for wt in &group.worktrees {
                    let text = match wt.branch_name() {
                        Some(branch) if branch != wt.name() => {
                            format!("   {} · {branch}", wt.name())
                        }
                        _ => format!("   {}", wt.name()),
                    };
                    if ui
                        .selectable_label(form.worktree_id.as_ref() == Some(&wt.id), text)
                        .on_hover_text(&wt.path)
                        .clicked()
                    {
                        form.worktree_id = Some(wt.id.clone());
                        form.repo_id = Some(group.repo.id.clone());
                    }
                }
            }
        });
}

fn run_picker(ui: &mut egui::Ui, clan: &SpawnClan, form: &mut SpawnForm) {
    let selected = form
        .run_id
        .as_deref()
        .and_then(|id| clan.runs.iter().find(|r| r.id == id))
        .map_or("pick a run", |r| r.label.as_str());
    egui::ComboBox::from_id_salt("spawn_run")
        .selected_text(selected)
        .width(420.0)
        .show_ui(ui, |ui| {
            if clan.runs.is_empty() {
                ui.label(RichText::new("no runs").weak());
            }
            for run in &clan.runs {
                if ui
                    .selectable_label(form.run_id.as_ref() == Some(&run.id), &run.label)
                    .clicked()
                {
                    form.run_id = Some(run.id.clone());
                }
            }
        });
}

fn terminal_picker(ui: &mut egui::Ui, clan: &SpawnClan, form: &mut SpawnForm) {
    let selected = form
        .terminal
        .as_deref()
        .and_then(|h| clan.terminals.iter().find(|t| t.handle == h))
        .map_or("pick an agent terminal", |t| t.label.as_str());
    egui::ComboBox::from_id_salt("spawn_terminal")
        .selected_text(selected)
        .width(420.0)
        .show_ui(ui, |ui| {
            for t in &clan.terminals {
                if ui
                    .selectable_label(form.terminal.as_ref() == Some(&t.handle), &t.label)
                    .on_hover_text(&t.handle)
                    .clicked()
                {
                    form.terminal = Some(t.handle.clone());
                }
            }
        });
}

/// The prompt box; true when ⌘↩ was pressed in it.
fn prompt_field(ui: &mut egui::Ui, prompt: &mut String) -> bool {
    let id = ui.make_persistent_id("spawn_prompt");
    let focused = ui.memory(|m| m.has_focus(id));
    let submit =
        focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
    let response = ui.add(
        egui::TextEdit::multiline(prompt)
            .id(id)
            .desired_rows(6)
            .desired_width(f32::INFINITY)
            .hint_text("What should the dwarf do? (⌘↩ to launch)"),
    );
    crate::ui::widgets::focus_ring(ui, &response);
    submit
}

fn job_view(ui: &mut egui::Ui, job: &SpawnJobView) {
    ui.separator();
    let dark = ui.visuals().dark_mode;
    let green = if dark {
        Color32::from_rgb(120, 200, 120)
    } else {
        Color32::from_rgb(30, 130, 50)
    };
    let amber = Color32::from_rgb(215, 160, 40);
    let error = ui.visuals().error_fg_color;
    for (step, status) in job.plan.steps.iter().zip(&job.statuses) {
        ui.horizontal_wrapped(|ui| {
            match status {
                StepStatus::Pending => {
                    ui.label(RichText::new("○").weak());
                }
                StepStatus::Running => {
                    ui.spinner();
                }
                StepStatus::Done(_) => {
                    ui.label(RichText::new("✔").color(green));
                }
                StepStatus::Warned(_) => {
                    ui.label(RichText::new("⚠").color(amber));
                }
                StepStatus::Skipped(_) => {
                    ui.label(RichText::new("–").weak());
                }
                StepStatus::Failed(_) => {
                    ui.label(RichText::new("✖").color(error));
                }
            }
            ui.label(step.title());
            let note = match status {
                StepStatus::Done(Some(n)) | StepStatus::Skipped(n) => Some(n),
                StepStatus::Warned(n) | StepStatus::Failed(n) => Some(n),
                _ => None,
            };
            if let Some(note) = note {
                let text = RichText::new(note).small();
                ui.label(match status {
                    StepStatus::Failed(_) => text.color(error),
                    StepStatus::Warned(_) => text.color(amber),
                    _ => text.weak(),
                });
            }
        });
    }
    match &job.result {
        None => {}
        Some(Ok(outcome)) => {
            let text = match (&outcome.context.handle, outcome.verified) {
                (Some(h), true) => format!("Started in {h}; it will be selected when it appears."),
                (Some(h), false) => format!("Launched in {h}, but the start is unconfirmed."),
                (None, _) => "Launched.".to_string(),
            };
            ui.label(RichText::new(text).color(if outcome.verified { green } else { amber }));
        }
        Some(Err(failure)) => {
            ui.colored_label(error, failure.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    use super::*;
    use crate::orca::spawn::{parse_repo_list, parse_worktree_list};
    use crate::spawn::exec::SpawnOutcome;
    use crate::spawn::{SpawnContext, Step};

    const WT_ID: &str = "f2c8fcb1-8fa7-4763-8986-a597cba57cdd::/Users/k/orca/workspaces/storefront/hack-77-admin-speed";
    const REPO_ID: &str = "f2c8fcb1-8fa7-4763-8986-a597cba57cdd";

    fn catalog() -> Catalog {
        let repos = include_bytes!("../../tests/fixtures/orca/repo_list.json");
        let worktrees = include_bytes!("../../tests/fixtures/orca/worktree_list.json");
        Catalog {
            repos: parse_repo_list(repos).unwrap().repos,
            worktrees: parse_worktree_list(worktrees).unwrap().worktrees,
        }
    }

    fn clan() -> SpawnClan {
        SpawnClan {
            runs: vec![RunChoice {
                id: "run_1".into(),
                label: "run_1 · ship it".into(),
                coordinator: Some("term_coord".into()),
            }],
            terminals: vec![TerminalChoice {
                handle: "term_w".into(),
                label: "worker · main".into(),
                worktree_id: Some(WT_ID.into()),
                worktree_path: Some("/wt".into()),
            }],
            agents: vec![LiveAgent {
                node: "term:term_w".into(),
                state: "working".into(),
                worktree_path: Some(
                    "/Users/k/orca/workspaces/storefront/hack-77-admin-speed".into(),
                ),
            }],
        }
    }

    fn form(mode: ModeName) -> SpawnForm {
        SpawnForm {
            mode,
            prompt: "Fix the flaky test".into(),
            ..SpawnForm::default()
        }
    }

    #[test]
    fn dialog_plan_uses_quota_defaults_and_explicit_override() {
        let mut f = form(ModeName::NewWorktree);
        f.repo_id = Some(REPO_ID.into());
        f.name = "quota-test".into();
        let bytes = serde_json::to_vec(&serde_json::json!({"ok":true,"result":{"rateLimits":{
            "claude":{"status":"ok","weekly":{"usedPercent":83}}
        }}}))
        .unwrap();
        f.quotas = crate::quota::Quotas::from_account_list(
            &crate::orca::accounts::parse_account_list(&bytes).unwrap(),
            1,
        );
        f.dwarves = crate::spawn::DwarfSettings {
            model: Some("opus".into()),
            effort: Some("xhigh".into()),
            ..Default::default()
        };
        let request = f.request(&catalog(), &clan()).unwrap();
        assert_eq!(request.agent, Agent::Codex);
        assert_eq!(request.model, None);
        f.coordinator = true;
        let request = f.request(&catalog(), &clan()).unwrap();
        assert_eq!(request.agent, Agent::Claude);
        assert_eq!(request.model.as_deref(), Some("sonnet"));
        assert_eq!(request.effort.as_deref(), Some("medium"));
        f.spawn_settings.default_agent = Agent::Codex;
        let request = f.request(&catalog(), &clan()).unwrap();
        assert_eq!(request.agent, Agent::Codex);
        assert_eq!((request.model, request.effort), (None, None));
        f.agent = Some(Agent::Codex);
        assert_eq!(f.request(&catalog(), &clan()).unwrap().agent, Agent::Codex);
    }

    #[test]
    fn kickoff_resolves_repo_after_catalog_load_without_launching() {
        let mut dialog = SpawnDialog::default();
        dialog.form.repo_id = Some("unrelated".into());
        dialog.form.worktree_id = Some("unrelated-worktree".into());
        dialog.open_kickoff(crate::spawn::kickoff::Kickoff {
            repo: Some("storefront".into()),
            label: "HACK-77 repair".into(),
            linear_issue: "HACK-77".into(),
            link: "https://linear.app/example/issue/HACK-77".into(),
            context: "Fix the checkout".into(),
        });
        assert!(dialog.form.repo_id.is_none());
        dialog.set_catalog(catalog());
        assert_eq!(dialog.form.repo_id.as_deref(), Some(REPO_ID));
        assert_eq!(dialog.form.name, "hack-77-repair");
        assert!(dialog.form.prompt.contains("# KICKOFF — HACK-77 repair"));
        assert!(dialog.form.prompt.contains(REPO_ID));
        assert!(dialog.form.prompt.contains("FILL IN"));
        assert!(
            dialog
                .form
                .prompt
                .contains("https://linear.app/example/issue/HACK-77")
        );
        assert!(dialog.job().is_none());
        let request = dialog.form.request(&catalog(), &clan()).unwrap();
        assert_eq!(request.label.as_deref(), Some("HACK-77 repair"));
        assert_eq!(request.linear_issue.as_deref(), Some("HACK-77"));
        dialog.form.worktree_id = Some(WT_ID.into());
        dialog.open(None);
        dialog.set_catalog(catalog());
        assert_eq!(dialog.form.worktree_id.as_deref(), Some(WT_ID));
        dialog.form.prompt = "Karl edited this".into();
        dialog.refresh_kickoff();
        assert_eq!(dialog.form.prompt, "Karl edited this");
        assert!(
            dialog
                .form
                .request(&catalog(), &clan())
                .unwrap()
                .prompt
                .contains("Source link:")
        );
    }

    #[test]
    fn unknown_source_never_inherits_the_previous_worktree() {
        let mut dialog = SpawnDialog::default();
        dialog.form.repo_id = Some(REPO_ID.into());
        dialog.form.worktree_id = Some(WT_ID.into());
        dialog.open_kickoff(crate::spawn::kickoff::Kickoff {
            label: "Unknown report".into(),
            ..Default::default()
        });
        dialog.set_catalog(catalog());
        assert!(dialog.form.repo_id.is_none());
        assert!(dialog.form.worktree_id.is_none());
        assert!(dialog.form.plan(&catalog(), &clan()).is_err());
    }

    #[test]
    fn launch_clears_draft_and_remembers_only_ten_submissions_and_explicit_agent() {
        let mut dialog = SpawnDialog::default();
        dialog.form.worktree_id = Some(WT_ID.into());
        dialog.form.repo_id = Some(REPO_ID.into());
        dialog.form.spawn_settings.default_agent = Agent::Codex;
        assert_eq!(dialog.form.defaults().agent, Agent::Codex);
        assert!(
            dialog.memory().agent.is_none(),
            "automatic agent is not pinned"
        );
        dialog.form.agent = Some(Agent::Codex);
        for i in 0..12 {
            dialog.form.prompt = format!("Prompt {i}");
            dialog.form.name = "name".into();
            dialog.form.label = "label".into();
            let plan = dialog.form.plan(&catalog(), &clan()).unwrap();
            dialog.started(i, plan);
            assert!(dialog.form.prompt.is_empty());
            assert!(dialog.form.name.is_empty());
            assert!(dialog.form.label.is_empty());
        }
        let mut restored = SpawnDialog::default();
        restored.restore(dialog.memory());
        assert_eq!(restored.form.repo_id.as_deref(), Some(REPO_ID));
        assert_eq!(restored.form.agent, Some(Agent::Codex));
        assert_eq!(restored.form.mode, ModeName::Worktree);
        assert_eq!(restored.prompts.len(), 10);
        assert_eq!(restored.prompts[0], "Prompt 11");
        assert_eq!(restored.prompts[9], "Prompt 2");
        assert!(restored.form.prompt.is_empty());
        assert!(restored.job().is_none());
        restored.form.prompt = "Draft to keep".into();
        restored.recall_prompt(true);
        assert_eq!(restored.form.prompt, "Prompt 11");
        restored.recall_prompt(true);
        assert_eq!(restored.form.prompt, "Prompt 10");
        restored.recall_prompt(false);
        restored.recall_prompt(false);
        assert_eq!(restored.form.prompt, "Draft to keep");
        restored.form.agent = None;
        assert!(restored.memory().agent.is_none());
        dialog.restore(restored.memory());
        assert_eq!(dialog.form.agent, None);
    }

    #[test]
    fn empty_prompt_after_launch_cannot_launch_again_and_up_recalls() {
        let mut dialog = SpawnDialog::default();
        dialog.open(None);
        dialog.set_catalog(catalog());
        dialog.form.worktree_id = Some(WT_ID.into());
        dialog.form.prompt = "Do this once".into();
        let plan = dialog.form.plan(&catalog(), &clan()).unwrap();
        dialog.started(1, plan);
        dialog.on_event(&SpawnEvent::Done {
            job: 1,
            result: Ok(SpawnOutcome {
                context: SpawnContext::default(),
                verified: true,
                notes: vec![],
                model: None,
                effort: None,
            }),
        });
        assert!(
            crate::ui::test_util::click_label("Launch", |ui| dialog.show(
                ui.ctx(),
                &clan(),
                &Default::default()
            ))
            .is_none()
        );
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.memory_mut(|m| m.request_focus(ui.make_persistent_id("spawn_prompt")));
            dialog.prompt_field(ui);
        });
        output.textures_delta.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowUp,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                assert!(!dialog.prompt_field(ui));
            },
        );
        output.textures_delta.clear();
        assert_eq!(dialog.form.prompt, "Do this once");
    }

    #[test]
    fn form_includes_the_optional_linear_issue() {
        let mut form = form(ModeName::NewWorktree);
        let catalog = catalog();
        form.repo_id = Some(catalog.repos[0].id.clone());
        form.name = "linked-task".into();
        form.linear_issue = " ENG-123 ".into();
        let request = form.request(&catalog, &SpawnClan::default()).unwrap();
        assert_eq!(request.linear_issue.as_deref(), Some("ENG-123"));
        form.linear_issue.clear();
        assert!(
            form.request(&catalog, &SpawnClan::default())
                .unwrap()
                .linear_issue
                .is_none()
        );
    }

    #[test]
    fn form_builds_requests_per_mode() {
        let (catalog, clan) = (catalog(), clan());
        let mut f = form(ModeName::Worktree);
        assert_eq!(f.request(&catalog, &clan).unwrap_err(), "pick a worktree");
        f.worktree_id = Some(WT_ID.into());
        let req = f.request(&catalog, &clan).unwrap();
        assert!(
            matches!(req.target, SpawnTarget::Worktree { ref worktree_id, .. } if worktree_id == WT_ID)
        );

        let mut f = form(ModeName::NewWorktree);
        f.repo_id = Some(REPO_ID.into());
        f.name = "fix-flake".into();
        f.model = " ".into();
        let req = f.request(&catalog, &clan).unwrap();
        assert_eq!(req.model, None);
        // A blank model takes the saved Dwarves default (Claude only); a typed one wins.
        f.dwarves = crate::spawn::DwarfSettings {
            model: Some("fable".into()),
            effort: Some("high".into()),
            ..Default::default()
        };
        let req = f.request(&catalog, &clan).unwrap();
        assert_eq!(req.model.as_deref(), Some("fable"));
        assert_eq!(req.effort.as_deref(), Some("high"));
        f.model = "opus".into();
        let req = f.request(&catalog, &clan).unwrap();
        assert_eq!((req.model.as_deref(), req.effort), (Some("opus"), None));
        f.agent = Some(Agent::Codex);
        f.model = String::new();
        assert_eq!(f.request(&catalog, &clan).unwrap().model, None);
        f.agent = Some(Agent::Claude);
        f.dwarves = Default::default();
        assert_eq!(
            req.target,
            SpawnTarget::NewWorktree {
                repo_id: REPO_ID.into(),
                name: "fix-flake".into(),
                base_branch: None
            }
        );

        let mut f = form(ModeName::Worker);
        assert_eq!(f.request(&catalog, &clan).unwrap_err(), "pick a run");
        f.run_id = Some("run_1".into());
        f.place = WorkerPlace::Terminal;
        f.terminal = Some("term_w".into());
        let plan = f.plan(&catalog, &clan).unwrap();
        assert!(matches!(
            &plan.request.target,
            SpawnTarget::Worker { coordinator, placement: WorkerPlacement::Terminal { handle, .. }, .. }
                if coordinator == "term_coord" && handle == "term_w"
        ));
        f.model = "opus".into();
        assert!(
            f.plan(&catalog, &clan)
                .unwrap_err()
                .contains("existing terminal")
        );
    }

    #[test]
    fn form_refuses_a_taken_name_unless_a_suffix_is_allowed() {
        let (catalog, clan) = (catalog(), clan());
        let mut f = form(ModeName::NewWorktree);
        f.repo_id = Some(REPO_ID.into());
        f.name = "hack-77-admin-speed".into();
        let e = f.plan(&catalog, &clan).unwrap_err();
        assert!(e.contains("term:term_w (working)"), "{e}");
        f.allow_suffix = true;
        assert!(f.plan(&catalog, &clan).is_ok());

        let mut f = form(ModeName::Worker);
        f.run_id = Some("run_1".into());
        f.repo_id = Some(REPO_ID.into());
        f.name = "hack-77-admin-speed".into();
        assert!(
            f.plan(&catalog, &clan)
                .unwrap_err()
                .contains("already exists")
        );
    }

    #[test]
    fn new_worktree_plans_show_the_startup_shell_close() {
        let mut f = form(ModeName::NewWorktree);
        f.repo_id = Some(REPO_ID.into());
        f.name = "fresh".into();
        let plan = f.plan(&catalog(), &clan()).unwrap();
        assert_eq!(plan.steps.last(), Some(&Step::CloseStartupShell));
        assert!(!plan.display_lines().last().unwrap().contains("--tab"));
    }

    #[test]
    fn opening_from_a_sidebar_repo_picks_it_and_its_main_worktree() {
        let mut dialog = SpawnDialog::default();
        dialog.open(Some("storefront"));
        dialog.set_catalog(catalog());
        assert_eq!(dialog.form.repo_id.as_deref(), Some(REPO_ID));
        assert_eq!(
            dialog.form.worktree_id.as_deref(),
            Some("f2c8fcb1-8fa7-4763-8986-a597cba57cdd::/Users/k/repo/hackathon/storefront")
        );
        assert!(dialog.open);
    }

    fn draw(dialog: &mut SpawnDialog, frames: usize) -> (Option<SpawnPlan>, Vec<String>) {
        let ctx = egui::Context::default();
        let mut out = None;
        let mut texts = Vec::new();
        for _ in 0..frames {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                out = dialog
                    .show(ui.ctx(), &clan(), &Default::default())
                    .or(out.take());
            });
            output.textures_delta.clear();
            texts = shape_texts(&output);
        }
        (out, texts)
    }

    fn shape_texts(output: &egui::FullOutput) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn dialog_draws_headless_with_planned_commands_and_launches() {
        let mut dialog = SpawnDialog::default();
        dialog.open(None);
        dialog.set_catalog(catalog());
        dialog.form.worktree_id = Some(WT_ID.into());
        dialog.form.prompt = "Fix the flaky test".into();
        let (launched, texts) = draw(&mut dialog, 3);
        assert!(launched.is_none());
        assert!(texts.iter().any(|t| t == "New dwarf"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Planned commands"));
        assert!(
            texts.iter().any(|t| t.contains("orca terminal create")
                && t.contains(
                    r#"--command="claude --dangerously-skip-permissions 'Fix the flaky test'""#
                )),
            "{texts:?}"
        );

        let plan = crate::ui::test_util::click_label("Launch", |ui| {
            dialog.show(ui.ctx(), &clan(), &Default::default())
        })
        .expect("Launch returns the plan");
        assert!(matches!(plan.steps[0], Step::CreateTerminal { .. }));
    }

    #[test]
    fn dialog_shows_progress_and_result_of_its_job() {
        let mut dialog = SpawnDialog::default();
        dialog.open(None);
        dialog.set_catalog(catalog());
        dialog.form.worktree_id = Some(WT_ID.into());
        let plan = dialog.form.plan(&catalog(), &clan()).unwrap();
        dialog.started(4, plan);
        dialog.on_event(&SpawnEvent::Step {
            job: 4,
            index: 0,
            status: StepStatus::Done(Some("term_new".into())),
        });
        dialog.on_event(&SpawnEvent::Step {
            job: 99,
            index: 1,
            status: StepStatus::Failed("other job".into()),
        });
        assert!(dialog.job().unwrap().running());
        let (_, texts) = draw(&mut dialog, 3);
        assert!(texts.iter().any(|t| t == "term_new"), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "other job"));
        dialog.on_event(&SpawnEvent::Done {
            job: 4,
            result: Ok(SpawnOutcome {
                context: SpawnContext {
                    handle: Some("term_new".into()),
                    ..SpawnContext::default()
                },
                verified: true,
                notes: vec![],
                model: None,
                effort: None,
            }),
        });
        assert!(!dialog.job().unwrap().running());
        let (_, texts) = draw(&mut dialog, 2);
        assert!(
            texts.iter().any(|t| t.starts_with("Started in term_new")),
            "{texts:?}"
        );
        // Reopening after a finished job starts fresh.
        dialog.open(None);
        assert!(dialog.job().is_none());
    }
}
