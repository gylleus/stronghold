use super::*;
use crate::graveyard::{Agent, Cause, GhostRef, tests::*};
use serde_json::json;

fn bury(fx: &Fixture) -> GhostRef {
    let c = cert(Agent::Claude);
    let usage =
        json!({"id":"one","model":"claude-opus-5","usage":{"input_tokens":10,"output_tokens":5}});
    fx.transcript(
        WT,
        NEW,
        &[
            record("assistant", "2026-11-10T00:00:00Z", "cli", usage.clone()),
            record("assistant", "2026-11-10T00:00:00Z", "cli", usage),
            tool("2026-11-10T00:00:00Z", "Read", json!({})),
        ],
        DIED,
    );
    fx.map(&[(PANE, NEW, "startup", DIED)]);
    fx.graveyard.bury(&c, &fx.sources).unwrap()
}

fn plan(yard: &Graveyard) -> Plan {
    yard.plan(DIED + AGE, |_| None).unwrap()
}

fn apply(yard: &Graveyard) -> Result<usize> {
    let p = plan(yard);
    let digest = p.digest.clone();
    yard.apply(p, &digest, || Ok(plan(yard)))
}

#[test]
fn dry_run_writes_nothing_including_absent_locks_and_daily_starts_off() {
    let fx = Fixture::new();
    let g = bury(&fx);
    let yard = &fx.graveyard;
    fs::remove_file(yard.root.join("index.lock")).unwrap();
    let before = snapshot(yard.root());
    let p = plan(yard);
    assert_eq!(p.moves.len(), 1);
    assert_eq!(p.moves[0].entry.ghost_id, g.ghost_id);
    assert!(!yard.daily_enabled());
    assert_eq!(
        yard.daily_archive(DIED + AGE, &fx.sources.data_dir)
            .unwrap(),
        0
    );
    assert_eq!(p.digest, plan(yard).digest);
    assert!(snapshot(yard.root()) == before);
    assert!(
        yard.plan(DIED + AGE - 1, |_| None)
            .unwrap()
            .moves
            .is_empty()
    );
    assert!(yard.apply(p, "wrong", || unreachable!()).is_err());
    assert!(snapshot(yard.root()) == before);
}

#[test]
fn a_new_pin_changes_the_list_and_refuses_the_whole_run() {
    let fx = Fixture::new();
    let g = bury(&fx);
    let yard = &fx.graveyard;
    let p = plan(yard);
    let digest = p.digest.clone();
    yard.set_pinned(&g.ghost_id, true).unwrap();
    assert!(plan(yard).moves.is_empty());
    assert!(yard.apply(p, &digest, || Ok(plan(yard))).is_err());
    assert!(g.dir.join("soul").exists());
    assert!(!yard.daily_enabled());
}

#[test]
fn recovery_after_the_mark_keeps_stats_and_finishes_deletion() {
    let fx = Fixture::new();
    let g = bury(&fx);
    let yard = &fx.graveyard;
    let old = fs::read(g.dir.join("epitaph.md")).unwrap();
    let c = plan(yard).moves.remove(0);
    let stats = stats::count(&c.dir, &c.manifest).unwrap();
    assert_eq!(stats.tokens.unwrap().total(), 15);
    assert_eq!(stats.estimated_usd_micros, Some(175));
    assert_eq!(stats.tool_calls, Some(1));
    yard.mark(&c, stats).unwrap();
    assert!(g.dir.join("soul").exists());
    let line = yard.entry(&g.ghost_id).unwrap();
    assert!(line.archived_at_ms.is_some() && !line.soul_kept);
    assert_eq!(line.stats, Some(stats));
    assert_eq!(apply(yard).unwrap(), 1);
    assert!(!g.dir.join("soul").exists());
    assert!(fs::read(g.dir.join("epitaph.md")).unwrap() == old);
    assert_eq!(line, yard.entry(&g.ghost_id).unwrap());
    assert!(yard.daily_enabled());
    assert!(plan(yard).moves.is_empty());
}

#[test]
fn missing_pin_corrupt_copy_and_external_soul_are_never_deleted() {
    let fx = Fixture::new();
    let g = bury(&fx);
    let yard = &fx.graveyard;
    let path = g.dir.join("manifest.json");
    let raw = fs::read(&path).unwrap();
    let mut m: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    m.as_object_mut().unwrap().remove("pinned");
    fs::write(&path, m.to_string()).unwrap();
    assert!(plan(yard).moves.is_empty());
    fs::write(&path, raw).unwrap();
    let file = &plan(yard).moves[0].manifest.sessions[0].file;
    let copy = g.dir.join(&file.ghost_path);
    // Keep its size so the stats reader, not the inventory check, rejects it.
    let len = fs::metadata(&copy).unwrap().len();
    fs::write(&copy, vec![0; len as usize]).unwrap();
    assert!(apply(yard).is_err());
    assert!(yard.entry(&g.ghost_id).unwrap().archived_at_ms.is_none());
    assert!(!yard.daily_enabled());
    let soul = g.dir.join("soul");
    let outside = fx.sources.data_dir.join("outside");
    fs::rename(&soul, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &soul).unwrap();
    assert!(plan(yard).moves.is_empty());
    assert!(outside.exists());
}

