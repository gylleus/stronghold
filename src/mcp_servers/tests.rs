use super::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

fn fixtures(claude: Value, codex: &str) -> (tempfile::TempDir, ConfigPaths) {
    let dir = tempfile::tempdir().unwrap();
    let paths = ConfigPaths {
        claude: dir.path().join("claude.json"),
        codex: dir.path().join("codex.toml"),
    };
    std::fs::write(&paths.claude, serde_json::to_vec(&claude).unwrap()).unwrap();
    std::fs::write(&paths.codex, codex).unwrap();
    (dir, paths)
}
#[test]
fn imports_merge_user_scope_only_and_never_serialize_connection_material() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers": {
        "same":{"command":"npx","args":["--token", "zq9Argval"],"env":{"KEY":"zq9Envval"}},
        "http":{"type":"http","url":"https://user:zq9Passval@example.com/mcp?q=zq9Queryval#zq9Fragval","headers":{"Authorization":"Bearer zq9Headerval"}},
        "drift":{"command":"one"}, "bad":null
    },"projects":{"/ignored":{"mcpServers":{"project-secret":{"command":"never"}}}}}),
        r#"
[mcp_servers.same]
command = "npx"
args = ["--token", "zq9Argval"]
enabled = false
[mcp_servers.drift]
command = "two"
[mcp_servers.only]
url = "https://example.com/mcp"
"#,
    );
    let inventory = config::read(&paths);
    let rows = inventory.views();
    assert_eq!(rows.len(), 5);
    let same = rows.iter().find(|r| r.name == "same").unwrap();
    assert!(!same.differs);
    assert_eq!(same.presence, vec![Source::Claude, Source::Codex]);
    assert_eq!(same.endpoints[1].status, Status::Disabled);
    assert!(rows.iter().find(|r| r.name == "drift").unwrap().differs);
    assert_eq!(
        rows.iter().find(|r| r.name == "bad").unwrap().endpoints[0].status,
        Status::Failed
    );
    let serialized = serde_json::to_string(&rows).unwrap();
    let details = rows
        .iter()
        .flat_map(|r| &r.endpoints)
        .map(|e| e.detail.clone())
        .collect::<Vec<_>>()
        .join("\n");
    let diagnostics = sanitize::stderr(
        "context zq9Envval zq9Argval zq9Passval zq9Queryval zq9Fragval zq9Headerval preserved",
        &inventory.entries[0].connection.secrets,
    );
    assert!(diagnostics.starts_with("context ") && diagnostics.ends_with(" preserved"));
    for secret in [
        "zq9Envval",
        "zq9Argval",
        "zq9Passval",
        "zq9Queryval",
        "zq9Fragval",
        "zq9Headerval",
    ] {
        assert!(!serialized.contains(secret));
        assert!(!details.contains(secret));
        assert!(!diagnostics.contains(secret));
    }
    assert!(!serialized.contains("example.com"));
    assert!(details.contains("https://example.com/mcp"));
}
#[test]
fn parse_errors_do_not_echo_file_contents_and_other_source_survives() {
    let (_dir, paths) = fixtures(json!({}), "[mcp_servers.ok]\ncommand='ok'");
    std::fs::write(&paths.claude, "SECRET_BROKEN_JSON").unwrap();
    let i = config::read(&paths);
    assert_eq!(i.entries.len(), 1);
    assert_eq!(i.errors.len(), 1);
    assert!(!i.errors[0].contains("SECRET"));
}
#[test]
fn legacy_sse_helpers_and_remote_entries_are_explicitly_not_probed() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{
            "sse":{"type":"sse","url":"https://example.com/sse"},
            "helper":{"type":"http","url":"https://example.com","headersHelper":"never execute"}
        }}),
        "[mcp_servers.remote]\ncommand='never'\nenvironment_id='remote'",
    );
    let i = config::read(&paths);
    assert!(i.entries.iter().all(|e| e.connection.invalid.is_some()));
}

