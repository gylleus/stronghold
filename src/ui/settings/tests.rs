use std::path::PathBuf;

use eframe::egui;

use super::whip::{HOUR, MAX_ABANDON_HOURS, validate_draft};
use super::*;
use crate::ui::test_util::{click_label, text_center};

const SEC: i64 = 1_000;

fn general() -> GeneralInfo {
    GeneralInfo {
        data_dir: PathBuf::from("/data/stronghold"),
        socket_path: PathBuf::from("/data/stronghold/control.sock"),
        socket_listening: true,
        version: "0.1.0",
        commit: Some("abc1234"),
        playbook_dir: Ok(PathBuf::from("/pb")),
        playbook_version: Some("1b0b685 (clean) · hash 3f9a1c2".into()),
    }
}

fn cx<'a>(
    status: &'a WhipStatus,
    general: &'a GeneralInfo,
    king: KingStatus<'a>,
) -> PaneContext<'a> {
    PaneContext {
        whip_status: status,
        now_ms: 0,
        king,
        general,
        voice: VoiceStatus::default(),
        notify: NotifyStatus::default(),
        cleanup: worktrees::Status::default(),
    }
}

/// Draws the pane a few frames headlessly; returns which of `labels` the last frame drew.
fn drawn(pane: &mut SettingsPane, cx: &PaneContext<'_>, labels: &[&str]) -> Vec<String> {
    let ctx = egui::Context::default();
    let mut found = std::collections::BTreeSet::new();
    for i in 0..12 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            time: Some(f64::from(i) / 60.0),
            events: if i < 3 {
                vec![]
            } else {
                crate::ui::test_util::scroll_down()
            },
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            pane.show(ui.ctx(), cx);
        });
        output.textures_delta.clear();
        for label in labels {
            if text_center(&output, label).is_some() {
                found.insert((*label).to_owned());
            }
        }
    }
    labels
        .iter()
        .filter(|l| found.contains(**l))
        .map(|l| (*l).to_owned())
        .collect()
}

/// Scrolls the window down until `label` is drawn inside its clip rect, then clicks it;
/// returns what `draw` returned on the click. `click_label` would click text the scroll area
/// clips away.
fn click_in_view<T>(label: &str, mut draw: impl FnMut(&mut egui::Ui) -> T) -> T {
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>, out: &mut Option<T>| {
        time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| *out = Some(draw(ui)));
        output.textures_delta.clear();
        output
    };
    let visible = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    let at = t.pos + t.galley.rect.center().to_vec2();
                    clipped.clip_rect.contains(at).then_some(at)
                }
                _ => None,
            })
    };
    let mut out = None;
    (0..24)
        .find_map(|i| {
            let events = if i >= 2 {
                crate::ui::test_util::scroll_down()
            } else {
                vec![]
            };
            visible(&frame(events, &mut out))
        })
        .unwrap_or_else(|| panic!("{label:?} never scrolled into view"));
    // Wheel scrolling animates; click where the label settles.
    let at = (0..60)
        .map(|_| frame(vec![], &mut out))
        .last()
        .and_then(|output| visible(&output))
        .expect("still in view");
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![egui::Event::PointerMoved(at)], &mut out);
    frame(vec![button(true)], &mut out);
    frame(vec![button(false)], &mut out);
    out.expect("frames ran")
}

