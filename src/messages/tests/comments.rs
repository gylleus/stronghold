use super::*;
use crate::board::{Actor, BOARD_FILE, Board, CardDraft, CardId, Owner};

fn owner(handle: &str) -> Owner {
    Owner {
        name: format!("Owner {handle}"),
        terminal: Some(handle.into()),
    }
}
fn add(b: &mut Board, lane: &str) -> CardId {
    b.create(
        CardDraft {
            title: "Comments and attachments".into(),
            lane: lane.into(),
            ..Default::default()
        },
        Actor::User,
        1,
    )
    .unwrap()
}
fn save(s: &Store, b: &Board) {
    b.save(&s.dir.join(BOARD_FILE)).unwrap();
}
fn assigned(s: &Store, lane: &str) -> Board {
    let mut b = Board::default();
    let id = add(&mut b, lane);
    b.assign(id, Some(owner("old")), Actor::User, 2).unwrap();
    save(s, &b);
    b
}
// Two live dwarves with distinct transcripts. Reusing the same session id
// across terminals is evidence of a Claude resume, not a reassignment.
fn both(s: &Store) -> Fleet {
    let mut f = fleet(s, "old", AgentIdentity::Claude);
    let path = s.dir.join("new.jsonl");
    fs::write(&path, "").unwrap();
    f.terminals
        .extend(fleet(s, "new", AgentIdentity::Claude).terminals);
    f.sessions.insert("new".into(), ("other_sid".into(), path));
    f
}

fn planned(s: &Store, f: &Fleet, at: i64) -> Box<Envelope> {
    let mut plans = s.poll(f, at).unwrap();
    assert_eq!(plans.len(), 1);
    let Plan::Send(e) = plans.remove(0) else {
        panic!()
    };
    e
}
fn held(s: &Store, f: &Fleet, stage: Stage, at: i64) {
    assert!(s.poll(f, at).unwrap().is_empty());
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-1"].stage, stage);
    assert!(v.messages[0].to.is_empty());
    assert_eq!(v.deliveries["M-1"].attempts, 0);
}

#[test]
fn lanes_and_reopening_preserve_text_and_picture_lines() {
    for (lane, reason) in [
        ("backlog", Some(Stage::Backlog)),
        ("todo", Some(Stage::ToDo)),
        ("in_progress", None),
        ("in_review", None),
        ("ready_to_merge", None),
        ("done", Some(Stage::Done)),
    ] {
        let (_d, s) = fixture();
        let f = fleet(&s, "old", AgentIdentity::Claude);
        let mut b = assigned(&s, lane);
        let pic = s.attach_bytes(b"pic", "png").unwrap();
        s.comment("B-1", "Line one\nLine two", vec![pic.clone()], 3)
            .unwrap();
        if let Some(reason) = reason {
            held(&s, &f, reason, 4);
            b.move_card(CardId(1), "in_progress", None, Actor::User, 5)
                .unwrap();
            save(&s, &b);
        }
        let e = send(&s, &f, 6);
        assert_eq!(
            e.line(),
            format!(
                "Karl comments on B-1 \"Comments and attachments\" (M-1): Line one\nLine two\nPicture: {}",
                pic.display()
            )
        );
        let v = s.read().unwrap();
        assert_eq!(v.messages[0].to, "term:old");
        assert_eq!(v.threads("term:old")[0].messages, v.card_thread("B-1"));
    }
}

#[test]
fn missing_board_no_owner_dead_owner_and_name_fallback() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "new", AgentIdentity::Claude);
    s.comment("B-1", "Hello", vec![], 1).unwrap();
    held(&s, &f, Stage::CardUnavailable, 2);
    let mut b = Board::default();
    let id = add(&mut b, "in_review");
    save(&s, &b);
    held(&s, &f, Stage::NoOwner, 3);
    b.assign(id, Some(owner("old")), Actor::User, 4).unwrap();
    save(&s, &b);
    held(&s, &f, Stage::Dead, 5);
    f.owners.push(Owner {
        name: "Owner old".into(),
        terminal: Some("new".into()),
    });
    f.owners.push(Owner {
        name: "Owner old".into(),
        terminal: Some("duplicate".into()),
    });
    held(&s, &f, Stage::Unverified, 6);
    f.owners.pop();
    f.busy_input.insert("new".into());
    held(&s, &f, Stage::Draft, 7);
    f.busy_input.clear();
    assert_eq!(send(&s, &f, 8).target.handle, "new");
}

