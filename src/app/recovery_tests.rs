use super::*;
use crate::ui::recovery::fixture;

#[test]
fn recovery_launcher_preserves_the_guard_and_budget_through_the_app_queue() {
    let (handler, commands) = AppCommands::channel(None);
    let spawn = recovery_spawn(Arc::new(handler));
    let launch = fixture::launch();
    let expected = launch.clone();
    let within = Duration::from_secs(290);
    let thread = std::thread::spawn(move || spawn(launch, within));
    let PendingCommand { command, reply } = commands.recv_timeout(Duration::from_secs(2)).unwrap();
    match command {
        ControlCommand::Raise(launch, budget) => {
            assert_eq!(*launch, expected);
            assert_eq!(budget, within);
        }
        other => panic!("unexpected command: {other:?}"),
    }
    reply.send(Ok(json!({ "handle": "term-raised" })));
    assert_eq!(thread.join().unwrap().unwrap()["handle"], "term-raised");
}