#[test]
fn each_section_renders_headless() {
    let status = WhipStatus::default();
    let info = general();
    let king = KingStatus {
        auto_mode: true,
        running_model: Some("claude-fable-5"),
        env_model: None,
    };
    let cases: [(Section, &[&str]); 8] = [
        (
            Section::Keyboard,
            &[
                "Save keybindings",
                "Restore all defaults",
                "Next dwarf",
                "Cmd+Backspace",
            ],
        ),
        (
            Section::King,
            &[
                "Model",
                "Effort",
                king::CLI_DEFAULT,
                "claude-fable-5",
                "Save and restart the King",
                "Speak replies",
            ],
        ),
        (
            Section::Envoy,
            &[
                "Agent",
                "Model",
                "Poll interval (seconds)",
                "Channels (IDs, one per line)",
                "Save Envoy settings",
                "Policies, fact-finder settings, owned channels, ask expiry and recheck, Slack write, and dry run ON apply when saved. Other changes apply on the next Start.",
                "SOURCES",
                "Envoy can write to Slack",
                "Read only",
                "Enabled",
                "Expire idle asks after",
                "Daily recheck (local hour)",
            ],
        ),
        (
            Section::Whip,
            &[
                "Dry run",
                "Log nudges, send none.",
                "Stall threshold",
                "Whip all stalled now",
            ],
        ),
        (
            Section::Notifications,
            &[
                "Quiet mode",
                "macOS notifications",
                "Pop-ups in the Stronghold window",
                "Play sounds from",
                "Tink",
                "Glass",
                "Sosumi",
                "Volume",
            ],
        ),
        (
            Section::Voice,
            &[
                "TALK TO THE KING",
                "⌘⇧E",
                "Speak all of the King's replies",
                "Test voice",
                "Speech recognition (Parakeet)",
            ],
        ),
        (
            Section::Art,
            &[art::PIXELS_LABEL, art::PALETTE_LABEL, "Own colours"],
        ),
        (
            Section::General,
            &[
                general::FOCUS_NEW_LABEL,
                "/data/stronghold",
                "/data/stronghold/control.sock",
                "Listening",
                "0.1.0 (abc1234)",
                "/pb",
                "1b0b685 (clean) · hash 3f9a1c2",
                "README",
            ],
        ),
    ];
    for (section, labels) in cases {
        let mut pane = SettingsPane::load(None);
        pane.open_section(section);
        let c = cx(&status, &info, king);
        let mut want: Vec<&str> = labels.to_vec();
        want.extend(Section::ALL.iter().map(|s| s.title()));
        let got = drawn(&mut pane, &c, &want);
        let missing: Vec<&&str> = want
            .iter()
            .filter(|l| !got.iter().any(|g| g == *l))
            .collect();
        assert!(missing.is_empty(), "{section:?}: missing {missing:?}");
    }
}

#[test]
fn king_section_shows_the_env_override() {
    let status = WhipStatus::default();
    let info = general();
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::King);
    let king = KingStatus {
        auto_mode: false,
        running_model: None,
        env_model: Some("haiku"),
    };
    let text = "Overridden by env: STRONGHOLD_CHAT_MODEL=haiku. The King runs haiku; the model \
                above applies once the variable is unset.";
    assert_eq!(
        drawn(&mut pane, &cx(&status, &info, king), &[text]),
        vec![text]
    );
}

#[test]
fn old_whip_entry_points_open_the_whip_section() {
    let mut pane = SettingsPane::load(None);
    assert!(!pane.open);
    pane.open_window();
    assert!(pane.open);
    assert_eq!(pane.section, Section::Whip);

    // The top bar's "Whip…" button.
    let mut pane = SettingsPane::load(None);
    click_label("Whip…", |ui| pane.button(ui));
    assert!(pane.open);
    assert_eq!(pane.section, Section::Whip);

    // The gear opens the last section shown (King at first).
    let mut pane = SettingsPane::load(None);
    click_label("⚙", |ui| pane.gear_button(ui));
    assert!(pane.open);
    assert_eq!(pane.section, Section::King);
    pane.open = false;
    pane.section = Section::General;
    pane.open_settings();
    assert_eq!(pane.section, Section::General);
}

#[test]
fn whip_all_stalled_now_is_taken_once() {
    let mut pane = SettingsPane::load(None);
    pane.open_window();
    let status = WhipStatus::default();
    let info = general();
    let out = click_label("Whip all stalled now", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    assert!(out.whip_stalled);
    assert!(pane.take_whip_stalled());
    assert!(!pane.take_whip_stalled());
}

#[test]
fn save_writes_the_file_and_applies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    assert!(pane.whip().dry_run);
    assert_eq!(pane.message, None);

    pane.whip_draft.dry_run = false;
    pane.whip_draft.threshold_ms = 60 * SEC;
    let saved = pane.save_whip().unwrap();
    assert!(!saved.dry_run);
    assert_eq!(pane.whip(), &saved);
    assert_eq!(Settings::load_from(&path).settings.whip, saved);
}

