//! Durable walking state. GPU resources, input focus and mouse capture stay ephemeral.
use super::{
    interior::{Climb, Plan},
    movement::Movement,
    parkour::Run,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WalkState {
    pub parkour: Run,
    pub(super) movement: Movement,
    pub(super) climb: Option<Climb>,
    pub(super) plan: Plan,
}

impl WalkState {
    pub fn sanitize(&mut self) -> bool {
        let relocate = self.parkour.sanitize();
        self.movement.sanitize();
        if self.climb.as_ref().is_some_and(|climb| !climb.valid()) {
            self.climb = None;
        }
        relocate
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        persist::PersistedState,
        ui::farm::{
            layout_tests::{scene, snapshot},
            three_d::{
                View,
                interior::{EYE_HEIGHT, Plan},
                parkour::platform,
                world::World,
            },
        },
    };
    use glam::Vec3;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Storage(HashMap<String, String>);
    impl eframe::Storage for Storage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn old_course_save_returns_to_new_start_and_retires_only_scramble_best() {
        use crate::ui::farm::three_d::parkour::Course;
        let mut view = View::default();
        view.enabled = false;
        view.camera.position = [54.0, 10.0, 8.0];
        view.walk.parkour = serde_json::from_str(
            r#"{"course":"Scramble","checkpoint":8,"reached":13,
                "started":true,"armed":true,"elapsed":34.0,"best":[55.0,61.0]}"#,
        )
        .unwrap();
        assert_eq!(view.walk.parkour.revision, 0);
        view.sanitize_walk();
        assert!(!view.enabled, "loading a save must not switch out of 2D");
        assert_eq!(view.camera.eye(), Course::Scramble.platform(0).eye());
        assert_eq!(view.camera.look_yaw, Course::Scramble.facing(0));
        assert_eq!(view.walk.parkour.best, [Some(55.0), None]);
        assert_eq!(view.walk.parkour.checkpoint, 0);
        assert_eq!(view.walk.parkour.elapsed, 0.0);
        let saved = view.walk.clone();
        view.sanitize_walk();
        assert_eq!(view.walk, saved, "migration runs only once");
    }

    #[test]
    fn completed_run_restores_at_start_with_result_until_next_departure() {
        use crate::ui::farm::three_d::parkour::Course;
        let mut view = View::default();
        view.start_course(Course::Scramble);
        for i in 1..=Course::Scramble.finish() {
            if let Some(at) = view
                .walk
                .parkour
                .step(Course::Scramble.platform(i).eye(), 1.0)
            {
                view.camera.position = at.into();
            }
        }
        let mut storage = Storage::default();
        PersistedState {
            hold_3d_camera: view.camera.clone(),
            hold_3d_walk: view.walk.clone(),
            ..Default::default()
        }
        .save(&mut storage);
        let saved = PersistedState::load(&storage).unwrap();
        let mut restored = View::default();
        restored.camera = saved.hold_3d_camera;
        restored.walk = saved.hold_3d_walk;
        restored.sanitize_walk();
        assert_eq!(restored.camera.eye(), Course::Scramble.platform(0).eye());
        assert_eq!(restored.walk, view.walk);
        restored.walk.parkour.step(restored.camera.eye(), 30.0);
        assert_eq!(restored.walk.parkour.elapsed, 96.0);
        assert!(restored.walk.parkour.finished);
    }

    #[test]
    fn view_round_trip_and_app_restart_resume_the_same_airborne_step() {
        let mut view = View::default();
        view.enabled = true;
        view.start_parkour();
        let world = World::inside(&scene(&snapshot()), &mut view.walk.plan, 0);
        let interior = world.interior.as_ref().unwrap();
        view.camera.position = platform(20).eye().into();
        view.camera.look_yaw = 0.74;
        view.camera.look_pitch = -0.31;
        view.walk.parkour.reached = 20;
        view.walk.parkour.checkpoint = 20;
        view.walk.parkour.elapsed = 42.7;
        view.walk.parkour.best = [Some(65.4), Some(72.1)];
        view.walk.parkour.started = true;
        let at = view
            .walk
            .movement
            .step(interior, view.camera.eye(), Vec3::X, true, true, 0.05);
        view.camera.position = at.into();
        let camera = view.camera.clone();
        let walk = view.walk.clone();
        view.enabled = false;
        // The 2D camera and room layout are independent of all walking state.
        let mut farm = crate::ui::farm::FarmView {
            three_d: view,
            ..Default::default()
        };
        farm.fit_to_screen();
        farm.three_d.enabled = true;
        assert_eq!(farm.three_d.camera, camera);
        assert_eq!(farm.three_d.walk, walk);
        let mut storage = Storage::default();
        // Save while 2D is selected, then reopen and select 3D.
        PersistedState {
            hold_3d: false,
            hold_3d_camera: camera.clone(),
            hold_3d_walk: walk.clone(),
            ..Default::default()
        }
        .save(&mut storage);
        let saved = PersistedState::load(&storage).unwrap();
        let mut restored = View::default();
        restored.enabled = true;
        restored.camera = saved.hold_3d_camera;
        restored.walk = saved.hold_3d_walk;
        restored.camera.sanitize();
        restored.walk.sanitize();
        assert_eq!(restored.camera, camera);
        assert_eq!(restored.walk, walk);
        let uninterrupted =
            farm.three_d
                .walk
                .movement
                .step(interior, at, Vec3::X, true, false, 1.0 / 60.0);
        let resumed = restored.walk.movement.step(
            interior,
            restored.camera.eye(),
            Vec3::X,
            true,
            false,
            1.0 / 60.0,
        );
        assert_eq!(uninterrupted, resumed);
        assert_eq!(restored.walk.parkour.elapsed, 42.7);
    }

    #[test]
    fn restart_mid_ladder_restores_travel_instead_of_rejecting_the_shaft_position() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        let mut climb = interior
            .climb(Vec3::new(1.0, EYE_HEIGHT, -0.6), false)
            .unwrap();
        let mut at = Vec3::ZERO;
        for _ in 0..12 {
            at = climb.step(0.05).0;
        }
        assert!(
            !interior.can_occupy(at),
            "the shaft deliberately requires a climb"
        );
        let mut view = View::default();
        view.camera.position = at.into();
        view.walk.climb = Some(climb.clone());
        let mut storage = Storage::default();
        PersistedState {
            hold_3d_camera: view.camera.clone(),
            hold_3d_walk: view.walk.clone(),
            ..Default::default()
        }
        .save(&mut storage);
        let saved = PersistedState::load(&storage).unwrap();
        assert_eq!(saved.hold_3d_camera.position, at.to_array());
        let mut walk = saved.hold_3d_walk;
        walk.sanitize();
        assert_eq!(walk.climb.as_mut().unwrap().step(0.05), climb.step(0.05));
    }
}
