//! Quiet, fitted stone and woven cloth for the royal row. The three repeating textures
//! are uploaded once (or on a palette change); resizing only changes their UVs.

use eframe::egui::{
    self, Color32, ColorImage, Painter, Rect, Stroke, TextureHandle, TextureOptions, pos2, vec2,
};

use super::{
    layout::Scene,
    sprites::Sprites,
    world::{Prop, WorldArt, rgb},
};

const TILE: usize = 128;
const BRASS: Color32 = rgb(0x85734e);
const EDGE: Color32 = rgb(0x62665f);

pub(super) struct CourtArt {
    wall: TextureHandle,
    floor: TextureHandle,
    cloth: TextureHandle,
}

impl CourtArt {
    pub fn load(ctx: &egui::Context) -> Self {
        let load = |name, material| {
            ctx.load_texture(name, texture(material), TextureOptions::NEAREST_REPEAT)
        };
        Self {
            wall: load("court/dressed-stone", Material::Wall),
            floor: load("court/slate", Material::Floor),
            cloth: load("court/woven-runner", Material::Cloth),
        }
    }

    pub fn remap(&mut self, world: &mut WorldArt) {
        for (handle, material) in [
            (&mut self.wall, Material::Wall),
            (&mut self.floor, Material::Floor),
            (&mut self.cloth, Material::Cloth),
        ] {
            let mut image = texture(material);
            if matches!(material, Material::Cloth) {
                world.map(&mut image);
            } else {
                world.map_stone(&mut image, true);
            }
            handle.set(image, TextureOptions::NEAREST_REPEAT);
        }
    }

    pub fn runner(&self, painter: &Painter, rect: Rect, px: f32) {
        tile(painter, &self.cloth, rect, px);
        for y in [rect.top() + px, rect.bottom() - px] {
            painter.line_segment(
                [pos2(rect.left(), y), pos2(rect.right(), y)],
                Stroke::new(px * 0.6, BRASS),
            );
        }
    }

    pub fn paint(&self, painter: &Painter, sprites: &Sprites, scene: &Scene) {
        let room = scene.court();
        let px = scene.court_cell() / super::layout::CELL;
        let painter = &painter.with_clip_rect(painter.clip_rect().intersect(room));
        let floor_y = room.top() + room.height() * 0.60;
        tile(painter, &self.wall, room, px);
        tile(
            painter,
            &self.floor,
            Rect::from_min_max(pos2(room.left(), floor_y), room.max),
            px,
        );
        for (y, color) in [
            (floor_y, EDGE),
            (room.bottom() - 2.0 * px, BRASS),
            (room.top() + 2.0 * px, EDGE),
        ] {
            painter.line_segment(
                [pos2(room.left(), y), pos2(room.right(), y)],
                Stroke::new(px, color),
            );
        }

        // The King remains on the existing floor/interaction anchor. The shallow dais
        // and runner recede behind him, without moving the seat or any Audience slots.
        let king_x = scene.throne_hall.center().x;
        let seat_y = scene.throne_hall.bottom() - 0.8 * scene.court_cell() - 2.0 * px;
        let runner = Rect::from_min_max(
            pos2(king_x - 10.0 * px, floor_y),
            pos2(king_x + 10.0 * px, room.bottom() - 3.0 * px),
        );
        tile(painter, &self.cloth, runner, px);
        for x in [runner.left() + px, runner.right() - px] {
            painter.line_segment(
                [pos2(x, runner.top()), pos2(x, runner.bottom())],
                Stroke::new(px * 0.65, BRASS),
            );
        }
        for (width, y) in [(36.0, seat_y + 3.0 * px), (30.0, seat_y)] {
            let step = Rect::from_center_size(pos2(king_x, y), vec2(width * px, 3.0 * px));
            tile(painter, &self.floor, step, px);
            painter.line_segment(
                [step.left_top(), step.right_top()],
                Stroke::new(px * 0.7, BRASS),
            );
        }

        // Only the perimeter carries supports; the long middle stays quiet behind
        // dwarves, badges, and the two treasury counters.
        for x in [
            room.left() + 3.0 * px,
            scene.storage.left() - 3.0 * px,
            room.right() - 3.0 * px,
        ] {
            self.pillar(painter, x, room.top() + 3.0 * px, floor_y + 3.0 * px, px);
        }
        if px >= 0.65 {
            // A chamfered stone recess frames the throne. Its carving sits beside
            // the crown, leaving the King's silhouette and the title unobstructed.
            for side in [-1.0, 1.0] {
                let x = king_x + side * 23.0 * px;
                self.pillar(painter, x, room.top() + 17.0 * px, seat_y, px);
                let shoulder = pos2(x, room.top() + 17.0 * px);
                let peak = pos2(king_x + side * 16.0 * px, room.top() + 10.0 * px);
                painter.line_segment([shoulder, peak], Stroke::new(3.0 * px, rgb(0x535d57)));
                painter.line_segment([shoulder, peak], Stroke::new(px * 0.6, BRASS));
                if px >= 1.0 {
                    rune(painter, pos2(x - px, room.top() + 23.0 * px), px);
                }
            }
            for x in [
                scene.throne_hall.left() + 8.0 * px,
                scene.throne_hall.right() - 8.0 * px,
            ] {
                self.sconce(painter, sprites, pos2(x, room.top() + 31.0 * px), px);
            }
            // Furnish the strip below the treasury heading, above the review bodies.
            // Stop before the reserved gold/gem alcove even when the pane is narrow.
            let end = super::gold::alcove(scene).left() - 7.0 * px;
            let start = scene.storage.left() + 13.0 * px;
            if end - start >= 32.0 * px {
                for x in [start, start + 22.0 * px] {
                    let chest =
                        Rect::from_min_size(pos2(x, room.top() + 17.0 * px), vec2(18.0, 12.0) * px);
                    if chest.right() < end {
                        sprites.prop(painter, Prop::Chest, chest, 0.48);
                    }
                }
                painter.line_segment(
                    [
                        pos2(start - px, room.top() + 30.0 * px),
                        pos2((start + 43.0 * px).min(end), room.top() + 30.0 * px),
                    ],
                    Stroke::new(px, EDGE),
                );
            }
        }
    }