#[test]
fn a_raise_beats_a_name_match_and_a_parked_owner_wakes() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "raised", AgentIdentity::Claude);
    assigned(&s, "in_progress");
    let mut rising = crate::risen::fixture("raised");
    rising.original_node_id = "term:old".into();
    s.risen(&rising).unwrap();
    f.owners.push(Owner {
        name: "Owner old".into(),
        terminal: Some("other".into()),
    });
    f.parked.insert("raised".into());
    s.comment("B-1", "Wake", vec![], 3).unwrap();
    assert!(matches!(s.poll(&f,4).unwrap().as_slice(),[Plan::Wake(n)] if n=="term:raised"));
    f.parked.clear();
    assert_eq!(send(&s, &f, 5).target.handle, "raised");
    assert_eq!(s.read().unwrap().messages[0].to, "term:raised");
}

#[test]
fn stale_plans_cannot_type_after_a_lane_or_owner_change() {
    let (_d, s) = fixture();
    let f = both(&s);
    let mut b = assigned(&s, "in_progress");
    s.comment("B-1", "For the owner", vec![], 3).unwrap();
    let e = planned(&s, &f, 4);
    b.move_card(CardId(1), "in_review", None, Actor::User, 5)
        .unwrap();
    save(&s, &b);
    assert!(e.claim(&s, vec![], 6).unwrap().is_none());
    let e = planned(&s, &f, 7);
    b.assign(CardId(1), Some(owner("new")), Actor::User, 8)
        .unwrap();
    save(&s, &b);
    assert!(e.claim(&s, vec![], 9).unwrap().is_none());
    assert_eq!(send(&s, &f, 11).target.handle, "new");
}

#[test]
fn reassigned_after_typing_only_the_original_receipt_and_answer_count() {
    let (_d, s) = fixture();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    let mut b = assigned(&s, "in_progress");
    s.comment("B-1", "Status?", vec![], 3).unwrap();
    let e = send(&s, &f, 4);
    let base = CardDraft::from(b.card(CardId(1)).unwrap());
    b.update(
        CardId(1),
        &base,
        CardDraft {
            title: "Edited".into(),
            ..base.clone()
        },
        Actor::User,
        5,
    )
    .unwrap();
    b.assign(CardId(1), Some(owner("new")), Actor::User, 6)
        .unwrap();
    save(&s, &b);
    let s = Store::new(&s.dir);
    let new = both(&s);
    assert!(s.poll(&new, 30_000).unwrap().is_empty());
    assert_eq!(s.read().unwrap().deliveries["M-1"].stage, Stage::NoReceipt);
    append(
        &s,
        &[
            json!({"type":"user","message":{"content":e.line()}}),
            json!({"type":"assistant","message":{"id":"a","stop_reason":"end_turn","content":[{"type":"text","text":"Here"}]}}),
            json!({"type":"system"}),
        ],
    );
    assert!(s.poll(&new, 31_000).unwrap().is_empty());
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-1"].stage, Stage::Answered);
    assert_eq!(v.deliveries["M-1"].attempts, 1);
    let thread = v.card_thread("B-1");
    assert_eq!(thread.len(), 2);
    assert_eq!(thread[0].to, "term:old");
    assert_eq!(thread[1].from, "term:old");
    assert_eq!(thread[1].text, "Here");
    assert_eq!(thread, v.threads("term:old")[0].messages);
    assert!(v.threads("term:new").is_empty());
}

