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

const PR: &str = r#"{"baseRefName":"main","body":"Rolls back the cache warmup.\nFixes the miss spike.","mergedAt":"2026-01-15T09:30:03Z","number":42,"state":"MERGED","title":"Revert cache warmup"}"#;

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
    let quote = "Rolls back the cache warmup.";
    let f = || {
        fact(
            Kind::Pr,
            "acme/web#42",
            quote,
            "the PR rolls back the cache warmup",
        )
    };
    assert!(check(&pr_view(42), f(), &[]));
    let mut absent = f();
    absent.quote = "Rolls forward the cache warmup.".into();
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
    let quote = "Rolls back the cache warmup. Fixes the miss spike.";
    assert!(check(
        &pr_view(42),
        fact(Kind::Pr, "acme/web#42", quote, "it fixes the miss spike"),
        &[]
    ));
}

#[test]
fn a_pr_list_quote_binds_to_the_element_with_that_number() {
    let list = json!([
        {"number": 41, "title": "Enable native cache warmup", "state": "MERGED"},
        {"number": 42, "title": "Revert cache warmup", "state": "MERGED"},
    ]);
    let stream = call(
        "t1",
        "mcp__stronghold__fact_lookup",
        json!({"op": "pr_list", "repo": "acme/web", "search": "warmup"}),
        json!(list.to_string()),
        false,
    );
    let quote = "Enable native cache warmup";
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
    let quote = r#""mergedAt":"2026-01-15T09:30:03Z""#;
    let ok = fact(
        Kind::Pr,
        "acme/web#42",
        quote,
        "merged at 09:30 on 2026-01-15.",
    );
    assert!(check(&pr_view(42), ok, &[]));
    let extra = fact(
        Kind::Pr,
        "acme/web#42",
        quote,
        "merged at 09:30, 40 minutes in",
    );
    assert!(!check(&pr_view(42), extra, &[]));
    let named = fact(
        Kind::Pr,
        "acme/web#42",
        quote,
        "acme/web#42 merged at 09:30",
    );
    assert!(
        check(&pr_view(42), named, &[]),
        "the bound ref's own number"
    );
    let separators = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.01.15", "query": {"match": {"tenant": "acme"}}}),
        json!(json!({"hits": {"total": 1201, "hits": [{"_source": {"message": "fallback served 1201 requests"}}]}}).to_string()),
        false,
    );
    let logged = fact(
        Kind::Log,
        "app-logs-2026.01.15",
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
        json!({"query": "fallback resolved at 09:27 \"ok\""}),
        json!(
            json!({"issues": [], "message": "No issues match 'fallback resolved at 09:27 \"ok\"'"})
                .to_string()
        ),
        false,
    );
    for quote in [
        "fallback resolved at 09:27 \"ok\"",
        "No issues match 'fallback resolved at 09:27 \"ok\"'",
    ] {
        assert!(
            !check(&echo, fact(Kind::Ticket, "list_issues", quote, "c"), &[]),
            "{quote}"
        );
    }
}

