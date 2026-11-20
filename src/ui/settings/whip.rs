//! The Whip section: its status and "Whip all stalled now", then the whip's settings.

use eframe::egui::{self, Color32, RichText};

use super::{SettingsPane, form};
use crate::ui::clan_view::format_age;
use crate::ui::icons;
use crate::ui::tokens::{Tone, space};
use crate::whip::{WhipSettings, WhipStatus};

const SEC: i64 = 1_000;
pub(super) const HOUR: i64 = 60 * 60 * SEC;
/// Longest abandon window the form offers: 30 days.
pub(super) const MAX_ABANDON_HOURS: i64 = 30 * 24;

/// The DRY RUN / LIVE / OFF badge next to the top bar's "Whip…" button.
pub fn mode_badge(ui: &mut egui::Ui, whip: &WhipSettings) {
    let (text, color) = if !whip.enabled {
        ("OFF", ui.visuals().weak_text_color())
    } else if whip.dry_run {
        ("DRY RUN", Color32::from_rgb(0xd0, 0x9a, 0x2a))
    } else {
        ("LIVE", Color32::from_rgb(0xd0, 0x40, 0x40))
    };
    ui.label(RichText::new(text).strong().small().color(color))
        .on_hover_text(match text {
            "LIVE" => "The whip sends nudges and notifications",
            "DRY RUN" => {
                "The whip only logs the nudges it would send; event forwarding to coordinators \
                 stays live"
            }
            _ => "The whip is disabled",
        });
}

/// Draws the section; returns whether "Whip all stalled now" was clicked.
pub(super) fn section(
    pane: &mut SettingsPane,
    ui: &mut egui::Ui,
    status: &WhipStatus,
    now_ms: i64,
) -> bool {
    let whip_now = status_view(ui, status, now_ms);
    ui.add_space(space::LG);
    let d = &mut pane.whip_draft;
    form::card(ui, "whip_mode", |ui| {
        form::toggle_row(ui, "Enabled", None, &mut d.enabled);
        form::toggle_row(
            ui,
            "Dry run",
            Some("Log nudges, send none."),
            &mut d.dry_run,
        )
        .on_hover_text("Event forwarding to coordinators stays live in dry run");
    });
    if d.enabled && !d.dry_run {
        form::callout(
            ui,
            Tone::Warning,
            "Live: nudges are sent to agents on the bus and typed into idle terminals.",
        );
    }
    form::group(ui, "Timing");
    form::card(ui, "whip_timing", |ui| {
        secs_row(
            ui,
            "Stall threshold",
            Some("Silence before a dwarf counts as stalled."),
            &mut d.threshold_ms,
        );
        secs_row(ui, "Nudge cooldown", None, &mut d.cooldown_ms);
        secs_row(ui, "Maximum repeat cooldown", None, &mut d.max_cooldown_ms);
        secs_row(ui, "Tick every", None, &mut d.tick_ms);
        hours_row(ui, "Leave runs alone after", &mut d.abandon_after_ms).on_hover_text(
            "A Run with no activity (bus messages, task changes, worker progress) \
             for this long is abandoned and never nudged",
        );
    });
    form::group(ui, "Escalation");
    form::card(ui, "whip_escalation", |ui| {
        form::row(ui, "Clear ticks before recovery", None, |ui| {
            form::unit_field(ui, &mut d.recovery_ticks, 0..=60, "")
        });
        form::row(ui, "Nudges before escalating", None, |ui| {
            form::unit_field(ui, &mut d.max_nudges, 0..=20, "")
        });
        form::toggle_row(
            ui,
            "Notify me",
            Some("On escalation and long needs-input waits."),
            &mut d.notify,
        );
    });
    form::note(ui, "The action log is in the sidebar's Whip section.");
    whip_now
}

/// A duration setting edited in whole seconds.
fn secs_row(ui: &mut egui::Ui, label: &str, help: Option<&str>, ms: &mut i64) {
    form::row(ui, label, help, |ui| {
        let mut secs = *ms / SEC;
        if form::unit_field(ui, &mut secs, 1..=24 * 60 * 60, "s") {
            *ms = secs * SEC;
        }
    });
}

/// A duration setting edited in whole hours. A value that is not a whole number of hours (set
/// in the file) is kept until the field is edited.
fn hours_row(ui: &mut egui::Ui, label: &str, ms: &mut i64) -> egui::Response {
    form::row(ui, label, None, |ui| {
        let mut hours = (*ms + HOUR - 1) / HOUR;
        if form::unit_field(ui, &mut hours, 1..=MAX_ABANDON_HOURS, "h") {
            *ms = hours * HOUR;
        }
    })
    .response
}

/// The settings file's own checks plus the form's: the abandon window must be longer than the
/// stall threshold, or nothing could ever stall before being abandoned.
pub(super) fn validate_draft(draft: &WhipSettings) -> Result<(), String> {
    draft.validate()?;
    if draft.abandon_after_ms <= draft.threshold_ms {
        return Err(format!(
            "abandon window ({}) must be longer than the stall threshold ({})",
            format_age(draft.abandon_after_ms),
            format_age(draft.threshold_ms)
        ));
    }
    if draft.abandon_after_ms > MAX_ABANDON_HOURS * HOUR {
        return Err(format!(
            "abandon window must be at most {MAX_ABANDON_HOURS} h"
        ));
    }
    Ok(())
}

/// The whip's live status and "Whip all stalled now"; returns whether that was clicked.
fn status_view(ui: &mut egui::Ui, status: &WhipStatus, now_ms: i64) -> bool {
    let lead = match status.last_tick_ms {
        Some(t) => format!("Last tick {} ago", format_age(now_ms - t)),
        None => "Waiting for the first tick".to_owned(),
    };
    let rest = format!(
        "·  {} stall findings  ·  {} actions logged",
        status.findings, status.actions_logged
    );
    let mut clicked = false;
    form::status_line(ui, Some(Tone::Info), &lead, &rest, |ui| {
        clicked = form::action("Whip all stalled now")
            .icon(icons::LIGHTNING)
            .show(ui)
            .on_hover_text(
                "Run a whip pass now instead of waiting for the next tick. Threshold, cooldown \
                 and dry-run apply as usual.",
            )
            .clicked();
    });
    if !status.escalated.is_empty() {
        let list: Vec<&str> = status.escalated.iter().map(String::as_str).collect();
        form::callout(ui, Tone::Danger, &format!("Escalated: {}", list.join(", ")));
    }
    clicked
}
