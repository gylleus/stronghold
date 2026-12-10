//! Limits on text agents send {user} through MCP tools: short lines, and no commit hashes or
//! internal ids.

use serde_json::Value;

/// Size limits for one agent-written field.
pub struct Limit {
    pub field: &'static str,
    pub tool: &'static str,
    /// Max non-blank lines.
    pub lines: usize,
    /// Characters per line, where that is tighter than `total`.
    pub line: Option<usize>,
    /// Characters, newlines included, as a schema `maxLength` counts.
    pub total: usize,
    /// How to fix an over-long text.
    pub fix: &'static str,
}

pub const REPORT: Limit = Limit {
    field: "summary",
    tool: "report_to_karl",
    lines: 4,
    line: Some(100),
    total: 300,
    fix: "Use a headline and at most 3 short lines, and link the rest",
};
/// `tell_king`'s `message` is a report summary; errors steer to `report_to_karl`.
pub const TELL_KING: Limit = Limit {
    field: "message",
    ..REPORT
};
pub const NOTIFY_TITLE: Limit = Limit {
    field: "title",
    tool: "notify",
    lines: 1,
    line: None,
    total: 80,
    fix: "Say what {user} must do and put the rest in message",
};
pub const NOTIFY_MESSAGE: Limit = Limit {
    field: "message",
    tool: "notify",
    lines: 3,
    line: None,
    total: 200,
    fix: "Keep what {user} needs to act and link the rest",
};
pub const ASK_QUESTION: Limit = Limit {
    field: "question",
    tool: "ask_user",
    lines: 1,
    line: None,
    total: 150,
    fix: "Ask one question and put the options in context",
};
pub const ASK_CONTEXT: Limit = Limit {
    field: "context",
    tool: "ask_user",
    lines: 4,
    line: None,
    total: 300,
    fix: "Give numbered options with your recommendation and link the rest",
};
pub const STATUS: Limit = Limit {
    field: "summary",
    tool: "set_status",
    lines: 2,
    line: None,
    total: 160,
    fix: "Say what you are doing now and what you wait on",
};

/// Each MCP tool's agent-written arguments and their limits.
pub const FIELDS: &[(&str, &str, &Limit)] = &[
    ("report_to_karl", "summary", &REPORT),
    ("tell_king", "message", &TELL_KING),
    ("notify", "title", &NOTIFY_TITLE),
    ("notify", "message", &NOTIFY_MESSAGE),
    ("ask_user", "question", &ASK_QUESTION),
    ("ask_user", "context", &ASK_CONTEXT),
    ("set_status", "summary", &STATUS),
];

/// Checks the string arguments of `tool` listed in [`FIELDS`]; other tools pass.
pub fn check_args(tool: &str, args: &Value) -> Result<(), String> {
    FIELDS
        .iter()
        .filter(|(t, ..)| *t == tool)
        .filter_map(|(_, key, limit)| args[*key].as_str().map(|text| limit.check(text)))
        .collect()
}

impl Limit {
    /// The error says what broke, by how much, and how to fix it.
    pub fn check(&self, raw: &str) -> Result<(), String> {
        let text = raw.trim();
        // (line number, length) of each non-blank line.
        let lines: Vec<(usize, usize)> = text
            .lines()
            .map(|l| l.trim().chars().count())
            .enumerate()
            .filter(|&(_, n)| n > 0)
            .collect();
        let over = |n: usize, max: usize, unit: &str| {
            format!(
                "The {} is {n} {unit}; keep it to {max}. {}, then call {} again.",
                self.field, self.fix, self.tool
            )
        };
        if lines.len() > self.lines {
            return Err(over(lines.len(), self.lines, "lines"));
        }
        let total = raw.chars().count();
        if total > self.total {
            return Err(over(total, self.total, "characters"));
        }
        if let Some(max) = self.line
            && let Some(&(i, n)) = lines.iter().find(|(_, n)| *n > max)
        {
            return Err(if i == 0 {
                format!(
                    "Headline is {n} characters; keep line 1 to {max} (about 15 words) and lead \
                     with what {{user}} must do. Move details into ≤{} short lines or the linked \
                     doc, then call {} again.",
                    self.lines - 1,
                    self.tool
                )
            } else {
                format!(
                    "Line {} is {n} characters; keep each line to {max}. Move details into the \
                     linked doc, then call {} again.",
                    i + 1,
                    self.tool
                )
            });
        }
        let hits = jargon(text);
        if hits.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = hits
            .iter()
            .map(|(token, why)| format!("\"{token}\" ({why})"))
            .collect();
        let it = if hits.len() == 1 { "it" } else { "them" };
        Err(format!(
            "Remove {}: {{user}} doesn't need {it} to act; the link carries {it}.",
            list.join(" and ")
        ))
    }
}

