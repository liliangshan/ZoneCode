//! The built-in `http_fetch`, browser and wake-up tools in one chat area. Only a call of the current model answer starts a
//! request, once, and the area is never held while the network answers.
use super::{
    Instance, Status,
    stream::{CallState, Output, Stream},
};
use crate::{
    browser_tool,
    http_tool::{self, FETCH, NAME},
    providers, wakeup_tool,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use tokio::sync::watch;
use uuid::Uuid;

struct Grant {
    request: Uuid,
    name: String,
    input: Value,
    /// The Agent call and the main request it belongs to, for a call made by a subagent.
    parent: Option<(String, Uuid)>,
    credential: Option<super::credentials::Permit>,
}

struct Flight {
    request: Value,
    rpc: Value,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
pub(super) struct Calls {
    granted: HashMap<String, Grant>,
    spent: HashSet<String>,
    /// A bare SDK callback on a reused pipe cannot disambiguate a repeated credential ID.
    pub(super) credential_ids: HashSet<String>,
    /// Uploads that the user has allowed in a dialog.
    approved: HashSet<String>,
    flights: Vec<Flight>,
    pub(super) fetches: HashMap<String, super::credentials::Flight>,
    /// Remains set across RPC withdrawal and stop. Only a verified continuation can clear it.
    pub(super) unsettled: HashSet<String>,
    pub(super) private_fetches: HashSet<String>,
    pub(super) reports: HashMap<String, super::stream::HttpReport>,
    pub(super) references: Vec<crate::storage::credentials::reference::Lease>,
}

impl Calls {
    pub(super) fn bind(
        &mut self,
        request: Uuid,
        parent: Option<(String, Uuid)>,
        calls: &[providers::Call],
        credentials: Option<&super::credentials::Claim>,
    ) {
        // Pages are shared by the whole area, so a subagent has no browser. It cannot plan messages either.
        for call in calls {
            let credential = http_tool::protected(&call.name, &call.arguments);
            let ordinary = (call.name == NAME && !credential)
                || (parent.is_none()
                    && (browser_tool::owns(&call.name) || wakeup_tool::tool(&call.name).is_some()));
            if !credential && !ordinary && self.credential(&call.id).is_none() {
                continue;
            }
            // Even a disallowed child call may collide with an existing top-level ID.
            if self.spent.contains(&call.id) || self.granted.remove(&call.id).is_some() {
                self.spent.insert(call.id.clone());
                continue;
            }
            let credential = if credential {
                if self.credential_ids.len() >= 4096
                    || !self
                        .credential_ids
                        .insert(crate::storage::digest(call.id.as_bytes()))
                {
                    continue;
                }
                let Some(claim) = credentials.filter(|claim| {
                    parent.is_none()
                        && claim.allows(&call.name)
                        && super::credentials::valid_call(&call.name, &call.arguments)
                }) else {
                    self.spent.insert(call.id.clone());
                    continue;
                };
                Some(super::credentials::Permit::new(claim.clone(), &call.name))
            } else {
                None
            };
            let grant = Grant {
                credential,
                request,
                name: call.name.clone(),
                input: call.arguments.clone(),
                parent: parent.clone(),
            };
            self.granted.insert(call.id.clone(), grant);
        }
    }

    pub(super) fn approve(&mut self, id: &str) {
        self.approved.insert(id.to_owned());
    }
    pub(super) fn approved(&mut self, id: &str) -> bool {
        self.approved.remove(id)
    }

    pub(super) fn clear(&mut self) {
        self.spent.extend(
            self.granted
                .drain()
                .filter_map(|(id, grant)| grant.credential.map(|_| id)),
        );
    }

    pub(super) fn credential_mut(&mut self, id: &str) -> Option<&mut super::credentials::Permit> {
        self.granted.get_mut(id)?.credential.as_mut()
    }

    pub(super) fn credential(&self, id: &str) -> Option<&super::credentials::Permit> {
        self.granted.get(id)?.credential.as_ref()
    }

    pub(super) fn retire_credential(&mut self, id: &str) {
        if self.credential(id).is_some() {
            self.granted.remove(id);
            self.spent.insert(id.to_owned());
        }
    }

    /// The answer with these calls did not reach the CLI completely.
    pub(super) fn revoke(&mut self, request: Uuid) {
        self.fetches.retain(|_, flight| flight.model != request);
        self.granted.retain(|id, grant| {
            let keep = grant.request != request;
            if !keep && grant.credential.is_some() {
                self.spent.insert(id.clone());
            }
            keep
        });
    }

    /// Credential RPC numbers are local to the HTTP server. Never let a browser cancellation
    /// or a matching control string cancel a different credential RPC.
    pub(super) fn withdraw(&mut self, id: &Value, server: Option<&str>) {
        if id.is_null() {
            return;
        }
        if server.is_none_or(|name| name == http_tool::SERVER) {
            self.fetches.retain(|_, f| !f.cancel(id, server.is_some()));
            self.granted.retain(|call, grant| {
                let cancelled = grant
                    .credential
                    .as_ref()
                    .is_some_and(|p| p.cancelled_by(id, server.is_some()));
                if cancelled {
                    self.spent.insert(call.clone());
                }
                !cancelled
            });
        }
        self.flights.retain(|flight| {
            let named = flight.rpc == *id || flight.request == *id;
            if named {
                flight.stop.send_replace(true);
            }
            !named
        });
    }
}

/// Shown like a third-party tool, with ZoneCode itself as the service.
pub(super) fn card(segment: usize, id: &str, name: &str) -> Option<Output> {
    let tool = match browser_tool::tool(name).or_else(|| wakeup_tool::tool(name)) {
        Some(tool) => tool,
        None if name == NAME => FETCH,
        None if name == http_tool::LIST_NAME => http_tool::LIST,
        None if name == http_tool::CREATE_NAME => http_tool::CREATE,
        None if name == http_tool::UPDATE_NAME => http_tool::UPDATE,
        None => return None,
    };
    Some(Output::External {
        segment,
        id: id.to_owned(),
        service: "ZoneCode".into(),
        tool: tool.into(),
        read_only: browser_tool::read_only(tool)
            || matches!(tool, wakeup_tool::LIST | http_tool::LIST),
        state: CallState::Open,
    })
}

impl Stream {
    pub(super) fn credential_grant(
        &self,
        id: &str,
        input: &Value,
    ) -> Option<&super::credentials::Permit> {
        let grant = self.http.granted.get(id)?;
        if !http_tool::protected(&grant.name, input)
            || grant.input != *input
            || grant.parent.is_some()
            || !self.current_call(id, grant.request)
        {
            return None;
        }
        grant.credential.as_ref()
    }

    /// Consume one call. Some(true) means that a subagent made it.
    pub(super) fn take_http(&mut self, id: &str, name: &str, input: &Value) -> Option<bool> {
        let grant = self.http.granted.get(id)?;
        let current = match &grant.parent {
            None => self.current_call(id, grant.request),
            Some((call, main)) => self.current_call(call, *main),
        };
        if grant.credential.is_some() || grant.name != name || grant.input != *input || !current {
            return None;
        }
        let child = grant.parent.is_some();
        self.http.granted.remove(id);
        self.http.spent.insert(id.to_owned());
        Some(child)
    }
}

impl Instance {
    /// A refusal is answered at once. None means that the answer follows.
    pub(super) fn invoke_http(&mut self, event: &Value) -> Option<Value> {
        let browser = event["request"]["server_name"] == browser_tool::SERVER;
        let refuse = |code: &str| {
            Some(if browser {
                super::external_mcp::content(crate::mcp::UNAVAILABLE, true)
            } else {
                http_tool::error(code)
            })
        };
        const DENIED: &str = "HTTP_NOT_AUTHORIZED";
        let message = &event["request"]["message"];
        let params = &message["params"];
        let denied = if event["request"]["server_name"] == http_tool::SERVER
            && params["name"] == FETCH
            && params["arguments"].get("credential").is_some()
        {
            super::credentials::DENIED
        } else {
            DENIED
        };
        if self.flow_closing
            || self.interrupt.is_some()
            || self.state.status != Status::Running
            || !self.owns_callback(event)
        {
            return refuse(denied);
        }
        let tool = params["name"].as_str().unwrap_or_default().to_owned();
        let name = if browser {
            let name = format!("{}{tool}", browser_tool::PREFIX);
            if !browser_tool::owns(&name) {
                return refuse("HTTP_UNKNOWN_TOOL");
            }
            name
        } else if event["request"]["server_name"] == http_tool::SERVER
            && let Some(name) = http_tool::model_name(&tool)
        {
            name.to_owned()
        } else {
            return refuse("HTTP_UNKNOWN_TOOL");
        };
        let Ok(Some(id)) = super::image_mcp::tool_use_id(params) else {
            return refuse(denied);
        };
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if http_tool::protected(&name, &args) {
            return self.invoke_credential(id, &name, &args, event);
        }
        let Some(stream) = self.stream.as_mut() else {
            return refuse(denied);
        };
        let Some(child) = stream.take_http(id, &name, &args) else {
            return refuse(denied);
        };
        if child && http_tool::changes(&args) {
            return Some(http_tool::error("HTTP_SUBAGENT_READ_ONLY"));
        }
        let approved = name == browser_tool::UPLOAD_NAME && stream.approved_upload(id);
        let owner = stream.owner;
        let (project, area) = (owner.project_id, owner.chat_area);
        let (stop, mut stopped) = watch::channel(false);
        let mut ended = stream.cancel.subscribe();
        let (request, rpc) = (event["request_id"].clone(), message["id"].clone());
        let (slot, id) = (self.slot.clone(), id.to_owned());
        let flight = Flight {
            request: request.clone(),
            rpc: rpc.clone(),
            stop,
        };
        let browsers = self.browsers.clone();
        let run = async move {
            if !browser {
                return Ok(http_tool::run(&args).await);
            }
            Err(browsers.call(project, area, &tool, args, approved).await)
        };
        let work = async move {
            let result = tokio::select! {biased;
                _ = ended.wait_for(|end| *end) => return,
                _ = stopped.wait_for(|stop| *stop) => return,
                result = run => result,
            };
            let result =
                result.unwrap_or_else(|output| super::external_mcp::placed(&slot, owner, output));
            let frame = json!({"type":"control_response","response":{"subtype":"success",
                "request_id":request,"response":{"mcp_response":{"jsonrpc":"2.0","id":rpc,"result":result}}}});
            super::external_mcp::deliver(slot, owner, frame, id, CallState::Open).await;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let started = runtime.is_ok_and(|runtime| {
            std::thread::Builder::new()
                .name("http-fetch".into())
                .spawn(move || {
                    runtime.block_on(work);
                    // A name lookup that still runs must not keep this thread.
                    runtime.shutdown_background();
                })
                .is_ok()
        });
        if !started {
            return refuse("HTTP_NETWORK_ERROR");
        }
        stream.http.flights.push(flight);
        None
    }
}