#[test]
fn log_quotes_come_only_from_hit_sources() {
    let body = json!({"index": "app-logs-2026.01.15", "body": {"query": {"match": {"tenant": "acme"}},
        "highlight": {"pre_tags": ["resolved fallback for "], "post_tags": [" at 09:22Z"]}}});
    let output = json!({"hits": {"hits": [{
        "_index": "app-logs-2026.01.15",
        "_source": {"tenant": "acme", "message": "library compose failed for tenant acme"},
        "highlight": {"tenant": ["resolved fallback for acme at 09:22Z"]},
        "fields": {"when": ["acme alert resolved at 09:27Z"]},
    }]}});
    let stream = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        body,
        json!(format!("Search results:\n{output}")),
        false,
    );
    let f = |quote: &str| fact(Kind::Log, "app-logs-2026.01.15", quote, "c");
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
        json!({"index": "app-logs-2026.01.15"}),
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
        json!({"identifier": "Cache alert runbook"}),
        json!(json!({"result": "# Cache alert runbook\nThe alert fires when misses pass 30 percent."}).to_string()),
        false,
    );
    let note = fact(
        Kind::Ledger,
        "Cache alert runbook",
        "The alert fires when misses pass 30 percent.",
        "fires at 30 percent",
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
    let quote = "Rolls back the cache warmup.";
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

#[test]
fn claim_numbers_match_whole_numbers_and_only_the_bound_key() {
    let quote = r#""mergedAt":"2026-01-15T09:30:03Z""#;
    for claim in ["it took 3 minutes", "2 PRs reverted it", "merged at 9:30"] {
        assert!(
            !check(
                &pr_view(42),
                fact(Kind::Pr, "acme/web#42", quote, claim),
                &[]
            ),
            "{claim}"
        );
    }
    let unbound = fact(
        Kind::Pr,
        "acme/web#42 merged 17:40, 4200 errors",
        quote,
        "4200 errors at 17:40",
    );
    assert!(
        !check(&pr_view(42), unbound, &[]),
        "ref text beyond the bound number"
    );
    let r = repo();
    let read = call(
        "t1",
        "Read",
        json!({"file_path": r.file}),
        json!("1\tDuration::from_secs(30)"),
        false,
    );
    let ttl = fact(
        Kind::Code,
        "web/src/cache.rs:300",
        "Duration::from_secs(30)",
        "the TTL is 300 seconds",
    );
    assert!(
        !check(&read, ttl, std::slice::from_ref(&r.root)),
        "a line number is not a quoted number"
    );
}

#[test]
fn file_evidence_binds_to_the_file_that_was_read() {
    let r = repo();
    let readme = r.root.join("web/README.md");
    std::fs::write(&readme, "see src/cache.rs\n").unwrap();
    let read = call(
        "t1",
        "Read",
        json!({"file_path": readme.canonicalize().unwrap()}),
        json!("1\tThe cache key is set in web/src/cache.rs by hashing queries."),
        false,
    );
    let f = fact(
        Kind::Code,
        "web/src/cache.rs:1",
        "The cache key is set in web/src/cache.rs by hashing",
        "c",
    );
    assert!(
        !check(&read, f, std::slice::from_ref(&r.root)),
        "a README mentioning the file"
    );
    let grep = call(
        "t2",
        "Grep",
        json!({"pattern": "hash", "path": r.root.join("web"), "output_mode": "content"}),
        json!(format!(
            "{}:3:fn hash_query(q: &str)\n{}:9:docs say hash everything",
            r.file.display(),
            readme.display()
        )),
        false,
    );
    let roots = std::slice::from_ref(&r.root);
    let code = |quote: &str| fact(Kind::Code, "web/src/cache.rs:3", quote, "c");
    assert!(check(&grep, code("fn hash_query(q: &str)"), roots));
    assert!(
        !check(&grep, code("docs say hash everything"), roots),
        "another file's match line"
    );
}

#[test]
fn tickets_bind_to_their_own_list_element() {
    let list = json!({"issues": [
        {"identifier": "ACME-12", "title": "Cache misses after the warmup change"},
        {"identifier": "ACME-123", "title": "Warmup disabled for the storefront"},
    ]});
    let stream = call(
        "t1",
        "mcp__linear__list_issues",
        json!({"query": "warmup"}),
        json!(list.to_string()),
        false,
    );
    let ticket = |key: &str, quote: &str| fact(Kind::Ticket, key, quote, "c");
    assert!(check(
        &stream,
        ticket("ACME-123", "Warmup disabled for the storefront"),
        &[]
    ));
    assert!(
        !check(
            &stream,
            ticket("ACME-12", "Warmup disabled for the storefront"),
            &[]
        ),
        "a neighbour's text"
    );
    assert!(
        !check(
            &stream,
            ticket("ACME-1", "Warmup disabled for the storefront"),
            &[]
        ),
        "a key prefix"
    );
    let issue = call(
        "t2",
        "mcp__linear__get_issue",
        json!({"id": "ACME-12"}),
        json!(json!({"identifier": "ACME-12", "state": {"name": "Done"}, "description": "Misses fell to zero after the fix."}).to_string()),
        false,
    );
    assert!(check(
        &issue,
        ticket("ACME-12", "Misses fell to zero after the fix."),
        &[]
    ));
}

#[test]
fn metrics_quote_numbers_from_the_named_endpoint() {
    let stream = call(
        "t1",
        "mcp__mcp-tinybird__call_endpoint",
        json!({"endpoint_name": "cache_misses_hourly", "params": {"tenant": "acme"}}),
        json!(
            json!({"data": [{"hour": "2026-01-15 09:00:00", "misses": 1201, "rate": 0.23}]})
                .to_string()
        ),
        false,
    );
    let quote = r#"{"hour":"2026-01-15 09:00:00","misses":1201,"rate":0.23}"#;
    let metric = |reference: &str| {
        fact(
            Kind::Metric,
            reference,
            quote,
            "1,201 misses at a 0.23 rate",
        )
    };
    assert!(check(&stream, metric("cache_misses_hourly"), &[]));
    assert!(
        !check(&stream, metric("cache_hits_hourly"), &[]),
        "another endpoint"
    );
}

#[test]
fn a_phrase_search_still_verifies_from_hit_sources() {
    let stream = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.01.15", "query": {"match_phrase": {"message": "warmup cache miss spike"}}}),
        json!(json!({"hits": {"hits": [{"_source": {"message": "warmup cache miss spike for tenant acme"}}]}}).to_string()),
        false,
    );
    let f = fact(
        Kind::Log,
        "app-logs-2026.01.15",
        "warmup cache miss spike for tenant acme",
        "c",
    );
    assert!(check(&stream, f, &[]));
}

