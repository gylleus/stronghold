use super::*;
use crate::ui::file_viewer::reader_tests::wait_for_read;

fn location(path: impl Into<std::path::PathBuf>) -> Location {
    Location {
        path: path.into(),
        line: None,
    }
}

#[test]
fn tabs_reuse_paths_preserve_place_and_release_inactive_images() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first.md");
    let second = temp.path().join("second.md");
    std::fs::write(&first, "# First").unwrap();
    std::fs::write(&second, "# Second").unwrap();
    let ctx = egui::Context::default();
    let mut viewer = FileViewer::default();
    viewer.open(&ctx, location(&first));
    wait_for_read(&mut viewer.tabs[0].reader);
    viewer.tabs[0].reader.place.scroll.y = 321.0;
    viewer.open(&ctx, location(&second));
    assert_eq!(viewer.tabs.len(), 2);
    assert!(viewer.tabs[0].reader.document.is_none());
    assert!(viewer.tabs[0].reader.watcher.is_none());
    wait_for_read(&mut viewer.tabs[1].reader);
    viewer.open(&ctx, location(&first));
    wait_for_read(&mut viewer.tabs[0].reader);
    assert_eq!(viewer.tabs.len(), 2);
    assert_eq!(viewer.active, 0);
    assert_eq!(viewer.tabs[0].reader.place.scroll.y, 321.0);
    viewer.close(&ctx, 1);
    assert_eq!(viewer.active, 0);
    viewer.close(&ctx, 0);
    assert_eq!(viewer.tabs.len(), 1);
    assert!(viewer.tabs[0].reader.current.is_none());
    let mut restored = FileViewer::default();
    restored.restore_recent(viewer.recent().to_vec());
    assert_eq!(restored.recent(), viewer.recent());
}

#[test]
fn folder_history_restores_filter_selection_and_scroll() {
    let temp = tempfile::tempdir().unwrap();
    let report = temp.path().join("report.md");
    std::fs::write(&report, "# Report").unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.open(&ctx, location(temp.path()));
    wait_for_read(&mut reader);
    reader.place.folder.filter = "report".into();
    reader.place.folder.selected = Some(report.clone());
    reader.place.folder.scroll = 234.0;
    reader.open(&ctx, location(&report));
    wait_for_read(&mut reader);
    reader.place.scroll.y = 456.0;
    reader.history_step(&ctx, false);
    wait_for_read(&mut reader);
    assert_eq!(reader.place.folder.filter, "report");
    assert_eq!(reader.place.folder.selected, Some(report));
    assert_eq!(reader.place.folder.scroll, 234.0);
    reader.history_step(&ctx, true);
    wait_for_read(&mut reader);
    assert_eq!(reader.place.scroll.y, 456.0);
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        modifiers,
        physical_key: None,
        pressed: true,
        repeat: false,
    }
}

#[test]
fn file_shortcuts_are_consumed_but_typing_and_hold_switches_are_preserved() {
    let cases = [
        (
            false,
            true,
            vec![
                key(egui::Key::OpenBracket, egui::Modifiers::COMMAND),
                key(egui::Key::ArrowDown, egui::Modifiers::NONE),
            ],
            vec![
                Command::History(false),
                Command::Browse(egui::Key::ArrowDown),
            ],
        ),
        (
            true,
            true,
            vec![
                key(egui::Key::ArrowDown, egui::Modifiers::NONE),
                key(egui::Key::Enter, egui::Modifiers::NONE),
            ],
            vec![],
        ),
        (
            false,
            false,
            vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
            vec![],
        ),
        (
            true,
            false,
            vec![key(egui::Key::T, egui::Modifiers::COMMAND)],
            vec![Command::New],
        ),
    ];
    for (typing, browsing, events, expected) in cases {
        let ctx = egui::Context::default();
        let hold = key(
            egui::Key::H,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        );
        let mut input = events.clone();
        input.push(hold.clone());
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: input,
                ..Default::default()
            },
            |ui| {
                assert_eq!(take_keys(ui.ctx(), typing, browsing), expected);
                assert!(ui.input(|i| i.events.contains(&hold)));
                if expected.is_empty() {
                    assert!(ui.input(|i| i.events.starts_with(&events)));
                }
            },
        );
        output.textures_delta.clear();
    }
}

