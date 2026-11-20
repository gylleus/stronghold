//! Replays a recorded Slack thread through the real Envoy core in dry run; nothing is posted.
//!
//! `cargo run --example envoy_replay -- [--thread <conversations.replies JSON>] [--data <dir>]
//! [--live-envoy] [--live-helper] [--stronghold <exe>] [--owner <github owner>]
//! [--user-id <id>] [--channel <id>] [--asker-name <name>] [--envoy-model <model>]
//! [--fact-effort <low|medium|high|xhigh|max>] [--event-ts <ts>] [--context <file>]
//! [--instruction <file>] [--no-helper] [--no-probes] [--tool-definitions <file>]
//! [--dump-tools <file>] [--owned-thread] [--approved-proposal <file>]`
//!
//! `--live-envoy` asks a one-shot `claude -p` with the Envoy's system prompt and no tools for
//! the `envoy_triage`, `envoy_find_facts` and `envoy_draft` arguments it would send;
//! `--live-helper` runs a real read-only fact-finder. Without them, recorded answers stand in.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use stronghold::app::envoy::replay::{self, Driver, FactPaths, FixtureSlack};
use stronghold::envoy::channel::{EventKind, InboundEvent};
use stronghold::envoy::drafts::DraftStatus;
use stronghold::envoy::settings::EnvoySettings;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn value(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

const SANITIZED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/envoy/bot-alert-thread.json"
);
const RECORDED_STREAM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/envoy-facts/bot-alert-run.jsonl"
);

fn section(title: &str) {
    println!("\n## {title}\n");
}

