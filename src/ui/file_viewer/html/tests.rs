use super::*;
use crate::ui::{
    file_viewer::{Reader, reader_tests::wait_for_read},
    test_util::{after_clicks, click_label, text_center, texts},
};
use std::time::{Duration, Instant};

fn location(path: &Path) -> Location {
    Location {
        path: path.into(),
        line: None,
    }
}

impl Browser {
    pub(in crate::ui::file_viewer) fn record(&mut self) -> mpsc::Receiver<url::Url> {
        let (tx, rx) = mpsc::channel();
        self.launches = Some(tx);
        rx
    }

    pub(in crate::ui::file_viewer) fn wait(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.pending.is_some() {
            assert!(self.poll().is_none(), "unexpected folder navigation");
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[test]
fn folder_sidebar_and_path_box_leave_navigation_intact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Karl's #1 100% å.HTML");
    std::fs::write(&path, "<h1>Report</h1>").unwrap();
    let other = dir.path().join("other.md");
    std::fs::write(&other, "# Other").unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.open(&ctx, location(dir.path()));
    reader.open(&ctx, location(&other));
    reader.history_step(&ctx, false);
    wait_for_read(&mut reader);
    let history = reader.history.clone();
    let launches = reader.browser.record();
    click_label("Karl's #1 100% å.HTML", |ui| reader.show(ui));
    reader.browser.wait();
    assert_eq!(launches.try_recv().unwrap().to_file_path().unwrap(), path);
    assert_eq!(reader.current, Some(location(dir.path())));
    assert_eq!(reader.history, history);
    assert_eq!(reader.history_index, 0);
    assert!(reader.document.as_ref().unwrap().directory.is_some());

    reader.history_step(&ctx, true);
    wait_for_read(&mut reader);
    let launches = reader.browser.record();
    reader.sidebar_open = true;
    after_clicks(&[], |ui| reader.show(ui));
    wait_for_read(reader.sidebar.as_mut().unwrap());
    click_label("Karl's #1 100% å.HTML", |ui| reader.show(ui));
    reader.browser.wait();
    assert_eq!(launches.try_recv().unwrap().to_file_path().unwrap(), path);
    reader.input = path.display().to_string();
    click_label("Open", |ui| reader.show(ui));
    reader.browser.wait();
    assert_eq!(launches.try_recv().unwrap().to_file_path().unwrap(), path);
    assert!(launches.try_recv().is_err());
    assert_eq!(reader.input, other.display().to_string());
    assert_eq!(reader.current, Some(location(&other)));
    assert_eq!(reader.history, history);
    assert!(reader.document.as_ref().unwrap().markdown.is_some());
}

#[test]
fn line_links_jump_to_inert_source_and_the_button_revalidates_the_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("script.htm");
    let source = (1..=200)
        .map(|i| format!("<script>line_{i}</script>\n"))
        .collect::<String>();
    std::fs::write(&path, source).unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    let target = Location::resolve(&format!("{}:42", path.display()), None).unwrap();
    reader.open(&ctx, target.clone());
    wait_for_read(&mut reader);
    let output = after_clicks(&[], |ui| reader.show(ui));
    assert!(text_center(&output, "<script>line_42</script>").is_some());
    assert!(text_center(&output, "<script>line_1</script>").is_none());
    assert!(text_center(&output, "Overview").is_none());
    let launches = reader.browser.record();
    click_label("Open in browser", |ui| reader.show(ui));
    reader.browser.wait();
    assert_eq!(launches.try_recv().unwrap().to_file_path().unwrap(), path);
    assert_eq!(reader.current, Some(target));
    std::fs::remove_file(&path).unwrap();
    click_label("Open in browser", |ui| reader.show(ui));
    reader.browser.wait();
    assert!(launches.try_recv().is_err());
    let output = after_clicks(&[], |ui| reader.show(ui));
    assert!(
        texts(&output)
            .iter()
            .any(|s| s.contains("Could not open") && s.contains("script.htm"))
    );
}

#[test]
fn restored_html_without_a_line_and_history_always_show_source() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("legacy.html");
    std::fs::write(&path, "<h1>Report</h1>").unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.navigate(&ctx, location(&path));
    reader.open(&ctx, location(temp.path()));
    reader.history_step(&ctx, false);
    let assert_source = |reader: &mut Reader| {
        wait_for_read(reader);
        let output = after_clicks(&[], |ui| reader.show(ui));
        assert!(text_center(&output, "<h1>Report</h1>").is_some());
        assert!(text_center(&output, "HTML document").is_none());
        assert!(reader.browser.pending.is_none() && reader.browser.error.is_none());
    };
    assert_source(&mut reader);
    reader.reload(&ctx);
    assert_source(&mut reader);
    reader.suspend();
    reader.reload(&ctx);
    assert_source(&mut reader);
    reader.history_step(&ctx, true);
    wait_for_read(&mut reader);
    assert!(reader.document.as_ref().unwrap().directory.is_some());
}

#[test]
fn large_and_non_utf8_html_keep_browser_access_with_bounded_source_errors() {
    let temp = tempfile::tempdir().unwrap();
    for (name, bytes, error) in [
        ("large.html", vec![b'x'; MAX_BYTES as usize + 1], "512 KiB"),
        ("encoded.XHTML", vec![0xff], "UTF-8"),
        ("lines.htm", "x\n".repeat(10_001).into_bytes(), "10,000"),
    ] {
        let path = temp.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let doc = Document::read(&path).unwrap();
        assert!(doc.html);
        assert!(doc.text.is_empty());
        assert!(doc.source_error.unwrap().contains(error));
    }
}

#[test]
fn html_named_folder_is_browsed_and_special_files_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("folder.html");
    std::fs::create_dir(&directory).unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    let launches = reader.browser.record();
    reader.open(&ctx, location(&directory));
    let deadline = Instant::now() + Duration::from_secs(3);
    while reader.current.is_none() {
        reader.tick(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    wait_for_read(&mut reader);
    assert!(reader.document.as_ref().unwrap().directory.is_some());
    assert!(launches.try_recv().is_err());
    #[cfg(unix)]
    {
        let path = temp.path().join("device.html");
        std::os::unix::fs::symlink("/dev/null", &path).unwrap();
        let launches = reader.browser.record();
        reader.open(&ctx, location(&path));
        reader.browser.wait();
        assert!(reader.browser.error.is_some());
        assert!(launches.try_recv().is_err());
        assert_eq!(reader.current, Some(location(&directory)));
    }
}
