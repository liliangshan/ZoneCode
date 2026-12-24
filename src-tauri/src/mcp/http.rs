//! One remote service over Streamable HTTP: one exact address, no redirects, no retries.
use super::{
    Issue,
    stdio::{FRAME, Reply, answer, outcome},
};
use reqwest::{
    Client, Response, StatusCode, Url,
    header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};

const CONNECT: Duration = Duration::from_secs(6);
const FIRST: Duration = Duration::from_secs(15);
const SIDE: Duration = Duration::from_secs(2);
const SESSION: &str = "mcp-session-id";
const PROTOCOL: &str = "mcp-protocol-version";
/// Set by the transport itself. A configured value would break framing or the session.
const RESERVED: [&str; 11] = [
    "accept",
    "accept-encoding",
    "connection",
    "content-length",
    "content-type",
    "expect",
    "host",
    SESSION,
    PROTOCOL,
    "transfer-encoding",
    "upgrade",
];

#[derive(Default)]
struct Negotiated {
    session: Option<HeaderValue>,
    version: Option<HeaderValue>,
}

pub(crate) struct Http {
    client: Client,
    url: Url,
    headers: HeaderMap,
    secrets: Vec<String>,
    negotiated: Mutex<Negotiated>,
    next: AtomicU64,
    tools_changed: AtomicBool,
    first: Duration,
}

