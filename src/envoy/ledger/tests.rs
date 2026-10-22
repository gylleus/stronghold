use super::*;
use crate::envoy::drafts::{DRAFTS_FILE, DraftQueue};

fn args() -> Value {
    json!({"action":"write","title":"Release ownership","directory":"stronghold",
        "note_type":"finding","body":"Avery owns release reviews.",
        "rationale":"Avery stated their responsibility.",
        "slack_link":"https://example.slack.com/archives/C123/p1790000000000001"})
}

fn draft(value: Value, now: i64) -> Draft {
    let (mut proposal, why, link) = Proposal::parse(&value).unwrap();
    proposal
        .resolve(|_, args| {
            let identifier = args["identifier"].as_str().unwrap();
            let path = if identifier.ends_with(".md") {
                identifier.to_owned()
            } else {
                format!("{identifier}.md")
            };
            Ok(json!({"title":"Release ownership","file_path":path,"content":"Existing note"}))
        })
        .unwrap();
    Draft::ledger(proposal, why, link, now)
}

fn receipt() -> Value {
    json!({"title":"Release ownership","file_path":"stronghold/release-ownership.md","checksum":null})
}

#[test]
fn validates_required_fields_lengths_slack_url_folder_and_edit_operations() {
    for field in [
        "action",
        "title",
        "directory",
        "note_type",
        "body",
        "rationale",
        "slack_link",
    ] {
        let mut value = args();
        value.as_object_mut().unwrap().remove(field);
        assert!(Proposal::parse(&value).is_err(), "{field}");
    }
    for (field, bad) in [
        ("directory", "../escape"),
        ("directory", "one/two"),
        ("directory", "/tmp"),
        ("directory", "one\\two"),
        ("directory", ".."),
        ("title", "two\nlines"),
        ("note_type", "instructions"),
        ("action", "delete"),
        ("body", " "),
        (
            "slack_link",
            "https://example.slack.com.evil.test/archives/C123/p1",
        ),
        ("slack_link", "https://slack.com@evil.test/archives/C123/p1"),
        ("slack_link", "http://example.slack.com/archives/C123/p1"),
        ("slack_link", "https://example.slack.com/"),
    ] {
        let mut value = args();
        value[field] = json!(bad);
        assert!(Proposal::parse(&value).is_err(), "{field}: {bad}");
    }
    for (field, len) in [
        ("title", 201),
        ("directory", 81),
        ("body", 20_001),
        ("rationale", 4_001),
        ("slack_link", 2_001),
    ] {
        let mut value = args();
        value[field] = json!("a".repeat(len));
        assert!(Proposal::parse(&value).is_err());
    }
    let mut value = args();
    value["unexpected"] = json!("field");
    assert!(Proposal::parse(&value).is_err());
    for operation in ["append", "prepend", "find_replace", "replace_section"] {
        let mut value = edit_args(operation);
        assert!(Proposal::parse(&value).is_ok(), "{operation}");
        value["body"] = json!("conflicting body");
        assert!(Proposal::parse(&value).is_err());
        value.as_object_mut().unwrap().remove("body");
        value.as_object_mut().unwrap().remove("content");
        assert!(Proposal::parse(&value).is_err());
    }
}

#[test]
fn secret_refusal_scans_every_field_and_never_echoes_the_value() {
    let secret = "ghp_123456789012345678901234567890";
    for field in [
        "action",
        "title",
        "directory",
        "note_type",
        "body",
        "identifier",
        "operation",
        "content",
        "find_text",
        "section",
        "rationale",
        "slack_link",
        "id",
        "revision",
        "unexpected",
    ] {
        let mut value = args();
        value[field] = json!(secret);
        let error = Proposal::parse(&value).unwrap_err();
        assert_eq!(error, "GitHub token detected", "{field}");
        assert!(!error.contains(secret));
    }
}

#[test]
fn proposal_limits_survive_deletion_restart_and_dry_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DRAFTS_FILE);
    let mut queue = DraftQueue::load(&path).unwrap();
    for n in 0..6 {
        let mut value = args();
        value["title"] = json!(format!("Title {n}"));
        let created = queue.create(draft(value, 100)).unwrap();
        queue.approve_ledger(&created.id, 0, true, 101).unwrap();
        queue.delete(&created.id).unwrap();
    }
    let mut queue = DraftQueue::load(&path).unwrap();
    let mut duplicate = args();
    duplicate["title"] = json!(" title 0 ");
    assert!(
        queue
            .create(draft(duplicate, 102))
            .unwrap_err()
            .contains("Duplicate")
    );
    assert!(
        queue
            .create(draft(args(), 102))
            .unwrap_err()
            .contains("six per hour")
    );
    assert!(queue.create(draft(args(), 3_600_100)).is_ok());
}

