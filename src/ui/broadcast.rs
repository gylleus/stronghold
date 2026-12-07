//! Broadcast composer, shown in the King's details: pick runs, write one message, confirm, send
//! to their coordinators.

use std::collections::{BTreeSet, HashSet};

use eframe::egui;

use crate::broadcast::{
    BroadcastJob, BroadcastPlan, BroadcastSelection, BroadcastSender, RunChoice, plan_broadcast,
    run_choices,
};
use crate::model::ClanSnapshot;
use crate::ui::clan_view::state_label;
use crate::ui::tokens::{self, Tone, space, ty};
use crate::ui::widgets::hint;
use crate::ui::{icons, kit};

enum Stage {
    Compose,
    /// Plan frozen when Send was pressed, awaiting confirmation.
    Confirm(BroadcastPlan),
    Sending {
        plan: BroadcastPlan,
        job: BroadcastJob,
    },
}

/// State of the broadcast composer. Runs are checked by default; the composer remembers which
/// ones the user unticked.
pub struct BroadcastComposer {
    text: String,
    unchecked: HashSet<String>,
    /// `None` shows every repo.
    repo_filter: Option<String>,
    stage: Stage,
    /// A send was confirmed since [`BroadcastComposer::take_sent`] last looked.
    sent: bool,
    sent_targets: Vec<String>,
}

impl Default for BroadcastComposer {
    fn default() -> Self {
        Self {
            text: String::new(),
            unchecked: HashSet::new(),
            repo_filter: None,
            stage: Stage::Compose,
            sent: false,
            sent_targets: Vec::new(),
        }
    }
}

