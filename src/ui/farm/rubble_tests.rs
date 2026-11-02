use eframe::egui::vec2;

use super::layout::Scene;
use super::layout_tests::{node, scene, snapshot};
use super::rubble::{self, CleanupJob, Health, RubbleView, Site};
use crate::model::{NodeKind, NodeState};
use crate::orca::spawn::Worktree;

fn worktree(name: &str, created_at: i64) -> Worktree {
    Worktree {
        id: format!("repo::/w/{name}"),
        path: format!("/w/{name}"),
        created_at: Some(created_at),
        ..Worktree::default()
    }
}

fn site(name: &str) -> Site {
    Site {
        id: format!("repo::/w/{name}"),
        name: name.into(),
        health: Health::Removable,
        bytes: Some(1024 * 1024 * 1024),
    }
}

fn sites(n: usize) -> Vec<Site> {
    (0..n).map(|i| site(&format!("wt-{i}"))).collect()
}

fn farm() -> Scene {
    scene(&snapshot())
}

#[test]
fn only_planner_stale_entries_are_drawn_and_archive_work_is_distinct() {
    use crate::worktrees::{Plan, PlanEntry, Verdict};
    let mut trees: Vec<_> = [
        "remove",
        "archive",
        "kept",
        "busy",
        "parked",
        "pinned",
        "auto_archive",
    ]
    .iter()
    .enumerate()
    .map(|(i, n)| worktree(n, i as i64))
    .collect();
    trees[5].is_pinned = true;
    let plan = Plan {
        entries: trees
            .iter()
            .map(|w| PlanEntry {
                id: w.id.clone(),
                path: w.path.clone(),
                name: w.name().into(),
                verdict: Verdict {
                    remove: w.name() != "kept" && w.name() != "archive",
                    archivable: w.name() == "archive",
                    archive_required: w.name() == "auto_archive",
                    ..Verdict::default()
                },
                ..PlanEntry::default()
            })
            .collect(),
        ..Plan::default()
    };
    let mut busy = node("worker", NodeKind::Terminal, None, NodeState::Done);
    busy.worktree_path = Some("/w/busy/".into());
    let mut parked = busy.clone();
    parked.worktree_path = Some("/w/parked".into());
    parked.live = false;
    parked.parked_at_ms = Some(1);
    let nodes = [busy, parked];
    let got: Vec<_> = rubble::sites(&trees, &nodes, Some(&plan))
        .into_iter()
        .map(|s| (s.name, s.health))
        .collect();
    assert_eq!(
        got,
        vec![
            ("remove".into(), Health::Removable),
            ("archive".into(), Health::Archive),
            ("auto_archive".into(), Health::Archive)
        ]
    );
    assert!(rubble::sites(&trees, &nodes, None).is_empty());
    assert!(rubble::sites(&trees, &nodes, Some(&Plan::default())).is_empty());
}

#[test]
fn size_and_appearance_grow_with_count_and_bytes_and_are_capped() {
    use rubble::Appearance;
    assert_eq!(Appearance::new(0, u64::MAX).scale, 0.0);
    for bytes in [0, 1024, 1 << 30, 1 << 40, u64::MAX] {
        let mut previous = Appearance::new(0, bytes);
        for count in [1, 2, 8, 32, 1000, usize::MAX] {
            let next = Appearance::new(count, bytes);
            assert!(next.scale >= previous.scale && next.tier >= previous.tier);
            assert!(next.scale <= 2.0 && next.tier <= 3);
            previous = next;
        }
    }
    let mut previous = Appearance::new(1, 0);
    for bytes in [1 << 28, 1 << 30, 1 << 34, 1 << 40, u64::MAX] {
        let next = Appearance::new(1, bytes);
        assert!(next.scale >= previous.scale && next.tier >= previous.tier);
        previous = next;
    }
    assert_eq!(Appearance::new(1, 0).tier, 0);
    assert_eq!(Appearance::new(8, 0).tier, 1);
    assert_eq!(Appearance::new(36, 0).tier, 2);
    assert_eq!(Appearance::new(100, 0).tier, 3);
    assert!(Appearance::new(1, 1 << 34).scale > Appearance::new(1, 0).scale);
}

