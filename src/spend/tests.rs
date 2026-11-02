use super::*;
use serde_json::json;
use tempfile::TempDir;

fn claude(id: &str, session: &str, at: &str) -> Value {
    json!({"type":"assistant", "sessionId":session, "timestamp":at,
        "message":{"id":id,"model":"claude-test", "usage":{"input_tokens":2,
            "output_tokens":10,"cache_read_input_tokens":100,"cache_creation_input_tokens":5}}})
}
fn total(at: &str, input: u64, cache: u64, output: u64) -> Value {
    json!({"type":"event_msg", "timestamp":at,"payload":{"type":"token_count","info":{
        "total_token_usage":{"input_tokens":input,"cached_input_tokens":cache,"output_tokens":output},
        "last_token_usage":{"input_tokens":999999,"output_tokens":999999}}}})
}
fn meta(id: &str, at: &str) -> Value {
    json!({"type":"session_meta","timestamp":at,"payload":{"id":id,"timestamp":at}})
}
fn model(name: &str) -> Value {
    json!({"type":"turn_context","payload":{"model":name}})
}
fn append(path: &Path, records: &[Value]) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    for record in records {
        writeln!(f, "{record}").unwrap();
    }
}
fn utc() -> TimeZone {
    TimeZone::UTC
}

#[test]
fn calendar_days_use_local_midnight_and_dst() {
    let zone = TimeZone::get("Europe/Stockholm").unwrap();
    assert_eq!(day_at("2026-10-21T21:59:59Z", &zone).unwrap(), "2026-10-21");
    assert_eq!(day_at("2026-10-21T22:00:00Z", &zone).unwrap(), "2026-10-22");
    assert_eq!(day_at("2026-10-25T22:30:00Z", &zone).unwrap(), "2026-10-25");
    assert_eq!(day_at("2026-10-25T23:00:00Z", &zone).unwrap(), "2026-10-26");
    assert_eq!(day_at("invalid", &zone), None);
}

#[test]
fn claude_dedupes_across_blocks_forks_files_and_restarts() {
    let tmp = TempDir::new().unwrap();
    let original = tmp.path().join("s.jsonl");
    let fork = tmp.path().join("fork.jsonl");
    let record = claude("message-1", "s", "2026-10-21T23:59:59Z");
    append(&original, &[record.clone(), record.clone()]);
    append(
        &fork,
        &[record, claude("message-2", "fork", "2026-10-22T00:00:00Z")],
    );
    let mut ledger = Ledger::default();
    ledger.read(&fork, "Claude", &utc()).unwrap();
    ledger.read(&original, "Claude", &utc()).unwrap();
    assert_eq!(ledger.days["2026-10-21"].tokens.output, 10);
    assert_eq!(ledger.days["2026-10-21"].agents["Claude:s"].output, 10);
    assert_eq!(ledger.days["2026-10-22"].tokens.output, 10);
    let checkpoint = tmp.path().join("ledger.json");
    ledger.save(&checkpoint).unwrap();
    let mut ledger = Ledger::load(&checkpoint).unwrap();
    assert_eq!(
        ledger.read(&original, "Claude", &utc()).unwrap(),
        (0, false)
    );
    append(
        &original,
        &[claude("message-3", "s", "2026-10-22T01:00:00Z")],
    );
    ledger.read(&original, "Claude", &utc()).unwrap();
    assert_eq!(ledger.days["2026-10-22"].tokens.output, 20);
    fs::write(&original, "").unwrap();
    ledger.read(&original, "Claude", &utc()).unwrap();
    append(
        &original,
        &[claude("message-1", "s", "2026-10-21T23:59:59Z")],
    );
    ledger.read(&original, "Claude", &utc()).unwrap();
    assert_eq!(ledger.days["2026-10-21"].tokens.output, 10);
}

