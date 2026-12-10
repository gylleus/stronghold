use super::*;

fn summary(text: &str, source: &str, now: i64) -> Summary {
    Summary {
        text: text.into(),
        source: source.into(),
        updated_at_ms: now,
    }
}

#[test]
fn override_wins_over_late_model_result_then_expires_and_can_be_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let now = 2_000_000;
    update(dir.path(), "term-a", |c| {
        c.explicit = Some(summary("Waiting for CI", "agent", now))
    })
    .unwrap();
    update(dir.path(), "term-a", |c| {
        c.automatic = Some(summary("Running gates", "auto", now + 1))
    })
    .unwrap();
    let cached = load(dir.path(), "term-a").unwrap();
    assert_eq!(cached.summary(now + 1).unwrap().text, "Waiting for CI");
    assert!(!cached.due(now + 1));
    assert_eq!(
        cached.summary(now + OVERRIDE_MS).unwrap().text,
        "Running gates"
    );
    update(dir.path(), "term-a", |c| c.explicit = None).unwrap();
    assert_eq!(
        load(dir.path(), "term-a")
            .unwrap()
            .summary(now + 2)
            .unwrap()
            .source,
        "auto"
    );
    assert!(file(dir.path(), "../escape").is_err());
}

#[test]
fn screen_chrome_is_ignored_but_new_prose_is_meaningful() {
    use super::worker::*;
    let first =
        normalize("Implementing summary cache\n⠦ Working… (30s · 600 tokens)\n12% context left");
    let second =
        normalize("Implementing summary cache\n⠧ Working… (40s · 900 tokens)\n11% context left");
    assert_eq!(fingerprint(&first), fingerprint(&second));
    assert_eq!(
        normalize("Compiling (33s) 4d17h"),
        normalize("Compiling (44s) 4d18h")
    );
    assert_ne!(normalize("CI is failing"), normalize("CI is passing"));
    assert_ne!(normalize("Gating PR #10604"), normalize("Gating PR #10605"));
}

#[test]
fn cooldown_survives_restart_and_failed_attempts() {
    let dir = tempfile::tempdir().unwrap();
    update(dir.path(), "a", |c| c.attempted_at_ms = 1_000_000).unwrap();
    let c = load(dir.path(), "a").unwrap();
    assert!(!c.due(1_000_000 + INTERVAL_MS - 1));
    assert!(c.due(1_000_000 + INTERVAL_MS));
}

#[test]
fn output_is_short_unicode_safe_and_timestamp_does_not_refresh_on_read() {
    assert_eq!(bounded(" First\n\nSecond\nThird"), "First\nSecond");
    assert_eq!(
        bounded(&"å".repeat(600)).chars().count(),
        crate::plain_words::STATUS.total
    );
    let long = format!("{}longword, tail tail", "word ".repeat(30));
    assert_eq!(bounded(&long), format!("{}longword", "word ".repeat(30)));
    assert_eq!(bounded(&"word ".repeat(40)).chars().count(), 159);
    assert_eq!(
        bounded("\u{1b}\nWaiting on CI\nNext: merge"),
        "Waiting on CI\nNext: merge"
    );
    assert_eq!(
        bounded("Waiting on CI\tnext: merge"),
        "Waiting on CI next: merge"
    );
    let link = format!("Needs Karl: https://example.com/{}", "x".repeat(200));
    assert_eq!(
        bounded(&link),
        link.chars()
            .take(crate::plain_words::STATUS.total)
            .collect::<String>()
    );
    let dir = tempfile::tempdir().unwrap();
    let old = format!("{}\nSecond\nThird", "word ".repeat(90));
    std::fs::write(
        file(dir.path(), "old").unwrap(),
        serde_json::to_vec(&Cached {
            automatic: Some(summary(&old, "auto", 1)),
            ..Cached::default()
        })
        .unwrap(),
    )
    .unwrap();
    let loaded = load(dir.path(), "old").unwrap().automatic.unwrap().text;
    assert_eq!(loaded, bounded(&old));
    assert!(loaded.chars().count() <= crate::plain_words::STATUS.total && !loaded.contains('\n'));
    assert_eq!(
        summary("CI", "auto", 60_000).stamp(180_000),
        "updated 2 min ago · auto"
    );
}

