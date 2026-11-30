use super::*;
use serde_json::json;

fn cloudflare() -> Add {
    Add {
        name: "cloudflare-api".into(),
        transport: Transport::Http,
        address: "https://mcp.cloudflare.com/mcp".into(),
        args: vec![],
        values: BTreeMap::new(),
        targets: Targets::Both,
        replace: false,
    }
}
fn paths(root: &std::path::Path) -> ConfigPaths {
    std::fs::create_dir_all(root.join(".codex")).unwrap();
    ConfigPaths {
        claude: root.join(".claude.json"),
        codex: root.join(".codex/config.toml"),
    }
}
fn save(paths: &ConfigPaths, source: Source, name: &str, value: Option<Value>) {
    let mut servers = read_servers(paths, source).unwrap();
    if let Some(value) = value {
        servers.insert(name.into(), value);
    } else {
        servers.remove(name);
    }
    match source {
        Source::Claude => std::fs::write(
            &paths.claude,
            serde_json::to_vec(&json!({"mcpServers": servers})).unwrap(),
        )
        .unwrap(),
        Source::Codex => std::fs::write(
            &paths.codex,
            toml::to_string(&json!({"mcp_servers": servers})).unwrap(),
        )
        .unwrap(),
    }
}
#[test]
fn commands_preserve_literal_arguments_env_and_headers() {
    let mut add = cloudflare();
    assert_eq!(
        add_command(Source::Claude, &add).args,
        [
            "mcp",
            "add",
            "--scope",
            "user",
            "--transport",
            "http",
            "cloudflare-api",
            "https://mcp.cloudflare.com/mcp"
        ]
    );
    assert_eq!(
        add_command(Source::Codex, &add).args,
        [
            "mcp",
            "add",
            "cloudflare-api",
            "--url",
            "https://mcp.cloudflare.com/mcp"
        ]
    );
    add.targets = Targets::Claude;
    add.values
        .insert("Authorization".into(), "Bearer secret".into());
    assert!(add.validate().is_ok());
    assert_eq!(
        &add_command(Source::Claude, &add).args[8..],
        ["--header", "Authorization: Bearer secret"]
    );
    add.transport = Transport::Stdio;
    add.address = "/some path/server".into();
    add.args = parse_args(r#"["--flag","two words","","$(no shell); `nope`"]"#).unwrap();
    add.values = parse_values(&[("TOKEN".into(), "a=b c".into())], Transport::Stdio).unwrap();
    assert_eq!(
        add_command(Source::Claude, &add).args,
        [
            "mcp",
            "add",
            "--scope",
            "user",
            "cloudflare-api",
            "--env",
            "TOKEN=a=b c",
            "--",
            "/some path/server",
            "--flag",
            "two words",
            "",
            "$(no shell); `nope`"
        ]
    );
    assert_eq!(
        &add_command(Source::Codex, &add).args[..7],
        [
            "mcp",
            "add",
            "cloudflare-api",
            "--env",
            "TOKEN=a=b c",
            "--",
            "/some path/server"
        ]
    );
    assert_eq!(
        remove_command(Source::Claude, "server").args,
        ["mcp", "remove", "--scope", "user", "--", "server"]
    );
    assert_eq!(
        remove_command(Source::Codex, "server").args,
        ["mcp", "remove", "--", "server"]
    );
}
#[test]
fn invalid_inputs_are_rejected_without_echoing_values() {
    assert!(parse_args("--raw shell args").is_err());
    assert!(parse_args("[42]").is_err());
    assert!(parse_args(r#"["\u0000"]"#).is_err());
    for rows in [
        vec![("".into(), "secret".into())],
        vec![("A".into(), "secret\n".into())],
        vec![("A".into(), "x".into()), ("A".into(), "y".into())],
    ] {
        let error = parse_values(&rows, Transport::Stdio).unwrap_err();
        assert!(!error.contains("secret"));
    }
    assert!(
        parse_values(
            &[
                ("Authorization".into(), "a".into()),
                ("authorization".into(), "b".into())
            ],
            Transport::Http
        )
        .is_err()
    );
    let mut add = cloudflare();
    for name in ["", "--bad", "a b", "$(nope)"] {
        add.name = name.into();
        assert!(add.validate().is_err());
    }
    add = cloudflare();
    for url in [
        "file:///tmp/x",
        "https://a:b@example.com",
        "https://example.com?token=secret",
    ] {
        add.address = url.into();
        assert!(add.validate().is_err());
    }
    add = cloudflare();
    add.values.insert("Authorization".into(), "secret".into());
    assert!(add.validate().unwrap_err().contains("Codex"));
}
#[test]
fn duplicates_in_either_config_require_explicit_replace_and_invalid_configs_fail_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(tmp.path());
    save(
        &p,
        Source::Codex,
        "cloudflare-api",
        Some(json!({"url":"https://old.example/mcp"})),
    );
    let mut add = cloudflare();
    add.targets = Targets::Claude;
    let report = apply(&p, &Operation::Add(add), |_| {
        panic!("must refuse before either CLI")
    });
    assert!(report.error.unwrap().contains("already exists"));
    std::fs::write(&p.codex, "[broken").unwrap();
    let report = apply(&p, &Operation::Add(cloudflare()), |_| {
        panic!("invalid config")
    });
    assert!(report.error.is_some());
}
#[test]
fn partial_success_is_reported_and_other_config_entries_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(tmp.path());
    save(
        &p,
        Source::Claude,
        "unrelated",
        Some(json!({"command":"untouched"})),
    );
    let report = apply(&p, &Operation::Add(cloudflare()), |cmd| {
        if cmd.source == Source::Claude {
            save(
                &p,
                cmd.source,
                "cloudflare-api",
                Some(json!({"type":"http","url":"https://mcp.cloudflare.com/mcp"})),
            );
            Exit::Success
        } else {
            Exit::Failed(Some(2))
        }
    });
    assert!(report.outcomes[0].success);
    assert!(!report.outcomes[1].success);
    assert!(report.outcomes[1].message.contains("exit 2"));
    assert!(
        read_servers(&p, Source::Claude)
            .unwrap()
            .contains_key("unrelated")
    );
    assert_eq!(
        super::super::config::read(&p).views()[0].presence,
        [Source::Claude]
    );
}
#[test]
fn saved_despite_failure_is_not_hidden_and_false_success_is_not_trusted() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(tmp.path());
    let report = apply(&p, &Operation::Add(cloudflare()), |cmd| {
        if cmd.source == Source::Claude {
            save(
                &p,
                cmd.source,
                "cloudflare-api",
                Some(json!({"type":"http","url":"https://mcp.cloudflare.com/mcp"})),
            );
            Exit::TimedOut
        } else {
            Exit::Success
        }
    });
    assert!(!report.outcomes[0].success);
    assert!(report.outcomes[0].message.contains("saved"));
    assert!(!report.outcomes[1].success);
    assert!(report.outcomes[1].message.contains("absent"));
}
#[test]
fn failed_replacement_exposes_absence_and_codex_replaces_in_one_command() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(tmp.path());
    for source in [Source::Claude, Source::Codex] {
        save(
            &p,
            source,
            "cloudflare-api",
            Some(json!({"url":"https://old.example/mcp"})),
        );
    }
    let mut add = cloudflare();
    add.replace = true;
    let mut calls = vec![];
    let report = apply(&p, &Operation::Add(add), |cmd| {
        calls.push((cmd.source, cmd.args[1].clone()));
        if cmd.source == Source::Claude && cmd.args[1] == "remove" {
            save(&p, cmd.source, "cloudflare-api", None);
            Exit::Success
        } else {
            Exit::Failed(Some(1))
        }
    });
    assert_eq!(
        calls,
        [
            (Source::Claude, "remove".into()),
            (Source::Claude, "add".into()),
            (Source::Codex, "add".into())
        ]
    );
    assert!(report.outcomes[0].message.contains("absent"));
    assert!(!report.outcomes[1].success);
}
#[test]
fn remove_is_scoped_and_repeated_removal_is_a_noop() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(tmp.path());
    for source in [Source::Claude, Source::Codex] {
        save(
            &p,
            source,
            "cloudflare-api",
            Some(json!({"url":"https://mcp.cloudflare.com/mcp"})),
        );
    }
    let op = Operation::Remove {
        name: "cloudflare-api".into(),
        targets: Targets::Claude,
    };
    let report = apply(&p, &op, |cmd| {
        assert_eq!(cmd.source, Source::Claude);
        save(&p, cmd.source, "cloudflare-api", None);
        Exit::Success
    });
    assert!(report.outcomes[0].success);
    assert!(
        read_servers(&p, Source::Codex)
            .unwrap()
            .contains_key("cloudflare-api")
    );
    assert!(apply(&p, &op, |_| panic!("already absent")).outcomes[0].success);
}
#[test]
fn bounded_runner_hides_output_and_limits_runtime() {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "printf secret; printf secret >&2; exit 7"]);
    assert_eq!(
        run_bounded(&mut cmd, Duration::from_secs(2)),
        Exit::Failed(Some(7))
    );
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "sleep 30"]);
    assert_eq!(
        run_bounded(&mut cmd, Duration::from_millis(50)),
        Exit::TimedOut
    );
}

