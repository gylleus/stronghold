//! Deterministic ballistic particles with cached, relief-shaded gold material.
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2, pos2, vec2};

const COINS: usize = 24;
const GRAVITY: f32 = 3.8;

/// Position and velocity in units of the caller's burst scale.
pub(super) fn flight(index: usize, age: f32) -> (Vec2, Vec2) {
    let angle = index as f32 * 2.399_963;
    let speed = 0.85 + (index % 7) as f32 * 0.13;
    let launch = vec2(angle.cos() * speed, -0.85 - angle.sin().abs() * speed);
    (
        launch * age + vec2(0.0, GRAVITY * age * age * 0.5),
        launch + vec2(0.0, GRAVITY * age),
    )
}

pub(super) fn gold(painter: &egui::Painter, origin: Pos2, scale: f32, age: f32) {
    if !(0.0..1.7).contains(&age) {
        return;
    }
    let texture = coin_texture(painter.ctx());
    for i in 0..COINS {
        let life = 1.38 + (i % 5) as f32 * 0.065;
        // Stay solid throughout launch and the apex; fade only as the coins fall away.
        let alpha = ((life - age) / 0.35).clamp(0.0, 1.0);
        if alpha == 0.0 {
            continue;
        }
        let (offset, _) = flight(i, age);
        let radius = (scale * 0.075).clamp(5.5, 10.0) * (0.85 + (i % 4) as f32 * 0.1);
        coin(
            painter,
            texture.id(),
            origin + offset * scale,
            radius,
            i,
            age,
            alpha,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn coin(
    painter: &egui::Painter,
    texture: egui::TextureId,
    at: Pos2,
    radius: f32,
    index: usize,
    age: f32,
    alpha: f32,
) {
    let seed = index as f32;
    let spin = seed * 1.73 + age * (8.0 + (index % 5) as f32 * 1.4);
    let roll = seed * 2.4 + age * if index.is_multiple_of(2) { 1.7 } else { -2.1 };
    let axis = vec2(roll.cos(), roll.sin());
    let across = axis * radius * spin.cos().abs().max(0.06);
    let up = vec2(-axis.y, axis.x) * radius;
    let depth = axis * radius * 0.22 * spin.sin();
    let tint = |r, g, b| Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0) as u8);
    let edge: Vec<_> = (0..32)
        .map(|n| {
            let a = n as f32 * std::f32::consts::TAU / 32.0;
            at + across * a.cos() + up * a.sin()
        })
        .collect();
    painter.add(egui::Shape::convex_polygon(
        edge.iter().map(|p| *p + depth).collect(),
        tint(143, 78, 14),
        Stroke::new(0.8, tint(85, 44, 10)),
    ));
    // Reeded metal edge remains visible when the textured face turns edge-on.
    for n in 0usize..32 {
        let next = (n + 1) % 32;
        let light = if n.is_multiple_of(2) {
            tint(246, 185, 57)
        } else {
            tint(170, 103, 22)
        };
        painter.add(egui::Shape::convex_polygon(
            vec![edge[n] + depth, edge[next] + depth, edge[next], edge[n]],
            light,
            Stroke::NONE,
        ));
    }
    let mut face = egui::Mesh::with_texture(texture);
    let brightness = 0.80 + 0.20 * spin.cos().abs();
    let color = Color32::WHITE.gamma_multiply(alpha * brightness);
    for (pos, uv) in [
        (at - across - up, pos2(0.0, 0.0)),
        (at + across - up, pos2(1.0, 0.0)),
        (at + across + up, pos2(1.0, 1.0)),
        (at - across + up, pos2(0.0, 1.0)),
    ] {
        face.vertices.push(egui::epaint::Vertex { pos, uv, color });
    }
    face.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(face);
    // A narrow specular streak sweeps over the face as it rotates.
    let shine = spin.sin().abs().powi(12) * alpha;
    if shine > 0.04 {
        painter.line_segment(
            [at - up * 0.7 - across * 0.2, at + up * 0.5 + across * 0.25],
            Stroke::new(
                (radius * 0.13).max(0.7),
                Color32::from_rgba_unmultiplied(255, 249, 202, (shine * 180.0) as u8),
            ),
        );
    }
}

fn coin_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let key = egui::Id::new("hammered_gold_coin");
    ctx.data_mut(|data| data.get_temp::<egui::TextureHandle>(key))
        .unwrap_or_else(|| {
            let texture = ctx.load_texture(
                "hammered gold coin",
                gold_material(),
                egui::TextureOptions::LINEAR,
            );
            ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
            texture
        })
}

/// Bevelled double rim, recessed field and a raised diamond mint mark.
fn relief(x: f32, y: f32) -> f32 {
    let r = x.hypot(y);
    let ring = |radius: f32, width: f32| (1.0 - ((r - radius) / width).abs()).clamp(0.0, 1.0);
    let diamond = (1.0 - ((x.abs() + y.abs() * 0.72 - 0.33) / 0.055).abs()).clamp(0.0, 1.0);
    let bar = (1.0 - (x / 0.045).abs()).clamp(0.0, 1.0) * (1.0 - (y / 0.49).abs()).clamp(0.0, 1.0);
    0.09 * ring(0.88, 0.065) + 0.035 * ring(0.72, 0.025) + 0.065 * diamond + 0.04 * bar
}