#[test]
fn king_save_keeps_the_other_sections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.whip_draft.dry_run = false;
    pane.save_whip().unwrap();

    pane.king_draft.pick(Some("opus"));
    pane.king_draft.settings.effort = Some("high".into());
    let king = pane.save_king().unwrap();
    assert_eq!(king.model.as_deref(), Some("opus"));
    let on_disk = Settings::load_from(&path).settings;
    assert_eq!(on_disk.king, king);
    assert!(!on_disk.whip.dry_run, "whip section kept");

    // A custom model is trimmed; a blank one means the CLI default.
    pane.king_draft.pick_custom("  claude-opus-4-8 ");
    assert_eq!(
        pane.save_king().unwrap().model.as_deref(),
        Some("claude-opus-4-8")
    );
    assert!(
        pane.king_draft.custom,
        "an unlisted model reopens as custom"
    );
    pane.king_draft.pick_custom("   ");
    assert_eq!(pane.save_king().unwrap().model, None);

    // Invalid: nothing saved.
    pane.king_draft.pick_custom("claude opus");
    assert_eq!(pane.save_king(), None);
    assert!(pane.message.as_ref().unwrap().0);
    assert_eq!(Settings::load_from(&path).settings.king.model, None);

    // Reloading keeps everything.
    let reloaded = SettingsPane::load(Some(path));
    assert_eq!(reloaded.king(), pane.king());
    assert_eq!(reloaded.whip(), pane.whip());
}

#[test]
fn clicking_save_reports_the_king_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut pane = SettingsPane::load(Some(dir.path().join("settings.json")));
    pane.open_section(Section::King);
    pane.king_draft.pick(Some("sonnet"));
    let status = WhipStatus::default();
    let info = general();
    let out = click_label("Save and restart the King", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    assert_eq!(out.king.unwrap().model.as_deref(), Some("sonnet"));
}

#[test]
fn dwarves_default_saves_in_the_king_section_and_keeps_the_kings_own() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.king_draft.pick(Some("opus"));
    pane.save_king().unwrap();
    assert_eq!(
        pane.dwarves(),
        &DwarfSettings::default(),
        "off until chosen"
    );

    pane.open_section(Section::King);
    pane.dwarves_draft.pick(Some("fable"));
    pane.dwarves_draft.settings.effort = Some("high".into());
    let status = WhipStatus::default();
    let info = general();
    let out = click_label("Save for new dwarves", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    let dwarves = out.dwarves.unwrap();
    assert_eq!(dwarves.model.as_deref(), Some("fable"));
    assert_eq!(dwarves.effort.as_deref(), Some("high"));
    assert_eq!(out.king, None, "the King's own save row was not clicked");
    assert_eq!(pane.dwarves(), &dwarves);
    assert_eq!(pane.king().model.as_deref(), Some("opus"));
    let on_disk = Settings::load_from(&path).settings;
    assert_eq!(on_disk.dwarves, dwarves);
    assert_eq!(on_disk.king.model.as_deref(), Some("opus"));

    // Back to the CLI default; an invalid effort saves nothing.
    pane.dwarves_draft.pick(None);
    pane.dwarves_draft.settings.effort = None;
    assert_eq!(pane.save_dwarves().unwrap(), DwarfSettings::default());
    pane.dwarves_draft.settings.effort = Some("turbo".into());
    assert_eq!(pane.save_dwarves(), None);
    assert!(pane.message.as_ref().unwrap().0);
    assert_eq!(
        SettingsPane::load(Some(path)).dwarves(),
        &DwarfSettings::default()
    );
}

#[test]
fn dwarves_agent_choice_saves_reloads_and_preserves_claude_preferences() {
    use crate::spawn::Agent;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    assert_eq!(pane.spawn().default_agent, Agent::Claude);
    pane.king_draft.pick(Some("opus"));
    pane.save_king().unwrap();
    pane.dwarves_draft.pick(Some("sonnet"));
    pane.dwarves_draft.settings.effort = Some("medium".into());
    pane.save_dwarves().unwrap();
    pane.set_focus_new(true);
    pane.open_section(Section::King);
    let status = WhipStatus::default();
    let info = general();
    let context = cx(&status, &info, KingStatus::default());

    click_label("Codex", |ui| pane.show(ui.ctx(), &context));
    assert_eq!(pane.dwarves_agent_draft, Agent::Codex);
    assert_eq!(pane.spawn().default_agent, Agent::Claude, "unsaved draft");
    assert!(
        drawn(&mut pane, &context, &["sonnet"]).is_empty(),
        "Claude picker is hidden"
    );
    let out = click_label("Save for new dwarves", |ui| pane.show(ui.ctx(), &context));
    assert!(out.dwarves.is_some());
    assert!(out.king.is_none());

    let mut reloaded = SettingsPane::load(Some(path));
    assert_eq!(reloaded.spawn().default_agent, Agent::Codex);
    assert!(reloaded.spawn().focus_new);
    assert_eq!(reloaded.spawn().claude_weekly_threshold, Some(80));
    assert_eq!(reloaded.king().model.as_deref(), Some("opus"));
    assert_eq!(reloaded.dwarves().model.as_deref(), Some("sonnet"));
    assert_eq!(reloaded.dwarves().effort.as_deref(), Some("medium"));
    reloaded.open_section(Section::King);
    click_label("Claude", |ui| reloaded.show(ui.ctx(), &context));
    assert_eq!(drawn(&mut reloaded, &context, &["sonnet"]), vec!["sonnet"]);
    reloaded.open_section(Section::King);
    assert_eq!(reloaded.dwarves_agent_draft, Agent::Codex);
    click_label("Claude", |ui| reloaded.show(ui.ctx(), &context));
    click_label("Save for new dwarves", |ui| {
        reloaded.show(ui.ctx(), &context)
    });
    assert_eq!(reloaded.spawn().default_agent, Agent::Claude);
    assert_eq!(reloaded.dwarves().model.as_deref(), Some("sonnet"));
}