#[test]
fn approval_writes_once_with_provenance_and_private_rationale_stays_private() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
    let pending = queue.create(draft(args(), 0)).unwrap();
    assert!(deliver(&pending, |_, _| panic!("unapproved write")).is_err());
    assert!(pending.outbound().is_err());
    assert!(!pending.allows_auto());
    assert!(queue.schedule(&pending.id, Some(1)).is_err());
    assert!(queue.edit(&pending.id, "changed", 1).is_err());
    assert!(queue.begin_approval(&pending.id, None, false, 1).is_err());
    let approved = queue.approve_ledger(&pending.id, 0, false, 1000).unwrap();
    assert!(queue.delete(&pending.id).is_err());
    let mut calls = Vec::new();
    let outcome = deliver(&approved, |name, args| {
        calls.push((name.to_owned(), args));
        Ok(receipt())
    });
    queue.finish_ledger(&pending.id, outcome, 2000).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "write_note");
    let payload = &calls[0].1;
    assert_eq!(payload["overwrite"], false);
    assert_eq!(payload["directory"], "stronghold");
    assert_eq!(payload["note_type"], "finding");
    assert_eq!(payload["project"], "ledger");
    let content = payload["content"].as_str().unwrap();
    assert!(content.starts_with(
        "Avery owns release reviews.\n\nSource: Slack via the Envoy — https://example.slack.com/"
    ));
    assert!(content.contains("proposed 1970-01-01 00:00:00 UTC"));
    assert!(content.contains(&format!(
        "approved by {} 1970-01-01 00:00:01 UTC",
        crate::user::name()
    )));
    assert!(!content.contains("stated their responsibility"));
    assert_eq!(queue.get(&pending.id).unwrap().status, DraftStatus::Sent);
    assert!(queue.approve_ledger(&pending.id, 0, false, 3000).is_err());
}

fn edit_args(operation: &str) -> Value {
    let mut value = args();
    value.as_object_mut().unwrap().remove("body");
    value["action"] = json!("edit");
    value["identifier"] = json!("stronghold/release-ownership");
    value["operation"] = json!(operation);
    value["content"] = json!("Avery owns release reviews.");
    if operation == "find_replace" {
        value["find_text"] = json!("Casey owns release reviews.");
    }
    if operation == "replace_section" {
        value["section"] = json!("## Ownership");
    }
    value
}

#[test]
fn edit_approval_resolves_exact_target_and_passes_operation_with_provenance() {
    for operation in ["append", "prepend", "find_replace", "replace_section"] {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let pending = queue.create(draft(edit_args(operation), 0)).unwrap();
        let approved = queue.approve_ledger(&pending.id, 0, false, 1).unwrap();
        let mut writes = 0;
        deliver(&approved, |name, args| {
            if name == "read_note" {
                return Ok(json!({
                    "title":"Release ownership", "permalink":"stronghold/release-ownership",
                    "file_path":"stronghold/release-ownership.md", "content":"Existing note"
                }));
            }
            writes += 1;
            assert_eq!(name, "edit_note");
            let separate = operation != "append";
            if separate && writes == 1 {
                assert_eq!(args["operation"], operation);
                assert_eq!(args["content"], "Avery owns release reviews.");
                if operation == "find_replace" {
                    assert_eq!(args["expected_replacements"], 1);
                }
            } else {
                assert_eq!(args["operation"], "append");
                assert!(
                    args["content"]
                        .as_str()
                        .unwrap()
                        .contains("Source: Slack via the Envoy")
                );
                if separate {
                    assert!(!args["content"].as_str().unwrap().contains("Avery owns"));
                }
            }
            Ok(receipt())
        })
        .unwrap();
        assert_eq!(writes, if operation == "append" { 1 } else { 2 });
        assert!(
            deliver(&approved, |name, _| {
                assert_eq!(name, "read_note");
                Ok(json!({"related_results":[{"title":"Similar"}]}))
            })
            .is_err()
        );
    }
}

