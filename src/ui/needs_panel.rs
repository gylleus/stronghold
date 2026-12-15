//! Envoy items handled one at a time in a floating panel under the pill.

use eframe::egui::{self, Layout, RichText, Ui};

use crate::{
    agent_reports::EnvoyAsks,
    attention::{
        Entry,
        needs::{NeedsItem, NeedsKind, NeedsSummary, NeedsTarget},
    },
    envoy::drafts::{Draft, DraftStatus},
    model::ClanSnapshot,
    ui::{
        agent_reports::{self, EnvoyReview},
        needs_pill::kind_color,
        widgets,
    },
};

const WIDTH: f32 = 520.0;

#[derive(Default)]
pub struct NeedsPanel {
    key: Option<String>,
    index: usize,
    /// The item and revision drawn last; any change re-arms the send cooldown.
    shown_key: Option<(String, String)>,
}

#[derive(Default)]
pub struct PanelResponse {
    /// Card actions, handled like the Reports window's.
    pub report: agent_reports::Response,
    pub open: Option<NeedsTarget>,
}

impl NeedsPanel {
    pub fn open_at(&mut self, key: &str) {
        self.key = Some(key.into());
        self.shown_key = None;
    }

    pub fn close(&mut self) {
        self.key = None;
        self.shown_key = None;
    }

    pub fn is_open(&self) -> bool {
        self.key.is_some()
    }

    /// A bare Esc closes the panel unless a text box, popup or modal takes the key first.
    pub fn handle_escape(&mut self, ctx: &egui::Context) {
        if self.is_open()
            && !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.close();
        }
    }

    /// Draws the panel under the pill; closes itself once no Envoy item is left.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        summary: &NeedsSummary,
        mut review: EnvoyReview<'_>,
        entries: &[Entry],
        asks: &EnvoyAsks,
        snapshot: &ClanSnapshot,
        error: Option<&str>,
    ) -> PanelResponse {
        let mut response = PanelResponse::default();
        let Some(key) = &self.key else {
            return response;
        };
        let items: Vec<&NeedsItem> = summary.envoy().collect();
        if items.is_empty() {
            self.close();
            return response;
        }
        // An item that left (sent, declined, answered) yields its place to the next.
        self.index = items
            .iter()
            .position(|i| &i.key == key)
            .unwrap_or(self.index.min(items.len() - 1));
        let item = items[self.index];
        self.key = Some(item.key.clone());
        let shown = (item.key.clone(), revision(item, review.drafts, entries));
        // Closing a popover over the panel uncovers buttons under the pointer.
        if self.shown_key.as_ref() != Some(&shown) || egui::Popup::is_any_open(ctx) {
            review.panel.note_interaction(ctx);
            self.shown_key = Some(shown);
        }
        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width() - 16.0);
        let top_right = crate::ui::needs_pill::anchor(ctx).map_or_else(
            || egui::pos2(screen.right() - 8.0, screen.top() + 40.0),
            |pill| egui::pos2(pill.right(), pill.bottom() + 6.0),
        );
        let mut step = 0isize;
        let mut close = false;
        egui::Area::new(egui::Id::new("needs-panel"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(top_right)
            .constrain(true)
            .show(ctx, |ui| {
                // An area lays out within last frame's size; let the card grow to the screen.
                ui.set_max_height(screen.bottom() - top_right.y - 8.0);
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.strong(format!("Needs you · {} of {}", self.index + 1, items.len()));
                        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                            close = ui.button("×").on_hover_text("Close (Esc)").clicked();
                            let last = self.index + 1 == items.len();
                            if ui.add_enabled(!last, egui::Button::new("next ›")).clicked() {
                                step = 1;
                            }
                            if ui
                                .add_enabled(self.index > 0, egui::Button::new("‹ previous"))
                                .clicked()
                            {
                                step = -1;
                            }
                        });
                    });
                    if let Some(error) = error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if let Some((id, label)) = &item.dwarf
                            && ui.link(label).clicked()
                        {
                            response.open = Some(NeedsTarget::Dwarf(id.clone()));
                        }
                        if crate::ui::kit::button(crate::ui::kit::Kind::Ghost, "Dismiss")
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            response.open = Some(NeedsTarget::Dismiss(item.key.clone()));
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        body(
                            ui,
                            item,
                            &mut review,
                            entries,
                            asks,
                            snapshot,
                            &mut response,
                        );
                    });
                });
            });
        if close || response.open.is_some() || response.report.open_envoy_draft.is_some() {
            self.close();
        } else if step != 0 {
            let next = self.index.saturating_add_signed(step).min(items.len() - 1);
            self.key = Some(items[next].key.clone());
            self.index = next;
        }
        response
    }
}