#[test]
fn abandon_window_validation() {
    let ok = WhipSettings::default();
    let cases: Vec<(&str, WhipSettings, bool)> = vec![
        ("defaults", ok.clone(), true),
        (
            "one hour",
            WhipSettings {
                abandon_after_ms: HOUR,
                ..ok.clone()
            },
            true,
        ),
        (
            "zero",
            WhipSettings {
                abandon_after_ms: 0,
                ..ok.clone()
            },
            false,
        ),
        (
            "not longer than the threshold",
            WhipSettings {
                abandon_after_ms: HOUR,
                threshold_ms: HOUR,
                ..ok.clone()
            },
            false,
        ),
        (
            "over 30 days",
            WhipSettings {
                abandon_after_ms: (MAX_ABANDON_HOURS + 1) * HOUR,
                ..ok.clone()
            },
            false,
        ),
    ];
    for (name, draft, valid) in cases {
        assert_eq!(validate_draft(&draft).is_ok(), valid, "case: {name}");
    }
}

#[test]
fn saved_abandon_window_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.whip_draft.abandon_after_ms = 6 * HOUR;
    assert_eq!(pane.save_whip().unwrap().abandon_after_ms, 6 * HOUR);
    assert_eq!(
        Settings::load_from(&path).settings.whip.abandon_after_ms,
        6 * HOUR
    );

    pane.whip_draft.abandon_after_ms = pane.whip_draft.threshold_ms;
    assert_eq!(pane.save_whip(), None);
    assert_eq!(pane.whip().abandon_after_ms, 6 * HOUR);
}

#[test]
fn invalid_draft_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.whip_draft.tick_ms = 0;
    assert_eq!(pane.save_whip(), None);
    assert!(pane.message.as_ref().unwrap().0);
    assert!(!path.exists());
    assert_eq!(pane.whip(), &WhipSettings::default());
}

fn voices() -> Vec<crate::voice::tts::Voice> {
    ["af_heart", "ff_siwis", "bm_george", "jf_alpha", "am_adam"]
        .iter()
        .enumerate()
        .map(|(id, name)| crate::voice::tts::Voice {
            id: id as i32,
            name: (*name).into(),
        })
        .collect()
}

#[test]
fn voices_list_english_first() {
    let voices = voices();
    let names: Vec<&str> = voice::ordered_voices(&voices)
        .iter()
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["af_heart", "bm_george", "am_adam", "ff_siwis", "jf_alpha"]
    );
}

