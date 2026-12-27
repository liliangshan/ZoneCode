//! Private CLI transport. Each process generation gets a different loopback port and random access token.
//! The renderer never discovers these endpoints. A retry cannot claim an already consumed request.
use super::{Failure, Instance, Status, locked};
use crate::providers::web_search;
use crate::providers::{
    Failure as ProviderFailure, InstructionLayout, ModelRole, ResponseProgress,
};
use ring::{hmac, rand::SystemRandom};
use serde_json::Value;
use std::{
    process::Command,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};
use uuid::Uuid;

mod chat_identity;
mod copies;

type Slot = Weak<Mutex<Instance>>;
/// Never relay credentials, upstream error bodies or private tool arguments.
/// An SDK retry after a rejected response must not open another provider route.
async fn reject(
    out: &mut (impl tokio::io::AsyncWrite + Unpin),
    progress: ResponseProgress,
    reason: &str,
) {
    // After any part of the status line has been accepted it is too late for a
    // second response. Before the blank line it is too early for an SSE event.
    if progress.started() && !progress.headers_complete() {
        return;
    }
    let body = serde_json::json!({"type":"error","error":{"type":"invalid_request_error","message":reason}}).to_string();
    let frame = if progress.headers_complete() {
        format!("\n\nevent: error\ndata: {body}\n\n")
    } else {
        format!(
            "HTTP/1.1 422 Unprocessable Entity\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let _ = out.write_all(frame.as_bytes()).await;
}

/// Closing the owning generation stops the listener and drops all outstanding socket futures.
pub(super) struct Relay {
    shutdown: Option<oneshot::Sender<()>>,
}

impl Drop for Relay {
    /// Signal without joining a worker that may be waiting for the instance lock.
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

/// Use ring's supported constant-time tag verification, not its deprecated
/// byte comparator. Keep only a generation-local verifier in the listener.
struct Identity {
    key: hmac::Key,
    tag: hmac::Tag,
}

impl Identity {
    fn new(token: &str) -> Result<Self, Failure> {
        let key = hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new())
            .map_err(|_| Failure::Spawn)?;
        let tag = hmac::sign(&key, token.as_bytes());
        Ok(Self { key, tag })
    }

    fn accepts(&self, value: &[u8]) -> bool {
        value.len() == uuid::fmt::Hyphenated::LENGTH
            && hmac::verify(&self.key, value, self.tag.as_ref()).is_ok()
    }
}

impl Relay {
    /// Bind synchronously before spawn. Refuse a failed bind rather than using the CLI's default account.
    pub fn start(
        cmd: &mut Command,
        slot: &Arc<Mutex<Instance>>,
        generation: u64,
    ) -> Result<Self, Failure> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|_| Failure::Spawn)?;
        listener.set_nonblocking(true).map_err(|_| Failure::Spawn)?;
        let addr = listener.local_addr().map_err(|_| Failure::Spawn)?;
        let token = Uuid::new_v4().to_string();
        let identity = Arc::new(Identity::new(&token)?);
        cmd.env("ANTHROPIC_BASE_URL", format!("http://{addr}"))
            .env("ANTHROPIC_API_KEY", &token)
            .env("NO_PROXY", "127.0.0.1");
        let weak = Arc::downgrade(slot);
        let (shutdown, mut stop) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| Failure::Spawn)?;
        std::thread::Builder::new().name(format!("cli-transport-{generation}")).spawn(move||{
            runtime.block_on(async move {
                let Ok(listener)=TcpListener::from_std(listener) else{return;};
                let permits=Arc::new(tokio::sync::Semaphore::new(4));
                loop {
                    tokio::select!{biased;
                        _=&mut stop=>break,
                        accepted=listener.accept()=>{
                            let Ok((mut socket,peer))=accepted else {break;};
                            if !peer.ip().is_loopback(){continue;}
                            let Ok(permit)=permits.clone().try_acquire_owned() else{continue;};
                            let identity=identity.clone(); let weak=weak.clone();
                            let owner=weak.upgrade().and_then(|s|locked(&s).state.execution);
                            tokio::spawn(async move {
                                let _permit=permit;
                                if let Some(owner)=owner && owner.generation==generation
                                    && let Ok(Some(body))=tokio::time::timeout(Duration::from_secs(8),read(&mut socket,&identity)).await
                                    && dispatch(&mut socket,weak,owner,body).await {return;}
                                reject(&mut socket, ResponseProgress::default(), "ZC_LOCAL_REQUEST_REJECTED").await;
                            });
                        }
                    }
                }
            });
        }).map_err(|_|Failure::Spawn)?;
        Ok(Self {
            shutdown: Some(shutdown),
        })
    }
}

