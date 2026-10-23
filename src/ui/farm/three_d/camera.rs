use eframe::egui::{Pos2, Rect, Vec2};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    pub first_person: bool,
    pub position: [f32; 3],
    pub look_yaw: f32,
    pub look_pitch: f32,
    pub target: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            first_person: true,
            position: [1.0, 1.55, 1.0],
            look_yaw: std::f32::consts::PI,
            look_pitch: 0.0,
            target: [0.0; 3],
            yaw: -0.25,
            pitch: 0.85,
            distance: 43.0,
        }
    }
}

impl Camera {
    pub fn sanitize(&mut self) {
        if !self
            .target
            .iter()
            .chain(self.position.iter())
            .chain([&self.look_yaw, &self.look_pitch])
            .chain([&self.yaw, &self.pitch, &self.distance])
            .all(|v| v.is_finite())
        {
            *self = Self::default();
        }
        self.pitch = self.pitch.clamp(0.35, 1.35);
        self.look_pitch = self.look_pitch.clamp(-1.4, 1.4);
        self.distance = self.distance.clamp(4.0, 180.0);
        for v in &mut self.target {
            *v = v.clamp(-100.0, 100.0);
        }
    }

    pub fn eye(&self) -> Vec3 {
        if self.first_person {
            return self.position.into();
        }
        Vec3::from(self.target)
            + self.distance
                * Vec3::new(
                    self.yaw.sin() * self.pitch.cos(),
                    self.pitch.sin(),
                    self.yaw.cos() * self.pitch.cos(),
                )
    }

    pub fn right(&self) -> Vec3 {
        let yaw = if self.first_person {
            self.look_yaw
        } else {
            self.yaw
        };
        Vec3::new(yaw.cos(), 0.0, -yaw.sin())
    }

    pub fn forward(&self) -> Vec3 {
        Vec3::new(-self.look_yaw.sin(), 0.0, -self.look_yaw.cos())
    }

    pub fn look(&mut self, delta: Vec2) {
        self.look_yaw -= delta.x * 0.004;
        self.look_pitch = (self.look_pitch + delta.y * 0.004).clamp(-1.4, 1.4);
    }

    pub fn matrix(&self, rect: Rect) -> Mat4 {
        let aspect = rect.width().max(1.0) / rect.height().max(1.0);
        if self.first_person {
            let direction =
                self.forward() * self.look_pitch.cos() - Vec3::Y * self.look_pitch.sin();
            return Mat4::perspective_rh(65.0_f32.to_radians(), aspect, 0.05, 180.0)
                * Mat4::look_at_rh(self.eye(), self.eye() + direction, Vec3::Y);
        }
        // Preserve the overview's horizontal field in a narrow dock or tall window.
        let fov = 2.0 * (22.5_f32.to_radians().tan() * (1.6 / aspect).max(1.0)).atan();
        Mat4::perspective_rh(fov, aspect, 0.1, 500.0)
            * Mat4::look_at_rh(self.eye(), Vec3::from(self.target), Vec3::Y)
    }

    pub fn orbit(&mut self, delta: Vec2) {
        self.yaw -= delta.x * 0.008;
        self.pitch += delta.y * 0.008;
        self.sanitize();
    }

    pub fn pan(&mut self, delta: Vec2, height: f32) {
        let forward = Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos());
        let scale = self.distance * 0.8 / height.max(1.0);
        self.target = (Vec3::from(self.target)
            + (-self.right() * delta.x - forward * delta.y) * scale)
            .into();
        self.sanitize();
    }

    pub fn zoom(&mut self, delta: f32) {
        self.distance *= (-delta * 0.003).exp();
        self.sanitize();
    }

    pub fn project(&self, point: Vec3, rect: Rect) -> Option<Pos2> {
        let p = self.matrix(rect) * point.extend(1.0);
        let n = p.truncate() / p.w;
        (p.w > 0.0 && (0.0..=1.0).contains(&n.z)).then(|| {
            Pos2::new(
                rect.center().x + n.x * rect.width() / 2.0,
                rect.center().y - n.y * rect.height() / 2.0,
            )
        })
    }

    pub fn ray(&self, at: Pos2, rect: Rect) -> (Vec3, Vec3) {
        let x = (at.x - rect.left()) / rect.width() * 2.0 - 1.0;
        let y = 1.0 - (at.y - rect.top()) / rect.height() * 2.0;
        let inv = self.matrix(rect).inverse();
        let far = inv.project_point3(Vec3::new(x, y, 1.0));
        (self.eye(), (far - self.eye()).normalize())
    }
}

/// Slab test, including parallel rays and origins inside the box.
pub fn ray_box(origin: Vec3, direction: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let mut near = 0.0_f32;
    let mut far = f32::INFINITY;
    for axis in 0..3 {
        if direction[axis].abs() < 1e-6 {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return None;
            }
        } else {
            let a = (min[axis] - origin[axis]) / direction[axis];
            let b = (max[axis] - origin[axis]) / direction[axis];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
    }
    (far >= near).then_some(near)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_and_picking_agree_at_retina_and_nonzero_viewport_origin() {
        for first_person in [false, true] {
            let camera = Camera {
                first_person,
                ..Default::default()
            };
            for size in [Vec2::new(640.0, 400.0), Vec2::new(1280.0, 800.0)] {
                let rect = Rect::from_min_size(Pos2::new(213.0, 47.0), size);
                let point = if first_person {
                    camera.eye() + camera.forward() * 6.0 + camera.right()
                } else {
                    Vec3::new(3.0, 1.0, -2.0)
                };
                let pixel = camera.project(point, rect).unwrap();
                let (origin, direction) = camera.ray(pixel, rect);
                assert!((point - origin).normalize().dot(direction) > 0.99999);
            }
        }
    }

    #[test]
    fn wall_occludes_dwarf_and_parallel_ray_misses() {
        let origin = Vec3::new(0.0, 1.0, 10.0);
        let wall = ray_box(
            origin,
            -Vec3::Z,
            Vec3::new(-2.0, 0.0, 4.0),
            Vec3::new(2.0, 2.0, 5.0),
        )
        .unwrap();
        let dwarf = ray_box(origin, -Vec3::Z, Vec3::ZERO, Vec3::splat(2.0)).unwrap();
        assert!(wall < dwarf);
        assert!(ray_box(origin, Vec3::X, Vec3::ZERO, Vec3::splat(2.0)).is_none());
        assert_eq!(
            ray_box(Vec3::ONE, Vec3::X, Vec3::ZERO, Vec3::splat(2.0)),
            Some(0.0)
        );
    }
}