#[test]
fn shared_heap_stays_beside_portal_and_clear_of_dwarves_at_all_sizes() {
    use super::layout::{self, FarmInput, PORTAL_H, PORTAL_W};
    use eframe::egui::{Rect, pos2};
    for size in [
        vec2(320.0, 400.0),
        vec2(600.0, 600.0),
        vec2(1280.0, 800.0),
        vec2(2400.0, 1400.0),
    ] {
        for waiting in [0, 1, 12, 80] {
            let mut snapshot = snapshot();
            for i in 0..waiting {
                snapshot.nodes.push(node(
                    &format!("waiting-{i}"),
                    NodeKind::Terminal,
                    None,
                    NodeState::NeedsInput,
                ));
            }
            let scene = layout::layout(
                &FarmInput {
                    snapshot: &snapshot,
                    attention: &[],
                    hidden: &Default::default(),
                    pr_ready: &Default::default(),
                    building: &Default::default(),
                    now_ms: 0,
                },
                Rect::from_min_size(pos2(20.0, 30.0), size),
            );
            let portal = Rect::from_min_size(
                scene.user_portal() - vec2(PORTAL_W / 2.0, PORTAL_H) * scene.px,
                vec2(PORTAL_W, PORTAL_H) * scene.px,
            );
            for n in [1, 8, 80, 1000] {
                let sites = sites(n);
                let rubble = rubble::place(&scene, &sites);
                assert_eq!(rubble, rubble::place(&scene, &sites));
                let heap = rubble.heap.as_ref().expect("one heap even in small panes");
                assert_eq!(heap.sites.len(), n);
                assert!(
                    scene.rect.contains_rect(heap.rect()),
                    "{size:?}, {waiting}, {n}"
                );
                assert!(!portal.intersects(heap.rect()));
                assert!(heap.rect().left() > portal.right());
                for dwarf in &scene.dwarves {
                    let body = Rect::from_center_size(dwarf.pos, vec2(dwarf.size, dwarf.size));
                    assert!(
                        !heap.rect().intersects(body),
                        "heap overlaps {:?}",
                        dwarf.spot
                    );
                }
                assert!(rubble::hit(&rubble, heap.rect().center()).is_some());
                assert!(rubble::hit(&rubble, portal.center()).is_none());
            }
        }
    }
    assert!(rubble::place(&farm(), &[]).heap.is_none());
}

#[test]
fn aggregate_tooltip_keeps_sizes_archive_status_and_largest_names() {
    let mut sites = sites(5);
    sites[0].bytes = None;
    sites[1].bytes = Some(9 << 30);
    sites[1].health = Health::Archive;
    let heap = rubble::place(&farm(), &sites).heap.unwrap();
    assert_eq!(heap.bytes, 12 << 30);
    let text = RubbleView::tooltip(&heap);
    assert!(text.contains("5 stale worktrees"));
    assert!(text.contains("12.0 GB total measured"));
    assert!(text.contains("1 size unknown"));
    assert!(text.contains("1 require archive"));
    assert!(text.find("wt-1").unwrap() < text.find("wt-2").unwrap());
    assert!(!text.contains("wt-0"));
    sites[0].bytes = Some(u64::MAX);
    assert_eq!(rubble::place(&farm(), &sites).heap.unwrap().bytes, u64::MAX);
}

