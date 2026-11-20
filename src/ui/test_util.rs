//! Headless click helpers for UI tests.

use eframe::egui::{self, Event, PointerButton, Pos2, Rect, Ui};

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1200.0, 900.0));

/// Screen centre of the text `label` (its first row, so labels placed mid-line by a
/// wrapping layout land right) in a frame's shapes.
pub fn text_center(output: &egui::FullOutput, label: &str) -> Option<Pos2> {
    shapes(output).into_iter().find_map(|shape| match shape {
        egui::Shape::Text(t) if t.galley.text() == label => {
            let row = t.galley.rows.first()?.rect_without_leading_space();
            Some(t.pos + row.center().to_vec2())
        }
        _ => None,
    })
}

/// Every text drawn in a frame.
pub fn texts(output: &egui::FullOutput) -> Vec<String> {
    shapes(output)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

/// Every shape drawn in a frame, nested `Shape::Vec`s flattened.
pub fn shapes(output: &egui::FullOutput) -> Vec<&egui::Shape> {
    fn walk<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            shape => out.push(shape),
        }
    }
    let mut out = Vec::new();
    output.shapes.iter().for_each(|c| walk(&c.shape, &mut out));
    out
}

/// Draws `draw` in a fresh context, clicks the text `label` and returns what `draw` returned
/// in the frame the click landed. Panics when `label` is not drawn.
pub fn click_label<T>(label: &str, draw: impl FnMut(&mut Ui) -> T) -> T {
    click_labels(&[label], draw)
}

pub fn click_label_scrolling<T>(label: &str, draw: impl FnMut(&mut Ui) -> T) -> T {
    click_with_scroll(&[label], draw, true, 0)
        .0
        .expect("a click landed")
}

/// Clicks each of `labels` in turn in one context, so an opened section stays open.
pub fn click_labels<T>(labels: &[&str], draw: impl FnMut(&mut Ui) -> T) -> T {
    click_with_scroll(labels, draw, false, 0)
        .0
        .expect("a click landed")
}

/// The frame drawn once animations settle after clicking each of `labels`; none just draws.
pub fn after_clicks(labels: &[&str], draw: impl FnMut(&mut Ui)) -> egui::FullOutput {
    click_with_scroll(labels, draw, false, 10)
        .1
        .expect("frames ran")
}

/// What `draw` returned when the last click landed, and the last of `settle` frames after it.
fn click_with_scroll<T>(
    labels: &[&str],
    mut draw: impl FnMut(&mut Ui) -> T,
    scroll: bool,
    settle: usize,
) -> (Option<T>, Option<egui::FullOutput>) {
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |events: Vec<Event>, out: &mut Option<T>| {
        time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(SCREEN),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| *out = Some(draw(ui)));
        output.textures_delta.clear();
        output
    };
    let mut out = None;
    for label in labels {
        // Windows skip drawing in their first (sizing) frame, and an opening section animates.
        let at = (0..12)
            .find_map(|i| {
                let events = if scroll && i >= 3 {
                    scroll_down()
                } else {
                    vec![]
                };
                text_center(&frame(events, &mut out), label)
            })
            .unwrap_or_else(|| panic!("{label:?} is not drawn"));
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(at)], &mut out);
        frame(vec![button(true)], &mut out);
        frame(vec![button(false)], &mut out);
    }
    let clicked = out.take();
    let settled = (0..settle).map(|_| frame(vec![], &mut out)).last();
    (clicked, settled)
}

pub fn scroll_down() -> Vec<Event> {
    vec![
        Event::PointerMoved(Pos2::new(500.0, 400.0)),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            delta: egui::vec2(0.0, -180.0),
            modifiers: egui::Modifiers::NONE,
        },
    ]
}
