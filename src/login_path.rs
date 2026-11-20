//! A PATH-only login-shell snapshot for direct children of the desktop app.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);
const CLEANUP_TIMEOUT: Duration = Duration::from_millis(200);
const MAX_OUTPUT: usize = 64 * 1024;
const BEGIN: &[u8] = b"\0STRONGHOLD_PATH_BEGIN\0";
const END: &[u8] = b"\0STRONGHOLD_PATH_END\0";
const PRINT_PATH: &str =
    r#"printf '\000STRONGHOLD_PATH_BEGIN\000%s\000STRONGHOLD_PATH_END\000' "$PATH""#;

/// Warms the snapshot without making the UI wait for shell startup.
pub fn init() {
    std::thread::spawn(path);
}

/// Cached child PATH. First access may wait up to five seconds; call from a worker or CLI.
pub fn path() -> &'static OsStr {
    static PATH: OnceLock<OsString> = OnceLock::new();
    PATH.get_or_init(|| {
        // Unit tests must not source the user's startup files.
        #[cfg(test)]
        {
            OsString::from("/usr/bin:/bin:/usr/sbin:/sbin")
        }

        #[cfg(not(test))]
        {
            let current =
                std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let shell = std::env::var_os("SHELL")
                .filter(|s| Path::new(s).is_absolute())
                .unwrap_or_else(|| "/bin/zsh".into());
            resolve(
                &mut shell_command(&shell),
                &current,
                home.as_deref(),
                TIMEOUT,
            )
        }
    })
}

fn shell_command(shell: &OsStr) -> Command {
    let mut command = Command::new(shell);
    // nvm is initialized in .zshrc, which a non-interactive login shell skips.
    command.args(["-l", "-i", "-c", PRINT_PATH]);
    command
}

fn resolve(
    command: &mut Command,
    current: &OsStr,
    home: Option<&Path>,
    timeout: Duration,
) -> OsString {
    capture(command, timeout).unwrap_or_else(|| fallback(current, home))
}

struct Probe(Child);

impl Drop for Probe {
    fn drop(&mut self) {
        // A concurrent fork can miss one group signal. Keep the leader unreaped while
        // retrying, so the group id cannot be reused for an unrelated process.
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        while unsafe { libc::killpg(self.0.id() as i32, libc::SIGKILL) } == 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(5)));
        }
        let _ = self.0.wait();
    }
}

