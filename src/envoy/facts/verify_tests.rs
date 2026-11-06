use super::*;
use serde_json::json;

/// One stream call: the assistant's `tool_use` and its `tool_result`.
fn call(id: &str, name: &str, input: Value, content: Value, is_error: bool) -> String {
    let used = json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
        {"type": "tool_use", "id": id, "name": name, "input": input}]}});
    let result = json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
        {"type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error}]}});
    format!("{used}\n{result}\n")
}

fn fact(kind: Kind, reference: &str, quote: &str, claim: &str) -> Fact {
    Fact {
        id: "f1".into(),
        claim: claim.into(),
        kind,
        reference: reference.into(),
        quote: quote.into(),
        verified: false,
    }
}

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    file: PathBuf,
}

fn repo() -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("web/src/cache.rs");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "fn key() {}\n").unwrap();
    Repo {
        root: root.canonicalize().unwrap(),
        file: file.canonicalize().unwrap(),
        _dir: dir,
    }
}

fn check(stream: &str, f: Fact, roots: &[PathBuf]) -> bool {
    let mut facts = [f];
    verify(&mut facts, &parse(stream).calls, roots);
    facts[0].verified
}

const PR: &str = r#"{"baseRefName":"main","body":"Rolls back the card change.\nFixes the fallback spike.","mergedAt":"2026-11-05T17:12:03Z","number":42,"state":"MERGED","title":"Revert card hydration"}"#;

fn pr_view(number: u64) -> String {
    call(
        "t1",
        "mcp__stronghold__fact_lookup",
        json!({"op": "pr_view", "repo": "acme/web", "number": number}),
        json!([{"type": "text", "text": PR}]),
        false,
    )
}

#[test]
fn a_pr_quote_verifies_only_from_a_successful_read_of_that_pr() {
    let quote = "Rolls back the card change.";
    let f = || {
        fact(
            Kind::Pr,
            "acme/web#42",
            quote,
            "the PR rolls back the card change",
        )
    };
    assert!(check(&pr_view(42), f(), &[]));
    let mut absent = f();
    absent.quote = "Rolls forward the card change.".into();
    assert!(!check(&pr_view(42), absent, &[]), "absent quote");
    assert!(!check(&pr_view(41), f(), &[]), "another PR");
    let mut wrong_kind = f();
    wrong_kind.kind = Kind::Ticket;
    assert!(!check(&pr_view(42), wrong_kind, &[]), "wrong tool kind");
    let error = call(
        "t1",
        "mcp__stronghold__fact_lookup",
        json!({"op": "pr_view", "repo": "acme/web", "number": 42}),
        json!(PR),
        true,
    );
    assert!(!check(&error, f(), &[]), "error result");
}

#[test]
fn json_escaped_text_matches_through_its_string_values() {
    let quote = "Rolls back the card change. Fixes the fallback spike.";
    assert!(check(
        &pr_view(42),
        fact(
            Kind::Pr,
            "acme/web#42",
            quote,
            "it fixes the fallback spike"
        ),
        &[]
    ));
}

#[test]
fn a_pr_list_quote_binds_to_the_element_with_that_number() {
    let list = json!([
        {"number": 41, "title": "Enable native card hydration", "state": "MERGED"},
        {"number": 42, "title": "Revert card hydration", "state": "MERGED"},
    ]);
    let stream = call(
        "t1",
        "mcp__stronghold__fact_lookup",
        json!({"op": "pr_list", "repo": "acme/web", "search": "hydration"}),
        json!(list.to_string()),
        false,
    );
    let quote = "Enable native card hydration";
    assert!(check(
        &stream,
        fact(Kind::Pr, "acme/web#41", quote, "c"),
        &[]
    ));
    assert!(!check(
        &stream,
        fact(Kind::Pr, "acme/web#42", quote, "c"),
        &[]
    ));
}

