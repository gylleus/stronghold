//! Graveyard cutouts use the same texels, ink, palette mapping and texture cache as the hold.
use super::Form;
use crate::ui::farm::world::{
    Canvas, GOLD, INK, IRON, LIGHT, Prop, STONE, STONE_DARK, STONE_LIGHT, WOOD, WOOD_DARK,
    WOOD_LIGHT, pts, rgb,
};

/// Only visible state belongs in the texture key; burial motion moves the cached sprite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StoneArt {
    pub form: Form,
    pub variation: u8,
    pub cracked: bool,
    pub quill: bool,
    pub lantern: bool,
    pub lit: bool,
    pub more: bool,
}

const MOSS: eframe::egui::Color32 = rgb(0x687447);
const MOSS_DARK: eframe::egui::Color32 = rgb(0x414e38);

pub(in crate::ui::farm) fn draw(c: &mut Canvas, prop: Prop) {
    match prop {
        Prop::Graveyard => garden(c),
        Prop::Gravestone(stone) => headstone(c, stone),
        Prop::GraveMound => {
            c.paint(
                pts(&[(0.0, 4.0), (2.0, 2.0), (6.0, 1.0), (9.0, 2.0), (12.0, 4.0)]),
                WOOD_DARK,
            );
            c.detail(3.0, 2.0, 4.0, 1.0, WOOD);
            c.detail(7.0, 3.0, 2.0, 1.0, WOOD_LIGHT);
        }
        _ => unreachable!(),
    }
}

fn garden(c: &mut Canvas) {
    // A bare mountain ash behind the plot. The branches stay below the plot's sky line.
    for (a, b, r) in [
        ((79.0, 26.0), (78.0, 7.0), 1.5),
        ((78.0, 13.0), (71.0, 8.0), 1.0),
        ((71.0, 8.0), (70.0, 3.0), 0.6),
        ((78.0, 10.0), (83.0, 5.0), 1.0),
        ((83.0, 5.0), (88.0, 4.0), 0.6),
        ((78.0, 8.0), (76.0, 2.0), 0.6),
        ((73.0, 10.0), (67.0, 10.0), 0.6),
    ] {
        c.line(a, b, r + 0.6, INK);
        c.line(a, b, r, WOOD_DARK);
    }
    c.detail(77.0, 12.0, 1.0, 10.0, WOOD);
    // Low coursed masonry, capped with iron railings; the open gate is at the right.
    c.rect(1.0, 25.0, 87.0, 4.0, STONE_DARK);
    for row in 0..2 {
        for brick in 0..11 {
            let x = 2.0 + brick as f32 * 8.0 + (row % 2) as f32 * 3.0;
            if x + 6.0 < 88.0 {
                c.detail(x, 25.0 + row as f32 * 2.0, 6.0, 1.0, STONE);
            }
        }
    }
    c.detail(1.0, 24.0, 87.0, 1.0, STONE_LIGHT);
    c.rect(2.0, 21.0, 85.0, 1.0, IRON);
    for x in (3..88).step_by(5) {
        let x = x as f32;
        c.detail(x, 18.0, 1.0, 6.0, INK);
        c.detail(x, 19.0, 1.0, 2.0, IRON);
    }
    for x in [1.0, 87.0] {
        c.rect(x, 20.0, 3.0, 9.0, STONE);
        c.rect(x - 1.0, 19.0, 5.0, 2.0, STONE_LIGHT);
        c.detail(x, 22.0, 1.0, 6.0, STONE_LIGHT);
    }
    // The gate stands ajar, with a worn stone threshold and a warm lamp on its pier.
    c.line((95.0, 22.0), (92.0, 24.0), 0.6, IRON);
    c.line((95.0, 26.0), (92.0, 28.0), 0.6, IRON);
    c.detail(94.0, 21.0, 1.0, 7.0, INK);
    c.detail(90.0, 29.0, 6.0, 1.0, STONE_LIGHT);
    lantern(c, 88.0, 14.0);
    // Broken turf, lichen and flat stones tie the enclosure into the alpine ground.
    for i in 0..24 {
        let x = ((i * 17 + 5) % 87) as f32;
        c.detail(
            x,
            28.0 + (i % 2) as f32,
            2.0,
            1.0,
            if i % 3 == 0 { STONE } else { MOSS_DARK },
        );
    }
    for x in [5.0, 29.0, 57.0, 82.0] {
        c.detail(x, 26.0, 2.0, 2.0, MOSS);
        c.detail(x + 2.0, 28.0, 2.0, 1.0, MOSS_DARK);
    }
}

