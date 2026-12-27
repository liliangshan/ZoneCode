//! In-process MCP transport on the owning CLI's SDK control pipe. There is no server
//! command, TCP port, credential or project path in its public configuration.
use super::{Failure, Instance, Status};
use crate::providers::images::{self, EDIT, GENERATE, PREFIX};
use serde_json::{Value, json};

// Legacy SDKs omit the ID. An explicit malformed value is not an omission.
pub(super) fn tool_use_id(params: &Value) -> Result<Option<&str>, ()> {
    let Some(meta) = params.get("_meta") else {
        return Ok(None);
    };
    meta.as_object()
        .ok_or(())?
        .get("claudecode/toolUseId")
        .map(|id| id.as_str().filter(|s| !s.trim().is_empty()).ok_or(()))
        .transpose()
}

/// A copy of the live pipe's routing facts, valid only during this locked frame.
/// Explicit SDK fields may narrow this scope but may never replace it.
pub(super) struct CallbackScope {
    owner: super::Execution,
    queue: Option<uuid::Uuid>,
    session: Option<uuid::Uuid>,
    model: Option<uuid::Uuid>,
}

impl CallbackScope {
    pub(super) fn supplied(event: &Value, key: &str) -> bool {
        event.get(key).is_some() || event["request"].get(key).is_some()
    }

    /// Reject a conflicting aggregate envelope even if one of its parts looks local.
    pub(super) fn accepts_envelope(&self, event: &Value) -> bool {
        self.accepts(event)
            && (event["type"] != "user"
                || (event["message"]
                    .get("role")
                    .is_none_or(|role| role == "user")
                    && self.accepts(&event["message"])))
    }

    /// A declared request must own this particular call, not just be the latest
    /// one on the pipe. Without it a unique legacy result keeps its original ID.
    pub(super) fn accepts_result(
        &self,
        event: &Value,
        part: &Value,
        origin: Option<uuid::Uuid>,
    ) -> bool {
        let explicit = Self::supplied(event, "modelRequestId")
            || Self::supplied(part, "modelRequestId")
            || (event["type"] == "user" && Self::supplied(&event["message"], "modelRequestId"));
        self.accepts(part) && (!explicit || self.model == origin)
    }

    fn accepts(&self, event: &Value) -> bool {
        let owner = self.owner;
        [event, &event["request"]].into_iter().all(|part| {
            part["parent_tool_use_id"].is_null()
                && part
                    .get("executionId")
                    .is_none_or(|v| *v == json!(owner.execution_id))
                && part
                    .get("projectId")
                    .is_none_or(|v| *v == json!(owner.project_id))
                && part
                    .get("chatArea")
                    .is_none_or(|v| *v == owner.chat_area.name())
                && part
                    .get("generation")
                    .is_none_or(|v| *v == owner.generation)
                && part
                    .get("queueId")
                    .is_none_or(|v| self.queue.is_some_and(|id| *v == json!(id)))
                && part
                    .get("session_id")
                    .is_none_or(|v| self.session.is_some_and(|id| *v == json!(id)))
                && part
                    .get("modelRequestId")
                    .is_none_or(|v| self.model.is_some_and(|id| *v == json!(id)))
        })
    }
}

impl Instance {
    /// Routing evidence for a frame already on stdout, not permission to start work.
    /// The reader checks the original pipe and receive() enforces the drain cutoff.
    pub(super) fn output_scope(&self) -> Option<CallbackScope> {
        let stream = self.stream.as_ref()?;
        let owner = stream.owner;
        if !self.owns_turn(owner)
            || self.key() != (owner.project_id, owner.chat_area)
            || self.state.execution != Some(owner)
        {
            return None;
        }
        Some(CallbackScope {
            owner,
            queue: self.queue.as_ref().map(|q| q.queue_id),
            session: self.process.as_ref().map(|p| p.session),
            model: stream.trace.latest_main(),
        })
    }

    pub(super) fn owns_callback(&self, event: &Value) -> bool {
        self.output_scope()
            .is_some_and(|scope| self.matches(scope.owner) && scope.accepts(event))
    }

