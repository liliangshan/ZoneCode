//! The MCP conversation, the same for local and remote services.
use super::{
    Issue,
    http::Http,
    stdio::{Connection, Reply, redact},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{Mutex, MutexGuard},
    time::Duration,
};
use tokio::time::{Instant, timeout};

/// Offered first. Later handshake versions let a server end a response early and expect
/// the client to reconnect, which this transport does not do.
const OFFER: &str = "2025-06-18";
const SUPPORTED: [&str; 4] = ["2024-11-05", "2025-03-26", OFFER, "2025-11-25"];
const PAGES: usize = 64;
const TOOLS: usize = 512;
const LISTING: usize = 8 * 1024 * 1024;
const GRACE: Duration = Duration::from_secs(2);

pub(crate) enum Transport {
    Local(Connection),
    Remote(Box<Http>),
}

pub(crate) struct Client {
    transport: Transport,
    pub(super) protocol: String,
    /// "name version" as reported by the service. For display only.
    pub(super) server: String,
    /// Raw text of the last JSON-RPC refusal. diagnostic() redacts it.
    refusal: Mutex<String>,
}

impl Client {
    pub(crate) fn new(transport: Transport) -> Self {
        Self {
            transport,
            protocol: String::new(),
            server: String::new(),
            refusal: Mutex::default(),
        }
    }

    fn refusal(&self) -> MutexGuard<'_, String> {
        self.refusal.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A timeout asks the service to stop, but the request may already have taken effect.
    pub(crate) async fn request(
        &self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Reply, Issue> {
        let (id, reply) = match &self.transport {
            Transport::Local(connection) => {
                let mut pending = connection.request(method, params)?;
                match timeout(limit, pending.reply()).await {
                    Ok(reply) => (pending.id, reply),
                    // Still queued: the service never saw it.
                    Err(_) if pending.withdraw() => return Err(Issue::Busy),
                    Err(_) => (pending.id, Err(Issue::Timeout)),
                }
            }
            Transport::Remote(http) => {
                let id = http.reserve();
                let reply = timeout(limit, http.request(id, method, params))
                    .await
                    .unwrap_or(Err(Issue::Timeout));
                (id, reply)
            }
        };
        // The protocol forbids cancelling the handshake.
        if reply == Err(Issue::Timeout) && method != "initialize" {
            let params = json!({"requestId":id,"reason":"timeout"});
            let _ = timeout(GRACE, self.notify("notifications/cancelled", params)).await;
        }
        reply
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), Issue> {
        match &self.transport {
            Transport::Local(connection) => connection.notify(method, params),
            Transport::Remote(http) => http.notify(method, params).await,
        }
    }

    /// Start of every connection. An npx package may still be downloading, so the caller
    /// chooses the limit.
    pub(crate) async fn connect(&mut self, limit: Duration) -> Result<(), Issue> {
        let params = json!({
            "protocolVersion": OFFER,
            "capabilities": {},
            "clientInfo": {"name": "ZoneCode", "version": env!("CARGO_PKG_VERSION")}
        });
        let init = match self.request("initialize", params, limit).await? {
            Reply::Result(init) => init,
            Reply::Error { code, message } => {
                *self.refusal() = message;
                // -32022 names an unsupported version. Services without any handshake
                // may only report a missing header (-32020) or an unknown method.
                return Err(match code {
                    -32022 | -32020 | -32601 => Issue::Version,
                    _ => Issue::Refused,
                });
            }
        };
        let version = init["protocolVersion"].as_str().ok_or(Issue::Protocol)?;
        if !SUPPORTED.contains(&version) {
            return Err(Issue::Version);
        }
        if let Transport::Remote(http) = &self.transport {
            http.set_version(version);
        }
        self.protocol = version.to_owned();
        let info = &init["serverInfo"];
        self.server = [&info["name"], &info["version"]]
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        self.notify("notifications/initialized", json!({})).await?;
        if !init["capabilities"]["tools"].is_object() {
            return Err(Issue::NoTools);
        }
        Ok(())
    }

    /// Every page or an error. A partial list would silently hide tools.
    pub(crate) async fn tools(&self, limit: Duration) -> Result<Vec<Value>, Issue> {
        let until = Instant::now() + limit;
        // A notice that arrives while listing must still be seen afterwards.
        self.take_tools_changed();
        let (mut tools, mut size) = (Vec::new(), 0);
        let mut cursors = HashSet::new();
        let mut params = json!({});
        for _ in 0..PAGES {
            let left = until.saturating_duration_since(Instant::now());
            let reply = self.request("tools/list", params, left).await?;
            let mut page = match reply {
                Reply::Result(page) => page,
                Reply::Error { message, .. } => {
                    *self.refusal() = message;
                    return Err(Issue::Refused);
                }
            };
            size += page.to_string().len();
            let Value::Array(items) = page["tools"].take() else {
                return Err(Issue::Protocol);
            };
            tools.extend(items);
            if tools.len() > TOOLS || size > LISTING {
                return Err(Issue::Protocol);
            }
            // Some services end the list with an empty cursor instead of leaving it out.
            let cursor = match &page["nextCursor"] {
                Value::Null => "",
                Value::String(cursor) if cursor.len() <= 8192 => cursor,
                _ => return Err(Issue::Protocol),
            };
            if cursor.is_empty() {
                return if tools.is_empty() {
                    Err(Issue::NoTools)
                } else {
                    Ok(tools)
                };
            }
            if !cursors.insert(cursor.to_owned()) {
                return Err(Issue::Protocol);
            }
            params = json!({"cursor":cursor});
        }
        Err(Issue::Protocol)
    }

    pub(crate) fn take_tools_changed(&self) -> bool {
        match &self.transport {
            Transport::Local(connection) => connection.take_tools_changed(),
            Transport::Remote(http) => http.take_tools_changed(),
        }
    }

    pub(crate) fn redact(&self, text: &str) -> String {
        redact(
            text,
            match &self.transport {
                Transport::Local(connection) => connection.secrets(),
                Transport::Remote(http) => http.secrets(),
            },
        )
    }

    /// For the tool details only: the last refusal and recent error output, redacted.
    pub(crate) fn diagnostic(&self) -> String {
        let refusal = self.refusal().clone();
        let (secrets, log) = match &self.transport {
            Transport::Local(connection) => (connection.secrets(), connection.diagnostic()),
            Transport::Remote(http) => (http.secrets(), String::new()),
        };
        [redact(&refusal, secrets), log]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The process is gone or its pipe is closed. A remote service only shows this on use.
    pub(crate) fn ended(&self) -> bool {
        matches!(&self.transport, Transport::Local(connection) if connection.ended().is_some())
    }

    /// The process group of a local service.
    pub(crate) fn group(&self) -> Option<u32> {
        match &self.transport {
            Transport::Local(connection) => connection.group(),
            Transport::Remote(_) => None,
        }
    }

    pub(crate) async fn close(self) -> std::io::Result<()> {
        self.close_within(GRACE).await
    }

    /// Returns after a local process group is confirmed gone.
    pub(crate) async fn close_within(self, grace: Duration) -> std::io::Result<()> {
        match self.transport {
            Transport::Local(connection) => {
                tokio::task::spawn_blocking(move || connection.close(grace))
                    .await
                    .map_err(std::io::Error::other)?
            }
            Transport::Remote(http) => {
                http.close().await;
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests;