/// Opt-in real CLI smoke test. All child state is isolated; network and browser launches are denied.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires installed Claude and Codex CLIs; scratch HOME only"]
fn real_clis_cloudflare_scratch_home() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(tmp.path());
    let path = std::env::var_os("PATH").unwrap();
    let run = |spec: &CliCommand| {
        let program = match spec.source {
            Source::Claude => "claude",
            Source::Codex => "codex",
        };
        let binary = std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|p| p.is_file())
            .unwrap();
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.args(["-p", "(version 1)(allow default)(deny network*)(deny process-exec (literal \"/usr/bin/open\"))"])
            .arg(binary).args(&spec.args).env_clear().env("PATH", &path).env("HOME", tmp.path())
            .env("CODEX_HOME", p.codex.parent().unwrap()).current_dir(tmp.path());
        run_bounded(&mut cmd, Duration::from_secs(30))
    };
    let op = Operation::Add(cloudflare());
    let report = apply(&p, &op, run);
    for result in report.outcomes {
        assert!(
            result.success,
            "{}: {}",
            result.source.title(),
            result.message
        );
    }
    let inventory = super::super::config::read(&p).views();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].name, "cloudflare-api");
    assert_eq!(inventory[0].presence, [Source::Claude, Source::Codex]);
    assert!(!inventory[0].differs);
    assert!(apply(&p, &op, |_| panic!("duplicate")).error.is_some());
    let mut replacement = cloudflare();
    replacement.replace = true;
    for r in apply(&p, &Operation::Add(replacement), run).outcomes {
        assert!(r.success, "{}", r.message);
    }
    let report = apply(
        &p,
        &Operation::Remove {
            name: "cloudflare-api".into(),
            targets: Targets::Both,
        },
        run,
    );
    for result in report.outcomes {
        assert!(result.success, "{}", result.message);
    }
    assert!(super::super::config::read(&p).views().is_empty());
    // Real CLI parsing of spaces, multiple env values and literal args.
    let mut add = cloudflare();
    add.transport = Transport::Stdio;
    add.address = "/bin/echo".into();
    add.args = vec!["two words".into(), "--literal".into(), "".into()];
    add.values = BTreeMap::from([
        ("TOKEN".into(), "dummy=with spaces".into()),
        ("SECOND".into(), "dummy".into()),
    ]);
    for r in apply(&p, &Operation::Add(add), run).outcomes {
        assert!(r.success, "{}: {}", r.source.title(), r.message);
    }
}