#[test]
fn a_report_waiting_on_karl_leads_with_its_headline_as_the_ask() {
    let report = |kind: &str, acknowledged: bool, summary: &str| {
        let mut r = crate::agent_reports::Report::new(
            &serde_json::json!({"kind": "done", "summary": summary}),
            crate::review::mark::Origin {
                terminal_handle: Some("a".into()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        r.kind = kind.into();
        r.acknowledged = acknowledged;
        r
    };
    let live = crate::attention::needs::Reporter::new(true, true, false);
    let line = |r: &crate::agent_reports::Report| {
        report_line(r, crate::attention::needs::report_needs_karl(r, live, 2))
    };
    let ask = "Pick the labels; my picks are in the PR.\n- four labels";
    for kind in ["question", "blocked", "todo"] {
        assert_eq!(
            line(&report(kind, false, ask)),
            "Needs Karl: Pick the labels; my picks are in the PR."
        );
    }
    assert_eq!(line(&report("question", true, ask)), ask);
    assert_eq!(line(&report("done", false, ask)), ask);
    let mut snoozed = report("todo", false, ask);
    snoozed.snoozed_until_ms = Some(10);
    assert_eq!(line(&snoozed), ask);
    assert_eq!(
        line(&report("question", false, "\u{1b}\nApprove it")),
        "Needs Karl: Approve it"
    );

    // An open ask beats any status; otherwise only a newer report beats an automatic one.
    let done = report("done", false, ask);
    for source in ["auto", "agent"] {
        let later = summary("Later", source, 2);
        assert!(report_wins(&done, true, Some(&later)));
        assert!(!report_wins(&done, false, Some(&later)));
    }
    assert!(report_wins(&done, false, Some(&summary("Old", "auto", 0))));
    assert!(!report_wins(
        &done,
        false,
        Some(&summary("Old", "agent", 0))
    ));
    assert!(report_wins(&done, false, None));
}

#[test]
fn idle_parked_and_dead_dwarves_never_launch_a_model() {
    let data = crate::clan::ClanData {
        terminals: vec![crate::orca::Terminal {
            handle: "a".into(),
            agent_identity: Some(crate::orca::AgentIdentity::Claude),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut snapshot = crate::model::ClanSnapshot::build(&data, 1_000_000);
    let node = snapshot
        .nodes
        .iter_mut()
        .find(|n| n.terminal_handle.is_some())
        .unwrap();
    node.state = NodeState::Idle;
    assert!(!eligible(node));
    assert!(
        activity(node)
            .unwrap()
            .text
            .contains("No progress update available yet")
    );
    node.state = NodeState::Working;
    assert!(eligible(node));
    node.parked_at_ms = Some(1);
    assert!(!eligible(node));
    node.parked_at_ms = None;
    node.live = false;
    assert!(!eligible(node));
}

#[test]
fn model_command_has_no_tools_hooks_or_persistence() {
    let cmd = worker::command(Path::new("claude"), Path::new("/tmp"));
    let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
    for pair in [
        ["--tools", ""],
        ["--model", "haiku"],
        ["--max-budget-usd", "0.02"],
        ["--settings", "{\"disableAllHooks\":true}"],
        ["--setting-sources", ""],
    ] {
        assert!(args.windows(2).any(|w| w == pair));
    }
    assert!(args.contains(&"--no-session-persistence"));
    assert!(args.contains(&"--strict-mcp-config"));
}

#[test]
fn unchanged_screen_never_calls_model_and_failed_generation_keeps_previous_summary() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let evidence = "Gating PR #10604; waiting on CI. Next: report merge-ready.";
    worker::generate(dir.path(), "a", &Cached::default(), evidence, |_| {
        Ok(json!({"result":evidence}))
    })
    .unwrap();
    let cached = load(dir.path(), "a").unwrap();
    worker::generate(dir.path(), "a", &cached, evidence, |_| {
        panic!("unchanged screen must be free")
    })
    .unwrap();
    assert!(
        worker::generate(
            dir.path(),
            "a",
            &cached,
            "CI failed; fixing the tests",
            |_| Ok(json!({"is_error":true}))
        )
        .is_err()
    );
    assert_eq!(load(dir.path(), "a").unwrap().automatic, cached.automatic);
    worker::generate(
        dir.path(),
        "a",
        &cached,
        "CI passed; running the self-review",
        |_| {
            update(dir.path(), "a", |c| {
                c.explicit = Some(summary(
                    "Fresh milestone",
                    "agent",
                    crate::control::server::now_ms(),
                ))
            })
            .unwrap();
            Ok(json!({"result":"Running the self-review"}))
        },
    )
    .unwrap();
    assert_eq!(
        load(dir.path(), "a")
            .unwrap()
            .summary(crate::control::server::now_ms())
            .unwrap()
            .text,
        "Fresh milestone"
    );
}

#[test]
fn idle_bootstrap_reads_public_message_without_orca_or_model() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("session.jsonl");
    std::fs::write(&transcript, serde_json::json!({"type":"assistant", "message":{"content":[{"type":"thinking","thinking":"PRIVATE"},{"type":"text","text":"Done with the rebase; waiting on CI."}]}}).to_string()).unwrap();
    let root = dir.path().join("status-summaries");
    worker::refresh(
        &root,
        &Input {
            mission: None,
            active: false,
            handle: "not-a-live-terminal".into(),
            label: "Test".into(),
            transcript: Some(transcript),
            report: None,
        },
        2_000_000,
    )
    .unwrap();
    let saved = load(&root, "not-a-live-terminal")
        .unwrap()
        .automatic
        .unwrap();
    assert_eq!(saved.text, "Done with the rebase; waiting on CI.");
    assert_eq!(saved.source, "last message");
}

/// Live local terminals with a mapped Claude transcript, for the ignored model probes.
pub(super) fn live_sessions() -> Vec<(crate::orca::Terminal, PathBuf)> {
    let terminals = crate::orca::OrcaClient::new()
        .terminal_list()
        .unwrap()
        .terminals;
    let hooks =
        crate::claude::hook::load_hook_mappings(&crate::claude::hook::default_session_map_path());
    let mapped = crate::claude::SessionLocator::default().map_terminals(&terminals, Some(&hooks));
    terminals
        .iter()
        .filter_map(|t| {
            let session = mapped.get(&t.handle)?.session()?;
            Some((t.clone(), session.transcript_path.clone()))
        })
        .collect()
}

#[test]
#[ignore = "explicit read-only local model probe; at most eight calls, $0.16 budget"]
fn live_status_probe() {
    let orca = crate::orca::OrcaClient::new();
    let data = crate::claude::hook::data_dir();
    let scratch = tempfile::tempdir().unwrap();
    let now = crate::control::server::now_ms();
    let mut count = 0;
    for (terminal, transcript) in live_sessions() {
        let Ok(screen) = orca.terminal_read_screen(&terminal.handle) else {
            continue;
        };
        let turns = crate::inspector::dossier::transcript_tail(&transcript).unwrap_or_default();
        let report = worker::latest_report(&data, &terminal.handle);
        let evidence = worker::evidence(&screen.tail.join("\n"), &turns, report.as_ref(), now);
        // Raw, as cached before this budget: `load` would already bound it.
        let before = std::fs::read(file(&data.join("status-summaries"), &terminal.handle).unwrap())
            .ok()
            .and_then(|b| serde_json::from_slice::<Cached>(&b).ok())
            .and_then(|c| c.automatic)
            .map_or_else(|| "-".into(), |s| s.text);
        let value = worker::summarize(scratch.path(), &evidence).unwrap();
        let after = bounded(value["result"].as_str().unwrap_or_default());
        println!(
            "STATUS_PROBE {}\n  before ({}): {}\n  after  ({}): {after}\n  cost_usd={}",
            terminal.handle,
            before.chars().count(),
            before.replace('\n', " / "),
            after.chars().count(),
            value["total_cost_usd"]
        );
        count += 1;
        if count == 8 {
            break;
        }
    }
    assert!(count >= 5, "need five mapped current local dwarves");
}

#[test]
fn scan_completion_does_not_bypass_ten_second_cadence() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::new(dir.path());
    service.last_scan = Instant::now();
    let (tx, rx) = mpsc::channel();
    service.running = Some(rx);
    tx.send(()).unwrap();
    assert!(!service.tick(&[], vec![], 1, || panic!("must not launch again")));
    assert!(service.running.is_none());
}

mod status_box {
    use super::*;
    use crate::status_summary::mission::Mission;
    use crate::ui::test_util::{after_clicks, shapes, text_center, texts};
    use eframe::egui::{self, Shape, vec2};

    const NOW: i64 = 6 * 3_600_000;
    const HEADLINE: &str = "Rebasing the merchant settings branch onto main after the checkout rounding change landed, then rerunning every gate.";

    /// A status whose first sentence, [`HEADLINE`], is too long for a 300 pt row.
    fn long() -> String {
        format!("{HEADLINE} Next: open the PR.")
    }

    fn dwarf(id: &str, status: Option<&str>, mission: Option<&str>) -> Node {
        let mut snapshot = crate::model::ClanSnapshot::default();
        snapshot.add_king();
        let mut node = snapshot.nodes.remove(0);
        node.id = crate::model::NodeId(id.into());
        node.status_summary = status.map(|s| summary(s, "auto", NOW - 2 * 60_000));
        node.mission = mission.map(|text| Mission {
            text: text.into(),
            updated_at_ms: NOW - 3 * 3_600_000,
        });
        node
    }

    /// Draws `node`'s Details box in a 300 pt column; returns the frame and the box's height.
    fn pane(ctx: &egui::Context, node: &Node) -> (egui::FullOutput, f32) {
        let mut height = 0.0;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            height = ui
                .allocate_ui(vec2(300.0, 600.0), |ui| show_pane(ui, node, NOW))
                .response
                .rect
                .height();
        });
        output.textures_delta.clear();
        (output, height)
    }

    #[test]
    fn collapsed_is_one_row_with_the_first_sentence_cut_to_the_width() {
        let node = dwarf("a", Some(&long()), Some("Adds merchant settings."));
        let (output, height) = pane(&egui::Context::default(), &node);
        assert!(height <= 30.0, "{height}");
        let headline = shapes(&output)
            .into_iter()
            .find_map(|s| match s {
                Shape::Text(t) if t.galley.text() == HEADLINE => Some(t),
                _ => None,
            })
            .unwrap();
        assert!(headline.galley.elided);
        assert_eq!(headline.galley.rows.len(), 1);
        assert!(headline.pos.x + headline.galley.size().x <= 300.0);
        let age = text_center(&output, "2m").unwrap();
        assert!(age.x > headline.pos.x + headline.galley.size().x);
        assert!(text_center(&output, "Adds merchant settings.").is_none());
    }

    #[test]
    fn expanding_shows_mission_and_full_status_in_the_same_box() {
        let node = dwarf("a", Some(&long()), Some("Adds merchant settings."));
        let mut hover = egui::Color32::TRANSPARENT;
        let output = after_clicks(&[HEADLINE], |ui| {
            hover = crate::ui::tokens::of(ui).p.hover;
            show_pane(ui, &node, NOW);
        });
        let title = text_center(&output, "Status").unwrap();
        assert!(
            text_center(&output, HEADLINE).is_none(),
            "the sentence shows once"
        );
        let mission = text_center(&output, "Adds merchant settings.").unwrap();
        let meta = text_center(&output, "Mission · written 3h ago").unwrap();
        let status = text_center(&output, &long()).unwrap();
        assert!(title.y < mission.y);
        let stamp = text_center(&output, "Status · updated 2 min ago · auto").unwrap();
        assert!(mission.y < meta.y && meta.y < status.y && status.y < stamp.y);
        assert!(text_center(&output, "↻").is_some());
        let boxes: Vec<_> = shapes(&output)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Rect(r) if r.fill == hover => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(boxes.len(), 1);
        assert!(
            [title, mission, meta, status, stamp]
                .iter()
                .all(|p| boxes[0].contains(*p))
        );
    }

    #[test]
    fn without_a_status_the_row_shows_the_mission() {
        let node = dwarf("a", None, Some("Adds merchant settings. Then the toggle."));
        let (output, height) = pane(&egui::Context::default(), &node);
        assert!(height <= 30.0);
        assert!(text_center(&output, "Adds merchant settings.").is_some());
        assert!(text_center(&output, "3h").is_some());
        let output = after_clicks(&["Adds merchant settings."], |ui| {
            show_pane(ui, &node, NOW);
        });
        assert!(text_center(&output, "Mission").is_some());
        assert!(text_center(&output, "Adds merchant settings.").is_none());
        assert!(text_center(&output, "Adds merchant settings. Then the toggle.").is_some());
        assert!(text_center(&output, "Mission · written 3h ago").is_some());
        assert!(!texts(&output).iter().any(|t| t.starts_with("Status ·")));
    }

    #[test]
    fn without_status_or_mission_nothing_is_drawn() {
        let node = dwarf("a", None, None);
        let ctx = egui::Context::default();
        let (output, height) = pane(&ctx, &node);
        assert_eq!(height, 0.0);
        assert!(shapes(&output).is_empty());
        let mut collapsed = true;
        let output = ctx.run_ui(Default::default(), |ui| {
            show_chat(ui, &node, NOW, &mut collapsed);
            assert_eq!(ui.min_rect().height(), 0.0);
        });
        assert!(texts(&output).is_empty());
    }

    #[test]
    fn each_dwarf_keeps_its_own_details_disclosure() {
        let a = dwarf("a", Some("Checking CI. Next: handoff."), None);
        let b = dwarf("b", Some("Reading the tax module. Next: tests."), None);
        let output = after_clicks(&["Checking CI."], |ui| {
            show_pane(ui, &a, NOW);
            show_pane(ui, &b, NOW);
        });
        assert!(text_center(&output, "Checking CI. Next: handoff.").is_some());
        assert!(text_center(&output, "Reading the tax module. Next: tests.").is_none());
        assert!(text_center(&output, "Reading the tax module.").is_some());
    }

    #[test]
    fn headline_is_the_first_sentence_of_the_first_line() {
        for (text, want) in [
            ("Checking CI. Next: handoff.", "Checking CI."),
            ("**Rebased.** Next: `cargo test`.", "Rebased."),
            (
                "\n  Waiting on review!  Then merge.\nNext: X",
                "Waiting on review!",
            ),
            ("Bumped to v1.2. 3 tests left.", "Bumped to v1.2."),
            (
                "Read e.g. the tax module. Done",
                "Read e.g. the tax module.",
            ),
            ("One line, no break", "One line, no break"),
            ("Ends with a dot.", "Ends with a dot."),
            ("", ""),
        ] {
            assert_eq!(headline(text), want, "{text:?}");
        }
    }
}