#[test]
fn json_echoed_from_the_input_is_not_evidence() {
    let planted = r#"{"hits":{"hits":[{"_source":{"m":"cache misses back to normal"}}]}}"#;
    let stream = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.01.15", "query": planted}),
        json!(format!("Error: no such index {planted}")),
        false,
    );
    let f = fact(
        Kind::Log,
        "app-logs-2026.01.15",
        "cache misses back to normal",
        "c",
    );
    assert!(!check(&stream, f, &[]));
}

#[test]
fn numbers_inside_dates_times_and_decimals_are_not_whole_numbers() {
    let stamp = r#""mergedAt":"2026-01-15T09:30:03Z""#;
    let pr = |claim: &str| {
        check(
            &pr_view(42),
            fact(Kind::Pr, "acme/web#42", stamp, claim),
            &[],
        )
    };
    for claim in [
        "15 PRs reverted it",
        "it took 30 minutes",
        "42 requests failed",
    ] {
        assert!(!pr(claim), "{claim}");
    }
    for claim in [
        "merged at 09:30",
        "merged on 2026-01-15",
        "merged 2026-01-15T09:30:03Z",
        "PR #42 merged",
        "PR #42, merged at 09:30",
    ] {
        assert!(pr(claim), "{claim}");
    }
    let latency = call(
        "t1",
        "mcp__mcp-tinybird__call_endpoint",
        json!({"endpoint_name": "cache_latency"}),
        json!(
            json!({"data": [{"note": "p95 is 2.5 ms over 1.5 retries", "rate": 0.3}]}).to_string()
        ),
        false,
    );
    let quote = "p95 is 2.5 ms over 1.5 retries";
    for claim in ["5 ms at p95", "1 retry on average", "3 errors"] {
        assert!(
            !check(
                &latency,
                fact(Kind::Metric, "cache_latency", quote, claim),
                &[]
            ),
            "{claim}"
        );
    }
    assert!(check(
        &latency,
        fact(Kind::Metric, "cache_latency", quote, "p95 is 2.5 ms"),
        &[]
    ));
}

#[test]
fn log_and_pr_evidence_needs_the_right_index_and_repo() {
    let search = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.01.14"}),
        json!(
            json!({"hits": {"hits": [{"_source": {"message": "cache warmup finished for acme"}}]}})
                .to_string()
        ),
        false,
    );
    let log = |index: &str| fact(Kind::Log, index, "cache warmup finished for acme", "c");
    assert!(check(&search, log("app-logs-2026.01.14"), &[]));
    assert!(
        !check(&search, log("app-logs-2026.01.15"), &[]),
        "another index"
    );
    let other_repo = call(
        "t2",
        "mcp__stronghold__fact_lookup",
        json!({"op": "pr_view", "repo": "acme/api", "number": 42}),
        json!([{"type": "text", "text": PR}]),
        false,
    );
    let quote = "Rolls back the cache warmup.";
    assert!(
        !check(&other_repo, fact(Kind::Pr, "acme/web#42", quote, "c"), &[]),
        "same number, other repo"
    );
}

#[test]
fn a_chunk_of_json_echoed_from_the_input_is_not_evidence() {
    let planted = r#"{"hits":{"hits":[{"_source":{"m":"cache\u0020misses back to normal"}}]}}"#;
    let stream = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.01.15", "query": planted}),
        json!(planted),
        false,
    );
    let quote = r#"{"m":"cache misses back to normal"}"#;
    assert!(!check(
        &stream,
        fact(Kind::Log, "app-logs-2026.01.15", quote, "c"),
        &[]
    ));
}

