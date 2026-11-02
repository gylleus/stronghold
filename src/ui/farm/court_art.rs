//! Quiet, fitted stone and woven cloth for the royal row. Materials and ornaments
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
const BRASS: Color32 = rgb(0x92764f);
const EDGE: Color32 = rgb(0x716459);

pub(super) struct CourtArt {
    wall: TextureHandle,
    floor: TextureHandle,
    cloth: TextureHandle,
    chandelier: TextureHandle,
    tapestry: TextureHandle,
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
            chandelier: ctx.load_texture("court/chandelier", chandelier(), TextureOptions::NEAREST),
            tapestry: ctx.load_texture("court/tapestry", tapestry(), TextureOptions::NEAREST),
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
        for (handle, mut image) in [
            (&mut self.chandelier, chandelier()),
            (&mut self.tapestry, tapestry()),
        ] {
            world.map(&mut image);
            handle.set(image, TextureOptions::NEAREST);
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
        let floor_y = room.bottom() - 4.0 * px;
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
        if px >= 0.65 {
            for chamber in scene
                .audience
                .into_iter()
                .chain([scene.throne_hall, scene.storage])
            {
                let limit = if chamber == scene.storage {
                    super::gold::alcove(scene).left()
                } else {
                    chamber.right()
                };
                let width = limit - chamber.left();
                if width < 35.0 * px {
                    continue;
                }
                let scale = (width / (100.0 * px)).clamp(0.55, 1.0);
                for fraction in [0.25, 0.75] {
                    let x = chamber.left() + width * fraction;
                    let at = pos2(x, room.top() + 11.0 * px * scale);
                    sprites.glow(painter, at, 15.0 * px * scale, rgb(0xcda66c), 0.12);
                    ornament(
                        painter,
                        &self.chandelier,
                        pos2(x, room.top()),
                        vec2(28.0, 18.0) * px * scale,
                    );
                }
                // Full-length woven hangings alternate with the recessed stone bays.
                // The treasury's rightmost alcove remains clear for its counters.
                let hangings: &[f32] = if chamber == scene.storage {
                    &[0.5]
                } else {
                    &[0.15, 0.85]
                };
                for fraction in hangings {
                    let x = chamber.left() + width * fraction;
                    if x + 8.0 * px < limit && width > 70.0 * px {
                        ornament(
                            painter,
                            &self.tapestry,
                            pos2(x, room.top() + 10.0 * px),
                            vec2(12.0, 24.0) * px,
                        );
                    }
                }
            }
        }

        // The King remains on the existing floor/interaction anchor. The shallow dais
        // and runner recede behind him, without moving the seat or any Audience slots.
        let king_x = scene.throne_hall.center().x;
        let seat_y = scene.throne_hall.bottom() - 0.8 * scene.court_cell() - 2.0 * px;
        let runner = Rect::from_min_max(
            pos2(king_x - 7.0 * px, seat_y),
            pos2(king_x + 7.0 * px, seat_y + 5.0 * px),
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
                painter.line_segment([shoulder, peak], Stroke::new(3.0 * px, rgb(0x65594e)));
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
            Stroke::new(px, rgb(0x302925)),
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
    let stroke = Stroke::new(px * 0.65, rgb(0x96836a));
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

fn ornament(painter: &Painter, texture: &TextureHandle, top: egui::Pos2, size: egui::Vec2) {
    painter.image(
        texture.id(),
        Rect::from_min_size(top - vec2(size.x / 2.0, 0.0), size),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

fn chandelier() -> ColorImage {
    let rows = [
        "               +               ",
        "               #               ",
        "               +               ",
        "              ###              ",
        "             #   #             ",
        "            #     #            ",
        "           #       #           ",
        "    f     #    f    #     f    ",
        "   f*f   #    f*f    #   f*f   ",
        "    w   #      w      #   w    ",
        "    w  #       w       #  w    ",
        "   +w+#       +w+       #+w+   ",
        "    +o#########o#########o+    ",
        "     +++++++++++++++++++++     ",
        "      ##               ##      ",
        "        ##           ##        ",
        "          #+++++++++#          ",
        "               o               ",
        "              +o+              ",
        "               +               ",
    ];
    let mut image = ColorImage::filled([31, rows.len()], Color32::TRANSPARENT);
    for (y, row) in rows.iter().enumerate() {
        for (x, pixel) in row.bytes().enumerate() {
            image[(x, y)] = match pixel {
                b'#' => rgb(0x554535),
                b'+' => rgb(0x98764a),
                b'o' => rgb(0xb18b52),
                b'w' => rgb(0xb9a17a),
                b'f' => rgb(0xb9894c),
                b'*' => rgb(0xe8c28b),
                _ => Color32::TRANSPARENT,
            };
        }
    }
    image
}

fn tapestry() -> ColorImage {
    let mut image = ColorImage::filled([18, 32], Color32::TRANSPARENT);
    for y in 0..32 {
        for x in 0..18 {
            let dx = (x as i32 - 8).abs();
            if y < 2 {
                image[(x, y)] = BRASS;
            } else if (2..16).contains(&x) && y < 31 - dx as usize / 2 {
                let shade = if x % 4 < 2 { 0x71333b } else { 0x622d36 };
                image[(x, y)] = rgb(shade);
                if x == 3 || x == 14 || y == 4 || y == 28 - dx as usize / 2 {
                    image[(x, y)] = rgb(0x97734c);
                }
                // A cut diamond and a mountain chevron, woven into the cloth.
                if dx + (y as i32 - 12).abs() == 4 || (y as i32 == 21 - dx && dx < 5) {
                    image[(x, y)] = rgb(0xb08b5a);
                }
            }
        }
    }
    image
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
                    (rgb(0x702f3a), weave + grain / 2)
                }
                Material::Wall | Material::Floor => {
                    let (w, h, base) = if matches!(material, Material::Wall) {
                        (32, 8, rgb(0x423a35))
                    } else {
                        (8, 4, rgb(0x62574c))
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
            if matches!(material, Material::Wall) {
                // Recessed, chamfered bays and fluted piers are part of the cached
                // masonry tile, rather than extra geometry rebuilt every frame.
                let bx = x % 64;
                let by = y % 64;
                let roof = 8 + 16usize.saturating_sub(bx).max(bx.saturating_sub(47));
                let inside = (7..57).contains(&bx) && (roof..46).contains(&by);
                if inside {
                    let border = !(10..54).contains(&bx) || by < roof + 2;
                    image[(x, y)] = if border {
                        rgb(if by == roof { 0x77634c } else { 0x574a3e })
                    } else {
                        image[(x, y)].lerp_to_gamma(Color32::BLACK, 0.22)
                    };
                    if matches!(bx, 11 | 52) && by > 19 {
                        image[(x, y)] = rgb(0x4d4036);
                    }
                }
                if by == 3 || by == 45 {
                    image[(x, y)] = rgb(0x63513e);
                }
                if by == 5 && (bx % 8 < 3) {
                    image[(x, y)] = rgb(0x867052);
                }
            }
        }
    }
    image
}
