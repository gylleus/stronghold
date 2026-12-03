//! The status bar's update item and its menu; no control/MCP action.
use crate::update::{self, Event, Snapshot, Worker};
use eframe::egui;

use crate::ui::kit;
use crate::ui::tokens::{self, Tone, space, ty};
use crate::ui::widgets::{self, hint};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Restart,
    Install,
}

/// The status bar item's text, `None` when the build is current.
pub fn label(state: &Snapshot, installing: bool, error: Option<&str>) -> Option<String> {
    if installing {
        Some("Installing update…".into())
    } else if error.is_some() {
        Some("Update failed · Details".into())
    } else {
        state.label()
    }
}

/// Shared by the menu and the scratch screenshot example.
pub fn details(
    ui: &mut egui::Ui,
    state: &Snapshot,
    installing: bool,
    log: &str,
    error: Option<&str>,
    action: &mut Option<Action>,
) {
    let t = tokens::of(ui);
    ui.spacing_mut().item_spacing.y = space::XS;
    let line = |ui: &mut egui::Ui, text: &str| {
        kit::text(ui, text, ty::UI, t.p.text);
    };
    line(
        ui,
        &format!("Window build: {}", update::Build::current().commit),
    );
    if let Some(commit) = &state.installed_commit {
        line(ui, &format!("Installed: {commit}"));
    }
    hint(ui, &state.installed_binary.display().to_string());
    if let Some(mtime) = state
        .installed_mtime
        .and_then(|t| jiff::Timestamp::from_second(t as i64).ok())
    {
        hint(ui, &format!("Installed binary changed: {mtime}"));
    }
    if state.restart_ready
        && ui
            .add_enabled(
                !installing,
                kit::button(kit::Kind::Primary, "Restart").small(),
            )
            .clicked()
    {
        *action = Some(Action::Restart);
        ui.close();
    }
    if state.commits_behind > 0 {
        ui.add_space(space::XS);
        kit::hairline(ui);
        ui.add_space(space::XS);
        kit::caption(ui, "Not installed from main");
        egui::ScrollArea::vertical()
            .id_salt("update_merges")
            .max_height(180.0)
            .show(ui, |ui| {
                for subject in &state.merges {
                    kit::text(ui, subject, ty::SMALL, t.p.text_secondary);
                }
                if state.merges.is_empty() {
                    line(ui, &format!("{} commits", state.commits_behind));
                }
            });
        if ui
            .add_enabled(
                !installing && state.main_checkout.is_some(),
                kit::button(kit::Kind::Primary, "Install & restart").small(),
            )
            .clicked()
        {
            *action = Some(Action::Install);
        }
    }
    if installing {
        ui.horizontal(|ui| {
            ui.spinner();
            hint(ui, "Building and installing; this may take a few minutes.");
        });
    }
    if let Some(error) = error {
        widgets::callout_text(ui, Tone::Danger, error);
    }
    if let Some(error) = &state.error {
        hint(ui, error);
    }
    if !log.is_empty() {
        egui::ScrollArea::vertical()
            .id_salt("update_log")
            .max_height(180.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                kit::code_block(ui, None, log);
            });
    }
}

pub struct UpdatePill {
    worker: Option<Worker>,
    bundle: Option<std::path::PathBuf>,
    pub snapshot: Snapshot,
    pub generation: u64,
    installing: bool,
    focused: bool,
    log: String,
    error: Option<String>,
}
impl UpdatePill {
    pub fn new(ctx: &egui::Context) -> Self {
        let bundle = update::installed_bundle();
        Self {
            worker: bundle.clone().map(|b| Worker::spawn(ctx.clone(), b)),
            bundle,
            snapshot: Snapshot::default(),
            generation: 0,
            installing: false,
            focused: false,
            log: String::new(),
            error: None,
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if let Some(worker) = &self.worker {
            if focused && !self.focused {
                worker.check();
            }
            while let Ok(event) = worker.events.try_recv() {
                match event {
                    Event::Checked(snapshot) => {
                        if snapshot != self.snapshot {
                            self.snapshot = snapshot;
                            self.generation += 1;
                        }
                    }
                    Event::Progress(log) => self.log = log,
                    Event::Installed(result) => {
                        self.installing = false;
                        match result {
                            Ok(()) => self.restart(ctx),
                            Err(e) => self.error = Some(e),
                        }
                    }
                }
            }
        }
        self.focused = focused;
    }
    fn restart(&self, ctx: &egui::Context) {
        if let Some(bundle) = &self.bundle {
            update::request_restart(bundle.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    pub fn label(&self) -> Option<String> {
        label(&self.snapshot, self.installing, self.error.as_deref())
    }

    /// The status bar item's menu: build details, Restart, Install & restart.
    pub fn menu(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(480.0);
        let mut action = None;
        details(
            ui,
            &self.snapshot,
            self.installing,
            &self.log,
            self.error.as_deref(),
            &mut action,
        );
        match action {
            Some(Action::Restart) => self.restart(ui.ctx()),
            Some(Action::Install) => {
                if let Some(repo) = self.snapshot.main_checkout.clone()
                    && let Some(worker) = &self.worker
                    && worker.install(repo)
                {
                    self.installing = true;
                    self.log.clear();
                    self.error = None;
                }
            }
            None => {}
        }
    }
}
