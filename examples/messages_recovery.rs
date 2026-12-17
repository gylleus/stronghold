//! Headless release-profile proof: `cargo run --release --example messages_recovery`.
#[path = "../src/app/messages/recovery.rs"]
mod recovery;

fn main() {
    use std::time::{Duration, Instant};
    const { assert!(cfg!(panic = "unwind"), "Reader recovery requires unwinding") };
    let mut backoff = recovery::Recovery::default();
    let mut now = Instant::now();
    for (attempt, seconds) in [1, 2, 5, 30, 30].into_iter().enumerate() {
        std::thread::spawn(|| recovery::watch(|| panic!("synthetic reader failure")))
            .join()
            .expect("reader panic escaped supervision");
        assert_eq!(backoff.stopped(now), attempt == 0);
        assert_eq!(backoff.wait(now), Some(Duration::from_secs(seconds)));
        assert!(!backoff.restart_due(now));
        now += Duration::from_secs(seconds);
        assert!(backoff.restart_due(now));
    }
    backoff.read_error();
    backoff.working(now);
    now += Duration::from_secs(60);
    assert!(backoff.stopped(now));
    assert_eq!(backoff.wait(now), Some(Duration::from_secs(1)));
    println!(
        "Reader panics recovered; retries wait 1/2/5/30 seconds; a healthy minute resets recovery."
    );
}
