//! Streamable HTTP MCP. One exact origin and path per connection, without redirects, retries or URL tokens.
use super::{
    Issue, Result,
    wire::{LIMIT, notification},
};
use crate::storage::system::ToolCredential;
use reqwest::{
    Client, Url,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue},
    redirect::Policy,
};
use serde_json::Value;
use std::time::Duration;
use zeroize::Zeroizing;

/// Keep the server session identifier and optional vault reference native-only.
pub(super) struct Http {
    client: Client,
    url: Url,
    session: Option<HeaderValue>,
    credential: Option<ToolCredential>,
    pub(super) version: Option<String>,
}

/// Parse one SSE record. Comments, event labels and notifications carry no response authority.
fn event(data: &[u8]) -> Result<Option<Value>> {
    let record = std::str::from_utf8(data).map_err(|_| Issue::Protocol)?;
    let body = record
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim_start)
        .collect::<Vec<_>>()
        .join("\n");
    if body.is_empty() {
        return Ok(None);
    }
    let frame = serde_json::from_str(&body).map_err(|_| Issue::Protocol)?;
    Ok((!notification(&frame)).then_some(frame))
}

impl Http {
    /// Validate offline before touching the vault. Plain HTTP is restricted to numeric loopback addresses.
    pub(super) fn new(address: &str, token: String) -> Result<Self> {
        let secret = Zeroizing::new(token);
        let url = Url::parse(address).map_err(|_| Issue::Invalid)?;
        let local = url
            .host_str()
            .is_some_and(|s| matches!(s, "127.0.0.1" | "[::1]"));
        if address.len() > 2048
            || address.contains(['\\', '@'])
            || address.chars().any(char::is_whitespace)
            || url.host().is_none()
            || !(url.scheme() == "https" || (local && url.scheme() == "http"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
            || secret.len() > 2048
            || !secret.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(Issue::Invalid);
        }
        let client = Client::builder()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(18))
            .build()
            .map_err(|_| Issue::Offline)?;
        let credential = if secret.is_empty() {
            None
        } else {
            Some(ToolCredential::create(secret.as_bytes()).map_err(|_| Issue::Vault)?)
        };
        Ok(Self {
            client,
            url,
            credential,
            version: None,
            session: None,
        })
    }

    /// Send one MCP POST. Stop at the matching complete event even if the server keeps its stream open.
    pub(super) async fn send(&mut self, frame: Value) -> Result<Value> {
        let notify = frame.get("id").is_none();
        let mut req = self
            .client
            .post(self.url.clone())
            .header(ACCEPT, "application/json, text/event-stream")
            .json(&frame);
        if let Some(key) = &self.credential {
            let bytes = key.resolve().map_err(|_| Issue::Vault)?;
            let mut value = Zeroizing::new(b"Bearer ".to_vec());
            value.extend_from_slice(&bytes);
            let mut header = HeaderValue::from_bytes(&value).map_err(|_| Issue::Vault)?;
            header.set_sensitive(true);
            req = req.header(AUTHORIZATION, header);
        }
        if let Some(session) = &self.session {
            req = req.header("mcp-session-id", session.clone());
        }
        if let Some(version) = &self.version {
            req = req.header("mcp-protocol-version", version);
        }
        let mut res = req.send().await.map_err(|e| {
            if e.is_timeout() {
                Issue::Timeout
            } else {
                Issue::Offline
            }
        })?;
        if !res.status().is_success() {
            return Err(Issue::Offline);
        }
        if let Some(header) = res.headers().get("mcp-session-id") {
            if header.is_empty()
                || header.len() > 512
                || !header.as_bytes().iter().all(u8::is_ascii_graphic)
            {
                return Err(Issue::Protocol);
            }
            if frame["method"] == "initialize" {
                let mut id = header.clone();
                id.set_sensitive(true);
                self.session = Some(id);
            } else if self.session.as_ref() != Some(header) {
                return Err(Issue::Protocol);
            }
        }
        if notify {
            return if matches!(res.status().as_u16(), 202 | 204) {
                Ok(Value::Null)
            } else {
                Err(Issue::Protocol)
            };
        }
        let mime = res
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.split(';').next())
            .ok_or(Issue::Protocol)?
            .trim()
            .to_ascii_lowercase();
        if !matches!(mime.as_str(), "application/json" | "text/event-stream")
            || res.content_length().is_some_and(|n| n > LIMIT as u64)
        {
            return Err(Issue::Protocol);
        }
        let mut data = Vec::new();
        let mut start = 0;
        while let Some(chunk) = res.chunk().await.map_err(|_| Issue::Offline)? {
            if data.len() + chunk.len() > LIMIT {
                return Err(Issue::Protocol);
            }
            let before = data.len();
            data.extend_from_slice(&chunk);
            if mime == "text/event-stream" {
                for i in before..data.len() {
                    if data[i] == b'\n'
                        && (data[start..=i].ends_with(b"\n\n")
                            || data[start..=i].ends_with(b"\r\n\r\n"))
                    {
                        if let Some(v) = event(&data[start..=i])? {
                            return Ok(v);
                        }
                        start = i + 1;
                    }
                }
            }
        }
        if mime != "application/json" || data.is_empty() {
            return Err(Issue::Offline);
        }
        serde_json::from_slice(&data).map_err(|_| Issue::Protocol)
    }
}
