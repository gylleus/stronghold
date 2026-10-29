//! Token spend is a hold object, using the same world coordinates and hover
//! transformation as the plain-terminal shelf. It never occupies a dwarf slot.
use super::{layout::Scene, sprites::Sprites, world};
use crate::spend::{Snapshot, today};
use crate::ui::token_spend::{compact, exact, token_kinds};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Ui, vec2};

/// Reserved beside the throne, outside every dwarf slot and the Ledger's room.
pub(super) const WIDTH: f32 = 36.0;
const TOKENS_PER_POUR_SECOND: f64 = 1_000.0;
const MIN_POUR_SECONDS: f64 = 0.4;
const MAX_POUR_SECONDS: f64 = 12.0;
const COIN_INTERVAL: f64 = 0.08;
const COIN_LIFETIME: f64 = 1.3;
const COUNT_SECONDS: f64 = 1.0;

/// Presentation only: snapshots and the treasury always retain the exact total.
#[derive(Default)]
pub(super) struct Counter {
    previous: Option<(String, u64, bool)>,
    from: f64,
    started: Option<f64>,
}

impl Counter {
    fn value(&self, now: f64) -> f64 {
        let target = self.previous.as_ref().map_or(0, |(_, total, _)| *total) as f64;
        let Some(start) = self.started else {
            return target;
        };
        let progress = ((now - start) / COUNT_SECONDS).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - progress).powi(3);
        self.from + (target - self.from) * eased
    }

    pub(super) fn update(&mut self, date: &str, output: u64, now: f64, ready: bool) -> u64 {
        let shown = self.value(now);
        if self
            .started
            .is_some_and(|start| now - start >= COUNT_SECONDS)
        {
            self.started = None;
        }
        if let Some((old_date, old_output, was_ready)) = &self.previous {
            if !ready || !was_ready || old_date != date || output < *old_output {
                self.started = None;
            } else if output > *old_output {
                // Retarget from the current position, including mid-animation updates.
                self.from = shown;
                self.started = Some(now);
            }
        }
        self.previous = Some((date.into(), output, ready));
        if self.animating() {
            (self.value(now).round() as u64).min(output)
        } else {
            output
        }
    }

    pub(super) fn animating(&self) -> bool {
        self.started.is_some()
    }
}

/// Fresh output fills a bounded reservoir of pouring time. Refills leave coins
/// already in flight alone; after the reservoir empties, they finish landing.
#[derive(Default)]
pub(super) struct Rain {
    previous: Option<(String, u64, bool)>,
    pour: Option<Pour>,
    coins: Vec<Coin>,
    phase: usize,
}

struct Pour {
    until: f64,
    next_coin: f64,
}

struct Coin {
    born: f64,
    phase: usize,
}

impl Rain {
    pub(super) fn update(&mut self, date: &str, output: u64, now: f64, ready: bool) {
        let previous = self.previous.replace((date.into(), output, ready));
        let Some((old_date, old_output, was_ready)) = previous else {
            return;
        };
        // Loading history, returning to the hold, a new day, and reduced motion all
        // establish a baseline. None should look like freshly earned gold.
        if !ready || !was_ready || old_date != date || output < old_output {
            self.pour = None;
            self.coins.clear();
            return;
        }
        self.advance(now);
        if output > old_output {
            let pour = self.pour.get_or_insert(Pour {
                until: now,
                next_coin: now,
            });
            let added = (output - old_output) as f64 / TOKENS_PER_POUR_SECOND;
            pour.until =
                (pour.until.max(now) + added).clamp(now + MIN_POUR_SECONDS, now + MAX_POUR_SECONDS);
            self.advance(now);
        }
    }

    fn advance(&mut self, now: f64) {
        self.coins.retain(|coin| now - coin.born < COIN_LIFETIME);
        let Some(pour) = &mut self.pour else { return };
        // Skip expired births after a slow frame rather than creating a backlog.
        let skipped = ((now - COIN_LIFETIME - pour.next_coin) / COIN_INTERVAL)
            .ceil()
            .max(0.0);
        pour.next_coin += skipped * COIN_INTERVAL;
        self.phase = (self.phase + skipped as usize % 19) % 19;
        while pour.next_coin <= now && pour.next_coin < pour.until {
            self.coins.push(Coin {
                born: pour.next_coin,
                phase: self.phase,
            });
            self.phase = (self.phase + 1) % 19;
            pour.next_coin += COIN_INTERVAL;
        }
        if now >= pour.until {
            self.pour = None;
        }
    }

