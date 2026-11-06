//! Runs one fact-finder job end to end against live read-only sources, outside the app.
//!
//! `cargo run --example envoy_fact_finder -- --data <scratch dir> --stronghold <stronghold
//! binary> --thread <conversations.replies JSON> --event <ts> --owner <github owner>
//! --question <text>`

use std::path::PathBuf;
use std::time::Instant;
use stronghold::envoy::facts::run::{Control, Request, execute};
use stronghold::envoy::facts::{Job, Status, store::Store};
use stronghold::envoy::settings::EnvoySettings;

fn arg(name: &str) -> String {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn main() {
    let data = PathBuf::from(arg("--data"));
    let replies: serde_json::Value =
        serde_json::from_slice(&std::fs::read(arg("--thread")).expect("thread file"))
            .expect("JSON");
    let conversation = replies["channel"].as_str().expect("channel").to_owned();
    let thread = stronghold::envoy::facts::thread_from_replies(&replies, &conversation).unwrap();
    let event = format!("{conversation}:{}", arg("--event"));
    let root = thread.first().map(|e| e.ts.clone()).unwrap_or_default();
    let mut store = Store::load(data.join(stronghold::envoy::facts::DIR), 0);
    let now = stronghold::control::server::now_ms();
    let job = Job {
        id: store.new_id(now),
        event,
        conversation: conversation.clone(),
        thread_root: root,
        question: arg("--question"),
        why_not_local: "the answer needs logs, PRs and code the Envoy cannot read".into(),
        hints: vec![],
        model: "sonnet".into(),
        status: Status::Running,
        error: None,
        created_ms: now,
        finished_ms: None,
        answer: String::new(),
        facts: vec![],
        unknowns: vec![],
        cost_usd: None,
        delivered: false,
        allowed_conversations: vec![conversation],
        github_owner: arg("--owner"),
    };
    store.insert(job.clone()).unwrap();
    let request = Request {
        job,
        thread,
        settings: EnvoySettings::default(),
        claude: stronghold::chat::config::find_claude().expect("claude"),
        stronghold: PathBuf::from(arg("--stronghold")),
        data_dir: data.clone(),
        home: PathBuf::from(std::env::var("HOME").unwrap()),
    };
    let started = Instant::now();
    let outcome = execute(&request, &Control::default());
    let id = request.job.id.clone();
    store
        .finish(&id, stronghold::control::server::now_ms(), |j| {
            j.status = outcome.status;
            j.error = outcome.error.clone();
            j.answer = outcome.answer.clone();
            j.facts = outcome.facts.clone();
            j.unknowns = outcome.unknowns.clone();
            j.cost_usd = outcome.cost_usd;
        })
        .unwrap();
    let job = store.get(&id).unwrap();
    println!("wall: {:.1} s", started.elapsed().as_secs_f64());
    println!(
        "{}",
        serde_json::to_string_pretty(&job.result(&store.transcript(&id))).unwrap()
    );
    println!("cost_usd: {:?}", job.cost_usd);
}
