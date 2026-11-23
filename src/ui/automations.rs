//! Scheduled agents, refreshed off the UI thread once a minute.

use crate::orca::automations::{AutomationRun, AutomationSnapshot};
use crate::orca::{OrcaClient, Terminal};
use crossbeam_channel::{Receiver, TryRecvError};
use eframe::egui;

use crate::ui::tokens::{self, Tone, space, ty};
use crate::ui::{icons, kit, widgets};
use std::time::{Duration, Instant};

const REFRESH_EVERY: Duration = Duration::from_secs(60);

enum ResultMessage {
    Read(Result<AutomationSnapshot, String>),
    Run(Result<String, String>),
}

#[derive(Default)]
pub struct AutomationsPanel {
    pub open: bool,
    pub snapshot: AutomationSnapshot,
    pending: Option<Receiver<ResultMessage>>,
    running_id: Option<String>,
    next_refresh: Option<Instant>,
    refreshed_at: Option<i64>,
    read_error: Option<String>,
    action_message: Option<String>,
}

impl AutomationsPanel {
    pub fn tick(&mut self, ctx: &egui::Context, now_ms: i64) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(message) => {
                    self.pending = None;
                    self.running_id = None;
                    match message {
                        ResultMessage::Read(result) => {
                            self.next_refresh = Some(Instant::now() + REFRESH_EVERY);
                            match result {
                                Ok(snapshot) => {
                                    self.snapshot = snapshot;
                                    self.read_error = None;
                                    self.refreshed_at = Some(now_ms);
                                    changed = true;
                                }
                                Err(error) => self.read_error = Some(error),
                            }
                        }
                        ResultMessage::Run(result) => {
                            self.action_message = Some(match result {
                                Ok(message) => message,
                                Err(error) => format!(
                                    "{error}. Check recent runs before retrying; it may have started."
                                ),
                            });
                            self.next_refresh = None;
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.running_id = None;
                    self.action_message = Some(
                        "Automation request interrupted. Check recent runs before retrying.".into(),
                    );
                    self.next_refresh = Some(Instant::now() + REFRESH_EVERY);
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.pending.is_none() && self.next_refresh.is_none_or(|at| Instant::now() >= at) {
            self.start(ctx, None);
        }
        changed
    }

    fn start(&mut self, ctx: &egui::Context, run: Option<String>) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let ctx = ctx.clone();
        self.running_id = run.clone();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let client = OrcaClient::new().without_sender_identity();
            let message = match run {
                Some(id) => ResultMessage::Run(
                    client
                        .run_automation(&id)
                        .map(|run| format!("Run {}: {}", run.id, run.status))
                        .map_err(|e| e.to_string()),
                ),
                None => {
                    ResultMessage::Read(client.automation_snapshot().map_err(|e| e.to_string()))
                }
            };
            let _ = tx.send(message);
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, terminals: &[Terminal]) -> Option<String> {
        if !self.open {
            return None;
        }
        let mut open = self.open;
        let mut picked = None;
        egui::Window::new("Orca automations")
            .title_bar(false)
            .frame(kit::window_frame(ctx))
            .default_width(620.0)
            .default_height(500.0)
            .resizable(true)
            .show(ctx, |ui| {
                let t = tokens::of(ui);
                ui.spacing_mut().item_spacing.y = 0.0;
                if kit::dialog_header(
                    ui,
                    "Orca automations",
                    Some("Orca runs these even when Stronghold is closed."),
                ) {
                    open = false;
                }
                kit::dialog_body(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = space::SM;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        if let Some(at) = self.refreshed_at {
                            let text = format!(
                                "Updated {} · refreshes every minute",
                                format_time(Some(at))
                            );
                            kit::text_line(ui, &text, ty::SMALL, t.p.text_tertiary);
                        }
                        if self.pending.is_some() {
                            ui.spinner();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let refresh = kit::button(kit::Kind::Secondary, "Refresh").small();
                            if ui.add_enabled(self.pending.is_none(), refresh).clicked() {
                                self.start(ctx, None);
                            }
                        });
                    });
                    if let Some(error) = &self.read_error {
                        kit::callout(ui, Tone::Danger, icons::WARNING_CIRCLE, |ui| {
                            kit::text(ui, &format!("Could not refresh: {error}"), ty::UI, t.p.text);
                            kit::text(
                                ui,
                                "Showing the last successful read, if any.",
                                ty::SMALL,
                                t.p.text_secondary,
                            );
                        });
                    }
                    if let Some(message) = &self.action_message {
                        kit::text(ui, message, ty::UI, t.p.text_secondary);
                    }
                    let action = contents(
                        ui,
                        &self.snapshot,
                        terminals,
                        self.pending.is_some(),
                        self.running_id.as_deref(),
                    );
                    match action {
                        Some(PanelAction::Run(id)) => self.start(ctx, Some(id)),
                        Some(PanelAction::Open(handle)) => picked = Some(handle),
                        None => {}
                    }
                });
            });
        self.open = open;
        picked
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum PanelAction {
    Run(String),
    Open(String),
}