/// The download buttons only report the click: nothing is fetched by the pane.
#[test]
fn missing_models_offer_downloads_without_starting_them() {
    let status = WhipStatus::default();
    let info = general();
    let voices = voices();
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::Voice);
    let mut c = cx(&status, &info, KingStatus::default());
    c.voice = VoiceStatus {
        voices: &voices,
        speech_model: ModelStatus::Installed("Orca's copy".into()),
        voice_model: ModelStatus::Missing,
        hotkey_error: Some("⌘⇧E is taken by another app"),
    };
    let labels = [
        "Orca's copy",
        "⌘⇧E is taken by another app",
        "Heart (American English, female)",
    ];
    let want: Vec<&str> = labels.into_iter().collect();
    let voice_label = voice::voice_download_label();
    assert_eq!(voice_label, "Download King voice (333 MB)");
    let mut want_all = want.clone();
    want_all.push(&voice_label);
    assert_eq!(drawn(&mut pane, &c, &want_all).len(), want_all.len());

    let out = click_label(&voice_label, |ui| pane.show(ui.ctx(), &c));
    assert_eq!(out.download, Some(VoiceModel::Voice));
    assert_eq!(out.voice, None);

    // Test voice needs the model.
    let out = click_label("Test voice", |ui| pane.show(ui.ctx(), &c));
    assert_eq!(out.test_voice, None, "disabled without the voice model");
    c.voice.voice_model = ModelStatus::Installed("Loaded".into());
    c.voice.speech_model = ModelStatus::Missing;
    pane.voice_draft.speed_percent = 130;
    let out = click_label("Test voice", |ui| pane.show(ui.ctx(), &c));
    assert_eq!(out.test_voice.unwrap().speed_percent, 130);
    let speech_label = voice::speech_download_label();
    let out = click_label(&speech_label, |ui| pane.show(ui.ctx(), &c));
    assert_eq!(out.download, Some(VoiceModel::Speech));
}

#[test]
fn voice_settings_save_and_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.open_section(Section::Voice);
    pane.voice_draft.voice = "bm_george".into();
    pane.voice_draft.talk_hotkey = "alt+Space".into();
    pane.voice_draft.volume_percent = 35;
    let status = WhipStatus::default();
    let info = general();
    let out = click_label("Save", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    let saved = out.voice.expect("saved");
    assert_eq!(saved.voice, "bm_george");
    let reloaded = SettingsPane::load(Some(path));
    assert_eq!(reloaded.voice(), &saved);
    assert_eq!(reloaded.voice().talk_hotkey_label(), "⌥Space");
}

#[test]
fn king_speak_replies_applies_and_saves_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.open_section(Section::King);
    let status = WhipStatus::default();
    let info = general();
    let out = click_label("Speak replies", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    assert!(out.voice.expect("applied").speak_replies);
    assert!(pane.voice().speak_replies);
    assert!(SettingsPane::load(Some(path)).voice().speak_replies);
    // The palette's toggle goes through the same call.
    assert!(!pane.set_speak_replies(false).speak_replies);
}

#[test]
fn notification_test_buttons_report_the_draft() {
    let status = WhipStatus::default();
    let info = general();
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::Notifications);
    pane.notify_draft.volume_percent = 40;
    let out = click_in_view("Test urgent", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    let (severity, settings) = out.test_notification.expect("test notification");
    assert_eq!(severity, crate::notify::Severity::Urgent);
    assert_eq!(settings.volume_percent, 40, "the unsaved draft");
    assert_eq!(pane.notifications().volume_percent, 70, "nothing saved");

    let out = click_label("Test", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    assert_eq!(
        out.test_sound,
        Some((crate::notify::Sound::System("Tink".into()), 40))
    );
}

#[test]
fn notification_settings_save_and_quiet_toggles_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.notify_draft.popup_min = crate::notify::Severity::Warn;
    pane.notify_draft.sounds.info = crate::notify::Sound::File(PathBuf::new());
    assert_eq!(
        pane.save_notifications(),
        None,
        "an empty custom file is refused"
    );
    pane.notify_draft.sounds.info = crate::notify::Sound::None;
    let saved = pane.save_notifications().unwrap();
    assert_eq!(saved.popup_min, crate::notify::Severity::Warn);
    let quiet = pane.set_quiet(true);
    assert!(quiet.quiet);
    assert_eq!(quiet.popup_min, crate::notify::Severity::Warn);
    let loaded = crate::whip::Settings::load_from(&path)
        .settings
        .notifications;
    assert_eq!(loaded, quiet);
}

#[test]
fn envoy_save_reports_safety_on_and_explains_codex_restriction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut settings = Settings::default();
    settings.envoy.dry_run = false;
    settings.envoy.agent = "codex".into();
    settings.save_to(&path).unwrap();
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.open_section(Section::Envoy);
    let status = WhipStatus::default();
    let info = general();
    let context = cx(&status, &info, KingStatus::default());
    let warning = "Codex Envoy starts are unavailable: its MCP tool restrictions are not supported. Choose Claude.";
    assert_eq!(drawn(&mut pane, &context, &[warning]), [warning]);
    let mut safe = pane.envoy().clone();
    safe.dry_run = true;
    pane.envoy_draft = envoy::EnvoyDraft::new(&safe);
    let out = crate::ui::test_util::click_label_scrolling("Save Envoy settings", |ui| {
        pane.show(ui.ctx(), &context)
    });
    assert!(out.envoy.expect("save must reach the app").dry_run);
    assert!(Settings::load_from(&path).settings.envoy.dry_run);
}