#[test]
fn a_bound_ticket_reply_wrapping_the_input_is_not_evidence() {
    let stream = call(
        "t1",
        "mcp__linear__get_issue",
        json!({"id": "ACME-12", "query": "warmup is resolved now"}),
        json!(json!({"identifier": "ACME-12", "message": "No match for 'warmup is resolved now' in ACME-12"}).to_string()),
        false,
    );
    let quote = "No match for 'warmup is resolved now' in ACME-12";
    assert!(!check(
        &stream,
        fact(Kind::Ticket, "ACME-12", quote, "c"),
        &[]
    ));
}

#[test]
fn a_query_naming_a_ticket_binds_only_that_tickets_element() {
    let list = json!({"issues": [
        {"identifier": "ACME-12", "title": "Cache misses after the warmup change"},
        {"identifier": "ACME-13", "title": "Warmup disabled for the storefront"},
    ]});
    let stream = call(
        "t1",
        "mcp__linear__list_issues",
        json!({"query": "ACME-12"}),
        json!(list.to_string()),
        false,
    );
    let ticket = |quote: &str| fact(Kind::Ticket, "ACME-12", quote, "c");
    assert!(check(
        &stream,
        ticket("Cache misses after the warmup change"),
        &[]
    ));
    assert!(!check(
        &stream,
        ticket("Warmup disabled for the storefront"),
        &[]
    ));
}

#[test]
fn an_endpoint_binds_by_its_own_name_not_its_columns() {
    let stream = call(
        "t1",
        "mcp__mcp-tinybird__call_endpoint",
        json!({"endpoint_name": "cache_misses_hourly"}),
        json!(
            json!({"data": [{"error_rate": 0.02, "note": "warmup steady across regions"}]})
                .to_string()
        ),
        false,
    );
    let quote = "warmup steady across regions";
    assert!(!check(
        &stream,
        fact(Kind::Metric, "error_rate", quote, "c"),
        &[]
    ));
    assert!(check(
        &stream,
        fact(Kind::Metric, "cache_misses_hourly", quote, "c"),
        &[]
    ));
}

#[test]
fn digits_inside_ids_and_hashes_are_not_numbers() {
    let stream = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.01.15"}),
        json!(json!({"hits": {"hits": [{"_source": {"job": "sync", "trace": "9f3c2a1b", "id": "550e8400-e29b-41d4", "lat": "p95 412ms", "wait": "15m"}}]}}).to_string()),
        false,
    );
    let quote = r#"{"job":"sync","trace":"9f3c2a1b","id":"550e8400-e29b-41d4","lat":"p95 412ms","wait":"15m"}"#;
    let log = |claim: &str| {
        check(
            &stream,
            fact(Kind::Log, "app-logs-2026.01.15", quote, claim),
            &[],
        )
    };
    for claim in [
        "it retried 3 times",
        "9 jobs ran",
        "41 workers",
        "95 requests",
    ] {
        assert!(!log(claim), "{claim}");
    }
    for claim in [
        "p95 latency was 412ms",
        "the wait is 15m",
        "trace 9f3c2a1b ran",
    ] {
        assert!(log(claim), "{claim}");
    }
    for wrong in [
        "trace 9f3c2a1c ran",
        "trace 9ff3c2a1b ran",
        "trace 9f3c2a1 ran",
    ] {
        assert!(!log(wrong), "{wrong}: a hash must occur as a whole word");
    }
}

#[test]
fn unbacked_names_the_first_number_or_id_no_place_holds() {
    let places = [
        r#""mergedAt":"2026-01-15T09:14:07Z""#,
        "acme/web#41",
        "48,217 documents, trace 9f3c2a1b, 95 requests",
        "bounds [0.2,5] and [0.4,500]",
        "logged 2026-01-15 10:31:42,123",
    ];
    assert_eq!(
        unbacked(
            "web#41 merged at 09:14 UTC on 2026-01-15; 48,217 (48217) documents, trace 9f3c2a1b, logged at 10:31:42.",
            &places
        ),
        None
    );
    for (text, first) in [
        ("trace 9f3c2a1 ran", "9f3c2a1"),
        ("merged at 09:1 UTC", "09:1"),
        ("p95 is high", "p95"),
        ("95 requests, p95 high", "p95"),
        ("about 20% failed after web#41", "20"),
        ("web#42 merged", "42"),
        ("threshold 0.25", "0.25"),
        ("threshold 0.4500", "0.4500"),
        ("fires above \u{ff10}.\u{ff12}", "\u{ff10}"),
    ] {
        assert_eq!(unbacked(text, &places).as_deref(), Some(first), "{text}");
    }
}