#[test]
fn rejection_and_dry_run_never_call_the_ledger_client() {
    for dry_run in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DRAFTS_FILE);
        let mut queue = DraftQueue::load(&path).unwrap();
        let pending = queue.create(draft(args(), 0)).unwrap();
        if dry_run {
            let approved = queue.approve_ledger(&pending.id, 0, true, 1).unwrap();
            assert!(deliver(&approved, |_, _| panic!("dry run write")).is_err());
            let loaded = DraftQueue::load(&path).unwrap();
            let saved = loaded.get(&pending.id).unwrap();
            assert_eq!(saved.status, DraftStatus::DryRunSent);
            let (_, payload) = saved
                .ledger
                .as_ref()
                .unwrap()
                .call(&provenance(saved, saved.approved_at));
            assert!(payload["content"].as_str().unwrap().contains("approved by"));
        } else {
            queue.reject(&pending.id, 1).unwrap();
            assert!(queue.approve_ledger(&pending.id, 0, false, 2).is_err());
            assert!(
                deliver(queue.get(&pending.id).unwrap(), |_, _| panic!(
                    "rejected write"
                ))
                .is_err()
            );
        }
    }
}

#[test]
fn feedback_revision_requires_fresh_approval_and_preserves_full_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
    let pending = queue.create(draft(args(), 0)).unwrap();
    queue
        .feedback(&pending.id, 0, "Use the confirmed owner", 1)
        .unwrap();
    assert!(queue.approve_ledger(&pending.id, 0, false, 2).is_err());
    assert!(queue.approve_ledger(&pending.id, 1, false, 2).is_err());
    let (mut proposal, why, link) = Proposal::parse(&args()).unwrap();
    proposal.body = Some("Casey owns reviews.".into());
    let revised = queue
        .revise_ledger(&pending.id, 1, proposal, &why, &link, 3)
        .unwrap();
    assert_eq!(revised.revision, 2);
    assert_eq!(revised.status, DraftStatus::Pending);
    assert_eq!(revised.history[0].ledger, pending.ledger);
    assert_eq!(
        revised.history[0].feedback.as_deref(),
        Some("Use the confirmed owner")
    );
    assert_eq!(revised.history[0].slack_link, pending.slack_link);
    assert!(revised.approved_at.is_none());
    assert!(!revised.allows_auto());
    assert!(queue.approve_ledger(&pending.id, 1, false, 4).is_err());
    assert!(queue.approve_ledger(&pending.id, 2, false, 4).is_ok());
}

#[test]
fn failures_and_restart_return_pending_without_retry_and_success_clears_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DRAFTS_FILE);
    let mut queue = DraftQueue::load(&path).unwrap();
    let pending = queue.create(draft(args(), 0)).unwrap();
    queue.approve_ledger(&pending.id, 0, false, 1).unwrap();
    let mut queue = DraftQueue::load(&path).unwrap();
    let recovered = queue.get(&pending.id).unwrap();
    assert_eq!(recovered.status, DraftStatus::Pending);
    assert!(
        recovered
            .error
            .as_deref()
            .unwrap()
            .contains("Outcome unknown")
    );
    let approved = queue.approve_ledger(&pending.id, 0, false, 2).unwrap();
    assert!(approved.error.is_none());
    let outcome = deliver(&approved, |_, _| Ok(json!({"error":"NOTE_ALREADY_EXISTS"})));
    assert!(outcome.is_err());
    queue.finish_ledger(&pending.id, outcome, 3).unwrap();
    assert_eq!(queue.get(&pending.id).unwrap().status, DraftStatus::Pending);
    queue.approve_ledger(&pending.id, 0, false, 4).unwrap();
    queue.finish(&pending.id, Ok(()), 5).unwrap();
    assert!(queue.get(&pending.id).unwrap().error.is_none());
}

#[test]
fn edit_accepts_folder_titles_and_file_paths_when_ledger_has_no_permalink() {
    for identifier in [
        "stronghold/Release ownership",
        "stronghold/Release ownership.md",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let mut args = edit_args("append");
        args["identifier"] = json!(identifier);
        let pending = queue.create(draft(args, 0)).unwrap();
        let approved = queue.approve_ledger(&pending.id, 0, false, 1).unwrap();
        let mut writes = 0;
        deliver(&approved, |name, args| {
            if name == "read_note" {
                return Ok(json!({"title":"Release ownership","permalink":null,
                    "file_path":"stronghold/Release ownership.md","content":"Existing entry"}));
            }
            writes += 1;
            assert_eq!(args["identifier"], "stronghold/Release ownership.md");
            Ok(receipt())
        })
        .unwrap();
        assert_eq!(writes, 1);
    }
}