fn http_server(sse: bool, unauthorized: bool, slow: bool) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        for index in 0..if unauthorized || slow { 1 } else { 4 } {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let mut headers = String::new();
            let mut length = 0;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                headers.push_str(&line.to_lowercase());
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse::<usize>().unwrap();
                }
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            let request: Value = serde_json::from_slice(&bytes).unwrap();
            assert!(headers.contains("x-config-auth: FIXTURE_HEADER".to_lowercase().as_str()));
            if slow {
                std::thread::sleep(Duration::from_millis(150));
                return;
            }
            if unauthorized {
                write!(stream,"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer resource_metadata=\"https://example.com/meta?token=NO_ECHO\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                return;
            }
            if index > 0 {
                assert!(headers.contains("mcp-session-id: test-session"));
            }
            let result = match index {
                0 => {
                    assert_eq!(request["method"], "initialize");
                    json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}}})
                }
                1 => {
                    assert_eq!(request["method"], "notifications/initialized");
                    write!(
                        stream,
                        "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    continue;
                }
                2 => {
                    assert_eq!(request["method"], "tools/list");
                    json!({"tools":[{"name":"first"}],"nextCursor":"page2"})
                }
                _ => {
                    assert_eq!(request["params"]["cursor"], "page2");
                    json!({"tools":[{"name":"second"}]})
                }
            };
            let reply = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
            let body = if sse {
                format!(
                    "event: message\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\"}}\n\ndata: {reply}\n\n"
                )
            } else {
                reply.to_string()
            };
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {}\r\nMcp-Session-Id: test-session\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",if sse {"text/event-stream"} else {"application/json"},body.len(),body).unwrap();
        }
    });
    (format!("http://{address}/mcp"), thread)
}
fn http_probe(url: String, timeout: Duration) -> EndpointView {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{"test":{"type":"http","url":url,"headers":{"X-Config-Auth":"FIXTURE_HEADER"}}}}),
        "",
    );
    let i = config::read(&paths);
    probe::run(
        &i.entries[0].connection,
        Source::Claude,
        timeout,
        &probe::Cancellation::default(),
    )
}
#[test]
fn http_json_and_sse_handshake_session_and_pagination() {
    for sse in [false, true] {
        let (url, thread) = http_server(sse, false, false);
        let result = http_probe(url, Duration::from_secs(2));
        thread.join().unwrap();
        assert_eq!(result.status, Status::Connected, "{:?}", result.reason);
        assert_eq!(result.tools_count, Some(2));
    }
}
#[test]
fn http_401_preserves_only_metadata_presence_and_timeout_is_bounded() {
    let (url, thread) = http_server(false, true, false);
    let result = http_probe(url, Duration::from_secs(2));
    thread.join().unwrap();
    assert_eq!(result.status, Status::OAuthRequired);
    assert!(result.resource_metadata_hint);
    assert!(!serde_json::to_string(&result).unwrap().contains("NO_ECHO"));
    let (url, thread) = http_server(false, false, true);
    let result = http_probe(url, Duration::from_millis(40));
    thread.join().unwrap();
    assert_eq!(result.reason.as_deref(), Some("probe timed out"));
}
fn stdio_probe(script: &str, timeout: Duration) -> EndpointView {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{"stdio":{"command":"/bin/sh","args":["-c",script],"env":{"SECRET":"zq9Stdioval"}}}}),
        "",
    );
    let i = config::read(&paths);
    probe::run(
        &i.entries[0].connection,
        Source::Claude,
        timeout,
        &probe::Cancellation::default(),
    )
}
#[test]
fn stdio_handshake_sanitizes_stderr_and_reports_tools() {
    let result = stdio_probe(
        r#"
read -r init
printf '%s\n' 'zq9Stdioval connection refused https://user:pass@example.com/mcp?q=value' >&2
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}}'
read -r initialized
read -r tools
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"one"}]}}'
sleep 10
"#,
        Duration::from_secs(1),
    );
    assert_eq!(result.status, Status::Connected, "{:?}", result.reason);
    assert_eq!(result.tools_count, Some(1));
    assert!(result.stderr_tail.contains("connection refused"));
    assert!(!result.stderr_tail.contains("zq9Stdioval"));
    assert!(!result.stderr_tail.contains("user:pass"));
}
#[test]
fn stdio_timeout_kills_descendants_and_enoent_is_safe() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("escaped");
    let script = format!("(sleep 0.4; touch '{}') & sleep 10", marker.display());
    let started = Instant::now();
    let result = stdio_probe(&script, Duration::from_millis(60));
    assert_eq!(result.reason.as_deref(), Some("probe timed out"));
    assert!(started.elapsed() < Duration::from_secs(1));
    std::thread::sleep(Duration::from_millis(500));
    assert!(!marker.exists());
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{"missing":{"command":"/not/a/command"}}}),
        "",
    );
    let i = config::read(&paths);
    let result = probe::run(
        &i.entries[0].connection,
        Source::Claude,
        Duration::from_secs(1),
        &probe::Cancellation::default(),
    );
    assert_eq!(result.reason.as_deref(), Some("ENOENT command"));
}
#[test]
fn status_import_is_background_only_and_disabled_servers_never_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("spawned");
    let (_fixtures, paths) = fixtures(
        json!({"mcpServers":{"demand":{"command":"/usr/bin/touch","args":[marker]}}}),
        "[mcp_servers.disabled]\ncommand='/not/a/command'\nenabled=false",
    );
    let mut runtime = Runtime::new(paths);
    assert_eq!(runtime.status()["loading"], true);
    let deadline = Instant::now() + Duration::from_secs(2);
    while runtime.busy() {
        runtime.tick();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!marker.exists());
    assert_eq!(runtime.snapshot.servers.len(), 2);
    assert!(
        runtime
            .snapshot
            .servers
            .iter()
            .flat_map(|r| &r.endpoints)
            .all(|e| e.last_checked_ms.is_none())
    );
}

