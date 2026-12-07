//! The mocked views. Each fills the whole screen it is given.

mod chat;
mod common;
mod reports;
mod settings;
mod sheet;
mod shell;
mod terminal;

use eframe::egui;
use stronghold::ui::tokens::Tokens;

pub struct View {
    pub name: &'static str,
    pub size: [u32; 2],
    pub draw: fn(&mut egui::Ui, &Tokens, &mut State),
}

pub const ALL: [View; 6] = [
    View {
        name: "components",
        size: [1180, 900],
        draw: sheet::draw,
    },
    View {
        name: "king-chat",
        size: [560, 860],
        draw: chat::draw,
    },
    View {
        name: "attention",
        size: [560, 860],
        draw: reports::draw,
    },
    View {
        name: "settings",
        size: [900, 900],
        draw: settings::draw,
    },
    View {
        name: "terminal",
        size: [560, 860],
        draw: terminal::draw,
    },
    View {
        name: "shell",
        size: [1440, 900],
        draw: shell::draw,
    },
];

/// Per-capture state that must survive between frames (the hold's animation clock, caches).
pub struct State {
    pub hold: shell::Hold,
}

impl State {
    pub fn new(_t: &Tokens) -> Self {
        State {
            hold: shell::Hold::new(),
        }
    }
}

/// Paints the screen background and returns a child ui inset by `margin`.
pub fn screen(ui: &mut egui::Ui, fill: egui::Color32) -> egui::Rect {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, fill);
    rect
}