#[test]
fn focus_new_dwarves_is_off_by_default_and_saves_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"whip":{"dry_run":false}}"#).unwrap();
    let mut pane = SettingsPane::load(Some(path.clone()));
    assert!(
        !pane.spawn().focus_new,
        "a file without `spawn` loads it off"
    );

    pane.open_section(Section::General);
    let status = WhipStatus::default();
    let info = general();
    click_label(general::FOCUS_NEW_LABEL, |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    assert!(pane.spawn().focus_new);
    let reloaded = SettingsPane::load(Some(path.clone()));
    assert!(reloaded.spawn().focus_new);
    assert!(!reloaded.whip().dry_run, "other sections kept");

    assert!(!pane.set_focus_new(false).focus_new);
    assert!(!SettingsPane::load(Some(path)).spawn().focus_new);
}

#[test]
fn automatic_cleanup_defaults_off_and_preserves_other_settings_when_enabled() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"whip":{"dry_run":false}}"#).unwrap();
    let mut pane = SettingsPane::load(Some(path.clone()));
    assert!(!pane.worktree_settings().enabled);
    pane.open_section(Section::Worktrees);
    let status = WhipStatus::default();
    let info = general();
    click_label("Automatic cleanup", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    let loaded = SettingsPane::load(Some(path));
    assert!(loaded.worktree_settings().enabled);
    assert_eq!(
        loaded.worktree_settings().interval,
        crate::worktrees::automatic::Interval::ThreeHours
    );
    assert!(!loaded.whip().dry_run);
}

#[test]
fn cleanup_run_now_works_with_schedule_off_and_shows_the_last_result() {
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::Worktrees);
    let status = WhipStatus::default();
    let info = general();
    let mut context = cx(&status, &info, KingStatus::default());
    let last = crate::worktrees::automatic::finished_run(1000, &[], None);
    context.cleanup.last = Some(&last);
    assert!(!pane.worktree_settings().enabled);
    let mut requested = false;
    click_label("Run now", |ui| {
        requested |= pane.show(ui.ctx(), &context).run_cleanup;
    });
    assert!(requested);
    assert!(!pane.worktree_settings().enabled);
    assert!(drawn(&mut pane, &context, &[&last.summary]).contains(&last.summary));
    context.cleanup.busy = true;
    requested = false;
    click_label("Run now", |ui| {
        requested |= pane.show(ui.ctx(), &context).run_cleanup;
    });
    assert!(!requested);
}

#[test]
fn lorekeeper_defaults_safe_and_saves_future_run_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"whip":{"enabled":false}}"#).unwrap();
    let mut pane = SettingsPane::load(Some(path.clone()));
    assert_eq!(pane.lorekeeper().model, "sonnet");
    assert_eq!(pane.lorekeeper().mode, crate::lorekeeper::Mode::DryRun);
    assert!(!pane.lorekeeper().enabled);
    pane.open_section(Section::Lorekeeper);
    let status = WhipStatus::default();
    let info = general();
    let context = cx(&status, &info, KingStatus::default());
    for label in ["Live", "Weekly", "Save for future runs"] {
        click_label(label, |ui| pane.show(ui.ctx(), &context));
    }
    let saved = SettingsPane::load(Some(path));
    assert_eq!(saved.lorekeeper().mode, crate::lorekeeper::Mode::Live);
    assert!(saved.lorekeeper().enabled);
    assert_eq!(
        saved.lorekeeper().interval,
        crate::lorekeeper::Interval::Weekly
    );
    assert!(!saved.whip().enabled);
}

#[test]
fn inspector_defaults_safe_and_roundtrips_saved_preferences() {
    let defaults = crate::whip::Settings::default();
    assert_eq!(
        defaults.inspector,
        crate::inspector::settings::Settings::default()
    );
    assert!(!defaults.inspector.enabled);
    assert_eq!(defaults.inspector.model, "haiku");
    assert_eq!(
        defaults.inspector.mode,
        crate::inspector::settings::Mode::DryRun
    );
    assert_eq!(defaults.inspector.interval_min, 20);
    assert_eq!(defaults.inspector.max_per_pass, 8);
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::Inspector);
    let mut next = defaults;
    next.inspector.enabled = true;
    next.inspector.mode = crate::inspector::settings::Mode::Live;
    next.inspector.max_per_pass = 3;
    let decoded: crate::whip::Settings =
        serde_json::from_value(serde_json::to_value(&next).unwrap()).unwrap();
    assert_eq!(decoded.inspector, next.inspector);
    assert_eq!(
        crate::inspector::settings::Settings::default().period_ms(),
        None
    );
}