/// The CLI's feature declarations. Fields in its body depend on them, so they travel as the SDK's own
/// `betas` parameter. Only plain names pass; this header never carries credentials.
fn beta_names(value: &[u8], names: &mut Vec<Value>) {
    let text = std::str::from_utf8(value).unwrap_or_default();
    let plain = |s: &&str| {
        (1..=128).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    names.extend(
        text.split(',')
            .map(str::trim)
            .filter(plain)
            .map(Value::from)
            .take(64usize.saturating_sub(names.len())),
    );
}

/// The product name of the CLI that wrote this request, such as `claude-cli/2.1.352 (external, sdk-cli)`.
fn cli_agent(value: &[u8]) -> Option<&str> {
    std::str::from_utf8(value).ok().filter(|s| {
        s.starts_with("claude-cli/") && s.len() <= 256 && s.bytes().all(|b| matches!(b, 32..=126))
    })
}

/// Accept only one bounded JSON POST. Never proxy arbitrary paths, headers, tunnels, or control frames.
async fn read(socket: &mut TcpStream, identity: &Identity) -> Option<Value> {
    let mut data = Vec::with_capacity(8192);
    let mut part = [0u8; 8192];
    let mut betas = Vec::new();
    let mut agent = None;
    let (offset, length) = loop {
        let count = socket.read(&mut part).await.ok()?;
        if count == 0 {
            return None;
        }
        data.extend_from_slice(&part[..count]);
        let mut headers = [httparse::EMPTY_HEADER; 96];
        let mut req = httparse::Request::new(&mut headers);
        if let httparse::Status::Complete(start) = req.parse(&data).ok()? {
            if start > 32768
                || req.method != Some("POST")
                || req.path?.split('?').next() != Some("/v1/messages")
            {
                return None;
            }
            let mut key = None;
            let mut size = None;
            for field in req.headers.iter() {
                if field.name.eq_ignore_ascii_case("transfer-encoding")
                    || field.name.eq_ignore_ascii_case("origin")
                    || field.name.eq_ignore_ascii_case("authorization")
                    || field.name.eq_ignore_ascii_case("proxy-authorization")
                    || field.name.eq_ignore_ascii_case("cookie")
                {
                    return None;
                }
                if field.name.eq_ignore_ascii_case("x-api-key")
                    && key.replace(field.value).is_some()
                {
                    return None;
                }
                if field.name.eq_ignore_ascii_case("anthropic-beta") {
                    beta_names(field.value, &mut betas);
                }
                if field.name.eq_ignore_ascii_case("user-agent") {
                    agent = cli_agent(field.value).map(str::to_owned);
                }
                if field.name.eq_ignore_ascii_case("content-length") {
                    if size.is_some() {
                        return None;
                    }
                    size = Some(
                        std::str::from_utf8(field.value)
                            .ok()?
                            .parse::<usize>()
                            .ok()?,
                    );
                }
            }
            if !identity.accepts(key?) || !(1..=8 * 1024 * 1024).contains(&size?) {
                return None;
            }
            break (start, size?);
        }
        if data.len() > 32768 {
            return None;
        }
    };
    let n = data.len();
    if n > offset + length {
        return None;
    }
    data.resize(offset + length, 0);
    socket.read_exact(&mut data[n..]).await.ok()?;
    let mut body: Value = serde_json::from_slice(&data[offset..]).ok()?;
    if let Some(fields) = body.as_object_mut() {
        fields.remove("betas");
        if !betas.is_empty() {
            fields.insert("betas".into(), betas.into());
        }
        fields.remove("cliAgent");
        if let Some(agent) = agent {
            fields.insert("cliAgent".into(), agent.into());
        }
    }
    Some(body)
}

/// Each child must consume a real parent Agent prompt exactly once. Tool continuations
/// consume the IDs from that child's own prior answer, not the parent's admission.
#[derive(Default)]
pub(super) struct Agents(Vec<Child>);
struct Child {
    parent_call_id: String,
    main: Uuid,
    // A validated child tool frame can reach the SDK before the final byte.
    // Reserve its ownership now, but do not allow dispatch before flush.
    delivering: Option<Uuid>,
    expected: ChildInput,
}
enum ChildInput {
    Prompt(String),
    Tools(Vec<String>),
    /// WebSearch asks the model itself, once per call.
    Search(String),
}
impl Child {
    fn accepts(&self, req: &crate::providers::BoundRequest, body: &Value) -> bool {
        match &self.expected {
            ChildInput::Tools(ids) => req.accepts_cli(body, Some(ids)),
            ChildInput::Search(query) => web_search::searches(body, query),
            ChildInput::Prompt(prompt) => {
                body["stream"] == true
                    && body["messages"]
                        .as_array()
                        .and_then(|v| v.last())
                        .is_some_and(|m| {
                            let c = &m["content"];
                            m["role"] == "user"
                                && c.as_str()
                                    .or_else(|| c.as_array()?.last()?["text"].as_str())
                                    .is_some_and(|s| {
                                        s == prompt
                                            || s.strip_suffix(prompt)
                                                .is_some_and(|p| p.ends_with('\n'))
                                    })
                        })
            }
        }
    }
}
impl ChildInput {
    fn web(call: &crate::providers::Call) -> Option<Self> {
        let query = call.arguments["query"].as_str()?;
        (call.name == "WebSearch" && !query.trim().is_empty())
            .then(|| Self::Search(query.to_owned()))
    }
    fn is_web(&self) -> bool {
        matches!(self, Self::Search(_))
    }
}
fn agent_tool(name: &str) -> bool {
    matches!(name, "Agent" | "SendMessage" | "ListAgents")
}

pub(crate) fn instruction_layout(
    request: &crate::providers::BoundRequest,
    body: &Value,
    child: bool,
) -> InstructionLayout {
    use crate::storage::Protocol;
    if child || request.identity().2 != ModelRole::Normal || chat_identity::internal(body) {
        return InstructionLayout::Original;
    }
    match request.protocol() {
        Protocol::V1Response => InstructionLayout::Developer,
        Protocol::OpenaiCompatible => InstructionLayout::ChatCompletions,
        Protocol::Anthropic => InstructionLayout::Original,
    }
}

/// The ownership checks see only conversation turns. Keep just the validated
/// reminders and their original indices, never a second copy of the dialogue.
#[derive(Default)]
struct Reminders {
    rows: Vec<(usize, Value)>,
    tool_update: bool,
}

impl Reminders {
    fn take(body: &mut Value) -> Option<Self> {
        let mut reminders = Self::default();
        let rows = body.get_mut("messages")?.as_array_mut()?;
        for (index, row) in rows.iter_mut().enumerate() {
            if row["role"] != "system" {
                continue;
            }
            let mut content = row.get_mut("content")?.take();
            match &mut content {
                Value::String(_) => (),
                Value::Array(parts) => {
                    // A CLI catalogue update may accompany text. It is not a tool
                    // declaration; only the separately filtered tools can be sent.
                    let count = parts.len();
                    parts.retain(|p| p["type"] != "tool_addition");
                    if parts.len() != count {
                        if !parts
                            .iter()
                            .any(|p| p["text"].as_str().is_some_and(|s| !s.trim().is_empty()))
                        {
                            return None;
                        }
                        reminders.tool_update = true;
                    }
                    if !parts
                        .iter()
                        .all(|p| p["type"] == "text" && p["text"].is_string())
                    {
                        return None;
                    }
                }
                _ => return None,
            }
            reminders.rows.push((index, content));
        }
        if !reminders.rows.is_empty() {
            rows.retain(|row| row["role"] != "system");
            if !matches!(
                body["system"],
                Value::Null | Value::String(_) | Value::Array(_)
            ) {
                return None;
            }
        }
        Some(reminders)
    }

    /// Select the wire shape only after resolving the unique owner. The child
    /// shares the parent's bound model, not its instructions or conversation.
    fn place(
        self,
        body: &mut Value,
        request: &crate::providers::BoundRequest,
        child: bool,
    ) -> Option<InstructionLayout> {
        let layout = instruction_layout(request, body, child);
        if layout == InstructionLayout::Developer {
            if !self.rows.is_empty() {
                let turns = body["messages"].as_array_mut()?;
                let mut history = Vec::with_capacity(turns.len() + self.rows.len());
                let mut turns = turns.drain(..);
                let mut next = 0;
                for (index, content) in self.rows {
                    history.extend(turns.by_ref().take(index - next));
                    next = index + 1;
                    // A resumed transcript can contain empty system slots.
                    if !content.as_array().is_some_and(Vec::is_empty) {
                        history.push(serde_json::json!({"role":"system","content":content}));
                    }
                }
                history.extend(turns);
                body["messages"] = Value::Array(history);
            }
        } else if !self.merge(body) {
            return None;
        }
        Some(layout)
    }

    /// Other protocols and internal requests keep their existing system prefix
    /// and move a trailing cache hint to the last user block as before.
    fn merge(self, body: &mut Value) -> bool {
        if self.tool_update {
            return false;
        }
        if self.rows.is_empty() {
            return true;
        }
        let rows = body["messages"].as_array_mut().expect("validated messages");
        let total = rows.len() + self.rows.len();
        let hint = self
            .rows
            .last()
            .filter(|(index, _)| *index + 1 == total)
            .and_then(|(_, parts)| parts.as_array()?.last()?.get("cache_control"))
            .cloned();
        let mut extra = Vec::new();
        for (_, content) in self.rows {
            match content {
                Value::String(s) => extra.push(serde_json::json!({"type":"text","text":s})),
                Value::Array(parts) => extra.extend(parts),
                _ => return false,
            }
        }
        if let Some(hint) = hint
            && let Some(turn) = rows.last_mut().filter(|row| row["role"] == "user")
            && let Some(part) = turn["content"].as_array_mut().and_then(|p| p.last_mut())
            && (part["type"] != "text" || part["text"].as_str().is_some_and(|s| !s.is_empty()))
            && let Some(last) = extra.last_mut().and_then(Value::as_object_mut)
        {
            last.remove("cache_control");
            part["cache_control"] = hint;
        }
        if extra.is_empty() {
            return true;
        }
        let mut system = match body["system"].take() {
            Value::Null => Vec::new(),
            Value::String(s) => vec![serde_json::json!({"type":"text","text":s})],
            Value::Array(parts) => parts,
            _ => return false,
        };
        system.append(&mut extra);
        body["system"] = Value::Array(system);
        true
    }
}

#[cfg(test)]
fn normalize_system(body: &mut Value) -> bool {
    Reminders::take(body).is_some_and(|reminders| reminders.merge(body))
}

/// Resolve under the original slot lock, then release it before DNS, HTTP, or writing any response.
pub(super) async fn dispatch(
    socket: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send),
    weak: Slot,
    owner: super::Execution,
    mut body: Value,
) -> bool {
    let Some(reminders) = Reminders::take(&mut body) else {
        return false;
    };
    crate::mcp::result::hide_paths(&mut body);
    let (request, mut cancel, parent, agents, driver, arrived, conversation, layout, credentials) = {
        let Some(slot) = weak.upgrade() else {
            return false;
        };
        let mut area = locked(&slot);
        if !area.matches(owner) || area.state.status != Status::Running || area.interrupt.is_some()
        {
            return false;
        }
        let Some(request) = area.request.clone() else {
            return false;
        };
        let agents = request.policy().subagents
            && request.identity().2 != crate::providers::ModelRole::Compaction;
        // Resolve the owner before consuming any candidate. A tool result can
        // match both an Agent invocation and the child's own continuation.
        let main = request.accepts_cli(&body, area.continuation.as_deref());
        // One that is still being delivered counts as well, so that its ID stays ambiguous.
        let mut matches = area.agents.0.iter().enumerate().filter(|(_, c)| {
            let web = c.expected.is_web();
            (agents || web) && (!web || c.delivering.is_none()) && c.accepts(&request, &body)
        });
        let child = matches.next().map(|(i, _)| i);
        // Two calls may search for the same words. Each still pays for one request of its own.
        let web = child.is_some_and(|i| area.agents.0[i].expected.is_web());
        if (main && child.is_some()) || (!web && matches.next().is_some()) {
            if let Some(stream) = area.stream.as_mut() {
                stream.flow_review |= stream.has_effect();
            }
            return false;
        }
        let Some(layout) = reminders.place(&mut body, &request, !main) else {
            return false;
        };
        let parent = if main {
            area.request = None;
            area.agents.0.clear();
            if let Some(stream) = area.stream.as_mut() {
                stream.task_calls.clear();
                stream.image_grants.clear();
            }
            None
        } else if let Some(i) = child {
            if area.agents.0[i].delivering.is_some() {
                return false;
            }
            let child = area.agents.0.swap_remove(i);
            Some((child.parent_call_id, child.main))
        } else {
            return false;
        };
        let child = parent.is_some();
        let claim = if child || chat_identity::internal(&body) {
            None
        } else {
            area.credential_claim(owner, request.identity().2)
        };
        let credentials = body
            .get_mut("tools")
            .and_then(Value::as_array_mut)
            .and_then(|tools| super::credentials::filter(tools, claim));
        let task = area
            .queue
            .as_ref()
            .and_then(|q| q.items.first())
            .and_then(super::task_mcp::allowed);
        if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
            tools.retain_mut(|tool| {
                let name = tool["name"].as_str().unwrap_or_default();
                // Child calls have no independent write or billing grant. Do not
                // delegate mutation via shell, another editor or an unknown tool.
                if child && web {
                    return true;
                }
                if child {
                    return matches!(
                        name,
                        "Read"
                            | "Glob"
                            | "Grep"
                            | "WebSearch"
                            | "ToolSearch"
                            | crate::http_tool::NAME
                    );
                }
                if let Some(short) = name.strip_prefix(super::task_mcp::PREFIX) {
                    return request.identity().2 != crate::providers::ModelRole::Compaction
                        && Some(short) == task;
                }
                if name == "Write"
                    && (area.driver.is_none()
                        || request.identity().2 == crate::providers::ModelRole::Compaction)
                {
                    return false;
                }
                if agent_tool(name) {
                    if !agents {
                        return false;
                    }
                    // A detached child cannot own a provider route after the parent settles.
                    let props = tool.pointer_mut("/input_schema/properties");
                    if let Some(props) = props.and_then(Value::as_object_mut) {
                        props.remove("run_in_background");
                    }
                }
                true
            });
        }
        crate::providers::images::refresh(
            &mut body,
            if child {
                None
            } else {
                area.image_binding.as_ref()
            },
        );
        crate::mcp::search::Offer::refresh(
            &mut body,
            area.stream
                .as_ref()
                .filter(|_| !child)
                .and_then(|stream| stream.external.as_ref()),
        );
        let cancel = area
            .stream
            .as_ref()
            .expect("matched stream")
            .cancel
            .subscribe();
        // The built-in browser adds pictures even when no third-party server is connected.
        if let Some(stream) = area.stream.as_mut().filter(|_| !child) {
            stream.image_room = crate::mcp::result::image_room(&body);
            stream.settle_fetches(&body);
        }
        // The CLI goes on with these results, so they are part of the conversation now.
        let arrived = area
            .stream
            .as_ref()
            .filter(|_| !child)
            .map(|stream| stream.arrived_external(&body))
            .unwrap_or_default();
        // A subagent has a history of its own and no third-party tools.
        let conversation = area.conversation().filter(|_| !child);
        let driver = area.driver.clone();
        (
            request,
            cancel,
            parent,
            agents,
            driver,
            arrived,
            conversation,
            layout,
            credentials,
        )
    };
    let mut copies = copies::Copies::new(driver.clone(), owner, &request, parent.is_some());
    let note = driver.and_then(|store| {
        let project = owner.project_id;
        let external =
            crate::mcp::receipts::correct(&store, project, &mut body, &arrived, conversation);
        let private = conversation.and_then(|scope| {
            super::credentials::recovery::correct(
                &store,
                project,
                owner.chat_area,
                scope,
                &mut body,
            )
        });
        match (external, private) {
            (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
            (a, b) => a.or(b),
        }
    });
    let child = parent.is_some();
    let compact = request.identity().2 == crate::providers::ModelRole::Compaction;
    if !child {
        chat_identity::append(&mut body, &request);
        if let Some(note) = note {
            chat_identity::extend(&mut body, note);
        }
    }
    let request_id = Uuid::new_v4();
    let (mut reader, mut writer) = tokio::io::split(socket);
    let mut extra = [0];
    let mut progress = ResponseProgress::default();
    let mut cli_closed = false;
    let mut interrupted = false;
    let result = tokio::select! {biased;
        _=cancel.changed()=>Err(ProviderFailure::Cancelled),
        read=reader.read(&mut extra)=>{
            cli_closed = matches!(read, Ok(0) | Err(_));
            Err(ProviderFailure::Network)
        },
        result=request.relay_with_layout(body,layout,&mut writer,&mut progress, || {
            if let Some(slot)=weak.upgrade(){
                let mut area=locked(&slot);
                if area.matches(owner) && let Some(stream)=area.stream.as_mut() { stream.push(super::stream::Output::CloudFallback); }
            }
        }, |signal| {
            if copies.observe(&signal) {
                return Ok(());
            }
            let slot=weak.upgrade().ok_or(ProviderFailure::Cancelled)?;
            let mut area=locked(&slot);
            if !area.matches(owner) || area.state.status != Status::Running {
                return Err(ProviderFailure::Cancelled);
            }
            if area.interrupt.is_some() {
                interrupted = true;
                return Err(ProviderFailure::Cancelled);
            }
            if let (Some((call,main)), crate::providers::RequestSignal::Completed(answer))=(&parent,&signal)
                && !answer.calls.is_empty() {
                if area.request.is_none() || !area.stream.as_ref().is_some_and(|s|
                    s.trace.call(call)==Some(*main) && s.trace.is_main_output(*main)) {
                    return Err(ProviderFailure::Cancelled);
                }
                let next=ChildInput::Tools(answer.calls.iter().map(|c|c.id.clone()).collect());
                for expected in answer.calls.iter().filter_map(ChildInput::web).chain([next]) {
                    area.agents.0.push(Child {
                        parent_call_id: call.clone(), main:*main, delivering:Some(request_id), expected,
                    });
                }
            }
            if let (Some(parent), crate::providers::RequestSignal::Completed(answer))=(&parent,&signal)
                && let Some(stream)=area.stream.as_mut() {
                stream.http.bind(request_id,Some(parent.clone()),&answer.calls,None);
            }
            let credentials = credentials.as_ref().filter(|claim|
                matches!(signal, crate::providers::RequestSignal::Completed(_)) && area.current_credential_claim(claim));
            let enabled=area.image_binding.is_some();
            let store=area.driver.clone();
            let stream=area.stream.as_mut().ok_or(ProviderFailure::Cancelled)?;
            if !child && let crate::providers::RequestSignal::Completed(answer) = &signal
                && !answer.calls.is_empty() {
                if let Some(store)=store {
                    stream.prepare_writes(&answer.calls,&store)?;
                    if !compact {
                        stream.grant_tasks(request_id, &answer.calls)?;
                        stream.bind_calls(request_id,&answer.calls,&store,enabled,credentials);
                    }
                } else if answer.calls.iter().any(|call| call.name == "Write") {
                    return Err(ProviderFailure::WriteTarget);
                }
            }
            stream.observe_request(owner,request_id,parent.as_ref().map(|(id,_)|id.as_str()),compact,signal);
            Ok(())
        })=>result,
    };
    // Only canonical HTTP status codes may reach a diagnostic or the CLI.
    let result = result.map_err(|error| match error {
        ProviderFailure::Http(n) if !(100..=599).contains(&n) => ProviderFailure::Upstream,
        other => other,
    });
    let failure = result.as_ref().err().copied();
    let mut issue = failure.map(|error| match error {
        ProviderFailure::Http(status) => format!("ZC_HTTP_{status}"),
        ProviderFailure::ToolUnavailable => "ZC_TOOL_UNAVAILABLE".into(),
        ProviderFailure::ToolArguments => "ZC_TOOL_ARGUMENTS".into(),
        ProviderFailure::WriteTarget => "ZC_WRITE_TARGET".into(),
        ProviderFailure::Search => "ZC_SEARCH_UNAVAILABLE: this model service returned no web search. It may not support web search or excluded domains.".into(),
        ProviderFailure::Invalid => "ZC_INVALID_RESPONSE".into(),
        ProviderFailure::Network => "ZC_NETWORK".into(),
        ProviderFailure::TooLarge => "ZC_TOO_LARGE".into(),
        ProviderFailure::Configuration | ProviderFailure::Credential => "ZC_CONFIGURATION".into(),
        ProviderFailure::Upstream => "ZC_UPSTREAM".into(),
        ProviderFailure::Cancelled => "ZC_CANCELLED".into(),
    });
    if let Some(slot) = weak.upgrade() {
        let mut area = locked(&slot);
        if area.matches(owner) {
            // An interrupt can close the local CLI socket before its acknowledgement
            // arrives on stdout. A provider timeout or malformed response is still a loss.
            let stopping = area.interrupt.is_some()
                && (cli_closed || progress.cli_write_failed || interrupted);
            if let Some(stream) = area.stream.as_mut() {
                stream.finish_delivery(request_id, result.is_ok() && !*cancel.borrow());
                if stopping {
                    issue = None;
                    stream.interrupted_relay |= !child;
                }
                if let Some(code) = &issue
                    && !child
                {
                    stream.relay_issue.get_or_insert_with(|| code.clone());
                }
                if let Some(attempt) = &mut stream.summary {
                    match failure {
                        None => attempt.stage = SummaryStage::Boundary,
                        Some(error) => {
                            attempt.failure.get_or_insert(if stopping {
                                ProviderFailure::Cancelled
                            } else {
                                error
                            });
                        }
                    }
                }
                if let Some(error) = failure {
                    let incomplete = stopping
                        || matches!(
                            error,
                            ProviderFailure::Network
                                | ProviderFailure::Invalid
                                | ProviderFailure::TooLarge
                        );
                    stream.fail_request(request_id, incomplete);
                    if !child && !stopping {
                        stream.transport_lost |= incomplete;
                        stream.rejected |= !incomplete;
                    }
                }
            }
            if let Some((call, main)) = parent {
                let delivered = result.is_ok()
                    && !*cancel.borrow()
                    && area.interrupt.is_none()
                    && area.request.is_some()
                    && area.stream.as_ref().is_some_and(|s| {
                        s.trace.call(&call) == Some(main) && s.trace.is_main_output(main)
                    });
                area.agents.0.retain_mut(|candidate| {
                    if candidate.delivering != Some(request_id) {
                        return true;
                    }
                    candidate.delivering = None;
                    delivered && candidate.main == main && candidate.parent_call_id == call
                });
            } else if let Ok(calls) = result
                && !calls.is_empty()
                && area.interrupt.is_none()
                && !*cancel.borrow()
            {
                let next = calls.iter().map(|c| c.id.clone()).collect();
                for call in &calls {
                    if let Some(expected) = ChildInput::web(call) {
                        area.agents.0.push(Child {
                            parent_call_id: call.id.clone(),
                            main: request_id,
                            delivering: None,
                            expected,
                        });
                    }
                }
                if agents {
                    for call in calls
                        .iter()
                        .filter(|c| c.name == "Agent" && c.arguments["run_in_background"] != true)
                    {
                        if let Some(prompt) = call.arguments["prompt"]
                            .as_str()
                            .filter(|p| !p.trim().is_empty())
                        {
                            area.agents.0.push(Child {
                                parent_call_id: call.id.clone(),
                                main: request_id,
                                delivering: None,
                                expected: ChildInput::Prompt(prompt.into()),
                            });
                        }
                    }
                }
                // A grant is published by Completed, never by a successful
                // socket write. The SDK may already have consumed it here.
                area.continuation = Some(next);
                area.request = Some(request);
            }
        }
    }
    if let (Some(code), Some(error)) = (issue, failure) {
        copies.failed(error);
        reject(&mut writer, progress, &code).await;
    }
    true
}