#[test]
fn summon_and_consult_each_protect_the_ghost() {
    let fx = Fixture::new();
    let g = bury(&fx);
    let yard = &fx.graveyard;
    let lock = store::try_summon_lock(yard.root(), &g.ghost_id)
        .unwrap()
        .unwrap();
    assert!(plan(yard).moves.is_empty());
    drop(lock);
    let lock = store::lock(yard.root(), &store::summon_file(&g.ghost_id)).unwrap();
    lock.lock_shared().unwrap();
    assert!(plan(yard).moves.is_empty());
}

#[test]
fn archived_codex_session_stays_owned_after_worktree_removal() {
    let fx = Fixture::new();
    let id = "01a1c111-0000-7000-8000-00000000000b";
    let original=fx.rollout("2026/11/10",id,&[
        codex_meta(id,None),
        json!({"type":"turn_context","payload":{"model":"gpt-6-astra"}}),
        json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":4}}}}),
        json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":4}}}}),
        json!({"type":"response_item","payload":{"type":"function_call"}}),
    ],DIED);
    let mut c = cert(Agent::Codex);
    c.session_ids = vec![id.into()];
    let yard = &fx.graveyard;
    let g = yard.bury(&c, &fx.sources).unwrap();
    assert_eq!(apply(yard).unwrap(), 1);
    let e = yard.entry(&g.ghost_id).unwrap();
    assert_eq!(e.stats.unwrap().tokens.unwrap().total(), 10);
    assert_eq!(e.stats.unwrap().estimated_usd_micros, Some(64));
    assert_eq!(e.stats.unwrap().tool_calls, Some(1));
    c.cause = Cause::WorktreeRemoved;
    assert!(
        yard.bury(&c, &fx.sources)
            .unwrap_err()
            .is::<crate::graveyard::AlreadyBuried>()
    );
    assert_eq!(yard.list().unwrap(), [e]);
    assert!(original.exists() && !g.dir.join("soul").exists());
}

#[test]
fn old_lines_and_ghosts_without_souls_have_no_invented_measurements() {
    let fx = Fixture::new();
    let yard = &fx.graveyard;
    let g = yard.bury(&cert(Agent::Claude), &fx.sources).unwrap();
    let old = fs::read_to_string(yard.root.join("index.jsonl")).unwrap();
    assert!(!old.contains("archived_at_ms") && !old.contains("stats"));
    assert_eq!(
        serde_json::from_str::<IndexEntry>(&old)
            .unwrap()
            .archived_at_ms,
        None
    );
    apply(yard).unwrap();
    assert_eq!(
        yard.entry(&g.ghost_id).unwrap().stats,
        Some(ArchiveStats::default())
    );
}

#[test]
fn numbered_homes_and_descendants_never_reach_burial() {
    let fx = Fixture::new();
    for path in ["/test/envoy-home-6", "/test/envoy-home/logs"] {
        let mut c = cert(Agent::Claude);
        c.worktree = Some(path.into());
        assert!(fx.graveyard.bury(&c, &fx.sources).is_err());
    }
    assert!(fx.graveyard.list().unwrap().is_empty());
}

#[test]
fn failed_index_append_keeps_soul_and_the_manifest_prevents_recapture() {
    let fx = Fixture::new();
    let g = bury(&fx);
    let yard = &fx.graveyard;
    let c = plan(yard).moves.remove(0);
    let stats = stats::count(&c.dir, &c.manifest).unwrap();
    let index = yard.root().join(store::INDEX_FILE);
    let backup = yard.root().join("previous-index");
    fs::rename(&index, &backup).unwrap();
    fs::create_dir(&index).unwrap();
    assert!(yard.mark(&c, stats).is_err());
    assert!(g.dir.join("soul").is_dir());
    fs::remove_dir(&index).unwrap();
    fs::rename(backup, index).unwrap();
    assert!(yard.entry(&g.ghost_id).unwrap().archived_at_ms.is_none());
    assert!(
        yard.bury(&cert(Agent::Claude), &fx.sources)
            .unwrap_err()
            .is::<crate::graveyard::AlreadyBuried>()
    );
    assert!(yard.restore_soul(&g.ghost_id, &fx.sources).is_err());
    assert_eq!(apply(yard).unwrap(), 1);
    assert_eq!(yard.entry(&g.ghost_id).unwrap().stats, Some(stats));
    assert!(!g.dir.join("soul").exists());
    let detail = yard.detail(&g.ghost_id).unwrap();
    assert!(detail.epitaph.contains("séance") && !detail.epitaph.contains("--resume"));
}