#[test]
fn reports_and_asks_use_the_last_assignment_even_after_a_move_and_a_raise() {
    let (_d, s) = fixture();
    let mut b = assigned(&s, "in_progress");
    let second = add(&mut b, "in_review");
    b.assign(second, Some(owner("old")), Actor::User, 3)
        .unwrap();
    b.move_card(CardId(1), "ready_to_merge", None, Actor::User, 4)
        .unwrap();
    save(&s, &b);
    let mut rising = crate::risen::fixture("new");
    rising.original_node_id = "term:old".into();
    s.risen(&rising).unwrap();
    let mut reports = Reports::open(&s.dir.join(crate::agent_reports::FILE)).unwrap();
    for (i, text) in ["First", "Second?", "Still works?"].into_iter().enumerate() {
        let mut r = question(text, 10 + i as i64);
        r.from_ask = i != 0;
        r.origin.terminal_handle = Some("new".into());
        r.node_id = "term:new".into();
        if i == 2 {
            fs::write(s.dir.join(BOARD_FILE), "{").unwrap();
        }
        reports.accept(r).unwrap();
    }
    let v = s.read().unwrap();
    assert_eq!(
        v.card_thread("B-2")
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["First", "Second?"]
    );
    assert!(v.card_thread("B-1").is_empty());
    assert_eq!(v.messages.len(), 3);
    assert!(v.messages[2].card.is_none());
}

#[test]
fn send_anyway_is_bound_to_the_held_owner() {
    let (_d, s) = fixture();
    let now = crate::control::server::now_ms();
    rollout(&s, "one", now);
    let mut f = codex_fleet(&s, &["old", "new"], now - 1000, now);
    f.complete = true;
    let mut b = assigned(&s, "in_progress");
    s.comment("B-1", "Approved", vec![], now).unwrap();
    held(&s, &f, Stage::Unverified, now);
    s.approve("M-1", now, |_| Ok(f.terminals[0].clone()))
        .unwrap();
    let e = planned(&s, &f, now + 1);
    let first = e
        .delivery
        .approved()
        .unwrap()
        .candidates(s.dir.join("rollouts"), now + 1)
        .unwrap();
    b.assign(CardId(1), Some(owner("new")), Actor::User, now + 2)
        .unwrap();
    save(&s, &b);
    assert!(e.claim(&s, first, now + 3).unwrap().is_none());
    held(&s, &f, Stage::Unverified, now + 4);
    s.approve("M-1", now + 5, |h| {
        assert_eq!(h, "new");
        Ok(f.terminals[1].clone())
    })
    .unwrap();
    let e = planned(&s, &f, now + 6);
    assert_eq!(
        e.line(),
        "Karl comments on B-1 \"Comments and attachments\" (M-1): Approved"
    );
    let cursors = e
        .delivery
        .approved()
        .unwrap()
        .candidates(s.dir.join("rollouts"), now + 7)
        .unwrap();
    assert!(e.claim(&s, cursors, now + 7).unwrap().is_some());
    assert_eq!(s.read().unwrap().messages[0].to, "term:new");
}

#[test]
fn draft_hold_follows_the_next_owner_without_addressing_the_old_one() {
    let (_d, s) = fixture();
    let mut f = both(&s);
    let mut b = assigned(&s, "in_progress");
    f.busy_input.insert("old".into());
    s.comment("B-1", "One", vec![], 3).unwrap();
    held(&s, &f, Stage::Draft, 4);
    b.assign(CardId(1), Some(owner("new")), Actor::User, 5)
        .unwrap();
    save(&s, &b);
    let s = Store::new(&s.dir);
    assert_eq!(send(&s, &f, 6).target.handle, "new");
    let v = s.read().unwrap();
    assert!(v.threads("term:old").is_empty());
    assert_eq!(v.threads("term:new")[0].messages, v.card_thread("B-1"));
}

