use super::*;
use crate::{
    agent_reports::{Report, Store as Reports},
    history::{Event, Kind},
    review::mark::Origin,
};
use serde_json::json;
use std::io::Write as _;

fn question(text: &str, at: i64) -> Report {
    Report::new(
        &json!({"summary":text,"kind":"question"}),
        Origin {
            terminal_handle: Some("old".into()),
            ..Default::default()
        },
        at,
    )
    .unwrap()
}
fn fixture() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    (dir, store)
}
fn seed(s: &Store) {
    s.import(&[Event::report(
        &question("Round tax per order or per line?", 1),
        Kind::Report,
        1,
    )])
    .unwrap();
}
#[test]
fn replacing_a_question_does_not_settle_it_and_answering_one_leaves_the_other() {
    let (_d, s) = fixture();
    let path = s.dir.join(crate::agent_reports::FILE);
    let mut reports = Reports::open(&path).unwrap();
    reports.accept(question("First?", 1)).unwrap();
    let mut second = question("Second?", 2);
    second.from_ask = true;
    reports.accept(second).unwrap();
    assert_eq!(reports.reports.len(), 1);
    drop(reports);
    let view = s.read().unwrap();
    assert_eq!(view.messages.len(), 2);
    assert!(view.messages.iter().all(|m| view.is_open(m)));
    s.reply("M-1", "Yes", vec![], 3).unwrap();
    assert!(!Reports::open(&path).unwrap().reports[0].acknowledged);
    let view = s.read().unwrap();
    let t = view.threads("term:old");
    assert_eq!(t[0].state, State::WaitsOnDwarf);
    assert_eq!(t[1].state, State::WaitsOnKarl);
    s.settle("M-2", 4, true).unwrap();
    assert_eq!(
        s.read().unwrap().threads("term:old")[1].state,
        State::Settled
    );
}
#[test]
fn replay_handles_a_crash_torn_tail_and_future_data() {
    let (_d, s) = fixture();
    let r = question("Still here?", 1);
    let events = [
        Event::report(&r, Kind::Report, 1),
        Event::report(&r, Kind::Acknowledged, 3),
        Event::report(&question("Next?", 4), Kind::Report, 4),
    ];
    s.import(&events[..1]).unwrap();
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(&s.log.path)
        .unwrap();
    f.write_all(b"{\"type\":\"future\",\"id\":\"M-5\"}\n{\"type\":\"settled\"")
        .unwrap();
    let prefix = fs::read(&s.log.path).unwrap();
    s.import(&events).unwrap();
    let first = fs::read(&s.log.path).unwrap();
    assert!(first.starts_with(&prefix));
    s.import(&events).unwrap();
    assert_eq!(fs::read(&s.log.path).unwrap(), first);
    let v = s.read().unwrap();
    assert!(v.incomplete);
    assert_eq!(v.messages.len(), 2);
    assert_eq!(v.messages[1].id, "M-6");
    assert_eq!(v.threads("term:old")[0].state, State::Settled);
}
#[test]
fn attachment_names_are_safe_and_contents_immutable() {
    let (_d, s) = fixture();
    let p = s.attach_bytes(b"abc", "PNG").unwrap();
    assert!(p.is_absolute());
    assert!(p.ends_with("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad.png"));
    assert_eq!(s.attach(&p).unwrap(), p);
    assert!(s.attach_bytes(b"abc", "../x").is_err());
    let large = s.dir.join("large");
    fs::File::create(&large)
        .unwrap()
        .set_len(20 * 1024 * 1024 + 1)
        .unwrap();
    assert!(s.attach(&large).is_err());
    fs::remove_file(&p).unwrap();
    std::os::unix::fs::symlink(&large, &p).unwrap();
    assert!(s.attach_bytes(b"abc", "png").is_err());
    assert!(s.attach(&p).is_err());
    assert!(s.reply("M-1", "", vec![large], 1).is_err());
}
#[test]
fn rate_limit_survives_reload_resume_and_summon() {
    let (_d, s) = fixture();
    seed(&s);
    let status = |h: &str, text: &str, source: &str, updated_at_ms| {
        s.status(
            h,
            &crate::status_summary::Summary {
                text: text.into(),
                source: source.into(),
                updated_at_ms,
            },
        )
        .unwrap()
    };
    status("old", "A", "auto", 1);
    status("old", "B", "agent", 2);
    status("old", "B", "agent", 3);
    status("old", "C", "agent", 4);
    s.reconcile(&[("term:old".into(), Some("sid".into()))], 5)
        .unwrap();
    s.reconcile(&[("term:raised".into(), Some("sid".into()))], 6)
        .unwrap();
    status("raised", "D", "auto", 7);
    status("raised", "E", "auto", 3_600_001);
    let mut risen = crate::risen::fixture("new");
    risen.original_node_id = "term:raised".into();
    crate::risen::Risings::load(s.dir.join(crate::risen::FILE))
        .mark(risen)
        .unwrap();
    fs::remove_file(s.dir.join(crate::risen::FILE)).unwrap();
    s.reconcile(&[("term:new".into(), Some("new_sid".into()))], 8)
        .unwrap();
    let v = Store::new(&s.dir).read().unwrap();
    assert_eq!(v.latest("term:old"), "term:new");
    assert_eq!(v.session("term:new"), Some("new_sid"));
    assert_eq!(
        v.statuses_for("term:new")
            .map(|x| x.text.as_str())
            .collect::<Vec<_>>(),
        ["A", "B", "C", "E"]
    );
    assert_eq!(v.threads("term:new").len(), 1);
    assert!(v.current_terminal("term:old", &[]).is_none());
}
