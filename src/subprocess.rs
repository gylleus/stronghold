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
