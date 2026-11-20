//! Click regions on native text galleys, preserving selection, style and line wrapping.
use eframe::egui::{self, Galley, Pos2, RichText, Ui};

pub fn text(ui: &mut Ui, text: &str, monospace: bool) {
    text_with_wrap(ui, text, monospace, true);
}

pub fn text_with_wrap(ui: &mut Ui, text: &str, monospace: bool, wrap: bool) {
    let rich = if monospace {
        RichText::new(text).monospace()
    } else {
        RichText::new(text)
    };
    label(ui, rich, wrap);
}

pub fn label(ui: &mut Ui, text: impl Into<egui::WidgetText>, wrap: bool) -> egui::Response {
    let galley = text.into().into_galley(
        ui,
        Some(if wrap {
            egui::TextWrapMode::Wrap
        } else {
            egui::TextWrapMode::Extend
        }),
        if wrap {
            ui.available_width()
        } else {
            f32::INFINITY
        },
        egui::TextStyle::Body,
    );
    let response = ui.add(egui::Label::new(galley.clone()).selectable(true));
    overlay(ui, &galley, response.rect.min, response.id);
    response
}

pub fn overlay(ui: &mut Ui, galley: &Galley, origin: Pos2, id: egui::Id) {
    let text = galley.text();
    for range in crate::file_paths::ranges(text) {
        let target = &text[range.clone()];
        let start = text[..range.start].chars().count();
        let end = start + target.chars().count();
        let mut offset = 0;
        for (row_index, row) in galley.rows.iter().enumerate() {
            let first = start.saturating_sub(offset);
            let last = end.saturating_sub(offset).min(row.glyphs.len());
            if first < last {
                let left = row.glyphs[first].pos.x;
                let glyph = &row.glyphs[last - 1];
                let rect = egui::Rect::from_min_max(
                    origin + row.pos.to_vec2() + egui::vec2(left, 0.0),
                    origin
                        + row.pos.to_vec2()
                        + egui::vec2(glyph.pos.x + glyph.advance_width, row.size.y),
                );
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom(),
                    egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
                );
                if ui
                    .interact(
                        rect,
                        id.with((range.start, row_index)),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("Open in Files: {target}"))
                    .clicked()
                    && let Some(location) = crate::file_paths::Location::resolve(target, None)
                {
                    super::file_viewer::request_open(ui.ctx(), location);
                }
            }
            offset += row.glyphs.len() + usize::from(row.ends_with_newline);
            if offset >= end {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clicking_wrapped_literal_text_opens_the_exact_file_without_platform_output() {
        let path = "/tmp/a/long/path/to/a/report.md:42";
        let target = crate::ui::test_util::click_label(path, |ui| {
            ui.set_width(140.0);
            text(ui, path, true);
            assert!(ui.ctx().output(|o| o.commands.is_empty()));
            super::super::file_viewer::take_request(ui.ctx())
        });
        assert_eq!(
            target.unwrap(),
            crate::file_paths::Location {
                path: "/tmp/a/long/path/to/a/report.md".into(),
                line: Some(42)
            }
        );
    }
}
