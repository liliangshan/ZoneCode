//! Bounded MCP JSON-RPC client. The renderer cannot choose protocol methods or issue raw requests.
use super::{Issue, Result, Tool, local::Pipe, remote::Http};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) const LIMIT: usize = 1024 * 1024;
const VERSION: &str = "2025-06-18";

/// Keep the chosen transport for the whole handshake, list and call sequence.
pub(super) enum Transport {
    Local(Pipe),
    Http(Http),
}

/// Associate a monotonically increasing request counter with exactly one service.
pub(super) struct Client {
    transport: Transport,
    next: u64,
}

/// Skip only well-formed notifications. Never answer server requests for files, sampling or credentials.
pub(super) fn notification(v: &Value) -> bool {
    v["jsonrpc"] == "2.0"
        && v.get("id").is_none()
        && v.get("result").is_none()
        && v.get("error").is_none()
        && v["method"]
            .as_str()
            .is_some_and(|s| s.starts_with("notifications/"))
}

/// Enforce object arguments, required fields and common schema types before presenting a frozen request.
pub(super) fn arguments(schema: &Value, args: &Value) -> Result<()> {
    let fields = args.as_object().ok_or(Issue::Invalid)?;
    if args.to_string().len() > 64 * 1024 {
        return Err(Issue::Invalid);
    }
    if let Some(required) = schema.get("required") {
        for name in required.as_array().ok_or(Issue::Protocol)? {
            if !fields.contains_key(name.as_str().ok_or(Issue::Protocol)?) {
                return Err(Issue::Invalid);
            }
        }
    }
    for (key, value) in fields {
        let Some(rule) = schema["properties"].get(key) else {
            if schema["additionalProperties"] == false {
                return Err(Issue::Invalid);
            }
            continue;
        };
        let matches = match rule["type"].as_str() {
            Some("integer") => value.is_i64() || value.is_u64(),
            Some("number") => value.is_number(),
            Some("string") => value.is_string(),
            Some("boolean") => value.is_boolean(),
            Some("null") => value.is_null(),
            Some("array") => value.is_array(),
            Some("object") => value.is_object(),
            _ => true,
        };
        if !matches
            || rule["enum"]
                .as_array()
                .is_some_and(|choices| !choices.contains(value))
        {
            return Err(Issue::Invalid);
        }
    }
    Ok(())
}

impl Client {
    /// Allocate no connection until the user confirms the selected service.
    pub(super) fn new(transport: Transport) -> Self {
        Self { transport, next: 0 }
    }

    /// Require the exact response ID and a single success object. Never turn a JSON-RPC error into text.
    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let notify = method == "notifications/initialized";
        let mut frame = json!({"jsonrpc":"2.0","method":method,"params":params});
        if !notify {
            self.next = self.next.checked_add(1).ok_or(Issue::Protocol)?;
            frame["id"] = self.next.into();
        }
        let mut reply = match &mut self.transport {
            Transport::Local(pipe) => pipe.send(frame).await?,
            Transport::Http(http) => http.send(frame).await?,
        };
        if notify && reply.is_null() {
            return Ok(Value::Null);
        }
        if reply["jsonrpc"] != "2.0" || reply["id"] != self.next || reply.get("method").is_some() {
            return Err(Issue::Protocol);
        }
        if reply.get("error").is_some() {
            return Err(Issue::Failed);
        }
        if !reply["result"].is_object() {
            return Err(Issue::Protocol);
        }
        Ok(reply["result"].take())
    }

    /// Negotiate protocol support and enumerate only explicitly read-only, non-destructive tools.
    pub(super) async fn discover(&mut self) -> Result<Vec<Tool>> {
        let init = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "desktop-client", "version": env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        let version = init["protocolVersion"]
            .as_str()
            .filter(|s| matches!(*s, "2024-11-05" | "2025-03-26" | VERSION | "2025-11-25"))
            .ok_or(Issue::Protocol)?;
        if !init["capabilities"]["tools"].is_object() {
            return Err(Issue::Protocol);
        }
        if let Transport::Http(http) = &mut self.transport {
            http.version = Some(version.into());
        }
        self.request("notifications/initialized", json!({})).await?;
        let mut names = HashSet::new();
        let mut tools = Vec::new();
        let mut params = json!({});
        for _ in 0..8 {
            let page = self.request("tools/list", params).await?;
            for item in page["tools"].as_array().ok_or(Issue::Protocol)? {
                let name = item["name"]
                    .as_str()
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 128
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                    })
                    .ok_or(Issue::Protocol)?;
                if !names.insert(name.to_owned()) || names.len() > 256 {
                    return Err(Issue::Protocol);
                }
                let annotations = &item["annotations"];
                if annotations["readOnlyHint"] != true
                    || annotations
                        .get("destructiveHint")
                        .is_some_and(|v| v != false)
                {
                    continue;
                }
                let schema = &item["inputSchema"];
                if schema["type"] != "object" || schema.to_string().len() > 65536 {
                    return Err(Issue::Protocol);
                }
                tools.push(Tool {
                    name: name.into(),
                    description: item["description"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(2048)
                        .collect(),
                    input_schema: schema.clone(),
                });
            }
            if page["nextCursor"].is_null() {
                return if tools.is_empty() {
                    Err(Issue::NotReadOnly)
                } else {
                    Ok(tools)
                };
            }
            let cursor = page["nextCursor"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 2048)
                .ok_or(Issue::Protocol)?;
            params = json!({"cursor":cursor});
        }
        Err(Issue::Protocol)
    }

    /// Extract inert text only, without fetching resource links, loading HTML or sending results to chat.
    pub(super) async fn call(&mut self, params: Value) -> Result<String> {
        let result = self.request("tools/call", params).await?;
        if result.get("isError").is_some_and(|v| v != false) {
            return Err(Issue::Failed);
        }
        let parts = result["content"].as_array().ok_or(Issue::Protocol)?;
        let mut text = Vec::new();
        for part in parts {
            if part["type"] != "text" {
                return Err(Issue::Protocol);
            }
            text.push(part["text"].as_str().ok_or(Issue::Protocol)?);
        }
        let mut body = text.join("\n");
        if body.is_empty() && result["structuredContent"].is_object() {
            body = result["structuredContent"].to_string();
        }
        if body.is_empty() || body.len() > 256 * 1024 {
            return Err(Issue::Protocol);
        }
        Ok(body)
    }
}