fn headstone(c: &mut Canvas, s: StoneArt) {
    let h = s.form.height(u64::from(s.variation));
    let top = 23.0 - h;
    let face = if s.lit { LIGHT } else { STONE_LIGHT };
    let bevel = rgb(0xb4b6a7);
    match s.form {
        Form::Slab => {
            c.cut(
                pts(&[
                    (2.0, 22.0),
                    (2.0, top + 3.0),
                    (4.0, top + 1.0),
                    (8.0, top + 1.0),
                    (10.0, top + 3.0),
                    (10.0, 22.0),
                ]),
                face,
            );
            c.detail(3.0, top + 4.0, 1.0, h - 6.0, bevel);
            c.detail(9.0, top + 4.0, 1.0, h - 5.0, STONE);
            c.detail(4.0, top + 2.0, 4.0, 1.0, bevel);
            if !s.more {
                c.detail(5.0, top + 5.0, 3.0, 1.0, STONE_DARK);
                c.detail(4.0, top + 7.0, 4.0, 1.0, STONE);
                c.detail(5.0, top + 9.0, 2.0, 1.0, STONE);
            }
        }
        Form::Cross => {
            c.cut(
                pts(&[
                    (4.0, 22.0),
                    (4.0, top + 7.0),
                    (2.0, top + 7.0),
                    (2.0, top + 4.0),
                    (4.0, top + 4.0),
                    (4.0, top),
                    (7.0, top),
                    (7.0, top + 4.0),
                    (10.0, top + 4.0),
                    (10.0, top + 7.0),
                    (7.0, top + 7.0),
                    (7.0, 22.0),
                ]),
                face,
            );
            c.detail(4.0, top + 1.0, 1.0, h - 2.0, bevel);
            c.detail(2.0, top + 4.0, 7.0, 1.0, bevel);
            c.detail(6.0, top + 8.0, 1.0, h - 9.0, STONE);
            c.detail(5.0, top + 5.0, 1.0, 1.0, STONE_DARK);
        }
        Form::Rune => {
            c.cut(
                pts(&[
                    (2.0, 22.0),
                    (1.0, top + 5.0),
                    (4.0, top),
                    (7.0, top + 1.0),
                    (10.0, top + 5.0),
                    (9.0, 22.0),
                ]),
                face,
            );
            c.paint(
                pts(&[
                    (7.0, top + 1.0),
                    (10.0, top + 5.0),
                    (9.0, 22.0),
                    (8.0, 21.0),
                ]),
                STONE,
            );
            c.line((3.0, top + 5.0), (4.0, top + 2.0), 0.5, bevel);
            c.line((5.0, top + 4.0), (5.0, top + 10.0), 0.5, STONE_DARK);
            c.line((5.0, top + 4.0), (7.0, top + 6.0), 0.5, STONE_DARK);
            c.line((7.0, top + 6.0), (5.0, top + 8.0), 0.5, STONE_DARK);
        }
    }
    c.rect(2.0, 22.0, 8.0, 1.0, STONE);
    c.detail(2.0, 21.0, 3.0, 1.0, bevel);
    c.detail(3.0, 20.0, 2.0, 2.0, MOSS);
    c.detail(7.0, 22.0, 2.0, 1.0, MOSS_DARK);
    if s.cracked {
        for (a, b) in [
            ((7.0, top), (5.0, top + 4.0)),
            ((5.0, top + 4.0), (7.0, top + 7.0)),
            ((7.0, top + 7.0), (6.0, top + 11.0)),
        ] {
            c.line((a.0 + 1.0, a.1), (b.0 + 1.0, b.1), 0.5, bevel);
            c.line(a, b, 0.6, INK);
        }
    }
    if s.quill {
        c.line((7.0, top + 6.0), (9.0, top - 2.0), 0.8, LIGHT);
        c.line((7.0, top + 7.0), (9.0, top - 1.0), 0.3, WOOD_DARK);
    }
    if s.lantern {
        lantern(c, 9.0, top - 2.0);
    }
}

fn lantern(c: &mut Canvas, x: f32, y: f32) {
    c.rect(x - 1.0, y, 3.0, 4.0, IRON);
    c.detail(x, y + 1.0, 1.0, 2.0, LIGHT);
    c.detail(x + 1.0, y + 1.0, 1.0, 2.0, GOLD);
    c.detail(x, y - 1.0, 1.0, 1.0, IRON);
}
