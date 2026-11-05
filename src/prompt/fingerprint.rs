use sha2::{Digest, Sha256};

use super::{AgentIdentity, Fingerprint, Kind};

pub(super) fn from_rows(rows: &[String], agent: Option<&AgentIdentity>, kind: Kind) -> Fingerprint {
    // The earliest boundary keeps every payload row, including imitations of volatile chrome.
    let boundary = rows
        .iter()
        .position(|r| {
            let r = r.trim();
            (r.chars().count() >= 3 && r.chars().all(|c| c == '─'))
                || (agent == Some(&AgentIdentity::Codex)
                    && (r.starts_with("Question ")
                        || matches!(
                            r,
                            "• Queued follow-up inputs"
                                | "• Proposed Plan"
                                | "Select Model and Effort"
                                | "Select Reasoning Level"
                        )
                        || r.starts_with("Would you like to run the following command")))
        })
        .unwrap_or(0);
    let rows: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            *i >= boundary
                || !match agent {
                    Some(AgentIdentity::Claude) => crate::detect::is_spinner_row(r),
                    Some(AgentIdentity::Codex) => codex_timer(r),
                    _ => false,
                }
        })
        .map(|(i, r)| {
            if kind == Kind::Queued {
                queue_count(rows, i)
            } else {
                r.as_str()
            }
        })
        .collect();
    let value = serde_json::json!({"rows":rows, "agent":agent});
    Fingerprint(format!("{:x}", Sha256::digest(value.to_string())))
}

fn codex_timer(row: &str) -> bool {
    let Some(rest) = row
        .strip_prefix("• Working (")
        .or_else(|| row.strip_prefix("• Waiting for background terminal ("))
    else {
        return false;
    };
    let Some((duration, suffix)) = rest.split_once(" • esc to interrupt)") else {
        return false;
    };
    let mut units = 3;
    if duration.is_empty()
        || !duration.split(' ').all(|part| {
            let Some(unit) = part.chars().last() else {
                return false;
            };
            let rank = match unit {
                'h' => 2,
                'm' => 1,
                's' => 0,
                _ => return false,
            };
            let digits = &part[..part.len() - 1];
            let valid =
                rank < units && !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit());
            units = rank;
            valid
        })
    {
        return false;
    }
    if suffix.is_empty() {
        return true;
    }
    let Some(rest) = suffix.strip_prefix(" · ") else {
        return false;
    };
    let Some((count, rest)) = rest.split_once(" background terminal") else {
        return false;
    };
    !count.is_empty()
        && count.bytes().all(|c| c.is_ascii_digit())
        && matches!(
            rest,
            " running · /ps to view · /stop to close" | "s running · /ps to view · /stop to close"
        )
}

fn queue_count(rows: &[String], at: usize) -> &str {
    let row = rows[at].as_str();
    if at == 0
        || rows[at - 1].trim() != "• Queued follow-up inputs"
        || rows.get(at + 1).is_none_or(|r| r.trim() != "⇧← to answer")
    {
        return row;
    }
    let Some((count, age)) = row.rsplit_once(" · ") else {
        return row;
    };
    let Some(seconds) = age.strip_suffix('s') else {
        return row;
    };
    let Some((number, word)) = count
        .trim_start()
        .strip_prefix("? ")
        .and_then(|s| s.split_once(' '))
    else {
        return row;
    };
    if !seconds.is_empty()
        && seconds.bytes().all(|c| c.is_ascii_digit())
        && !number.is_empty()
        && number.bytes().all(|c| c.is_ascii_digit())
        && matches!(word, "question" | "questions")
    {
        count
    } else {
        row
    }
}
