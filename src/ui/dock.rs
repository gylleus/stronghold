//! Docked panes and native pane windows share one layout. Hidden conversations remember
//! their arrangement; collapsed Notifications remember their side and width.

use eframe::egui;
use egui_dock::{DockState, NodeIndex, SurfaceIndex};
use serde::{Deserialize, Serialize};

use super::tokens::{self, height, space};
use super::{icons, kit};

mod popout;
pub use popout::PaneWindow;

/// A dock tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pane {
    /// Filters, runs and the whip log.
    Sidebar,
    /// The farm.
    Farm,
    /// The selected node's attributes and actions, or the King's summary.
    Details,
    Reviews,
    Chronicle,
    Files,
    /// The King's chat, the selected agent's screen and input, a subagent's transcript or the
    /// multi-selection.
    Conversation,
    /// The notification history, newest first.
    Notifications,
    /// Pending Envoy drafts and delivery history.
    Envoy,
    /// Assigned Linear issues.
    Linear,
    /// Legacy saved tab, removed on load. The Ledger now opens as a modal.
    Ledger,
}

/// Panes that must exist, either docked or in a native window.
const FIXED: [Pane; 3] = [Pane::Sidebar, Pane::Farm, Pane::Details];

// Default widths as shares of the window, matching the old fixed columns on a 1728 pt
// window: sidebar 260, details 270, conversation 45 %.
const CONVERSATION_SHARE: f32 = 0.45;
const SIDEBAR_SHARE_OF_REST: f32 = 0.27;
const DETAILS_SHARE_OF_MIDDLE: f32 = 0.39;
/// The notifications panel's default width as a share of the window.
const NOTIFICATIONS_SHARE: f32 = 0.2;

/// A window edge the notifications panel sits at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Side {
    #[default]
    Left,
    Right,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

/// Notifications stay open while popped; side and width describe their docked place.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationsDock {
    pub open: bool,
    pub side: Side,
    /// Its width as a share of the window.
    pub share: f32,
}

impl Default for NotificationsDock {
    fn default() -> Self {
        Self {
            open: true,
            side: Side::Left,
            share: NOTIFICATIONS_SHARE,
        }
    }
}

/// The main dock, native pane windows and the hidden conversation's return arrangement.
#[derive(Clone)]
pub struct PaneLayout {
    dock: DockState<Pane>,
    stashed: Option<DockState<Pane>>,
    pub notifications: NotificationsDock,
    windows: Vec<PaneWindow>,
    window_focus: Vec<Pane>,
}

impl Default for PaneLayout {
    fn default() -> Self {
        Self::from_dock(default_dock())
    }
}

impl std::fmt::Debug for PaneLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaneLayout")
            .field("leaves", &leaves(&self.dock))
            .finish_non_exhaustive()
    }
}

/// Sidebar (with the Envoy behind it) | farm | details | conversation, as the columns were
/// before docking.
pub fn default_dock() -> DockState<Pane> {
    let mut dock = DockState::new(vec![Pane::Farm]);
    let tree = dock.main_surface_mut();
    let [rest, _] = tree.split_right(
        NodeIndex::root(),
        1.0 - CONVERSATION_SHARE,
        vec![Pane::Conversation],
    );
    let [farm, _] = tree.split_left(
        rest,
        SIDEBAR_SHARE_OF_REST,
        vec![Pane::Sidebar, Pane::Envoy],
    );
    tree.split_right(
        farm,
        1.0 - DETAILS_SHARE_OF_MIDDLE,
        vec![Pane::Details, Pane::Reviews, Pane::Chronicle],
    );
    dock
}

impl PaneLayout {
    fn from_dock(dock: DockState<Pane>) -> Self {
        Self {
            dock,
            stashed: None,
            notifications: NotificationsDock::default(),
            windows: Vec::new(),
            window_focus: Vec::new(),
        }
    }

    pub fn dock(&self) -> &DockState<Pane> {
        &self.dock
    }

    pub fn dock_mut(&mut self) -> &mut DockState<Pane> {
        &mut self.dock
    }

