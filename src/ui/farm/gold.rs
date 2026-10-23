//! Token spend is a hold object, using the same world coordinates and hover
//! transformation as the plain-terminal shelf. It never occupies a dwarf slot.
use super::{layout::Scene, sprites::Sprites, world};
use crate::claude::{TokenCounts, format_tokens};
use crate::spend::{Snapshot, today};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Ui, vec2};

/// Reserved beside the throne, outside every dwarf slot and the Ledger's room.
pub(super) const WIDTH: f32 = 36.0;

pub(super) fn alcove(scene: &Scene) -> Rect {
    Rect::from_min_size(
        scene.throne_hall.right_bottom() - vec2(0.0, 28.0) * scene.px,
        vec2(WIDTH, 28.0) * scene.px,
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
    let base = alcove(scene).center_bottom() + vec2(0.0, -4.0) * scene.px;
    Rect::from_min_max(
        base - vec2(11.0, 14.0) * scene.px,
        base + vec2(11.0, 1.0) * scene.px,
    )
}

pub(super) fn hit(scene: &Scene, p: Pos2) -> bool {
    let mut rect = area(scene);
    rect.min.y -= 6.0 * scene.px;
    rect.contains(p)
}

pub(super) fn paint(painter: &egui::Painter, sprites: &Sprites, scene: &Scene, spend: &Snapshot) {
    sprites.masonry(painter, alcove(scene));
    let date = today();
    let output = spend.days.get(&date).map_or(0, |d| d.tokens.output);
    let tiers = tier(output);
    let rect = area(scene);
    let px = scene.px;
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
        let scale = [0.0, 0.45, 0.65, 0.85, 1.0][tiers];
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
    let label = if spend.error.is_some() {
        "Spend !".into()
    } else if spend.scanning {
        format!("{} out…", format_tokens(output))
    } else {
        format!("{} out", format_tokens(output))
    };
    painter.text(
        rect.center_top(),
        Align2::CENTER_BOTTOM,
        label,
        FontId::proportional((3.2 * px).max(9.0)),
        Color32::from_rgb(255, 214, 83),
    );
}

fn breakdown(ui: &mut Ui, counts: &TokenCounts) {
    ui.label(format!(
        "Input {} · Output {} · Cache read {} · Cache write {}",
        counts.input, counts.output, counts.cache_read, counts.cache_creation
    ));
}

pub(super) fn details(ui: &mut Ui, spend: &Snapshot) {
    let date = today();
    ui.heading(format!("Today's gold · {date}"));
    ui.weak("Output tokens · all local Claude and Codex sessions · no dollar estimate");
    if spend.scanning {
        ui.label("Scanning transcripts — totals are still catching up.");
    }
    if let Some(error) = &spend.error {
        ui.colored_label(Color32::LIGHT_RED, error);
    }
    let day = spend.days.get(&date).cloned().unwrap_or_default();
    ui.label(format!(
        "{} output tokens · {} tokens including cache reads",
        day.tokens.output,
        day.tokens.total()
    ));
    breakdown(ui, &day.tokens);
    ui.separator();
    for (provider, counts) in &day.providers {
        ui.strong(provider);
        breakdown(ui, counts);
    }
    for (model, counts) in &day.models {
        ui.label(model);
        breakdown(ui, counts);
    }
    ui.separator();
    ui.strong("Top dwarves / sessions by output tokens");
    let mut agents: Vec<_> = day.agents.iter().collect();
    agents.sort_by(|a, b| b.1.output.cmp(&a.1.output).then_with(|| a.0.cmp(b.0)));
    for (id, counts) in agents.into_iter().take(8) {
        let name = spend.names.get(id).map_or(id.as_str(), String::as_str);
        ui.label(format!("{name}: {} output", counts.output))
            .on_hover_text(id);
        breakdown(ui, counts);
    }
    ui.separator();
    ui.strong("Previous days · output / all tokens");
    for (date, day) in spend.days.iter().rev().filter(|(d, _)| **d < date).take(7) {
        ui.label(format!(
            "{date}: {} / {}",
            day.tokens.output,
            day.tokens.total()
        ))
        .on_hover_text(day.tokens.breakdown());
    }
    ui.weak(
        "Transcript-reported usage. Unavailable or deleted source history cannot be recovered.",
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn pile_grows_at_documented_thresholds() {
        assert_eq!(
            [0, 1, 9_999, 10_000, 99_999, 100_000, 999_999, 1_000_000].map(super::tier),
            [0, 1, 1, 2, 2, 3, 3, 4]
        );
    }
}