#[test]
fn every_number_in_the_claim_must_be_in_the_quote() {
    let quote = r#""mergedAt":"2026-11-05T17:12:03Z""#;
    let ok = fact(
        Kind::Pr,
        "acme/web#42",
        quote,
        "merged at 17:12 on 2026-11-05.",
    );
    assert!(check(&pr_view(42), ok, &[]));
    let extra = fact(
        Kind::Pr,
        "acme/web#42",
        quote,
        "merged at 17:12, 40 minutes in",
    );
    assert!(!check(&pr_view(42), extra, &[]));
    let named = fact(
        Kind::Pr,
        "acme/web#42",
        quote,
        "acme/web#42 merged at 17:12",
    );
    assert!(
        check(&pr_view(42), named, &[]),
        "the bound ref's own number"
    );
    let separators = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.11.05", "query": {"match": {"tenant": "acme"}}}),
        json!(json!({"hits": {"total": 1201, "hits": [{"_source": {"message": "fallback served 1201 requests"}}]}}).to_string()),
        false,
    );
    let logged = fact(
        Kind::Log,
        "app-logs-2026.11.05",
        "fallback served 1201 requests",
        "1,201 requests fell back.",
    );
    assert!(check(&separators, logged, &[]));
}

#[test]
fn short_or_punctuation_quotes_never_verify() {
    for quote in ["MERGED", r#"":"","":"#, "\"state\":\""] {
        assert!(
            !check(&pr_view(42), fact(Kind::Pr, "acme/web#42", quote, "c"), &[]),
            "{quote}"
        );
    }
}

#[test]
fn file_reads_verify_code_only_under_the_read_roots() {
    let r = repo();
    let read = |path: &Path| {
        call(
            "t1",
            "Read",
            json!({"file_path": path}),
            json!("1\tfn key() {\n2\t    hash(query, version)\n3\t}"),
            false,
        )
    };
    let quote = "fn key() { hash(query, version)";
    let f = || {
        fact(
            Kind::Code,
            "web/src/cache.rs:2",
            quote,
            "the key hashes query and version",
        )
    };
    assert!(
        check(&read(&r.file), f(), std::slice::from_ref(&r.root)),
        "line prefixes stripped"
    );
    assert!(!check(&read(&r.file), f(), &[]), "outside every root");
    let spill = tempfile::NamedTempFile::new().unwrap();
    assert!(
        !check(&read(spill.path()), f(), std::slice::from_ref(&r.root)),
        "a spilled output file"
    );
    let mut bare = f();
    bare.reference = "cache.rs:2".into();
    assert!(
        !check(&read(&r.file), bare, std::slice::from_ref(&r.root)),
        "ref without a directory"
    );
    let mut guessed = f();
    guessed.reference = "acme-web/src/cache.rs:2".into();
    assert!(
        check(&read(&r.file), guessed, std::slice::from_ref(&r.root)),
        "a guessed repo prefix"
    );
    let mut other = f();
    other.reference = "web/lib/cache.rs:2".into();
    assert!(
        !check(&read(&r.file), other, std::slice::from_ref(&r.root)),
        "another file"
    );
    let glob = call(
        "t1",
        "Glob",
        json!({"pattern": "**/*.rs"}),
        json!(r.file.to_string_lossy()),
        false,
    );
    let mut listed = f();
    listed.quote = r.file.to_string_lossy().into_owned();
    assert!(
        !check(&glob, listed, std::slice::from_ref(&r.root)),
        "Glob never verifies"
    );
}

#[test]
fn quotes_echoing_the_call_input_never_verify() {
    let echo = call(
        "t1",
        "mcp__linear__list_issues",
        json!({"query": "fallback resolved at 17:27 \"ok\""}),
        json!(
            json!({"issues": [], "message": "No issues match 'fallback resolved at 17:27 \"ok\"'"})
                .to_string()
        ),
        false,
    );
    for quote in [
        "fallback resolved at 17:27 \"ok\"",
        "No issues match 'fallback resolved at 17:27 \"ok\"'",
    ] {
        assert!(
            !check(&echo, fact(Kind::Ticket, "list_issues", quote, "c"), &[]),
            "{quote}"
        );
    }
}

