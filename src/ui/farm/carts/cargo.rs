//! Small pixel parcels, shared by the 2D painter and 3D billboards.
use crate::file_activity::Kind;
use eframe::egui::{Color32, Painter, Pos2, Rect, vec2};

#[derive(Clone, Copy)]
pub enum Cargo {
    Pickaxe,
    Sandwich,
    Beer,
    Gold,
    Diamond,
}

impl Cargo {
    pub fn for_event(kind: Kind, sequence: u64) -> Self {
        if kind == Kind::Write {
            [Self::Gold, Self::Diamond][sequence as usize % 2]
        } else {
            [Self::Pickaxe, Self::Sandwich, Self::Beer][sequence as usize % 3]
        }
    }

    fn pixels(self) -> [&'static str; 9] {
        match self {
            Self::Pickaxe => [
                "..####...",
                ".#SSSS#..",
                "#SS##SS#.",
                ".##w#SS#.",
                "..#w#.##.",
                "..#w#....",
                ".#w#.....",
                "#w#......",
                ".#.......",
            ],
            Self::Sandwich => [
                ".........",
                "..#####..",
                ".#bbbbB#.",
                "#bbbbBBB#",
                "#ggggggg#",
                "#rrrrrrr#",
                "#BBBBBBB#",
                ".#######.",
                ".........",
            ],
            Self::Beer => [
                ".fffff...",
                "fffffff..",
                ".#GGG###.",
                ".#GYG#S#.",
                ".#GYG#S#.",
                ".#GGG###.",
                ".#SSS#...",
                "..###....",
                ".........",
            ],
            Self::Gold => [
                ".........",
                ".........",
                "..#####..",
                ".#YYYYY#.",
                "#GGGGGYY#",
                "#GGGGGGG#",
                ".#######.",
                ".........",
                ".........",
            ],
            Self::Diamond => [
                ".........",
                "..#####..",
                ".#cfcCc#.",
                "#ccCfCCC#",
                ".#cCCd#..",
                "..#Cd#...",
                "...#d#...",
                "....#....",
                ".........",
            ],
        }
    }

    pub fn cells(self) -> impl Iterator<Item = (usize, usize, Color32)> {
        self.pixels().into_iter().enumerate().flat_map(|(y, row)| {
            row.bytes().enumerate().filter_map(move |(x, c)| {
                let rgb = match c {
                    b'#' => 0x302b28,
                    b'S' => 0xb2b9b5,
                    b'w' => 0xad7b43,
                    b'b' => 0xf0ce88,
                    b'B' => 0xbd8747,
                    b'g' => 0x7d9854,
                    b'r' => 0xb96043,
                    b'f' => 0xffedc5,
                    b'G' => 0xdca12c,
                    b'Y' => 0xffd875,
                    b'c' => 0xc9edf0,
                    b'C' => 0x73bbce,
                    b'd' => 0x477eaa,
                    _ => return None,
                };
                Some((
                    x,
                    y,
                    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8),
                ))
            })
        })
    }

    pub fn paint(self, painter: &Painter, center: Pos2, size: f32, alpha: f32) {
        let pixel = size / 9.0;
        let origin = center - vec2(size, size) * 0.5;
        for (x, y, color) in self.cells() {
            painter.rect_filled(
                Rect::from_min_size(
                    origin + vec2(x as f32, y as f32) * pixel,
                    vec2(pixel, pixel),
                ),
                0.0,
                color.gamma_multiply(alpha),
            );
        }
    }
}
