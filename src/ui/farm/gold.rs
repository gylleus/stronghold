//! Token spend is a hold object, using the same world coordinates and hover
//! transformation as the plain-terminal shelf. It never occupies a dwarf slot.
use super::{layout::Scene, sprites::Sprites, world};
use crate::spend::{Snapshot, today};
use crate::ui::token_spend::{compact, exact, token_kinds};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Ui, vec2};

/// Reserved beside the throne, outside every dwarf slot and the Ledger's room.
pub(super) const WIDTH: f32 = 36.0;
const RAIN_SECONDS: f64 = 1.8;

/// One bounded shower, driven by fresh output rather than repaint frequency.
#[derive(Default)]
pub(super) struct Rain {
    previous: Option<(String, u64, bool)>,
    started: Option<f64>,
    coins: usize,
}

impl Rain {
    pub(super) fn update(&mut self, date: &str, output: u64, now: f64, ready: bool) {
        if self
            .started
            .is_some_and(|start| now - start >= RAIN_SECONDS)
        {
            self.started = None;
        }
        let previous = self.previous.replace((date.into(), output, ready));
        let Some((old_date, old_output, was_ready)) = previous else {
            return;
        };
        // Loading history, returning to the hold, a new day, and reduced motion all
        // establish a baseline. None should look like freshly earned gold.
        if !ready || !was_ready || old_date != date || output < old_output {
            self.started = None;
        } else if output > old_output {
            self.started = Some(now);
            self.coins = (6 + (output - old_output).ilog10() as usize * 2).min(18);
        }
    }

    pub(super) fn animating(&self) -> bool {
        self.started.is_some()
    }

    pub(super) fn paint(&self, painter: &egui::Painter, scene: &Scene, output: u64, now: f64) {
        let Some(start) = self.started else { return };
        let px = scene.px;
        let base = area(scene).center_bottom() - vec2(0.0, px);
        let scale = pile_scale(output);
        for index in 0..self.coins {
            let age = (now - start) as f32 - index as f32 * 0.025;
            if !(0.0..1.3).contains(&age) {
                continue;
            }
            let spread = ((index * 7 % 19) as f32 / 18.0 - 0.5) * 14.0;
            let x = spread * scale;
            let landing = base + vec2(x, -14.0 * scale * (1.0 - spread.abs() / 10.0)) * px;
            let height = if age < 0.7 {
                // Accelerate down, then bounce once into the heap.
                28.0 * (1.0 - (age / 0.7).powi(2))
            } else {
                let bounce = ((age - 0.7) / 0.4).min(1.0);
                3.0 * 4.0 * bounce * (1.0 - bounce)
            };
            let fade = ((1.3 - age) / 0.2).min(1.0);
            let width = if ((age * 12.0 + index as f32) as usize).is_multiple_of(2) {
                1.8
            } else {
                0.8
            };
            let coin =
                Rect::from_center_size(landing - vec2(0.0, height * px), vec2(width, 2.2) * px);
            painter.rect_filled(
                coin,
                0.0,
                Color32::from_rgb(235, 167, 32).gamma_multiply(fade),
            );
            painter.rect_filled(
                Rect::from_min_size(coin.min, vec2(0.6, 1.4) * px),
                0.0,
                Color32::from_rgb(255, 235, 139).gamma_multiply(fade),
            );
        }
    }
}

fn pile_scale(output: u64) -> f32 {
    [0.0, 0.45, 0.65, 0.85, 1.0][tier(output)]
}

pub(super) fn alcove(scene: &Scene) -> Rect {
    Rect::from_min_size(
        scene.throne_hall.right_bottom() - vec2(0.0, 28.0) * scene.px,
        vec2(WIDTH, 28.0) * scene.px,
    )
}

pub(super) fn tier(output: u64) -> usize {
    match output {
        0 => 0,
        1..10_000 => 1,
        10_000..100_000 => 2,
        100_000..1_000_000 => 3,
        _ => 4,
    }
}

pub(super) fn area(scene: &Scene) -> Rect {
    let base = alcove(scene).center_bottom() + vec2(0.0, -4.0) * scene.px;
    Rect::from_min_max(
        base - vec2(11.0, 14.0) * scene.px,
        base + vec2(11.0, 1.0) * scene.px,
    )
}

pub(super) fn hit(scene: &Scene, p: Pos2) -> bool {
    let mut rect = area(scene);
    rect.min.y -= 6.0 * scene.px;
    rect.contains(p)
}

