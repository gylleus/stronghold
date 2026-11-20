//! Headless click helpers for UI tests.

use eframe::egui::{self, Event, PointerButton, Pos2, Rect, Ui};

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1200.0, 900.0));

/// Screen centre of the text `label` (its first row, so labels placed mid-line by a
/// wrapping layout land right) in a frame's shapes.
pub fn text_center(output: &egui::FullOutput, label: &str) -> Option<Pos2> {
    clipped_shapes(output)
        .into_iter()
        .find_map(|(_, shape)| row_center(shape, label))
}

/// Like [`text_center`], but only where `label` lies inside its clip rect: text a scroll area
/// has scrolled away is still in a frame's shapes, but can't be clicked.
pub fn visible_text_center(output: &egui::FullOutput, label: &str) -> Option<Pos2> {
    clipped_shapes(output)
        .into_iter()
        .find_map(|(clip, shape)| row_center(shape, label).filter(|at| clip.contains(*at)))
}

fn row_center(shape: &egui::Shape, label: &str) -> Option<Pos2> {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == label => {
            let row = t.galley.rows.first()?.rect_without_leading_space();
            Some(t.pos + row.center().to_vec2())
        }
        _ => None,
    }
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
    clipped_shapes(output).into_iter().map(|(_, s)| s).collect()
}

/// [`shapes`] with each one's clip rect.
fn clipped_shapes(output: &egui::FullOutput) -> Vec<(Rect, &egui::Shape)> {
    fn walk<'a>(clip: Rect, shape: &'a egui::Shape, out: &mut Vec<(Rect, &'a egui::Shape)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(clip, s, out)),
            shape => out.push((clip, shape)),
        }
    }
    let mut out = Vec::new();
    for c in &output.shapes {
        walk(c.clip_rect, &c.shape, &mut out);
    }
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

/// Like [`click_label`], but scrolls (the wheel over the screen) until `label` is drawn inside
/// its clip rect, then lets the scroll settle before clicking it. Panics when it never shows.
pub fn click_label_in_view<T>(label: &str, draw: impl FnMut(&mut Ui) -> T) -> T {
    let mut run = Runner::new(draw);
    (0..24)
        .find_map(|i| {
            let events = if i >= 2 { scroll_down() } else { vec![] };
            visible_text_center(&run.frame(events), label)
        })
        .unwrap_or_else(|| panic!("{label:?} never scrolled into view"));
    // Wheel scrolling animates; click where the label comes to rest.
    let at = (0..60)
        .map(|_| run.frame(vec![]))
        .last()
        .and_then(|output| visible_text_center(&output, label))
        .expect("still in view");
    run.click(at);
    run.out.expect("a click landed")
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
    draw: impl FnMut(&mut Ui) -> T,
    scroll: bool,
    settle: usize,
) -> (Option<T>, Option<egui::FullOutput>) {
    let mut run = Runner::new(draw);
    for label in labels {
        // Windows skip drawing in their first (sizing) frame, and an opening section animates.
        let at = (0..12)
            .find_map(|i| {
                let events = if scroll && i >= 3 {
                    scroll_down()
                } else {
                    vec![]
                };
                text_center(&run.frame(events), label)
            })
            .unwrap_or_else(|| panic!("{label:?} is not drawn"));
        run.click(at);
    }
    let clicked = run.out.take();
    let settled = (0..settle).map(|_| run.frame(vec![])).last();
    (clicked, settled)
}

/// Draws `draw` headlessly at 60 fps, keeping what it returned last.
struct Runner<T, F> {
    ctx: egui::Context,
    time: f64,
    draw: F,
    out: Option<T>,
}

impl<T, F: FnMut(&mut Ui) -> T> Runner<T, F> {
    fn new(draw: F) -> Self {
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
            draw,
            out: None,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(SCREEN),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let (draw, out) = (&mut self.draw, &mut self.out);
        let mut output = self.ctx.run_ui(input, |ui| *out = Some(draw(ui)));
        output.textures_delta.clear();
        output
    }

    /// Moves onto `at`, then presses and releases there.
    fn click(&mut self, at: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
    }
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
