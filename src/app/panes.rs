//! Shared pane drawing and the main window's dock viewer.

use eframe::egui;
use egui_dock::TabViewer;

use super::StrongholdApp;
use crate::ui;
use crate::ui::commands::{self, ActionContext, ActionId};
use crate::ui::dock::{Pane, TabChrome};
use crate::ui::tokens::space;

/// Draws the panes for one frame.
struct Panes<'a> {
    app: &'a mut StrongholdApp,
    now_ms: i64,
    can_remove: bool,
    pop_request: &'a mut Option<Pane>,
    chrome: &'a mut TabChrome,
    /// Each tab's rect, to find the room left in a strip.
    tab_rects: &'a mut Vec<(Pane, egui::Rect)>,
}

/// What a pane's `···` menu picked.
enum MenuPick {
    Run(ActionId),
    PopOut(Pane),
}

impl TabViewer for Panes<'_> {
    type Tab = Pane;

    fn id(&mut self, tab: &mut Pane) -> egui::Id {
        egui::Id::new(("pane", *tab))
    }

    fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
        self.app.pane_title(*tab).into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Pane) {
        self.app.pane_contents(ui, *tab, self.now_ms);
    }

    fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
        let closeable = self.is_closeable(tab);
        self.chrome.on_tab(*tab, response, closeable);
        self.tab_rects.push((*tab, response.rect));
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Pane, _path: egui_dock::NodePath) {
        if ui
            .add_enabled(
                self.can_remove && *tab != Pane::Ledger,
                egui::Button::new("Pop out to window"),
            )
            .clicked()
        {
            *self.pop_request = Some(*tab);
            ui.close();
        }
        if self.is_closeable(tab) && ui.button("Close").clicked() {
            self.chrome.request_close(*tab);
            ui.close();
        }
    }

    fn is_closeable(&self, tab: &Pane) -> bool {
        self.can_remove
            && matches!(
                tab,
                Pane::Conversation
                    | Pane::Notifications
                    | Pane::Ledger
                    | Pane::Linear
                    | Pane::Reviews
                    | Pane::Chronicle
                    | Pane::Files
                    | Pane::Board
            )
    }

    fn allowed_in_windows(&self, tab: &mut Pane) -> bool {
        self.can_remove && *tab != Pane::Ledger
    }

    /// Each pane scrolls its own content; the clan, chat and terminal fill theirs.
    fn scroll_bars(&self, _tab: &Pane) -> [bool; 2] {
        [false, false]
    }
}

/// One palette action as a menu item, with its shortcut and disabled reason; true when picked.
fn menu_item(ui: &mut egui::Ui, id: ActionId, cx: &ActionContext) -> bool {
    let mut button = egui::Button::new(commands::title(id, cx));
    if let Some(shortcut) = commands::shortcut(id, cx) {
        button = button.shortcut_text(shortcut);
    }
    let reason = commands::disabled_reason(id, cx);
    ui.add_enabled(reason.is_none(), button)
        .on_disabled_hover_text(reason.unwrap_or_default())
        .clicked()
}

/// The palette actions a pane's `···` menu offers.
fn pane_actions(pane: Pane, king_chat: bool) -> &'static [ActionId] {
    use ActionId::*;
    match pane {
        Pane::Farm => &[FitFarm, ToggleRestingArea, Refresh],
        Pane::Sidebar => &[NewSession, ClearFilters, OpenReports, OpenGraveyard],
        Pane::Conversation if king_chat => &[StatusReport, Automations, OpenChronicle],
        Pane::Conversation => &[OpenInOrca, CloseSelected],
        Pane::Envoy => &[ToggleEnvoy],
        _ => &[],
    }
}

impl StrongholdApp {
    /// A pane's `···` menu: its palette actions, then the dock's own.
    fn pane_menu(&self, ui: &mut egui::Ui, pane: Pane, can_pop: bool) -> Option<MenuPick> {
        let cx = self.palette_context();
        ui.set_min_width(220.0);
        let actions = pane_actions(pane, self.shows_chat());
        let mut pick = None;
        for &id in actions {
            if menu_item(ui, id, &cx) {
                pick = Some(MenuPick::Run(id));
            }
        }
        if !actions.is_empty() {
            ui.separator();
        }
        if ui
            .add_enabled(can_pop, egui::Button::new("Pop out to window"))
            .clicked()
        {
            pick = Some(MenuPick::PopOut(pane));
        }
        if menu_item(ui, ActionId::ResetPanes, &cx) {
            pick = Some(MenuPick::Run(ActionId::ResetPanes));
        }
        pick
    }