impl BroadcastComposer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a send was confirmed since the last call (for the farm's ripple).
    pub fn take_sent(&mut self) -> bool {
        std::mem::take(&mut self.sent)
    }

    pub fn take_sent_targets(&mut self) -> Vec<String> {
        std::mem::take(&mut self.sent_targets)
    }

    /// Draws the composer. `make_sender` is called once, when the user confirms a send.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: Option<&ClanSnapshot>,
        make_sender: impl FnOnce() -> Box<dyn BroadcastSender>,
    ) {
        let Some(snapshot) = snapshot else {
            hint(ui, "Waiting for the first poll…");
            return;
        };
        match &mut self.stage {
            Stage::Compose => self.compose(ui, snapshot),
            Stage::Confirm(plan) => {
                let plan = plan.clone();
                self.confirm(ui, plan, make_sender);
            }
            Stage::Sending { plan, job } => {
                job.poll();
                results(ui, snapshot, plan, job);
                ui.add_space(space::SM);
                let restart = ui
                    .horizontal(|ui| {
                        if !job.is_done() {
                            ui.spinner();
                            let text = format!("Sending {}/{}…", job.results().len(), job.total());
                            hint(ui, &text);
                            false
                        } else {
                            kit::button(kit::Kind::Secondary, "New broadcast")
                                .small()
                                .show(ui)
                                .clicked()
                        }
                    })
                    .inner;
                if restart {
                    self.text.clear();
                    self.stage = Stage::Compose;
                }
            }
        }
    }

    fn selection(&self, choices: &[RunChoice]) -> BroadcastSelection {
        BroadcastSelection {
            run_ids: choices
                .iter()
                .filter(|c| self.shown(c) && self.checked(c))
                .map(|c| c.run_id.clone())
                .collect(),
        }
    }

    fn shown(&self, choice: &RunChoice) -> bool {
        self.repo_filter
            .as_ref()
            .is_none_or(|repo| choice.repo.as_ref() == Some(repo))
    }

    fn checked(&self, choice: &RunChoice) -> bool {
        choice.coordinator_state.is_some() && !self.unchecked.contains(&choice.run_id)
    }

    fn compose(&mut self, ui: &mut egui::Ui, snapshot: &ClanSnapshot) {
        let t = tokens::of(ui);
        let choices = run_choices(snapshot);
        if choices.is_empty() {
            hint(ui, "No live runs.");
            return;
        }
        let repos: BTreeSet<String> = choices.iter().filter_map(|c| c.repo.clone()).collect();
        if self
            .repo_filter
            .as_ref()
            .is_some_and(|r| !repos.contains(r))
        {
            self.repo_filter = None;
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::text_line(ui, "Repo", ty::UI, t.p.text_secondary);
            let mut options: Vec<(Option<String>, &str)> = vec![(None, "all")];
            options.extend(repos.iter().map(|r| (Some(r.clone()), r.as_str())));
            kit::select(ui, "broadcast_repo", 160.0, &mut self.repo_filter, &options);
            let shown: Vec<String> = choices
                .iter()
                .filter(|c| self.shown(c))
                .map(|c| c.run_id.clone())
                .collect();
            if kit::button(kit::Kind::Ghost, "Select all")
                .small()
                .show(ui)
                .clicked()
            {
                for id in &shown {
                    self.unchecked.remove(id);
                }
            }
            if kit::button(kit::Kind::Ghost, "Select none")
                .small()
                .show(ui)
                .clicked()
            {
                self.unchecked.extend(shown);
            }
        });
        ui.add_space(space::XS);

        let shown: Vec<&RunChoice> = choices.iter().filter(|c| self.shown(c)).collect();

        egui::ScrollArea::vertical()
            .id_salt("broadcast_runs")
            .max_height(260.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for &choice in &shown {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        let checked = self.checked(choice);
                        let live = choice.coordinator_state.is_some();
                        let objective = if choice.objective.is_empty() {
                            choice.run_id.as_str()
                        } else {
                            choice.objective.as_str()
                        };
                        let response = ui
                            .add_enabled_ui(live, |ui| kit::checkbox(ui, checked, ""))
                            .inner
                            .on_hover_text(&choice.run_id);
                        if response.clicked() {
                            if checked {
                                self.unchecked.insert(choice.run_id.clone());
                            } else {
                                self.unchecked.remove(&choice.run_id);
                            }
                        }
                        match choice.coordinator_state {
                            Some(state) => {
                                kit::pill(ui, kit::state_tone(state), true, state_label(state));
                            }
                            None => {
                                hint(ui, "coordinator not live");
                            }
                        };
                        if let Some(repo) = &choice.repo {
                            kit::text_line(ui, repo, ty::SMALL, t.p.text_tertiary);
                        }
                        kit::text_line(ui, objective, ty::UI, t.p.text).on_hover_text(objective);
                    });
                }
            });

        ui.add_space(space::MD);
        kit::text(
            ui,
            "Message (sent as a `status` to each coordinator's Run mailbox):",
            ty::SMALL,
            t.p.text_secondary,
        );
        ui.add_space(space::XS);
        let hint_text =
            crate::user::fill("Sent as \"King: …\" — agents treat it as {user}'s instruction");
        kit::text_area(&mut self.text, &hint_text, 4..=10).show(ui);

        let selection = self.selection(&choices);
        // Plan with placeholder text so the count shows before anything is typed.
        let preview_text = if self.text.trim().is_empty() {
            "."
        } else {
            &self.text
        };
        let plan = plan_broadcast(snapshot, &selection, preview_text);
        let n = plan.deliveries.len();
        ui.add_space(space::SM);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            let can_send = n > 0 && !self.text.trim().is_empty();
            if ui
                .add_enabled(can_send, kit::button(kit::Kind::Primary, "Send…"))
                .clicked()
            {
                self.stage = Stage::Confirm(plan_broadcast(snapshot, &selection, &self.text));
            }
            let count = format!(
                "Will send to {n} coordinator{}",
                if n == 1 { "" } else { "s" }
            );
            kit::text_line(ui, &count, ty::UI, t.p.text_secondary);
            let deduped = selection.run_ids.len().saturating_sub(plan.skipped.len());
            if deduped > n {
                hint(
                    ui,
                    &format!("({deduped} runs; shared coordinators get one message)"),
                );
            }
        });
    }

    fn confirm(
        &mut self,
        ui: &mut egui::Ui,
        plan: BroadcastPlan,
        make_sender: impl FnOnce() -> Box<dyn BroadcastSender>,
    ) {
        let t = tokens::of(ui);
        let n = plan.deliveries.len();
        kit::text_line(
            ui,
            &format!(
                "Send this to {n} coordinator{}?",
                if n == 1 { "" } else { "s" }
            ),
            ty::LABEL,
            t.p.text,
        );
        if let Some(first) = plan.deliveries.first() {
            let msg = &first.message;
            ui.add_space(space::XS);
            kit::card_frame(ui.ctx()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                kit::text(
                    ui,
                    msg.body.as_deref().unwrap_or(&msg.subject),
                    ty::UI,
                    t.p.text,
                );
            });
        }
        for d in &plan.deliveries {
            hint(
                ui,
                &format!("→ {}  ({})", d.run_ids.join(", "), d.coordinator_handle),
            );
        }
        ui.add_space(space::SM);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            if kit::button(kit::Kind::Primary, "Confirm send")
                .show(ui)
                .clicked()
            {
                let repaint = ui.ctx().clone();
                let job = BroadcastJob::spawn(
                    make_sender(),
                    plan.deliveries.clone(),
                    Some(Box::new(move || repaint.request_repaint())),
                );
                self.sent_targets
                    .extend(plan.deliveries.iter().map(|d| d.coordinator_handle.clone()));
                self.stage = Stage::Sending { plan, job };
                self.sent = true;
            } else if kit::button(kit::Kind::Ghost, "Back").show(ui).clicked() {
                self.stage = Stage::Compose;
            }
        });
    }
}

