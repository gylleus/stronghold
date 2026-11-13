//! Rot coming off a risen dwarf ([`crate::risen`]): flies round its head, stink lines off its
//! shoulders, dust where it shambles, crumbs of earth and grave smoke at its feet. Pure
//! functions of the dwarf's seed, the time and its pose, with no stored particle state.

use std::f32::consts::{PI, TAU};

use eframe::egui::{Color32, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};

use super::layout::Dwarf;
use crate::ui::dwarf::SHAMBLE_CYCLE;

/// At most this many shapes come off one zombie.
pub const MAX_SHAPES: usize = 12;
/// Below this on-screen height, in points, a zombie has no flies; the stink lines stay.
pub const FLY_MIN_HEIGHT: f32 = 22.0;
/// How long the grave smoke stays thick after rising, seconds.
const FRESH_S: f64 = 180.0;
/// One stink line's rise, seconds.
const STINK_S: f64 = 2.4;
/// Grave smoke lies low: its height to its width.
pub const SMOKE_FLAT: f32 = 0.38;
/// The rising burst, seconds.
pub const RISING_S: f32 = 1.6;

/// Where the flies circle, in dwarf heights from the foot: over the head standing, beside it
/// lying on its back.
const HEAD: Vec2 = vec2(0.05, -0.8);
const HEAD_LYING: Vec2 = vec2(-0.23, -0.42);
/// Where the stink lines rise from: the shoulders behind the head, or the chest lying down.
const SHOULDERS: [Vec2; 2] = [vec2(-0.17, -0.5), vec2(-0.3, -0.42)];
const CHEST_LYING: [Vec2; 2] = [vec2(0.02, -0.3), vec2(-0.1, -0.32)];

const FLY: Color32 = Color32::from_rgb(0x1e, 0x1a, 0x16);
const WING: Color32 = Color32::from_rgb(0xd8, 0xdd, 0xe0);
const STINK: Color32 = Color32::from_rgb(0x7f, 0xb3, 0x47);
const DUST: Color32 = Color32::from_rgb(0x8a, 0x76, 0x5c);
const EARTH: Color32 = Color32::from_rgb(0x5c, 0x43, 0x30);
const SMOKE: Color32 = Color32::from_rgb(0x94, 0xa0, 0x8a);

/// A zombie at one moment.
#[derive(Debug, Clone, Copy)]
pub struct Rot {
    /// Picks its flies and phases.
    pub seed: u64,
    /// Seconds on its animation clock, the one its pose uses.
    pub t: f64,
    pub walking: bool,
    /// On its back, asleep or knocked out.
    pub lying: bool,
    /// Its height on screen, points, after the farm's zoom.
    pub height: f32,
    /// Seconds since it rose.
    pub risen_s: f64,
    /// Reduced motion: nothing moves.
    pub still: bool,
    /// Its opacity; the rot fades with it.
    pub alpha: f32,
}

