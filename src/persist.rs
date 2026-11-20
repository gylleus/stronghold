//! UI state saved between launches: filters, panes, recent actions and farm rooms.
//! eframe saves the root window; pane-window geometry lives here.

use serde::{Deserialize, Serialize};

use crate::ui::dock::NotificationsDock;
use crate::ui::farm::rooms::RoomPlan;
use crate::ui::sidebar::ClanFilter;

/// Storage key of [`PersistedState`].
pub const STORAGE_KEY: &str = "stronghold_state";
/// Bumped when the saved format changes incompatibly; other versions are ignored on load.
pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedState {
    pub version: u32,
    /// Keeps resolved or temporarily absent gates from notifying again after restart.
    pub seen_gates: std::collections::BTreeSet<String>,
    /// ⌘J hid the King's chat shown when nothing is selected.
    pub chat_hidden: bool,
    /// Global disclosure state for status summaries in the conversation pane.
    pub summary_collapsed: bool,
    pub filter: ClanFilter,
    /// The command palette's recently run actions, newest first.
    pub recent_actions: Vec<String>,
    pub recent_files: Vec<crate::file_paths::Location>,
    /// The dock's pane arrangement, see [`crate::ui::dock::PaneLayout::encode`]; `None` for
    /// the default.
    pub panes: Option<String>,
    /// Native pane geometry and the layout each pane can return to.
    pub pane_windows: Vec<crate::ui::dock::PaneWindow>,
    /// The notifications panel: open or collapsed, its side and width.
    pub notifications_panel: NotificationsDock,
    /// Where the farm's rooms are dug, so they keep their places across launches.
    pub farm_rooms: RoomPlan,
    pub hold_3d: bool,
    pub hold_3d_camera: crate::ui::farm::three_d::camera::Camera,
    pub hold_3d_walk: crate::ui::farm::three_d::WalkState,
    pub spawn: SpawnMemory,
}

/// Only launch preferences and submitted prompts are saved, never a pending job.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnMemory {
    pub repo_id: Option<String>,
    pub worktree_id: Option<String>,
    pub mode: String,
    /// Absent until the user explicitly chooses an agent, so automatic defaults can change.
    pub agent: Option<String>,
    pub prompts: Vec<String>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            seen_gates: Default::default(),
            chat_hidden: false,
            summary_collapsed: false,
            filter: ClanFilter::default(),
            recent_actions: Vec::new(),
            recent_files: Vec::new(),
            panes: None,
            pane_windows: Vec::new(),
            notifications_panel: NotificationsDock::default(),
            farm_rooms: RoomPlan::default(),
            hold_3d: false,
            hold_3d_camera: Default::default(),
            hold_3d_walk: Default::default(),
            spawn: SpawnMemory::default(),
        }
    }
}

impl PersistedState {
    /// The saved state, or `None` if there is none or it is unreadable or from another version.
    pub fn load(storage: &dyn eframe::Storage) -> Option<Self> {
        let state: Self = eframe::get_value(storage, STORAGE_KEY)?;
        (state.version == FORMAT_VERSION).then_some(state)
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, self);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use super::*;
    use crate::model::{NodeKind, NodeState};