#[test]
fn codex_deltas_cross_midnight_and_models_without_double_counting_cache_or_reasoning() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("rollout.jsonl");
    append(
        &path,
        &[
            meta("s", "2026-10-21T20:00:00Z"),
            model("gpt-a"),
            total("2026-10-21T23:59:59Z", 1000, 800, 100),
            model("gpt-b"),
            total("2026-10-22T00:00:01Z", 1200, 950, 140),
            total("2026-10-22T00:00:02Z", 1200, 950, 140),
        ],
    );
    let mut ledger = Ledger::default();
    ledger.read(&path, "Codex", &utc()).unwrap();
    assert_eq!(
        ledger.days["2026-10-21"].tokens,
        TokenCounts {
            input: 200,
            output: 100,
            cache_read: 800,
            cache_creation: 0
        }
    );
    assert_eq!(
        ledger.days["2026-10-22"].tokens,
        TokenCounts {
            input: 50,
            output: 40,
            cache_read: 150,
            cache_creation: 0
        }
    );
    assert_eq!(ledger.days["2026-10-22"].models["Codex / gpt-b"].output, 40);
    let checkpoint = tmp.path().join("ledger.json");
    ledger.save(&checkpoint).unwrap();
    let mut ledger = Ledger::load(&checkpoint).unwrap();
    append(&path, &[total("2026-10-22T01:00:00Z", 1300, 1000, 150)]);
    ledger.read(&path, "Codex", &utc()).unwrap();
    assert_eq!(ledger.days["2026-10-22"].tokens.output, 50);
}

#[test]
fn codex_fork_prefix_is_baseline_even_when_fork_scanned_first() {
    let tmp = TempDir::new().unwrap();
    let parent = tmp.path().join("parent.jsonl");
    let fork = tmp.path().join("fork.jsonl");
    let inherited = total("2026-10-21T23:00:00Z", 1000, 800, 100);
    append(
        &parent,
        &[
            meta("parent", "2026-10-21T20:00:00Z"),
            model("gpt"),
            inherited.clone(),
        ],
    );
    append(
        &fork,
        &[
            meta("fork", "2026-10-22T00:00:00Z"),
            model("gpt"),
            inherited,
            total("2026-10-22T01:00:00Z", 1100, 850, 120),
        ],
    );
    let mut ledger = Ledger::default();
    ledger.read(&fork, "Codex", &utc()).unwrap();
    ledger.read(&parent, "Codex", &utc()).unwrap();
    assert_eq!(ledger.days["2026-10-21"].tokens.output, 100);
    assert_eq!(ledger.days["2026-10-21"].agents["Codex:parent"].output, 100);
    assert_eq!(ledger.days["2026-10-22"].agents["Codex:fork"].output, 20);
    let copied = tmp.path().join("resumed.jsonl");
    fs::copy(&parent, &copied).unwrap();
    ledger.read(&copied, "Codex", &utc()).unwrap();
    assert_eq!(ledger.days["2026-10-21"].tokens.output, 100);
}

#[test]
fn counter_reset_and_raw_delta_split() {
    let previous = RawTokenUsage {
        input_tokens: 1000,
        cached_input_tokens: 800,
        output_tokens: 100,
        ..Default::default()
    };
    let reset = RawTokenUsage {
        input_tokens: 100,
        cached_input_tokens: 40,
        cache_write_input_tokens: 10,
        output_tokens: 20,
        reasoning_output_tokens: 15,
        ..Default::default()
    };
    assert_eq!(
        delta(reset, previous),
        TokenCounts {
            input: 50,
            cache_read: 40,
            cache_creation: 10,
            output: 20
        }
    );
    let next = RawTokenUsage {
        input_tokens: 1200,
        cached_input_tokens: 1100,
        output_tokens: 120,
        ..Default::default()
    };
    assert_eq!(
        delta(next, previous).input,
        0,
        "split deltas, not differences of already-split totals"
    );
}

#[test]
fn discovery_includes_unmapped_subagents_and_partial_lines_wait() {
    let tmp = TempDir::new().unwrap();
    let subdir = tmp.path().join("project/session/subagents");
    fs::create_dir_all(&subdir).unwrap();
    let path = subdir.join("agent-child.jsonl");
    let record = claude("child-message", "session", "2026-10-22T00:00:00Z");
    let text = record.to_string();
    fs::write(&path, &text[..text.len() / 2]).unwrap();
    let mut files = Vec::new();
    discover(tmp.path(), &mut files).unwrap();
    assert_eq!(files, vec![path.clone()]);
    let mut ledger = Ledger::default();
    assert_eq!(ledger.read(&path, "Claude", &utc()).unwrap(), (0, false));
    let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(f, "{}", &text[text.len() / 2..]).unwrap();
    ledger.read(&path, "Claude", &utc()).unwrap();
    assert_eq!(
        ledger.days["2026-10-22"].agents["Claude:session/agent-child"].output,
        10
    );
    let mut synthetic = claude("synthetic", "session", "2026-10-22T00:00:00Z");
    synthetic["message"]["model"] = json!("<synthetic>");
    append(&path, &[synthetic]);
    ledger.read(&path, "Claude", &utc()).unwrap();
    assert_eq!(ledger.days["2026-10-22"].tokens.output, 10);
}