/// An app reply as JSON, or its refusal.
fn shown(reply: &std::result::Result<Value, String>) -> String {
    match reply {
        Ok(value) => value.to_string(),
        Err(reason) => format!("refused: {reason}"),
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn event(
    conversation: &str,
    ts: String,
    thread_ts: Option<&str>,
    who: (&str, &str),
    text: &str,
    kind: EventKind,
) -> InboundEvent {
    InboundEvent {
        channel_kind: "slack".into(),
        conversation: conversation.into(),
        permalink: Some(replay::permalink(conversation, &ts)),
        ts,
        thread_ts: thread_ts.map(str::to_owned),
        user: who.0.into(),
        user_name: who.1.into(),
        text: text.into(),
        kind,
        email: None,
    }
}

/// Events the Envoy should ignore: chatter, an acknowledgement, someone else's tag.
fn negatives(conversation: &str, root: &str, asker: &InboundEvent) -> Vec<InboundEvent> {
    let now = stronghold::control::server::now_ms() / 1000;
    vec![
        event(
            conversation,
            format!("{}.000301", now - 90),
            None,
            ("U0COWORK02", "Riley"),
            "Deploy is out, dashboards look normal.",
            EventKind::AgentComms,
        ),
        event(
            conversation,
            format!("{}.000302", now - 60),
            Some(root),
            (&asker.user, &asker.user_name),
            "thanks!",
            EventKind::ThreadReply,
        ),
        event(
            conversation,
            format!("{}.000303", now - 30),
            Some(root),
            ("U0COWORK03", "Jordan"),
            "<@U0OTHER001> can you check whether the last deploy is related?",
            EventKind::ThreadReply,
        ),
    ]
}

fn definition(tool: &str) -> Value {
    stronghold::mcp::envoy::definitions()
        .into_iter()
        .find(|d| d["name"] == tool)
        .unwrap_or_else(|| panic!("no {tool} tool"))
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn schema(tool: &str) -> Value {
    definition(tool)["inputSchema"].clone()
}

/// The tool definitions the one-shot Envoy sees, as the live session lists them.
fn tools() -> String {
    if let Some(path) = value("--tool-definitions") {
        return std::fs::read_to_string(path).expect("tool definitions");
    }
    [
        "envoy_triage",
        "envoy_event",
        "envoy_find_facts",
        "envoy_draft",
    ]
    .iter()
    .map(|t| pretty(&definition(t)))
    .collect::<Vec<_>>()
    .join("\n")
}

/// A tool-less Envoy session, resumed turn by turn; each turn answers with JSON matching its
/// schema.
struct OneShot {
    claude: PathBuf,
    model: Option<String>,
    cwd: PathBuf,
    system_prompt: PathBuf,
    session: Option<String>,
}

impl OneShot {
    fn turn(&mut self, prompt: &str, schema: &Value) -> Result<Value> {
        use std::io::Write;
        let mut command = std::process::Command::new(&self.claude);
        for key in stronghold::envoy::facts::command::scrubbed_env() {
            command.env_remove(key);
        }
        command
            .current_dir(&self.cwd)
            .args(["-p", "--output-format", "json", "--tools", ""])
            .args(["--strict-mcp-config", "--setting-sources", ""])
            .arg("--append-system-prompt-file")
            .arg(&self.system_prompt)
            .arg("--json-schema")
            .arg(schema.to_string());
        if let Some(model) = &self.model {
            command.args(["--model", model]);
        }
        match &self.session {
            Some(id) => command.args(["--resume", id]),
            None => {
                let id = stronghold::chat::session::new_uuid();
                command.args(["--session-id", &id]);
                self.session = Some(id);
                &mut command
            }
        };
        let started = Instant::now();
        let mut child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(prompt.as_bytes())?;
        let output = child.wait_with_output()?;
        let reply: Value = serde_json::from_slice(&output.stdout)?;
        println!(
            "(Envoy turn: wall: {:.1} s, cost_usd: {:.4}, {} turns)",
            started.elapsed().as_secs_f64(),
            reply["total_cost_usd"].as_f64().unwrap_or_default(),
            reply["num_turns"]
        );
        if reply["is_error"] == true || reply["structured_output"].is_null() {
            return Err(format!("Envoy turn failed: {}", reply["result"]).into());
        }
        Ok(reply["structured_output"].clone())
    }
}

fn main() -> Result<()> {
    if let Some(path) = value("--dump-tools") {
        std::fs::write(path, tools())?;
        return Ok(());
    }
    let live_envoy = flag("--live-envoy");
    let live_helper = flag("--live-helper");
    let scratch = tempfile::tempdir()?;
    let data = value("--data").map_or_else(|| scratch.path().join("data"), PathBuf::from);
    if data
        .components()
        .any(|c| c.as_os_str() == "Application Support")
    {
        return Err("--data must be a scratch dir, never the app's data dir".into());
    }
    if std::fs::read_dir(&data).is_ok_and(|mut d| d.next().is_some()) {
        return Err(
            "--data must be empty: an earlier run's jobs and marks change the replay".into(),
        );
    }
    std::fs::create_dir_all(&data)?;
    // SAFETY: set before any thread starts; app code reads the data dir from it.
    unsafe { std::env::set_var("STRONGHOLD_DATA_DIR", &data) };
    let thread_path = value("--thread").unwrap_or_else(|| SANITIZED.into());
    let mut fixture: Value = serde_json::from_slice(&std::fs::read(&thread_path)?)?;
    let conversation = value("--channel")
        .or_else(|| fixture["channel"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "C0ALERTS001".into());
    let user_id = value("--user-id")
        .or_else(|| fixture["karl_user_id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "U0KARL0001".into());
    let owner = value("--owner").unwrap_or_else(|| "acme".into());
    let mention = format!("<@{user_id}>");
    let question_ts = value("--event-ts")
        .or_else(|| {
            fixture["messages"]
                .as_array()
                .and_then(|m| {
                    m.iter()
                        .find(|m| m["text"].as_str().is_some_and(|t| t.contains(&mention)))
                })
                .and_then(|m| m["ts"].as_str())
                .map(str::to_owned)
        })
        .ok_or("no message in the thread mentions the user")?;

    println!("# Envoy replay of {}", Path::new(&thread_path).display());
    let fact_effort =
        value("--fact-effort").unwrap_or_else(|| EnvoySettings::default().fact_effort);
    let helper = if live_helper {
        format!("live at effort {fact_effort}")
    } else {
        "recorded".to_owned()
    };
    println!(
        "\nDry run, auto-send and fact-finders forced on; Envoy {}, fact-finder {helper}; \
         data dir {}.",
        if live_envoy { "live" } else { "recorded" },
        data.display()
    );
    let age = stronghold::control::server::now_ms() / 1000
        - question_ts
            .split_once('.')
            .map_or(0, |(s, _)| s.parse().unwrap_or(0));
    let question_ts = if age >= 23 * 3600 {
        let (shift, ts) = replay::rebase(&mut fixture, &question_ts, 120)?;
        println!(
            "Timestamps shifted by +{shift} s so the question is 2 minutes old for the 24-hour \
             checks."
        );
        ts
    } else {
        println!("Timestamps kept as recorded: the question is {age} s old.");
        question_ts
    };
    let (retained, question) = replay::thread_events(&fixture, &conversation, &question_ts)?;
    let root = question
        .thread_ts
        .clone()
        .unwrap_or_else(|| question.ts.clone());
    let others = negatives(&conversation, &root, &question);
    let asker_name = value("--asker-name").unwrap_or_else(|| "Avery".into());

    let helper_paths = if live_helper {
        let stronghold = value("--stronghold").map_or_else(
            || {
                PathBuf::from(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/target/debug/stronghold"
                ))
            },
            PathBuf::from,
        );
        // The helper starts it from its own work dir.
        let stronghold = stronghold
            .canonicalize()
            .ok()
            .filter(|p| p.is_file())
            .ok_or_else(|| format!("{} missing: cargo build first", stronghold.display()))?;
        FactPaths {
            claude: stronghold::chat::config::find_claude().ok_or("claude not found")?,
            stronghold,
            home: PathBuf::from(std::env::var("HOME")?),
        }
    } else {
        let bin = scratch.path().join("bin");
        std::fs::create_dir_all(&bin)?;
        FactPaths {
            claude: replay::recorded_claude(&bin, Path::new(RECORDED_STREAM))?,
            stronghold: PathBuf::from("/usr/bin/false"),
            home: scratch.path().join("home"),
        }
    };
    std::fs::create_dir_all(&helper_paths.home)?;
    let settings = EnvoySettings {
        dry_run: true,
        auto_reply_facts: true,
        fact_finders: true,
        fact_effort,
        user_id: user_id.clone(),
        github_owner: owner,
        ..Default::default()
    };
    let slack = FixtureSlack {
        replies: fixture.clone(),
        team: "T0HOME0001".into(),
        user_id: user_id.clone(),
        asker_name,
    };
    let new = [std::slice::from_ref(&question), &others].concat();
    let mut driver = Driver::new(
        data.clone(),
        slack.clone(),
        settings.clone(),
        helper_paths,
        &retained,
        &new,
    )?;

    if flag("--owned-thread") {
        driver.own_thread(&conversation, &root);
    }
    section("1. Ingest");
    let typed = driver.tick().typed.ok_or("nothing was typed")?;
    println!("Typed into the Envoy:\n\n```\n{typed}\n```");
    println!(
        "\n`envoy_event {}`:\n\n```json\n{}\n```",
        question.id(),
        pretty(&driver.envoy_event(&question.id())?)
    );

    section("2. Triage");
    let mut envoy = live_envoy
        .then(|| -> Result<OneShot> {
            let cwd = scratch.path().join("envoy-home");
            std::fs::create_dir_all(&cwd)?;
            let playbook = stronghold::playbook::Playbook::locate()?;
            let system_prompt = cwd.join(stronghold::envoy::session::SYSTEM_PROMPT_FILE);
            std::fs::write(
                &system_prompt,
                stronghold::playbook::envoy_system_prompt(&playbook)?,
            )?;
            Ok(OneShot {
                claude: stronghold::chat::config::find_claude().ok_or("claude not found")?,
                model: value("--envoy-model").or(EnvoySettings::default().model),
                system_prompt,
                cwd,
                session: None,
            })
        })
        .transpose()?;
    let mut context = value("--context")
        .map(std::fs::read_to_string)
        .transpose()?
        .unwrap_or_default();
    if let Some(path) = value("--approved-proposal") {
        let mut proposal: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        proposal["slack_link"] = json!(replay::permalink(&conversation, &root));
        let approval = driver.approve_proposal(proposal)?;
        context.push_str(&format!(
            "\nApp-recorded task proposal approved by the user in this thread:\n{}\n",
            pretty(&approval)
        ));
        std::fs::write(data.join("approved-proposal.json"), pretty(&approval))?;
    }
    let instruction = value("--instruction")
        .map(std::fs::read_to_string)
        .transpose()?
        .unwrap_or_default();
    let triage = match &mut envoy {
        Some(envoy) => {
            let schema = json!({"type": "object", "additionalProperties": false,
                "properties": {"envoy_triage": schema("envoy_triage")},
                "required": ["envoy_triage"]});
            let prompt = format!(
                "{}\n\nYour Stronghold tools in the live session:\n\n{}\n\n{typed}\n\nThis is \
                 a replay: you have no tools and nothing you output is sent. Output one JSON \
                 object and nothing else: {{\"envoy_triage\": <the arguments of your first call \
                 for this batch>}}.",
                stronghold::playbook::envoy_launch_prompt(true),
                tools()
            );
            let prompt =
                format!("{prompt}\n\nCaptured read-only context available this turn:\n{context}");
            envoy.turn(&prompt, &schema)?["envoy_triage"].clone()
        }
        None => json!({"verdicts": [
            {"event": question.id(), "verdict": "find_facts", "reason": "asks the user what a bot alert means; the answer needs the alert rule and recent changes"},
            {"event": others[0].id(), "verdict": "ignore", "reason": "channel chatter"},
            {"event": others[1].id(), "verdict": "ignore", "reason": "an acknowledgement"},
            {"event": others[2].id(), "verdict": "ignore", "reason": "asks someone else"},
        ]}),
    };
    println!("`envoy_triage`:\n\n```json\n{}\n```", pretty(&triage));
    let triage_reply = driver.triage(&triage);
    println!("App: {}\n", shown(&triage_reply));
    println!(
        "| event | who | app addressee | relevance | verdict | reason |\n|---|---|---|---|---|---|"
    );
    for record in driver.core().triage_records().to_vec() {
        println!(
            "| {} | {} | {} ({}) | {:?} | {} | {} |",
            record.event,
            record.user,
            record.app_addressee.value,
            record.app_addressee.why,
            serde_json::to_value(record.relevance)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            record.verdict,
            record.reason
        );
    }
    let mut find_replies = Vec::new();
    match &mut envoy {
        Some(envoy) => {
            // What the Envoy reads after triage: the thread of every event it acts on.
            let read: Vec<Value> = triage["verdicts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| v["verdict"] != "ignore")
                .filter_map(|v| v["event"].as_str())
                .map(|id| json!({"id": id, "envoy_event": driver.envoy_event(id).unwrap_or_else(|e| json!({"error": e}))}))
                .collect();
            let schema = json!({"type": "object", "additionalProperties": false,
                "properties": {"envoy_triage": schema("envoy_triage"),
                    "envoy_find_facts": {"type": "array", "items": schema("envoy_find_facts")}},
                "required": ["envoy_find_facts"]});
            let mut results = format!(
                "envoy_triage returned {}. You then read each event you act on with \
                 envoy_event:\n\n{}",
                json!(triage_reply.as_ref().map_err(|e| e.to_string())),
                pretty(&json!(read))
            );
            // A refusal for a missing verdict lets the Envoy record one and call again.
            for _ in 0..3 {
                let prompt = format!(
                    "{results}\n\nOutput one JSON object and nothing else: \
                     {{\"envoy_triage\": <arguments, only if you would record verdicts again>, \
                     \"envoy_find_facts\": [<the arguments of each call you would make now, in \
                     order>]}}."
                );
                let out = envoy.turn(&prompt, &schema)?;
                let mut replies = Vec::new();
                if !out["envoy_triage"].is_null() {
                    println!(
                        "`envoy_triage` again:\n\n```json\n{}\n```",
                        pretty(&out["envoy_triage"])
                    );
                    let reply = driver.triage(&out["envoy_triage"]);
                    println!("App: {}", shown(&reply));
                    replies.push(json!({"envoy_triage": shown(&reply)}));
                }
                let asks = out["envoy_find_facts"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                for ask in &asks {
                    let reply = if flag("--no-helper") {
                        Err("No helper was run in this replay; use only the supplied evidence and preserve unknowns".into())
                    } else {
                        driver.find_facts(ask)
                    };
                    println!(
                        "\n`envoy_find_facts`:\n\n```json\n{}\n```\nApp: {}",
                        pretty(ask),
                        shown(&reply)
                    );
                    replies.push(
                        json!({"envoy_find_facts": ask["event"], "reply": match &reply {
                            Ok(v) => v.clone(),
                            Err(e) => json!({"error": e}),
                        }}),
                    );
                }
                let retry = replies.iter().any(|r| {
                    r["reply"]["error"]
                        .as_str()
                        .is_some_and(|e| e.contains("no find_facts verdict"))
                });
                find_replies.extend(replies.clone());
                if !retry {
                    break;
                }
                results = format!("Tool results, in order: {}", Value::Array(replies));
            }
        }
        None => {
            let ask = json!({"event": question.id(),
                "question": "What does the alert in this thread mean, what triggers it, and what changed shortly before it fired?",
                "why_not_local": "the alert rule and PRs live in other repos; logs need a log search",
                "hints": ["alert name in the root attachment"]});
            let reply = driver.find_facts(&ask);
            println!(
                "\n`envoy_find_facts`:\n\n```json\n{}\n```\nApp: {}",
                pretty(&ask),
                shown(&reply)
            );
        }
    }

    section("3. Fact-finder");
    let mut typed_lines = driver.wait_helpers(Duration::from_secs(600));
    typed_lines.extend((0..3).filter_map(|_| driver.tick().typed));
    let result_line = typed_lines
        .into_iter()
        .find(|l| l.contains("Envoy fact-finder result:"));
    for job in driver.jobs() {
        println!(
            "Job {} ({}, model {}): {:?}{}; wall: {:.1} s, cost_usd: {}",
            job.id,
            job.event,
            job.model,
            job.status,
            job.error
                .as_deref()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default(),
            job.finished_ms.unwrap_or(job.created_ms) as f64 / 1000.0
                - job.created_ms as f64 / 1000.0,
            job.cost_usd
                .map_or_else(|| "unknown".into(), |c| format!("{c:.4}"))
        );
        println!("\nAnswer: {}\n", job.answer);
        for fact in &job.facts {
            println!(
                "- {} [{}] {:?} `{}` — {}\n  quote: `{}`",
                fact.id,
                if fact.verified {
                    "verified"
                } else {
                    "UNVERIFIED"
                },
                fact.kind,
                fact.reference,
                fact.claim,
                fact.quote
            );
        }
        for unknown in &job.unknowns {
            println!("- unknown: {unknown}");
        }
        println!("\nTranscript: {}", driver.transcript(&job.id).display());
    }
    match &result_line {
        Some(line) => println!("\nTyped into the Envoy:\n\n```\n{line}\n```"),
        None => println!("No fact-finder ran or none reported."),
    }

    section("4. Draft");
    let draft_args = match &mut envoy {
        Some(envoy) => {
            let schema = json!({"type": "object", "additionalProperties": false,
                "properties": {"envoy_draft": schema("envoy_draft"), "ask_user": {"type": "object", "properties": {"question": {"type": "string"}, "context": {"type": "string"}, "thread": {"type": "string"}}, "required": ["question"]}, "skip_reason": {"type": "string"}}});
            let later = result_line.as_deref().map_or_else(
                || "No fact-finder result has arrived.".to_owned(),
                |line| format!("Later Stronghold typed this line:\n\n{line}"),
            );
            let prompt = format!(
                "Tool results, in order: {}.\n\n{later}\n\nYou still have no tools. Output one \
                 JSON object and nothing else: {{\"envoy_draft\": <the arguments of the call \
                 you would make now>}}, or {{\"skip_reason\": <why you would not draft>}}.",
                Value::Array(find_replies)
            );
            let prompt = format!(
                "{prompt}\n\nCaptured read-only context available this turn:\n{context}\n\n{instruction}\nInclude ask_user arguments if you would ask the user a private question, alongside a draft or skip_reason. Do not invent missing facts."
            );
            let out = envoy.turn(&prompt, &schema)?;
            std::fs::write(data.join("decision.json"), pretty(&out))?;
            if !out["ask_user"].is_null() {
                println!(
                    "Private ask (recorded, not delivered): {}",
                    pretty(&out["ask_user"])
                );
            }
            if out["envoy_draft"].is_null() {
                println!("No draft: {}", out["skip_reason"]);
                return Ok(());
            }
            out["envoy_draft"].clone()
        }
        None => {
            let job = driver.jobs().last().ok_or("no fact-finder job")?;
            let sources: Vec<Value> = job
                .facts
                .iter()
                .filter(|f| f.verified)
                .map(|f| json!({"kind": "finding", "ref": format!("{}#{}", job.id, f.id)}))
                .collect();
            json!({"in_reply_to": {"conversation": question.conversation, "ts": question.ts},
                "text": "CheckoutErrorRateHigh fires when more than 50% of checkout requests fail for 15 minutes (monitoring/rules/checkout.yaml in the infra repo). acme/web#512, which switched checkout to the new payment client, merged shortly before.",
                "rationale": "Explains the alert from the verified rule and PR facts.",
                "content_kind": "factual", "auto_reply": true, "sources": sources})
        }
    };
    println!("`envoy_draft`:\n\n```json\n{}\n```", pretty(&draft_args));

    section("5. Gate, veto and dry-run send");
    let created = driver.draft(draft_args.clone())?;
    if draft_args["auto_reply"] != true {
        println!(
            "The Envoy asked for a manual draft ({}, in the scratch data dir); the auto-reply \
             gate doesn't run for it.",
            created["draft"]["id"]
        );
        println!("Actual draft: {}", pretty(&created));
        if flag("--no-probes") {
            return Ok(());
        }
        // The manual draft spent the event's one auto-reply attempt.
        println!(
            "\nprobe: the same draft with auto_reply requested, on a copy of the data dir \
             holding only the inbox and the fact-finder jobs.\n"
        );
        let copy = scratch.path().join("gate-probe");
        let jobs = data.join(stronghold::envoy::facts::DIR);
        if jobs.is_dir() {
            copy_dir(&jobs, &copy.join(stronghold::envoy::facts::DIR))?;
        }
        let mut args = draft_args.clone();
        args["auto_reply"] = json!(true);
        args["manual_approval"] = json!(false);
        driver = Driver::new(
            copy,
            slack.clone(),
            settings.clone(),
            FactPaths {
                claude: PathBuf::from("/usr/bin/false"),
                stronghold: PathBuf::from("/usr/bin/false"),
                home: scratch.path().join("home"),
            },
            &[retained.clone(), new.clone()].concat(),
            &[],
        )?;
        let created = driver.draft(args)?;
        gate(&mut driver, &created, &fixture)?;
    } else {
        gate(&mut driver, &created, &fixture)?;
    }
    if flag("--no-probes") {
        return Ok(());
    }
    section("Probe: the gate's own reasons for the negatives");
    println!(
        "probe: verdicts forced to find_facts, not the Envoy's; a separate scratch core with the \
         recorded fact-finder, so nothing here can start a real one.\n"
    );
    let dir = scratch.path().join("probe");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin)?;
    let paths = FactPaths {
        claude: replay::recorded_claude(&bin, Path::new(RECORDED_STREAM))?,
        stronghold: PathBuf::from("/usr/bin/false"),
        home: dir.join("home"),
    };
    let mut probe = Driver::new(dir.join("data"), slack, settings, paths, &retained, &new)?;
    for owned in [false, true] {
        let mut settings = probe.core().settings().clone();
        settings.owned_channels = if owned {
            vec![conversation.clone()]
        } else {
            vec![]
        };
        probe.core().configure(settings)?;
        for e in &others {
            let verdict = json!({"verdicts": [{"event": e.id(), "verdict": "find_facts", "reason": "replay probe"}]});
            probe.triage(&verdict)?;
            let reply = probe.find_facts(&json!({"event": e.id(), "question": "What does this mean?", "why_not_local": "replay probe"}));
            println!(
                "- {} `{}`: {reply:?}",
                if owned { "owned channel" } else { "not owned" },
                e.text
            );
        }
    }
    Ok(())
}

/// Ticks draft `created` to its dry-run send or hold and prints the outcome.
fn gate(driver: &mut Driver, created: &Value, fixture: &Value) -> Result<()> {
    let id = created["draft"]["id"]
        .as_str()
        .ok_or("no draft id")?
        .to_owned();
    let draft = |driver: &mut Driver| {
        driver
            .core()
            .drafts()
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .expect("draft")
    };
    let mut notices = Vec::new();
    let mut announced = false;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        notices.extend(driver.tick().notices);
        let d = draft(driver);
        let held = d.auto_reply.as_ref().is_some_and(|r| r.hold.is_some());
        if d.status != DraftStatus::Pending || held || Instant::now() > deadline {
            break;
        }
        if let Some(at) = d.auto_at_ms
            && !announced
        {
            let wait = at - stronghold::control::server::now_ms();
            println!(
                "Auto-reply gate passed; veto window: {:.1} s before the dry-run send.",
                wait as f64 / 1000.0
            );
            announced = true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let d = draft(driver);
    println!("Draft status: {:?}", d.status);
    if let Some(reason) = d.auto_reply.as_ref().and_then(|r| r.hold.as_deref()) {
        println!("Held for the user: {reason}");
    }
    if d.status == DraftStatus::DryRunSent {
        let message = d.outbound()?;
        println!(
            "\nWould post to {} in thread {}:\n\n```\n{}\n```",
            message.conversation,
            message.thread_ts.as_deref().unwrap_or("-"),
            message.text
        );
    }
    for record in driver.core().auto_replies() {
        println!(
            "\nAuto-reply record: {:?}, findings {:?}",
            record.status, record.findings
        );
    }
    for notice in &notices {
        println!(
            "\nNotice to the user: **{}**\n\n```\n{}\n```\nLink: {}",
            notice.title,
            notice.message,
            notice.url.as_deref().unwrap_or("-")
        );
    }
    if let Some(posted) = fixture["posted_reply_after_karl_approval"]["text"].as_str() {
        println!("\nReply posted at the time, after the user's approval:\n\n```\n{posted}\n```");
    }

    Ok(())
}
