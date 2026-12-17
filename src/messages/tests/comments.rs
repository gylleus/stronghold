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
    let f = codex_fleet(&s, &["old", "new"], now - 1000, now);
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
fn a_report_on_the_latest_card_also_answers_a_comment_on_the_first() {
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
    assert_eq!(v.card_thread("B-1")[1], v.card_thread("B-2")[0]);
    assert_eq!(v.deliveries["M-1"].stage, Stage::Answered);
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
