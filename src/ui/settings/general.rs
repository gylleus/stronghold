//! The General section: the interface colours, whether a spawn focuses the new dwarf, where
//! Stronghold keeps its files, the control socket, the build and the playbook, with links to the
//! docs.

use std::path::{Path, PathBuf};

use eframe::egui;

use super::voice::model_row;
use super::{ModelStatus, PaneOutput, SettingsPane, form};
use crate::ui::kit;
use crate::ui::tokens::{self, Direction, Tone, space, ty};

/// Facts the General section shows; the app gathers them while the window is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralInfo {
    pub data_dir: PathBuf,
    pub socket_path: PathBuf,
    /// The control API is serving on `socket_path`.
    pub socket_listening: bool,
    pub version: &'static str,
    /// Git commit the binary was built from, when the build recorded it.
    pub commit: Option<&'static str>,
    /// The playbook dir, or why none was found.
    pub playbook_dir: Result<PathBuf, String>,
    /// The playbook's current version (`1b0b685 (clean) · hash 3f9a1c2`).
    pub playbook_version: Option<String>,
}

/// The suggested replies' model, for the General section.
#[derive(Debug, Clone, Default)]
pub struct ReplyStatus {
    /// Model files to choose from.
    pub models: Vec<String>,
    /// The chosen one's state.
    pub model: ModelStatus,
    /// Bytes its download fetches; 0 when there is nothing to fetch.
    pub to_download: u64,
}

impl GeneralInfo {
    /// Version and commit of this build.
    pub fn build() -> (&'static str, Option<&'static str>) {
        (
            env!("CARGO_PKG_VERSION"),
            option_env!("STRONGHOLD_GIT_COMMIT").filter(|c| !c.is_empty()),
        )
    }
}

pub const FOCUS_NEW_LABEL: &str = "Focus new dwarves when they're spawned";

/// Docs shipped in the source tree: `(title, path relative to the crate root)`.
pub const DOCS: &[(&str, &str)] = &[
    ("README", "README.md"),
    ("Plan / spec", "PLAN.md"),
    ("Control API", "docs/control-api.md"),
    ("MCP tools", "docs/mcp.md"),
];

/// Draws the section. Everything but the name saves at once; the name waits for Save.
pub(super) fn section(
    pane: &mut SettingsPane,
    ui: &mut egui::Ui,
    info: &GeneralInfo,
    replies: &ReplyStatus,
    out: &mut PaneOutput,
) {
    let a = &pane.applied;
    let mut palette = a.interface_palette;
    let mut show = !a.hide_plain_terminals;
    let mut spawn = a.spawn.clone();
    let mut suggest = a.suggest.clone();
    form::card(ui, "general_look", |ui| {
        form::row(ui, "Interface colours", Some(palette.description()), |ui| {
            let items = Direction::ALL.map(|d| (d, d.name()));
            kit::select(ui, "interface_palette", 150.0, &mut palette, &items);
        })
        .response
        .on_hover_text(
            "Saved immediately. Art → Palette recolours the hold's pixel art separately.",
        );
        form::toggle_row(ui, "Show plain terminals", None, &mut show).on_hover_text(
            "Show known shell processes as small lanterns in the hold. They are not dwarves.",
        );
    });
    form::group(ui, "You");
    form::card(ui, "general_you", |ui| {
        let draft = &mut pane.user_draft;
        let account = crate::user::name();
        form::row(ui, "Your name", None, |ui| {
            kit::field(draft, &account)
                .width(160.0)
                .show(ui)
                .on_hover_text(
                    "What the King, the Envoy, the playbook and agents call you. Empty: the first \
                 word of your macOS account's full name. Sessions already running keep the \
                 name they started with.",
                );
        });
    });
    form::group(ui, "Spawning");
    form::card(ui, "general_spawn", |ui| spawn_preferences(ui, &mut spawn));
    spawn_notes(ui, &spawn);
    form::group(ui, "Suggested replies");
    form::card(ui, "general_replies", |ui| {
        out.download_replies |= suggested_replies(ui, &mut suggest, replies);
    });
    if let ModelStatus::Failed(err) = &replies.model {
        form::callout(ui, Tone::Danger, &format!("Reply model: failed: {err}"));
    }
    form::note(
        ui,
        "Downloaded only when you ask. It runs on this Mac. To use another model, put its .gguf \
         file in the data dir's reply-models folder.",
    );
    let a = &pane.applied;
    if palette != a.interface_palette
        || show == a.hide_plain_terminals
        || spawn != a.spawn
        || suggest != a.suggest
    {
        let mut next = a.clone();
        next.interface_palette = palette;
        next.hide_plain_terminals = !show;
        next.spawn = spawn;
        next.suggest = suggest;
        pane.commit(next);
    }
    form::group(ui, "About");
    form::card(ui, "general_about", |ui| about(ui, info, pane.path()));
    form::group(ui, "Docs");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    form::card(ui, "general_docs", |ui| {
        form::block(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = space::XL;
                for (title, rel) in DOCS {
                    let path = root.join(rel);
                    if path.is_file() {
                        ui.hyperlink_to(*title, format!("file://{}", path.display()));
                    }
                }
            });
        });
    });
}