fn results(ui: &mut egui::Ui, snapshot: &ClanSnapshot, plan: &BroadcastPlan, job: &BroadcastJob) {
    let t = tokens::of(ui);
    for (index, delivery) in plan.deliveries.iter().enumerate() {
        let result = job.results().iter().find(|r| r.index == index);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            match result.map(|r| &r.outcome) {
                None => {
                    kit::dot(ui, Tone::Neutral);
                }
                Some(Ok(_)) => {
                    kit::icon_text(ui, icons::CHECK, 14.0, t.tone(Tone::Success));
                }
                Some(Err(_)) => {
                    kit::icon_text(ui, icons::WARNING_CIRCLE, 14.0, t.tone(Tone::Danger));
                }
            };
            let label = delivery
                .run_ids
                .iter()
                .map(|id| {
                    snapshot
                        .run(id)
                        .and_then(|r| r.objective.clone())
                        .unwrap_or_else(|| id.clone())
                })
                .collect::<Vec<_>>()
                .join(" + ");
            kit::text_line(ui, &label, ty::UI, t.p.text);
        });
        if let Some(Err(e)) = result.map(|r| &r.outcome) {
            kit::text(ui, e, ty::SMALL, t.tone_text(Tone::Danger));
        }
    }
    for skipped in &plan.skipped {
        hint(
            ui,
            &format!("– {}: {}", skipped.run_id, skipped.reason.describe()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broadcast::BroadcastSender;
    use crate::clan::ClanData;
    use crate::orca::{OutgoingMessage, Run, Terminal};

    struct NeverSender;

    impl BroadcastSender for NeverSender {
        fn send(&mut self, _: &OutgoingMessage) -> Result<Option<String>, String> {
            panic!("the smoke test never confirms a send");
        }
    }

    /// Draws every stage's frame path headlessly; nothing is sent.
    #[test]
    fn composer_draws_without_panicking() {
        let data = ClanData {
            terminals: vec![Terminal {
                handle: "c1".into(),
                worktree_path: Some("/u/orca/workspaces/shop/a".into()),
                ..Terminal::default()
            }],
            runs: vec![Run {
                id: "r1".into(),
                objective: Some("objective".into()),
                coordinator_handle: Some("c1".into()),
                ..Run::default()
            }],
            ..ClanData::default()
        };
        let snapshot = ClanSnapshot::build(&data, 0);
        let mut composer = BroadcastComposer::new();
        composer.text = "hello".into();
        let ctx = egui::Context::default();
        for stage in 0..3 {
            if stage == 1 {
                composer.stage = Stage::Confirm(plan_broadcast(
                    &snapshot,
                    &BroadcastSelection::new(["r1"]),
                    "hello",
                ));
            }
            let snap = (stage != 2).then_some(&snapshot);
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                composer.ui(ui, snap, || Box::new(NeverSender));
            });
            output.textures_delta.clear();
        }
        assert!(matches!(composer.stage, Stage::Confirm(_)));
    }
}