#[test]
fn a_linked_question_and_replies_stay_on_the_active_card_that_started_the_turn() {
    let (_d, s) = fixture();
    let mut b = assigned(&s, "in_progress");
    let id = add(&mut b, "in_review");
    b.assign(id, Some(owner("old")), Actor::User, 3).unwrap();
    save(&s, &b);
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.comment("B-1", "Need anything?", vec![], 4).unwrap();
    let e = send(&s, &f, 5);
    s.mirror(&[Event::report(&question("Ship it?", 8), Kind::Report, 8)])
        .unwrap();
    append(
        &s,
        &[
            json!({"type":"user","timestamp":6,"message":{"content":e.line()}}),
            json!({"type":"assistant","timestamp":9,"message":{"id":"a","stop_reason":"end_turn","content":[{"type":"text","text":"Closing"}]}}),
            json!({"type":"system","timestamp":10}),
        ],
    );
    s.poll(&f, 11).unwrap();
    let v = s.read().unwrap();
    assert_eq!(v.messages.len(), 2);
    assert_eq!(v.messages[1].card.as_deref(), Some("B-1"));
    assert!(v.card_thread("B-2").is_empty());
    assert_eq!(v.deliveries["M-1"].stage, Stage::Answered);
    s.reply("M-2", "The light one", vec![], 12).unwrap();
    let e = send(&s, &f, 13);
    append(
        &s,
        &[
            json!({"type":"user","timestamp":14,"message":{"content":e.line()}}),
            json!({"type":"assistant","timestamp":15,"message":{"id":"b","stop_reason":"end_turn","content":[{"type":"text","text":"Done, light grey"}]}}),
            json!({"type":"system","timestamp":16}),
        ],
    );
    s.poll(&f, 17).unwrap();
    let v = s.read().unwrap();
    assert_eq!(v.card_thread("B-1").len(), 4);
    assert!(v.card_thread("B-2").is_empty());
    assert!(v.messages.iter().all(|m| m.card.as_deref() == Some("B-1")));
    assert_eq!(v.card_thread("B-1")[3].text, "Done, light grey");
}

#[test]
fn chat_and_the_closing_answer_stay_on_the_questions_card() {
    let (_d, s) = fixture();
    assigned(&s, "in_progress");
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.mirror(&[Event::report(&question("Ship it?", 3), Kind::Report, 3)])
        .unwrap();
    s.chat("old", "Yes", 4, Some(f.sessions["old"].clone()))
        .unwrap();
    append(
        &s,
        &[
            json!({"type":"user","timestamp":5,"message":{"content":"Yes"}}),
            json!({"type":"assistant","timestamp":6,"message":{"id":"a","stop_reason":"end_turn","content":[{"type":"text","text":"Shipped"}]}}),
            json!({"type":"system","timestamp":7}),
        ],
    );
    s.poll(&f, 8).unwrap();
    let v = s.read().unwrap();
    assert_eq!(
        v.card_thread("B-1")
            .into_iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["Ship it?", "Yes", "Shipped"]
    );
}

#[test]
fn only_the_first_reservation_binds_a_comment_to_a_cli() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "old", AgentIdentity::Claude);
    let mut b = assigned(&s, "todo");
    s.comment("B-1", "Spec note", vec![], 3).unwrap();
    held(&s, &f, Stage::ToDo, 4);
    f.terminals[0].agent_started_ms = Some(10);
    f.sessions.get_mut("old").unwrap().0 = "fresh".into();
    held(&s, &f, Stage::ToDo, 11);
    b.move_card(CardId(1), "in_progress", None, Actor::User, 12)
        .unwrap();
    save(&s, &b);
    send(&s, &f, 13);
    let s = Store::new(&s.dir);
    // Retry and direct replies still belong to the CLI that got the comment.
    let retry = planned(&s, &f, 20_000);
    s.reply("M-1", "One more thing", vec![], 20_001).unwrap();
    f.terminals[0].agent_started_ms = Some(20_002);
    f.sessions.get_mut("old").unwrap().0 = "replacement".into();
    assert!(s.poll(&f, 20_003).unwrap().is_empty());
    assert!(retry.claim(&s, vec![], 20_004).unwrap().is_none());
    assert!(s.poll(&f, 40_000).unwrap().is_empty());
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-1"].attempts, 1);
    assert_eq!(v.deliveries["M-1"].stage, Stage::Dead);
    assert_eq!(v.deliveries["M-2"].stage, Stage::Dead);
}

