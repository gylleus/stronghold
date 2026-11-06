use super::*;
use crate::envoy::channel::{OutboundMessage, SendReceipt};
use crate::envoy::facts::store::Store;
use crate::envoy::slack::SlackSender;

const NOW: i64 = 1_800_000_000_000;

#[derive(Default)]
struct Fake {
    calls: Vec<(String, Vec<(String, String)>)>,
    private: bool,
}

impl SlackSender for Fake {
    fn send(&mut self, _: &OutboundMessage) -> Result<SendReceipt, String> {
        panic!("helpers never send");
    }
}

impl SlackIo for Fake {
    fn api(&mut self, method: &str, params: &[(&str, String)]) -> Result<Value, String> {
        self.calls.push((
            method.into(),
            params
                .iter()
                .map(|(k, v)| ((*k).into(), v.clone()))
                .collect(),
        ));
        let recent = format!("{}.000100", NOW / 1000 - 60);
        let old = format!("{}.000100", NOW / 1000 - 8 * 86_400);
        Ok(match method {
            "conversations.replies" | "conversations.history" => json!({"ok": true, "messages": [
                {"ts": recent, "user": "U000COWORK1", "text": "Alert resolved for acme"},
                {"ts": old, "user": "U000COWORK1", "text": "last week"},
            ]}),
            "conversations.info" => {
                json!({"ok": true, "channel": {"id": "C0WNED1", "name": "alerts",
                "is_private": self.private, "topic": {"value": "alerts"}, "purpose": {"value": "p"}}})
            }
            "users.info" => {
                json!({"ok": true, "user": {"id": "U000COWORK1", "name": "avery", "real_name": "Avery",
                "is_bot": false, "deleted": false, "tz": "Europe/Stockholm",
                "profile": {"email": "avery@example.com", "phone": "+46700000000"}}})
            }
            "bots.info" => {
                json!({"ok": true, "bot": {"id": "B000BOT001", "name": "Alerting", "app_id": "A1", "icons": {}}})
            }
            _ => panic!("unexpected {method}"),
        })
    }
    fn subscribe(&mut self, _: &std::path::Path, _: &str) -> Result<(), String> {
        panic!("helpers never subscribe");
    }
}

fn data() -> tempfile::TempDir {
    let data = tempfile::tempdir().unwrap();
    let mut store = Store::load(data.path().join(crate::envoy::facts::DIR), 0);
    let mut job = crate::envoy::facts::test_job("ff-1-1");
    job.allowed_conversations = vec!["C1".into(), "C0WNED1".into()];
    store.insert(job).unwrap();
    data
}

fn slack(data: &Path, fake: &mut Fake, args: Value) -> ToolOutput {
    call(data, "ff-1-1", "fact_slack", &args, fake, NOW)
}

#[test]
fn only_the_two_reads_of_a_running_job_are_served() {
    let data = data();
    let mut fake = Fake::default();
    let refused = call(
        data.path(),
        "ff-1-1",
        "clan_status",
        &json!({}),
        &mut fake,
        NOW,
    );
    assert!(refused.is_error && refused.text.contains("restricted"));
    let unknown = call(
        data.path(),
        "ff-1-2",
        "fact_slack",
        &json!({}),
        &mut fake,
        NOW,
    );
    assert!(unknown.is_error && unknown.text.contains("Unknown"));
    assert!(fake.calls.is_empty());
}