    pub(super) fn pane_title(&self, pane: Pane) -> String {
        match pane {
            Pane::Sidebar => "Clan".into(),
            Pane::Farm => "Hold".into(),
            Pane::Details => "Details".into(),
            Pane::Conversation => self.conversation_title(),
            Pane::Notifications => self.notifications_title(),
            Pane::Envoy => "Envoy".into(),
            Pane::Reviews => "Reviews".into(),
            Pane::Chronicle => "Chronicle".into(),
            Pane::Files => "Files".into(),
            Pane::Board => "Board".into(),
            Pane::Linear => "Linear issues".into(),
            Pane::Ledger => "Ledger".into(),
        }
    }

    pub(super) fn pane_contents(&mut self, ui: &mut egui::Ui, pane: Pane, now_ms: i64) {
        match pane {
            Pane::Sidebar => self.sidebar_pane(ui, now_ms),
            Pane::Farm => self.farm_pane(ui, now_ms),
            Pane::Details => self.details_pane(ui, now_ms),
            Pane::Conversation => {
                if std::mem::take(&mut self.conversation_focus_requested)
                    && let Some(input) = self.selected_input()
                {
                    ui.memory_mut(|m| m.request_focus(input));
                }
                self.conversation_contents(ui, now_ms);
            }
            Pane::Notifications => self.notifications_pane(ui, now_ms),
            Pane::Envoy => {
                ui.horizontal(|ui| self.envoy_quick_actions(ui));
                ui.add_space(ui::tokens::space::SM);
                ui::kit::hairline(ui);
                ui.add_space(ui::tokens::space::SM);
                self.envoy_pane(ui);
            }
            Pane::Reviews => self.reviews_pane(ui, now_ms),
            Pane::Chronicle => self.chronicle_pane(ui),
            Pane::Files => self.files.show(ui),
            Pane::Board => self.board_pane(ui, now_ms),
            Pane::Linear => self.linear_pane(ui, now_ms),
            Pane::Ledger => self.ledger_panel.open_requested = true,
        }
    }

    /// The dock filling the window below the top bar.
    pub(super) fn panes(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        if std::mem::take(&mut self.envoy_core.open_request) {
            self.envoy_panel.open();
            self.panes.open_envoy();
        }
        if std::mem::take(&mut self.review_open_requested) {
            self.panes.open_reviews();
        }
        self.sync_linear_pane();
        self.panes.set_conversation(self.has_conversation());
        self.panes.sync_notifications();
        self.notifications_strip(ui);
        self.worktrees.show(ui);
        if let Some(pane) = self.bring_forward.take() {
            self.panes.activate(pane);
        }
        let mut dock = std::mem::take(&mut self.panes);
        let before = dock.clone();
        let style = ui::dock::style(ui);
        let can_remove = dock.docked_count() > 1;
        let mut pop_request = None;
        let mut chrome = TabChrome::default();
        let mut tab_rects = Vec::new();
        // In the main dock with its tab strip, the King's state, New chat and menu sit there.
        let king_tabs = dock
            .dock()
            .iter_leaves()
            .find(|(path, leaf)| {
                path.surface.is_main()
                    && !leaf.tab_bar_hidden
                    && leaf.tabs.contains(&Pane::Conversation)
            })
            .map(|(_, leaf)| leaf.tabs.clone());
        self.chat.set_docked(king_tabs.is_some());
        ui::dock::area(dock.dock_mut(), style.clone()).show_inside(
            ui,
            &mut Panes {
                app: self,
                now_ms,
                can_remove,
                pop_request: &mut pop_request,
                chrome: &mut chrome,
                tab_rects: &mut tab_rects,
            },
        );
        let chrome = chrome.show(ui, dock.dock(), &style);
        let mut menu_pick = None;
        for (pane, button) in &chrome.menus {
            let can_pop = can_remove && *pane != Pane::Ledger;
            // The selection may have changed while the dock drew.
            let king = king_tabs
                .as_deref()
                .filter(|_| *pane == Pane::Conversation && self.shows_chat());
            // A leaf too small to draw records no tabs; it gets no strip.
            if let Some(tabs_right) = king.and_then(|tabs| {
                tab_rects
                    .iter()
                    .filter(|(tab, _)| tabs.contains(tab))
                    .map(|(_, rect)| rect.right())
                    .reduce(f32::max)
            }) {
                let area = egui::Rect::from_min_max(
                    egui::pos2(tabs_right + space::LG, button.rect.top()),
                    egui::pos2(button.rect.left() - space::XS, button.rect.bottom()),
                );
                self.chat.strip(ui, area);
            }
            let king = king.is_some();
            if let Some(pick) = egui::Popup::menu(button)
                .show(|ui| {
                    if king && self.chat.menu(ui) {
                        return None;
                    }
                    if king {
                        ui.separator();
                    }
                    self.pane_menu(ui, *pane, can_pop)
                })
                .and_then(|menu| menu.inner)
            {
                match pick {
                    MenuPick::Run(id) => menu_pick = Some(id),
                    MenuPick::PopOut(pane) => pop_request = Some(pane),
                }
            }
        }
        if let Some(pane) = chrome.close
            && let Some(path) = dock.dock().find_tab(&pane)
        {
            // Closing the conversation hides it as ⌘J does; it returns with the next selection.
            // Closing the notifications collapses their panel to its strip, below.
            if pane == Pane::Conversation {
                self.hide_conversation();
            }
            dock.dock_mut().remove_tab(path);
        }
        let drop_position = ui.input(|input| {
            input
                .pointer
                .latest_pos()
                .zip(input.viewport().inner_rect)
                .map(|(position, root)| root.min + position.to_vec2())
        });
        if dock
            .pop_dragged(&before, drop_position)
            .contains(&Pane::Farm)
        {
            self.farm.three_d.release_mouse();
        }
        // Closing the conversation's tab took it out already; it returns to where it was.
        if before.contains(Pane::Conversation) && !dock.contains(Pane::Conversation) {
            dock.closed_conversation(before.clone());
        }
        if before.contains(Pane::Notifications) && !dock.contains(Pane::Notifications) {
            dock.closed_notifications(&before);
        }
        if let Some(pane) = pop_request {
            if pane == Pane::Farm {
                self.farm.three_d.release_mouse();
            }
            dock.pop_out(pane);
        }
        self.panes = dock;
        self.chat.set_docked(false);
        self.apply_panel_layout();
        if let Some(id) = menu_pick {
            self.run_palette_action(ui.ctx(), id);
        }
    }