#[test]
fn codex_dwarf_defaults_save_with_independent_claude_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.dwarves_draft.pick(Some("sonnet"));
    pane.dwarves_codex_draft.model = Some("custom/model:v2".into());
    pane.dwarves_codex_draft.effort = Some("ultra".into());
    pane.dwarves_agent_draft = crate::spawn::Agent::Codex;
    pane.save_dwarves().unwrap();
    let loaded = SettingsPane::load(Some(path));
    assert_eq!(loaded.dwarves().model.as_deref(), Some("sonnet"));
    assert_eq!(
        loaded.dwarves_codex_draft.model.as_deref(),
        Some("custom/model:v2")
    );
    assert_eq!(loaded.dwarves_codex_draft.effort.as_deref(), Some("ultra"));
}

#[test]
fn lorekeeper_run_now_uses_saved_preferences_with_schedule_off_and_shows_status() {
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::Lorekeeper);
    let status = WhipStatus::default();
    let info = general();
    let context = cx(&status, &info, KingStatus::default());
    pane.lorekeeper_last = Some(crate::schedule::Run {
        at_ms: 1000,
        summary: "Lorekeeper failed: test snapshot error".into(),
    });
    // Unsaved changes must not affect the run request's settings.
    click_label("Live", |ui| pane.show(ui.ctx(), &context));
    click_label("Run now", |ui| pane.show(ui.ctx(), &context));
    assert!(std::mem::take(&mut pane.run_lorekeeper));
    assert_eq!(pane.lorekeeper().mode, crate::lorekeeper::Mode::DryRun);
    assert!(!pane.lorekeeper().enabled);
    let time = jiff::Timestamp::from_millisecond(1000)
        .unwrap()
        .to_zoned(jiff::tz::TimeZone::system())
        .strftime("%Y-%m-%d %H:%M")
        .to_string();
    let labels = [
        format!("Last run: {time}"),
        pane.lorekeeper_last.as_ref().unwrap().summary.clone(),
    ];
    assert_eq!(
        drawn(&mut pane, &context, &[&labels[0], &labels[1]]),
        labels
    );
    assert_eq!(
        drawn(&mut pane, &context, &["Stop drain"]),
        Vec::<String>::new(),
        "no drain"
    );
    let progress = "Drain running (dry run): 2 of at most 20 sessions, 80 entries handed out.";
    pane.lorekeeper_drain = Some(progress.into());
    pane.lorekeeper_draining = true;
    assert_eq!(drawn(&mut pane, &context, &[progress]), [progress]);
    click_label("Stop drain", |ui| pane.show(ui.ctx(), &context));
    assert!(std::mem::take(&mut pane.stop_lorekeeper_drain));
    pane.lorekeeper_busy = true;
    click_label("Run now", |ui| pane.show(ui.ctx(), &context));
    assert!(!pane.run_lorekeeper);
    assert_eq!(
        drawn(
            &mut pane,
            &context,
            &["Lorekeeper is already tending the Ledger."]
        ),
        ["Lorekeeper is already tending the Ledger."]
    );
}

#[test]
fn interface_colours_default_to_forge_save_and_apply_live() {
    use crate::ui::tokens::Direction;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"whip":{"dry_run":false}}"#).unwrap();
    let mut pane = SettingsPane::load(Some(path.clone()));
    assert_eq!(
        pane.interface_palette(),
        Direction::Forge,
        "a file without the key loads Forge"
    );

    pane.open_section(Section::General);
    let status = WhipStatus::default();
    let info = general();
    click_label("Graphite", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    assert_eq!(pane.interface_palette(), Direction::Graphite);
    let reloaded = SettingsPane::load(Some(path));
    assert_eq!(reloaded.interface_palette(), Direction::Graphite);
    assert!(!reloaded.whip().dry_run, "other sections kept");
}

#[test]
fn nav_rows_select_their_section() {
    let status = WhipStatus::default();
    let info = general();
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::King);
    click_label("Notifications", |ui| {
        pane.show(ui.ctx(), &cx(&status, &info, KingStatus::default()))
    });
    assert_eq!(pane.section, Section::Notifications);
}