#[test]
fn corrupt_checkpoint_is_not_silently_discarded() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("ledger.json");
    fs::write(&path, "{broken").unwrap();
    assert!(Ledger::load(&path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
}

#[test]
fn estimates_price_each_token_kind_and_cache_duration_separately() {
    use super::pricing::Estimate;
    let tokens = TokenCounts {
        input: 1_000_000,
        output: 1_000_000,
        cache_read: 1_000_000,
        cache_creation: 2_000_000,
    };
    let claude = Estimate::model("Claude / claude-opus-5-5", &tokens, 1_000_000);
    assert!((claude.usd - 37.2).abs() < 1e-9); // 4 + 20 + .2 + 5 + 8
    let codex = Estimate::model("Codex / gpt-6.1-sol", &tokens, 0);
    assert!((codex.usd - 17.1).abs() < 1e-9); // 2 + 10 + .1 + 2*2.5
    let dated = Estimate::model("Claude / claude-haiku-4-5-20251001", &tokens, 1_000_000);
    assert!((dated.usd - 9.35).abs() < 1e-9);
    for model in [
        "Codex / unknown",
        "Codex / codex-auto-review",
        "Claude / claude-opus-5-unknown",
        "Claude / claude-opus-5-6",
    ] {
        assert_eq!(Estimate::model(model, &tokens, 0).unpriced_models.len(), 1);
    }
    assert_eq!(
        Estimate::model(
            "Claude / claude-opus-5",
            &TokenCounts {
                input: 1,
                ..Default::default()
            },
            0
        )
        .label(),
        "≈ < $0.01"
    );
}

#[test]
fn claude_cache_ttl_and_session_models_survive_restart_without_double_counting() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("s.jsonl");
    let mut first = claude("m1", "s", "2026-11-02T10:00:00Z");
    first["message"]["model"] = json!("claude-opus-5-5");
    first["message"]["usage"]["cache_creation"] =
        json!({"ephemeral_5m_input_tokens":2,"ephemeral_1h_input_tokens":3});
    append(&path, &[first.clone(), first]);
    let mut ledger = Ledger::default();
    ledger.read(&path, "Claude", &utc()).unwrap();
    let checkpoint = tmp.path().join("ledger.json");
    ledger.save(&checkpoint).unwrap();
    let mut ledger = Ledger::load(&checkpoint).unwrap();
    let mut second = claude("m2", "s", "2026-11-02T11:00:00Z");
    second["message"]["model"] = json!("claude-sonnet-5-5");
    second["message"]["usage"]["cache_creation"] = Value::Null;
    append(&path, &[second]);
    ledger.read(&path, "Claude", &utc()).unwrap();
    let day = &ledger.days["2026-11-02"];
    assert_eq!(day.cache_write_1h["Claude / claude-opus-5-5"], 3);
    assert_eq!(day.agent_models["Claude:s"].len(), 2);
    let snapshot = ledger.snapshot(false, None);
    let costs = &snapshot.costs["2026-11-02"];
    let expected = (2.0 * 4.0
        + 10.0 * 20.0
        + 100.0 * 0.2
        + 2.0 * 5.0
        + 3.0 * 8.0
        + 2.0 * 2.0
        + 10.0 * 10.0
        + 100.0 * 0.1
        + 5.0 * 2.5)
        / 1_000_000.0;
    assert!((costs.total.usd - expected).abs() < 1e-12);
    assert_eq!(costs.agents["Claude:s"].usd, costs.total.usd);
    assert_eq!(costs.agents["Claude:s"].unattributed_tokens, 0);
}

