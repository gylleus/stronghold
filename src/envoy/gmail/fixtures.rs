//! Synthetic Gmail API responses for tests: people at example.com and example.org only.

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use super::{GmailError, GmailIo};

pub const KARL: &str = "karl@example.com";

pub fn b64(text: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(text)
}

pub fn part(mime: &str, body: &str) -> Value {
    json!({"mimeType": mime, "filename": "", "headers": [],
           "body": {"size": body.len(), "data": b64(body.as_bytes())}})
}

pub fn multipart(mime: &str, parts: Vec<Value>) -> Value {
    json!({"mimeType": mime, "filename": "", "headers": [], "body": {"size": 0}, "parts": parts})
}

pub fn attachment(name: &str, mime: &str, size: u64) -> Value {
    json!({"mimeType": mime, "filename": name, "headers": [],
           "body": {"size": size, "attachmentId": "ANGjdJ_attachment"}})
}

/// A `format=full` message under construction.
#[derive(Clone)]
pub struct Mail {
    id: String,
    thread: String,
    ms: i64,
    labels: Vec<String>,
    headers: Vec<(String, String)>,
    payload: Value,
}

impl Mail {
    pub fn new(id: &str, thread: &str, ms: i64) -> Self {
        Self {
            id: id.into(),
            thread: thread.into(),
            ms,
            labels: vec!["INBOX".into(), "UNREAD".into()],
            headers: vec![("To".into(), format!("Karl Example <{KARL}>"))],
            payload: part("text/plain", "Hello"),
        }
    }
    pub fn from(self, from: &str) -> Self {
        self.header("From", from)
    }
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(n, _)| n != name);
        self.headers.push((name.into(), value.into()));
        self
    }
    pub fn labels(mut self, labels: &[&str]) -> Self {
        self.labels = labels.iter().map(|l| (*l).to_owned()).collect();
        self
    }
    pub fn plain(mut self, text: &str) -> Self {
        self.payload = part("text/plain", text);
        self
    }
    pub fn payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self
    }
    pub fn json(&self) -> Value {
        let mut payload = self.payload.clone();
        payload["headers"] = self
            .headers
            .iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect();
        json!({"id": self.id, "threadId": self.thread, "labelIds": self.labels,
               "internalDate": self.ms.to_string(), "snippet": "", "payload": payload})
    }
}

/// Answers GETs from a table keyed by `path?query`, then by `path`; anything else is
/// [`GmailError::NotFound`].
#[derive(Default)]
pub struct FakeGmail {
    pub responses: BTreeMap<String, Result<Value, GmailError>>,
    /// Every request as `path?k=v&…`.
    pub calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl FakeGmail {
    pub fn on(&mut self, path: &str, response: Result<Value, GmailError>) {
        self.responses.insert(path.into(), response);
    }
    pub fn mail(&mut self, mail: &Mail) {
        let v = mail.json();
        let path = format!("users/me/messages/{}", v["id"].as_str().unwrap());
        self.on(&path, Ok(v));
    }
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl GmailIo for FakeGmail {
    fn get(&mut self, path: &str, query: &[(&str, &str)]) -> Result<Value, GmailError> {
        let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let call = format!("{path}?{}", query.join("&"));
        self.calls.lock().unwrap().push(call.clone());
        self.responses
            .get(&call)
            .or_else(|| self.responses.get(path))
            .cloned()
            .unwrap_or(Err(GmailError::NotFound))
    }
}