fn capture(command: &mut Command, timeout: Duration) -> Option<OsString> {
    let deadline = Instant::now() + timeout.saturating_sub(CLEANUP_TIMEOUT);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // A new process group alone still allows an interactive shell to open our /dev/tty.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = Probe(command.spawn().ok()?);
    let mut stdout = child.0.stdout.take()?;
    let fd = stdout.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return None;
    }
    let mut output = Vec::new();
    let mut buf = [0; 4096];
    while Instant::now() < deadline {
        match stdout.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => {
                if output.len() + n > MAX_OUTPUT {
                    return None;
                }
                output.extend_from_slice(&buf[..n]);
                if let Some(path) = parse(&output) {
                    return Some(path);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    None
}

fn parse(output: &[u8]) -> Option<OsString> {
    let start = output.windows(BEGIN.len()).position(|w| w == BEGIN)? + BEGIN.len();
    let rest = &output[start..];
    let end = rest.windows(END.len()).position(|w| w == END)?;
    let path = normalize(std::env::split_paths(OsStr::from_bytes(&rest[..end])));
    (!path.is_empty()).then_some(path)
}

fn normalize(dirs: impl IntoIterator<Item = PathBuf>) -> OsString {
    let mut kept = Vec::new();
    for dir in dirs {
        if dir.is_absolute()
            && dir.is_dir()
            && !kept.contains(&dir)
            && std::env::join_paths([&dir]).is_ok()
        {
            kept.push(dir);
        }
    }
    std::env::join_paths(kept).unwrap_or_default()
}

fn fallback(current: &OsStr, home: Option<&Path>) -> OsString {
    let mut dirs: Vec<_> = std::env::split_paths(current).collect();
    dirs.extend([PathBuf::from("/opt/homebrew/bin"), "/usr/local/bin".into()]);
    if let Some(home) = home {
        dirs.extend([home.join(".local/bin"), home.join(".cargo/bin")]);
        let newest = std::fs::read_dir(home.join(".nvm/versions/node"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let mut parts = name.to_str()?.strip_prefix('v')?.split('.');
                let version = (
                    parts.next()?.parse::<u64>().ok()?,
                    parts.next()?.parse::<u64>().ok()?,
                    parts.next()?.parse::<u64>().ok()?,
                );
                let bin = entry.path().join("bin");
                (parts.next().is_none() && bin.is_dir()).then_some((version, bin))
            })
            .max_by_key(|(version, _)| *version);
        if let Some((_, bin)) = newest {
            dirs.push(bin);
        }
    }
    normalize(dirs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn frame(path: &OsStr) -> Vec<u8> {
        [BEGIN, path.as_bytes(), END].concat()
    }

    fn script(text: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.env_clear().args(["-c", text]);
        command
    }

    fn assert_group_gone(pid: i32) {
        // Reparented descendants can remain visible briefly after SIGKILL and leader reaping.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if unsafe { libc::killpg(pid, 0) } == -1
                && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "process group {pid} did not disappear"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn markers_ignore_noise_and_keep_only_absolute_existing_unique_dirs() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a with spaces");
        let b = temp.path().join("b");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let input = std::env::join_paths([
            a.as_path(),
            Path::new(""),
            Path::new("relative"),
            &a,
            &temp.path().join("missing"),
            &b,
        ])
        .unwrap();
        let output = [
            b"startup noise\n".as_slice(),
            &frame(&input),
            b"\nlogout noise",
        ]
        .concat();
        assert_eq!(
            parse(&output),
            Some(std::env::join_paths([&a, &b]).unwrap())
        );
        assert_eq!(parse(b"/usr/bin"), None);
        assert_eq!(parse(&[BEGIN, b"/usr/bin"].concat()), None);
        assert_eq!(parse(&frame(OsStr::new("relative::"))), None);
    }

    #[test]
    fn fallback_preserves_current_order_and_selects_newest_installed_node() {
        let home = tempfile::tempdir().unwrap();
        let current = home.path().join("current");
        for dir in [
            "current",
            ".local/bin",
            ".cargo/bin",
            ".nvm/versions/node/v9.9.9/bin",
            ".nvm/versions/node/v22.9.0/bin",
            ".nvm/versions/node/v22.10.0/bin",
            ".nvm/versions/node/v100.0.0",
            ".nvm/versions/node/not-a-version/bin",
        ] {
            std::fs::create_dir_all(home.path().join(dir)).unwrap();
        }
        let value = fallback(
            &std::env::join_paths([&current, &current]).unwrap(),
            Some(home.path()),
        );
        let dirs: Vec<_> = std::env::split_paths(&value).collect();
        assert_eq!(dirs.first(), Some(&current));
        assert_eq!(dirs.iter().filter(|p| **p == current).count(), 1);
        assert!(dirs.contains(&home.path().join(".local/bin")));
        assert!(dirs.contains(&home.path().join(".cargo/bin")));
        assert_eq!(
            dirs.last(),
            Some(&home.path().join(".nvm/versions/node/v22.10.0/bin"))
        );
        assert!(!dirs.contains(&home.path().join(".nvm/versions/node/v9.9.9/bin")));
    }

    #[test]
    fn failed_and_empty_probes_fall_back() {
        let home = tempfile::tempdir().unwrap();
        let current = home.path().as_os_str();
        for mut command in [
            Command::new(home.path().join("missing-shell")),
            script("exit 1"),
            script("printf noise"),
        ] {
            assert_eq!(
                resolve(&mut command, current, Some(home.path()), TIMEOUT),
                fallback(current, Some(home.path()))
            );
        }
    }

    #[test]
    fn capture_imports_only_path_and_fixes_env_shebang_lookup() {
        let temp = tempfile::tempdir().unwrap();
        for (name, text) in [
            ("fake-npx", "#!/usr/bin/env fake-node\n"),
            (
                "fake-node",
                "#!/bin/sh\n[ -z \"$SHELL_ONLY_SECRET\" ] && printf connected",
            ),
        ] {
            let p = temp.path().join(name);
            std::fs::write(&p, text).unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut command = script(&format!(
            "export SHELL_ONLY_SECRET=test-only; PATH=\"$BIN\"; {PRINT_PATH}"
        ));
        command.env("BIN", temp.path());
        let captured = capture(&mut command, TIMEOUT).unwrap();
        let control = Command::new(temp.path().join("fake-npx"))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        assert!(!control.status.success());
        let fixed = Command::new("fake-npx")
            .env_clear()
            .env("PATH", captured)
            .output()
            .unwrap();
        assert!(fixed.status.success());
        assert_eq!(fixed.stdout, b"connected");
    }

    #[test]
    fn timeout_kills_descendants_holding_stdout_and_success_also_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let pid_file = temp.path().join("pid");
        let mut command = script("echo $$ > \"$PID_FILE\"; /bin/sleep 30 & exit 0");
        command.env("PID_FILE", &pid_file);
        let start = Instant::now();
        assert_eq!(capture(&mut command, Duration::from_secs(1)), None);
        assert!(start.elapsed() < Duration::from_secs(2));
        let pid: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_group_gone(pid);

        let mut command = script(&format!(
            "echo $$ > \"$PID_FILE\"; {PRINT_PATH}; /bin/sleep 30"
        ));
        command.env("PID_FILE", &pid_file).env("PATH", temp.path());
        assert_eq!(
            capture(&mut command, TIMEOUT),
            Some(temp.path().as_os_str().to_owned())
        );
        let pid: i32 = std::fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_group_gone(pid);
    }

    #[test]
    fn probe_has_its_own_session_and_process_group() {
        let temp = tempfile::tempdir().unwrap();
        let pid_file = temp.path().join("pid");
        let mut command = script("echo $$ > \"$PID_FILE\"; /bin/sleep 30");
        command.env("PID_FILE", &pid_file);
        let worker = std::thread::spawn(move || capture(&mut command, Duration::from_secs(1)));
        let deadline = Instant::now() + Duration::from_secs(2);
        let pid: i32 = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse()
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "fake shell did not start");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(unsafe { libc::getsid(pid) }, pid);
        assert_eq!(unsafe { libc::getpgid(pid) }, pid);
        assert_eq!(worker.join().unwrap(), None);
        assert_group_gone(pid);
    }

    #[test]
    fn output_flood_is_bounded() {
        let start = Instant::now();
        assert_eq!(capture(&mut script("/usr/bin/yes noise"), TIMEOUT), None);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn shell_invocation_is_an_interactive_login_and_prints_only_path() {
        let command = shell_command(OsStr::new("/bin/zsh"));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["-l", "-i", "-c", PRINT_PATH]);
    }
}