impl Rot {
    /// `dwarf`'s rot at `now_s` if it is risen, as if standing tall and in motion; callers set
    /// its gait, pose, size and reduced motion.
    pub fn of(dwarf: &Dwarf, now_s: f64, now_ms: i64) -> Option<Self> {
        let risen = dwarf.risen?;
        let key = dwarf.id.as_str();
        Some(Self {
            seed: crate::ui::dwarf::seed_of(key),
            t: super::art::clock(key, now_s),
            walking: false,
            lying: false,
            height: FLY_MIN_HEIGHT,
            risen_s: now_ms.saturating_sub(risen.at_ms) as f64 / 1000.0,
            still: false,
            alpha: dwarf.alpha,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Fly {
        wings_up: bool,
    },
    /// A wavy line; `wave` shifts its wiggle.
    Stink {
        wave: f32,
    },
    Dust,
    /// A crumb of earth dropping off it.
    Crumb,
    Smoke,
}

/// One particle, in dwarf heights from the foot, x forward and y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mote {
    pub kind: Kind,
    /// Its centre; a stink line's bottom.
    pub at: Vec2,
    /// Its radius; a stink line's length.
    pub size: f32,
    pub alpha: f32,
}

impl Mote {
    pub fn color(&self) -> Color32 {
        let (rgb, alpha) = match self.kind {
            Kind::Fly { .. } => (FLY, 1.0),
            Kind::Stink { .. } => (STINK, 0.9),
            Kind::Dust => (DUST, 0.6),
            Kind::Crumb => (EARTH, 1.0),
            Kind::Smoke => (SMOKE, 0.22),
        };
        rgb.gamma_multiply(alpha * self.alpha.clamp(0.0, 1.0))
    }

    /// A stink line, bottom to top.
    pub fn line(&self) -> [Vec2; 6] {
        let wave = match self.kind {
            Kind::Stink { wave } => wave,
            _ => 0.0,
        };
        std::array::from_fn(|i| {
            let k = i as f32 / 5.0;
            self.at + vec2(0.035 * (k * 2.2 * PI + wave).sin(), -self.size * k)
        })
    }
}

/// What `rot` gives off; drawn, at most [`MAX_SHAPES`] shapes.
pub fn frame(rot: &Rot) -> Vec<Mote> {
    let mut out = motes(rot);
    for mote in &mut out {
        mote.alpha *= rot.alpha;
    }
    out
}

fn motes(rot: &Rot) -> Vec<Mote> {
    let mut out = Vec::new();
    let (seed, t) = (rot.seed, rot.t);
    let (head, shoulders) = if rot.lying {
        (HEAD_LYING, CHEST_LYING)
    } else {
        (HEAD, SHOULDERS)
    };
    if rot.height >= FLY_MIN_HEIGHT {
        if rot.still {
            out.push(Mote {
                kind: Kind::Fly { wings_up: true },
                at: head + vec2(0.24, -0.04),
                size: 0.018,
                alpha: 1.0,
            });
        } else {
            flies(&mut out, head, seed, t);
        }
    }
    for (i, base) in shoulders.into_iter().enumerate() {
        let phase = i as f32 * 1.3;
        // How far up its rise the line is, its wiggle, and its fade.
        let (k, wave, alpha) = if rot.still {
            (0.3, phase, 1.0)
        } else {
            let k = (t / STINK_S + i as f64 * 0.5 + unit(seed, 30) as f64).fract() as f32;
            let alpha = (k / 0.25).min(1.0) * (1.0 - k) * 1.3;
            (k, (t * 2.0) as f32 + phase, alpha)
        };
        out.push(Mote {
            kind: Kind::Stink { wave },
            at: base - vec2(0.0, 0.28 * k),
            size: 0.24,
            alpha,
        });
    }
    if rot.still {
        return out;
    }
    if rot.walking {
        dust(&mut out, t);
    } else {
        crumb(&mut out, seed, t);
    }
    smoke(&mut out, seed, t, rot.risen_s);
    out
}

/// Two or three flies on uneven loops round `head`, wings flickering. Now and then the first
/// wanders off and comes back.
fn flies(out: &mut Vec<Mote>, head: Vec2, seed: u64, t: f64) {
    let t32 = t as f32;
    for i in 0..2 + (seed % 2) as usize {
        let fi = i as f32;
        let turn = if i % 2 == 0 { 1.0 } else { -1.0 };
        let speed = 2.4 + 0.8 * fi + 0.6 * unit(seed, i as u64);
        let angle = turn * speed * t32 + TAU * unit(seed, 10 + i as u64);
        let breathe = 1.0 + 0.3 * (t32 * 3.1 + fi * 1.7).sin();
        let mut radius = vec2(0.24, 0.1) * breathe;
        let mut centre = head + vec2(0.0, 0.04 * (t32 * 4.3 + fi).sin());
        if i == 0 {
            let away = wander(seed, t);
            radius *= 1.0 + 1.6 * away;
            centre += vec2(0.25, -0.15) * away;
        }
        out.push(Mote {
            kind: Kind::Fly {
                wings_up: ((t * 30.0) as i64 + i as i64) % 2 == 0,
            },
            at: centre + vec2(angle.cos() * radius.x, angle.sin() * radius.y),
            size: 0.018,
            alpha: 1.0,
        });
    }
}

/// 0 most of the time; rises and falls back over the first fifth of every eight seconds.
fn wander(seed: u64, t: f64) -> f32 {
    const PERIOD: f64 = 8.0;
    let u = (t / PERIOD + unit(seed, 20) as f64).fract() as f32;
    if u < 0.2 { (PI * u / 0.2).sin() } else { 0.0 }
}

/// A puff at each of the shamble's footfalls ([`SHAMBLE_CYCLE`]).
fn dust(out: &mut Vec<Mote>, t: f64) {
    let half = SHAMBLE_CYCLE / 2.0;
    let since = t - SHAMBLE_CYCLE * 0.25;
    let lead = (since / half).floor() as i64 % 2 == 0;
    let k = (since.rem_euclid(half) / half) as f32;
    let x = if lead { 0.115 } else { -0.04 };
    for side in [-1.0, 1.0] {
        out.push(Mote {
            kind: Kind::Dust,
            at: vec2(x + side * 0.03 * (1.0 + k), -0.015 - 0.035 * k),
            size: 0.012 + 0.022 * k,
            alpha: 1.0 - k,
        });
    }
}

/// Now and then a crumb of earth drops from its clothes while it stands.
fn crumb(out: &mut Vec<Mote>, seed: u64, t: f64) {
    const PERIOD: f64 = 3.3;
    let cycle = t / PERIOD + unit(seed, 40) as f64;
    let k = (cycle.fract() / 0.15) as f32;
    if k < 1.0 {
        out.push(Mote {
            kind: Kind::Crumb,
            at: vec2(
                0.06 + 0.12 * unit(seed, 41 + cycle.floor() as u64),
                -0.3 + 0.3 * k * k,
            ),
            size: 0.016,
            alpha: 1.0,
        });
    }
}

/// Low smoke at its feet: two wisps while it is fresh from the grave, then a puff now and then.
fn smoke(out: &mut Vec<Mote>, seed: u64, t: f64, risen_s: f64) {
    let t32 = t as f32;
    if risen_s < FRESH_S {
        for i in 0..2 {
            let fi = i as f32;
            out.push(Mote {
                kind: Kind::Smoke,
                at: vec2(
                    -0.16 + 0.3 * fi + 0.05 * (0.7 * t32 + 2.0 * fi).sin(),
                    -0.02 - 0.02 * (0.9 * t32 + fi).sin(),
                ),
                size: 0.08 + 0.025 * (1.1 * t32 + fi).sin(),
                alpha: 1.0,
            });
        }
        return;
    }
    const PERIOD: f64 = 7.0;
    let k = ((t / PERIOD + unit(seed, 50) as f64).fract() / 0.35) as f32;
    if k < 1.0 {
        out.push(Mote {
            kind: Kind::Smoke,
            at: vec2(-0.05 + 0.1 * k, -0.02 - 0.06 * k),
            size: 0.06 + 0.05 * k,
            alpha: (PI * k).sin(),
        });
    }
}

/// `motes` as shapes for a dwarf standing on `foot`, `height` points tall, snapped to the
/// farm's `px` grid.
pub fn shapes(motes: &[Mote], foot: Pos2, height: f32, facing_right: bool, px: f32) -> Vec<Shape> {
    let dir = if facing_right { 1.0 } else { -1.0 };
    let px = px.max(0.5);
    let place = |v: Vec2| {
        let p = foot + vec2(v.x * dir, v.y) * height;
        pos2((p.x / px).round() * px, (p.y / px).round() * px)
    };
    let mut out = Vec::new();
    for mote in motes {
        let color = mote.color();
        match mote.kind {
            Kind::Fly { wings_up } => {
                let at = place(mote.at);
                let side = (mote.size * height * 2.0).max(px);
                // Both wings in one bar behind the body: raised, or spread level.
                let lift = if wings_up { -side * 0.8 } else { 0.0 };
                out.push(Shape::rect_filled(
                    Rect::from_center_size(at + vec2(0.0, lift), vec2(side * 2.4, side * 0.5)),
                    0.0,
                    WING.gamma_multiply(mote.alpha.clamp(0.0, 1.0)),
                ));
                out.push(Shape::rect_filled(
                    Rect::from_center_size(at, Vec2::splat(side)),
                    0.0,
                    color,
                ));
            }
            Kind::Stink { .. } => {
                let points = mote.line().map(place).to_vec();
                out.push(Shape::line(
                    points,
                    Stroke::new((0.018 * height).max(px), color),
                ));
            }
            Kind::Dust | Kind::Crumb => {
                out.push(Shape::circle_filled(
                    place(mote.at),
                    (mote.size * height).max(px * 0.5),
                    color,
                ));
            }
            Kind::Smoke => {
                let r = (mote.size * height).max(px);
                out.push(Shape::ellipse_filled(
                    place(mote.at),
                    vec2(r, r * SMOKE_FLAT),
                    color,
                ));
            }
        }
    }
    out
}

/// Earth bursting out of a grave as a zombie climbs from it, `age` seconds in: clods on the gold
/// burst's arc and a plume of grave smoke, sized for a dwarf `height` points tall standing on
/// `origin`; still under reduced motion. At most [`MAX_SHAPES`]; empty outside 0..[`RISING_S`].
pub fn rising(origin: Pos2, height: f32, age: f32, still: bool) -> Vec<Shape> {
    if !(0.0..RISING_S).contains(&age) {
        return Vec::new();
    }
    let k = age / RISING_S;
    // Under reduced motion nothing moves: the smoke hangs and the clods lie where they would
    // land, all fading out.
    let (rise, sway) = if still { (0.35, 0.0) } else { (k, age * 3.0) };
    let mut out = Vec::new();
    for i in 0..3 {
        let fi = i as f32;
        let at = origin
            + vec2(
                0.08 * (fi * 2.1 + sway).sin(),
                -(0.1 + 0.55 * rise * (1.0 + 0.25 * fi)),
            ) * height;
        out.push(Shape::circle_filled(
            at,
            (0.08 + 0.12 * rise + 0.02 * fi) * height,
            SMOKE.gamma_multiply(0.45 * (1.0 - k)),
        ));
    }
    let fade = if still {
        1.0 - k
    } else {
        ((RISING_S - age) / 0.3).clamp(0.0, 1.0)
    };
    for i in 0..9 {
        let r = height * 0.035 * (0.8 + 0.15 * (i % 3) as f32);
        let (at, spin) = if still {
            let (_, launch) = super::particles::flight(i, 0.0);
            (origin + vec2(launch.x * height * 0.5, -r), i as f32 * 1.9)
        } else {
            let (offset, _) = super::particles::flight(i, age);
            let turn = if i % 2 == 0 { 7.0 } else { -6.0 };
            (origin + offset * height * 0.6, i as f32 * 1.9 + age * turn)
        };
        let clod = (0..5)
            .map(|n| {
                let a = spin + n as f32 * TAU / 5.0;
                let bump = if n % 2 == 0 { 1.0 } else { 0.7 };
                at + vec2(a.cos(), a.sin()) * r * bump
            })
            .collect();
        let color = if i % 3 == 0 { DUST } else { EARTH };
        out.push(Shape::convex_polygon(
            clod,
            color.gamma_multiply(fade),
            Stroke::NONE,
        ));
    }
    out
}

/// A stable value in 0..1 for `seed` and `salt`.
fn unit(seed: u64, salt: u64) -> f32 {
    crate::ui::dwarf::unit_of(seed ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rot(seed: u64, t: f64) -> Rot {
        Rot {
            seed,
            t,
            walking: false,
            lying: false,
            height: 40.0,
            risen_s: 10.0,
            still: false,
            alpha: 1.0,
        }
    }

    fn count(motes: &[Mote], f: impl Fn(&Kind) -> bool) -> usize {
        motes.iter().filter(|m| f(&m.kind)).count()
    }

    #[test]
    fn frames_are_deterministic_and_capped() {
        for seed in 0..40 {
            for i in 0..400 {
                let t = i as f64 * 0.083;
                for walking in [false, true] {
                    for risen_s in [5.0, 600.0] {
                        let r = Rot {
                            walking,
                            risen_s,
                            ..rot(seed, t)
                        };
                        let motes = frame(&r);
                        assert_eq!(motes, frame(&r));
                        let drawn = shapes(&motes, pos2(0.0, 0.0), 40.0, true, 1.0).len();
                        assert!(drawn <= MAX_SHAPES, "{drawn}");
                        let flies = count(&motes, |k| matches!(k, Kind::Fly { .. }));
                        assert!((2..=3).contains(&flies), "{flies}");
                        assert_eq!(count(&motes, |k| matches!(k, Kind::Stink { .. })), 2);
                    }
                }
            }
        }
        assert_ne!(frame(&rot(1, 0.5)), frame(&rot(1, 0.6)), "the rot moves");
        assert_ne!(
            frame(&rot(1, 0.5)),
            frame(&rot(2, 0.5)),
            "each zombie its own"
        );
    }

    #[test]
    fn walking_kicks_up_dust_and_fresh_graves_smoke_more() {
        let dusty = (0..100).all(|i| {
            let motes = frame(&Rot {
                walking: true,
                ..rot(3, i as f64 * 0.05)
            });
            count(&motes, |k| *k == Kind::Dust) == 2
        });
        assert!(dusty);
        let smoke = |risen_s| {
            (0..200)
                .map(|i| {
                    count(
                        &frame(&Rot {
                            risen_s,
                            ..rot(3, i as f64 * 0.1)
                        }),
                        |k| *k == Kind::Smoke,
                    )
                })
                .sum::<usize>()
        };
        assert!(smoke(10.0) > 2 * smoke(3600.0).max(1));
        assert!(smoke(3600.0) > 0, "an occasional puff");
    }

    #[test]
    fn reduced_motion_is_one_still_fly_and_two_stink_lines() {
        let still = |t| {
            frame(&Rot {
                still: true,
                walking: true,
                ..rot(5, t)
            })
        };
        let first = still(0.0);
        assert!((1..200).all(|i| still(i as f64 * 0.37) == first));
        assert_eq!(count(&first, |k| matches!(k, Kind::Fly { .. })), 1);
        assert_eq!(count(&first, |k| matches!(k, Kind::Stink { .. })), 2);
        assert_eq!(first.len(), 3);
    }

    #[test]
    fn small_zombies_lose_their_flies_but_keep_the_stink() {
        for still in [false, true] {
            let motes = frame(&Rot {
                height: FLY_MIN_HEIGHT - 1.0,
                still,
                ..rot(7, 1.2)
            });
            assert_eq!(count(&motes, |k| matches!(k, Kind::Fly { .. })), 0);
            assert_eq!(count(&motes, |k| matches!(k, Kind::Stink { .. })), 2);
        }
    }

    #[test]
    fn flies_stay_near_the_head_and_one_wanders_off() {
        let mut far = 0.0f32;
        for i in 0..800 {
            for m in frame(&rot(9, i as f64 * 0.02)) {
                if let Kind::Fly { .. } = m.kind {
                    let d = (m.at - HEAD).length();
                    assert!(d < 0.8, "{d}");
                    far = far.max(d);
                }
            }
        }
        assert!(far > 0.45, "a fly wanders: {far}");
    }

    #[test]
    fn a_zombie_on_its_back_has_its_flies_low_beside_it() {
        let mean_fly_height = |lying| {
            let ys: Vec<f32> = (0..200)
                .flat_map(|i| {
                    frame(&Rot {
                        lying,
                        ..rot(4, i as f64 * 0.1)
                    })
                })
                .filter(|m| matches!(m.kind, Kind::Fly { .. }))
                .map(|m| m.at.y)
                .collect();
            ys.iter().sum::<f32>() / ys.len() as f32
        };
        assert!(mean_fly_height(true) > -0.5, "{}", mean_fly_height(true));
        assert!(mean_fly_height(false) < -0.7, "{}", mean_fly_height(false));
    }

    #[test]
    fn the_rising_bursts_then_ends() {
        let origin = pos2(100.0, 100.0);
        for still in [false, true] {
            assert!(rising(origin, 40.0, -0.1, still).is_empty());
            assert!(rising(origin, 40.0, RISING_S, still).is_empty());
            assert!(rising(origin, 40.0, 0.4, still).len() <= MAX_SHAPES);
        }
        // Reduced motion: the same shapes in the same places, only fading.
        let rects = |age| {
            rising(origin, 40.0, age, true)
                .iter()
                .map(|s| s.visual_bounding_rect())
                .collect::<Vec<_>>()
        };
        assert_eq!(rects(0.1), rects(1.4));
        let burst = rising(origin, 40.0, 0.4, false);
        assert_ne!(
            burst[0].visual_bounding_rect(),
            rising(origin, 40.0, 0.8, false)[0].visual_bounding_rect()
        );
        assert!(
            burst
                .iter()
                .all(|s| s.visual_bounding_rect().min.y < origin.y + 5.0)
        );
    }
}
