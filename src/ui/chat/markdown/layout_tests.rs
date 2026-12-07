use super::*;

#[test]
fn wrapped_mixed_spans_do_not_overlap() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let messages = [
            "**bold** `end` after".to_owned(),
            "Read `docs/mcp.md` then inspect **the long wrapped response with several words** and [the linked documentation with many words](https://example.com/docs). The next sentence must remain readable.\n\nA second paragraph follows the wrapped text.".to_owned(),
            "first **bold**\nsecond `code`\nthird [link](https://example.com)\nlast".to_owned(),
            "first **bold**  \nsecond `code`  \nthird [link](https://example.com)  \nlast".to_owned(),
            format!("{} `short` {} **bold** `end` after", "text ".repeat(70), "words ".repeat(80)),
            format!("## {} `code` **bold**\n\nNext paragraph", "Heading ".repeat(20)),
            format!("{} `long-code-without-a-break-{}` {}", "words ".repeat(12), "1234567890".repeat(30), "text ".repeat(20)),
            "> quoted **bold words** `code` and [link](https://example.com)  \n> next line\n\n- item **bold**  \n  continuation\n- next".to_owned(),
            "| Header | Result |\n| --- | --- |\n| Body | a **very long** `cell` that needs [several lines](https://example.com) to fit |\n| End | done |".to_owned(),
        ];
    for message in &messages {
        for width in (180..=900).step_by(7) {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width as f32, 2000.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    markdown(ui, message, &|_| false);
                },
            );
            output.textures_delta.clear();
            assert_no_overlap(&output);
        }
    }
}

fn assert_no_overlap(output: &egui::FullOutput) {
    let mut rows = Vec::new();
    for shape in crate::ui::test_util::shapes(output) {
        if let Shape::Text(t) = shape {
            for row in &t.galley.rows {
                let rect = row
                    .rect_without_leading_space()
                    .translate(t.pos.to_vec2())
                    .shrink(1.0);
                for (other, label) in &rows {
                    assert!(
                        !rect.intersects(*other),
                        "{:?} {rect:?} overlaps {label:?} {other:?}",
                        t.galley.text()
                    );
                }
                rows.push((rect, t.galley.text()));
            }
        }
    }
}

#[test]
fn streaming_and_resizing_relayout_wrapped_messages_without_overlap() {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let mut list = crate::ui::message_list::MessageList::default();
    let message = "The King reads **the plan** `docs/mcp.md` before checking [the detailed linked report](https://example.com). Then **all changes** `src/ui/chat.rs` are reviewed. ".repeat(3);
    // Reuse the same context and virtual list: first grow the stream, then resize
    // in both directions while streaming continues (including incomplete markdown).
    for (frame, end) in (1..=message.len())
        .step_by(7)
        .chain([message.len()])
        .enumerate()
    {
        let width = match frame % 3 {
            0 => 900.0,
            1 => 390.0,
            _ => 240.0,
        };
        let messages = [
            "Previous **reply** `code`.",
            &message[..end],
            "Next **reply** `code`.",
        ];
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 2400.0))),
                time: Some(frame as f64),
                ..Default::default()
            },
            |ui| {
                list.show(ui, "stream", messages.len(), &|_, _| 20.0, &mut |ui, i| {
                    markdown(ui, messages[i], &|_| false);
                });
            },
        );
        output.textures_delta.clear();
        assert_no_overlap(&output);
        assert!(
            crate::ui::test_util::texts(&output)
                .iter()
                .any(|text| text == "Next "),
            "following message stays visible"
        );
    }
}