#[test]
fn slack_reads_are_bounded_flattened_and_scoped() {
    let data = data();
    let mut fake = Fake::default();
    let out = slack(
        data.path(),
        &mut fake,
        json!({"method": "conversations.history", "channel": "C1", "oldest": "1.000000", "limit": 500}),
    );
    assert!(!out.is_error, "{}", out.text);
    let messages = out.structured.as_ref().unwrap()["messages"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(messages.len(), 1, "the 8-day-old message is cut");
    assert_eq!(messages[0]["text"], "Alert resolved for acme");
    let params = &fake.calls[0].1;
    assert!(params.contains(&(
        "oldest".into(),
        format!("{}.000000", NOW / 1000 - 7 * 86_400)
    )));
    assert!(params.contains(&("limit".into(), "100".into())));
    let replies = slack(
        data.path(),
        &mut fake,
        json!({"method": "conversations.replies", "channel": "C1", "ts": "1.000001"}),
    );
    assert_eq!(
        replies.structured.unwrap()["messages"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "replies keep old roots"
    );
    for args in [
        json!({"method": "chat.postMessage", "channel": "C1", "text": "hi"}),
        json!({"method": "conversations.history", "channel": "C0THER01"}),
        json!({"method": "conversations.history", "channel": "not a channel"}),
        json!({"method": "users.info", "user": "everyone"}),
    ] {
        assert!(
            slack(data.path(), &mut fake, args.clone()).is_error,
            "{args}"
        );
    }
}

#[test]
fn owned_channels_are_read_only_while_public() {
    let data = data();
    let mut public = Fake::default();
    let args = json!({"method": "conversations.history", "channel": "C0WNED1"});
    assert!(!slack(data.path(), &mut public, args.clone()).is_error);
    let mut private = Fake {
        private: true,
        ..Fake::default()
    };
    let out = slack(data.path(), &mut private, args);
    assert!(out.is_error && out.text.contains("not public"));
    assert_eq!(private.calls.len(), 1, "no history read");
}

#[test]
fn people_and_bots_return_only_public_fields() {
    let data = data();
    let mut fake = Fake::default();
    let user = slack(
        data.path(),
        &mut fake,
        json!({"method": "users.info", "user": "U000COWORK1"}),
    );
    assert!(!user.text.contains("example.com") && !user.text.contains("+46"));
    assert_eq!(user.structured.unwrap()["real_name"], "Avery");
    let bot = slack(
        data.path(),
        &mut fake,
        json!({"method": "bots.info", "bot": "B000BOT001"}),
    );
    assert_eq!(bot.structured.unwrap()["name"], "Alerting");
}

#[test]
fn lookups_refuse_writes_other_owners_and_secret_files() {
    for (owner, args) in [
        ("acme", json!({"op": "git_fetch", "repo": "/tmp"})),
        (
            "acme",
            json!({"op": "pr_view", "repo": "other/web", "number": 1}),
        ),
        (
            "",
            json!({"op": "pr_view", "repo": "acme/web", "number": 1}),
        ),
        (
            "acme",
            json!({"op": "pr_list", "repo": "acme/web", "search": "fix repo:other/web"}),
        ),
        (
            "acme",
            json!({"op": "pr_list", "repo": "acme/web", "search": "ORG:other"}),
        ),
        (
            "acme",
            json!({"op": "git_show", "repo": "/tmp", "path": "config/.env.production"}),
        ),
        (
            "acme",
            json!({"op": "git_log", "repo": "/tmp", "args": ["--upload-pack=x"]}),
        ),
    ] {
        assert!(lookup(owner, &args).is_err(), "{args}");
    }
}

#[test]
fn git_grep_drops_matches_in_secret_files() {
    let output = "origin/main:src/cache.rs:3:token = load()\norigin/main:config/.env.prod:1:TOKEN=x\norigin/main:certs/Server.PEM:1:key";
    assert_eq!(
        without_secret_files(output),
        "origin/main:src/cache.rs:3:token = load()"
    );
}

#[test]
fn gh_file_reads_only_the_configured_owner_and_no_secret_paths() {
    let refused = |owner: &str, repo: &str, path: &str| {
        lookup(owner, &json!({"op": "gh_file", "repo": repo, "path": path})).unwrap_err()
    };
    assert_eq!(
        refused("acme", "other/web", "README.md"),
        "GitHub reads take repo as acme/<name>"
    );
    assert_eq!(
        refused("", "acme/web", "README.md"),
        "GitHub reads need the GitHub owner setting"
    );
    assert_eq!(
        refused("acme", "acme/web", "config/.env.production"),
        "that path may hold secrets"
    );
}