    pub(super) fn sdk_mcp(&mut self, event: &Value) -> Result<(), Failure> {
        let req = &event["request"];
        let task = req["server_name"] == "llsccaiTask";
        let external = req["server_name"] == crate::mcp::SERVER;
        let browser = req["server_name"] == crate::browser_tool::SERVER;
        let wakeup = req["server_name"] == crate::wakeup_tool::SERVER;
        let http = browser || req["server_name"] == crate::http_tool::SERVER;
        if (!task && !external && !http && !wakeup && req["server_name"] != "llsccaiImage")
            || self.relay.is_none()
            || !event["request_id"].is_string()
        {
            return Err(Failure::Protocol);
        }
        let msg = &req["message"];
        let method = msg["method"].as_str().ok_or(Failure::Protocol)?;
        let result = match method {
            "initialize" => Some(
                json!({"protocolVersion":msg["params"]["protocolVersion"],"capabilities":{"tools":{"listChanged":external}},"serverInfo":{"name":req["server_name"],"version":"1.0.0"}}),
            ),
            "notifications/cancelled" if external => {
                let rpc = &msg["params"]["requestId"];
                if let Some(stream) = self.stream.as_mut().filter(|_| !rpc.is_null()) {
                    stream.withdraw_external(|call| call.rpc == *rpc);
                }
                None
            }
            "notifications/cancelled" if http => {
                if !browser && self.owns_callback(event) {
                    self.withdraw_fill(&msg["params"]["requestId"], true);
                }
                if self.owns_callback(event)
                    && let Some(stream) = &mut self.stream
                {
                    stream
                        .http
                        .withdraw(&msg["params"]["requestId"], req["server_name"].as_str());
                }
                None
            }
            "notifications/initialized" | "notifications/cancelled" => None,
            "ping" => Some(json!({})),
            "tools/list" if task => Some(json!({"tools":super::task_mcp::definitions()})),
            "tools/list" if browser => Some(json!({"tools":crate::browser_tool::definitions()})),
            "tools/list" if http => Some(json!({"tools":crate::http_tool::definitions()})),
            "tools/list" if wakeup => Some(json!({"tools":crate::wakeup_tool::definitions()})),
            "tools/call" if wakeup && msg.get("id").is_some() => Some(self.invoke_wakeup(event)),
            "tools/call" if http && msg.get("id").is_some() => match self.invoke_http(event) {
                Some(refusal) => Some(refusal),
                None => return Ok(()),
            },
            // From the saved lists. No service is started to answer this.
            "tools/list" if external => Some(json!({"tools":self.listed_tools()})),
            "tools/call" if external && msg.get("id").is_some() => {
                // Accepted calls are answered later, without this area's lock.
                match self.invoke_external(event) {
                    Some(Ok(text)) => Some(super::external_mcp::content(&text, false)),
                    Some(Err(text)) => Some(super::external_mcp::content(&text, true)),
                    None => return Ok(()),
                }
            }
            "tools/list" => {
                // Register once with the private child. Only the enabled tools and formats
                // for an admitted turn reach the actual provider (see relay::dispatch).
                let all = crate::storage::images::Config {
                    supports_jpg: true,
                    supports_gif: true,
                    supports_svg: true,
                    ..Default::default()
                };
                Some(json!({"tools":images::definitions(&all)}))
            }
            "tools/call" if msg.get("id").is_some() => {
                let params = &msg["params"];
                let result = if self.flow_closing || !self.owns_callback(event) {
                    Err(if task {
                        "No matching task turn."
                    } else {
                        "IMAGE_NOT_AUTHORIZED"
                    })
                } else if task {
                    self.invoke_task_tool(params)
                } else {
                    self.invoke_image_tool(params, event)
                };
                let failed = result.is_err();
                let value = result.unwrap_or_else(|code| json!({"error":code,"retry":false}));
                Some(json!({"isError":failed,"content":[{"type":"text","text":value.to_string()}]}))
            }
            _ => None,
        };
        let answer = if let Some(id) = msg.get("id") {
            let rpc = match result {
                Some(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                None => {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported method"}})
                }
            };
            json!({"mcp_response":rpc})
        } else {
            json!({})
        };
        let frame = json!({"type":"control_response","response":{"subtype":"success","request_id":event["request_id"],"response":answer}});
        self.process
            .as_ref()
            .ok_or(Failure::Exited)?
            .input
            .try_send((frame, None))
            .map_err(|_| Failure::Exited)
    }

    fn invoke_image_tool(&mut self, params: &Value, event: &Value) -> Result<Value, &'static str> {
        const DENIED: &str = "IMAGE_NOT_AUTHORIZED";
        if self.state.status != Status::Running
            || self.interrupt.is_some()
            || self.current.is_none()
        {
            return Err(DENIED);
        }
        let binding = self.image_binding.as_ref().ok_or("IMAGE_DISABLED")?;
        let store = self.driver.as_ref().ok_or(DENIED)?;
        let q = self.read_queue(store).map_err(|_| DENIED)?;
        let owner = self.stream.as_ref().ok_or(DENIED)?.owner;
        let head = q.head.ok_or(DENIED)?;
        let item = q.items.first().ok_or(DENIED)?;
        let claim = self
            .queue
            .as_ref()
            .and_then(|q| q.items.first())
            .ok_or(DENIED)?;
        if q.queue_id != binding.scope.queue_id
            || binding.scope.project_id != owner.project_id
            || binding.scope.chat_area != owner.chat_area
            || binding.scope.context_generation != self.state.context_generation
            || item["itemId"] != json!(head)
            || item["itemId"] != claim["itemId"]
            || item["projectId"] != json!(owner.project_id)
            || item["chatArea"] != owner.chat_area.name()
            || item["queueId"] != json!(q.queue_id)
            || item["executionId"] != json!(owner.execution_id)
            || item["revision"] != item["claimedRevision"]
            || item["revision"] != claim["revision"]
            || !matches!(item["state"].as_str(), Some("dispatching" | "running"))
            || !q.submissions.iter().any(|r| {
                r["itemId"] == item["itemId"]
                    && r["submissionId"] == item["submissionId"]
                    && r["execution"] == json!(owner)
            })
        {
            return Err(DENIED);
        }
        let name = params["name"].as_str().ok_or(DENIED)?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        // Both modes require a live, single-use model call. Restricted access also
        // requires the user's exact grant; bypass does not emit can_use_tool.
        if matches!(name, GENERATE | EDIT) {
            let stream = self.stream.as_mut().ok_or(DENIED)?;
            let full = format!("{PREFIX}{name}");
            let call = tool_use_id(params).map_err(|_| DENIED)?;
            if !stream.consume_scoped_image(
                &full,
                &args,
                call,
                CallbackScope::supplied(event, "executionId"),
                CallbackScope::supplied(event, "modelRequestId"),
            ) {
                return Err(DENIED);
            }
        }
        images::call(store, binding, name, args)
    }
}