impl Http {
    /// Checked offline. Plain HTTP is limited to numeric loopback addresses.
    pub(crate) fn new(address: &str, headers: &BTreeMap<String, String>) -> Result<Self, Issue> {
        let url = Url::parse(address).map_err(|_| Issue::Invalid)?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
        if address.len() > 2048
            || address.contains(['\\', '@'])
            || address.chars().any(char::is_whitespace)
            || url.host().is_none()
            || !(url.scheme() == "https" || (local && url.scheme() == "http"))
            || url.fragment().is_some()
            || url.query().is_some()
            || headers.len() > 32
        {
            return Err(Issue::Invalid);
        }
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            let name = HeaderName::try_from(name.as_str()).map_err(|_| Issue::Invalid)?;
            let mut value = HeaderValue::from_str(value).map_err(|_| Issue::Invalid)?;
            if RESERVED.contains(&name.as_str()) || value.len() > 8192 || map.contains_key(&name) {
                return Err(Issue::Invalid);
            }
            value.set_sensitive(true);
            map.insert(name, value);
        }
        let client = Client::builder()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(CONNECT)
            .build()
            .map_err(|_| Issue::Start)?;
        Ok(Self {
            client,
            url,
            headers: map,
            secrets: super::launch::secrets(headers),
            negotiated: Mutex::default(),
            next: AtomicU64::new(0),
            tools_changed: AtomicBool::new(false),
            first: FIRST,
        })
    }

    fn negotiated(&self) -> MutexGuard<'_, Negotiated> {
        self.negotiated.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn secrets(&self) -> &[String] {
        &self.secrets
    }

    pub(super) fn set_version(&self, version: &str) {
        self.negotiated().version = HeaderValue::from_str(version).ok();
    }

    pub(super) fn take_tools_changed(&self) -> bool {
        self.tools_changed.swap(false, SeqCst)
    }

    pub(super) fn reserve(&self) -> u64 {
        self.next.fetch_add(1, SeqCst) + 1
    }

    /// Send one message and wait for the response headers only.
    async fn post(&self, frame: &Value) -> Result<Response, Issue> {
        let mut request = self
            .client
            .post(self.url.clone())
            .headers(self.headers.clone())
            .header(ACCEPT, "application/json, text/event-stream")
            .json(frame);
        {
            let state = self.negotiated();
            if let Some(session) = &state.session {
                request = request.header(SESSION, session.clone());
            }
            if let Some(version) = &state.version {
                request = request.header(PROTOCOL, version.clone());
            }
        }
        match tokio::time::timeout(self.first, request.send()).await {
            Err(_) => Err(Issue::Timeout),
            Ok(Err(e)) if e.is_connect() => Err(Issue::Offline),
            Ok(Err(_)) => Err(Issue::Exited),
            Ok(Ok(response)) => Ok(response),
        }
    }

    /// The caller limits the total time. Dropping the future also drops the connection.
    pub(super) async fn request(
        &self,
        id: u64,
        method: &str,
        params: Value,
    ) -> Result<Reply, Issue> {
        let known = self.negotiated().session.is_some();
        let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let mut response = self.post(&frame).await?;
        let status = response.status();
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(Issue::Denied);
        }
        if status == StatusCode::NOT_FOUND && known {
            return Err(Issue::SessionExpired);
        }
        if !status.is_success() {
            // Version and parameter errors arrive as JSON-RPC errors under a 4xx status.
            let body = bounded(&mut response, 64 * 1024).await.unwrap_or_default();
            return match serde_json::from_slice::<Value>(&body) {
                Ok(v) if (v["id"] == id || v["id"].is_null()) && v["error"].is_object() => {
                    outcome(v)
                }
                _ => Err(Issue::Status),
            };
        }
        if let Some(session) = response.headers().get(SESSION) {
            if session.is_empty()
                || session.len() > 512
                || !session.as_bytes().iter().all(u8::is_ascii_graphic)
            {
                return Err(Issue::Protocol);
            }
            let mut state = self.negotiated();
            if method == "initialize" {
                let mut session = session.clone();
                session.set_sensitive(true);
                state.session = Some(session);
            } else if state.session.as_ref() != Some(session) {
                return Err(Issue::Protocol);
            }
        }
        let mime = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match mime.as_str() {
            "application/json" => {
                let body = bounded(&mut response, FRAME).await?;
                let value = serde_json::from_slice(&body).map_err(|_| Issue::Protocol)?;
                let frames = match value {
                    Value::Array(frames) => frames,
                    frame => vec![frame],
                };
                for frame in frames {
                    if let Some(reply) = self.receive(id, frame).await {
                        return reply;
                    }
                }
                Err(Issue::Protocol)
            }
            "text/event-stream" => self.stream(id, response).await,
            _ => Err(Issue::Protocol),
        }
    }

    /// Stop at our reply even if the server keeps its stream open.
    async fn stream(&self, id: u64, mut response: Response) -> Result<Reply, Issue> {
        let (mut total, mut line, mut data) = (0, Vec::new(), Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| Issue::Exited)? {
            total += chunk.len();
            if total > FRAME {
                return Err(Issue::Protocol);
            }
            for byte in chunk {
                if byte != b'\n' {
                    line.push(byte);
                    continue;
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if let Some(text) = line.strip_prefix(b"data:") {
                    if !data.is_empty() {
                        data.push(b'\n');
                    }
                    data.extend_from_slice(text.strip_prefix(b" ").unwrap_or(text));
                } else if line.is_empty() && !data.is_empty() {
                    let value = serde_json::from_slice(&data).map_err(|_| Issue::Protocol)?;
                    data.clear();
                    let frames = match value {
                        Value::Array(frames) => frames,
                        frame => vec![frame],
                    };
                    for frame in frames {
                        if let Some(reply) = self.receive(id, frame).await {
                            return reply;
                        }
                    }
                }
                line.clear();
            }
        }
        Err(Issue::Exited)
    }

    async fn receive(&self, id: u64, frame: Value) -> Option<Result<Reply, Issue>> {
        if let Some(method) = frame["method"].as_str() {
            if let Some(id) = frame.get("id").filter(|id| !id.is_null()) {
                let _ = tokio::time::timeout(SIDE, self.post(&answer(method, id))).await;
            } else if method == "notifications/tools/list_changed" {
                self.tools_changed.store(true, SeqCst);
            }
            return None;
        }
        (frame["id"] == id).then(|| outcome(frame))
    }

    pub(super) async fn notify(&self, method: &str, params: Value) -> Result<(), Issue> {
        let known = self.negotiated().session.is_some();
        let frame = json!({"jsonrpc":"2.0","method":method,"params":params});
        match self.post(&frame).await?.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Issue::Denied),
            StatusCode::NOT_FOUND if known => Err(Issue::SessionExpired),
            status if status.is_success() => Ok(()),
            _ => Err(Issue::Status),
        }
    }

    /// Ask the server to forget the session. Servers may refuse; nothing depends on it.
    pub(super) async fn close(&self) {
        let (session, version) = {
            let mut state = self.negotiated();
            (state.session.take(), state.version.clone())
        };
        let Some(session) = session else { return };
        let mut request = self
            .client
            .delete(self.url.clone())
            .headers(self.headers.clone())
            .header(SESSION, session);
        if let Some(version) = version {
            request = request.header(PROTOCOL, version);
        }
        let _ = tokio::time::timeout(SIDE, request.send()).await;
    }
}

async fn bounded(response: &mut Response, limit: usize) -> Result<Vec<u8>, Issue> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Issue::Exited)? {
        if body.len() + chunk.len() > limit {
            return Err(Issue::Protocol);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
pub(super) mod tests;