    #[derive(Default)]
    struct MemoryStorage(HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    fn sample() -> PersistedState {
        PersistedState {
            hold_3d: true,
            hold_3d_camera: crate::ui::farm::three_d::camera::Camera {
                yaw: 0.5,
                distance: 24.0,
                ..Default::default()
            },
            hold_3d_walk: Default::default(),
            version: FORMAT_VERSION,
            spawn: SpawnMemory {
                repo_id: Some("repo".into()),
                mode: "new_worktree".into(),
                agent: Some("codex".into()),
                prompts: vec!["Ship it".into()],
                ..Default::default()
            },
            seen_gates: BTreeSet::from(["gate_seen".into()]),
            chat_hidden: true,
            summary_collapsed: true,
            filter: ClanFilter {
                repos: BTreeSet::from(["stronghold".to_owned()]),
                states: BTreeSet::from([NodeState::NeedsInput, NodeState::Stalled]),
                kinds: BTreeSet::from([NodeKind::Worker]),
                show_loose: false,
                show_released: false,
                text: "hrw".into(),
            },
            recent_actions: vec!["fit_farm".into(), "open_chat".into()],
            recent_files: vec![crate::file_paths::Location {
                path: "/tmp/report.md".into(),
                line: Some(12),
            }],
            panes: crate::ui::dock::PaneLayout::default().encode(),
            pane_windows: Vec::new(),
            notifications_panel: NotificationsDock {
                open: false,
                side: crate::ui::dock::Side::Right,
                share: 0.3,
            },
            farm_rooms: {
                let mut plan = RoomPlan::default();
                plan.rooms = vec![crate::ui::farm::rooms::Room {
                    span: 3,
                    key: crate::ui::farm::layout::TunnelKey::Repo("stronghold".into()),
                    level: 1,
                    col: 2,
                    rows: 3,
                    empty_since_ms: Some(1_000),
                }];
                plan.landing = 2;
                plan.resting_collapsed = true;
                plan
            },
        }
    }

    #[test]
    fn summary_disclosure_survives_restart_and_leaves_details_expanded() {
        use crate::ui::test_util::{click_label, text_center};
        let mut snapshot = crate::model::ClanSnapshot::default();
        snapshot.add_king();
        let mut node = snapshot.nodes.remove(0);
        node.status_summary = Some(crate::status_summary::Summary {
            text: "Checking CI. Next: handoff.".into(),
            updated_at_ms: 1,
            source: "auto".into(),
        });
        node.mission = Some(crate::status_summary::mission::Mission {
            text: "Adds merchant settings.".into(),
            updated_at_ms: 1,
        });
        let mut storage = MemoryStorage::default();
        let mut state = PersistedState::default();
        assert!(!state.summary_collapsed);
        let caret = |c: char| c.to_string();
        for (toggle, collapsed) in [
            (caret(crate::ui::icons::CARET_DOWN), true),
            (caret(crate::ui::icons::CARET_RIGHT), false),
        ] {
            click_label(&toggle, |ui| {
                crate::status_summary::show_chat(ui, &node, 120_001, &mut state.summary_collapsed);
            });
            assert_eq!(state.summary_collapsed, collapsed);
            state.save(&mut storage);
            state = PersistedState::load(&storage).unwrap();
            assert_eq!(state.summary_collapsed, collapsed);
            let ctx = eframe::egui::Context::default();
            let mut output = ctx.run_ui(Default::default(), |ui| {
                crate::status_summary::show_chat(ui, &node, 120_001, &mut state.summary_collapsed);
            });
            output.textures_delta.clear();
            assert_eq!(
                text_center(&output, "Checking CI. Next: handoff.").is_none(),
                collapsed
            );
            assert!(text_center(&output, "updated 2 min ago · auto").is_some());
            let mission = text_center(&output, "Adds merchant settings.").unwrap();
            let status = text_center(&output, "Status").unwrap();
            assert!(mission.y < status.y);
            assert!(text_center(&output, "Mission · written 2m ago").is_some());
            assert!(text_center(&output, "↻").is_some());
            let mut output = ctx.run_ui(Default::default(), |ui| {
                crate::status_summary::show(ui, &node, 120_001);
            });
            output.textures_delta.clear();
            assert!(text_center(&output, "Checking CI. Next: handoff.").is_some());
            assert!(
                text_center(&output, "Adds merchant settings.").unwrap().y
                    < text_center(&output, "Checking CI. Next: handoff.")
                        .unwrap()
                        .y
            );
            assert!(text_center(&output, "↻").is_none());
        }
        storage
            .0
            .insert(STORAGE_KEY.into(), "(version:1,chat_hidden:false)".into());
        assert!(!PersistedState::load(&storage).unwrap().summary_collapsed);
    }

    #[test]
    fn round_trips_through_eframe_storage() {
        let mut storage = MemoryStorage::default();
        let state = sample();
        state.save(&mut storage);
        assert_eq!(PersistedState::load(&storage), Some(state));
    }

    #[test]
    fn popped_panes_roundtrip_with_geometry_and_return_layout() {
        use crate::ui::dock::{Pane, PaneLayout};
        let mut layout = PaneLayout::default();
        layout.open_envoy();
        layout.pop_out(Pane::Farm);
        layout.pop_out(Pane::Envoy);
        layout
            .window_mut(Pane::Envoy)
            .unwrap()
            .geometry
            .outer_position = Some(eframe::egui::pos2(-800.0, 120.0));
        let state = PersistedState {
            panes: layout.encode(),
            pane_windows: layout.windows().to_vec(),
            ..sample()
        };
        let mut storage = MemoryStorage::default();
        state.save(&mut storage);
        let restored = PersistedState::load(&storage).unwrap();
        assert_eq!(restored, state);
        let mut panes = PaneLayout::decode_with_windows(
            restored.panes.as_deref().unwrap(),
            restored.pane_windows,
        )
        .unwrap();
        panes.dock_back(Pane::Envoy);
        panes.dock_back(Pane::Farm);
        assert!(panes.windows().is_empty());
        assert!(panes.is_visible(Pane::Farm));
    }

    #[test]
    fn missing_or_garbage_state_loads_as_none() {
        let mut storage = MemoryStorage::default();
        assert_eq!(PersistedState::load(&storage), None);
        storage.set_string_for_test("not ron at all {");
        assert_eq!(PersistedState::load(&storage), None);
    }

    #[test]
    fn other_versions_are_ignored() {
        let mut storage = MemoryStorage::default();
        PersistedState {
            version: FORMAT_VERSION + 1,
            ..sample()
        }
        .save(&mut storage);
        assert_eq!(PersistedState::load(&storage), None);
    }

    #[test]
    fn missing_fields_take_defaults() {
        let mut storage = MemoryStorage::default();
        storage.set_string_for_test("(version: 1)");
        let state = PersistedState::load(&storage).unwrap();
        assert_eq!(state.panes, None);
        assert!(state.pane_windows.is_empty());
        assert!(!state.chat_hidden);
        assert!(!state.hold_3d);
        assert_eq!(state.hold_3d_camera, Default::default());
        assert!(!state.farm_rooms.resting_collapsed);
        assert_eq!(state.filter, ClanFilter::default());
        assert_eq!(state.notifications_panel, NotificationsDock::default());
        assert!(state.notifications_panel.open, "the panel starts open");
    }

    impl MemoryStorage {
        fn set_string_for_test(&mut self, value: &str) {
            self.0.insert(STORAGE_KEY.to_owned(), value.to_owned());
        }
    }
}