#[test]
fn an_id_that_prefixes_another_in_its_token_leaves_no_digits_behind() {
    let stream = call(
        "t1",
        "mcp__depict-logs__SearchIndexTool",
        json!({"index": "app-logs-2026.01.15"}),
        json!(json!({"hits": {"hits": [{"_source": {"pods": "12a3-12a34"}}]}}).to_string()),
        false,
    );
    let f = fact(
        Kind::Log,
        "app-logs-2026.01.15",
        r#"{"pods":"12a3-12a34"}"#,
        "pods 12a3-12a34 restarted",
    );
    assert!(check(&stream, f, &[]));
}

#[test]
fn a_get_read_binds_only_the_ticket_it_returns() {
    let issue = call(
        "t1",
        "mcp__linear__get_issue",
        json!({"query": "warmup"}),
        json!(json!({"identifier": "ACME-12", "state": {"name": "Done"}, "description": "Misses fell to zero after the fix."}).to_string()),
        false,
    );
    let quote = "Misses fell to zero after the fix.";
    assert!(check(
        &issue,
        fact(Kind::Ticket, "ACME-12", quote, "c"),
        &[]
    ));
    assert!(!check(
        &issue,
        fact(Kind::Ticket, "ACME-999", quote, "ACME-999 is fixed"),
        &[]
    ));
}

#[test]
fn a_related_tickets_identifier_does_not_bind_a_get_read() {
    let issue = call(
        "t1",
        "mcp__linear__get_issue",
        json!({"query": "warmup"}),
        json!(json!({"identifier": "ACME-12", "parent": {"identifier": "ACME-999"}, "description": "Misses fell to zero after the fix."}).to_string()),
        false,
    );
    let quote = "Misses fell to zero after the fix.";
    assert!(!check(
        &issue,
        fact(Kind::Ticket, "ACME-999", quote, "ACME-999 is fixed"),
        &[]
    ));
}

#[test]
fn a_grep_of_one_file_binds_through_its_path() {
    let r = repo();
    let grep = |path: &Path| {
        call(
            "t1",
            "Grep",
            json!({"pattern": "ttl", "path": path, "output_mode": "content", "-A": 2}),
            json!("3:fn key() {\n4-    let ttl = 900;\n5-    severity: warning"),
            false,
        )
    };
    let roots = std::slice::from_ref(&r.root);
    let f = |reference: &str| {
        fact(
            Kind::Code,
            reference,
            "severity: warning",
            "it is a warning",
        )
    };
    assert!(check(&grep(&r.file), f("web/src/cache.rs:5"), roots));
    assert!(
        !check(&grep(&r.file), f("web/src/other.rs:5"), roots),
        "another file"
    );
    assert!(
        !check(&grep(&r.root), f("web/src/cache.rs:5"), roots),
        "a directory grep needs path prefixes"
    );
}

const RULE: &str = "groups:\n  - name: checkout\n    rules:\n      - alert: CheckoutErrorRateHigh\n        for: 15m\n";

fn git(op: &str, repo: &str, path: Option<&str>, output: &str) -> String {
    let mut input = json!({"op": op, "repo": repo});
    if let Some(path) = path {
        input["path"] = json!(path);
    }
    call(
        "t1",
        "mcp__stronghold__fact_lookup",
        input,
        json!([{"type": "text", "text": output}]),
        false,
    )
}