#[test]
fn legacy_checkpoint_retains_offsets_and_history_and_prices_without_rescan() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("s.jsonl");
    let mut record = claude("legacy", "s", "2026-11-01T10:00:00Z");
    record["message"]["model"] = json!("claude-opus-5-5");
    append(&path, &[record]);
    let mut ledger = Ledger::default();
    ledger.read(&path, "Claude", &utc()).unwrap();
    let mut legacy = serde_json::to_value(&ledger).unwrap();
    for day in legacy["days"].as_object_mut().unwrap().values_mut() {
        day.as_object_mut().unwrap().remove("cache_write_1h");
        day.as_object_mut().unwrap().remove("agent_models");
    }
    let checkpoint = tmp.path().join("ledger.json");
    fs::write(&checkpoint, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let mut loaded = Ledger::load(&checkpoint).unwrap();
    assert_eq!(loaded.seen, ledger.seen);
    assert_eq!(loaded.files[&path].offset, ledger.files[&path].offset);
    assert_eq!(loaded.read(&path, "Claude", &utc()).unwrap(), (0, false));
    fs::remove_file(&path).unwrap(); // Estimates need only the checkpoint.
    let snapshot = loaded.snapshot(false, None);
    assert_eq!(
        snapshot.days["2026-11-01"].tokens,
        ledger.days["2026-11-01"].tokens
    );
    assert!((snapshot.all_time_cost.total.usd - 253.0 / 1_000_000.0).abs() < 1e-12);
    assert_eq!(
        snapshot.all_time_cost.agents["Claude:s"].unattributed_tokens,
        117
    );
    loaded.record(
        "new".into(),
        "2026-11-02".into(),
        "Claude",
        "claude-opus-5-5",
        "Claude:s".into(),
        ModelUsage {
            tokens: TokenCounts {
                output: 1_000_000,
                ..Default::default()
            },
            cache_write_1h: 0,
        },
    );
    loaded.save(&checkpoint).unwrap();
    let snapshot = Ledger::load(&checkpoint).unwrap().snapshot(false, None);
    assert_eq!(snapshot.all_time_cost.agents["Claude:s"].usd, 20.0);
    assert_eq!(
        snapshot.all_time_cost.agents["Claude:s"].unattributed_tokens,
        117
    );
    assert!(
        snapshot.all_time_cost.agents["Claude:s"]
            .label()
            .contains("+ unpriced history")
    );
}

#[test]
fn all_time_estimates_deduplicate_unpriced_models_across_days() {
    let mut ledger = Ledger::default();
    for (i, model) in ["unknown", "unknown", "codex-auto-review", "gpt-6.1-sol"]
        .iter()
        .enumerate()
    {
        ledger.record(
            i.to_string(),
            format!("2026-11-0{}", i + 1),
            "Codex",
            model,
            "Codex:s".into(),
            ModelUsage {
                tokens: TokenCounts {
                    output: 1_000_000,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
    }
    let snapshot = ledger.snapshot(false, None);
    assert_eq!(
        snapshot.all_time_cost.total.label(),
        "≈ $10.00 + 2 unpriced models"
    );
    assert_eq!(
        snapshot.all_time_cost.agents["Codex:s"].label(),
        "≈ $10.00 + 2 unpriced models"
    );
    assert!(
        snapshot
            .all_time_cost
            .total
            .detail()
            .contains("Codex / unknown")
    );
}

#[test]
fn codex_model_switch_prices_raw_deltas_including_cache_writes() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("codex.jsonl");
    let mut first = total("2026-11-02T10:00:00Z", 1_000_000, 800_000, 100_000);
    first["payload"]["info"]["total_token_usage"]["cache_write_input_tokens"] = json!(100_000);
    let mut second = total("2026-11-02T11:00:00Z", 2_000_000, 1_600_000, 200_000);
    second["payload"]["info"]["total_token_usage"]["cache_write_input_tokens"] = json!(200_000);
    append(
        &path,
        &[
            meta("s", "2026-11-02T09:00:00Z"),
            model("gpt-6-astra"),
            first,
            model("gpt-6.1-sol"),
            second.clone(),
            second,
        ],
    );
    let mut ledger = Ledger::default();
    ledger.read(&path, "Codex", &utc()).unwrap();
    let snapshot = ledger.snapshot(false, None);
    let costs = &snapshot.all_time_cost;
    assert!((costs.models["Codex / gpt-6-astra"].usd - 8.05).abs() < 1e-12);
    assert!((costs.models["Codex / gpt-6.1-sol"].usd - 1.53).abs() < 1e-12);
    assert!((costs.total.usd - 9.58).abs() < 1e-12);
    assert_eq!(costs.agents["Codex:s"].usd, costs.total.usd);
}
