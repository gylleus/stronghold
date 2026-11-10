//! Delivery provenance and legacy wire formats, never keyword searches in conversation prose.

use serde_json::Value;

pub fn is_agent_traffic(record: &Value, text: &str) -> bool {
    // Orca's structured message envelope distinguishes its sender from the CLI's origin.
    // Legacy terminal injection is recorded by Claude as origin.kind=human, promptSource=typed;
    // those fields therefore cannot prove that Karl wrote the message.
    if let Some(kind) = record.pointer("/from/kind").and_then(Value::as_str) {
        match kind {
            "human" => return false,
            "agent" => return true,
            _ => {}
        }
    }
    if record.pointer("/origin/kind").and_then(Value::as_str) == Some("agent") {
        return true;
    }
    let text = text.trim();
    text.starts_with(crate::whip::actions::NUDGE_PREFIX)
        || text.starts_with(crate::broadcast::PREFIX)
        || delivery_notice(text)
        || (text.starts_with("Clan event: ")
            && text.contains(" — msg msg_")
            && text.ends_with(" --all`."))
        || bus_envelope(text)
}

fn delivery_notice(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("You have ") else {
        return false;
    };
    let Some((count, rest)) = rest.split_once(' ') else {
        return false;
    };
    if count.parse::<u64>().ok().filter(|n| *n > 0).is_none() {
        return false;
    }
    let noun = if count == "1" { "message" } else { "messages" };
    let command = |s: &str| {
        s == "orca orchestration check"
            || s.strip_prefix("orca orchestration check --run ")
                .is_some_and(|run| identifier(run, "run_"))
    };
    if let Some(rest) = rest.strip_prefix(&format!("orchestration {noun}. Run `")) {
        return rest.strip_suffix("`.").is_some_and(command);
    }
    let Some(rest) = rest.strip_prefix(&format!("new orchestration {noun} after delivery ")) else {
        return false;
    };
    let Some((delivery, rest)) =
        rest.split_once(", which you have not acknowledged. If you no longer have it, run `")
    else {
        return false;
    };
    let Some((check, rest)) = rest.split_once("` to see it again; once it is handled, run `")
    else {
        return false;
    };
    identifier(delivery, "delivery_")
        && command(check)
        && rest == format!("{check} --ack {delivery}`.")
}

fn identifier(text: &str, prefix: &str) -> bool {
    text.strip_prefix(prefix).is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

fn bus_envelope(text: &str) -> bool {
    text.starts_with("──── From: ")
        && text
            .lines()
            .nth(1)
            .is_some_and(|line| line.starts_with("Subject: "))
        && text.lines().last()
            == Some("────────────────────────────────────────────────────────────")
        && (text.contains("\n[Reply: orca orchestration reply --id ")
            || text.contains("\n[Inspection only: reply and acknowledgment are unavailable.]"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{ChatItem, Transcript, history::parse_record};
    use serde_json::json;

    #[test]
    fn provenance_overrides_legacy_markers_and_prose_is_not_traffic() {
        assert!(is_agent_traffic(
            &json!({"from":{"kind":"agent","orchestration":{"message":"mail-notice"}}}),
            "arbitrary injected payload"
        ));
        assert!(is_agent_traffic(
            &json!({"origin":{"kind":"agent"}}),
            "King: check the task"
        ));
        assert!(!is_agent_traffic(
            &json!({"from":{"kind":"human"}}),
            "King: check the task"
        ));
        for text in [
            "How do I run `orca orchestration check`?",
            "Please hide King: sends and Stronghold: nudges.",
            "You have 1 orchestration message. Is this a bug?",
            "> Stronghold: run run_example is idle",
            "You have 1 orchestration message. Run `orca orchestration check`.\nMy own follow-up",
        ] {
            assert!(!is_agent_traffic(&Value::Null, text), "{text}");
        }
        for text in [
            "You have 2 orchestration messages. Run `orca orchestration check --run run_example`.",
            "You have 1 new orchestration message after delivery delivery_example, which you have not acknowledged. If you no longer have it, run `orca orchestration check` to see it again; once it is handled, run `orca orchestration check --ack delivery_example`.",
        ] {
            assert!(is_agent_traffic(&Value::Null, text), "{text}");
        }
    }

    #[test]
    fn bus_envelope_is_classified_but_quoted_envelope_is_not() {
        // Orca's mR formatter: sender, subject, reply instruction and 60-character rule.
        let envelope = "──── From: WORKER (worker) (status) ────\nSubject: Finished\nRedacted payload\n[Reply: orca orchestration reply --id msg_redacted --body \"...\"]\n────────────────────────────────────────────────────────────";
        assert!(is_agent_traffic(&Value::Null, envelope));
        assert!(!is_agent_traffic(
            &Value::Null,
            &format!("Please explain this:\n{envelope}")
        ));
    }

    #[test]
    fn mixed_blocks_keep_human_text_tool_pairing_and_source_times() {
        let mut transcript = Transcript::default();
        for record in [
            json!({"type":"assistant","message":{"id":"a","content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"true"}}]}}),
            json!({"type":"user","timestamp":"2026-10-22T12:00:00Z","message":{"content":[
                {"type":"text","text":"Please continue."},
                {"type":"text","text":"You have 1 orchestration message. Run `orca orchestration check`."},
                {"type":"tool_result","tool_use_id":"t","content":"ok"},
                {"type":"text","text":"Keep my changes."}
            ]}}),
        ] {
            for record in parse_record(&record) {
                transcript.apply_history(&record);
            }
        }
        assert_eq!(
            transcript
                .tool_calls()
                .next()
                .unwrap()
                .result
                .as_ref()
                .unwrap()
                .text,
            "ok"
        );
        assert!(matches!(&transcript.items[1], ChatItem::User(text) if text == "Please continue."));
        assert!(matches!(&transcript.items[2], ChatItem::AgentTraffic(_)));
        assert!(matches!(&transcript.items[3], ChatItem::User(text) if text == "Keep my changes."));
        assert_eq!(transcript.timestamp(2), transcript.timestamp(3));
        assert!(transcript.timestamp(2).is_some());
        transcript.push_user("King: my own words");
        assert!(matches!(transcript.items.last(), Some(ChatItem::User(_))));
    }
}