/// Returns whether the model's download was asked for.
fn suggested_replies(
    ui: &mut egui::Ui,
    settings: &mut crate::suggest::Settings,
    status: &ReplyStatus,
) -> bool {
    form::toggle_row(
        ui,
        "Suggest replies to dwarves",
        Some("When a dwarf asks something, Tab in an empty reply box takes the suggestion"),
        &mut settings.enabled,
    );
    form::row(ui, "Model", None, |ui| {
        let name = |file: &str| file.trim_end_matches(".gguf").to_owned();
        let mut options: Vec<(String, String)> = status
            .models
            .iter()
            .map(|file| (file.clone(), name(file)))
            .collect();
        // One set in the file stays shown.
        if !status.models.contains(&settings.model) {
            options.push((settings.model.clone(), name(&settings.model)));
        }
        let groups = [("", options.as_slice())];
        kit::select_groups(ui, "reply_model", 280.0, &mut settings.model, &groups, "");
    });
    let label = format!("Download ({:.1} GB)", status.to_download as f64 / 1e9);
    form::row(ui, "Status", None, |ui| {
        if status.model == ModelStatus::Missing && status.to_download == 0 {
            form::value(ui, "The file is not in reply-models");
            return false;
        }
        model_row(ui, &status.model, &label)
    })
    .inner
}

/// Paths, the control socket, the build and the playbook.
fn about(ui: &mut egui::Ui, info: &GeneralInfo, settings_path: Option<&Path>) {
    path_row(ui, "Data dir", |ui| path_label(ui, &info.data_dir));
    path_row(ui, "Control socket", |ui| {
        path_label(ui, &info.socket_path);
        if info.socket_listening {
            kit::pill(ui, Tone::Success, true, "Listening");
        } else {
            kit::pill(ui, Tone::Danger, true, "Not listening");
            form::hint(ui, "Another Stronghold may hold it; see the log.");
        }
    });
    path_row(ui, "Settings file", |ui| match settings_path {
        Some(p) => path_label(ui, p),
        None => {
            form::hint(ui, "none (no config directory)");
        }
    });
    form::row(ui, "Version", None, |ui| {
        let version = match info.commit {
            Some(commit) => format!("{} ({commit})", info.version),
            None => info.version.to_owned(),
        };
        form::value(ui, &version);
    });
    path_row(ui, "Playbook", |ui| {
        match &info.playbook_dir {
            Ok(dir) => path_label(ui, dir),
            Err(e) => {
                kit::pill(ui, Tone::Danger, true, "Not found");
                form::hint(ui, e);
            }
        }
        if let Some(version) = &info.playbook_version {
            form::hint(ui, version);
        }
    });
}

/// A titled row whose value (a path, with its state) sits under the title, full width.
fn path_row(ui: &mut egui::Ui, title: &str, value: impl FnOnce(&mut egui::Ui)) {
    let t = tokens::of(ui);
    form::block(ui, |ui| {
        ui.spacing_mut().item_spacing.y = space::XS;
        kit::text_line(ui, title, ty::LABEL, t.p.text);
        value(ui);
    });
}

/// Spawn preferences, also usable in the static screenshot example.
pub fn spawn_preferences(ui: &mut egui::Ui, settings: &mut crate::spawn::SpawnSettings) {
    form::toggle_row(ui, FOCUS_NEW_LABEL, None, &mut settings.focus_new).on_hover_text(
        "Select and pan to a new dwarf's node once it appears, keeping the current zoom. \
         Off: spawns leave the selection and the view alone.",
    );
    let mut enabled = settings.claude_weekly_threshold.is_some();
    if form::toggle_row(
        ui,
        "Use cheaper defaults when Claude weekly quota is high",
        None,
        &mut enabled,
    )
    .changed()
    {
        settings.claude_weekly_threshold = enabled.then_some(80);
    }
    if let Some(threshold) = &mut settings.claude_weekly_threshold {
        form::row(
            ui,
            "At or above",
            Some("Claude weekly: Codex workers, Sonnet coordinators"),
            |ui| form::unit_field(ui, threshold, 1..=100, "%"),
        );
    }
}

/// What the spawn preferences leave to other settings.
fn spawn_notes(ui: &mut egui::Ui, settings: &crate::spawn::SpawnSettings) {
    form::note(ui, "Default agent, model and effort: King → Dwarves.");
    if settings.claude_weekly_threshold.is_some() {
        form::note(
            ui,
            "With Claude as the default, coordinators use medium effort. With Codex as the \
             default, workers and coordinators stay on Codex. Explicit choices win.",
        );
    }
}

/// A path in monospace that can be selected and copied.
fn path_label(ui: &mut egui::Ui, path: &Path) {
    let t = tokens::of(ui);
    ui.add(
        egui::Label::new(
            egui::RichText::new(path.display().to_string())
                .font(ty::MONO_SMALL.resolve(ui.ctx()))
                .color(t.p.text_secondary),
        )
        .selectable(true)
        .wrap(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reply_model_downloads_only_from_its_button() {
        let status = ReplyStatus {
            models: vec!["other.gguf".into()],
            model: ModelStatus::Missing,
            to_download: 2_514_170_721,
        };
        let mut settings = crate::suggest::Settings::default();
        let mut asked = false;
        crate::ui::test_util::click_label("Download (2.5 GB)", |ui| {
            asked |= suggested_replies(ui, &mut settings, &status);
        });
        assert!(asked);
        assert_eq!(settings, crate::suggest::Settings::default());
    }
}