    /// Restores the default pane arrangement.
    pub(super) fn reset_panes(&mut self) {
        self.panes.reset();
    }

    /// The conversation tab's title: whom it talks to.
    fn conversation_title(&self) -> String {
        let count = self.clan.selection().len();
        if count > 1 {
            format!("{count} selected")
        } else if self.shows_chat() {
            "King".to_owned()
        } else {
            self.selected_node()
                .map_or_else(|| "Conversation".to_owned(), |node| node.label.clone())
        }
    }

    /// The notifications tab's title, with the unread count.
    fn notifications_title(&self) -> String {
        match self
            .notifications
            .entries()
            .iter()
            .filter(|e| !e.read)
            .count()
        {
            0 => "Notifications".to_owned(),
            n => format!("Notifications ({n})"),
        }
    }

    /// Hides the conversation: the King's chat and the selection, like ⌘J over his chat.
    pub(super) fn hide_conversation(&mut self) {
        self.chat_hidden = true;
        self.selected = None;
        self.clan.set_selected(None);
    }

    /// Filters, runs and the whip log.
    fn sidebar_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        let Some(snapshot) = &self.snapshot else {
            ui.weak("Waiting for the first clan poll…");
            return;
        };
        if let Some(error) = &self.reports_panel.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let mut whip_pick = None;
        let filter = &mut self.filter;
        let (whip_log, whip_status) = (&mut self.whip_log, &self.whip_status);
        let cache = &mut self.sidebar_cache;
        let dead = self.graveyard.poll().graves.len();
        let mut open_graveyard = false;
        let response = egui::Frame::side_top_panel(ui.style())
            .show(ui, |ui| {
                ui::sidebar::sidebar_selected(
                    ui,
                    snapshot,
                    cache,
                    filter,
                    self.selected.as_ref(),
                    Some(&self.needs.summary),
                    |ui| {
                        open_graveyard = ui
                            .link(format!("Graveyard ({dead})"))
                            .on_hover_text("The dead dwarves and their eulogies")
                            .clicked();
                        whip_pick = whip_log.section(ui, whip_status, snapshot, now_ms);
                    },
                )
            })
            .inner;
        if open_graveyard {
            self.graveyard_panel.request(None);
        }
        if response.filter_changed {
            self.clan.set_hidden(&self.filter.hidden(snapshot));
        }
        if let Some(run_id) = &response.focus_run {
            self.clan.focus_run(run_id);
        }
        if let Some(repo) = &response.focus_repo {
            self.clan.focus_repo(repo);
        }
        if let Some(id) = &response.focus_node {
            self.clan.center_on(id);
        }
        if let Some(id) = response.select {
            self.clan.set_selected(Some(&id));
            self.selected = Some(id);
            self.request_hold_focus();
        }
        if response.close_shown {
            self.close.request(ui::close::CloseRequest::Shown);
        }
        if let Some(repo) = &response.new_session_repo {
            self.open_spawn_dialog(Some(repo));
        }
        if let Some(target) = response.needs {
            self.open_needs(target);
        }
        if response.open_reports {
            self.reports_panel.open();
        }
        if let Some(id) = whip_pick {
            self.select_and_focus(id);
        }
    }

    /// The farm with its hidden-selection notice.
    fn farm_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        self.stale_banner(ui, now_ms);
        self.hidden_selection_notice(ui);
        self.recovery_panel
            .set_summon_busy(self.graveyard_panel.is_summoning());
        self.recovery_panel.banner(ui);
        let receipt = ui::envoy_receipt::ReceiptCue::at(
            self.envoy_core.shake_started_ms,
            now_ms,
            self.worktrees.reduced_motion(),
        );
        let canvas = egui::CentralPanel::default().show(ui, |ui| match &self.data {
            None => {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.3);
                    ui.add(ui::art::portrait(ui.ctx(), ui::art::Portrait::Still, 96.0));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Connecting to Orca…");
                    });
                });
            }
            Some(data) => {
                self.farm.set_envoy_receipt(receipt);
                let Some(snapshot) = &self.snapshot else {
                    return;
                };
                self.farm.hide_plain_terminals = self.whip_window.hide_plain_terminals();
                self.farm.set_art(self.whip_window.art());
                self.farm.set_king_busy(self.king_thinking());
                self.farm.set_king_focused(self.shows_chat());
                self.farm.set_envoy_health(self.envoy_status().health());
                self.farm.set_envoy_pending(self.envoy_core.pending_count());
                let sites = ui::farm::rubble::sites(
                    &data.worktrees,
                    &snapshot.nodes,
                    self.worktrees.stale_plan(),
                );
                self.farm.set_rubble(sites, self.worktrees.cleanup_job());
                self.farm.set_ledger(self.ledger.poll().clone());
                self.farm.set_graveyard(self.graveyard.poll().clone());
                let response = self.farm.show(ui, snapshot, &mut self.clan);
                self.cleanup_in_farm = true;
                if response.open_ledger {
                    self.ledger_panel.open_requested = true;
                    ui.ctx().request_repaint();
                    return;
                }
                if response.open_graveyard {
                    self.graveyard_panel.request(response.open_ghost.clone());
                    ui.ctx().request_repaint();
                    return;
                }
                if response.bonk {
                    self.bonk_sound();
                }
                if response.open_reviews {
                    self.open_review_queue();
                }
                if response.open_board {
                    self.switch_main_view(ui.ctx(), ui::keys::KeyCommand::ShowBoard);
                }
                if response.open_envoy {
                    self.envoy_core.open_request = true;
                }
                if let Some(id) = &response.talk_requested {
                    self.clan.set_selected(Some(id));
                    self.selected = Some(id.clone());
                    self.hold_focus_request = None;
                    self.bring_forward = Some(Pane::Conversation);
                    ui.memory_mut(|m| m.surrender_focus(ui::keys::hold_focus_id()));
                    self.conversation_focus_requested = true;
                    ui.ctx().request_repaint();
                } else if let Some(id) = &response.clicked {
                    let modifiers = ui.input(|i| i.modifiers);
                    let additive = ui::clan_view::is_additive(modifiers);
                    self.clan.click_node(id, additive);
                    self.selected = self.clan.selected();
                    self.request_hold_focus();
                    self.bring_forward = Some(Pane::Conversation);
                    ui.ctx().request_repaint();
                } else if response.clicked_empty
                    && !ui.input(|i| ui::clan_view::is_additive(i.modifiers))
                {
                    self.clan.set_selected(None);
                    self.selected = None;
                    self.request_hold_focus();
                }
                if let Some((hits, additive)) = response.boxed {
                    let mut selection = if additive {
                        self.clan.selection()
                    } else {
                        Default::default()
                    };
                    selection.extend(hits.iter().cloned());
                    let primary = self
                        .clan
                        .selected()
                        .filter(|p| selection.contains(p))
                        .or_else(|| hits.first().cloned());
                    self.clan.set_selection(&selection, primary.as_ref());
                    self.selected = self.clan.selected();
                    self.request_hold_focus();
                }
                if !response.close_requested.is_empty() {
                    self.close
                        .request(ui::close::CloseRequest::Nodes(response.close_requested));
                }
                if !response.whip_requested.is_empty() {
                    self.request_whip(response.whip_requested);
                }
                self.park_from_menu(response.park_requested, response.wake_requested);
            }
        });
        if self
            .freshness(now_ms)
            .is_some_and(crate::stale::Freshness::is_failing)
        {
            // Dims the old data; paint only, so the canvas stays usable.
            let veil = ui.visuals().panel_fill.gamma_multiply(0.45);
            ui.painter().rect_filled(canvas.response.rect, 0.0, veil);
        }
    }

    /// The selected node's attributes and actions, or the King's Reviews link, clan
    /// summary and broadcast.
    fn details_pane(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        if !self.has_details() {
            ui.add_space(8.0);
            ui.vertical_centered(|ui| ui.weak("Select a node to see its details."));
            return;
        }
        egui::Frame::side_top_panel(ui.style()).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("details_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| self.details_contents(ui, now_ms));
        });
    }
}