fn report(s: &Store, handle: &str, name: &str, at: i64) {
    let mut r = question("Ship it?", at);
    r.origin.terminal_handle = Some(handle.into());
    r.node_id = format!("term:{handle}");
    r.label = name.into();
    s.mirror(&[Event::report(&r, Kind::Report, at)]).unwrap();
}

#[test]
fn a_partial_list_cannot_prove_a_unique_name_even_without_a_saved_handle() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "a", AgentIdentity::Claude);
    let mut b = Board::default();
    let id = add(&mut b, "in_progress");
    b.assign(
        id,
        Some(Owner {
            name: "Twin".into(),
            terminal: None,
        }),
        Actor::King,
        2,
    )
    .unwrap();
    save(&s, &b);
    s.comment("B-1", "Hello", vec![], 3).unwrap();
    f.owners = ["a", "b"]
        .map(|h| Owner {
            name: "Twin".into(),
            terminal: Some(h.into()),
        })
        .into();
    held(&s, &f, Stage::Unverified, 4);
    f.owners.pop();
    f.complete = false;
    held(&s, &f, Stage::Unverified, 5);
    f.complete = true;
    assert_eq!(send(&s, &f, 6).target.handle, "a");
}

#[test]
fn default_labels_never_identify_a_different_owner_in_either_direction() {
    for name in [
        "Dwarf",
        "Claude Code",
        "Codex",
        "Claude",
        "Worker",
        "codex ready",
    ] {
        let (_d, s) = fixture();
        let mut f = fleet(&s, "stranger", AgentIdentity::Claude);
        let mut b = Board::default();
        let id = add(&mut b, "in_progress");
        b.assign(
            id,
            Some(Owner {
                name: name.into(),
                ..owner("gone")
            }),
            Actor::User,
            2,
        )
        .unwrap();
        save(&s, &b);
        f.owners.push(Owner {
            name: name.into(),
            ..owner("stranger")
        });
        s.comment("B-1", "Hello", vec![], 3).unwrap();
        held(&s, &f, Stage::Dead, 4);
        report(&s, "stranger", name, 5);
        assert!(s.read().unwrap().messages[1].card.is_none());
        report(&s, "gone", name, 6);
        assert_eq!(s.read().unwrap().messages[2].card.as_deref(), Some("B-1"));
    }
}

#[test]
fn reports_follow_the_same_named_owner_as_comments() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "new", AgentIdentity::Claude);
    f.owners.push(Owner {
        name: "Owner old".into(),
        ..owner("new")
    });
    assigned(&s, "in_progress");
    s.comment("B-1", "Hello", vec![], 4).unwrap();
    assert_eq!(send(&s, &f, 5).target.handle, "new");
    report(&s, "new", "Owner old", 6);
    assert_eq!(s.read().unwrap().messages[1].card.as_deref(), Some("B-1"));
}

#[test]
fn reports_prefer_active_cards_then_fall_back_to_the_latest_assignment() {
    let (_d, s) = fixture();
    let mut b = assigned(&s, "in_progress");
    let id = add(&mut b, "in_progress");
    b.assign(id, Some(owner("old")), Actor::User, 3).unwrap();
    b.move_card(id, "done", None, Actor::User, 4).unwrap();
    save(&s, &b);
    report(&s, "old", "Owner old", 5);
    b.move_card(CardId(1), "done", None, Actor::User, 6)
        .unwrap();
    save(&s, &b);
    report(&s, "old", "Owner old", 7);
    let v = s.read().unwrap();
    assert_eq!(v.messages[0].card.as_deref(), Some("B-1"));
    assert_eq!(v.messages[1].card.as_deref(), Some("B-2"));
}