#[test]
fn a_default_branch_ref_binds_only_a_git_read_of_that_repo_and_path() {
    let quote = "- alert: CheckoutErrorRateHigh";
    let claim = "The alert is defined in the checkout rules";
    let cited = |reference: &str| fact(Kind::Code, reference, quote, claim);
    let show = git(
        "git_show",
        "infra",
        Some("monitoring/rules/checkout.yaml"),
        RULE,
    );
    let main_ref = "infra@origin/main:monitoring/rules/checkout.yaml:4";
    assert!(check(&show, cited(main_ref), &[]));
    assert!(
        check(
            &show,
            cited("/home/k/repo/infra@origin/main:monitoring/rules/checkout.yaml:4"),
            &[]
        ),
        "a ref naming the checkout root"
    );
    let absolute = git(
        "git_show",
        "/home/k/repo/infra/",
        Some("monitoring/rules/checkout.yaml"),
        RULE,
    );
    assert!(
        check(&absolute, cited(main_ref), &[]),
        "repo as a checkout root"
    );
    let grep = git(
        "git_grep",
        "infra",
        None,
        "refs/remotes/origin/main:monitoring/rules/checkout.yaml:4:      - alert: CheckoutErrorRateHigh",
    );
    assert!(check(&grep, cited(main_ref), &[]));
    let printed = "infra@refs/remotes/origin/main:monitoring/rules/checkout.yaml:4";
    assert!(
        check(&grep, cited(printed), &[]),
        "the rev as git grep prints it"
    );
    let log = git(
        "git_log",
        "infra",
        Some("monitoring/rules/checkout.yaml"),
        "a1b2c3d 2026-01-15T09:30:03+00:00 - alert: CheckoutErrorRateHigh added",
    );
    assert!(
        !check(&log, cited(main_ref), &[]),
        "a log doesn't show a line"
    );
    for wrong in [
        "infra@origin/main:monitoring/rules/other.yaml:4",
        "infra@main:monitoring/rules/checkout.yaml:4",
        "web@origin/main:monitoring/rules/checkout.yaml:4",
        "infra@feature-x:monitoring/rules/checkout.yaml:4",
        "infra@origin/main:rules/checkout.yaml:4",
    ] {
        assert!(!check(&show, cited(wrong), &[]), "{wrong}");
        assert!(!check(&grep, cited(wrong), &[]), "{wrong}");
    }
}

