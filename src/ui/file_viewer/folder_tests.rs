use super::{tests::wait_for_read, *};
use crate::ui::test_util::{after_clicks, click_label, text_center};

#[test]
fn folder_links_browse_files_subfolders_and_history_inside_the_viewer() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("Reports with spaces");
    std::fs::create_dir_all(folder.join("Archive")).unwrap();
    let report = folder.join("Report #1:7.md");
    std::fs::write(&report, "# Read me").unwrap();
    let ctx = egui::Context::default();
    let mut viewer = FileViewer::default();
    let url = url::Url::from_directory_path(&folder).unwrap();
    viewer.open(&ctx, Location::resolve(url.as_str(), None).unwrap());
    wait_for_read(&mut viewer);
    assert!(viewer.document.as_ref().unwrap().directory.is_some());
    click_label("Report #1:7.md", |ui| {
        viewer.show(ui);
        assert!(ui.ctx().output(|o| o.commands.is_empty()));
    });
    wait_for_read(&mut viewer);
    assert_eq!(viewer.current.as_ref().unwrap().path, report);
    assert!(viewer.document.as_ref().unwrap().markdown.is_some());
    click_label("Back", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    assert!(viewer.document.as_ref().unwrap().directory.is_some());
    click_label("Forward", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    assert_eq!(viewer.current.as_ref().unwrap().path, report);
    click_label("Up", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    click_label("Archive", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    assert_eq!(
        viewer.current.as_ref().unwrap().path,
        folder.join("Archive")
    );
    let output = after_clicks(&[], |ui| viewer.show(ui));
    assert!(text_center(&output, "This folder is empty.").is_some());
    click_label("Back", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    click_label("Report #1:7.md", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    assert_eq!(
        viewer.history_index + 1,
        viewer.history.len(),
        "new navigation discards the forward branch"
    );
}

#[test]
fn hidden_toggle_filter_and_reload_update_folder_contents() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join(".hidden"), "private").unwrap();
    let mut viewer = FileViewer::default();
    viewer.open(
        &egui::Context::default(),
        Location {
            path: temp.path().into(),
            line: None,
        },
    );
    wait_for_read(&mut viewer);
    let output = after_clicks(&[], |ui| viewer.show(ui));
    assert!(text_center(&output, ".hidden").is_none());
    let output = after_clicks(&["Show hidden files"], |ui| viewer.show(ui));
    assert!(text_center(&output, ".hidden").is_some());
    std::fs::write(temp.path().join("new.md"), "new").unwrap();
    click_label("Reload", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    viewer.folder_filter = "NEW".into();
    let output = after_clicks(&[], |ui| viewer.show(ui));
    assert!(text_center(&output, "new.md").is_some());
    assert!(text_center(&output, ".hidden").is_none());
    assert_eq!(viewer.history.len(), 1, "reload is not a navigation");
}

#[test]
fn a_folder_read_cannot_replace_a_newer_file_navigation() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("report.md");
    std::fs::write(&file, "# Latest").unwrap();
    let ctx = egui::Context::default();
    let mut viewer = FileViewer::default();
    viewer.open(
        &ctx,
        Location {
            path: temp.path().into(),
            line: None,
        },
    );
    viewer.open(
        &ctx,
        Location {
            path: file,
            line: None,
        },
    );
    wait_for_read(&mut viewer);
    assert_eq!(viewer.document.as_ref().unwrap().text, "# Latest");
    assert!(viewer.document.as_ref().unwrap().directory.is_none());
}

#[cfg(unix)]
#[test]
fn linked_folders_open_but_broken_links_and_special_files_report_errors() {
    use std::os::unix::{fs::symlink, net::UnixListener};
    let temp = tempfile::tempdir().unwrap();
    symlink(temp.path(), temp.path().join("alias")).unwrap();
    assert!(
        Document::read(&temp.path().join("alias"))
            .unwrap()
            .directory
            .is_some()
    );
    symlink(temp.path().join("missing"), temp.path().join("broken")).unwrap();
    assert!(Document::read(&temp.path().join("broken")).is_err());
    let socket = temp.path().join("socket");
    let _listener = UnixListener::bind(&socket).unwrap();
    assert!(
        Document::read(&socket)
            .unwrap_err()
            .contains("Special files")
    );
}

#[test]
fn folder_columns_stay_aligned_across_different_name_lengths() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("Archive")).unwrap();
    std::fs::write(temp.path().join("a much longer report.md"), "hello").unwrap();
    let mut viewer = FileViewer::default();
    viewer.open(
        &egui::Context::default(),
        Location {
            path: temp.path().into(),
            line: None,
        },
    );
    wait_for_read(&mut viewer);
    let output = after_clicks(&[], |ui| viewer.show(ui));
    let kind = text_center(&output, "Kind").unwrap().x;
    let folder = text_center(&output, "Folder").unwrap().x;
    let file = text_center(&output, "File").unwrap().x;
    let size = text_center(&output, "Size").unwrap().x;
    assert!((folder - kind).abs() < 20.0);
    assert!((file - kind).abs() < 20.0);
    assert!(kind > text_center(&output, "Archive").unwrap().x + 100.0);
    assert!(size > kind + 60.0);
}