#[test]
fn replying_on_a_waiting_card_creates_another_comment_and_updates_both_holds() {
    let (_d, s) = fixture();
    let f = fleet(&s, "old", AgentIdentity::Claude);
    let mut b = assigned(&s, "backlog");
    s.comment("B-1", "One", vec![], 3).unwrap();
    held(&s, &f, Stage::Backlog, 4);
    let pic = s.attach_bytes(b"pic", "png").unwrap();
    let reply = s.reply("M-1", "Two", vec![pic.clone()], 5).unwrap();
    assert_eq!(reply.kind, "comment");
    assert_eq!(reply.card.as_deref(), Some("B-1"));
    assert!(reply.reply_to.is_none() && reply.to.is_empty());
    held(&s, &f, Stage::Backlog, 6);
    b.move_card(CardId(1), "in_progress", None, Actor::User, 7)
        .unwrap();
    save(&s, &b);
    let first = planned(&s, &f, 8);
    let mut d = first.delivery.clone();
    d.stage = Stage::Draft;
    s.hold(first.previous.as_ref(), d).unwrap();
    drop(planned(&s, &f, 9));
    let v = s.read().unwrap();
    assert_eq!(v.deliveries["M-1"].stage, Stage::Draft);
    assert_eq!(v.deliveries["M-2"].stage, Stage::Retry);
    send(&s, &f, 10);
    let second = send(&s, &f, 11);
    assert!(
        second
            .line()
            .ends_with(&format!("(M-2): Two\nPicture: {}", pic.display()))
    );
    assert_eq!(s.read().unwrap().messages[1].to, "term:old");
}

#[test]
fn shared_answers_reach_each_card_but_their_descendants_do_not() {
    let (_d, s) = fixture();
    s.comment("B-1", "First", vec![], 1).unwrap();
    s.comment("B-2", "Second", vec![], 2).unwrap();
    s.write(|w| {
        let answer = w.add(Message {
            at_ms: 3,
            from: "term:old".into(),
            kind: "question".into(),
            reply_to: Some("M-1".into()),
            ..Default::default()
        })?;
        w.push(Record::Joined {
            id: answer,
            reply_to: "M-2".into(),
            card: None,
        })
    })
    .unwrap();
    s.reply("M-3", "Yes", vec![], 4).unwrap();
    let v = s.read().unwrap();
    for (card, root) in [("B-1", "M-1"), ("B-2", "M-2")] {
        assert_eq!(
            v.card_thread(card)
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            [root, "M-3"]
        );
    }
}

#[test]
fn incomplete_polls_keep_the_saved_terminal_and_do_not_rewrite_holds() {
    let (_d, s) = fixture();
    let mut f = fleet(&s, "old", AgentIdentity::Claude);
    assigned(&s, "in_progress");
    s.comment("B-1", "One", vec![], 3).unwrap();
    f.busy_input.insert("old".into());
    held(&s, &f, Stage::Draft, 4);
    let len = fs::metadata(&s.log.path).unwrap().len();
    for at in 5..10 {
        f.complete = at % 2 == 0;
        held(&s, &f, Stage::Draft, at);
    }
    assert_eq!(fs::metadata(&s.log.path).unwrap().len(), len);
    f.busy_input.clear();
    assert_eq!(send(&s, &f, 10).target.handle, "old");
}

#[test]
fn an_incomplete_poll_cannot_revoke_send_anyway() {
    let (_d, s) = fixture();
    let now = crate::control::server::now_ms();
    rollout(&s, "one", now);
    let mut f = codex_fleet(&s, &["old", "new"], now - 1000, now);
    f.complete = true;
    assigned(&s, "in_progress");
    s.comment("B-1", "Approved", vec![], now).unwrap();
    held(&s, &f, Stage::Unverified, now);
    s.approve("M-1", now, |_| Ok(f.terminals[0].clone()))
        .unwrap();
    let len = fs::metadata(&s.log.path).unwrap().len();
    f.complete = false;
    assert!(planned(&s, &f, now + 1).delivery.approved().is_some());
    let saved = f.terminals.remove(0);
    assert!(s.poll(&f, now + 2).unwrap().is_empty());
    f.terminals.push(saved);
    f.complete = true;
    assert!(planned(&s, &f, now + 3).delivery.approved().is_some());
    assert_eq!(fs::metadata(&s.log.path).unwrap().len(), len);
}

