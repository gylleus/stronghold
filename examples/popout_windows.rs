//! Writes isolated UI state for native pop-out checks; run the normal app with the same data dir.

use std::collections::HashMap;

use eframe::egui;
use stronghold::{
    persist::{PersistedState, STORAGE_KEY},
    ui::dock::{Pane, PaneLayout},
};

fn main() {
    let dir = std::env::var_os("STRONGHOLD_DATA_DIR").expect("set a scratch STRONGHOLD_DATA_DIR");
    let path = std::path::PathBuf::from(dir).join("app.ron");
    let mode = std::env::args().nth(1).unwrap_or_else(|| "docked".into());
    assert!(["docked", "popped", "retina", "offscreen", "hold"].contains(&mode.as_str()));
    let mut storage: HashMap<String, String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| ron::from_str(&text).ok())
        .unwrap_or_default();
    let mut state = PersistedState::default();
    let mut panes = PaneLayout::default();
    panes.sync_notifications();
    panes.open_envoy();
    if mode != "docked" {
        for (pane, position, size) in [
            (
                Pane::Notifications,
                egui::pos2(20.0, 120.0),
                egui::vec2(360.0, 640.0),
            ),
            (
                Pane::Envoy,
                egui::pos2(2000.0, 120.0),
                egui::vec2(500.0, 640.0),
            ),
        ] {
            panes.pop_out(pane);
            let window = panes.window_mut(pane).unwrap();
            window.geometry.outer_position = Some(position);
            window.geometry.inner_size = size;
        }
        if mode == "retina" {
            panes
                .window_mut(Pane::Envoy)
                .unwrap()
                .geometry
                .outer_position = Some(egui::pos2(900.0, 1520.0));
        }
        if mode == "offscreen" {
            panes
                .window_mut(Pane::Envoy)
                .unwrap()
                .geometry
                .outer_position = Some(egui::pos2(10000.0, -10000.0));
        }
        if mode == "hold" {
            panes.pop_out(Pane::Farm);
            let window = panes.window_mut(Pane::Farm).unwrap();
            window.geometry.outer_position = Some(egui::pos2(450.0, 300.0));
            window.geometry.inner_size = egui::vec2(800.0, 700.0);
            state.hold_3d = true;
        }
    }
    state.panes = panes.encode();
    state.pane_windows = panes.windows().to_vec();
    state.chat_hidden = true;
    state.filter.repos.insert("myrstack".into());
    storage.insert(STORAGE_KEY.into(), ron::to_string(&state).unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        ron::ser::to_string_pretty(&storage, Default::default()).unwrap(),
    )
    .unwrap();
    println!("{}: {mode}", path.display());
}