/// Kept only on the original stream. No URL, response data, request identifiers
/// or credentials. Sending denotes an attempted POST, not proof of billing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SummaryStage {
    Local,
    Sending,
    Response,
    Delivery,
    Boundary,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct SummaryAttempt {
    pub protocol: crate::storage::Protocol,
    pub sent: bool,
    pub status: Option<u16>,
    pub stage: SummaryStage,
    pub failure: Option<ProviderFailure>,
}

impl SummaryAttempt {
    pub(super) fn new(protocol: crate::storage::Protocol) -> Self {
        Self {
            protocol,
            sent: false,
            status: None,
            stage: SummaryStage::Local,
            failure: None,
        }
    }

    pub(super) fn verified(&self) -> bool {
        // Completed validates the upstream answer, not the downstream write.
        // Only a fully delivered response can be followed by a CLI boundary.
        self.failure.is_none() && self.stage == SummaryStage::Boundary
    }

    pub(super) fn observe(&mut self, signal: &crate::providers::RequestSignal<'_>) {
        use crate::providers::RequestSignal;
        match signal {
            RequestSignal::Sending => {
                self.sent = true;
                self.stage = SummaryStage::Sending;
            }
            RequestSignal::SummaryStatus(status) => {
                self.status = (100..=599).contains(status).then_some(*status);
                self.stage = SummaryStage::Response;
            }
            RequestSignal::Completed(_) => self.stage = SummaryStage::Delivery,
            _ => {}
        }
    }
}