#[test]
fn log_quotes_come_only_from_hit_sources() {
    let body = json!({"index": "app-logs-2026.11.05", "body": {"query": {"match": {"tenant": "acme"}},
        "highlight": {"pre_tags": ["resolved fallback for "], "post_tags": [" at 17:22Z"]}}});
    let output = json!({"hits": {"hits": [{
        "_index": "app-logs-2026.11.05",
        "_source": {"tenant": "acme", "message": "library compose failed for tenant acme"},
        "highlight": {"tenant": ["resolved fallback for acme at 17:22Z"]},
        "fields": {"when": ["acme alert resolved at 17:27Z"]},
    }]}});
    let stream = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        body,
        json!(format!("Search results:\n{output}")),
        false,
    );
    let f = |quote: &str| fact(Kind::Log, "app-logs-2026.11.05", quote, "c");
    assert!(check(
        &stream,
        f("library compose failed for tenant acme"),
        &[]
    ));
    assert!(
        !check(&stream, f("resolved fallback for acme"), &[]),
        "highlight"
    );
    assert!(
        !check(&stream, f("acme alert resolved"), &[]),
        "formatted field"
    );
    let count = call(
        "t2",
        "mcp__depict-logs__CountTool",
        json!({"index": "app-logs-2026.11.05"}),
        json!("failed to parse date field [library compose failed for tenant acme]"),
        false,
    );
    assert!(
        !check(&count, f("library compose failed for tenant acme"), &[]),
        "Count never verifies"
    );
}

#[test]
fn slack_and_ledger_facts_verify_from_their_own_reads() {
    let slack = call(
        "t1",
        "mcp__stronghold__fact_slack",
        json!({"method": "conversations.history", "channel": "C1"}),
        json!(json!({"channel": "C1", "messages": [{"ts": "1700000000.000100", "text": "Alert resolved for acme"}]}).to_string()),
        false,
    );
    assert!(check(
        &slack,
        fact(
            Kind::Slack,
            "C1:1700000000.000100",
            "Alert resolved for acme",
            "c"
        ),
        &[]
    ));
    assert!(!check(
        &slack,
        fact(
            Kind::Slack,
            "C1:1700000000.000999",
            "Alert resolved for acme",
            "c"
        ),
        &[]
    ));
    let ledger = call(
        "t2",
        "mcp__ledger__read_note",
        json!({"identifier": "Fallback alert runbook"}),
        json!(json!({"result": "# Fallback alert runbook\nThe alert fires when fallbacks pass 20 percent."}).to_string()),
        false,
    );
    let note = fact(
        Kind::Ledger,
        "Fallback alert runbook",
        "The alert fires when fallbacks pass 20 percent.",
        "fires at 20 percent",
    );
    assert!(check(&ledger, note, &[]));
    assert!(!Kind::Slack.independent() && !Kind::Ledger.independent());
}

#[test]
fn subagent_threads_are_ignored() {
    let mut stream = pr_view(42);
    stream = stream.replace(
        "\"parent_tool_use_id\":null",
        "\"parent_tool_use_id\":\"toolu_parent\"",
    );
    let quote = "Rolls back the card change.";
    assert!(!check(
        &stream,
        fact(Kind::Pr, "acme/web#42", quote, "c"),
        &[]
    ));
}

#[test]
fn the_recorded_run_shape_parses_its_result() {
    let text = include_str!("../../../tests/fixtures/envoy-facts/run.jsonl");
    let parsed = parse(text);
    assert_eq!(parsed.subtype.as_deref(), Some("success"));
    assert!(parsed.cost_usd.is_some_and(|c| c > 0.0));
    assert!(parsed.structured.is_some());
    assert!(
        parsed
            .calls
            .iter()
            .any(|c| c.name == "mcp__stronghold__fact_lookup")
    );
}