pub fn contents(
    ui: &mut egui::Ui,
    snapshot: &AutomationSnapshot,
    terminals: &[Terminal],
    busy: bool,
    running_id: Option<&str>,
) -> Option<PanelAction> {
    let t = tokens::of(ui);
    let mut action = None;
    if snapshot.list.orphan_count > 0 {
        let text = format!(
            "{} automation(s) have unresolved owners in Orca.",
            snapshot.list.orphan_count
        );
        widgets::callout_text(ui, Tone::Warning, &text);
    }
    if snapshot.list.automations.is_empty() {
        kit::text(ui, "No Orca automations.", ty::UI, t.p.text_secondary);
        kit::text(
            ui,
            "Ask the King to create one, or use Orca’s Automations page.",
            ty::SMALL,
            t.p.text_tertiary,
        );
        return None;
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = space::MD;
        for automation in &snapshot.list.automations {
            ui.push_id(&automation.id, |ui| {
                kit::card_frame(ui.ctx()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = space::XS;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        kit::text_line(ui, &automation.name, ty::LABEL, t.p.text);
                        if automation.enabled {
                            kit::pill(ui, Tone::Success, true, "Enabled");
                        } else {
                            kit::pill(ui, Tone::Neutral, false, "Disabled");
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if running_id == Some(&automation.id) {
                                "Starting…"
                            } else {
                                "Run now"
                            };
                            let enabled =
                                !busy && snapshot.list.orphan_issue(&automation.id).is_none();
                            if ui
                                .add_enabled(
                                    enabled,
                                    kit::button(kit::Kind::Secondary, label)
                                        .icon(icons::PLAY)
                                        .small(),
                                )
                                .on_hover_text(
                                    "Start a run now; the scheduled precheck is bypassed.",
                                )
                                .clicked()
                            {
                                action = Some(PanelAction::Run(automation.id.clone()));
                            }
                        });
                    });
                    let schedule = format!(
                        "{} · {} · {}",
                        automation.rrule,
                        automation.timezone.as_deref().unwrap_or("Local time"),
                        automation.agent_id
                    );
                    kit::text(ui, &schedule, ty::UI, t.p.text_secondary);
                    kit::text(ui, automation.target(), ty::MONO_SMALL, t.p.text_tertiary);
                    let next = format!(
                        "Next: {}",
                        if automation.enabled {
                            format_time(automation.next_run_at)
                        } else {
                            "Disabled".into()
                        }
                    );
                    kit::text_line(ui, &next, ty::SMALL, t.p.text_secondary);
                    if let Some(issue) = snapshot.list.orphan_issue(&automation.id) {
                        let issue = format!("Owner unresolved: {issue}");
                        widgets::callout_text(ui, Tone::Warning, &issue);
                    }
                    let mut runs = snapshot.recent_runs(&automation.id).peekable();
                    if runs.peek().is_none() {
                        kit::text_line(ui, "No runs yet.", ty::SMALL, t.p.text_tertiary);
                    } else {
                        ui.add_space(space::XS);
                        kit::hairline(ui);
                    }
                    for run in runs {
                        ui.push_id(&run.id, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = space::SM;
                                let when =
                                    format!("{} · {}", run.status, format_time(Some(run.at_ms())));
                                kit::text_line(ui, &when, ty::UI, t.p.text);
                                let open = |ui: &mut egui::Ui, label: &str| {
                                    kit::button(kit::Kind::Ghost, label)
                                        .icon(icons::ARROW_SQUARE_OUT)
                                        .small()
                                        .show(ui)
                                        .clicked()
                                };
                                if let Some(t) = run.terminal(terminals) {
                                    if open(ui, "Open terminal") {
                                        action = Some(PanelAction::Open(t.handle.clone()));
                                    }
                                } else if let Some(t) = run.workspace_terminal(terminals) {
                                    if open(ui, "Open worktree") {
                                        action = Some(PanelAction::Open(t.handle.clone()));
                                    }
                                } else {
                                    kit::text_line(
                                        ui,
                                        "No live terminal",
                                        ty::SMALL,
                                        t.p.text_tertiary,
                                    );
                                }
                            });
                            kit::text(ui, &usage_text(run), ty::SMALL, t.p.text_tertiary);
                            if let Some(error) = &run.error {
                                kit::text(ui, error, ty::SMALL, t.tone_text(Tone::Danger));
                            }
                        });
                    }
                });
            });
        }
    });
    action
}

pub fn format_time(at: Option<i64>) -> String {
    at.and_then(|at| jiff::Timestamp::from_millisecond(at).ok())
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%b %d %H:%M %Z")
                .to_string()
        })
        .unwrap_or_else(|| "Not reported".into())
}