const ID_PREFIXES: &[&str] = &[
    "term_",
    "term:",
    "dispatch:",
    "dispatch_",
    "gate_",
    "msg_",
    "run_",
    "task_",
    "sub:",
];

/// Hash-, UUID- and id-like tokens, with why each is flagged. A word with a `/` is a link or
/// path, which may carry them.
fn jargon(text: &str) -> Vec<(&str, &'static str)> {
    let mut hits = Vec::new();
    for s in text.split_whitespace().filter(|w| !w.contains('/')) {
        let b = s.as_bytes();
        let mut i = 0;
        // `i` only ever stops at the start of an ASCII-alphanumeric word.
        while i < b.len() {
            if !b[i].is_ascii_alphanumeric() {
                i += 1;
                continue;
            }
            let word = i + run(&b[i..], u8::is_ascii_alphanumeric);
            let hit = if let Some(end) = id_len(&b[i..]) {
                Some((i + end, "looks like an internal id"))
            } else if s.get(i..i + 36).is_some_and(crate::chat::session::is_uuid)
                && !b.get(i + 36).is_some_and(u8::is_ascii_alphanumeric)
            {
                Some((i + 36, "looks like a UUID"))
            } else {
                is_hash(&b[i..word]).then_some((word, "looks like a commit hash"))
            };
            match hit {
                Some((end, why)) => {
                    hits.push((&s[i..end], why));
                    i = end;
                }
                None => i = word,
            }
        }
    }
    hits
}

fn run(b: &[u8], pred: fn(&u8) -> bool) -> usize {
    b.iter().take_while(|c| pred(c)).count()
}

/// An id prefix, then 6+ hex digits with a digit (so names such as `run_lorekeeper` and
/// `run_migration2` pass); the length covers any `-_:` tail such as a handle's UUID.
fn id_len(b: &[u8]) -> Option<usize> {
    ID_PREFIXES.iter().find_map(|p| {
        let rest = b.strip_prefix(p.as_bytes())?;
        let n = run(rest, u8::is_ascii_alphanumeric);
        let id = &rest[..n];
        (n >= 6 && id.iter().all(u8::is_ascii_hexdigit) && id.iter().any(u8::is_ascii_digit)).then(
            || {
                p.len()
                    + n
                    + run(&rest[n..], |c| {
                        c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':')
                    })
            },
        )
    })
}