#[test]
fn argument_assignments_and_encoded_credentials_are_redacted_in_diagnostics() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{"test":{"command":"npx","args":["--api-key=zq9Assignval","DATABASE_URI=postgres://alice:zq9Encoded%76al@example.com/db"],"env":{"DSN":"postgres://user:zq9Dsnval@example.com/db"}}}}),
        "",
    );
    let i = config::read(&paths);
    let output = sanitize::stderr(
        "context zq9Assignval zq9Encodedval zq9Dsnval preserved",
        &i.entries[0].connection.secrets,
    );
    assert!(output.starts_with("context ") && output.ends_with(" preserved"));
    for secret in ["zq9Assignval", "zq9Encodedval", "zq9Dsnval"] {
        assert!(!output.contains(secret));
    }
}
#[test]
fn malformed_arguments_do_not_launch_a_different_command() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{"test":{"command":"npx","args":[9]}}}),
        "",
    );
    let i = config::read(&paths);
    assert_eq!(
        i.entries[0].connection.invalid.as_deref(),
        Some("invalid server definition")
    );
}

#[test]
fn dropping_runtime_kills_active_stdio_process_groups() {
    let dir = tempfile::tempdir().unwrap();
    let started = dir.path().join("started");
    let escaped = dir.path().join("escaped");
    let script = format!(
        "touch '{}'; (sleep 0.4; touch '{}') & sleep 10",
        started.display(),
        escaped.display()
    );
    let (_fixtures, paths) = fixtures(
        json!({"mcpServers":{"drop":{"command":"/bin/sh","args":["-c",script]}}}),
        "",
    );
    let mut runtime = Runtime::new(paths);
    runtime.refresh();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !started.exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(runtime);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!escaped.exists());
}
#[test]
fn disabled_entry_never_runs_even_on_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("disabled");
    let (_fixtures, paths) = fixtures(
        json!({"mcpServers":{"disabled":{"command":"/usr/bin/touch","args":[marker],"enabled":false}}}),
        "",
    );
    let mut runtime = Runtime::new(paths);
    runtime.refresh();
    let deadline = Instant::now() + Duration::from_secs(2);
    while runtime.busy() {
        runtime.tick();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!marker.exists());
    assert_eq!(
        runtime.snapshot.servers[0].endpoints[0].status,
        Status::Disabled
    );
}

