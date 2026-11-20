use super::*;
use crate::mcp_auth::static_tests::{Connected, connected};
use std::sync::atomic::Ordering;

fn client(c: &Connected) -> GmailClient {
    GmailClient::with_base(
        &c.service,
        &c.provider,
        &format!("{}/gmail/v1/", c.fake.url),
    )
}
fn targets(c: &Connected) -> Vec<String> {
    let state = c.fake.state.lock().unwrap();
    state
        .gmail_requests
        .iter()
        .map(|(t, _)| t.clone())
        .collect()
}

#[test]
fn client_refuses_paths_outside_users_me() {
    let c = connected();
    let mut gmail = client(&c);
    for path in [
        "users/other/profile",
        "users/me",
        "users/me/",
        "/users/me/profile",
        "users/me/../x",
        "users/me/x/..",
        "users/me/%2e%2e/x",
        "users/me/x?y=1",
        "users/me/x#y",
        "users/me\\x",
        "users/me//x",
        "users/me/./x",
        "users/me/x y",
        "users/me/x/",
        "https://example.com/users/me/x",
        "users/me/é",
    ] {
        assert_eq!(
            gmail.get(path, &[]),
            Err(ClientError::InvalidRequest),
            "{path}"
        );
    }
    for key in ["", "$x", "a.b", "a_b", "a&b"] {
        assert_eq!(
            gmail.get("users/me/profile", &[(key, "v")]),
            Err(ClientError::InvalidRequest),
            "{key}"
        );
    }
    assert!(targets(&c).is_empty());
    assert_eq!(gmail.status(), Status::Unchecked);
}

#[test]
fn client_encodes_query_values() {
    let c = connected();
    let mut gmail = client(&c);
    gmail
        .get("users/me/messages", &[("q", "in:inbox after:1 &x=#y")])
        .unwrap();
    let target = url::Url::parse(&format!("http://h{}", targets(&c)[0])).unwrap();
    assert_eq!(target.path(), "/gmail/v1/users/me/messages");
    let pairs: Vec<_> = target.query_pairs().into_owned().collect();
    assert_eq!(pairs, [("q".into(), "in:inbox after:1 &x=#y".into())]);
}

#[test]
fn client_source_has_only_get() {
    let source = include_str!("../gmail_client.rs");
    let marker = "#[cfg(test)]\nmod tests;";
    assert!(source.contains(marker));
    let code: String = source
        .split(marker)
        .next()
        .unwrap()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    assert!(code.len() > 2000);
    assert_eq!(code.matches("agent.get(").count(), 1);
    for verb in [
        "post(",
        "put(",
        "patch(",
        "delete(",
        "head(",
        "options(",
        ".run(",
        ".method(",
        "send_",
        "Request::",
        "Method::",
        "request(",
        "X-HTTP-Method-Override",
    ] {
        assert!(!code.contains(verb), "{verb}");
    }
}

#[test]
fn client_retries_401_once_after_refresh() {
    let c = connected();
    let mut gmail = client(&c);
    c.fake.state.lock().unwrap().gmail.push_back(401);
    let profile = gmail.get("users/me/profile", &[]).unwrap();
    assert_eq!(profile["emailAddress"], "someone@example.com");
    {
        let state = c.fake.state.lock().unwrap();
        assert_eq!(state.refreshes, 1);
        let bearers: Vec<_> = state
            .gmail_requests
            .iter()
            .map(|(_, a)| a.as_str())
            .collect();
        assert_eq!(bearers, ["Bearer access-0", "Bearer access-1"]);
    }
    c.fake.state.lock().unwrap().gmail.extend([401, 401]);
    assert_eq!(
        gmail.get("users/me/profile", &[]),
        Err(ClientError::Http(401))
    );
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 2);
    assert_eq!(targets(&c).len(), 4);
}

#[test]
fn client_maps_status_codes() {
    let c = connected();
    let mut gmail = client(&c);
    for code in [429, 404, 403, 500, 503] {
        c.fake.state.lock().unwrap().gmail.push_back(code);
        assert_eq!(
            gmail.get("users/me/history", &[("startHistoryId", "7")]),
            Err(ClientError::Http(code))
        );
    }
    assert_eq!(c.fake.state.lock().unwrap().refreshes, 0);
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let base = format!("http://127.0.0.1:{closed}/gmail/v1/");
    let mut offline = GmailClient::with_base(&c.service, &c.provider, &base);
    assert_eq!(
        offline.get("users/me/profile", &[]),
        Err(ClientError::Network)
    );
}

#[test]
fn client_without_login_or_keychain() {
    let c = connected();
    c.store.down.store(true, Ordering::SeqCst);
    let mut gmail = client(&c);
    assert_eq!(
        gmail.get("users/me/profile", &[]),
        Err(ClientError::Unavailable)
    );
    assert_eq!(gmail.status(), Status::Unavailable);
    let root = tempfile::tempdir().unwrap();
    let empty = Service::new(c.store.clone(), root.path().into());
    let base = format!("{}/gmail/v1/", c.fake.url);
    let mut gmail = GmailClient::with_base(&empty, &c.provider, &base);
    assert_eq!(
        gmail.get("users/me/profile", &[]),
        Err(ClientError::NeedsLogin)
    );
    assert_eq!(gmail.status(), Status::NotConnected);
    assert!(targets(&c).is_empty());
}

#[test]
fn client_status_tracks_login_and_address() {
    let c = connected();
    let mut gmail = client(&c);
    assert_eq!(gmail.status(), Status::Unchecked);
    gmail
        .get("users/me/messages/m1", &[("format", "full")])
        .unwrap();
    assert_eq!(gmail.status(), Status::Connected { address: None });
    gmail.get("users/me/profile", &[]).unwrap();
    let known = Status::Connected {
        address: Some("someone@example.com".into()),
    };
    assert_eq!(gmail.status(), known);
    gmail.get("users/me/threads/t1", &[]).unwrap();
    assert_eq!(gmail.status(), known);
    c.fake.state.lock().unwrap().gmail.push_back(503);
    assert!(gmail.get("users/me/profile", &[]).is_err());
    assert_eq!(gmail.status(), known);
    c.fake.state.lock().unwrap().refuse = true;
    c.reject();
    assert_eq!(
        gmail.get("users/me/profile", &[]),
        Err(ClientError::NeedsLogin)
    );
    assert_eq!(gmail.status(), Status::NeedsLogin);
    c.service.logout(&c.provider.identity).unwrap();
    assert_eq!(
        gmail.get("users/me/profile", &[]),
        Err(ClientError::NeedsLogin)
    );
    assert_eq!(gmail.status(), Status::NotConnected);
}

#[test]
fn status_debug_redacts_the_address() {
    let status = Status::Connected {
        address: Some("someone@example.com".into()),
    };
    assert_eq!(format!("{status:?}"), "Connected([redacted])");
}

#[test]
#[should_panic(expected = "tests must never reach Google")]
fn tests_cannot_reach_gmail() {
    let root = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(crate::mcp_auth::store::MemoryStore::default());
    GmailClient::new(Service::new(store, root.path().into()));
}
