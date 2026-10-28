//! Moving a pane between the dock and a native window, with a conditional return snapshot.

use super::*;
use crate::ui::screens::WindowGeometry;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneWindow {
    pub pane: Pane,
    pub geometry: WindowGeometry,
    /// Restored only while the remaining dock shape and split sizes still match.
    pub return_layout: Option<String>,
    /// Kept fixed after creation so observed moves do not become resize commands.
    #[serde(skip)]
    pub initial_geometry: Option<WindowGeometry>,
}

impl Pane {
    pub fn viewport_id(self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("pane_window", self))
    }
}

impl PaneLayout {
    pub fn windows(&self) -> &[PaneWindow] {
        &self.windows
    }

    pub fn window_mut(&mut self, pane: Pane) -> Option<&mut PaneWindow> {
        self.windows.iter_mut().find(|window| window.pane == pane)
    }

    pub fn is_popped(&self, pane: Pane) -> bool {
        self.windows.iter().any(|window| window.pane == pane)
    }

    pub fn docked_count(&self) -> usize {
        self.dock.iter_all_tabs().count()
    }

    pub fn pop_out(&mut self, pane: Pane) -> bool {
        if pane == Pane::Ledger || self.docked_count() <= 1 {
            return false;
        }
        let Some(path) = self.dock.find_tab(&pane) else {
            return false;
        };
        if pane == Pane::Notifications {
            self.remember_notifications_place();
        }
        let rect = self.dock.leaf(path.node_path()).unwrap().viewport;
        let geometry = WindowGeometry {
            inner_size: if rect.is_finite() && rect.is_positive() {
                rect.size()
            } else {
                WindowGeometry::default().inner_size
            },
            ..Default::default()
        };
        let return_layout = self.encode();
        self.dock.remove_tab(path);
        self.windows.push(PaneWindow {
            pane,
            geometry,
            return_layout,
            initial_geometry: None,
        });
        self.activate(pane);
        true
    }

    pub fn dock_back(&mut self, pane: Pane) {
        let Some(index) = self.windows.iter().position(|window| window.pane == pane) else {
            return;
        };
        let window = self.windows.remove(index);
        let restored = window
            .return_layout
            .as_deref()
            .and_then(|saved| ron::from_str::<DockState<Pane>>(saved).ok())
            .filter(|dock| dock.find_tab(&pane).is_some() && valid(dock, &self.windows))
            .filter(|dock| {
                let mut without = dock.clone();
                if let Some(path) = without.find_tab(&pane) {
                    without.remove_tab(path);
                }
                shape(&without) == shape(&self.dock)
            });
        if pane == Pane::Notifications {
            self.notifications.open = true;
        }
        if let Some(dock) = restored {
            self.dock = dock;
        } else if pane == Pane::Notifications {
            self.sync_notifications();
        } else {
            self.dock
                .main_surface_mut()
                .split_right(NodeIndex::root(), 0.65, vec![pane]);
        }
        self.activate(pane);
    }

    /// Converts dock window surfaces in the same frame, retaining the pre-drag return layout.
    pub fn pop_dragged(&mut self, before: &Self, position: Option<egui::Pos2>) -> Vec<Pane> {
        let mut dragged: Vec<_> = self
            .dock
            .iter_all_tabs()
            .filter(|(path, _)| path.surface != egui_dock::SurfaceIndex::main())
            .map(|(_, pane)| *pane)
            .collect();
        if !dragged.is_empty() {
            *self = before.clone();
            dragged.retain(|&pane| {
                if !self.pop_out(pane) {
                    return false;
                }
                self.window_mut(pane).unwrap().geometry.outer_position = position;
                true
            });
        }
        dragged
    }

    /// Drained by the app after creating the child viewports.
    pub fn take_window_focus(&mut self) -> Vec<Pane> {
        std::mem::take(&mut self.window_focus)
    }
}

#[derive(PartialEq)]
enum Shape {
    Empty,
    Leaf(Vec<Pane>),
    Horizontal(f32),
    Vertical(f32),
}

