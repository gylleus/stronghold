use super::*;
#[test]
fn report_screenshot_opens_as_an_image() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs/assets/tests/file-viewer/report-desktop.png");
    let document = Document::read(&path);
    let document = document.unwrap_or_else(|error| panic!("Screenshot rejected: {error}"));
    assert_eq!(document.image.unwrap().size, [1280, 920]);
}

fn encode_image(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let pixels = image::RgbImage::from_fn(width, height, |x, y| {
        let mut value = (x + y * width)
            .wrapping_mul(747796405)
            .wrapping_add(2891336453);
        value = ((value >> ((value >> 28) + 4)) ^ value).wrapping_mul(277803737);
        let bytes = ((value >> 22) ^ value).to_le_bytes();
        image::Rgb([bytes[0], bytes[1], bytes[2]])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    let pixels = image::DynamicImage::ImageRgb8(pixels);
    let pixels = if format == image::ImageFormat::Ico {
        image::DynamicImage::ImageRgba8(pixels.into_rgba8())
    } else {
        pixels
    };
    pixels.write_to(&mut out, format).unwrap();
    out.into_inner()
}

#[test]
fn common_raster_formats_are_detected_by_content_and_large_pngs_are_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("picture.data");
    for format in [
        image::ImageFormat::Png,
        image::ImageFormat::Jpeg,
        image::ImageFormat::Gif,
        image::ImageFormat::WebP,
        image::ImageFormat::Bmp,
        image::ImageFormat::Tiff,
        image::ImageFormat::Ico,
    ] {
        std::fs::write(&path, encode_image(format, 8, 6)).unwrap();
        let document = Document::read(&path).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert_eq!(document.image.unwrap().size, [8, 6]);
    }
    let bytes = encode_image(image::ImageFormat::Png, 600, 600);
    assert!(bytes.len() as u64 > MAX_BYTES);
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        Document::read(&path).unwrap().image.unwrap().size,
        [600, 600]
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(images::MAX_BYTES + 1)
        .unwrap();
    assert!(Document::read(&path).unwrap_err().contains("20 MiB"));
}

#[test]
fn invalid_and_oversized_images_fail_before_pixel_allocation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.png");
    std::fs::write(&path, b"\x89PNG\r\n\x1a\ninvalid").unwrap();
    assert!(
        Document::read(&path)
            .unwrap_err()
            .contains("Could not decode")
    );
    let mut bmp = vec![0; 54];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&54u32.to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&4096u32.to_le_bytes());
    bmp[22..26].copy_from_slice(&4096u32.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    // A valid header, but no pixel data: the pixel-count check must reject before decode.
    std::fs::write(&path, bmp).unwrap();
    assert!(
        Document::read(&path)
            .unwrap_err()
            .contains("too large to display")
    );
}

#[test]
fn image_preview_reloads_new_pixels_without_launching_an_external_application() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    std::fs::write(&path, encode_image(image::ImageFormat::Png, 8, 6)).unwrap();
    let mut viewer = Reader::default();
    viewer.open(
        &egui::Context::default(),
        Location {
            path: path.clone(),
            line: None,
        },
    );
    wait_for_read(&mut viewer);
    crate::ui::test_util::click_label("Actual size", |ui| {
        viewer.show(ui);
        assert!(ui.ctx().output(|o| o.commands.is_empty()));
    });
    assert!(viewer.place.image_actual_size);
    assert_eq!(viewer.texture.as_ref().unwrap().size(), [8, 6]);
    std::fs::write(&path, encode_image(image::ImageFormat::Png, 12, 9)).unwrap();
    crate::ui::test_util::click_label("Reload", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    let _ = crate::ui::test_util::after_clicks(&[], |ui| viewer.show(ui));
    assert_eq!(viewer.texture.as_ref().unwrap().size(), [12, 9]);
}

#[test]
fn bounded_reader_rejects_missing_large_binary_and_special_files() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Document::read(&dir.path().join("missing")).is_err());
    assert!(Document::read(dir.path()).unwrap().directory.is_some());
    let file = dir.path().join("large.md");
    std::fs::File::create(&file)
        .unwrap()
        .set_len(MAX_BYTES + 1)
        .unwrap();
    assert!(Document::read(&file).unwrap_err().contains("512 KiB"));
    std::fs::write(&file, b"hello\0world").unwrap();
    assert!(Document::read(&file).unwrap_err().contains("Binary"));
    std::fs::write(&file, b"\xff").unwrap();
    assert!(Document::read(&file).unwrap_err().contains("UTF-8"));
    std::fs::write(&file, "x\n".repeat(10_001)).unwrap();
    assert!(Document::read(&file).unwrap_err().contains("10,000"));
}
pub(super) fn wait_for_read(viewer: &mut Reader) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while viewer.pending.is_some() && std::time::Instant::now() < deadline {
        viewer.poll();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(viewer.pending.is_none(), "reader timed out");
    assert!(viewer.error.is_none(), "{:?}", viewer.error);
}

#[test]
fn source_line_jump_uses_the_drawn_row_height() {
    let mut viewer = Reader {
        current: Some(Location {
            path: "/tmp/source.rs".into(),
            line: Some(100),
        }),
        document: Some(Document::from_text(
            Path::new("/tmp/source.rs"),
            (1..=200).map(|i| format!("line_{i}\n")).collect(),
        )),
        place: navigation::Place {
            source: true,
            ..Default::default()
        },
        jump: true,
        ..Default::default()
    };
    let output = crate::ui::test_util::after_clicks(&[], |ui| viewer.show(ui));
    assert!(crate::ui::test_util::text_center(&output, "line_100").is_some());
    assert!(crate::ui::test_util::text_center(&output, "line_1").is_none());
}

#[test]
fn reload_reads_new_contents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.md");
    std::fs::write(&path, "# Before").unwrap();
    let mut viewer = Reader::default();
    viewer.open(
        &egui::Context::default(),
        Location {
            path: path.clone(),
            line: None,
        },
    );
    wait_for_read(&mut viewer);
    assert_eq!(viewer.document.as_ref().unwrap().text, "# Before");
    std::fs::write(&path, "# After").unwrap();
    crate::ui::test_util::click_label("Reload", |ui| viewer.show(ui));
    wait_for_read(&mut viewer);
    assert_eq!(viewer.document.as_ref().unwrap().text, "# After");
}

#[test]
fn html_is_source_text_and_deep_markdown_gets_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let html = dir.path().join("script.html");
    std::fs::write(&html, "<script>alert('hello')</script>").unwrap();
    let document = Document::read(&html).unwrap();
    assert!(document.markdown.is_none());
    assert!(document.text.contains("<script>"));
    let nested = dir.path().join("nested.md");
    std::fs::write(&nested, format!("{}hello", "> ".repeat(100))).unwrap();
    assert!(
        Document::read(&nested)
            .unwrap_err()
            .contains("nested too deeply")
    );
}

#[test]
fn markdown_smoke_and_local_navigation_never_launch_a_browser() {
    let mut viewer = Reader { document: Some(Document::from_text(Path::new("/tmp/report.md"), "# Report\n\n- Done\n\n| Part | State |\n| --- | --- |\n| Reader | Ready |\n\n```rust\nlet x = 3;\n```\n\n[Next](next.md:7)\n\n<script>alert(1)</script>".into())), ..Default::default() };
    let target = crate::ui::test_util::click_label("Next", |ui| {
        viewer.show(ui);
        take_request(ui.ctx())
    });
    assert_eq!(
        target,
        Some(Location {
            path: "/tmp/next.md".into(),
            line: Some(7)
        })
    );
}