#[test]
fn a_worktree_read_never_verifies_a_default_branch_ref() {
    let r = repo();
    let file = r.root.join("wt-infra/monitoring/rules/checkout.yaml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, RULE).unwrap();
    let read = call(
        "t1",
        "Read",
        json!({"file_path": file}),
        json!("     4\t      - alert: CheckoutErrorRateHigh"),
        false,
    );
    // Carries a git lookup's repo and path, so only the class keeps it from binding.
    let grep = call(
        "t1",
        "Grep",
        json!({"pattern": "alert:", "path": file, "repo": "infra"}),
        json!("      - alert: CheckoutErrorRateHigh"),
        false,
    );
    let absolute = format!("infra@origin/main:{}:4", file.display());
    let quote = "- alert: CheckoutErrorRateHigh";
    let claim = "The alert is defined in the checkout rules";
    let roots = [r.root.clone()];
    for main in [
        "infra@origin/main:monitoring/rules/checkout.yaml:4",
        "@origin/main:monitoring/rules/checkout.yaml:4",
        "infra@origin/main/monitoring/rules/checkout.yaml:4",
        "infra@main/monitoring/rules/checkout.yaml:4",
        "infra@remotes/origin/main/monitoring/rules/checkout.yaml:4",
        "infra@ origin/main/monitoring/rules/checkout.yaml:4",
    ] {
        assert!(
            !check(&read, fact(Kind::Code, main, quote, claim), &roots),
            "{main}"
        );
    }
    assert!(!check(
        &grep,
        fact(Kind::Code, &absolute, quote, claim),
        &roots
    ));
    let scoped = r.root.join("web/node_modules/@acme/ui/index.ts");
    std::fs::create_dir_all(scoped.parent().unwrap()).unwrap();
    std::fs::write(
        &scoped,
        "export const alertName = 'CheckoutErrorRateHigh';\n",
    )
    .unwrap();
    let scoped_read = call(
        "t1",
        "Read",
        json!({"file_path": scoped}),
        json!("     1\texport const alertName = 'CheckoutErrorRateHigh';"),
        false,
    );
    let name = "export const alertName = 'CheckoutErrorRateHigh'";
    assert!(
        check(
            &scoped_read,
            fact(
                Kind::Code,
                "web/node_modules/@acme/ui/index.ts:1",
                name,
                claim
            ),
            &roots
        ),
        "a scoped package path is a plain path"
    );
    assert!(check(
        &read,
        fact(
            Kind::Code,
            "wt-infra/monitoring/rules/checkout.yaml:4",
            quote,
            claim
        ),
        &roots
    ));
}

const LOG: &str = "a1b2c3d4e 2026-01-15T09:14:07Z Enroll acme in search cache (#41)\n\
0f9e8d7c6 2026-01-15T10:31:42Z Revert search cache for acme (#43)\n\
5e6f7a8b9 2026-01-15T13:05:18Z Update web to 0123456789abcdef0123456789abcdef01234567 (prod)";

#[test]
fn a_commit_ref_binds_only_a_pathless_log_of_that_repo() {
    let quote = "a1b2c3d4e 2026-01-15T09:14:07Z Enroll acme in search cache";
    let claim = "The search cache enrollment for acme was authored at 2026-01-15T09:14:07Z";
    let cited = |reference: &str| fact(Kind::Code, reference, quote, claim);
    let log = git("git_log", "/home/k/repo/infra", None, LOG);
    assert!(check(&log, cited("infra@origin/main"), &[]));
    let pathed = git("git_log", "infra", Some("clusters/web.yaml"), LOG);
    assert!(
        !check(&pathed, cited("infra@origin/main"), &[]),
        "a log of one path"
    );
    assert!(check(
        &pathed,
        cited("infra@origin/main:clusters/web.yaml"),
        &[]
    ));
    assert!(
        !check(&pathed, cited("infra/clusters/web.yaml"), &[]),
        "a plain path ref never binds a log"
    );
    for wrong in [
        "web@origin/main",
        "infra@feature-x",
        "infra@origin/main:12",
        "infra@origin/main:",
        "infra@origin/main:clusters/web.yaml",
        "infra/clusters/web.yaml",
    ] {
        assert!(!check(&log, cited(wrong), &[]), "{wrong}");
    }
    let show = git("git_show", "infra", Some("clusters/web.yaml"), LOG);
    assert!(
        !check(&show, cited("infra@origin/main"), &[]),
        "commits come from logs"
    );
}

#[test]
fn a_commit_quote_binds_only_inside_the_line_of_its_sha() {
    let log = git("git_log", "infra", None, LOG);
    let bound = |quote: &str, claim: &str| {
        check(
            &log,
            fact(Kind::Code, "infra@origin/main", quote, claim),
            &[],
        )
    };
    assert!(bound(
        "0f9e8d7c6 2026-01-15T10:31:42Z Revert search cache",
        "The revert was authored at 2026-01-15T10:31:42Z"
    ));
    assert!(bound(
        "0f9e8d7c6 2026-01-15T10:31:42Z Revert search cache",
        "Commit 0f9e8d7c6 reverted search cache"
    ));
    assert!(
        !bound(
            "2026-01-15T10:31:42Z Revert search cache for acme",
            "The revert was authored at 2026-01-15T10:31:42Z"
        ),
        "no sha"
    );
    assert!(
        !bound(
            "Update web to 0123456789abcdef0123456789abcdef01234567",
            "web moved to 0123456789abcdef0123456789abcdef01234567"
        ),
        "a sha in a subject is not the line's own"
    );
    assert!(
        !bound(
            "(#41) 0f9e8d7c6 2026-01-15T10:31:42Z Revert",
            "The revert was authored at 2026-01-15T10:31:42Z"
        ),
        "a quote across two commit lines"
    );
    let odd = git(
        "git_log",
        "infra",
        None,
        "release1 2026-01-15T10:00:00Z Tag the release\n\
1a2b3c4 2026-01-15T11:00:00Z Bump to 1a2b3c4d5e6f",
    );
    let odd_bound = |quote: &str, claim: &str| {
        check(
            &odd,
            fact(Kind::Code, "infra@origin/main", quote, claim),
            &[],
        )
    };
    assert!(
        !odd_bound(
            "release1 2026-01-15T10:00:00Z Tag the release",
            "The release was tagged at 2026-01-15T10:00:00Z"
        ),
        "a first word that isn't hex is no sha"
    );
    assert!(
        !odd_bound(
            "2026-01-15T11:00:00Z Bump to 1a2b3c4d5e6f",
            "The bump was authored at 2026-01-15T11:00:00Z"
        ),
        "the line's sha only inside a longer hash"
    );
}

#[test]
fn a_commit_ref_never_binds_log_shaped_text_from_other_reads() {
    let r = repo();
    let changelog = r.root.join("web/CHANGELOG.md");
    std::fs::write(&changelog, LOG).unwrap();
    let read = call(
        "t1",
        "Read",
        json!({"file_path": changelog, "repo": "infra"}),
        json!(format!("     1\t{}", LOG.lines().next().unwrap())),
        false,
    );
    let grep = git(
        "git_grep",
        "infra",
        None,
        "refs/remotes/origin/main:CHANGELOG.md:1:a1b2c3d4e 2026-01-15T09:14:07Z Enroll acme in search cache (#41)",
    );
    let file = gh("acme/infra", "main", "CHANGELOG.md", LOG);
    let quote = "a1b2c3d4e 2026-01-15T09:14:07Z Enroll acme in search cache";
    let claim = "The enrollment was authored at 2026-01-15T09:14:07Z";
    for stream in [read, grep, file] {
        let f = fact(Kind::Code, "infra@origin/main", quote, claim);
        assert!(!check(&stream, f, std::slice::from_ref(&r.root)));
    }
}

fn gh(repo: &str, branch: &str, path: &str, content: &str) -> String {
    call(
        "t1",
        "mcp__stronghold__fact_lookup",
        json!({"op": "gh_file", "repo": repo, "path": path}),
        json!([{"type": "text", "text": format!("{repo}@{branch}:{path}\n{content}")}]),
        false,
    )
}

#[test]
fn a_gh_file_ref_binds_only_the_read_whose_header_names_it() {
    let quote = "- alert: CheckoutErrorRateHigh";
    let claim = "The alert is defined in the checkout rules";
    let cited = |reference: &str| fact(Kind::Code, reference, quote, claim);
    let file = gh("acme/infra", "main", "monitoring/rules/checkout.yaml", RULE);
    let fresh = "acme/infra@main:monitoring/rules/checkout.yaml:4";
    assert!(check(&file, cited(fresh), &[]));
    assert!(check(
        &file,
        cited("ACME/Infra@main:monitoring/rules/checkout.yaml"),
        &[]
    ));
    for wrong in [
        "acme/infra@develop:monitoring/rules/checkout.yaml:4",
        "acme/infra@main:monitoring/rules/other.yaml:4",
        "other/infra@main:monitoring/rules/checkout.yaml:4",
        "infra@origin/main:monitoring/rules/checkout.yaml:4",
        "monitoring/rules/checkout.yaml:4",
        "infra/monitoring/rules/checkout.yaml:4",
    ] {
        assert!(!check(&file, cited(wrong), &[]), "{wrong}");
    }
    let header = "acme/infra@main:monitoring/rules/checkout.yaml";
    assert!(
        !check(
            &file,
            fact(Kind::Code, fresh, header, "It reads the checkout rules"),
            &[]
        ),
        "the header is not evidence"
    );
}

#[test]
fn a_gh_file_ref_never_binds_a_git_read() {
    let show = git(
        "git_show",
        "infra",
        Some("monitoring/rules/checkout.yaml"),
        RULE,
    );
    let grep = git(
        "git_grep",
        "infra",
        None,
        "refs/remotes/origin/main:monitoring/rules/checkout.yaml:4:      - alert: CheckoutErrorRateHigh",
    );
    let log = git("git_log", "infra", None, LOG);
    let rule = (
        "- alert: CheckoutErrorRateHigh",
        "The alert is defined in the checkout rules",
    );
    let commit = (
        "a1b2c3d4e 2026-01-15T09:14:07Z Enroll acme in search cache",
        "The enrollment was authored at 2026-01-15T09:14:07Z",
    );
    for (read, reference, (quote, claim)) in [
        (
            &show,
            "acme/infra@main:monitoring/rules/checkout.yaml:4",
            rule,
        ),
        (
            &grep,
            "acme/infra@main:monitoring/rules/checkout.yaml:4",
            rule,
        ),
        (
            &show,
            "acme/infra@origin/main:monitoring/rules/checkout.yaml:4",
            rule,
        ),
        (
            &grep,
            "acme/infra@origin/main:monitoring/rules/checkout.yaml:4",
            rule,
        ),
        (&log, "acme/infra@origin/main", commit),
    ] {
        let f = fact(Kind::Code, reference, quote, claim);
        assert!(!check(read, f, &[]), "{reference}");
    }
    let f = fact(Kind::Code, "infra@origin/main", commit.0, commit.1);
    assert!(check(&log, f, &[]), "the same log under its clone's name");
}

#[test]
fn a_sha_of_one_digit_block_in_a_claim_must_match_its_letters_too() {
    let log = git(
        "git_log",
        "infra",
        None,
        "1234abc 2026-01-15T10:00:00Z Fix the cache key",
    );
    let bound = |claim: &str| {
        check(
            &log,
            fact(
                Kind::Code,
                "infra@origin/main",
                "1234abc 2026-01-15T10:00:00Z Fix the cache key",
                claim,
            ),
            &[],
        )
    };
    assert!(bound("Commit 1234abc fixed the cache key"));
    assert!(!bound("Commit 1234abd fixed the cache key"));
}