    /// Back to [`default_dock`].
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The saved form: RON of the dock state (JSON cannot hold its infinite placeholder
    /// rects), kept as a string so a layout from another
    /// egui_dock version fails alone instead of failing the whole saved state.
    pub fn encode(&self) -> Option<String> {
        ron::to_string(&self.dock)
            .inspect_err(|err| log::warn!("dock: could not save the layout: {err}"))
            .ok()
    }

    /// The layout saved by [`Self::encode`], or `None` if it is unreadable or lacks a pane.
    pub fn decode(saved: &str) -> Option<Self> {
        Self::decode_with_windows(saved, Vec::new())
    }

    pub fn decode_with_windows(saved: &str, windows: Vec<PaneWindow>) -> Option<Self> {
        let mut dock: DockState<Pane> = ron::from_str(saved)
            .inspect_err(|err| log::warn!("dock: ignoring the saved layout: {err}"))
            .ok()?;
        if let Some(path) = dock.find_tab(&Pane::Ledger) {
            dock.remove_tab(path);
        }
        if !valid(&dock, &windows) {
            return None;
        }
        let mut layout = Self::from_dock(dock);
        layout.windows = windows;
        // Layouts saved before the Envoy had its tab beside the Clan gain it there.
        if !layout.contains(Pane::Envoy) {
            layout.add_beside_sidebar(Pane::Envoy);
        }
        Some(layout)
    }

    /// Present in the dock or a native window.
    pub fn contains(&self, pane: Pane) -> bool {
        self.is_popped(pane) || self.dock.find_tab(&pane).is_some()
    }

    /// Whether `pane` is the active tab of a docked group.
    pub fn is_visible(&self, pane: Pane) -> bool {
        let Some(path) = self.dock.find_tab(&pane) else {
            return false;
        };
        self.dock
            .leaf(path.node_path())
            .is_ok_and(|leaf| leaf.active == path.tab)
    }

    /// Activates a dock tab or queues focus for its native window.
    pub fn activate(&mut self, pane: Pane) {
        if self.is_popped(pane) {
            if !self.window_focus.contains(&pane) {
                self.window_focus.push(pane);
            }
            return;
        }
        if let Some(path) = self.dock.find_tab(&pane) {
            let _ = self.dock.set_active_tab(path);
        }
    }

    /// Puts the conversation pane in or takes it out. It returns where it was when the other
    /// panes have not moved since, else as the rightmost column. Popped and last-docked
    /// conversations stay present.
    pub fn set_conversation(&mut self, present: bool) {
        if self.is_popped(Pane::Conversation) {
            return;
        }
        match (present, self.dock.find_tab(&Pane::Conversation)) {
            (true, None) => {
                let stashed = self.stashed.take().filter(|stashed| {
                    let without = stashed.filter_tabs(|p| *p != Pane::Conversation);
                    leaves(&without) == leaves(&self.dock)
                });
                match stashed {
                    Some(dock) => self.dock = dock,
                    None => {
                        self.dock.main_surface_mut().split_right(
                            NodeIndex::root(),
                            1.0 - CONVERSATION_SHARE,
                            vec![Pane::Conversation],
                        );
                    }
                }
            }
            (false, Some(path)) if self.docked_count() > 1 => {
                self.stashed = Some(self.dock.clone());
                self.dock.remove_tab(path);
            }
            _ => {}
        }
    }

    /// Opens the Envoy's tab beside the Clan, or brings its existing tab forward.
    pub fn open_envoy(&mut self) {
        if !self.contains(Pane::Envoy) {
            self.add_beside_sidebar(Pane::Envoy);
        }
        self.activate(Pane::Envoy);
    }

    /// Adds `pane` as a background tab of the sidebar's group, or as a right column while the
    /// sidebar is in its own window.
    fn add_beside_sidebar(&mut self, pane: Pane) {
        match self.dock.find_tab(&Pane::Sidebar) {
            Some(sidebar) => self
                .dock
                .leaf_mut(sidebar.node_path())
                .expect("Sidebar leaf")
                .tabs
                .push(pane),
            None => {
                self.dock
                    .main_surface_mut()
                    .split_right(NodeIndex::root(), 0.65, vec![pane]);
            }
        }
    }

    pub fn open_files(&mut self) {
        self.ensure_details_tab(Pane::Files);
        self.activate(Pane::Files);
    }

    fn ensure_details_tab(&mut self, pane: Pane) {
        if self.contains(pane) {
            return;
        }
        if let Some(details) = self.dock.find_tab(&Pane::Details) {
            self.dock
                .leaf_mut(details.node_path())
                .expect("Details leaf")
                .tabs
                .push(pane);
        } else {
            self.dock
                .main_surface_mut()
                .split_right(NodeIndex::root(), 0.65, vec![pane]);
        }
    }

    pub fn open_chronicle(&mut self) {
        self.ensure_details_tab(Pane::Chronicle);
        self.activate(Pane::Chronicle);
    }

    pub fn open_reviews(&mut self) {
        self.ensure_details_tab(Pane::Reviews);
        self.activate(Pane::Reviews);
    }

    pub fn toggle_reviews(&mut self) {
        if self.is_visible(Pane::Reviews) && self.docked_count() > 1 {
            if let Some(path) = self.dock.find_tab(&Pane::Reviews) {
                self.dock.remove_tab(path);
            }
        } else {
            self.open_reviews();
        }
    }

    pub fn open_linear(&mut self) {
        if !self.contains(Pane::Linear) {
            self.dock
                .main_surface_mut()
                .split_right(NodeIndex::root(), 0.65, vec![Pane::Linear]);
        }
        self.activate(Pane::Linear);
    }

    /// The conversation's tab was closed in the dock; `before` is the layout that had it.
    pub fn closed_conversation(&mut self, before: PaneLayout) {
        self.stashed = Some(before.dock);
    }

    /// Puts the notifications pane in or takes it out to match whether its panel is open. It
    /// comes in at its remembered side and width. Popped and last-docked Notifications stay open.
    pub fn sync_notifications(&mut self) {
        if self.is_popped(Pane::Notifications) {
            self.notifications.open = true;
            return;
        }
        if self.docked_count() == 1 && self.contains(Pane::Notifications) {
            self.notifications.open = true;
        }
        match (
            self.notifications.open,
            self.dock.find_tab(&Pane::Notifications),
        ) {
            (true, None) => {
                let share = self.notifications.share.clamp(0.08, 0.6);
                let tree = self.dock.main_surface_mut();
                match self.notifications.side {
                    Side::Left => {
                        tree.split_left(NodeIndex::root(), share, vec![Pane::Notifications]);
                    }
                    Side::Right => {
                        tree.split_right(NodeIndex::root(), 1.0 - share, vec![Pane::Notifications]);
                    }
                }
            }
            (false, Some(path)) => {
                self.remember_notifications_place();
                self.dock.remove_tab(path);
            }
            _ => {}
        }
    }

    /// Collapses the notifications panel to its strip.
    pub fn collapse_notifications(&mut self) {
        self.notifications.open = false;
        self.sync_notifications();
    }

    /// Opens the notifications panel, bringing its tab to the front.
    pub fn open_notifications(&mut self) {
        self.notifications.open = true;
        self.sync_notifications();
        self.activate(Pane::Notifications);
    }

    /// The notifications tab was closed in the dock; `before` is the layout that had it.
    pub fn closed_notifications(&mut self, before: &PaneLayout) {
        self.notifications = before.notifications;
        if let Some((side, share)) = before.notifications_place() {
            self.notifications.side = side;
            self.notifications.share = share;
        }
        self.notifications.open = false;
    }

    /// Moves the open notifications panel to the other side of the window.
    pub fn switch_notifications_side(&mut self) {
        let side = self
            .notifications_place()
            .map_or(self.notifications.side, |(side, _)| side);
        self.collapse_notifications();
        self.notifications.side = side.other();
        self.open_notifications();
    }

    fn remember_notifications_place(&mut self) {
        if let Some((side, share)) = self.notifications_place() {
            self.notifications.side = side;
            self.notifications.share = share;
        }
    }

    /// The side and width share the notifications pane was last drawn at, from the dock's
    /// rects; `None` before it was drawn.
    fn notifications_place(&self) -> Option<(Side, f32)> {
        let path = self.dock.find_tab(&Pane::Notifications)?;
        let rect = self.dock.leaf(path.node_path()).ok()?.rect;
        let area = self
            .dock
            .iter_leaves()
            .map(|(_, leaf)| leaf.rect)
            .filter(|r| r.is_finite() && r.is_positive())
            .reduce(|a, b| a.union(b))?;
        if !rect.is_finite() || !rect.is_positive() {
            return None;
        }
        let side = if rect.center().x < area.center().x {
            Side::Left
        } else {
            Side::Right
        };
        Some((side, (rect.width() / area.width()).clamp(0.08, 0.6)))
    }
}

/// Each tab group's panes, in tree order: the arrangement without sizes.
fn leaves(dock: &DockState<Pane>) -> Vec<Vec<Pane>> {
    dock.iter_leaves()
        .map(|(_, leaf)| leaf.tabs.clone())
        .collect()
}

/// One non-empty main dock, with each fixed pane present once across dock and windows.
fn valid(dock: &DockState<Pane>, windows: &[PaneWindow]) -> bool {
    let panes: Vec<Pane> = dock
        .iter_all_tabs()
        .map(|(_, pane)| *pane)
        .chain(windows.iter().map(|window| window.pane))
        .collect();
    let count = |pane: Pane| panes.iter().filter(|p| **p == pane).count();
    dock.iter_surfaces_indexed()
        .all(|(index, _)| index == SurfaceIndex::main())
        && dock.iter_all_tabs().next().is_some()
        && FIXED.iter().all(|pane| count(*pane) == 1)
        && panes.iter().all(|pane| count(*pane) == 1)
        && windows.iter().all(|window| window.pane != Pane::Ledger)
}

/// egui_dock's tab title padding and add-button width (crate-private there).
const TAB_TEXT_PAD: f32 = 8.0;
const TAB_BUTTON: f32 = 24.0;
/// Between two tabs; a hovered tab's close cross sits in the gap after it.
const TAB_SPACING: f32 = 10.0;
const TAB_CLOSE_X: f32 = 9.0;

/// The dock in the design tokens: underline tabs on the pane surface, one hairline between
/// panes, no boxed frames. [`TabChrome`] paints the parts egui_dock can't style.
pub fn style(ui: &egui::Ui) -> egui_dock::Style {
    use egui::{Color32, CornerRadius, Margin, Stroke};
    let p = tokens::of(ui).p;
    let mut style = egui_dock::Style::from_egui(ui.style());
    style.dock_area_padding = None;
    style.main_surface_border_stroke = Stroke::NONE;
    style.main_surface_border_rounding = CornerRadius::ZERO;
    style.tab_bar.bg_fill = p.panel;
    style.tab_bar.height = height::TAB_BAR;
    style.tab_bar.hline_color = p.border_subtle;
    style.tab_bar.corner_radius = CornerRadius::ZERO;
    style.tab_bar.show_scroll_bar_on_overflow = false;
    style.tab_bar.inner_margin = Margin {
        left: space::MD as i8,
        right: space::XS as i8,
        ..Margin::ZERO
    };
    let tab = |text_color| egui_dock::TabInteractionStyle {
        outline_color: Color32::TRANSPARENT,
        corner_radius: CornerRadius::ZERO,
        bg_fill: p.panel,
        text_color,
    };
    style.tab.active = tab(p.text);
    style.tab.active_with_kb_focus = tab(p.text);
    style.tab.focused = tab(p.text);
    style.tab.focused_with_kb_focus = tab(p.text);
    style.tab.hovered = tab(p.text_secondary);
    style.tab.inactive = tab(p.text_tertiary);
    style.tab.inactive_with_kb_focus = tab(p.text_secondary);
    style.tab.hline_below_active_tab_name = true;
    style.tab.spacing = TAB_SPACING;
    style.tab.tab_body.stroke = Stroke::NONE;
    style.tab.tab_body.bg_fill = p.panel;
    style.tab.tab_body.corner_radius = CornerRadius::ZERO;
    style.separator.width = 1.0;
    style.separator.extra_interact_width = 6.0;
    style.separator.color_idle = p.border_subtle;
    style.separator.color_hovered = p.border_strong;
    style.separator.color_dragged = p.accent;
    // The add button carries the `···` menu; TabChrome paints its glyph.
    style.buttons.add_tab_align = egui_dock::TabAddAlign::Right;
    style.buttons.add_tab_color = Color32::TRANSPARENT;
    style.buttons.add_tab_active_color = Color32::TRANSPARENT;
    style.buttons.add_tab_bg_fill = p.hover;
    style.buttons.add_tab_border_color = Color32::TRANSPARENT;
    style
}

/// What egui_dock's tab bar can't style, drawn around it with its close buttons off: a close
/// cross after a closeable tab only while it is hovered, the active tab's accent underline,
/// and each group's `···` menu glyph.
#[derive(Debug, Default)]
pub struct TabChrome {
    /// This frame's tabs: pane, rect, visible part.
    tabs: Vec<(Pane, egui::Rect, egui::Rect)>,
    close: Option<Pane>,
}

impl TabChrome {
    /// From `TabViewer::on_tab_button`.
    pub fn on_tab(&mut self, pane: Pane, response: &egui::Response, closeable: bool) {
        self.tabs
            .push((pane, response.rect, response.interact_rect));
        if !closeable {
            return;
        }
        let ctx = &response.ctx;
        let cross = egui::Rect::from_center_size(
            egui::pos2(
                response.rect.right() + TAB_SPACING / 2.0 - 1.0,
                response.rect.center().y,
            ),
            egui::Vec2::splat(TAB_CLOSE_X + 3.0),
        );
        let reach = response
            .rect
            .union(cross)
            .intersect(response.interact_rect.with_max_x(cross.right()));
        // Only when nothing (a popover, a window) covers the tab bar there.
        let pointer = ctx
            .pointer_hover_pos()
            .filter(|p| ctx.layer_id_at(*p) == Some(response.layer_id));
        if !pointer.is_some_and(|p| reach.contains(p)) || ctx.dragged_id().is_some() {
            return;
        }
        let on_cross = pointer.is_some_and(|p| cross.contains(p));
        if on_cross {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let t = tokens::of_ctx(ctx);
        let painter = ctx.layer_painter(response.layer_id);
        let c = cross.center();
        let d = TAB_CLOSE_X / 2.0;
        let color = if on_cross {
            t.p.text
        } else {
            t.p.text_tertiary
        };
        let stroke = egui::Stroke::new(1.0, color);
        painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
        painter.line_segment([c + egui::vec2(d, -d), c + egui::vec2(-d, d)], stroke);
        let clicked = on_cross && ctx.input(|i| i.pointer.primary_clicked());
        if clicked || response.middle_clicked() {
            self.close = Some(pane);
        }
    }

    /// From the tab's context menu.
    pub fn request_close(&mut self, pane: Pane) {
        self.close = Some(pane);
    }

    /// The tab whose close cross, middle click or context menu asked to close it this frame.
    pub fn take_close(&mut self) -> Option<Pane> {
        self.close.take()
    }

    /// After the dock is drawn: underlines and `···` glyphs for the main surface's groups.
    pub fn paint(&mut self, ui: &egui::Ui, dock: &DockState<Pane>, style: &egui_dock::Style) {
        let t = tokens::of(ui);
        for (path, leaf) in dock.iter_leaves() {
            if !path.surface.is_main() || leaf.tab_bar_hidden {
                continue;
            }
            let active = leaf.tabs.get(leaf.active.0);
            if let Some((_, rect, visible)) = self.tabs.iter().find(|tab| Some(&tab.0) == active) {
                let line = egui::Rect::from_x_y_ranges(
                    rect.left() + TAB_TEXT_PAD..=rect.right() - TAB_TEXT_PAD,
                    rect.bottom() - 2.0..=rect.bottom(),
                );
                ui.painter()
                    .with_clip_rect(*visible)
                    .rect_filled(line, 1, t.p.accent);
            }
            let bar = egui::Rect::from_min_size(
                leaf.rect.min,
                egui::vec2(leaf.rect.width(), style.tab_bar.height),
            ) - style.tab_bar.inner_margin;
            let button = egui::Rect::from_min_max(
                egui::pos2(bar.right() - TAB_BUTTON, bar.top()),
                egui::pos2(bar.right(), bar.bottom() - 2.0),
            );
            let color = if ui.rect_contains_pointer(button) {
                t.p.text
            } else {
                t.p.text_tertiary
            };
            kit::paint_icon(ui.painter(), button.center(), icons::DOTS, 16.0, color);
        }
        self.tabs.clear();
    }
}

#[cfg(test)]
mod tests {
    use egui_dock::TabIndex;