/// 7–40 lowercase hex digits with at least one digit and one letter, as git prints a SHA.
fn is_hash(word: &[u8]) -> bool {
    (7..=40).contains(&word.len())
        && word.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && word.iter().any(u8::is_ascii_digit)
        && word.iter().any(u8::is_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(n: usize) -> String {
        "x".repeat(n)
    }

    #[test]
    fn every_limit_holds_at_its_boundary_and_breaks_one_over() {
        for (tool, key, limit) in FIELDS {
            let name = format!("{tool} {key}");
            let max = limit.line.unwrap_or(limit.total);
            assert!(limit.check(&line(max)).is_ok(), "{name}");
            let long = limit.check(&line(max + 1)).unwrap_err();
            assert!(
                long.contains(&format!("{} characters", max + 1)),
                "{name}: {long}"
            );
            assert!(long.contains(limit.tool), "{name}: {long}");
            let args = json!({ *key: line(max + 1) });
            assert_eq!(check_args(tool, &args), Err(long), "{name}");

            let at = vec!["x"; limit.lines].join("\n");
            assert!(limit.check(&at).is_ok(), "{name}");
            let over = vec!["x"; limit.lines + 1].join("\n");
            let err = limit.check(&over).unwrap_err();
            assert!(
                err.contains(&format!("is {} lines", limit.lines + 1)),
                "{name}: {err}"
            );
            assert!(limit.check(&at.replace('\n', "\n\n  \n")).is_ok(), "{name}");
        }
        assert_eq!(
            check_args("clan_status", &json!({"summary": line(999)})),
            Ok(())
        );
    }

    #[test]
    fn report_total_counts_every_character_up_to_300() {
        let summary = |last: usize| [line(100), line(99), line(last)].join("\n");
        assert_eq!(summary(98).chars().count(), 299);
        assert!(REPORT.check(&summary(99)).is_ok());
        // Counted as the schema's maxLength counts: surrounding whitespace too.
        assert!(REPORT.check(&format!("{} ", summary(99))).is_err());
        let err = REPORT.check(&summary(100)).unwrap_err();
        assert!(
            err.starts_with("The summary is 301 characters; keep it to 300."),
            "{err}"
        );
    }

    #[test]
    fn long_headline_and_long_detail_lines_say_how_to_fix_them() {
        let err = REPORT.check(&format!("{}\n- ok", line(142))).unwrap_err();
        assert_eq!(
            err,
            "Headline is 142 characters; keep line 1 to 100 (about 15 words) and lead with what \
             {user} must do. Move details into ≤3 short lines or the linked doc, then call \
             report_to_karl again."
        );
        let err = REPORT
            .check(&format!("PR ready\n- ok\n- {}", line(99)))
            .unwrap_err();
        assert!(
            err.starts_with("Line 3 is 101 characters; keep each line to 100."),
            "{err}"
        );
        assert!(
            REPORT
                .check(&format!("PR ready\n- ok\n- {}", line(98)))
                .is_ok()
        );
        let err = REPORT
            .check(&format!("PR ready\n\n- ok\n- {}", line(99)))
            .unwrap_err();
        assert!(err.starts_with("Line 4 is 101 characters"), "{err}");
    }

    #[test]
    fn hashes_uuids_and_internal_ids_are_rejected() {
        for (text, token, what) in [
            ("CI green at e84e836.", "e84e836", "a commit hash"),
            ("ready at 311d28a0f05f", "311d28a0f05f", "a commit hash"),
            (
                "id 550e8400-e29b-41d4-a716-446655440000 failed",
                "550e8400-e29b-41d4-a716-446655440000",
                "a UUID",
            ),
            (
                "Waiting on gate_4f7fe513036f",
                "gate_4f7fe513036f",
                "an internal id",
            ),
            (
                "(term_d3326e27) is stuck",
                "term_d3326e27",
                "an internal id",
            ),
            (
                "run_4aacfeb73635 done",
                "run_4aacfeb73635",
                "an internal id",
            ),
            (
                "worker term_0c5b615f-ca84-4f5c-96a4-8af49477ff0f",
                "term_0c5b615f-ca84-4f5c-96a4-8af49477ff0f",
                "an internal id",
            ),
            (
                "node dispatch:abc123def",
                "dispatch:abc123def",
                "an internal id",
            ),
            ("from sub:a1b2c3d4", "sub:a1b2c3d4", "an internal id"),
        ] {
            assert_eq!(
                REPORT.check(text).unwrap_err(),
                format!(
                    "Remove \"{token}\" (looks like {what}): {{user}} doesn't need it to act; \
                     the link carries it."
                ),
                "{text}"
            );
        }
        let err = STATUS
            .check("Rebased on e84e836; waiting on task_6a700f17069a")
            .unwrap_err();
        assert_eq!(
            err,
            "Remove \"e84e836\" (looks like a commit hash) and \"task_6a700f17069a\" (looks like \
             an internal id): {user} doesn't need them to act; the link carries them."
        );
    }

    #[test]
    fn versions_dates_numbers_tickets_words_links_and_paths_pass() {
        for text in [
            "Shipped v0.1.52 on 2026-12-10",
            "PR #15911 is ready",
            "ACME-4483 still In Progress; bead myr-uiq4.1 and myr-96y9",
            "deadbeef cafe facade 1234567 Dec2026 E84E836",
            "Merge https://github.com/o/r/commit/311d28a0f05f now?",
            "See (HTTPS://example.com/runs/run_4aacfeb73635) and file:///tmp/e84e836.md",
            "Review in ~/reports/pr-e84e836.md and (/tmp/run_4aacfeb73635/log)",
            "Ran run_lorekeeper, run_migration2 and task_update; terminal_count is 12",
            "Slack <@U0ACME0001> in C0ACME0001 at 1791300000.000001",
        ] {
            assert_eq!(REPORT.check(text), Ok(()), "{text}");
        }
        // 41 hex characters is past a SHA-1.
        assert!(REPORT.check(&format!("{}1", "a".repeat(40))).is_ok());
    }
}