#[test]
fn watcher_refreshes_atomic_replacements_and_folder_entries_without_resetting_place() {
    use std::time::{Duration, Instant};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("report.md");
    std::fs::write(&path, "# Before").unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.open(&ctx, location(&path));
    wait_for_read(&mut reader);
    assert!(reader.watch_error.is_none(), "{:?}", reader.watch_error);
    reader.place.scroll.y = 275.0;
    let replacement = temp.path().join("replacement");
    std::fs::write(&replacement, "# After").unwrap();
    std::fs::rename(replacement, &path).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        reader.tick(&ctx);
        if reader
            .document
            .as_ref()
            .is_some_and(|d| d.text == "# After")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "watcher did not reload: {:?}",
            reader.error
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(reader.place.scroll.y, 275.0);
    reader.up(&ctx);
    wait_for_read(&mut reader);
    reader.place.folder.filter = "new".into();
    std::fs::write(temp.path().join("new.md"), "new").unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        reader.tick(&ctx);
        if let Some(directory) = reader.document.as_ref().and_then(|d| d.directory.as_ref()) {
            let mut state = super::super::folders::FolderState {
                filter: "new".into(),
                ..Default::default()
            };
            directory.key(egui::Key::ArrowDown, &mut state);
            if state.selected == Some(temp.path().join("new.md")) {
                break;
            }
        }
        assert!(Instant::now() < deadline, "folder watcher did not refresh");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(reader.place.folder.filter, "new");
}

#[test]
fn keyboard_selection_breadcrumbs_and_image_zoom_have_bounded_behavior() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["a.md", "b.md"] {
        std::fs::write(temp.path().join(name), "x").unwrap();
    }
    let directory = super::super::folders::Directory::read(temp.path()).unwrap();
    let mut state = super::super::folders::FolderState::default();
    assert!(directory.key(egui::Key::ArrowDown, &mut state).is_none());
    assert_eq!(state.selected, Some(temp.path().join("a.md")));
    directory.key(egui::Key::ArrowDown, &mut state);
    directory.key(egui::Key::ArrowDown, &mut state);
    assert_eq!(
        directory.key(egui::Key::Enter, &mut state).unwrap().path,
        temp.path().join("b.md")
    );
    state.filter = "a".into();
    directory.key(egui::Key::ArrowDown, &mut state);
    assert_eq!(state.selected, Some(temp.path().join("a.md")));
    let crumbs = super::super::navigation::breadcrumbs(std::path::Path::new(
        "/Documents/My reports/report.md",
    ));
    assert_eq!(
        crumbs
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["/", "Documents", "My reports", "report.md"]
    );
    assert_eq!(crumbs[2].1, std::path::Path::new("/Documents/My reports"));
    let mut place = super::super::navigation::Place {
        fit_zoom: 0.4,
        ..Default::default()
    };
    place.zoom_image(1.25);
    assert_eq!(place.image_zoom, 0.5);
    assert!(place.image_actual_size);
    place.zoom_image(100.0);
    assert_eq!(place.image_zoom, 8.0);
    place.zoom_image(0.0001);
    assert_eq!(place.image_zoom, 0.1);
}

#[test]
fn tab_limit_does_not_discard_existing_documents() {
    let ctx = egui::Context::default();
    let mut viewer = FileViewer::default();
    for _ in 1..MAX_TABS {
        assert!(viewer.new_tab(&ctx));
    }
    assert!(!viewer.new_tab(&ctx));
    assert_eq!(viewer.tabs.len(), MAX_TABS);
    assert!(viewer.notice.as_ref().unwrap().contains("12 tabs"));
    viewer.close(&ctx, 0);
    assert!(viewer.new_tab(&ctx));
}

#[test]
fn sidebar_previews_a_sibling_and_tab_close_controls_work_headlessly() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first.md");
    let second = temp.path().join("second.md");
    std::fs::write(&first, "# First").unwrap();
    std::fs::write(&second, "# Second").unwrap();
    let ctx = egui::Context::default();
    let mut viewer = FileViewer::default();
    viewer.open(&ctx, location(&first));
    wait_for_read(&mut viewer.tabs[0].reader);
    viewer.tabs[0].reader.sidebar_open = true;
    let _ = crate::ui::test_util::after_clicks(&[], |ui| viewer.show(ui));
    wait_for_read(viewer.tabs[0].reader.sidebar.as_deref_mut().unwrap());
    crate::ui::test_util::click_label("second.md", |ui| viewer.show(ui));
    wait_for_read(&mut viewer.tabs[0].reader);
    assert_eq!(viewer.tabs[0].reader.current.as_ref().unwrap().path, second);
    assert_eq!(viewer.tabs.len(), 1);
    viewer.open(&ctx, location(&first));
    wait_for_read(&mut viewer.tabs[1].reader);
    assert_eq!(viewer.tabs.len(), 2);
    crate::ui::test_util::click_label("×", |ui| viewer.show(ui));
    assert_eq!(viewer.tabs.len(), 1);
    assert_eq!(viewer.tabs[0].reader.current.as_ref().unwrap().path, first);
}