fn gold_material() -> egui::ColorImage {
    const SIDE: usize = 128;
    let mut image = egui::ColorImage::filled([SIDE, SIDE], Color32::TRANSPARENT);
    for py in 0..SIDE {
        for px in 0..SIDE {
            let x = (px as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let y = (py as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let r = x.hypot(y);
            let alpha = ((0.98 - r) * SIDE as f32).clamp(0.0, 1.0);
            if alpha == 0.0 {
                continue;
            }
            let step = 2.0 / SIDE as f32;
            let nx = (relief(x - step, y) - relief(x + step, y)) / (2.0 * step);
            let ny = (relief(x, y - step) - relief(x, y + step)) / (2.0 * step);
            let normal = glam::Vec3::new(nx, ny, 1.0).normalize();
            let light = normal
                .dot(glam::Vec3::new(-0.45, -0.55, 0.70).normalize())
                .max(0.0);
            let specular = normal
                .dot(glam::Vec3::new(-0.22, -0.32, 0.92).normalize())
                .max(0.0)
                .powi(24);
            let grain = ((px * 73 + py * 151 + px * py * 19) % 31) as f32 / 31.0 - 0.5;
            let brushed = (x * 240.0 + y * 32.0).sin() * 0.015;
            let shade = 0.44 + light * 0.52 + grain * 0.06 + brushed - r * 0.06;
            let channel =
                |base: f32, shine: f32| (base * shade + specular * shine).clamp(0.0, 255.0) as u8;
            image.pixels[py * SIDE + px] = Color32::from_rgba_unmultiplied(
                channel(255.0, 105.0),
                channel(192.0, 109.0),
                channel(57.0, 121.0),
                (alpha * 255.0) as u8,
            );
        }
    }
    image
}

pub(super) fn glint(painter: &egui::Painter, at: Pos2, radius: f32, color: Color32) {
    for axis in [vec2(radius, 0.0), vec2(0.0, radius)] {
        painter.line_segment([at - axis, at + axis], Stroke::new(1.5, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coins_fan_out_rise_then_fall_under_gravity() {
        let mut left = false;
        let mut right = false;
        for i in 0..COINS {
            let (start, launch) = flight(i, 0.0);
            assert_eq!(start, Vec2::ZERO);
            assert!(launch.y < 0.0);
            left |= launch.x < 0.0;
            right |= launch.x > 0.0;
            let apex = -launch.y / GRAVITY;
            let (top, velocity) = flight(i, apex);
            assert!(top.y < 0.0 && velocity.y.abs() < 0.0001);
            let (falling, velocity) = flight(i, apex + 0.4);
            assert!(falling.y > top.y && velocity.y > 0.0);
        }
        assert!(left && right);
    }
}

/// A small command-completion accent; the 3D mesh uses this same sampled frame.
pub(super) struct Ember {
    pub radius: f32,
    pub color: Color32,
    pub still: bool,
}
impl Ember {
    pub fn at(age: f64, success: bool, still: bool) -> Option<Self> {
        if !(0.0..super::command_pulses::DURATION).contains(&age) {
            return None;
        }
        let progress = (age / super::command_pulses::DURATION) as f32;
        let rgb = if success {
            [239, 113, 61]
        } else {
            [185, 48, 42]
        };
        let flicker = if !success && !still && (0.11..0.16).contains(&age) {
            0.55
        } else {
            1.0
        };
        let alpha = if still {
            0.35
        } else {
            0.42 * (1.0 - progress) * flicker
        };
        Some(Self {
            radius: if still { 0.0 } else { 0.32 + progress * 0.18 },
            color: Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], (alpha * 255.0) as u8),
            still,
        })
    }
    pub fn paint(&self, painter: &egui::Painter, center: Pos2, size: f32) {
        if self.still {
            let at = center + vec2((size * 0.3).min(8.0), 0.0);
            painter.line_segment([at, at + vec2(2.5, -1.0)], Stroke::new(1.0, self.color));
        } else {
            painter.circle_stroke(
                center,
                size.clamp(16.0, 30.0) * self.radius,
                Stroke::new(1.25, self.color),
            );
        }
    }
}

#[cfg(test)]
mod ember_tests {
    use super::Ember;
    #[test]
    fn outcomes_have_distinct_tints_and_motion_is_small_and_short() {
        let success = Ember::at(0.1, true, false).unwrap();
        let failure = Ember::at(0.1, false, false).unwrap();
        assert_ne!(success.color, failure.color);
        assert!(failure.color.r() < success.color.r());
        assert!(success.radius < 0.5 && success.color.a() < 110);
        assert!(Ember::at(0.4, true, false).is_none());
        let a = Ember::at(0.05, false, true).unwrap();
        let b = Ember::at(0.3, false, true).unwrap();
        assert_eq!(a.radius, 0.0);
        assert_eq!(a.color, b.color);
    }
}