#[test]
fn a_namesake_cannot_report_on_a_live_owners_card() {
    let (_d, s) = fixture();
    let mut f = both(&s);
    let twin = |h| Owner {
        name: "Twin".into(),
        ..owner(h)
    };
    f.owners = vec![twin("old"), twin("new")];
    let mut b = Board::default();
    let mine = add(&mut b, "in_progress");
    b.assign(mine, Some(twin("new")), Actor::User, 2).unwrap();
    let other = add(&mut b, "in_progress");
    b.assign(other, Some(twin("old")), Actor::User, 3).unwrap();
    save(&s, &b);
    s.comment("B-2", "Hello", vec![], 4).unwrap();
    assert_eq!(send(&s, &f, 5).target.handle, "old");
    report(&s, "new", "Twin", 6);
    assert_eq!(s.read().unwrap().messages[1].card.as_deref(), Some("B-1"));
    b.assign(mine, None, Actor::User, 7).unwrap();
    save(&s, &b);
    report(&s, "new", "Twin", 8);
    assert_eq!(s.read().unwrap().messages[2].card, None);
    f.terminals.remove(0);
    f.owners.remove(0);
    s.poll(&f, 9).unwrap();
    report(&s, "new", "Twin", 10);
    assert_eq!(s.read().unwrap().messages[3].card.as_deref(), Some("B-2"));
}

#[test]
fn switching_cards_shows_the_direct_answer_but_not_the_next_conversation() {
    for (linked_report, reassigned) in [(false, false), (true, false), (true, true)] {
        let (_d, s) = fixture();
        let mut b = assigned(&s, "in_progress");
        let id = add(&mut b, "in_progress");
        b.assign(id, Some(owner("old")), Actor::User, 3).unwrap();
        save(&s, &b);
        let f = fleet(&s, "old", AgentIdentity::Claude);
        s.comment("B-1", "Close this one and continue B-2", vec![], 4)
            .unwrap();
        let e = send(&s, &f, 5);
        if reassigned {
            b.assign(CardId(1), Some(owner("other")), Actor::User, 6)
                .unwrap();
        } else {
            b.move_card(CardId(1), "done", None, Actor::User, 6)
                .unwrap();
        }
        save(&s, &b);
        if linked_report {
            report(&s, "old", "Owner old", 8);
        }
        append(
            &s,
            &[
                json!({"type":"user","timestamp":7,"message":{"content":e.line()}}),
                json!({"type":"assistant","timestamp":9,"message":{"id":"a","stop_reason":"end_turn","content":[{"type":"text","text":"Ship it?"}]}}),
                json!({"type":"system","timestamp":10}),
            ],
        );
        s.poll(&f, 11).unwrap();
        let answer = s.reply("M-2", "Yes", vec![], 12).unwrap();
        assert_eq!(answer.card.as_deref(), Some("B-2"));
        let e = send(&s, &f, 13);
        append(
            &s,
            &[
                json!({"type":"user","timestamp":14,"message":{"content":e.line()}}),
                json!({"type":"assistant","timestamp":15,"message":{"id":"b","stop_reason":"end_turn","content":[{"type":"text","text":"Next step?"}]}}),
                json!({"type":"system","timestamp":16}),
            ],
        );
        s.poll(&f, 17).unwrap();
        let v = s.read().unwrap();
        assert_eq!(v.card_thread("B-1").len(), 2);
        assert_eq!(v.card_thread("B-2").len(), 3);
        assert_eq!(v.card_thread("B-2")[2].text, "Next step?");
    }
}

#[test]
fn an_early_chat_reply_follows_the_question_when_its_turn_is_linked() {
    let (_d, s) = fixture();
    let mut b = assigned(&s, "in_progress");
    let id = add(&mut b, "in_review");
    b.assign(id, Some(owner("old")), Actor::User, 3).unwrap();
    save(&s, &b);
    let f = fleet(&s, "old", AgentIdentity::Claude);
    s.comment("B-1", "Check", vec![], 4).unwrap();
    let e = send(&s, &f, 5);
    report(&s, "old", "Owner old", 7);
    s.chat("old", "Yes", 10, None).unwrap();
    assert_eq!(s.read().unwrap().card_thread("B-2").len(), 2);
    append(
        &s,
        &[
            json!({"type":"user","timestamp":6,"message":{"content":e.line()}}),
            json!({"type":"assistant","timestamp":8,"message":{"id":"a","stop_reason":"end_turn","content":[{"type":"text","text":"Asked"}]}}),
            json!({"type":"system","timestamp":9}),
        ],
    );
    s.poll(&f, 11).unwrap();
    let v = Store::new(&s.dir).read().unwrap();
    assert_eq!(v.card_thread("B-1").len(), 3);
    assert!(v.card_thread("B-2").is_empty());
}

