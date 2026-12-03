use super::*;
use crate::{
    file_paths::Location,
    ui::file_viewer::{Document, reader_tests::wait_for_read},
};

fn location(path: &Path) -> Location {
    Location {
        path: path.into(),
        line: None,
    }
}

fn frame(ctx: &egui::Context, reader: &mut Reader) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            ..Default::default()
        },
        |ui| reader.show(ui),
    );
    output.textures_delta.clear();
    output
}

fn urls(output: &egui::FullOutput) -> Vec<&str> {
    output
        .platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            egui::OutputCommand::OpenUrl(url) => Some(url.url.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn explicit_html_open_emits_one_encoded_browser_request_and_reload_history_do_not() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Karl's #1 100% å.HTML");
    std::fs::write(&path, "<h1>Report</h1>").unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.open(&ctx, location(&path));
    wait_for_read(&mut reader);
    let output = frame(&ctx, &mut reader);
    let opened = urls(&output);
    assert_eq!(opened.len(), 1);
    assert_eq!(
        url::Url::parse(opened[0]).unwrap().to_file_path().unwrap(),
        path
    );
    assert!(urls(&frame(&ctx, &mut reader)).is_empty());
    reader.reload(&ctx);
    wait_for_read(&mut reader);
    assert!(urls(&frame(&ctx, &mut reader)).is_empty());
    reader.open(&ctx, location(temp.path()));
    wait_for_read(&mut reader);
    reader.history_step(&ctx, false);
    wait_for_read(&mut reader);
    assert!(urls(&frame(&ctx, &mut reader)).is_empty());
}

#[test]
fn line_links_display_inert_source_and_browser_button_is_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("script.htm");
    let source = "<script>window.HTML_TEST = true;</script>\n<h1>Report</h1>";
    std::fs::write(&path, source).unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.open(
        &ctx,
        Location {
            path,
            line: Some(1),
        },
    );
    wait_for_read(&mut reader);
    let output = frame(&ctx, &mut reader);
    assert!(urls(&output).is_empty());
    let output = frame(&ctx, &mut reader);
    assert!(
        crate::ui::test_util::texts(&output)
            .iter()
            .any(|s| s == "<h1>Report</h1>")
    );
    // Inspect egui's command queue without ever passing it to the OS integration.
    let commands = crate::ui::test_util::click_label("Open in browser", |ui| {
        reader.show(ui);
        ui.ctx().output(|out| out.commands.clone())
    });
    assert!(matches!(
        commands.as_slice(),
        [egui::OutputCommand::OpenUrl(_)]
    ));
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
fn directories_missing_files_and_cancelled_reads_do_not_open_browser() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("folder.html");
    std::fs::create_dir(&directory).unwrap();
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.open(&ctx, location(&directory));
    wait_for_read(&mut reader);
    assert!(reader.document.as_ref().unwrap().directory.is_some());
    assert!(urls(&frame(&ctx, &mut reader)).is_empty());
    reader.open(&ctx, location(&temp.path().join("missing.html")));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while reader.pending.is_some() {
        reader.poll();
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(reader.error.is_some());
    assert!(urls(&frame(&ctx, &mut reader)).is_empty());
    let path = temp.path().join("cancel.html");
    std::fs::write(&path, "<h1>Cancel</h1>").unwrap();
    reader.open(&ctx, location(&path));
    reader.suspend();
    reader.reload(&ctx);
    wait_for_read(&mut reader);
    assert!(urls(&frame(&ctx, &mut reader)).is_empty());
}