#[test]
fn footer_saves_reverts_and_stays_off_while_clean() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.open_section(Section::Whip);
    let status = WhipStatus::default();
    let info = general();
    let c = cx(&status, &info, KingStatus::default());
    let out = click_label("Save", |ui| pane.show(ui.ctx(), &c));
    assert_eq!(out.whip, None, "nothing to save");
    assert!(!path.exists());

    pane.whip_draft.threshold_ms = 120 * SEC;
    click_label("Revert", |ui| pane.show(ui.ctx(), &c));
    assert_eq!(pane.whip_draft, *pane.whip());

    pane.whip_draft.threshold_ms = 120 * SEC;
    let out = click_label("Save", |ui| pane.show(ui.ctx(), &c));
    assert_eq!(out.whip.unwrap().threshold_ms, 120 * SEC);
    assert_eq!(
        Settings::load_from(&path).settings.whip.threshold_ms,
        120 * SEC
    );
}

#[test]
fn command_s_saves_the_section() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.open_section(Section::Notifications);
    pane.notify_draft.volume_percent = 35;
    let status = WhipStatus::default();
    let info = general();
    let c = cx(&status, &info, KingStatus::default());
    let ctx = egui::Context::default();
    let mut saved = None;
    for i in 0..4 {
        let events = if i == 3 {
            vec![egui::Event::Key {
                key: egui::Key::S,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }]
        } else {
            vec![]
        };
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let out = pane.show(ui.ctx(), &c);
            saved = saved.take().or(out.notifications);
        });
        output.textures_delta.clear();
    }
    assert_eq!(saved.unwrap().volume_percent, 35);
    assert_eq!(
        Settings::load_from(&path)
            .settings
            .notifications
            .volume_percent,
        35
    );
}

/// One Save covers the King and the dwarves; a refused King keeps its error on screen.
#[test]
fn king_save_stops_at_a_refused_king() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut pane = SettingsPane::load(Some(path.clone()));
    pane.open_section(Section::King);
    pane.king_draft.pick_custom("claude opus");
    pane.dwarves_draft.pick(Some("sonnet"));
    let status = WhipStatus::default();
    let info = general();
    let c = cx(&status, &info, KingStatus::default());
    let out = click_label("Save and restart the King", |ui| pane.show(ui.ctx(), &c));
    assert_eq!((out.king, out.dwarves), (None, None));
    assert!(pane.message.as_ref().unwrap().0, "the error stays");
    assert!(!path.exists());

    pane.king_draft.pick(Some("opus"));
    let out = click_label("Save and restart the King", |ui| pane.show(ui.ctx(), &c));
    assert_eq!(out.king.unwrap().model.as_deref(), Some("opus"));
    assert_eq!(out.dwarves.unwrap().model.as_deref(), Some("sonnet"));
}

/// A field in a row keeps focus while typing.
#[test]
fn keyboard_fields_take_typing() {
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::Keyboard);
    let status = WhipStatus::default();
    let info = general();
    let c = cx(&status, &info, KingStatus::default());
    let ctx = egui::Context::default();
    let first = &crate::ui::keys::bindings::DEFINITIONS[0];
    let text = pane.keyboard_draft.text(first).to_owned();
    let mut at = None;
    let run = |events: Vec<egui::Event>, pane: &mut SettingsPane| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            pane.show(ui.ctx(), &c);
        });
        output.textures_delta.clear();
        output
    };
    for _ in 0..3 {
        at = text_center(&run(vec![], &mut pane), &text).or(at);
    }
    let at = at.expect("the first binding is drawn");
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    run(vec![egui::Event::PointerMoved(at), press(true)], &mut pane);
    run(vec![press(false)], &mut pane);
    run(vec![egui::Event::Text("x".into())], &mut pane);
    run(vec![], &mut pane);
    assert_ne!(
        pane.keyboard_draft.text(first),
        text,
        "the typed text landed"
    );
}

#[test]
fn nav_search_filters_sections_by_name() {
    let status = WhipStatus::default();
    let info = general();
    let mut pane = SettingsPane::load(None);
    pane.open_section(Section::Whip);
    pane.nav_query = "VOI".into();
    let c = cx(&status, &info, KingStatus::default());
    assert_eq!(
        drawn(&mut pane, &c, &["Voice", "Keyboard", "CLAN"]),
        ["Voice"]
    );
}
