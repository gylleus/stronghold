//! MCP protected-resource discovery and authorization-server metadata, without redirects.
use super::{Error, Identity, Metadata, Result, remaining};
use serde::Deserialize;
use std::{
    io::Read,
    time::{Duration, Instant},
};
use url::Url;

pub(super) struct Discovery {
    pub metadata: Metadata,
    pub authorization: Url,
    pub registration: Url,
}
#[derive(Deserialize)]
struct ResourceMetadata {
    resource: String,
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
}
#[derive(Deserialize)]
struct ServerMetadata {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    registration_endpoint: Option<String>,
    revocation_endpoint: Option<String>,
    #[serde(default)]
    code_challenge_methods_supported: Vec<String>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}
/// Never follows a redirect, so a bearer token or OAuth form can't land elsewhere.
pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(timeout.min(Duration::from_secs(3))))
        .build()
        .new_agent()
}
pub(super) fn json<T: serde::de::DeserializeOwned>(
    response: &mut ureq::http::Response<ureq::Body>,
) -> Result<T> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Network)?;
    if bytes.len() > 65536 {
        return Err(Error::Response);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::Response)
}
fn get<T: serde::de::DeserializeOwned>(
    identity: &Identity,
    raw: &str,
    deadline: Instant,
) -> Result<T> {
    let u = identity.endpoint(raw)?;
    let mut response = agent(remaining(deadline)?)
        .get(u.as_str())
        .call()
        .map_err(|_| Error::Network)?;
    if response.status().as_u16() != 200 {
        return Err(Error::Discovery);
    }
    json(&mut response)
}
pub(super) fn discover(identity: &Identity) -> Result<Discovery> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let response = agent(Duration::from_secs(5))
        .get(identity.url.as_str())
        .header("Accept", "application/json, text/event-stream")
        .call()
        .map_err(|_| Error::Network)?;
    let mut hint = None;
    let mut scopes = None;
    if response.status().as_u16() == 401 {
        for header in response.headers().get_all("WWW-Authenticate") {
            if let Ok(value) = header.to_str() {
                let params = challenge(value)?;
                if let Some(value) = params.get("resource_metadata") {
                    hint = Some(value.clone());
                }
                if let Some(value) = params.get("scope") {
                    scopes = Some(
                        value
                            .split_whitespace()
                            .map(str::to_owned)
                            .collect::<Vec<_>>(),
                    );
                }
            }
        }
    }
    let resources = hint
        .map(|h| vec![h])
        .unwrap_or_else(|| resource_candidates(&identity.url));
    let mut resource = None;
    for candidate in resources {
        if let Ok(found) = get::<ResourceMetadata>(identity, &candidate, deadline) {
            if Url::parse(&found.resource).ok().as_ref() != Some(&identity.url) {
                return Err(Error::Discovery);
            }
            resource = Some(found);
            break;
        }
    }
    let resource = resource.ok_or(Error::Discovery)?;
    let issuer = identity.endpoint(
        resource
            .authorization_servers
            .first()
            .ok_or(Error::Discovery)?,
    )?;
    if issuer.query().is_some() {
        return Err(Error::Discovery);
    }
    let mut found = None;
    for candidate in issuer_candidates(&issuer) {
        if let Ok(server) = get::<ServerMetadata>(identity, &candidate, deadline) {
            if Url::parse(&server.issuer).ok().as_ref() != Some(&issuer) {
                return Err(Error::Discovery);
            }
            found = Some(server);
            break;
        }
    }
    let server = found.ok_or(Error::Discovery)?;
    if !server
        .code_challenge_methods_supported
        .iter()
        .any(|s| s == "S256")
        || server
            .token_endpoint_auth_methods_supported
            .as_ref()
            .is_some_and(|methods| !methods.iter().any(|m| m == "none"))
    {
        return Err(Error::Unsupported);
    }
    let authorization = identity.endpoint(&server.authorization_endpoint)?;
    let registration = identity.endpoint(
        server
            .registration_endpoint
            .as_deref()
            .ok_or(Error::Unsupported)?,
    )?;
    let token = identity.endpoint(&server.token_endpoint)?;
    let revoke = server
        .revocation_endpoint
        .as_deref()
        .map(|u| identity.endpoint(u))
        .transpose()?;
    Ok(Discovery {
        authorization,
        registration,
        metadata: Metadata {
            url: identity.url.to_string(),
            issuer: issuer.to_string(),
            token_endpoint: token.to_string(),
            revocation_endpoint: revoke.map(|u| u.to_string()),
            scopes: scopes.unwrap_or(resource.scopes_supported),
            needs_login: false,
            static_client: false,
            login_id: None,
        },
    })
}
fn well_known(base: &Url, name: &str, suffix: &str) -> String {
    let mut u = base.clone();
    u.set_path(&format!("/.well-known/{name}{suffix}"));
    u.set_query(None);
    u.set_fragment(None);
    u.into()
}
pub(super) fn resource_candidates(url: &Url) -> Vec<String> {
    let mut candidates = vec![
        well_known(
            url,
            "oauth-protected-resource",
            if url.path() == "/" { "" } else { url.path() },
        ),
        well_known(url, "oauth-protected-resource", ""),
    ];
    candidates.dedup();
    candidates
}
pub(super) fn issuer_candidates(url: &Url) -> Vec<String> {
    let path = url.path().trim_end_matches('/');
    let mut candidates = vec![
        well_known(url, "oauth-authorization-server", path),
        well_known(url, "openid-configuration", path),
    ];
    if !path.is_empty() {
        let mut u = url.clone();
        u.set_path(&format!("{path}/.well-known/openid-configuration"));
        candidates.push(u.into());
    }
    candidates
}
// Commas inside quoted parameters are data; a new scheme ends the current challenge.
pub(super) fn challenge(header: &str) -> Result<std::collections::BTreeMap<String, String>> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    for (i, ch) in header.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
        }
        if ch == ',' && !quoted {
            chunks.push(&header[start..i]);
            start = i + 1;
        }
    }
    if quoted || escaped {
        return Err(Error::Discovery);
    }
    chunks.push(&header[start..]);
    let mut bearer = false;
    let mut out = std::collections::BTreeMap::new();
    for chunk in chunks {
        let mut part = chunk.trim();
        if let Some((scheme, rest)) = part.split_once(char::is_whitespace)
            && !scheme.contains('=')
            && !rest.trim_start().starts_with('=')
        {
            bearer = scheme.eq_ignore_ascii_case("Bearer");
            part = rest.trim();
        }
        if !bearer {
            continue;
        }
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let decoded = if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
        {
            let mut decoded = String::new();
            let mut chars = inner.chars();
            while let Some(ch) = chars.next() {
                decoded.push(if ch == '\\' {
                    chars.next().ok_or(Error::Discovery)?
                } else {
                    ch
                });
            }
            decoded
        } else {
            value.to_owned()
        };
        if out
            .insert(key.trim().to_ascii_lowercase(), decoded)
            .is_some()
        {
            return Err(Error::Discovery);
        }
    }
    Ok(out)
}