fn shape(dock: &DockState<Pane>) -> Vec<Shape> {
    dock.main_surface()
        .iter()
        .map(|node| match node {
            egui_dock::Node::Empty => Shape::Empty,
            egui_dock::Node::Leaf(leaf) => Shape::Leaf(leaf.tabs.clone()),
            egui_dock::Node::Horizontal(split) => Shape::Horizontal(split.fraction),
            egui_dock::Node::Vertical(split) => Shape::Vertical(split.fraction),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragged_window_becomes_one_native_pane_at_drop_point_and_returns() {
        let mut layout = PaneLayout::default();
        layout.sync_notifications();
        let before = layout.clone();
        let path = layout.dock.find_tab(&Pane::Notifications).unwrap();
        layout.dock.move_tab(
            path,
            egui_dock::TabDestination::Window(egui::Rect::from_min_size(
                egui::pos2(100.0, 100.0),
                egui::vec2(360.0, 640.0),
            )),
        );
        assert_ne!(
            layout
                .dock
                .find_tab(&Pane::Notifications)
                .unwrap()
                .surface
                .0,
            0
        );

        let drop = egui::pos2(-800.0, 300.0);
        assert_eq!(
            layout.pop_dragged(&before, Some(drop)),
            [Pane::Notifications]
        );
        assert!(valid(&layout.dock, layout.windows()));
        assert!(layout.dock.find_tab(&Pane::Notifications).is_none());
        assert_eq!(layout.windows().len(), 1);
        assert_eq!(layout.windows()[0].geometry.outer_position, Some(drop));
        assert_eq!(layout.windows()[0].return_layout, before.encode());
        assert_eq!(layout.notifications, before.notifications);
        layout.dock_back(Pane::Notifications);
        assert!(shape(&layout.dock) == shape(&before.dock));
        assert!(layout.windows().is_empty());
    }

    #[test]
    fn fixed_panes_pop_return_and_roundtrip_without_duplicates() {
        for pane in FIXED {
            let mut layout = PaneLayout::default();
            let before = shape(&layout.dock);
            assert!(layout.pop_out(pane));
            assert!(layout.contains(pane));
            assert!(!layout.is_visible(pane));
            assert!(layout.dock.find_tab(&pane).is_none());
            let mut restored =
                PaneLayout::decode_with_windows(&layout.encode().unwrap(), layout.windows.clone())
                    .unwrap();
            restored.dock_back(pane);
            assert!(shape(&restored.dock) == before);
            assert!(restored.is_visible(pane));
            assert!(restored.windows.is_empty());
        }
    }

    #[test]
    fn open_requests_focus_windows_without_inserting_tabs() {
        let mut layout = PaneLayout::default();
        layout.open_envoy();
        layout.open_linear();
        layout.sync_notifications();
        for pane in [
            Pane::Envoy,
            Pane::Linear,
            Pane::Reviews,
            Pane::Chronicle,
            Pane::Notifications,
            Pane::Conversation,
        ] {
            assert!(layout.pop_out(pane));
        }
        layout.take_window_focus();
        layout.open_envoy();
        layout.open_linear();
        layout.open_reviews();
        layout.open_chronicle();
        layout.open_notifications();
        layout.activate(Pane::Conversation);
        layout.set_conversation(false);
        layout.set_conversation(true);
        layout.sync_notifications();
        let focus = layout.take_window_focus();
        assert_eq!(focus.len(), 6);
        assert!(valid(&layout.dock, &layout.windows));
        assert_eq!(layout.docked_count(), 3);
        layout.toggle_reviews();
        assert_eq!(layout.take_window_focus(), vec![Pane::Reviews]);
    }

    #[test]
    fn optional_panes_open_when_details_is_popped() {
        let mut layout = PaneLayout::from_dock(DockState::new(FIXED.to_vec()));
        layout.pop_out(Pane::Details);
        layout.open_reviews();
        layout.open_chronicle();
        assert!(valid(&layout.dock, &layout.windows));
    }

    #[test]
    fn changed_layout_uses_fallback_and_notifications_remember_side() {
        let mut layout = PaneLayout::default();
        layout.notifications.side = Side::Right;
        layout.sync_notifications();
        layout.pop_out(Pane::Notifications);
        layout.open_envoy();
        layout.dock_back(Pane::Notifications);
        assert!(layout.notifications.open);
        let last = super::super::tests::columns(&layout.dock, 1728.0);
        assert_eq!(last.last().unwrap().0, Pane::Notifications);
        layout.pop_out(Pane::Sidebar);
        layout.open_linear();
        layout.dock_back(Pane::Sidebar);
        let last = super::super::tests::columns(&layout.dock, 1728.0);
        assert_eq!(last.last().unwrap().0, Pane::Sidebar);
    }

    #[test]
    fn rejects_duplicates_and_empty_main_and_reset_docks_everything() {
        let mut layout = PaneLayout::default();
        layout.pop_out(Pane::Farm);
        let mut duplicate = layout.windows.clone();
        duplicate.push(duplicate[0].clone());
        assert!(PaneLayout::decode_with_windows(&layout.encode().unwrap(), duplicate).is_none());
        assert!(
            PaneLayout::decode_with_windows(
                &PaneLayout::default().encode().unwrap(),
                layout.windows.clone()
            )
            .is_none()
        );
        layout.reset();
        assert!(layout.windows.is_empty());
        assert!(layout.take_window_focus().is_empty());
        assert!(!layout.pop_out(Pane::Ledger));
    }

    #[test]
    fn every_automatic_removal_preserves_the_last_docked_pane() {
        for pane in [
            Pane::Conversation,
            Pane::Notifications,
            Pane::Reviews,
            Pane::Envoy,
        ] {
            let mut layout = PaneLayout::from_dock(DockState::new(vec![pane]));
            assert!(!layout.pop_out(pane));
            layout.set_conversation(false);
            layout.collapse_notifications();
            layout.toggle_reviews();
            assert!(layout.docked_count() >= 1);
            if pane == Pane::Notifications {
                assert!(layout.notifications.open);
            }
        }
    }

    #[test]
    fn changed_split_fraction_does_not_restore_old_sizes() {
        let mut layout = PaneLayout::default();
        layout.pop_out(Pane::Reviews);
        if let egui_dock::Node::Horizontal(split) =
            &mut layout.dock.main_surface_mut()[NodeIndex::root()]
        {
            split.fraction = 0.7;
        }
        layout.dock_back(Pane::Reviews);
        assert_eq!(
            super::super::tests::columns(&layout.dock, 1728.0)
                .last()
                .unwrap()
                .0,
            Pane::Reviews
        );
    }
}