#[test]
fn stdio_database_failures_have_actionable_secret_free_reasons() {
    for (message, reason) in [
        (
            "ERROR: READONLY environment variable is no longer supported",
            "READONLY environment variable is no longer supported",
        ),
        (
            "Failed to connect to PostgreSQL",
            "Failed to connect to PostgreSQL",
        ),
        ("connect ECONNREFUSED 127.0.0.1:6432", "connection refused"),
    ] {
        let result = stdio_probe(
            &format!("echo '{message}' >&2; exit 1"),
            Duration::from_secs(1),
        );
        assert_eq!(result.reason.as_deref(), Some(reason));
    }
}

#[test]
fn short_env_values_and_public_arguments_do_not_corrupt_names_or_addresses() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{
            "mcp1":{"command":"npx","args":["--transport","stdio"],"env":{"NODE_NO_WARNINGS":"1","DEBUG":"true"}},
            "mcp2":{"command":"npx"}
        }}),
        "",
    );
    let i = config::read(&paths);
    assert_eq!(
        i.views()
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        vec!["mcp1", "mcp2"]
    );
    let text = sanitize::stderr(
        "stdio connection refused 127.0.0.1:6432 value=1 true",
        &i.entries[0].connection.secrets,
    );
    assert_eq!(
        text,
        "stdio connection refused 127.0.0.1:6432 value=[redacted] [redacted]"
    );
}
#[test]
fn stdout_banners_are_ignored_and_config_path_takes_precedence() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{"test":{"command":"/bin/sh","env":{"PATH":"/usr/bin:/bin"},"args":["-c",r#"
[ "$PATH" = /usr/bin:/bin ] || exit 2
printf 'Starting up\n\n'
read -r init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26"}}'
read -r notification
read -r tools
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}'
"#]}}}),
        "",
    );
    let i = config::read(&paths);
    let result = probe::run(
        &i.entries[0].connection,
        Source::Claude,
        Duration::from_secs(1),
        &probe::Cancellation::default(),
    );
    assert_eq!(result.status, Status::Connected, "{:?}", result.reason);
}
#[test]
fn missing_working_directory_is_not_reported_as_missing_command() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers":{}}),
        "[mcp_servers.test]\ncommand='/bin/sh'\ncwd='/not/a/real/directory'",
    );
    let i = config::read(&paths);
    let result = probe::run(
        &i.entries[0].connection,
        Source::Codex,
        Duration::from_secs(1),
        &probe::Cancellation::default(),
    );
    assert_eq!(
        result.reason.as_deref(),
        Some("working directory is unavailable")
    );
}

#[test]
fn url_scrubbing_and_env_replacement_preserve_diagnostic_context() {
    assert_eq!(
        sanitize::stderr(
            "connected postgres://alice:q7Moss@localhost/db?x=n4Fir",
            &[]
        ),
        "connected postgres://localhost/db"
    );
    assert_eq!(
        sanitize::stderr("before zq9Envval after", &["zq9Envval".into()]),
        "before [redacted] after"
    );
}