/// Test-only access to the same admission view used by dispatch. No alternative parser.
#[cfg(test)]
pub(crate) fn admission_view(
    request: &crate::providers::BoundRequest,
    mut body: Value,
    ids: Option<&[String]>,
    child: bool,
) -> Option<(InstructionLayout, Value)> {
    let reminders = Reminders::take(&mut body)?;
    if !request.accepts_cli(&body, ids) {
        return None;
    }
    let layout = reminders.place(&mut body, request, child)?;
    Some((layout, body))
}

#[cfg(test)]
mod compatibility {
    use super::*;
    use serde_json::json;

    // Only the bounded parser sees these synthetic frames. No dispatch or upstream client.
    async fn accepts(headers: &str) -> bool {
        parsed(headers).await.is_some()
    }

    async fn parsed(headers: &str) -> Option<Value> {
        parsed_body(headers, "{}").await
    }

    async fn parsed_body(headers: &str, body: &str) -> Option<Value> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut sender = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut receiver, _) = listener.accept().await.unwrap();
        let token = Uuid::new_v4().to_string();
        let headers = headers
            .replace("{valid}", &token)
            .replace("{other}", &Uuid::nil().to_string());
        let frame = format!(
            "POST /v1/messages?beta=true HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        sender.write_all(frame.as_bytes()).await.unwrap();
        sender.shutdown().await.unwrap();
        let identity = Identity::new(&token).unwrap();
        read(&mut receiver, &identity).await
    }

    #[tokio::test]
    async fn cli_agent_is_derived_only_from_the_checked_http_header() {
        let key = "x-api-key: {valid}\r\n";
        let body = r#"{"cliAgent":"claude-cli/forged"}"#;
        for invalid in [String::new(), "browser/1".into(), "claude-cli/".repeat(32)] {
            let headers = format!("{key}User-Agent: {invalid}\r\n");
            assert_eq!(parsed_body(&headers, body).await, Some(json!({})));
        }
        let headers = format!("{key}User-Agent: claude-cli/2.1.352 (external, sdk-cli)\r\n");
        assert_eq!(
            parsed_body(&headers, body).await,
            Some(json!({"cliAgent":"claude-cli/2.1.352 (external, sdk-cli)"}))
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cli_feature_declarations_are_kept_with_the_body() {
        let key = "x-api-key: {valid}\r\n";
        assert_eq!(parsed(key).await, Some(json!({})));
        let some = format!(
            "{key}Anthropic-Beta: one-2026-01-01, two,,bad name\r\nanthropic-beta: three\r\n"
        );
        assert_eq!(
            parsed(&some).await,
            Some(json!({"betas":["one-2026-01-01","two","three"]}))
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn z32_unique_relay_identity() {
        assert!(accepts("X-Api-Key: {valid}\r\nContent-Type: application/json\r\n").await);
        for headers in [
            "",
            "x-api-key:\r\n",
            "x-api-key: {other}\r\n",
            "x-api-key: {valid}0\r\n",
            "x-api-key: {valid}, {valid}\r\n",
            "x-api-key: {valid}\r\nOrigin: null\r\n",
            "x-api-key: {valid}\r\nTransfer-Encoding: chunked\r\n",
            "x-api-key: {valid}\r\nContent-Length: 2\r\n",
        ] {
            assert!(!accepts(headers).await);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn z32_duplicate_relay_identity() {
        for headers in [
            "x-api-key: {valid}\r\nX-API-Key: {valid}\r\n",
            "x-api-key: {other}\r\nX-Api-Key: {valid}\r\n",
            "X-API-Key: {valid}\r\nx-api-key: {other}\r\n",
            "x-api-key:\r\nx-api-key: {valid}\r\n",
        ] {
            assert!(!accepts(headers).await);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn z32_conflicting_relay_identity() {
        for headers in [
            "Authorization: Bearer {other}\r\nx-api-key: {valid}\r\n",
            "x-api-key: {valid}\r\nAUTHORIZATION: Bearer {valid}\r\n",
            "x-api-key: {valid}\r\nProxy-Authorization: {other}\r\n",
            "Cookie: session={other}\r\nx-api-key: {valid}\r\n",
        ] {
            assert!(!accepts(headers).await);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn z30_vault_listener_serves_peer_and_exits_mid_prompt() {
        use crate::storage::{Area, Store};
        use std::sync::atomic::Ordering::SeqCst;
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&tmp.path().join("profile")).unwrap();
        let dir = tmp.path().join("project");
        std::fs::create_dir(&dir).unwrap();
        let project = store.register(&dir).unwrap().project_id;
        let gate = store.pause_unlock(|s| {
            s.seed_cloud();
        });
        gate.denied.store(true, SeqCst);
        let (request, body) = store.image_turn(project);
        let key = (project, Area::Main);
        let mut slot = Instance::new(key, 1);
        let stream = super::super::stream::Stream::new(key, 1, Uuid::new_v4());
        slot.current = Some(stream.owner.execution_id);
        slot.state.execution = Some(stream.owner);
        slot.state.status = Status::Running;
        slot.stream = Some(stream);
        slot.request = Some(Arc::new(request));
        let slot = Arc::new(Mutex::new(slot));
        // Only inspect the private synthetic endpoint produced by this relay;
        // no CLI or external process is started by this fixture.
        let mut cmd = Command::new("unused");
        let relay = Relay::start(&mut cmd, &slot, 1).unwrap();
        let field = |name: &str| {
            cmd.get_envs()
                .find(|(k, _)| *k == name)
                .unwrap()
                .1
                .unwrap()
                .to_str()
                .unwrap()
        };
        let addr = field("ANTHROPIC_BASE_URL").strip_prefix("http://").unwrap();
        let token = field("ANTHROPIC_API_KEY");
        let send = || async {
            let mut socket = TcpStream::connect(addr).await.unwrap();
            let body = body.to_string();
            let frame = format!(
                "POST /v1/messages HTTP/1.1\r\nx-api-key: {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(frame.as_bytes()).await.unwrap();
            socket
        };
        let mut first = send().await;
        let limit = Duration::from_millis(750);
        tokio::time::timeout(limit, gate.entered.notified())
            .await
            .unwrap();
        let now = std::time::Instant::now();
        // The first dispatch consumed the request. A duplicate must be rejected
        // without waiting for the unlock or obtaining another dispatch permit.
        let mut replay = send().await;
        let mut response = Vec::new();
        let peer = tokio::time::timeout(limit, replay.read_to_end(&mut response)).await;
        let peer_ms = now.elapsed().as_millis();
        let now = std::time::Instant::now();
        drop(relay);
        let closed = tokio::time::timeout(limit, first.read(&mut [0])).await;
        eprintln!(
            "z30_vault listener_peer_ms={peer_ms} exit_ms={}",
            now.elapsed().as_millis()
        );
        gate.release();
        assert_eq!(store.unlock_vault(false), "locked");
        assert!(matches!(peer, Ok(Ok(_))) && response.starts_with(b"HTTP/1.1 422"));
        assert!(matches!(closed, Ok(Ok(0))));
        assert_eq!(gate.reads.load(SeqCst), 1);
        assert!(!gate.expired.load(SeqCst));
    }

    #[test]
    fn resumed_cli_keeps_the_original_turn_and_ignores_only_empty_system_slots() {
        let mut request = json!({"system":"base","messages":[
            {"role":"user","content":"previous"},{"role":"system","content":[]},
            {"role":"assistant","content":"reply"},{"role":"user","content":"continue"},
            {"role":"system","content":[{"type":"text","text":"context","cache_control":{"type":"ephemeral"}}]}
        ]});
        assert!(normalize_system(&mut request));
        assert_eq!(request["messages"].as_array().unwrap().len(), 3);
        assert_eq!(request["messages"][2]["content"], "continue");
        assert_eq!(request["system"][0]["text"], "base");
        assert_eq!(request["system"][1]["cache_control"]["type"], "ephemeral");
        assert!(!normalize_system(
            &mut json!({"messages":[{"role":"system","content":[{"type":"tool_result"}]}]})
        ));
    }

    #[test]
    fn a_trailing_system_row_leaves_its_cache_mark_on_the_turn() {
        let mark = json!({"type":"ephemeral","ttl":"1h"});
        let user = |text: &str| json!({"role":"user","content":[{"type":"text","text":text}]});
        let mut first = json!({"system":[{"type":"text","text":"base"}],"messages":[user("one"),
            {"role":"system","content":[{"type":"text","text":"context","cache_control":mark}]}]});
        let mut second = json!({"system":[{"type":"text","text":"base"}],"messages":[user("one"),
            {"role":"system","content":"context"},{"role":"assistant","content":"reply"},
            {"role":"user","content":[{"type":"text","text":"two","cache_control":mark}]}]});
        assert!(normalize_system(&mut first) && normalize_system(&mut second));
        // Identical shared prefix, one mark in each request, always on the latest turn.
        assert_eq!(first["system"], second["system"]);
        for body in [&first, &second] {
            assert_eq!(body.to_string().matches("cache_control").count(), 1);
            let last = body["messages"].as_array().unwrap().last().unwrap();
            assert_eq!(last["content"][0]["cache_control"], mark);
        }
    }
}
