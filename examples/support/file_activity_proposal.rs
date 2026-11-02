//! Static proposal art only: no activity ingestion, timers, or application behavior.
//! `--file-proposal seam|tablets --proposal-event read|search|write|still`.
use eframe::egui::{self, Color32, Rect, Shape, Stroke, pos2, vec2};
use stronghold::model::ClanSnapshot;
use stronghold::ui::clan_view::ClanView;
use stronghold::ui::farm::layout::{FarmInput, Spot, layout};

pub fn fixture(snapshot: &mut ClanSnapshot) {
    if std::env::args().any(|a| a == "--file-proposal") {
        for (run, name) in snapshot
            .runs
            .iter_mut()
            .zip(["myrstack", "depict", "dotfiles"])
        {
            run.objective = Some(name.to_owned());
        }
    }
}

pub fn paint(ui: &egui::Ui, mut rect: Rect, snapshot: &ClanSnapshot, clan: &ClanView) {
    let args: Vec<_> = std::env::args().collect();
    let value = |key| {
        args.iter()
            .position(|a| a == key)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    let Some(entity) = value("--file-proposal") else {
        return;
    };
    let event = value("--proposal-event").unwrap_or("read");
    // Reuse the real farm painter's clip below the view controls. Guessing the
    // toolbar height can change small-pane room packing at a scale boundary.
    let clip = ui.ctx().graphics(|graphics| {
        graphics.get(ui.layer_id()).and_then(|list| {
            list.all_entries()
                .map(|shape| shape.clip_rect)
                .filter(|clip| {
                    clip.top() > rect.top()
                        && (clip.width() - rect.width()).abs() < 1.0
                        && (clip.bottom() - rect.bottom()).abs() < 1.0
                })
                .max_by(|a, b| a.height().total_cmp(&b.height()))
        })
    });
    let Some(clip) = clip else { return };
    rect = clip;
    let scene = layout(
        &FarmInput {
            snapshot,
            attention: &[],
            hidden: clan.hidden(),
            pr_ready: clan.pr_ready(),
            building: clan.building(),
            now_ms: 0,
        },
        rect,
    );
    let p = ui.painter_at(rect);
    let ink = Color32::from_rgb(44, 42, 38);
    let stone = Color32::from_rgb(119, 119, 105);
    let pale = Color32::from_rgb(163, 175, 154);
    let read = Color32::from_rgb(145, 192, 184);
    let write = Color32::from_rgb(245, 198, 104);
    for (index, tunnel) in scene.tunnels.iter().enumerate() {
        let dwarves: Vec<_> = scene
            .dwarves
            .iter()
            .filter(|d| matches!(&d.spot, Spot::Chamber(key, _) if key == &tunnel.key))
            .collect();
        let Some(first) = dwarves.first() else {
            continue;
        };
        let a = scene.cell();
        let compact = rect.width() < 640.0;
        let k = if compact {
            (scene.px * 0.3).clamp(0.2, 0.45)
        } else {
            scene.px.clamp(0.65, 2.0)
        };
        let foot = if compact {
            pos2(tunnel.chamber.center().x, tunnel.chamber.top() + 0.45 * a)
        } else {
            pos2(tunnel.chamber.left() + 2.35 * a, first.pos.y + 0.4 * a)
        };
        let at = |x, y| foot + vec2(x, y) * k;
        let block = |x, y, w, h, color| {
            p.rect_filled(Rect::from_min_size(at(x, y), vec2(w, h) * k), 0.0, color);
        };
        if entity == "tablets" {
            block(-11.0, -3.0, 24.0, 3.0, ink);
            block(-10.0, -15.0, 3.0, 15.0, Color32::from_rgb(99, 76, 50));
            block(9.0, -15.0, 3.0, 15.0, Color32::from_rgb(99, 76, 50));
            for row in 0..3 {
                let y = -6.0 - row as f32 * 5.0;
                block(-8.0, y, 17.0, 4.0, stone);
                block(-7.0, y, 15.0, 1.0, pale);
                block(-4.0, y + 2.0, 7.0, 0.7, ink);
            }
        } else {
            p.add(Shape::convex_polygon(
                vec![
                    at(-13.0, 0.0),
                    at(-13.0, -13.0),
                    at(-7.0, -20.0),
                    at(6.0, -21.0),
                    at(13.0, -12.0),
                    at(12.0, 0.0),
                ],
                stone,
                Stroke::new(k, ink),
            ));
            for (x, y) in [(-7.0, -12.0), (-2.0, -15.0), (3.0, -10.0), (6.0, -6.0)] {
                block(x, y, 3.0, 2.0, pale);
                block(x + 2.0, y - 2.0, 1.0, 3.0, pale);
            }
        }
        // Only one room is active; all dwarves there share this one destination.
        if index != 0 {
            continue;
        }
        let source = at(5.0, -11.0);
        let actor = if event == "read" || event == "search" {
            dwarves.last().unwrap()
        } else {
            first
        };
        let target = actor.pos + vec2(-0.25 * a, -0.1 * a);
        if compact && (event == "read" || event == "search") {
            p.rect_filled(Rect::from_center_size(source, vec2(2.0, 1.0)), 0.0, read);
        } else if event == "read" || event == "search" {
            let delta = target - source;
            let t = 0.55;
            p.line_segment(
                [
                    source + delta * t - delta.normalized() * 8.0 * k,
                    source + delta * t,
                ],
                Stroke::new(k, read.gamma_multiply(0.55)),
            );
            p.rect_filled(
                Rect::from_center_size(source + delta * t, vec2(2.2, 2.2) * k),
                0.0,
                read,
            );
            if event == "search" {
                p.line_segment([at(-8.0, -13.0), at(7.0, -13.0)], Stroke::new(k, read));
            }
        } else {
            // A completed write: an amber cut and two stationary glints are readable
            // even in the reduced-motion concept, without relying on travel alone.
            if compact || event == "still" {
                p.rect_filled(Rect::from_center_size(target, vec2(3.0, 1.3)), 0.0, write);
            }
            p.line_segment(
                [at(-7.0, -8.0), at(6.0, -10.0)],
                Stroke::new((2.0 * k).max(1.3), write),
            );
            for (x, y) in [(4.0, -16.0), (12.0, -9.0)] {
                p.line_segment([at(x - 2.0, y), at(x + 2.0, y)], Stroke::new(k, write));
                p.line_segment([at(x, y - 2.0), at(x, y + 2.0)], Stroke::new(k, write));
            }
            if event != "still" && !compact {
                let delta = source - target;
                p.line_segment(
                    [source - delta.normalized() * 8.0 * k, source],
                    Stroke::new(1.5 * k, write.gamma_multiply(0.7)),
                );
                p.circle_filled(source, 2.0 * k, write);
            }
        }
    }
    let caption = format!("PROPOSAL · {entity} · {event} · one object per tunnel");
    let label = Rect::from_min_size(
        rect.left_bottom() - vec2(0.0, 24.0),
        vec2(rect.width(), 24.0),
    );
    p.rect_filled(label, 0.0, Color32::from_black_alpha(185));
    p.text(
        label.center(),
        egui::Align2::CENTER_CENTER,
        caption,
        egui::FontId::proportional(12.0),
        Color32::WHITE,
    );
}
