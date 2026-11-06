//! Subprocess deadlines include input, output and inherited pipe handles, not just the leader.
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

struct ChildGuard {
    child: Child,
    armed: bool,
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        // The child was spawned in its own process group. Kill descendants even if the
        // leader exited already, including helpers still holding inherited pipe handles.
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.wait();
    }
}

pub(crate) fn output(command: &mut Command, input: &[u8], timeout: Duration) -> io::Result<Output> {
    let label = format!("{:?}", command);
    let mut child = ChildGuard {
        armed: true,
        child: command
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    };
    let deadline = Instant::now() + timeout;
    let (tx, rx) = mpsc::channel();
    for (index, mut pipe) in [
        Box::new(child.child.stdout.take().unwrap()) as Box<dyn Read + Send>,
        Box::new(child.child.stderr.take().unwrap()) as Box<dyn Read + Send>,
    ]
    .into_iter()
    .enumerate()
    {
        let tx = tx.clone();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = pipe.read_to_end(&mut bytes).map(|_| bytes);
            let _ = tx.send((index, result));
        });
    }
    let mut stdin = child.child.stdin.take().unwrap();
    let input = input.to_vec();
    thread::spawn(move || {
        let result = stdin.write_all(&input).map(|_| Vec::new());
        drop(stdin);
        let _ = tx.send((2, result));
    });
    let mut streams = [None, None, None];
    loop {
        while let Ok((index, bytes)) = rx.try_recv() {
            streams[index] = Some(bytes);
        }
        if let Some(status) = child.child.try_wait()?
            && streams.iter().all(Option::is_some)
        {
            let [stdout, stderr, input] = streams;
            input.unwrap()?;
            child.armed = false;
            return Ok(Output {
                status,
                stdout: stdout.unwrap()?,
                stderr: stderr.unwrap()?,
            });
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{label} timed out after {:.1}s", timeout.as_secs_f64()),
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// How a [`run_logged`] child ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    Exited(std::process::ExitStatus),
    TimedOut,
    Cancelled,
    /// stdout passed the byte cap.
    Overflow,
}

/// Runs `command` in its own process group with `input` on stdin and stdout appended to `log`
/// (created 0600). Every way out SIGKILLs the whole group, so servers it started die with it.
pub(crate) fn run_logged(
    command: &mut Command,
    input: &[u8],
    log: &std::path::Path,
    max_bytes: u64,
    timeout: Duration,
    cancel: &std::sync::atomic::AtomicBool,
    pid: &std::sync::atomic::AtomicI32,
) -> io::Result<Ended> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(log)?;
    let mut child = command
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let id = child.id() as i32;
    pid.store(id, Ordering::SeqCst);
    let kill = || unsafe {
        libc::killpg(id, libc::SIGKILL);
    };
    let mut stdin = child.stdin.take().expect("piped stdin");
    let input = input.to_vec();
    thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let overflow = Arc::new(AtomicBool::new(false));
    let mut stdout = child.stdout.take().expect("piped stdout");
    let (done_tx, done_rx) = mpsc::channel();
    let full = overflow.clone();
    thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        let mut written = 0u64;
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    written += n as u64;
                    if written > max_bytes {
                        full.store(true, Ordering::SeqCst);
                        break;
                    }
                    if file.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = done_tx.send(());
    });
    let deadline = Instant::now() + timeout;
    let ended = loop {
        // WNOWAIT leaves the exited leader a zombie, so its group id can't be reused before
        // the kill below.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                id as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if rc == 0 && info.si_pid == id && !overflow.load(Ordering::SeqCst) {
            kill();
            pid.store(0, Ordering::SeqCst);
            break Ended::Exited(child.wait()?);
        }
        if rc != 0 {
            let error = io::Error::last_os_error();
            kill();
            pid.store(0, Ordering::SeqCst);
            let _ = child.wait();
            return Err(error);
        }
        let early = if cancel.load(Ordering::SeqCst) {
            Some(Ended::Cancelled)
        } else if overflow.load(Ordering::SeqCst) {
            Some(Ended::Overflow)
        } else if Instant::now() >= deadline {
            Some(Ended::TimedOut)
        } else {
            None
        };
        if let Some(ended) = early {
            kill();
            pid.store(0, Ordering::SeqCst);
            let _ = child.wait();
            break ended;
        }
        thread::sleep(Duration::from_millis(20));
    };
    // A descendant that left the group could hold stdout open; don't wait on it for long.
    let _ = done_rx.recv_timeout(Duration::from_secs(5));
    Ok(ended)
}

#[cfg(test)]
mod run_logged_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

    /// Runs `script` after `echo $$`, so the first output line is the group id.
    fn run(script: &str, timeout: Duration, cancel: bool) -> (Ended, String, i32) {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("out.jsonl");
        let pid = AtomicI32::new(0);
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &format!("echo $$; {script}")]);
        let ended = run_logged(
            &mut command,
            b"prompt",
            &log,
            1024,
            timeout,
            &AtomicBool::new(cancel),
            &pid,
        )
        .unwrap();
        assert_eq!(pid.load(Ordering::SeqCst), 0, "cleared before reaping");
        let out = std::fs::read_to_string(&log).unwrap();
        let (id, rest) = out.split_once('\n').unwrap_or((&out, ""));
        (ended, rest.to_owned(), id.trim().parse().unwrap_or(0))
    }

    fn group_alive(id: i32) -> bool {
        id > 0 && unsafe { libc::killpg(id, 0) == 0 }
    }

    #[test]
    fn output_is_logged_and_the_group_dies_even_on_success() {
        let (ended, out, id) = run("sleep 30 & cat; echo done", Duration::from_secs(10), false);
        assert!(
            matches!(ended, Ended::Exited(s) if s.success()),
            "{ended:?}"
        );
        assert_eq!(out, "promptdone\n");
        assert!(
            id > 0 && !group_alive(id),
            "the backgrounded sleep was killed"
        );
    }

    #[test]
    fn timeouts_cancels_and_floods_kill_the_group() {
        let (ended, _, id) = run("sleep 30 & sleep 30", Duration::from_millis(300), false);
        assert_eq!(ended, Ended::TimedOut);
        assert!(id > 0 && !group_alive(id));
        let (ended, _, _) = run("sleep 30", Duration::from_secs(10), true);
        assert_eq!(ended, Ended::Cancelled);
        let (ended, out, _) = run("yes", Duration::from_secs(10), false);
        assert_eq!(ended, Ended::Overflow);
        assert!(out.len() <= 1024);
    }
}
