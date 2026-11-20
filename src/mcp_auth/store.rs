//! Keychain access through a bounded stdin command. Existing-item updates preserve their ACL.
use super::{Credentials, Error, Result, hex, random, remaining};
use std::{
    collections::HashMap,
    io::{Read, Write},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

pub trait TokenStore: Send + Sync {
    fn load(&self, account: &str, deadline: Instant) -> Result<Option<Credentials>>;
    fn save(&self, account: &str, value: &Credentials, deadline: Instant) -> Result<()>;
    fn writable(&self, account: &str, deadline: Instant) -> Result<()>;
    fn delete(&self, account: &str, deadline: Instant) -> Result<()>;
}

pub struct KeychainStore {
    service: String,
}
impl KeychainStore {
    pub fn new(service: &str) -> Result<Self> {
        #[cfg(test)]
        assert_ne!(
            service, "Stronghold MCP",
            "tests must never use production Keychain"
        );
        if service != "Stronghold MCP"
            && !(service.starts_with("Stronghold MCP Test ")
                && service.len() > 20
                && service[20..].bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Error::Identity);
        }
        Ok(Self {
            service: service.into(),
        })
    }
    fn read(&self, account: &str, deadline: Instant) -> Result<Option<Vec<u8>>> {
        let result = run(
            &[
                "find-generic-password",
                "-a",
                account,
                "-s",
                &self.service,
                "-w",
            ],
            None,
            deadline,
        )?;
        read_outcome(result)
    }
    fn put(&self, account: &str, bytes: &[u8], deadline: Instant) -> Result<()> {
        // The longer create form must fit before any subprocess starts.
        command(&self.service, account, bytes, false)?;
        let exists = self.read(account, deadline)?.is_some();
        let line = command(&self.service, account, bytes, exists)?;
        let (code, _) = run(&["-i"], Some(line.as_bytes()), deadline)?;
        if code != Some(0) {
            return Err(Error::Unavailable);
        }
        if self.read(account, deadline)?.as_deref() != Some(bytes) {
            return Err(Error::Unavailable);
        }
        Ok(())
    }
    fn remove(&self, account: &str, deadline: Instant) -> Result<()> {
        match run(
            &[
                "delete-generic-password",
                "-a",
                account,
                "-s",
                &self.service,
            ],
            None,
            deadline,
        )?
        .0
        {
            Some(0 | 44) => Ok(()),
            _ => Err(Error::Unavailable),
        }
    }
}
impl TokenStore for KeychainStore {
    fn load(&self, account: &str, deadline: Instant) -> Result<Option<Credentials>> {
        self.read(account, deadline)?
            .map(|b| serde_json::from_slice(&b).map_err(|_| Error::NeedsLogin))
            .transpose()
    }
    fn save(&self, account: &str, value: &Credentials, deadline: Instant) -> Result<()> {
        let bytes = serde_json::to_vec(value).map_err(|_| Error::Storage)?;
        self.put(account, &bytes, deadline)
    }
    fn writable(&self, account: &str, deadline: Instant) -> Result<()> {
        self.put(
            &format!("{account}|write-check"),
            random()?.as_bytes(),
            deadline,
        )
    }
    fn delete(&self, account: &str, deadline: Instant) -> Result<()> {
        self.remove(account, deadline)?;
        self.remove(&format!("{account}|write-check"), deadline)
    }
}
pub(super) fn command(service: &str, account: &str, bytes: &[u8], exists: bool) -> Result<String> {
    if !account
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'|' | b'_' | b'-'))
        || service
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\\'))
    {
        return Err(Error::Identity);
    }
    let flags = if exists {
        "-U "
    } else {
        "-T /usr/bin/security "
    };
    let line = format!(
        "add-generic-password {flags}-a {account} -s \"{service}\" -X {}\n",
        hex(bytes)
    );
    if line.len() >= 4096 {
        return Err(Error::Capacity);
    }
    Ok(line)
}
fn read_outcome(result: (Option<i32>, Vec<u8>)) -> Result<Option<Vec<u8>>> {
    let (code, mut bytes) = result;
    match code {
        Some(0) => {
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            Ok(Some(bytes))
        }
        Some(44) => Ok(None),
        _ => Err(Error::Unavailable),
    }
}
fn run(args: &[&str], input: Option<&[u8]>, deadline: Instant) -> Result<(Option<i32>, Vec<u8>)> {
    remaining(deadline).map_err(|_| Error::Unavailable)?;
    let mut child = Command::new("/usr/bin/security")
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Error::Unavailable)?;
    let stdout = child.stdout.take().ok_or(Error::Unavailable)?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(65537).read_to_end(&mut bytes).map(|_| bytes)
    });
    let write_ok = match (child.stdin.take(), input) {
        (Some(mut stdin), Some(bytes)) => stdin.write_all(bytes).is_ok(),
        _ => true,
    };
    let result = loop {
        if !write_ok || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break Err(Error::Unavailable);
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status.code()),
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(Error::Unavailable);
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| Error::Unavailable)?
        .map_err(|_| Error::Unavailable)?;
    if bytes.len() > 65536 {
        return Err(Error::Unavailable);
    }
    Ok((result?, bytes))
}