    pub(super) fn animating(&self) -> bool {
        self.pour.is_some() || !self.coins.is_empty()
    }

    pub(super) fn paint(&self, painter: &egui::Painter, scene: &Scene, output: u64, now: f64) {
        let px = scene.court_cell() / super::layout::CELL;
        let base = area(scene).center_bottom() - vec2(0.0, px);
        let scale = pile_scale(output);
        for coin in &self.coins {
            let age = (now - coin.born) as f32;
            if !(0.0..COIN_LIFETIME as f32).contains(&age) {
                continue;
            }
            let index = coin.phase;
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
            let fade = ((COIN_LIFETIME as f32 - age) / 0.2).min(1.0);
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
        scene.throne_hall.right_bottom()
            - vec2(0.0, 34.0) * (scene.court_cell() / super::layout::CELL),
        vec2(WIDTH, 34.0) * (scene.court_cell() / super::layout::CELL),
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
    let base = alcove(scene).center_bottom()
        + vec2(0.0, -4.0) * (scene.court_cell() / super::layout::CELL);
    Rect::from_min_max(
        base - vec2(11.0, 14.0) * (scene.court_cell() / super::layout::CELL),
        base + vec2(11.0, 1.0) * (scene.court_cell() / super::layout::CELL),
    )
}

pub(super) fn hit(scene: &Scene, p: Pos2) -> bool {
    alcove(scene).contains(p)
}

pub(super) fn paint(painter: &egui::Painter, sprites: &Sprites, scene: &Scene, output: u64) {
    let tiers = tier(output);
    let rect = area(scene);
    let px = scene.court_cell() / super::layout::CELL;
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
}

/// Draw last so a continuous pour cannot obscure the total or its error indicator.
pub(super) fn headline(painter: &egui::Painter, scene: &Scene, spend: &Snapshot, shown: u64) {
    let px = scene.court_cell() / super::layout::CELL;
    let label = if spend.error.is_some() {
        "Spend !".into()
    } else {
        compact(shown)
    };
    let color =
        Color32::from_rgb(255, 214, 83).gamma_multiply(if spend.scanning { 0.7 } else { 1.0 });
    let bounds = Rect::from_min_max(
        alcove(scene).min + vec2(px, px),
        egui::pos2(alcove(scene).right() - px, area(scene).top()),
    );
    let size = (5.6 * px).max(15.75);
    let mut galley = painter.layout_no_wrap(label.clone(), FontId::proportional(size), color);
    let fit = (bounds.width() / galley.size().x)
        .min(bounds.height() / galley.size().y)
        .min(1.0);
    if fit < 1.0 {
        galley = painter.layout_no_wrap(label, FontId::proportional(size * fit), color);
    }
    let position = Align2::CENTER_BOTTOM
        .anchor_size(bounds.center_bottom(), galley.size())
        .min;
    painter.galley(position, galley, color);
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
    use super::{Counter, Rain};

    #[test]
    fn counter_eases_up_for_one_second_and_retargets_without_jumping() {
        let mut counter = Counter::default();
        let date = "2026-10-23";
        assert_eq!(counter.update(date, 100, 0.0, true), 100);
        assert!(!counter.animating());
        assert_eq!(counter.update(date, 900, 1.0, true), 100);
        assert!(counter.animating());
        assert_eq!(counter.update(date, 900, 1.5, true), 800);
        assert_eq!(counter.update(date, 1_600, 1.5, true), 800);
        assert_eq!(counter.update(date, 1_600, 2.0, true), 1_500);
        assert_eq!(counter.update(date, 1_600, 2.5, true), 1_600);
        assert!(!counter.animating());
        assert_eq!(counter.update(date, 1_600, 10.0, true), 1_600);
        assert!(!counter.animating());
    }

    #[test]
    fn counter_snaps_on_first_show_rollover_decrease_and_disabled_motion() {
        let mut counter = Counter::default();
        let date = "2026-10-23";
        assert_eq!(counter.update(date, 100, 0.0, true), 100);
        assert!(!counter.animating());
        counter.update(date, 900, 1.0, true);
        // Even a decrease still above the displayed value snaps immediately.
        assert_eq!(counter.update(date, 800, 1.1, true), 800);
        assert!(!counter.animating());
        counter.update(date, 1_600, 2.0, true);
        assert_eq!(counter.update("2026-10-24", 2_000, 2.1, true), 2_000);
        assert!(!counter.animating());
        counter.update("2026-10-24", 3_000, 3.0, true);
        assert_eq!(counter.update("2026-10-24", 3_000, 3.1, false), 3_000);
        assert!(!counter.animating());
        assert_eq!(counter.update("2026-10-24", 4_000, 3.2, false), 4_000);
        assert_eq!(counter.update("2026-10-24", 5_000, 3.3, true), 5_000);
        assert!(!counter.animating());
        assert_eq!(counter.update("2026-10-24", 6_000, 4.0, true), 5_000);
        assert!(counter.animating());
        assert_eq!(counter.update("2026-10-25", u64::MAX, 5.0, true), u64::MAX);
        assert!(!counter.animating());
    }

    #[test]
    fn rain_only_starts_for_a_fresh_increase_and_is_bounded() {
        let mut rain = Rain::default();
        rain.update("2026-10-23", 100, 0.0, true);
        assert!(!rain.animating());
        rain.update("2026-10-23", 100, 1.0, true);
        assert!(!rain.animating());
        rain.update("2026-10-23", 101, 2.0, true);
        assert!(rain.animating());
        assert_eq!(rain.coins.len(), 1);
        assert_eq!(rain.pour.as_ref().unwrap().until, 2.4);
        rain.update("2026-10-23", 101, 4.0, true);
        assert!(!rain.animating());
        rain.update("2026-10-23", u64::MAX, 5.0, true);
        assert_eq!(rain.pour.as_ref().unwrap().until, 17.0);
    }

    #[test]
    fn more_gold_pours_longer_and_refills_preserve_airborne_coins() {
        let date = "2026-10-23";
        let mut small = Rain::default();
        let mut large = Rain::default();
        for rain in [&mut small, &mut large] {
            rain.update(date, 0, 0.0, true);
        }
        small.update(date, 1_000, 1.0, true);
        large.update(date, 5_000, 1.0, true);
        assert_eq!(small.pour.as_ref().unwrap().until, 2.0);
        assert_eq!(large.pour.as_ref().unwrap().until, 6.0);

        let first_coin = large.coins[0].born;
        large.update(date, 7_000, 1.5, true);
        assert_eq!(large.pour.as_ref().unwrap().until, 8.0);
        assert_eq!(large.coins[0].born, first_coin);
        large.update(date, 7_000, 1.6, true);
        assert_eq!(large.pour.as_ref().unwrap().until, 8.0);

        small.update(date, 1_000, 4.0, true);
        large.update(date, 7_000, 4.0, true);
        assert!(!small.animating());
        assert!(large.animating());
        large.update(date, 7_000, 8.0, true);
        assert!(large.pour.is_none());
        assert!(
            large.animating(),
            "last coins finish landing after pouring stops"
        );
        large.update(date, 7_000, 9.3, true);
        assert!(!large.animating());
    }

    #[test]
    fn sustained_output_keeps_pouring_with_bounded_reservoir_and_particles() {
        let date = "2026-10-23";
        let mut rain = Rain::default();
        rain.update(date, 0, 0.0, true);
        for tick in 1..=100 {
            let now = tick as f64 * 3.0;
            rain.update(date, tick * 5_000, now, true);
            let until = rain.pour.as_ref().unwrap().until;
            assert!(until > now + 3.0);
            assert!(until <= now + super::MAX_POUR_SECONDS);
            assert!(!rain.coins.is_empty());
            assert!(rain.coins.len() <= 18);
        }
        rain.update(date, 500_000, 310.0, true);
        assert!(rain.animating());
        assert!(
            rain.coins.len() <= 18,
            "slow frames do not replay old births"
        );
        rain.update(date, 500_000, 400.0, true);
        assert!(!rain.animating());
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