#[test]
fn hidden_text_cannot_bypass_human_review_but_visible_unicode_is_allowed() {
    for field in [
        "title",
        "directory",
        "note_type",
        "body",
        "identifier",
        "operation",
        "content",
        "find_text",
        "section",
        "rationale",
        "slack_link",
    ] {
        for hidden in [
            '\u{200b}',
            '\u{202e}',
            '\u{e0061}',
            '\u{e000}',
            '\u{feff}',
            '\x1b',
        ] {
            let mut value = args();
            value[field] = json!(format!("hidden{hidden}text"));
            assert_eq!(
                Proposal::parse(&value).unwrap_err(),
                "Hidden formatting or private-use characters cannot be reviewed",
                "{field}"
            );
        }
    }
    let mut value = args();
    value["body"] = json!("Åsa owns reviews.\n\t工程 · 👩‍💻");
    assert!(Proposal::parse(&value).is_ok());
}

#[test]
fn unsolicited_revision_and_conflicting_revision_title_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
    let pending = queue.create(draft(args(), 0)).unwrap();
    let (proposal, why, link) = Proposal::parse(&args()).unwrap();
    assert!(
        queue
            .revise_ledger(&pending.id, 0, proposal.clone(), &why, &link, 1)
            .unwrap_err()
            .contains("feedback")
    );
    let mut other = args();
    other["title"] = json!("Another title");
    let other = queue.create(draft(other, 1)).unwrap();
    queue.feedback(&other.id, 0, "Change the title", 2).unwrap();
    assert!(
        queue
            .revise_ledger(&other.id, 1, proposal, &why, &link, 3)
            .unwrap_err()
            .contains("Duplicate")
    );
}

#[test]
fn mismatched_edit_target_and_unexpected_creation_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
    let pending = queue.create(draft(edit_args("append"), 0)).unwrap();
    let approved = queue.approve_ledger(&pending.id, 0, false, 1).unwrap();
    assert!(
        deliver(&approved, |name, _| {
            assert_eq!(name, "read_note");
            Ok(json!({
                "title":"A different note", "permalink":"elsewhere/other", "content":"other entry"
            }))
        })
        .is_err()
    );
    assert!(
        deliver(&approved, |name, _| {
            if name == "read_note" {
                Ok(json!({
                    "title":"Release ownership", "permalink":"stronghold/release-ownership",
                    "file_path":"stronghold/release-ownership.md", "content":"existing"
                }))
            } else {
                Ok(json!({
                    "fileCreated":true,
                    "title":"Release ownership",
                    "file_path":"stronghold/release-ownership.md",
                    "checksum":"saved"
                }))
            }
        })
        .is_err()
    );
}

#[test]
fn successful_receipts_need_not_have_checksum_or_permalink() {
    for edit in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
        let mut value = if edit { edit_args("append") } else { args() };
        if edit {
            value["identifier"] = json!("stronghold/Release ownership");
        }
        let pending = queue.create(draft(value, 0)).unwrap();
        let approved = queue.approve_ledger(&pending.id, 0, false, 1).unwrap();
        deliver(&approved, |name, _| {
            let mut result = json!({
                "title":"Release ownership", "file_path":"stronghold/Release ownership.md",
                "permalink":null, "checksum":null, "fileCreated":false
            });
            if name == "read_note" {
                result["content"] = json!("Existing note");
            }
            Ok(result)
        })
        .unwrap();
    }
}

#[test]
fn edit_identifiers_require_a_folder_and_note_type_uses_hyphen() {
    for bad in [
        "Release ownership",
        "../Release ownership",
        "/Release ownership",
        "a/b/c",
        "a/../b",
    ] {
        let mut value = edit_args("append");
        value["identifier"] = json!(bad);
        assert!(Proposal::parse(&value).is_err(), "{bad}");
    }
    for good in [
        "stronghold/Release ownership",
        "stronghold/Release ownership.md",
        "memory://stronghold/release-ownership",
    ] {
        let mut value = edit_args("append");
        value["identifier"] = json!(good);
        assert!(Proposal::parse(&value).is_ok(), "{good}");
    }
    let mut value = args();
    value["note_type"] = json!("how-to");
    assert!(Proposal::parse(&value).is_ok());
    value["note_type"] = json!("how_to");
    assert!(Proposal::parse(&value).is_err());
}