/// A heap whose worktree closes bursts; the hammer clears its heaps before the next poll; a gap
/// (the farm off screen) clears nothing.
#[test]
fn closed_worktrees_scatter() {
    let scene = farm();
    let mut view = RubbleView::default();
    view.set(sites(3), None);
    assert_eq!(
        view.layout(&scene, 0.0, false, false)
            .heap
            .unwrap()
            .sites
            .len(),
        3
    );
    assert!(!view.animating());
    view.set(sites(2), None);
    assert_eq!(
        view.layout(&scene, 1.0, false, false)
            .heap
            .unwrap()
            .sites
            .len(),
        2
    );
    assert!(view.animating(), "the closed one scatters");
    assert!(!{
        view.layout(&scene, 10.0, false, false);
        view.animating()
    });

    let job = CleanupJob {
        done: 1,
        total: 2,
        current: Some(site("wt-1").id),
        cleared: vec![site("wt-0").id],
    };
    view.set(sites(2), Some(job));
    let rubble = view.layout(&scene, 11.0, false, false);
    assert!(
        !rubble
            .heap
            .as_ref()
            .unwrap()
            .sites
            .iter()
            .any(|s| s.id == site("wt-0").id),
        "cleared at once"
    );
    assert!(
        rubble
            .heap
            .as_ref()
            .unwrap()
            .sites
            .iter()
            .any(|s| s.id == site("wt-1").id),
        "still being cleared"
    );

    let mut away = RubbleView::default();
    away.set(sites(3), None);
    away.layout(&scene, 0.0, false, false);
    away.set(sites(1), None);
    away.layout(&scene, 60.0, true, false);
    assert!(!away.animating());
}

#[test]
fn each_hammer_contact_emits_dust_chips_and_sparks() {
    use rubble::{ParticleKind, impact_particles};
    for phase in [0.0, 0.32, 0.439, 0.79, 1.0] {
        assert_eq!(impact_particles(phase, 17).count(), 0, "outside contact");
    }
    for cycle in [0.0, 1.0, 2.0] {
        let phase = super::hammer::phase((cycle + 0.55) * super::hammer::CYCLE_S, false);
        let particles: Vec<_> = impact_particles(phase, 17).collect();
        assert_eq!(particles.len(), 12, "bounded on every stroke");
        for kind in [ParticleKind::Dust, ParticleKind::Chip, ParticleKind::Spark] {
            assert!(particles.iter().any(|p| p.kind == kind));
        }
        assert!(particles.iter().any(|p| p.offset.x < -1.0));
        assert!(particles.iter().any(|p| p.offset.x > 1.0));
        assert!(particles.iter().any(|p| p.offset.y < -1.0));
    }
    let early: Vec<_> = impact_particles(0.5, 17).collect();
    let late: Vec<_> = impact_particles(0.74, 17).collect();
    assert!(early.iter().zip(&late).all(|(a, b)| b.alpha < a.alpha));
    assert_eq!(early, impact_particles(0.5, 17).collect::<Vec<_>>());
    assert_ne!(early, impact_particles(0.5, 18).collect::<Vec<_>>());
}

#[test]
fn broken_heap_scatters_solid_chunks_then_fades_without_shrinking() {
    use rubble::{ParticleKind, break_particles};
    let chunks = |age| {
        break_particles(age, 42)
            .filter(|p| p.kind == ParticleKind::Chunk)
            .collect::<Vec<_>>()
    };
    let start = chunks(0.0);
    let flying = chunks(0.4);
    let fading = chunks(1.2);
    assert_eq!(start.len(), 9);
    assert_eq!(flying.len(), 9);
    assert_eq!(fading.len(), 9);
    assert_eq!(
        flying,
        chunks(0.4),
        "sampling does not depend on frame history"
    );
    assert!(flying.iter().any(|p| p.offset.x < -15.0));
    assert!(flying.iter().any(|p| p.offset.x > 15.0));
    for ((a, b), c) in start.iter().zip(&flying).zip(&fading) {
        assert!(b.offset.y < a.offset.y, "chunks fly upward first");
        assert!(c.offset.y > b.offset.y, "gravity brings them back down");
        assert_ne!(a.angle, b.angle, "chunks tumble");
        assert_eq!(a.size, c.size, "solid pieces never shrink away");
        assert_eq!(b.alpha, 1.0);
        assert!(c.alpha > 0.0 && c.alpha < b.alpha);
    }
    assert!(break_particles(0.2, 42).count() <= 37);
    assert_eq!(break_particles(-0.1, 42).count(), 0);
    assert_eq!(break_particles(rubble::BREAK_S, 42).count(), 0);
    assert_eq!(break_particles(10.0, 42).count(), 0);
}