pub fn usage_text(run: &AutomationRun) -> String {
    let Some(usage) = run.usage.as_ref().filter(|u| u.status == "known") else {
        return "Usage and cost not available".into();
    };
    let count = |v: Option<u64>| v.map(|v| v.to_string()).unwrap_or_else(|| "?".into());
    let cost = usage
        .estimated_cost_usd
        .map(|v| format!("${v:.4} estimated"))
        .unwrap_or_else(|| "cost not available".into());
    format!(
        "{} tokens ({} in / {} out) · {cost}",
        count(usage.total_tokens),
        count(usage.input_tokens),
        count(usage.output_tokens)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::automations::{AutomationList, RunUsage, parse_automations_list};

    #[test]
    fn closed_window_is_not_drawn() {
        let mut panel = AutomationsPanel::default();
        let output = crate::ui::test_util::after_clicks(&[], |ui| {
            assert!(panel.show(ui.ctx(), &[]).is_none());
        });
        assert!(!crate::ui::test_util::texts(&output).contains(&"Orca automations".into()));
    }

    #[test]
    fn close_button_hides_window_until_reopened() {
        let mut panel = AutomationsPanel {
            open: true,
            ..Default::default()
        };
        let output = crate::ui::test_util::after_clicks(&[&icons::X.to_string()], |ui| {
            assert!(panel.show(ui.ctx(), &[]).is_none());
        });
        assert!(!panel.open, "the close click updates the open flag");
        assert!(
            !crate::ui::test_util::texts(&output).contains(&"Orca automations".into()),
            "the app keeps calling show every frame after close"
        );

        panel.open = true;
        let output = crate::ui::test_util::after_clicks(&[], |ui| {
            panel.show(ui.ctx(), &[]);
        });
        assert!(crate::ui::test_util::texts(&output).contains(&"Orca automations".into()));
    }

    #[test]
    fn polling_waits_for_completion_and_backs_off_after_failure() {
        let ctx = egui::Context::default();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut panel = AutomationsPanel {
            pending: Some(rx),
            ..Default::default()
        };
        for _ in 0..100 {
            assert!(!panel.tick(&ctx, 0));
            assert!(panel.pending.is_some());
            assert!(panel.next_refresh.is_none());
        }
        tx.send(ResultMessage::Read(Err("offline".into()))).unwrap();
        assert!(!panel.tick(&ctx, 0));
        assert_eq!(panel.read_error.as_deref(), Some("offline"));
        assert!(panel.pending.is_none());
        let next = panel.next_refresh.unwrap();
        assert!(next.duration_since(Instant::now()) > Duration::from_secs(59));
        for _ in 0..100 {
            panel.tick(&ctx, 0);
        }
        assert_eq!(panel.next_refresh, Some(next));
        assert!(panel.pending.is_none());
    }

    #[test]
    fn failed_refresh_retains_data_and_success_clears_error() {
        let ctx = egui::Context::default();
        let list = parse_automations_list(include_bytes!(
            "../../tests/fixtures/orca/automations_list.json"
        ))
        .unwrap();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut panel = AutomationsPanel {
            snapshot: AutomationSnapshot { list, runs: vec![] },
            pending: Some(rx),
            ..Default::default()
        };
        tx.send(ResultMessage::Read(Err("offline".into()))).unwrap();
        panel.tick(&ctx, 0);
        assert_eq!(panel.snapshot.list.automations.len(), 1);
        let (tx, rx) = crossbeam_channel::bounded(1);
        panel.pending = Some(rx);
        tx.send(ResultMessage::Read(Ok(AutomationSnapshot::default())))
            .unwrap();
        assert!(panel.tick(&ctx, 10));
        assert!(panel.read_error.is_none());
        assert!(panel.snapshot.list.automations.is_empty());
        assert_eq!(panel.refreshed_at, Some(10));
    }

    #[test]
    fn unknown_cost_is_not_zero() {
        let mut run = AutomationRun::default();
        assert_eq!(usage_text(&run), "Usage and cost not available");
        run.usage = Some(RunUsage {
            status: "known".into(),
            total_tokens: Some(12),
            ..Default::default()
        });
        assert!(usage_text(&run).contains("cost not available"));
        run.usage.as_mut().unwrap().estimated_cost_usd = Some(0.0);
        assert!(usage_text(&run).contains("$0.0000 estimated"));
    }

    #[test]
    fn run_button_emits_id_and_is_disabled_while_pending() {
        let list: AutomationList = parse_automations_list(include_bytes!(
            "../../tests/fixtures/orca/automations_list.json"
        ))
        .unwrap();
        let id = list.automations[0].id.clone();
        let snapshot = AutomationSnapshot { list, runs: vec![] };
        let click = |busy| {
            crate::ui::test_util::click_label("Run now", |ui| {
                contents(ui, &snapshot, &[], busy, None)
            })
        };
        assert_eq!(click(false), Some(PanelAction::Run(id)));
        assert_eq!(click(true), None);
    }
}
