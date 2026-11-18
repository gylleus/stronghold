//! Read-only ruling replay. Usage: envoy_ruling_replay [--data DIR] [--drafts FILE].
//! Emits identifiers and boolean verdicts only; never draft text or free-form hold reasons.
use serde::Deserialize;
use std::path::PathBuf;
use stronghold::envoy::{
    auto_reply,
    content::{self, ContentKind},
    drafts::{DRAFTS_FILE, Draft, DraftKind},
    settings::{AGENT_COMMS, EnvoySettings},
};

#[derive(Deserialize)]
struct Saved {
    drafts: Vec<Draft>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut data =
        PathBuf::from(std::env::var("HOME")?).join("Library/Application Support/Stronghold");
    let mut drafts = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data = PathBuf::from(args.next().ok_or("--data needs a directory")?),
            "--drafts" => drafts = Some(PathBuf::from(args.next().ok_or("--drafts needs a file")?)),
            _ => return Err("usage: envoy_ruling_replay [--data DIR] [--drafts FILE]".into()),
        }
    }
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(data.join("settings.json"))?)?;
    let mut envoy: EnvoySettings = serde_json::from_value(settings["envoy"].clone())?;
    let user: stronghold::user::UserSettings = serde_json::from_value(
        settings
            .get("user")
            .cloned()
            .unwrap_or(serde_json::json!({})),
    )?;
    stronghold::user::set(&user);
    envoy.ruling = true;
    envoy.auto_agent_facts = true;
    envoy.policies.clear();
    let saved: Saved = serde_json::from_slice(&std::fs::read(
        drafts.unwrap_or_else(|| data.join(DRAFTS_FILE)),
    )?)?;
    let (mut stored_count, mut relabelled_count, mut content_count) = (0, 0, 0);
    for draft in &saved.drafts {
        let stored_rule = envoy
            .auto_send(draft, &envoy.user_id, true)
            .ok()
            .map(|(rule, _)| rule);
        let stored = stored_rule.is_some();
        let mut relabelled = draft.clone();
        relabelled.content_kind = ContentKind::Factual;
        relabelled.manual_approval = false;
        relabelled.question = None;
        if draft.request.as_ref().is_some_and(|r| r.agent)
            && draft.destination() == Some(AGENT_COMMS)
        {
            relabelled.internal_route = true;
        }
        let relabelled_rule = envoy
            .auto_send(&relabelled, &envoy.user_id, true)
            .ok()
            .map(|(rule, _)| rule);
        let relabelled = relabelled_rule.is_some();
        let body = draft.sent_body();
        let hard_rule =
            content::ruling_needs_approval(body, &stronghold::user::name(), &envoy.user_id)
                .is_none();
        let sensitive = auto_reply::sensitive(body).is_ok();
        // With no inbound store, presume the leading tag is the asker for this content
        // check only. This does not verify identity or make a reply eligible to send.
        let asker = body
            .trim_start()
            .strip_prefix("<@")
            .and_then(|s| s.split(['>', '|']).next())
            .unwrap_or("");
        let shape_result = if draft.kind == DraftKind::Reply {
            auto_reply::answer_shape(body, asker, &envoy.github_owner)
        } else {
            auto_reply::ask_shape(body, &envoy.github_owner, &envoy.user_id)
        };
        let shape = shape_result.is_ok();
        stored_count += usize::from(stored);
        relabelled_count += usize::from(relabelled);
        content_count += usize::from(hard_rule && sensitive && shape);
        println!(
            "{}",
            serde_json::json!({
                "id": draft.id, "kind": draft.kind, "destination": draft.destination(),
                "stored": stored, "relabelled": relabelled, "stored_rule": stored_rule, "relabelled_rule": relabelled_rule,
                "hard_rule": hard_rule, "sensitive": sensitive, "shape": shape, "shape_hold": shape_result.err(), "body_chars": body.chars().count()
            })
        );
    }
    println!(
        "{}",
        serde_json::json!({"total":saved.drafts.len(), "stored_pass":stored_count, "relabelled_pass":relabelled_count, "content_pass":content_count})
    );
    Ok(())
}