fn revision(item: &NeedsItem, drafts: &[Draft], entries: &[Entry]) -> String {
    if let Some(id) = item.draft_id() {
        drafts
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.revision.to_string())
    } else {
        item.report_id().and_then(|id| {
            entries
                .iter()
                .filter_map(|e| e.report.as_ref())
                .find(|r| r.id == id)
                .and_then(|r| r.envoy.as_ref())
                .map(|e| e.revision.clone())
        })
    }
    .unwrap_or_default()
}

fn body(
    ui: &mut Ui,
    item: &NeedsItem,
    review: &mut EnvoyReview<'_>,
    entries: &[Entry],
    asks: &EnvoyAsks,
    snapshot: &ClanSnapshot,
    response: &mut PanelResponse,
) {
    let now = crate::control::server::now_ms();
    match item.kind {
        NeedsKind::Draft => {
            let id = item.draft_id().unwrap_or_default();
            match review
                .drafts
                .iter()
                .find(|d| d.id == id && d.status == DraftStatus::Pending)
            {
                Some(draft) => {
                    response.report.envoy_draft_action =
                        review
                            .panel
                            .attention_card(ui, draft, review.inbox, review.dry_run);
                }
                None => {
                    ui.weak("This draft is no longer waiting for you.");
                }
            }
            ui.separator();
            if ui.button("Open in Envoy pane").clicked() {
                response.report.open_envoy_draft = Some(id.into());
            }
        }
        NeedsKind::Ask | NeedsKind::Stuck => {
            let entry = entries.iter().find(|e| {
                e.report
                    .as_ref()
                    .is_some_and(|r| Some(r.id.as_str()) == item.report_id())
            });
            if let Some(entry) = entry {
                let ready = review.panel.cooldown_ready(ui);
                ui.add_enabled_ui(ready, |ui| {
                    response.report =
                        agent_reports::envoy_item_card(ui, entry, snapshot, asks, now);
                });
            }
        }
        _ => {
            summary_card(ui, item, now);
            let label = match item.kind {
                NeedsKind::FailedSend => "Open in Envoy pane",
                NeedsKind::Request => "Open Envoy pane",
                _ => "Select the Envoy",
            };
            if ui.button(label).clicked() {
                response.open = Some(item.target.clone());
            }
        }
    }
}

fn summary_card(ui: &mut Ui, item: &NeedsItem, now: i64) {
    ui.horizontal(|ui| {
        widgets::state_pill(ui, kind_color(ui, item), item.kind.label());
        ui.strong(&item.title);
        if let Some(age) = item.age(now) {
            ui.weak(RichText::new(age).small());
        }
    });
    ui.weak(&item.subtitle);
}

/// The undo affordance stays available even after the final item is hidden.
pub fn undo_notice(ctx: &egui::Context) -> (bool, bool) {
    let mut undo = false;
    let mut close = false;
    egui::Area::new(egui::Id::new("needs-undo"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -12.0])
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Item dismissed");
                    undo = crate::ui::kit::button(crate::ui::kit::Kind::Secondary, "Undo")
                        .show(ui)
                        .clicked();
                    close = ui.button("×").on_hover_text("Close undo").clicked();
                });
            });
        });
    (undo, close)
}

#[cfg(test)]
mod tests;