pub(super) fn paint(painter: &egui::Painter, sprites: &Sprites, scene: &Scene, spend: &Snapshot) {
    sprites.masonry(painter, alcove(scene));
    let date = today();
    let output = spend.days.get(&date).map_or(0, |d| d.tokens.output);
    let tiers = tier(output);
    let rect = area(scene);
    let px = scene.px;
    let base = rect.center_bottom() - vec2(0.0, px);
    painter.rect_filled(
        Rect::from_min_size(base - vec2(11.0, 0.0) * px, vec2(22.0, 1.0) * px),
        0.0,
        world::WOOD_DARK,
    );
    if tiers == 0 {
        painter.rect_filled(
            Rect::from_center_size(base - vec2(0.0, px), vec2(3.0, 2.0) * px),
            0.0,
            world::GOLD_DARK,
        );
    } else {
        let scale = pile_scale(output);
        let size = vec2(18.0, 14.0) * px * scale;
        sprites.world.borrow_mut().paint(
            painter,
            world::Prop::Treasure(0),
            Rect::from_min_size(base - vec2(size.x / 2.0, size.y), size),
            px * scale,
            0,
            1.0,
        );
    }
    let label = if spend.error.is_some() {
        "Spend !".into()
    } else if spend.scanning {
        format!("{} tok out…", compact(output))
    } else {
        format!("{} tok out", compact(output))
    };
    painter.text(
        rect.center_top(),
        Align2::CENTER_BOTTOM,
        label,
        FontId::proportional((3.2 * px).max(9.0)),
        Color32::from_rgb(255, 214, 83),
    );
}

pub(super) fn details(ui: &mut Ui, spend: &Snapshot) {
    ui.set_width(380.0);
    let date = today();
    ui.heading(format!("Today's gold · {date}"));
    let empty = crate::spend::Day::default();
    let day = spend.days.get(&date).unwrap_or(&empty);
    ui.label(format!(
        "{} output tokens · {} all tokens",
        compact(day.tokens.output),
        compact(day.tokens.total())
    ))
    .on_hover_text(exact(&day.tokens));
    token_kinds(ui, &day.tokens);
    if spend.scanning {
        ui.weak("Counting history…");
    }
    if let Some(error) = &spend.error {
        ui.colored_label(Color32::LIGHT_RED, error);
    }
    ui.weak("Click to explore daily usage, all-time totals and dwarves.");
}

#[cfg(test)]
mod tests {
    use super::Rain;

    #[test]
    fn rain_only_starts_for_a_fresh_increase_and_is_bounded() {
        let mut rain = Rain::default();
        rain.update("2026-10-23", 100, 0.0, true);
        assert!(!rain.animating());
        rain.update("2026-10-23", 100, 1.0, true);
        assert!(!rain.animating());
        rain.update("2026-10-23", 101, 2.0, true);
        assert!(rain.animating());
        assert_eq!(rain.coins, 6);
        rain.update("2026-10-23", 101, 4.0, true);
        assert!(!rain.animating());
        rain.update("2026-10-23", u64::MAX, 5.0, true);
        assert_eq!(rain.coins, 18);
    }

    #[test]
    fn backfill_reduced_motion_returning_and_new_days_do_not_rain() {
        let mut rain = Rain::default();
        rain.update("2026-10-23", 10, 0.0, false);
        rain.update("2026-10-23", 100, 1.0, false);
        rain.update("2026-10-23", 200, 2.0, true);
        assert!(!rain.animating());
        rain.update("2026-10-23", 201, 3.0, true);
        assert!(rain.animating());
        rain.update("2026-10-23", 202, 3.1, false);
        assert!(!rain.animating());
        rain.update("2026-10-23", 300, 3.2, true);
        assert!(!rain.animating());
        rain.update("2026-10-24", 400, 3.3, true);
        assert!(!rain.animating());
        rain.update("2026-10-24", 401, 3.4, true);
        assert!(rain.animating());
        rain.update("2026-10-24", 0, 3.5, true);
        assert!(!rain.animating());
    }

    #[test]
    fn pile_grows_at_documented_thresholds() {
        assert_eq!(
            [0, 1, 9_999, 10_000, 99_999, 100_000, 999_999, 1_000_000].map(super::tier),
            [0, 1, 1, 2, 2, 3, 3, 4]
        );
    }
}