    fn pillar(&self, painter: &Painter, x: f32, top: f32, bottom: f32, px: f32) {
        let shaft = Rect::from_min_max(pos2(x - 2.0 * px, top), pos2(x + 2.0 * px, bottom));
        tile(painter, &self.wall, shaft, px * 0.6);
        painter.line_segment(
            [shaft.left_top(), shaft.left_bottom()],
            Stroke::new(px, EDGE),
        );
        painter.line_segment(
            [shaft.right_top(), shaft.right_bottom()],
            Stroke::new(px, rgb(0x303735)),
        );
        for y in [top + 2.0 * px, bottom] {
            let cap = Rect::from_center_size(pos2(x, y), vec2(7.0, 3.0) * px);
            tile(painter, &self.floor, cap, px);
            painter.line_segment(
                [cap.left_top(), cap.right_top()],
                Stroke::new(px * 0.6, BRASS),
            );
        }
    }

    fn sconce(&self, painter: &Painter, sprites: &Sprites, at: egui::Pos2, px: f32) {
        // Deliberately static: no idle repaint or reduced-motion exception is needed.
        sprites.glow(
            painter,
            at - vec2(0.0, 7.0 * px),
            12.0 * px,
            rgb(0xc49b60),
            0.16,
        );
        sprites.world.borrow_mut().paint(
            painter,
            Prop::Torch,
            Rect::from_min_size(at - vec2(3.0, 10.0) * px, vec2(6.0, 10.0) * px),
            px,
            0,
            0.65,
        );
    }
}

fn rune(painter: &Painter, at: egui::Pos2, px: f32) {
    let stroke = Stroke::new(px * 0.65, rgb(0x72776b));
    for (a, b) in [
        ((0.0, 0.0), (0.0, 4.0)),
        ((0.0, 0.0), (2.0, 1.5)),
        ((2.0, 1.5), (0.0, 3.0)),
    ] {
        painter.line_segment([at + vec2(a.0, a.1) * px, at + vec2(b.0, b.1) * px], stroke);
    }
}

fn tile(painter: &Painter, texture: &TextureHandle, rect: Rect, px: f32) {
    if !rect.is_positive() {
        return;
    }
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), (rect.size() / (TILE as f32 * px)).to_pos2()),
        Color32::WHITE,
    );
}

#[derive(Clone, Copy)]
enum Material {
    Wall,
    Floor,
    Cloth,
}

fn texture(material: Material) -> ColorImage {
    let mut image = ColorImage::filled([TILE, TILE], Color32::TRANSPARENT);
    for y in 0..TILE {
        for x in 0..TILE {
            let grain = ((x * 17 + y * 31 + (x ^ y) * 7) % 5) as i16 - 2;
            let (base, change) = match material {
                Material::Cloth => {
                    let weave = if (x + y) % 2 == 0 { 2 } else { -2 };
                    (rgb(0x633e40), weave + grain / 2)
                }
                Material::Wall | Material::Floor => {
                    let (w, h, base) = if matches!(material, Material::Wall) {
                        (32, 16, rgb(0x414b4a))
                    } else {
                        (16, 8, rgb(0x505955))
                    };
                    let column = x + (y / h % 2) * (w / 2);
                    let edge = column % w == 0 || y % h == 0;
                    let bevel = column % w == 1 || y % h == 1;
                    let block = ((column / w * 3 + y / h * 7) % 5) as i16 - 2;
                    (
                        base,
                        if edge {
                            -9
                        } else if bevel {
                            5
                        } else {
                            block + grain
                        },
                    )
                }
            };
            image[(x, y)] = Color32::from_rgb(
                (base.r() as i16 + change) as u8,
                (base.g() as i16 + change) as u8,
                (base.b() as i16 + change) as u8,
            );
        }
    }
    image
}
