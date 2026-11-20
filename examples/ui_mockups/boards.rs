//! Before/after boards: the current UI (from the audit captures) next to both directions.

use super::capture::Gpu;
use super::kit;
use super::tokens::{self, Direction, Tokens, Weight, radius, space, ty};
use eframe::egui::{self, Align2, CornerRadius, Rect, Stroke, StrokeKind, pos2, vec2};

struct Board {
    name: &'static str,
    title: &'static str,
    /// Before image path relative to the audit dir (`{theme}` substituted), or a repo path.
    before: &'static str,
    /// The mockup view name.
    after: &'static str,
    columns: usize,
}

const BOARDS: [Board; 5] = [
    Board {
        name: "king-chat",
        title: "King chat",
        before: "king-chat-{theme}.png",
        after: "king-chat",
        columns: 3,
    },
    Board {
        name: "attention",
        title: "Reports & attention",
        before: "attention-{theme}.png",
        after: "attention",
        columns: 3,
    },
    Board {
        name: "terminal",
        title: "Dwarf pane with a prompt card",
        before: "terminal-prompt-{theme}.png",
        after: "terminal",
        columns: 3,
    },
    Board {
        name: "settings",
        title: "Settings · Whip",
        before: "settings-whip-{theme}.png",
        after: "settings",
        columns: 3,
    },
    Board {
        name: "shell",
        title: "Main window",
        before: "@docs/assets/tests/popout-windows/main-after-pop.png",
        after: "shell",
        columns: 2,
    },
];

fn load(ctx: &egui::Context, path: &str) -> Option<egui::TextureHandle> {
    let mut img = image::open(path).ok()?.to_rgba8();
    // Textures loaded before the first frame are capped at 2048 px a side.
    let max = img.width().max(img.height());
    if max > 2048 {
        let k = 2048.0 / max as f32;
        img = image::imageops::resize(
            &img,
            (img.width() as f32 * k) as u32,
            (img.height() as f32 * k) as u32,
            image::imageops::FilterType::Lanczos3,
        );
    }
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(path, color, egui::TextureOptions::LINEAR))
}

/// Renders `OUT/boards/<name>-<theme>.png` from `audit` (before) and `out` (after).
pub fn render(gpu: &Gpu, audit: &str, out: &str) {
    let dir = format!("{out}/boards");
    std::fs::create_dir_all(&dir).unwrap();
    let repo = env!("CARGO_MANIFEST_DIR");
    for board in &BOARDS {
        for dark in [true, false] {
            let theme = if dark { "dark" } else { "light" };
            let before_path = match board.before.strip_prefix('@') {
                Some(p) => format!("{repo}/{p}"),
                None => format!("{audit}/{}", board.before.replace("{theme}", theme)),
            };
            if board.before.starts_with('@') && !dark {
                continue;
            }
            let t = Tokens::new(Direction::Graphite, dark);
            let ctx = egui::Context::default();
            tokens::install(&ctx, &t);
            let Some(before) = load(&ctx, &before_path) else {
                eprintln!("skip {}: no {before_path}", board.name);
                continue;
            };
            let afters: Vec<_> = [Direction::Graphite, Direction::Forge]
                .iter()
                .map(|d| {
                    let p = format!("{out}/{}-{}-{theme}.png", board.after, d.slug());
                    (
                        d.name(),
                        load(&ctx, &p).unwrap_or_else(|| panic!("missing {p}")),
                    )
                })
                .collect();
            let mut panels = vec![("Today", before)];
            panels.extend(afters);
            let col_w = if board.columns == 3 { 560.0 } else { 900.0 };
            let gap = 28.0;
            let heights: Vec<f32> = panels
                .iter()
                .map(|(_, tex)| {
                    let s = tex.size_vec2();
                    col_w * s.y / s.x
                })
                .collect();
            let rows: Vec<Vec<usize>> = (0..panels.len())
                .collect::<Vec<_>>()
                .chunks(board.columns)
                .map(|c| c.to_vec())
                .collect();
            let row_h: Vec<f32> = rows
                .iter()
                .map(|r| r.iter().map(|&i| heights[i]).fold(0.0, f32::max))
                .collect();
            let width =
                48.0 * 2.0 + col_w * board.columns as f32 + gap * (board.columns - 1) as f32;
            let height = 96.0 + row_h.iter().map(|h| h + 40.0 + gap).sum::<f32>() + 24.0;
            let size = [width as u32, height as u32];
            let path = format!("{dir}/{}-{theme}.png", board.name);
            gpu.capture(&ctx, size, 1.5, 4, &path, |ui| {
                let rect = ui.max_rect();
                let p = ui.painter();
                p.rect_filled(rect, 0, t.p.canvas);
                let mut job_pos = pos2(48.0, 36.0);
                let title = kit::galley(ui, board.title, ty::DISPLAY, t.p.text);
                let tw = title.size().x;
                p.galley(job_pos, title, t.p.text);
                job_pos.x += tw + space::LG;
                let sub = kit::galley(
                    ui,
                    &format!("Current UI vs proposal · {theme}"),
                    ty::UI,
                    t.p.text_tertiary,
                );
                p.galley(job_pos + vec2(0.0, 6.0), sub, t.p.text);
                let mut y = 96.0;
                for (r, row) in rows.iter().enumerate() {
                    for (c, &i) in row.iter().enumerate() {
                        let x = 48.0 + c as f32 * (col_w + gap);
                        let (label, tex) = &panels[i];
                        let head = if i == 0 {
                            "Today".to_owned()
                        } else {
                            format!("Proposal · {label}")
                        };
                        p.text(
                            pos2(x, y + 10.0),
                            Align2::LEFT_CENTER,
                            head,
                            ty::LABEL.weight(Weight::Semibold).id(),
                            if i == 0 { t.p.text_secondary } else { t.p.text },
                        );
                        let img = Rect::from_min_size(pos2(x, y + 32.0), vec2(col_w, heights[i]));
                        p.add(
                            t.popover_shadow()
                                .as_shape(img, CornerRadius::same(radius::LG)),
                        );
                        egui::Image::new((tex.id(), img.size()))
                            .corner_radius(CornerRadius::same(radius::LG))
                            .paint_at(ui, img);
                        p.rect_stroke(
                            img,
                            CornerRadius::same(radius::LG),
                            Stroke::new(1.0, t.p.border),
                            StrokeKind::Outside,
                        );
                    }
                    y += row_h[r] + 40.0 + gap;
                }
            });
            println!("{path}");
        }
    }
}