#[test]
fn cleared_heap_bursts_once_and_expires_even_while_cleanup_is_reported() {
    let scene = farm();
    let mut view = RubbleView::default();
    view.set(sites(1), None);
    view.layout(&scene, 0.0, false, false);
    view.set(
        sites(1),
        Some(CleanupJob {
            cleared: vec![site("wt-0").id],
            ..CleanupJob::default()
        }),
    );
    assert!(view.layout(&scene, 1.0, false, false).heap.is_none());
    view.layout(&scene, 1.0 + rubble::BREAK_S, false, false);
    view.set(Vec::new(), None);
    view.layout(&scene, 3.0, false, false);
    assert!(!view.animating(), "poll must not spawn a second burst");
}

#[test]
fn reduced_motion_and_leaving_the_farm_discard_break_effects() {
    let scene = farm();
    for (away, still) in [(true, false), (false, true)] {
        let mut view = RubbleView::default();
        view.set(sites(3), None);
        view.layout(&scene, 0.0, false, false);
        view.set(sites(2), None);
        view.layout(&scene, 0.1, false, false);
        assert!(view.animating());
        view.set(sites(1), None);
        view.layout(&scene, 0.2, away, still);
        assert!(
            !view.animating(),
            "discard existing and newly cleared effects"
        );
        view.layout(&scene, 0.3, false, false);
        assert!(!view.animating(), "never replay suppressed bursts");
    }
}

#[test]
fn bulk_cleanup_caps_bursts_and_drops_them_after_the_fade() {
    let scene = farm();
    let mut view = RubbleView::default();
    view.set(sites(160), None);
    view.layout(&scene, 0.0, false, false);
    view.set(Vec::new(), None);
    view.layout(&scene, 1.0, false, false);
    assert_eq!(view.burst_count(), 1);
    view.layout(&scene, 1.1, false, false);
    assert_eq!(view.burst_count(), 1, "no duplicate bursts");
    view.layout(&scene, 1.0 + rubble::BREAK_S, false, false);
    assert_eq!(view.burst_count(), 0);
    assert!(!view.animating(), "no repaint needed after the fade");
}

#[test]
fn impact_shake_kicks_only_at_contact_and_decays_to_rest() {
    use super::hammer::{CONTACT, IMPACT_SPAN};
    assert_eq!(rubble::impact_shake(CONTACT - 0.001), vec2(0.0, 0.0));
    let kick = rubble::impact_shake(CONTACT).length();
    assert!(kick > 2.5);
    for fraction in [0.25, 0.5, 0.75, 0.95] {
        assert!(
            rubble::impact_shake(CONTACT + IMPACT_SPAN * fraction).length()
                <= kick * (1.0 - fraction).powi(3) + 0.001
        );
    }
    assert_eq!(rubble::impact_shake(CONTACT + IMPACT_SPAN), vec2(0.0, 0.0));
}

#[test]
fn a_heap_becoming_protected_disappears_without_a_demolition_burst() {
    let scene = farm();
    let mut view = RubbleView::default();
    view.set_stale(sites(2), None);
    view.layout(&scene, 0.0, false, false);
    view.set_stale(sites(1), None);
    view.layout(&scene, 0.1, false, false);
    assert_eq!(view.burst_count(), 0);
    view.set_stale(
        vec![],
        Some(CleanupJob {
            cleared: vec![site("wt-0").id],
            ..CleanupJob::default()
        }),
    );
    view.layout(&scene, 0.2, false, false);
    assert_eq!(view.burst_count(), 1, "reported removals still break apart");
}