/// Explicitly injected test/demo store; it never opens Keychain or a production directory.
#[derive(Default)]
pub struct MemoryStore {
    values: Mutex<HashMap<String, Credentials>>,
}
impl TokenStore for MemoryStore {
    fn load(&self, account: &str, _: Instant) -> Result<Option<Credentials>> {
        Ok(self
            .values
            .lock()
            .map_err(|_| Error::Storage)?
            .get(account)
            .cloned())
    }
    fn save(&self, account: &str, value: &Credentials, _: Instant) -> Result<()> {
        self.values
            .lock()
            .map_err(|_| Error::Storage)?
            .insert(account.into(), value.clone());
        Ok(())
    }
    fn writable(&self, _: &str, _: Instant) -> Result<()> {
        Ok(())
    }
    fn delete(&self, account: &str, _: Instant) -> Result<()> {
        self.values
            .lock()
            .map_err(|_| Error::Storage)?
            .remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_reads_never_mean_missing() {
        for code in [Some(152), Some(36), Some(1), None] {
            assert_eq!(read_outcome((code, Vec::new())), Err(Error::Unavailable));
        }
        assert_eq!(read_outcome((Some(44), Vec::new())), Ok(None));
        assert_eq!(
            read_outcome((Some(0), b"dummy\n".to_vec())),
            Ok(Some(b"dummy".to_vec()))
        );
        assert_eq!(
            run(&[], None, Instant::now() - Duration::from_secs(1)),
            Err(Error::Unavailable)
        );
    }
    #[test]
    fn bounded_command_preserves_existing_acl_and_rejects_injection() {
        let service = "Stronghold MCP Test abcd";
        assert!(
            command(service, "a|123", b"secret", false)
                .unwrap()
                .contains("-T /usr/bin/security")
        );
        let update = command(service, "a|123", b"secret", true).unwrap();
        assert!(update.contains("-U ") && !update.contains("-T "));
        assert!(!update.contains("secret"));
        assert_eq!(
            command(service, "bad\nname", b"x", true),
            Err(Error::Identity)
        );
        assert_eq!(
            command(service, "a", &[b'x'; 2048], true),
            Err(Error::Capacity)
        );
    }
    #[test]
    fn google_sized_credentials_fit_and_headroom_is_pinned() {
        let mut value = Credentials {
            client_id: format!("{}.apps.googleusercontent.com", "1".repeat(45)),
            access_token: format!("ya29.{}", "a".repeat(251)),
            refresh_token: Some(format!("1//{}", "r".repeat(100))),
            client_secret: Some(format!("GOCSPX-{}", "s".repeat(28))),
            expires_at: 1_800_000_000,
            lifetime: Some(3599),
            issuer: "https://accounts.google.com".into(),
            url_hash: "0123456789abcdef".into(),
        };
        let line = |v: &Credentials| {
            command(
                "Stronghold MCP",
                "gmail|0123456789abcdef",
                &serde_json::to_vec(v).unwrap(),
                false,
            )
        };
        assert!(line(&value).unwrap().len() < 2048);
        while line(&value).is_ok() {
            value.access_token.push('a');
        }
        let largest = value.access_token.len() - 1;
        assert!(largest >= 1400, "{largest}");
        assert_eq!(line(&value), Err(Error::Capacity));
    }
    #[test]
    #[should_panic(expected = "tests must never use production Keychain")]
    fn production_service_is_unreachable_in_tests() {
        let _ = KeychainStore::new("Stronghold MCP");
    }
}

#[cfg(test)]
mod manual {
    use super::*;
    #[test]
    #[ignore = "manual two-stage throwaway Keychain proof across a rebuild"]
    fn keychain_persist_across_rebuild() {
        let service =
            std::env::var("STRONGHOLD_MCP_TEST_SERVICE").expect("throwaway service required");
        assert!(service.starts_with("Stronghold MCP Test "));
        let store = KeychainStore::new(&service).unwrap();
        let account = "rebuild-proof";
        let deadline = Instant::now() + Duration::from_secs(3);
        if std::env::var("STRONGHOLD_MCP_TEST_STAGE").as_deref() == Ok("create") {
            assert!(store.read(account, deadline).unwrap().is_none());
            store.put(account, b"dummy-persisted", deadline).unwrap();
            println!("created throwaway service {service}; retains dummy item for rebuild proof");
        } else {
            let result = store.read(account, deadline);
            let cleanup = store.remove(account, Instant::now() + Duration::from_secs(3));
            assert_eq!(
                result.unwrap().as_deref(),
                Some(b"dummy-persisted".as_slice())
            );
            cleanup.unwrap();
            println!("read after rebuild matched; exact dummy item deleted; service {service}");
        }
    }

