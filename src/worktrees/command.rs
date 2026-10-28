//! Bounded cleanup subprocesses. Drain stdout/stderr while feeding stdin: git's batch
//! protocol can otherwise deadlock when both pipes fill. Kill the process group on timeout
//! so a pack-objects/helper child cannot keep running after its caller skips the worktree.
use std::cell::Cell;
use std::io;
use std::process::{Command, ExitStatus, Output};
use std::time::{Duration, Instant};

pub(super) const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(180);
const ENTRY_TIMEOUT: Duration = Duration::from_secs(10 * 60);

thread_local! { static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) }; }

pub(super) struct Budget(Option<Instant>);
impl Budget {
    pub fn start() -> Self {
        Self(DEADLINE.replace(Some(Instant::now() + ENTRY_TIMEOUT)))
    }
}
impl Drop for Budget {
    fn drop(&mut self) {
        DEADLINE.set(self.0);
    }
}
pub(super) fn check_budget() -> Result<(), String> {
    remaining(QUERY_TIMEOUT)
        .map(|_| ())
        .map_err(|e| e.to_string())
}
fn remaining(timeout: Duration) -> io::Result<Duration> {
    DEADLINE.with(|deadline| match deadline.get() {
        Some(end) => end
            .checked_duration_since(Instant::now())
            .map(|left| left.min(timeout))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "worktree exceeded 10 minute cleanup budget; kept",
                )
            }),
        None => Ok(timeout),
    })
}

pub(super) trait BoundedCommand {
    fn bounded_output(&mut self, timeout: Duration) -> io::Result<Output>;
    fn bounded_status(&mut self, timeout: Duration) -> io::Result<ExitStatus>;
}
impl BoundedCommand for Command {
    fn bounded_output(&mut self, timeout: Duration) -> io::Result<Output> {
        output(self, &[], timeout)
    }
    fn bounded_status(&mut self, timeout: Duration) -> io::Result<ExitStatus> {
        self.bounded_output(timeout).map(|out| out.status)
    }
}

pub(super) fn output(command: &mut Command, input: &[u8], timeout: Duration) -> io::Result<Output> {
    crate::subprocess::output(
        command.env("GIT_TERMINAL_PROMPT", "0"),
        input,
        remaining(timeout)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_bidirectional_input_does_not_deadlock() {
        let data = vec![b'x'; 1024 * 1024];
        let result = output(&mut Command::new("cat"), &data, Duration::from_secs(3)).unwrap();
        assert_eq!(result.stdout, data);
    }

    #[test]
    fn timeout_kills_helpers_and_returns_before_their_pipes_close() {
        let start = Instant::now();
        let error = Command::new("sh")
            .args(["-c", "sleep 30 & wait"])
            .bounded_output(Duration::from_millis(100))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(
            Command::new("true")
                .bounded_output(Duration::from_secs(1))
                .unwrap()
                .status
                .success()
        );
    }

    #[test]
    fn exited_parent_with_helper_holding_pipes_still_times_out() {
        let error = Command::new("sh")
            .args(["-c", "sleep 30 & exit 0"])
            .bounded_output(Duration::from_millis(100))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}