#[test]
fn tab_shortcuts_cycle_and_close_tabs_without_closing_the_window() {
    let ctx = egui::Context::default();
    let mut viewer = FileViewer::default();
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: vec![key(egui::Key::T, egui::Modifiers::COMMAND)],
            ..Default::default()
        },
        |ui| viewer.keyboard(ui.ctx()),
    );
    output.textures_delta.clear();
    assert_eq!(viewer.tabs.len(), 2);
    assert!(viewer.tabs[1].reader.focus_path);
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: vec![key(egui::Key::Tab, egui::Modifiers::CTRL)],
            ..Default::default()
        },
        |ui| viewer.keyboard(ui.ctx()),
    );
    output.textures_delta.clear();
    assert_eq!(viewer.active, 0);
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: vec![key(egui::Key::W, egui::Modifiers::COMMAND)],
            ..Default::default()
        },
        |ui| viewer.keyboard(ui.ctx()),
    );
    output.textures_delta.clear();
    assert_eq!(viewer.tabs.len(), 1);
    assert!(
        output
            .viewport_output
            .values()
            .all(|v| !v.commands.contains(&egui::ViewportCommand::Close))
    );
}

#[test]
fn rendered_source_position_survives_navigation() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.txt");
    std::fs::write(
        &source,
        (1..=500).map(|i| format!("line_{i}\n")).collect::<String>(),
    )
    .unwrap();
    let other = temp.path().join("other.md");
    std::fs::write(&other, "# Other").unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.open(&ctx, location(&source));
    wait_for_read(&mut reader);
    reader.place.scroll.y = 1300.0;
    let before = crate::ui::test_util::after_clicks(&[], |ui| reader.show(ui));
    let visible = (1..=500)
        .filter(|i| crate::ui::test_util::text_center(&before, &format!("line_{i}")).is_some())
        .collect::<Vec<_>>();
    assert!(!visible.is_empty());
    assert!(!visible.contains(&1));
    reader.open(&ctx, location(&other));
    wait_for_read(&mut reader);
    reader.history_step(&ctx, false);
    wait_for_read(&mut reader);
    let after = crate::ui::test_util::after_clicks(&[], |ui| reader.show(ui));
    let restored = (1..=500)
        .filter(|i| crate::ui::test_util::text_center(&after, &format!("line_{i}")).is_some())
        .collect::<Vec<_>>();
    assert_eq!(visible, restored);
}

#[test]
fn external_html_requests_do_not_switch_views_or_activate_an_existing_source_tab() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("report.html");
    std::fs::write(&path, "<h1>Report</h1>").unwrap();
    let ctx = egui::Context::default();
    let mut viewer = FileViewer::default();
    let launches = viewer.incoming.record();
    super::super::request_open(&ctx, location(&path));
    assert!(!viewer.open_requested(&ctx));
    viewer.incoming.wait();
    assert_eq!(launches.try_recv().unwrap().to_file_path().unwrap(), path);
    assert!(viewer.tabs[0].reader.current.is_none());
    assert!(viewer.recent.is_empty());

    let source = Location {
        path: path.clone(),
        line: Some(1),
    };
    super::super::request_open(&ctx, source.clone());
    assert!(viewer.open_requested(&ctx));
    wait_for_read(&mut viewer.tabs[0].reader);
    assert_eq!(viewer.tabs[0].reader.current, Some(source));
    viewer.open(&ctx, location(temp.path()));
    wait_for_read(&mut viewer.tabs[1].reader);
    let recent = viewer.recent.clone();
    viewer.requested = Some(location(&path));
    assert!(!viewer.open_requested(&ctx));
    viewer.incoming.wait();
    assert_eq!(launches.try_recv().unwrap().to_file_path().unwrap(), path);
    assert!(launches.try_recv().is_err());
    assert_eq!(viewer.active, 1);
    assert_eq!(viewer.recent, recent);
    assert_eq!(viewer.tabs.len(), 2);

    let launches = viewer.browser.record();
    viewer.tabs[1].reader.new_tab = Some(location(&path));
    crate::ui::test_util::after_clicks(&[], |ui| viewer.show(ui));
    viewer.browser.wait();
    assert_eq!(launches.try_recv().unwrap().to_file_path().unwrap(), path);
    assert_eq!(viewer.active, 1);
    assert_eq!(viewer.tabs.len(), 2);
    assert_eq!(viewer.recent, recent);
}

#[test]
fn browser_and_missing_file_errors_are_visible_outside_files() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("report.xhtml");
    for reason in ["Could not read", "Test browser unavailable"] {
        let mut viewer = FileViewer {
            requested: Some(location(&path)),
            ..Default::default()
        };
        assert!(!viewer.open_requested(&egui::Context::default()));
        viewer.incoming.wait();
        let output = crate::ui::test_util::after_clicks(&[], |ui| {
            assert!(!viewer.open_requested(ui.ctx()));
        });
        assert!(
            crate::ui::test_util::texts(&output)
                .iter()
                .any(|s| s.contains(reason))
        );
        assert!(viewer.tabs[0].reader.current.is_none());
        std::fs::write(&path, "<html/>").unwrap();
    }
}