#[test]
fn auth_provider_gets_private_original_url_without_leaking_it_to_views() {
    let raw = "https://example.com/mcp?q=q9Mapleval";
    let (_dir, paths) = fixtures(json!({"mcpServers":{"auth":{"type":"http","url":raw}}}), "");
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut runtime = Runtime::new(paths);
    runtime.set_auth_headers(std::sync::Arc::new(move |name, url| {
        tx.send((name.to_owned(), url.to_owned())).unwrap();
        Err(AuthUnavailable::Unavailable)
    }));
    runtime.refresh();
    let deadline = Instant::now() + Duration::from_secs(2);
    while runtime.busy() {
        runtime.tick();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let (name, url) = rx.try_recv().unwrap();
    assert_eq!(name, "auth");
    assert_eq!(url, raw);
    let view = &runtime.snapshot.servers[0].endpoints[0];
    assert!(view.canonical_url.is_none());
    assert_eq!(view.detail, "https://example.com/mcp");
    assert!(
        !serde_json::to_string(&runtime.snapshot)
            .unwrap()
            .contains("q9Mapleval")
    );
}

#[test]
fn unsupported_rows_have_no_login_identity_but_owned_auth_failures_keep_it() {
    let (_dir, paths) = fixtures(
        json!({"mcpServers": {
            "unsupported": {"type":"http", "url":"https://example.com/mcp", "headersHelper":"do-not-run"},
            "owned": {"type":"http", "url":"https://example.com/mcp"}
        }}),
        "",
    );
    let mut inventory = config::read(&paths);
    assert!(
        inventory
            .views()
            .iter()
            .find(|s| s.name == "unsupported")
            .unwrap()
            .endpoints[0]
            .canonical_url
            .is_none()
    );
    let entry = inventory
        .entries
        .iter_mut()
        .find(|e| e.name == "owned")
        .unwrap();
    entry.connection.auth_error = Some(AuthUnavailable::NeedsLogin);
    let view = probe::run(
        &entry.connection,
        entry.source,
        Duration::from_millis(1),
        &probe::cancellation(),
    );
    assert!(view.canonical_url.is_some());
    assert_eq!(view.status, Status::OAuthRequired);
}

#[test]
fn only_exact_owned_header_helpers_keep_login_identity() {
    let url = "https://example.com/mcp";
    let claude = crate::mcp_auth::header_helper_command("owned", url, false).unwrap();
    let codex = crate::mcp_auth::header_helper_command("owned", url, true).unwrap();
    for (source, key, valid) in [
        (Source::Claude, "headersHelper", &claude),
        (Source::Codex, "http_headers_helper", &codex),
    ] {
        for (command, accepted) in [
            (valid.clone(), true),
            (
                crate::mcp_auth::header_helper_command("other", url, true).unwrap(),
                false,
            ),
            (
                crate::mcp_auth::header_helper_command("owned", "https://other.example/mcp", true)
                    .unwrap(),
                false,
            ),
            (format!("{valid}; echo surprise"), false),
            (format!("{valid} --extra"), false),
            ("/tmp/stronghold mcp-headers owned".into(), false),
            ("stronghold mcp-headers owned".into(), false),
        ] {
            let definition = json!({"type":"http", "url":url, key:command});
            let (c, d) = if source == Source::Claude {
                (json!({"mcpServers":{"owned":definition}}), String::new())
            } else {
                (
                    json!({}),
                    toml::to_string(&json!({"mcp_servers":{"owned":definition}})).unwrap(),
                )
            };
            let (_root, paths) = fixtures(c, &d);
            let inventory = config::read(&paths);
            let connection = &inventory.entries[0].connection;
            assert_eq!(connection.invalid.is_none(), accepted);
            assert_eq!(
                inventory.views()[0].endpoints[0].canonical_url.is_some(),
                accepted
            );
            if accepted {
                assert!(matches!(
                    connection.auth_error,
                    Some(AuthUnavailable::NeedsLogin)
                ));
            }
        }
    }
    let (_root, paths) = fixtures(
        json!({}),
        &toml::to_string(
            &json!({"mcp_servers":{"owned":{"url":url,"http_headers_helper":claude}}}),
        )
        .unwrap(),
    );
    assert!(config::read(&paths).entries[0].connection.invalid.is_some());
}
