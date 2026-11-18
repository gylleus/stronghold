//! Offline {event,draft} fixtures; draft accepts tool arguments or a serialized Draft.
//! Serialized outgoing asks use Settings::auto_send; replies use auto_reply::check.
//! Optional settings/user_id/user_name/addressed/first/now_ms define the checked context.
//! `--screen events.json USER_ID` compares full-event and author-only inbound holds.
//! Missing time uses the event timestamp for historical replay. No services or stores.
use serde::Deserialize;
use serde_json::Value;
use stronghold::envoy::{
    auto_reply::{self, Context},
    channel::InboundEvent,
    content::ContentKind,
    drafts::{Draft, DraftKind, ReplyTo},
    settings::EnvoySettings,
};

#[derive(Deserialize)]
struct Fixture {
    event: InboundEvent,
    draft: Value,
    #[serde(default)]
    settings: EnvoySettings,
    #[serde(default)]
    user_id: String,
    #[serde(default = "name")]
    user_name: String,
    #[serde(default)]
    addressed: Option<bool>,
    #[serde(default)]
    first: Option<bool>,
    #[serde(default)]
    now_ms: Option<i64>,
}
fn name() -> String {
    stronghold::user::name()
}
fn draft(f: &Fixture) -> Result<Draft, String> {
    if let Ok(draft) = serde_json::from_value(f.draft.clone()) {
        return Ok(draft);
    }
    let requested = f.draft["auto_reply"].as_bool().unwrap_or(false);
    let thread = f.draft["thread_ts"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| f.event.thread_ts.clone())
        .or_else(|| {
            (requested && !f.event.conversation.starts_with('D')).then(|| f.event.ts.clone())
        });
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: f.event.conversation.clone(),
            ts: f.event.ts.clone(),
        },
        thread,
        f.draft["text"]
            .as_str()
            .ok_or("draft.text is required")?
            .into(),
        f.draft["rationale"].as_str().unwrap_or_default().into(),
        0,
    );
    draft.content_kind = ContentKind::from_args(&f.draft)?;
    draft.manual_approval = f.draft["manual_approval"].as_bool().unwrap_or(false);
    draft.question = f.draft["question"].as_str().map(str::to_owned);
    if requested {
        draft.auto_reply = Some(serde_json::from_value(serde_json::json!({"sources":f.draft.get("sources").cloned().unwrap_or(serde_json::json!([]))})).map_err(|e|e.to_string())?);
    }
    Ok(draft)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: envoy_auto_gate fixtures.json")?;
    if path == "--screen" {
        let path = std::env::args().nth(2).ok_or("--screen events.json")?;
        let user_id = std::env::args()
            .nth(3)
            .ok_or("--screen events.json USER_ID")?;
        let events: Vec<InboundEvent> = serde_json::from_slice(&std::fs::read(path)?)?;
        for event in events {
            let own = stronghold::envoy::slack::flatten::own_text(&event.text);
            println!(
                "{}",
                serde_json::json!({
                    "event_id": event.id(),
                    "hold": auto_reply::screen(&event.text, &stronghold::user::name(), &user_id).err(),
                    "author_hold": auto_reply::screen(own, &stronghold::user::name(), &user_id).err(),
                    "has_preview": own != event.text,
                })
            );
        }
        return Ok(());
    }
    let value: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let fixtures: Vec<Fixture> = if value.is_array() {
        serde_json::from_value(value)?
    } else {
        vec![serde_json::from_value(value)?]
    };
    for f in fixtures {
        let user_id = if f.user_id.is_empty() {
            &f.settings.user_id
        } else {
            &f.user_id
        };
        let addressed = f.addressed.unwrap_or_else(|| {
            stronghold::envoy::addressee::classify(
                &f.event,
                &[],
                user_id,
                false,
                &Default::default(),
            )
            .addressee
                == stronghold::envoy::addressee::Addressee::User
        });
        let context = Context {
            settings: &f.settings,
            user_id,
            user_name: &f.user_name,
            addressed,
            first: f.first.unwrap_or(true),
            now_ms: f.now_ms.unwrap_or_else(|| {
                stronghold::envoy::inbox::timestamp_us(&f.event.ts).unwrap_or_default() / 1000
            }),
            findings: &[],
            thread: &[],
        };
        let result = draft(&f).and_then(|draft| {
            if draft.kind == DraftKind::Outgoing {
                return f.settings.auto_send(&draft, user_id, true).map(|_| ());
            }
            let sources = draft
                .auto_reply
                .as_ref()
                .map_or(&[][..], |r| r.sources.as_slice());
            auto_reply::check(&f.event, &draft, sources, &context)
        });
        println!(
            "{}",
            serde_json::json!({"event_id":f.event.id(),"eligible":result.is_ok(),"hold":result.err()})
        );
    }
    Ok(())
}