    #[test]
    #[ignore = "manual throwaway Keychain proof; requires an unlocked desktop"]
    fn keychain_create_update_and_readback() {
        let mut random_bytes = [0; 8];
        getrandom::fill(&mut random_bytes).unwrap();
        let service = format!("Stronghold MCP Test {}", hex(&random_bytes));
        let store = KeychainStore::new(&service).unwrap();
        let account = "dummy|0123456789abcdef";
        struct Cleanup<'a>(&'a KeychainStore, &'a str);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                assert!(
                    self.0
                        .delete(self.1, Instant::now() + Duration::from_secs(3))
                        .is_ok(),
                    "dummy cleanup failed"
                );
            }
        }
        let _cleanup = Cleanup(&store, account);
        println!("throwaway service: {service}; argv: /usr/bin/security -i");
        let mut value = Credentials {
            client_id: "dummy".into(),
            access_token: "dummy-access".into(),
            refresh_token: Some("dummy-refresh".into()),
            client_secret: None,
            expires_at: 1,
            lifetime: Some(1),
            issuer: "https://example.invalid/".into(),
            url_hash: "0123456789abcdef".into(),
        };
        store
            .save(account, &value, Instant::now() + Duration::from_secs(3))
            .unwrap();
        println!("create: -T /usr/bin/security, no -U; readback matched");
        for _ in 0..2 {
            store
                .writable(account, Instant::now() + Duration::from_secs(3))
                .unwrap();
        }
        value.access_token = "dummy-quoted-\"-\\-\n".into();
        store
            .save(account, &value, Instant::now() + Duration::from_secs(3))
            .unwrap();
        assert_eq!(
            store
                .load(account, Instant::now() + Duration::from_secs(3))
                .unwrap()
                .unwrap()
                .access_token,
            value.access_token
        );
        value.access_token = "a".repeat(1000);
        loop {
            let bytes = serde_json::to_vec(&value).unwrap();
            if command(&service, account, &bytes, false).unwrap().len() >= 4080 {
                break;
            }
            value.access_token.push('a');
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        store
            .save(account, &value, Instant::now() + Duration::from_secs(3))
            .unwrap();
        println!(
            "update: -U, no -T; full create-shaped command {} bytes; readback matched",
            command(&service, account, &bytes, false).unwrap().len()
        );
        let original = value.access_token.clone();
        value.access_token.push_str(&"a".repeat(100));
        assert_eq!(
            store.save(account, &value, Instant::now() + Duration::from_secs(3)),
            Err(Error::Capacity)
        );
        assert_eq!(
            store
                .load(account, Instant::now() + Duration::from_secs(3))
                .unwrap()
                .unwrap()
                .access_token,
            original
        );
        println!("oversize rejected without mutation; cleanup runs on return");
    }
}