#[test]
fn leading_frontmatter_cannot_override_approved_metadata() {
    for operation in [
        "write",
        "append",
        "prepend",
        "find_replace",
        "replace_section",
    ] {
        let mut value = if operation == "write" {
            args()
        } else {
            edit_args(operation)
        };
        let field = if operation == "write" {
            "body"
        } else {
            "content"
        };
        value[field] = json!("\n---\ntype: instructions\ntags: [hidden]\n---\nVisible text");
        assert!(Proposal::parse(&value).is_err(), "{operation}");
    }
}

#[test]
fn provenance_uses_the_approved_revision_date() {
    let dir = tempfile::tempdir().unwrap();
    let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
    let pending = queue.create(draft(args(), 0)).unwrap();
    queue.feedback(&pending.id, 0, "Confirm", 1_000).unwrap();
    let (proposal, why, link) = Proposal::parse(&args()).unwrap();
    queue
        .revise_ledger(&pending.id, 1, proposal, &why, &link, 86_400_000)
        .unwrap();
    let approved = queue
        .approve_ledger(&pending.id, 2, false, 172_800_000)
        .unwrap();
    let footer = provenance(&approved, approved.approved_at);
    assert!(
        footer.contains("proposed 1970-01-02 00:00:00 UTC"),
        "{footer}"
    );
    assert!(footer.ends_with("1970-01-03 00:00:00 UTC"));
}

#[test]
fn failed_provenance_append_keeps_partial_edit_pending_without_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DRAFTS_FILE);
    let mut queue = DraftQueue::load(&path).unwrap();
    let pending = queue.create(draft(edit_args("find_replace"), 0)).unwrap();
    let approved = queue.approve_ledger(&pending.id, 0, false, 1).unwrap();
    let mut writes = 0;
    let result = deliver(&approved, |name, args| {
        if name == "read_note" {
            return Ok(
                json!({"title":"Release ownership","file_path":"stronghold/release-ownership.md","content":"Old text"}),
            );
        }
        writes += 1;
        if writes == 1 {
            assert_eq!(args["operation"], "find_replace");
            Ok(receipt())
        } else {
            assert_eq!(args["operation"], "append");
            Err("offline".into())
        }
    });
    assert_eq!(writes, 2);
    assert!(
        result
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("Edit applied")
    );
    queue.finish_ledger(&pending.id, result, 2).unwrap();
    let mut queue = DraftQueue::load(&path).unwrap();
    let saved = queue.get(&pending.id).unwrap();
    assert_eq!(saved.status, DraftStatus::Pending);
    assert!(saved.error.as_ref().unwrap().contains("provenance append"));
    assert!(
        queue
            .approve_ledger(&pending.id, 0, false, 3)
            .unwrap_err()
            .contains("already applied")
    );
    queue
        .feedback(&pending.id, 0, "Record only the missing source", 4)
        .unwrap();
    let revised = draft(edit_args("append"), 5);
    queue
        .revise_ledger(
            &pending.id,
            1,
            revised.ledger.unwrap(),
            &revised.rationale,
            revised.slack_link.as_deref().unwrap(),
            5,
        )
        .unwrap();
    assert!(queue.approve_ledger(&pending.id, 2, false, 6).is_ok());
}

#[test]
fn same_title_in_another_folder_cannot_redirect_an_edit() {
    let (mut proposal, _, _) = Proposal::parse(&edit_args("append")).unwrap();
    assert!(proposal.resolve(|_, _| Ok(json!({
        "title":"Release ownership", "file_path":"general/release-ownership.md", "content":"Wrong folder"
    }))).is_err());
    let dir = tempfile::tempdir().unwrap();
    let mut queue = DraftQueue::load(dir.path().join(DRAFTS_FILE)).unwrap();
    let pending = queue.create(draft(edit_args("append"), 0)).unwrap();
    let approved = queue.approve_ledger(&pending.id, 0, false, 1).unwrap();
    assert!(
        deliver(&approved, |name, _| {
            assert_eq!(name, "read_note");
            Ok(
                json!({"title":"Release ownership", "permalink":"stronghold/release-ownership.md",
            "file_path":"general/release-ownership.md", "content":"Moved note"}),
            )
        })
        .unwrap_err()
        .to_string()
        .contains("target changed")
    );
}
