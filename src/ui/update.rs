//! The status bar's update item is independent of the review counts and exposes no
//! control/MCP action.
use crate::update::{self, Event, Snapshot, Worker};
use eframe::egui;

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

/// Shared by the popover and the scratch screenshot example.
pub fn details(
    ui: &mut egui::Ui,
    state: &Snapshot,
    installing: bool,
    log: &str,
    error: Option<&str>,
    action: &mut Option<Action>,
) {
    ui.label(format!("Window build: {}", update::Build::current().commit));
    if let Some(commit) = &state.installed_commit {
        ui.label(format!("Installed: {commit}"));
    }
    ui.weak(state.installed_binary.display().to_string());
    if let Some(mtime) = state
        .installed_mtime
        .and_then(|t| jiff::Timestamp::from_second(t as i64).ok())
    {
        ui.weak(format!("Installed binary changed: {mtime}"));
    }
    if state.restart_ready
        && ui
            .add_enabled(!installing, egui::Button::new("Restart"))
            .clicked()
    {
        *action = Some(Action::Restart);
        ui.close();
    }
    if state.commits_behind > 0 {
        ui.separator();
        ui.label("Not installed from main:");
        egui::ScrollArea::vertical()
            .id_salt("update_merges")
            .max_height(180.0)
            .show(ui, |ui| {
                for subject in &state.merges {
                    ui.label(subject);
                }
                if state.merges.is_empty() {
                    ui.label(format!("{} commits", state.commits_behind));
                }
            });
        if ui
            .add_enabled(
                !installing && state.main_checkout.is_some(),
                egui::Button::new("Install & restart"),
            )
            .clicked()
        {
            *action = Some(Action::Install);
        }
    }
    if installing {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Building and installing; this may take a few minutes.");
        });
    }
    if let Some(error) = error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    if let Some(error) = &state.error {
        ui.weak(error);
    }
    if !log.is_empty() {
        egui::ScrollArea::vertical()
            .id_salt("update_log")
            .max_height(180.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.monospace(log);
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