    use super::*;

    /// Each tab group's first pane with its left edge and width on a `window` wide screen,
    /// left to right, laid out the way DockArea divides the tree.
    pub(super) fn columns(dock: &DockState<Pane>, window: f32) -> Vec<(Pane, f32, f32)> {
        fn place(
            tree: &egui_dock::Tree<Pane>,
            node: NodeIndex,
            rect: egui::Rect,
            out: &mut Vec<(Pane, f32, f32)>,
        ) {
            match &tree[node] {
                egui_dock::Node::Leaf(leaf) => out.push((leaf.tabs[0], rect.left(), rect.width())),
                egui_dock::Node::Horizontal(split) => {
                    let (left, right) = rect.split_left_right_at_fraction(split.fraction);
                    place(tree, node.left(), left, out);
                    place(tree, node.right(), right, out);
                }
                egui_dock::Node::Vertical(split) => {
                    let (top, bottom) = rect.split_top_bottom_at_fraction(split.fraction);
                    place(tree, node.left(), top, out);
                    place(tree, node.right(), bottom, out);
                }
                egui_dock::Node::Empty => {}
            }
        }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(window, 900.0));
        let mut out = Vec::new();
        place(dock.main_surface(), NodeIndex::root(), rect, &mut out);
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    }

    #[test]
    fn files_can_pop_out_and_return_without_losing_the_hold_layout() {
        let mut layout = PaneLayout::default();
        layout.open_files();
        let before = layout.encode().unwrap();
        assert!(layout.pop_out(Pane::Files));
        assert!(layout.is_popped(Pane::Files));
        assert!(layout.contains(Pane::Farm));
        layout.dock_back(Pane::Files);
        assert_eq!(layout.encode().unwrap(), before);
    }