#[test]
fn ordinary_messages_and_replies_keep_closing_answers_off_the_dwarfs_card() {
    let (_d, s) = fixture();
    assigned(&s, "in_progress");
    let f = fleet(&s, "old", AgentIdentity::Claude);
    let turn = |at: i64, text: &str| {
        let e = send(&s, &f, at);
        append(
            &s,
            &[
                json!({"type":"user","timestamp":at+1,"message":{"content":e.line()}}),
                json!({"type":"assistant","timestamp":at+2,"message":{"id":format!("a{at}"),"stop_reason":"end_turn","content":[{"type":"text","text":text}]}}),
                json!({"type":"system","timestamp":at+3}),
            ],
        );
        s.poll(&f, at + 4).unwrap();
    };

    s.send("term:old", "Are you free?", vec![], 3).unwrap();
    turn(4, "Yes, how can I help?");
    let v = s.read().unwrap();
    assert_eq!(v.messages[1].text, "Yes, how can I help?");
    assert!(v.card_thread("B-1").is_empty());

    s.reply(&v.messages[1].id, "Check the logs", vec![], 9)
        .unwrap();
    turn(10, "All clear");
    let v = s.read().unwrap();
    assert_eq!(v.messages[3].text, "All clear");
    assert!(v.card_thread("B-1").is_empty());

    // A report during another ordinary turn still belongs to the card.
    s.send("term:old", "Any news?", vec![], 15).unwrap();
    report(&s, "old", "Owner old", 17);
    turn(16, "Asked");
    let v = s.read().unwrap();
    assert_eq!(v.card_thread("B-1"), [&v.messages[5]]);
    assert_eq!(v.messages[5].reply_to.as_deref(), Some("M-5"));
}

fn report_before_card_completion(comment: bool) {
    let (_d, s) = fixture();
    let mut b = assigned(&s, "in_progress");
    let last = add(&mut b, "in_progress");
    b.assign(last, Some(owner("old")), Actor::User, 3).unwrap();
    save(&s, &b);
    let f = fleet(&s, "old", AgentIdentity::Claude);
    let parent = if comment {
        s.comment("B-2", "Finish this card", vec![], 4)
    } else {
        s.send("term:old", "Finish your current card", vec![], 4)
    }
    .unwrap();
    let e = send(&s, &f, 5);
    let mut report = question("B-2 is finished", 7);
    report.kind = "done".into();
    s.mirror(&[Event::report(&report, Kind::Report, 7)])
        .unwrap();
    assert_eq!(s.read().unwrap().messages[1].card.as_deref(), Some("B-2"));

    b.move_card(last, "done", None, Actor::User, 8).unwrap();
    save(&s, &b);
    append(
        &s,
        &[
            json!({"type":"user","timestamp":6,"message":{"content":e.line()}}),
            json!({"type":"assistant","timestamp":9,"message":{"id":"a","stop_reason":"end_turn","content":[{"type":"text","text":"Done"}]}}),
            json!({"type":"system","timestamp":10}),
        ],
    );
    s.poll(&f, 11).unwrap();
    let v = Store::new(&s.dir).read().unwrap();
    assert!(v.answers(&v.messages[1], &parent.id));
    assert_eq!(v.messages[1].card.as_deref(), Some("B-2"));
    assert!(v.card_thread("B-1").is_empty());
}

#[test]
fn report_keeps_completed_card_after_ordinary_message() {
    report_before_card_completion(false);
}

#[test]
fn report_keeps_completed_card_after_comment_on_that_card() {
    report_before_card_completion(true);
}
