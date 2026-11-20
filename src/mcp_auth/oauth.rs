//! Public-client PKCE flow with a one-shot loopback callback and bounded token requests.
use super::{Credentials, Error, Identity, Metadata, Result, discovery, now, random, valid_token};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};
use url::Url;

#[derive(Deserialize)]
struct Registration {
    client_id: String,
    client_secret: Option<String>,
    token_endpoint_auth_method: Option<String>,
    redirect_uris: Option<Vec<String>>,
}
#[derive(Deserialize)]
struct Token {
    access_token: String,
    token_type: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
}
fn token(
    identity: &Identity,
    metadata: &Metadata,
    client_id: String,
    client_secret: Option<String>,
    previous_refresh: Option<String>,
    response: Token,
) -> Result<Credentials> {
    if !response.token_type.eq_ignore_ascii_case("Bearer")
        || !valid_token(&response.access_token)
        || response.expires_in == Some(0)
    {
        return Err(Error::Response);
    }
    let expires_at = now()
        .checked_add(response.expires_in.unwrap_or(30))
        .ok_or(Error::Response)?;
    let credentials = Credentials {
        client_id,
        client_secret,
        access_token: response.access_token,
        refresh_token: response.refresh_token.or(previous_refresh),
        expires_at,
        lifetime: response.expires_in,
        issuer: metadata.issuer.clone(),
        url_hash: identity.hash.clone(),
    };
    if !credentials.valid_secrets() {
        return Err(Error::Response);
    }
    Ok(credentials)
}
fn exchange(endpoint: &str, params: Vec<(&str, String)>, timeout: Duration) -> Result<Token> {
    let mut response = discovery::agent(timeout)
        .post(endpoint)
        .send_form(params)
        .map_err(|_| Error::Network)?;
    let status = response.status().as_u16();
    if status == 400 || status == 401 {
        let body: serde_json::Value = discovery::json(&mut response)?;
        if matches!(
            body.get("error").and_then(|e| e.as_str()),
            Some("invalid_grant" | "invalid_client")
        ) {
            return Err(Error::Refused);
        }
        return Err(Error::Network);
    }
    if status != 200 {
        return Err(Error::Network);
    }
    discovery::json(&mut response)
}
pub(super) fn refresh(
    identity: &Identity,
    metadata: &Metadata,
    old: &Credentials,
    timeout: Duration,
) -> Result<Credentials> {
    let endpoint = identity.endpoint(&metadata.token_endpoint)?;
    let response = exchange(
        endpoint.as_str(),
        vec![
            ("grant_type", "refresh_token".into()),
            (
                "refresh_token",
                old.refresh_token.clone().ok_or(Error::NeedsLogin)?,
            ),
            ("client_id", old.client_id.clone()),
            ("resource", identity.url.to_string()),
        ],
        timeout,
    )?;
    token(
        identity,
        metadata,
        old.client_id.clone(),
        old.client_secret.clone(),
        old.refresh_token.clone(),
        response,
    )
}
pub(super) fn revoke(identity: &Identity, metadata: &Metadata, value: &Credentials) -> Result<()> {
    if let Some(endpoint) = &metadata.revocation_endpoint {
        let endpoint = identity.endpoint(endpoint)?;
        let refresh = value.refresh_token.as_ref();
        let response = discovery::agent(Duration::from_secs(3))
            .post(endpoint.as_str())
            .send_form([
                ("token", refresh.unwrap_or(&value.access_token).as_str()),
                (
                    "token_type_hint",
                    if refresh.is_some() {
                        "refresh_token"
                    } else {
                        "access_token"
                    },
                ),
                ("client_id", value.client_id.as_str()),
            ])
            .map_err(|_| Error::Network)?;
        if !response.status().is_success() {
            return Err(Error::Network);
        }
    }
    Ok(())
}
pub(super) fn login(
    identity: &Identity,
    opener: impl FnOnce(&Url) -> Result<()>,
    progress: impl Fn(&str),
) -> Result<(Metadata, Credentials)> {
    progress("Discovering authorization server…");
    let found = discovery::discover(identity)?;
    let listener =
        TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).map_err(|_| Error::Callback)?;
    let redirect = format!(
        "http://127.0.0.1:{}/callback",
        listener.local_addr().map_err(|_| Error::Callback)?.port()
    );
    progress("Registering Stronghold…");
    let registration = serde_json::json!({
        "client_name": "Stronghold",
        "redirect_uris": [redirect],
        "token_endpoint_auth_method": "none",
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"]
    });
    let mut response = discovery::agent(Duration::from_secs(10))
        .post(found.registration.as_str())
        .send_json(registration)
        .map_err(|_| Error::Network)?;
    if !response.status().is_success() {
        return Err(Error::Network);
    }
    let registered: Registration = discovery::json(&mut response)?;
    if !valid_token(&registered.client_id)
        || registered
            .client_secret
            .as_ref()
            .is_some_and(|s| !valid_token(s))
    {
        return Err(Error::Response);
    }
    if registered
        .token_endpoint_auth_method
        .as_deref()
        .is_some_and(|m| m != "none")
        || registered
            .redirect_uris
            .as_ref()
            .is_some_and(|uris| !uris.iter().any(|u| u == &redirect))
    {
        return Err(Error::Unsupported);
    }
    let state = random()?;
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut authorization = found.authorization;
    authorization.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", &registered.client_id),
        ("redirect_uri", &redirect),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("resource", identity.url.as_str()),
    ]);
    if !found.metadata.scopes.is_empty() {
        authorization
            .query_pairs_mut()
            .append_pair("scope", &found.metadata.scopes.join(" "));
    }
    progress("Waiting for browser login…");
    opener(&authorization)?;
    let code = callback(
        listener,
        &state,
        &found.metadata.issuer,
        Duration::from_secs(300),
    )?;
    progress("Saving login…");
    let response = exchange(
        &found.metadata.token_endpoint,
        vec![
            ("grant_type", "authorization_code".into()),
            ("code", code),
            ("redirect_uri", redirect),
            ("client_id", registered.client_id.clone()),
            ("code_verifier", verifier),
            ("resource", identity.url.to_string()),
        ],
        Duration::from_secs(10),
    )?;
    let credentials = token(
        identity,
        &found.metadata,
        registered.client_id,
        registered.client_secret,
        None,
        response,
    )?;
    Ok((found.metadata, credentials))
}
pub(super) fn callback(
    listener: TcpListener,
    state: &str,
    issuer: &str,
    timeout: Duration,
) -> Result<String> {
    listener
        .set_nonblocking(true)
        .map_err(|_| Error::Callback)?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let outcome = callback_request(&mut stream, state, issuer, deadline);
                let (status, body) = if outcome.is_some() {
                    ("200 OK", "You can close this tab and return to Stronghold.")
                } else {
                    ("400 Bad Request", "This is not a valid login callback.")
                };
                let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
                    body.len()
                );
                if let Some(result) = outcome {
                    return result;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(_) => return Err(Error::Callback),
        }
    }
    Err(Error::Callback)
}
fn callback_request(
    stream: &mut TcpStream,
    state: &str,
    issuer: &str,
    deadline: Instant,
) -> Option<Result<String>> {
    let deadline = deadline.min(Instant::now() + Duration::from_secs(1));
    // Accepted sockets inherit O_NONBLOCK on macOS.
    stream.set_nonblocking(false).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .ok()?;
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    while bytes.len() < 8192 && Instant::now() < deadline {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n") {
            break;
        }
    }
    if !bytes.ends_with(b"\r\n") {
        return None;
    }
    drain_headers(stream, deadline);
    let request = std::str::from_utf8(&bytes).ok()?.lines().next()?;
    let mut words = request.split_whitespace();
    if words.next()? != "GET" {
        return None;
    }
    let target = words.next()?;
    if !target.starts_with("/callback?") {
        return None;
    }
    let url = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if url.path() != "/callback" || url.fragment().is_some() {
        return None;
    }
    let mut params = std::collections::BTreeMap::new();
    for (k, v) in url.query_pairs() {
        if params.insert(k.into_owned(), v.into_owned()).is_some() {
            return None;
        }
    }
    if params.get("state").map(String::as_str) != Some(state) {
        return None;
    }
    if params
        .get("iss")
        .is_some_and(|s| Url::parse(s).ok() != Url::parse(issuer).ok())
    {
        return Some(Err(Error::Callback));
    }
    if params.contains_key("error") {
        return Some(Err(Error::Callback));
    }
    params.remove("code").filter(|c| !c.is_empty()).map(Ok)
}

// Loopback cookies can be large; header contents do not authenticate the callback.
fn drain_headers(stream: &mut TcpStream, deadline: Instant) {
    let mut buffer = [0; 4096];
    let mut matched = 2;
    while Instant::now() < deadline {
        let Ok(count) = stream.read(&mut buffer) else {
            break;
        };
        if count == 0 {
            break;
        }
        for &byte in &buffer[..count] {
            matched = if byte == b"\r\n\r\n"[matched] {
                matched + 1
            } else {
                usize::from(byte == b'\r')
            };
            if matched == 4 {
                return;
            }
        }
    }
}
