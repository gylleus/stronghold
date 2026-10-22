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