    #[test]
    fn old_ledger_split_is_removed_without_resetting_the_other_panes() {
        let mut layout = PaneLayout::default();
        layout
            .dock
            .main_surface_mut()
            .split_below(NodeIndex::root(), 0.7, vec![Pane::Linear]);
        let geometry = |layout: &PaneLayout| {
            ron::to_string(
                &layout
                    .dock
                    .main_surface()
                    .iter()
                    .filter(|node| !matches!(node, egui_dock::Node::Empty))
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        };
        let before = geometry(&layout);
        layout
            .dock
            .main_surface_mut()
            .split_right(NodeIndex::root(), 0.6, vec![Pane::Ledger]);
        let restored = PaneLayout::decode(&layout.encode().unwrap()).unwrap();
        assert!(!restored.contains(Pane::Ledger));
        assert_eq!(geometry(&restored), before);
    }

    #[test]
    fn default_is_the_old_column_arrangement() {
        let dock = default_dock();
        assert!(valid(&dock, &[]));
        let placed = columns(&dock, 1728.0);
        let order: Vec<Pane> = placed.iter().map(|c| c.0).collect();
        assert_eq!(
            order,
            [Pane::Sidebar, Pane::Farm, Pane::Details, Pane::Conversation]
        );
        let width = |pane| placed.iter().find(|c| c.0 == pane).unwrap().2;
        assert!((width(Pane::Conversation) - 0.45 * 1728.0).abs() < 1.0);
        assert!((width(Pane::Sidebar) - 260.0).abs() < 10.0, "{placed:?}");
        assert!((width(Pane::Details) - 270.0).abs() < 10.0, "{placed:?}");
    }

    #[test]
    fn layout_round_trips_through_its_saved_form() {
        let mut layout = PaneLayout::default();
        // Rearrange: tab the details in with the conversation.
        let details = layout.dock.find_tab(&Pane::Details).unwrap();
        let conversation = layout.dock.find_tab(&Pane::Conversation).unwrap();
        layout.dock.move_tab(
            details,
            (conversation.node_path(), egui_dock::TabInsert::Append),
        );
        let saved = layout.encode().unwrap();
        let restored = PaneLayout::decode(&saved).unwrap();
        assert_eq!(leaves(&restored.dock), leaves(&layout.dock));
        assert_ne!(leaves(&restored.dock), leaves(&default_dock()));
    }

    #[test]
    fn unreadable_or_incomplete_layouts_are_rejected() {
        assert!(PaneLayout::decode("not json").is_none());
        let no_farm = DockState::new(vec![Pane::Sidebar, Pane::Details]);
        let saved = ron::to_string(&no_farm).unwrap();
        assert!(PaneLayout::decode(&saved).is_none());
        let twice = DockState::new(vec![Pane::Sidebar, Pane::Farm, Pane::Details, Pane::Farm]);
        let saved = ron::to_string(&twice).unwrap();
        assert!(PaneLayout::decode(&saved).is_none());
        let no_conversation = DockState::new(vec![Pane::Sidebar, Pane::Farm, Pane::Details]);
        let saved = ron::to_string(&no_conversation).unwrap();
        assert!(PaneLayout::decode(&saved).is_some());
    }

    #[test]
    fn reviews_tabs_with_details_reopens_and_preserves_dragged_layout() {
        let mut layout = PaneLayout::default();
        let details = layout.dock.find_tab(&Pane::Details).unwrap();
        assert_eq!(
            layout.dock.find_tab(&Pane::Reviews).unwrap().node_path(),
            details.node_path()
        );
        assert!(!layout.is_visible(Pane::Reviews));
        layout.open_reviews();
        assert!(layout.is_visible(Pane::Reviews));
        let review = layout.dock.find_tab(&Pane::Reviews).unwrap();
        let farm = layout.dock.find_tab(&Pane::Farm).unwrap();
        layout
            .dock
            .move_tab(review, (farm.node_path(), egui_dock::TabInsert::Append));
        let mut restored = PaneLayout::decode(&layout.encode().unwrap()).unwrap();
        restored.open_reviews();
        assert_eq!(
            restored.dock.find_tab(&Pane::Reviews).unwrap().node_path(),
            restored.dock.find_tab(&Pane::Farm).unwrap().node_path()
        );
        restored.toggle_reviews();
        let mut restored = PaneLayout::decode(&restored.encode().unwrap()).unwrap();
        assert!(
            !restored.contains(Pane::Reviews),
            "closed tab stays closed after restart"
        );
        restored.open_reviews();
        assert!(restored.is_visible(Pane::Reviews));
        assert_eq!(
            restored.dock.find_tab(&Pane::Reviews).unwrap().node_path(),
            restored.dock.find_tab(&Pane::Details).unwrap().node_path()
        );
    }

    #[test]
    fn linear_pane_reopens_and_survives_saved_layouts() {
        let mut layout = PaneLayout::default();
        layout.open_linear();
        layout.open_linear();
        let saved = layout.encode().unwrap();
        let mut layout = PaneLayout::decode(&saved).unwrap();
        assert!(layout.is_visible(Pane::Linear));
        let path = layout.dock.find_tab(&Pane::Linear).unwrap();
        layout.dock.remove_tab(path);
        layout.open_linear();
        assert!(layout.is_visible(Pane::Linear));
        assert!(layout.contains(Pane::Conversation));
    }

    #[test]
    fn reset_restores_the_default() {
        let mut layout = PaneLayout::default();
        layout.set_conversation(false);
        let farm = layout.dock.find_tab(&Pane::Farm).unwrap();
        let sidebar = layout.dock.find_tab(&Pane::Sidebar).unwrap();
        layout
            .dock
            .move_tab(farm, (sidebar.node_path(), egui_dock::TabInsert::Append));
        layout.reset();
        assert_eq!(leaves(&layout.dock), leaves(&default_dock()));
        assert!(layout.stashed.is_none());
    }

    #[test]
    fn conversation_returns_where_it_was() {
        let mut layout = PaneLayout::default();
        // Tab it in with the farm.
        let conversation = layout.dock.find_tab(&Pane::Conversation).unwrap();
        let farm = layout.dock.find_tab(&Pane::Farm).unwrap();
        layout.dock.move_tab(
            conversation,
            (farm.node_path(), egui_dock::TabInsert::Append),
        );
        let arranged = leaves(&layout.dock);
        layout.set_conversation(false);
        assert!(!layout.contains(Pane::Conversation));
        layout.set_conversation(true);
        assert_eq!(leaves(&layout.dock), arranged);
    }

    #[test]
    fn conversation_goes_right_when_the_others_moved() {
        let mut layout = PaneLayout::default();
        layout.set_conversation(false);
        let details = layout.dock.find_tab(&Pane::Details).unwrap();
        let farm = layout.dock.find_tab(&Pane::Farm).unwrap();
        layout
            .dock
            .move_tab(details, (farm.node_path(), egui_dock::TabInsert::Append));
        layout.set_conversation(true);
        assert!(layout.contains(Pane::Conversation));
        let root = &layout.dock.main_surface()[NodeIndex::root()];
        assert!(root.is_horizontal());
        let right = &layout.dock.main_surface()[NodeIndex::root().right()];
        assert_eq!(right.tabs(), Some(&[Pane::Conversation][..]));
    }

    #[test]
    fn a_tab_behind_another_is_not_visible_until_activated() {
        let mut layout = PaneLayout::default();
        let conversation = layout.dock.find_tab(&Pane::Conversation).unwrap();
        let farm = layout.dock.find_tab(&Pane::Farm).unwrap();
        layout.dock.move_tab(
            conversation,
            (farm.node_path(), egui_dock::TabInsert::Insert(TabIndex(0))),
        );
        let farm = layout.dock.find_tab(&Pane::Farm).unwrap();
        let _ = layout.dock.set_active_tab(farm);
        assert!(!layout.is_visible(Pane::Conversation));
        layout.activate(Pane::Conversation);
        assert!(layout.is_visible(Pane::Conversation));
        assert!(!layout.is_visible(Pane::Farm));
    }

    #[test]
    fn the_envoy_sits_behind_the_clan() {
        let layout = PaneLayout::default();
        let sidebar = layout.dock.find_tab(&Pane::Sidebar).unwrap();
        let leaf = layout.dock.leaf(sidebar.node_path()).unwrap();
        assert_eq!(leaf.tabs, [Pane::Sidebar, Pane::Envoy]);
        assert!(layout.is_visible(Pane::Sidebar));
        let mut layout = layout;
        layout.open_envoy();
        assert!(layout.is_visible(Pane::Envoy));
    }

    #[test]
    fn saved_layouts_gain_the_envoy_tab_once() {
        let mut old = default_dock();
        let envoy = old.find_tab(&Pane::Envoy).unwrap();
        old.remove_tab(envoy);
        let saved = ron::to_string(&old).unwrap();
        let layout = PaneLayout::decode(&saved).unwrap();
        let sidebar = layout.dock.find_tab(&Pane::Sidebar).unwrap();
        assert_eq!(
            layout.dock.leaf(sidebar.node_path()).unwrap().tabs,
            [Pane::Sidebar, Pane::Envoy]
        );
        assert!(layout.is_visible(Pane::Sidebar), "added behind the Clan");
        // Popped out, it stays in its window.
        let window = PaneWindow {
            pane: Pane::Envoy,
            geometry: Default::default(),
            return_layout: None,
            initial_geometry: None,
        };
        let popped = PaneLayout::decode_with_windows(&saved, vec![window]).unwrap();
        assert!(popped.is_popped(Pane::Envoy));
        assert_eq!(
            popped
                .dock
                .iter_all_tabs()
                .filter(|(_, p)| **p == Pane::Envoy)
                .count(),
            0
        );
    }

    #[test]
    fn style_draws_underline_tabs_from_the_tokens() {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        for dark in [true, false] {
            ctx.set_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let p = tokens::of(ui).p;
                let style = style(ui);
                assert_eq!(style.tab_bar.height, height::TAB_BAR);
                assert_eq!(style.tab_bar.bg_fill, p.panel);
                assert_eq!(style.tab_bar.hline_color, p.border_subtle);
                assert_eq!(style.tab.active.text_color, p.text);
                assert_eq!(style.tab.inactive.text_color, p.text_tertiary);
                for tab in [&style.tab.active, &style.tab.inactive, &style.tab.hovered] {
                    assert_eq!(tab.outline_color, egui::Color32::TRANSPARENT);
                    assert_eq!(tab.bg_fill, p.panel);
                }
                assert_eq!(style.tab.tab_body.stroke, egui::Stroke::NONE);
                assert_eq!(style.main_surface_border_stroke, egui::Stroke::NONE);
                assert_eq!(style.separator.width, 1.0);
                assert_eq!(style.separator.color_idle, p.border_subtle);
            });
            output.textures_delta.clear();
        }
    }

    /// TabChrome's underline and close cross assume egui_dock's tab layout without close
    /// buttons: the title with 8 pt padding each side, tabs `TAB_SPACING` apart.
    #[test]
    fn chrome_matches_egui_docks_tab_geometry() {
        struct Viewer(TabChrome);
        impl egui_dock::TabViewer for Viewer {
            type Tab = Pane;
            fn id(&mut self, tab: &mut Pane) -> egui::Id {
                egui::Id::new(*tab)
            }
            fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
                format!("{tab:?}").into()
            }
            fn ui(&mut self, _: &mut egui::Ui, _: &mut Pane) {}
            fn is_closeable(&self, tab: &Pane) -> bool {
                *tab == Pane::Envoy
            }
            fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
                let closeable = self.is_closeable(tab);
                self.0.on_tab(*tab, response, closeable);
            }
        }
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let mut dock = DockState::new(vec![Pane::Sidebar, Pane::Envoy]);
        let mut viewer = Viewer(TabChrome::default());
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui_dock::DockArea::new(&mut dock)
                .style(style(ui))
                .show_close_buttons(false)
                .show_add_buttons(true)
                .show_inside(ui, &mut viewer);
            let [(first, a, _), (_, b, _)] = viewer.0.tabs[..] else {
                panic!("two tabs: {:?}", viewer.0.tabs);
            };
            let text = egui::WidgetText::from(format!("{first:?}"))
                .into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button)
                .size()
                .x;
            assert!(
                (a.width() - (text + 2.0 * TAB_TEXT_PAD)).abs() < 0.5,
                "{a:?}"
            );
            assert!(
                (b.left() - a.right() - TAB_SPACING).abs() < 0.5,
                "{a:?} {b:?}"
            );
        });
        output.textures_delta.clear();
    }

    /// Gives each leaf the rect DockArea would, as if the layout was drawn `window` wide.
    fn draw(layout: &mut PaneLayout, window: f32) {
        fn place(tree: &mut egui_dock::Tree<Pane>, node: NodeIndex, rect: egui::Rect) {
            match &mut tree[node] {
                egui_dock::Node::Leaf(leaf) => leaf.rect = rect,
                egui_dock::Node::Horizontal(split) => {
                    let (left, right) = rect.split_left_right_at_fraction(split.fraction);
                    place(tree, node.left(), left);
                    place(tree, node.right(), right);
                }
                egui_dock::Node::Vertical(split) => {
                    let (top, bottom) = rect.split_top_bottom_at_fraction(split.fraction);
                    place(tree, node.left(), top);
                    place(tree, node.right(), bottom);
                }
                egui_dock::Node::Empty => {}
            }
        }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(window, 900.0));
        place(layout.dock.main_surface_mut(), NodeIndex::root(), rect);
    }

    #[test]
    fn notifications_open_as_a_left_column_by_default() {
        let mut layout = PaneLayout::default();
        layout.sync_notifications();
        let placed = columns(&layout.dock, 1728.0);
        assert_eq!(placed[0].0, Pane::Notifications);
        assert!((placed[0].2 - 0.2 * 1728.0).abs() < 1.0, "{placed:?}");
        let saved = layout.encode().unwrap();
        let restored = PaneLayout::decode(&saved).unwrap();
        assert!(restored.contains(Pane::Notifications));
    }

    #[test]
    fn collapsed_notifications_return_at_their_side_and_width() {
        let mut layout = PaneLayout::default();
        layout.notifications.side = Side::Right;
        layout.notifications.share = 0.25;
        layout.sync_notifications();
        draw(&mut layout, 2000.0);
        let placed = columns(&layout.dock, 2000.0);
        assert_eq!(placed.last().unwrap().0, Pane::Notifications);
        layout.collapse_notifications();
        assert!(!layout.contains(Pane::Notifications));
        assert!(!layout.notifications.open);
        assert_eq!(layout.notifications.side, Side::Right);
        assert!((layout.notifications.share - 0.25).abs() < 0.01);
        layout.open_notifications();
        let placed = columns(&layout.dock, 2000.0);
        let last = placed.last().unwrap();
        assert_eq!(last.0, Pane::Notifications);
        assert!((last.2 - 500.0).abs() < 1.0, "{placed:?}");
    }

    #[test]
    fn notifications_switch_sides() {
        let mut layout = PaneLayout::default();
        layout.sync_notifications();
        draw(&mut layout, 1728.0);
        layout.switch_notifications_side();
        assert!(layout.notifications.open);
        assert_eq!(layout.notifications.side, Side::Right);
        let placed = columns(&layout.dock, 1728.0);
        assert_eq!(placed.last().unwrap().0, Pane::Notifications);
    }

    #[test]
    fn closing_the_notifications_tab_collapses_them_where_they_were() {
        let mut layout = PaneLayout::default();
        layout.notifications.side = Side::Right;
        layout.sync_notifications();
        draw(&mut layout, 1728.0);
        let before = layout.clone();
        let path = layout.dock.find_tab(&Pane::Notifications).unwrap();
        layout.dock.remove_tab(path);
        layout.closed_notifications(&before);
        assert!(!layout.notifications.open);
        assert_eq!(layout.notifications.side, Side::Right);
        layout.sync_notifications();
        assert!(!layout.contains(Pane::Notifications), "stays collapsed");
    }
}
