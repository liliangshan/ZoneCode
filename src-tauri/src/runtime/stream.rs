//! A stream belongs to one admitted turn, not to a window or a process name. No output is executable.
use super::{Failure, Instance, Key, Runtimes, Status, WaitKind, locked, shared::StopGrant};
use crate::storage::Area;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::sync::broadcast;
use uuid::Uuid;

mod controls;
mod progress;
use controls::Pending;
pub use controls::{ControlDecision, ControlReceipt, QuestionReply, Resolution};

/// The client must return the identity it observed before clicking, never just the focused area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Execution {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub generation: u64,
    pub execution_id: Uuid,
}

/// A lost result is a review barrier, not a failed request that can be retried.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnOutcome {
    Succeeded,
    Failed,
    Cancelled,
    Unknown,
}

impl TurnOutcome {
    /// Durable queue spelling used by the existing close and recovery paths.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }
}

/// Only normalized events leave the reader. Never forward stderr, signatures, auth headers or raw diagnostics.
#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Output {
    Text {
        segment: usize,
        delta: String,
    },
    Thinking {
        segment: usize,
        delta: String,
    },
    Tool {
        segment: usize,
        id: String,
        name: String,
        input: Option<Value>,
    },
    ToolResult {
        segment: usize,
        id: String,
        failed: bool,
        content: Value,
    },
    Question {
        request_id: String,
        questions: Value,
    },
    Permission {
        request_id: String,
        name: String,
        input: Value,
    },
    Closed {
        request_id: String,
        resolution: Resolution,
    },
    Usage {
        input: Option<u64>,
        output: Option<u64>,
        cached: Option<u64>,
        cache_write: Option<u64>,
    },
    Request {
        request: super::presentation::RequestView,
    },
    NativeTodos {
        snapshot: super::NativeTodos,
    },
    /// Preserve sequence continuity without replaying stale display content.
    TodoSkipped,
    TaskState {
        phase: super::presentation::Phase,
        elapsed_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        completed_at_ms: Option<u64>,
    },
    FinalParts {
        segments: Vec<usize>,
    },
    CloudFallback,
    /// The enabled third-party tools are too large for this turn's model.
    ToolsOmitted,
    /// What a card shows about a third-party call besides its arguments and result.
    External {
        segment: usize,
        id: String,
        service: String,
        tool: String,
        read_only: bool,
        state: CallState,
    },
    /// Native HTTP evidence only. Never parse a status from an SDK tool_result.
    CredentialHttp {
        id: String,
        report: HttpReport,
    },
    RelayIssue {
        code: String,
    },
    /// The model service did not answer one request at first. Shown while the task runs.
    Retry {
        request: Uuid,
        #[serde(flatten)]
        retry: crate::providers::Retry,
    },
    Compacting,
    Compacted {
        before: Option<u64>,
        after: Option<u64>,
    },
    Terminal {
        outcome: TurnOutcome,
    },
}

/// Sequence numbers are local to one execution; a subscription gets the backlog before new events.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Packet {
    pub owner: Execution,
    pub sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_request_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<super::Activity>,
    pub event: Output,
}

/// A partial block retains its original segment number across repeated aggregate frames.
struct Block {
    segment: usize,
    kind: String,
    value: String,
    id: String,
    name: String,
    published: bool,
}

/// A streamed start reserves the ID, but only a complete argument block can
/// own a result. An ambiguous ID stays ambiguous across later echoes.
#[derive(Clone, Copy)]
enum ToolSlot {
    Collecting,
    Ready(usize),
    Ambiguous,
}

/// Bounded negative evidence follows the reusable SDK pipe, not a grant.
/// Never retain arguments here. Overflow cannot make a formerly ambiguous
/// callback unique. An explicit verified request still scopes the search.
#[derive(Default)]
pub(super) struct ImageHistory {
    origins: HashMap<String, ImageOrigin>,
    saturated: bool,
}

// Keep the narrowest scope in which a callback is still ambiguous. Removing
// a permission changes none of these facts about the original model answer.
struct ImageOrigin {
    execution: Uuid,
    request: Uuid,
    multiple_executions: bool,
    multiple_in_execution: bool,
    multiple_in_request: bool,
}
impl ImageHistory {
    fn key(name: &str, input: &Value, call: Option<&str>) -> String {
        let mut data = json!([name, input, call]);
        data.sort_all_objects();
        crate::storage::digest(data.to_string().as_bytes())
    }
    fn record(&mut self, owner: Uuid, request: Uuid, call: &crate::providers::Call) {
        for id in [None, Some(call.id.as_str())] {
            let key = Self::key(&call.name, &call.arguments, id);
            if let Some(origin) = self.origins.get_mut(&key) {
                let same_execution = origin.execution == owner;
                origin.multiple_executions |= !same_execution;
                origin.multiple_in_execution = same_execution;
                origin.multiple_in_request = same_execution && origin.request == request;
                origin.execution = owner;
                origin.request = request;
            } else if self.origins.len() < 4096 {
                self.origins.insert(
                    key,
                    ImageOrigin {
                        execution: owner,
                        request,
                        multiple_executions: false,
                        multiple_in_execution: false,
                        multiple_in_request: false,
                    },
                );
            } else {
                self.saturated = true;
            }
        }
    }
    fn unique(
        &self,
        grant: &ImageGrant,
        call: Option<&str>,
        owner: Uuid,
        explicit_execution: bool,
        explicit_model: bool,
    ) -> bool {
        // The provider decoder enforces distinct IDs within a single answer.
        // Only this exact pair needs no compatibility lookup, even at capacity.
        if explicit_model && call.is_some() {
            return true;
        }
        !self.saturated
            && self
                .origins
                .get(&Self::key(&grant.name, &grant.input, call))
                .is_some_and(|origin| {
                    origin.execution == owner
                        && origin.request == grant.request
                        && !origin.multiple_in_request
                        && (explicit_model
                            || (!origin.multiple_in_execution
                                && (!origin.multiple_executions || explicit_execution)))
                })
    }
}

/// The provider, not the CLI echo or the permission reply, defines a billable call.
/// Kept only on its execution's stream; old approvals cannot recreate a retired entry.
pub(super) struct ImageGrant {
    request: Uuid,
    name: String,
    input: Value,
    approved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CallState {
    /// The result decides.
    Open,
    /// All places are taken by other calls.
    Waiting,
    /// Never sent to the service.
    NotRun,
    /// Sent, without a result that reached the conversation.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HttpStage {
    NotSent,
    Received,
    Withheld,
    Unknown,
    Undelivered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HttpReport {
    pub stage: HttpStage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

/// What a consumed call leads to.
pub(super) enum Taken {
    Run(crate::mcp::catalog::Target, Value),
    /// Nothing is started: a search result, or why the call is refused.
    Answer(Result<String, String>),
}

/// A call that the manager is working on.
pub(super) struct ExternalFlight {
    pub(super) flight: std::sync::Arc<crate::mcp::manager::Flight>,
    /// The two names under which the CLI can withdraw it.
    pub(super) request: Value,
    pub(super) rpc: Value,
}

/// One tool call of the validated main answer. It can start at most one external request.
pub(super) struct ExternalCall {
    request: Uuid,
    name: String,
    input: Value,
}

/// The journal is bounded and discarded on the next accepted execution. Lagging readers never stall stdout.
pub(super) struct Stream {
    pub owner: Execution,
    pub(super) clock: Option<super::timing::TaskClock>,
    pub(super) trace: super::presentation::Trace,
    pub(super) todos: super::todos::Pending,
    todo_ids: HashSet<String>,
    pub(super) events: Vec<Arc<Packet>>,
    tx: broadcast::Sender<Arc<Packet>>,
    // A view lease revokes only the former display subscription, never the turn.
    view_epoch: tokio::sync::watch::Sender<u64>,
    bytes: usize,
    message: String,
    frame_ids: HashSet<Uuid>,
    replay: HashMap<(String, u64), usize>,
    blocks: HashMap<(String, u64), Block>,
    // Bare tool_result IDs can settle a segment only while unique. Reuse
    // still creates a separate parse block for each request/message/index.
    tools: HashMap<String, ToolSlot>,
    sensitive_calls: HashSet<String>,
    results: HashSet<String>,
    controls: HashMap<String, Pending>,
    /// The policy of this turn can authorize edits without a separate prompt.
    captures: HashMap<String, crate::storage::files::Capture>,
    seen: HashSet<String>,
    pub(super) full_access: bool,
    pub(super) image_history: ImageHistory,
    pub(super) image_grants: HashMap<String, ImageGrant>,
    /// The third-party tools of this turn. Later changes apply to the next one.
    pub(super) external: Option<crate::mcp::search::Offer>,
    /// Bytes of images that third-party results may still add, from the latest request.
    pub(super) image_room: usize,
    // Only locally verified, bounded document operations from the current main answer.
    remote_calls: HashMap<String, (Uuid, String)>,
    // Set only after the shared head's pipe flush is durably recorded.
    pub(super) shared_written: bool,
    // Verified main-answer call IDs and a fixed vocabulary, never external names or arguments.
    progress: Vec<(Uuid, String, &'static str)>,
    external_calls: HashMap<String, ExternalCall>,
    external_spent: HashSet<String>,
    external_flights: HashMap<String, ExternalFlight>,
    /// A call was sent whose result nobody knows.
    external_unknown: bool,
    /// Real results handed to the CLI in this turn.
    external_answered: HashSet<String>,
    /// Segment and full tool name of a card, also if it was called through `call_tool`.
    external_cards: HashMap<String, (usize, String)>,
    pub(super) image_spent: HashSet<String>,
    pub(super) http: super::http_mcp::Calls,
    pub(super) fill: Option<super::credentials::Fill>,
    private_calls: HashSet<String>,
    pub(super) task_calls: Vec<(Uuid, crate::providers::Call)>,
    pub(super) task_delivery: Option<Uuid>,
    pub(super) task_spent: HashSet<String>,
    pub(super) flow_effect: bool,
    pub(super) flow_review: bool,
    usage: [Option<u64>; 4],
    /// Last API message including cache reads and creation. Result totals are used only as a single-call fallback.
    pub(super) context_tokens: Option<u64>,
    /// A queued shared stop is not an interrupt until the original writer accepts its grant.
    pending_stop: Option<(
        Uuid,
        std::sync::Weak<StopGrant>,
        tokio::sync::oneshot::Sender<()>,
    )>,
    pub outcome: Option<TurnOutcome>,
    pub interrupted: bool,
    // The CLI closed its model transfer while stopping. Only its terminal can confirm why.
    pub(super) interrupted_relay: bool,
    pub transport_lost: bool,
    pub rejected: bool,
    pub(super) relay_issue: Option<String>,
    pub(super) summary: Option<super::relay::SummaryAttempt>,
    pub cancel: tokio::sync::watch::Sender<bool>,
}

/// Require a nonempty identifier without interpreting it as a path or command.
fn id(value: &Value) -> Result<&str, Failure> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1024)
        .ok_or(Failure::Protocol)
}

/// Accept the SDK's text or structured text/image result, not arbitrary JSON.
/// Image bytes are neither decoded nor retained here for authorization.
fn valid_result_content(content: &Value) -> bool {
    content.is_string()
        || content.as_array().is_some_and(|blocks| {
            blocks.iter().all(|block| match block["type"].as_str() {
                Some("text") => block["text"].is_string(),
                Some("image") => {
                    let source = &block["source"];
                    match source["type"].as_str() {
                        Some("url") => source["url"]
                            .as_str()
                            .is_some_and(|s| s.starts_with("https://")),
                        Some("base64") => {
                            matches!(
                                source["media_type"].as_str(),
                                Some("image/png" | "image/jpeg" | "image/webp" | "image/gif")
                            ) && source["data"].as_str().is_some_and(|s| !s.is_empty())
                        }
                        _ => false,
                    }
                }
                _ => false,
            })
        })
}

impl Stream {
    /// Allocate cancellation and publication channels only after the exact queue head is admitted.
    pub fn new(key: Key, generation: u64, execution_id: Uuid) -> Self {
        Self {
            owner: Execution {
                project_id: key.0,
                chat_area: key.1,
                generation,
                execution_id,
            },
            clock: None,
            trace: super::presentation::Trace::default(),
            todos: Default::default(),
            todo_ids: HashSet::new(),
            tx: broadcast::channel(512).0,
            view_epoch: tokio::sync::watch::channel(0).0,
            events: Vec::new(),
            bytes: 0,
            message: String::new(),
            frame_ids: HashSet::new(),
            replay: HashMap::new(),
            blocks: HashMap::new(),
            tools: HashMap::new(),
            sensitive_calls: HashSet::new(),
            task_delivery: None,
            results: HashSet::new(),
            controls: HashMap::new(),
            captures: HashMap::new(),
            seen: HashSet::new(),
            full_access: false,
            image_history: Default::default(),
            image_grants: HashMap::new(),
            external: None,
            image_room: 0,
            remote_calls: HashMap::new(),
            shared_written: false,
            progress: Vec::new(),
            external_calls: HashMap::new(),
            external_spent: HashSet::new(),
            external_flights: HashMap::new(),
            external_unknown: false,
            external_answered: HashSet::new(),
            external_cards: HashMap::new(),
            http: Default::default(),
            fill: None,
            private_calls: Default::default(),
            image_spent: HashSet::new(),
            task_calls: Vec::new(),
            task_spent: HashSet::new(),
            flow_effect: false,
            flow_review: false,
            usage: [None; 4],
            context_tokens: None,
            pending_stop: None,
            outcome: None,
            interrupted: false,
            interrupted_relay: false,
            transport_lost: false,
            rejected: false,
            relay_issue: None,
            summary: None,
            cancel: tokio::sync::watch::channel(false).0,
        }
    }

    /// Publish in stdout order, including the last delta before terminal. No receiver is required.
    pub(super) fn push(&mut self, mut event: Output) {
        let request = self.trace.attribution(&self.message, &event);
        if let Output::Tool {
            id,
            segment,
            input: Some(_),
            ..
        } = &event
            && let Some(slot @ ToolSlot::Collecting) = self.tools.get_mut(id)
        {
            *slot = ToolSlot::Ready(*segment);
        }
        // Use the native echo as evidence, never publish its private body.
        match &mut event {
            Output::Tool {
                id,
                name,
                segment,
                input,
            } if name == "TodoWrite" => {
                self.todo_ids.insert(id.clone());
                if let Some(args) = input.take() {
                    self.todos.echo(id, request, *segment, &args);
                    return; // The summary was emitted at the beginning of this block.
                }
            }
            Output::Tool {
                name,
                input: Some(args),
                ..
            } if name == crate::http_tool::LIST_NAME && !super::credentials::valid(args) => {
                *args = Value::Null;
            }
            Output::Tool {
                id, name, input, ..
            } if name == crate::http_tool::CREATE_NAME || name == crate::http_tool::UPDATE_NAME => {
                self.private_calls.insert(id.clone());
                // Keep the initial input-less call: task review and timing rely on that event.
                if input.as_ref().is_some_and(|v| {
                    name == crate::http_tool::UPDATE_NAME || v.get("reference").is_some()
                }) {
                    *input = Some(json!({"automatic":true}));
                } else if input.is_some() {
                    return;
                }
            }
            Output::Tool {
                id,
                name,
                input: Some(args),
                ..
            } if name == crate::http_tool::NAME && crate::http_tool::protected(name, args) => {
                self.private_calls.insert(id.clone());
                self.http.private_fetches.insert(id.clone());
                *args = Value::Null;
            }
            Output::ToolResult { id, content, .. } if self.private_calls.contains(id) => {
                if self.http.private_fetches.contains(id) && !self.http.reports.contains_key(id) {
                    let stage = if self.http.unsettled.contains(id) {
                        HttpStage::Unknown
                    } else {
                        HttpStage::NotSent
                    };
                    self.report_http(
                        id,
                        HttpReport {
                            stage,
                            status: None,
                        },
                    );
                }
                *content = Value::Null;
            }
            Output::ToolResult { id, content, .. } if self.todo_ids.contains(id) => {
                *content = Value::Null
            }
            _ => {}
        }
        self.push_scoped(event, request);
    }

    fn push_scoped(&mut self, event: Output, model_request_id: Option<Uuid>) {
        let control = matches!(
            event,
            Output::Question { .. } | Output::Permission { .. } | Output::Closed { .. }
        );
        let waiting = control.then(|| self.wait_kind()).flatten();
        let output = model_request_id.is_some_and(|id| self.trace.is_main_output(id))
            && self.outcome.is_none()
            && self.relay_issue.is_none()
            && !self.rejected
            && !self.transport_lost
            && !self.interrupted
            && match &event {
                Output::Text { delta, .. } => !delta.trim().is_empty(),
                Output::Thinking { delta, .. } => {
                    !delta.trim().is_empty()
                        && model_request_id
                            .is_some_and(|id| self.trace.public_summaries.contains(&id))
                }
                // The validated relay has already registered the call. Its argument
                // patch and the tool result are not new model output.
                Output::Tool { input: None, .. } => true,
                _ => false,
            };
        let activity = self.clock.as_mut().and_then(|clock| {
            if output {
                return clock.response();
            }
            if control {
                clock.wait(waiting);
                return Some(clock.snapshot());
            }
            if matches!(event, Output::Terminal { .. }) {
                return Some(clock.snapshot());
            }
            None
        });
        let packet = Arc::new(Packet {
            owner: self.owner,
            activity,
            model_request_id,
            sequence: self.events.len() as u64 + 1,
            event,
        });
        self.events.push(packet.clone());
        let _ = self.tx.send(packet);
    }

    pub(super) fn issue_for(&self, outcome: TurnOutcome) -> Option<&str> {
        match outcome {
            TurnOutcome::Failed | TurnOutcome::Unknown => self.relay_issue.as_deref(),
            _ => None,
        }
    }

    /// End once. Dropping the provider transfer cannot independently create a successful result.
    pub fn finish(&mut self, outcome: TurnOutcome) {
        if self.outcome.is_some() {
            return;
        }
        if let Some(clock) = &mut self.clock {
            clock.stop();
        }
        self.report_outstanding_http();
        self.stop_external();
        self.outcome = Some(outcome);
        self.pending_stop.take();
        self.task_calls.clear();
        self.task_delivery = None;
        self.image_grants.clear();
        self.remote_calls.clear();
        self.progress.clear();
        self.external_calls.clear();
        self.fill.take();
        self.http.clear();
        self.http.fetches.clear();
        self.http.references.clear();
        self.cancel.send_replace(true);
        for (request_id, pending) in std::mem::take(&mut self.controls) {
            if pending.automatic() {
                continue;
            }
            self.push(Output::Closed {
                request_id,
                resolution: if outcome == TurnOutcome::Cancelled {
                    Resolution::Cancelled
                } else {
                    Resolution::Expired
                },
            });
        }
        if let Some(code) = self.issue_for(outcome) {
            self.push(Output::RelayIssue {
                code: code.to_owned(),
            });
        }
        self.push(Output::Terminal { outcome });
    }

    /// The SDK has no request ID on a task callback. A second request must
    /// never make a spent or ambiguous bare tool ID usable again.
    pub(super) fn grant_tasks(
        &mut self,
        request: Uuid,
        calls: &[crate::providers::Call],
    ) -> Result<(), crate::providers::Failure> {
        use crate::providers::Failure as Rejection;
        if !self.trace.open_main(request)
            || self.task_delivery.is_some()
            || self.outcome.is_some()
            || self.interrupted
            || self.transport_lost
            || self.rejected
        {
            return Err(Rejection::Cancelled);
        }
        let mut grants = Vec::new();
        for call in calls {
            let task = call.name.starts_with(super::task_mcp::PREFIX);
            let sensitive = task || !super::task_mcp::read_only(&call.name);
            if (self.trace.has_call(&call.id)
                || self.tools.contains_key(&call.id)
                || self.task_spent.contains(&call.id))
                && (sensitive || self.sensitive_calls.contains(&call.id))
            {
                self.flow_review = true;
                return Err(Rejection::ToolArguments);
            }
            if sensitive {
                self.sensitive_calls.insert(call.id.clone());
            }
            if task {
                grants.push((
                    request,
                    crate::providers::Call {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        arguments: call.arguments.clone(),
                    },
                ));
            }
        }
        if !grants.is_empty() {
            self.task_delivery = Some(request);
        }
        self.task_calls = grants;
        Ok(())
    }

    /// Retire an unconsumed grant on a broken write; a proposal alone is
    /// not sufficient to advance the task if the tail never reached the SDK.
    pub(super) fn finish_delivery(&mut self, request: Uuid, delivered: bool) {
        if self.task_delivery == Some(request) {
            self.task_delivery = None;
            if !delivered {
                self.flow_review = true;
            }
        }
        if let Some(fill) = self.fill.as_ref()
            && fill.model_request() == request
            && !delivered
        {
            self.fill.take();
        }
        if !delivered {
            self.http.revoke(request);
            self.task_calls.retain(|(owner, _)| *owner != request);
            if self.trace.latest_main() == Some(request) {
                self.image_grants.clear();
                self.remote_calls.clear();
                self.progress.clear();
                self.external_calls.clear();
            }
        }
    }

    fn ambiguous_tool(&self, id: &str) -> bool {
        self.trace.ambiguous_call(id) || matches!(self.tools.get(id), Some(ToolSlot::Ambiguous))
    }

    /// A Write may run without a permission frame, so its file is captured before the call can
    /// reach the CLI. The capture serves the list of changes only: whether a file may be written
    /// is decided by the CLI and its permission mode, as for Edit and Bash.
    pub(super) fn prepare_writes(
        &mut self,
        calls: &[crate::providers::Call],
        store: &crate::storage::Store,
    ) -> Result<(), crate::providers::Failure> {
        let writes: Vec<_> = calls.iter().filter(|c| c.name == "Write").collect();
        let mut prepared = Vec::new();
        for call in &writes {
            // This preflight runs before grant_tasks, so a conflicting Write
            // must establish the same review barrier even if it stops here.
            if self.trace.has_call(&call.id)
                || self.results.contains(&call.id)
                || self.tools.contains_key(&call.id)
                || self.captures.contains_key(&call.id)
            {
                self.flow_review = true;
                self.captures.remove(&call.id);
                return Err(crate::providers::Failure::ToolArguments);
            }
            // Two writes to one file have no single version to go back to.
            let path = &call.arguments["file_path"];
            let single = writes
                .iter()
                .filter(|other| other.arguments["file_path"] == *path)
                .count()
                == 1;
            if single
                && self.captures.len() + prepared.len() < 8
                && let Ok(before) =
                    store.capture_file(self.owner.project_id, "Write", &call.arguments)
            {
                prepared.push((call.id.clone(), before));
            }
        }
        self.captures.extend(prepared);
        Ok(())
    }

    pub(super) fn has_effect(&self) -> bool {
        self.flow_effect || !self.image_spent.is_empty()
    }

    /// Only the validated main answer can create an image candidate. A restricted
    /// candidate still needs a matching approval flushed on the original pipe.
    pub(super) fn bind_calls(
        &mut self,
        request: Uuid,
        calls: &[crate::providers::Call],
        store: &crate::storage::Store,
        images_enabled: bool,
        credentials: Option<&super::credentials::Claim>,
    ) {
        use crate::providers::images::{EDIT, GENERATE, PREFIX};
        if !self.trace.open_main(request) {
            return;
        }
        self.image_grants.clear();
        self.remote_calls.clear();
        self.bind_progress(request, calls);
        self.external_calls.clear();
        self.http.clear();
        self.http.bind(
            request,
            None,
            calls,
            credentials.filter(|claim| claim.owner == self.owner),
        );
        for call in calls {
            if matches!(call.name.as_str(), "Read" | "Write") && calls.len() <= 32 {
                let fingerprint =
                    super::shared::approvals::fingerprint(&call.name, &call.arguments);
                if self
                    .remote_calls
                    .insert(call.id.clone(), (request, fingerprint))
                    .is_some()
                {
                    // A repeated call ID can never be the unique operation being approved.
                    self.remote_calls
                        .insert(call.id.clone(), (Uuid::nil(), String::new()));
                }
            }
            if matches!(
                call.name.as_str(),
                crate::http_tool::NAME | crate::http_tool::UPDATE_NAME
            ) && let Some(permit) = self.http.credential_mut(&call.id)
            {
                permit.bind_selection(store, &call.arguments);
            }
            if let Some((_, input)) = self
                .external
                .as_ref()
                .and_then(|offer| offer.resolve(&call.name, &call.arguments))
                && !self.external_spent.contains(&call.id)
                && !self.results.contains(&call.id)
            {
                self.external_calls.insert(
                    call.id.clone(),
                    ExternalCall {
                        request,
                        name: call.name.clone(),
                        input,
                    },
                );
            }
            self.flow_effect |= super::task_mcp::effect_by_name(&call.name);
            if images_enabled && matches!(call.name.strip_prefix(PREFIX), Some(GENERATE | EDIT)) {
                self.image_history
                    .record(self.owner.execution_id, request, call);
                if self.image_spent.contains(&call.id) || self.results.contains(&call.id) {
                    continue;
                }
                self.image_grants.insert(
                    call.id.clone(),
                    ImageGrant {
                        request,
                        name: call.name.clone(),
                        input: call.arguments.clone(),
                        approved: self.full_access,
                    },
                );
            }
            // acceptEdits and bypass can both perform a project edit without can_use_tool.
            // Capture before delivery; observe_files still requires an exact success result.
            if call.name == "Edit"
                && self.captures.len() < 8
                && !self.results.contains(&call.id)
                && let Ok(before) =
                    store.capture_file(self.owner.project_id, &call.name, &call.arguments)
            {
                self.captures.insert(call.id.clone(), before);
            }
        }
    }

    /// The call exists in the current answer, unchanged, and has not been used.
    pub(super) fn matches_external(&self, id: &str, name: &str, args: &Value) -> bool {
        let Some((_, input)) = self
            .external
            .as_ref()
            .and_then(|offer| offer.resolve(name, args))
        else {
            return false;
        };
        self.external_calls.get(id).is_some_and(|call| {
            call.name == name
                && call.input == input
                && !self.external_spent.contains(id)
                && self.current_call(id, call.request)
        })
    }

    /// Consume a call. The same ID can never be taken again, whatever happens next.
    pub(super) fn take_external(&mut self, id: &str, name: &str, args: &Value) -> Option<Taken> {
        if !self.matches_external(id, name, args) {
            return None;
        }
        let call = self.external_calls.remove(id)?;
        self.external_spent.insert(id.to_owned());
        let offer = self.external.as_ref()?;
        Some(match offer.resolve(name, args)?.0 {
            crate::mcp::search::Wanted::Find => Taken::Answer(offer.find(&call.input)),
            crate::mcp::search::Wanted::Nothing => Taken::Answer(Err(
                "Not run. There is no such tool. Search with find_tools and use the exact tool_name."
                    .into(),
            )),
            crate::mcp::search::Wanted::Tool(entry) => match offer.known(entry) {
                Err(reason) => Taken::Answer(Err(reason)),
                Ok(()) => match entry.check(&call.input) {
                    Ok(()) => Taken::Run(entry.target.clone(), call.input),
                    Err(reason) => Taken::Answer(Err(format!(
                        "Not run. The arguments are not valid. {reason}"
                    ))),
                },
            },
        })
    }

    pub(super) fn begin_external(&mut self, id: &str, flight: ExternalFlight) {
        self.external_flights.insert(id.to_owned(), flight);
        self.mark_external(id, CallState::Open);
    }

    pub(super) fn wait_external(&mut self, id: &str, waiting: bool) {
        if self.external_flights.contains_key(id) {
            self.mark_external(
                id,
                if waiting {
                    CallState::Waiting
                } else {
                    CallState::Open
                },
            );
        }
    }

    /// Calls of this turn that are not lost: running, or answered while the turn goes on.
    pub(super) fn active_external(&self) -> Vec<String> {
        let running = self.external_flights.keys();
        let answered = self.external_answered.iter();
        if self.outcome.is_some() {
            return Vec::new();
        }
        running.chain(answered).cloned().collect()
    }

    /// The answer has been handed to the CLI. `Open` stands for a real result.
    pub(super) fn end_external(&mut self, id: &str, state: CallState) {
        if self.external_flights.remove(id).is_none() {
            return;
        }
        if state == CallState::Open {
            self.external_answered.insert(id.to_owned());
            // Sent and answered. Only the service can say that it changed nothing.
            let cards = &self.external_cards;
            let entry = cards.get(id).and_then(|(_, name)| {
                let offer = self.external.as_ref()?;
                offer.catalog.find(name)
            });
            self.flow_effect |= entry.is_none_or(|entry| !entry.read_only);
        } else {
            self.mark_external(id, state);
        }
    }

    /// The user has to look at the actual state before a workflow goes on by itself. This does
    /// not hold up an ordinary message, whose next step is the user's anyway.
    pub(super) fn external_uncertain(&self) -> bool {
        self.external_unknown || !self.external_flights.is_empty()
    }

    pub(super) fn mark_external(&mut self, id: &str, state: CallState) {
        self.external_unknown |= state == CallState::Unknown;
        let Some((segment, name)) = self.external_cards.get(id) else {
            return;
        };
        let (segment, offer) = (*segment, self.external.as_ref());
        let Some(entry) = offer.and_then(|offer| offer.catalog.find(name)) else {
            return;
        };
        let event = Output::External {
            segment,
            id: id.to_owned(),
            service: entry.target.label.clone(),
            tool: entry.target.tool.clone(),
            read_only: entry.read_only,
            state,
        };
        self.push(event);
    }

    /// The CLI withdrew one call. Its turn may go on.
    pub(super) fn withdraw_external(&mut self, matches: impl Fn(&ExternalFlight) -> bool) {
        let ids: Vec<_> = self
            .external_flights
            .iter()
            .filter(|(_, flight)| matches(flight))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            let Some(call) = self.external_flights.remove(&id) else {
                continue;
            };
            let state = if call.flight.cancel() {
                CallState::Unknown
            } else {
                CallState::NotRun
            };
            self.mark_external(&id, state);
        }
    }

    fn stop_external(&mut self) {
        self.remote_calls.clear();
        self.progress.clear();
        self.external_calls.clear();
        self.withdraw_external(|_| true);
    }

    /// Results in this request that came from a service and not from the CLI.
    pub(super) fn arrived_external(&self, body: &Value) -> HashSet<String> {
        if self.external_answered.is_empty() {
            return HashSet::new();
        }
        crate::mcp::receipts::answered(body)
            .filter(|id| self.external_answered.contains(*id))
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn spent_external(&self, id: &str) -> bool {
        self.external_spent.contains(id)
    }

    fn current_image_call(&self, id: &str, grant: &ImageGrant) -> bool {
        !self.image_spent.contains(id) && self.current_call(id, grant.request)
    }

    pub(super) fn current_call(&self, id: &str, request: Uuid) -> bool {
        self.outcome.is_none()
            && !self.transport_lost
            && !self.interrupted
            && !self.rejected
            && !self.trace.conflict
            && !self.ambiguous_tool(id)
            && !self.results.contains(id)
            && self.trace.call(id) == Some(request)
            && self.trace.is_main_output(request)
    }

    fn matches_image_call(&self, id: &str, name: &str, args: &Value) -> bool {
        self.image_grants.get(id).is_some_and(|grant| {
            grant.name == name && grant.input == *args && self.current_image_call(id, grant)
        })
    }

    #[cfg(test)]
    pub(super) fn consume_image_call(
        &mut self,
        name: &str,
        args: &Value,
        call: Option<&str>,
    ) -> bool {
        self.consume_scoped_image(name, args, call, false, false)
    }
    pub(super) fn consume_scoped_image(
        &mut self,
        name: &str,
        args: &Value,
        call: Option<&str>,
        explicit_execution: bool,
        explicit_model: bool,
    ) -> bool {
        let mut matches = self.image_grants.iter().filter(|(id, grant)| {
            call.is_none_or(|expected| expected == id.as_str())
                && grant.name == name
                && grant.input == *args
        });
        let Some((id, grant)) = matches.next() else {
            return false;
        };
        // Determine uniqueness before checking consent: a replay without an ID
        // must not select another identical call after the first one was spent.
        if matches.next().is_some()
            || !grant.approved
            || !self.current_image_call(id, grant)
            || !self.image_history.unique(
                grant,
                call,
                self.owner.execution_id,
                explicit_execution,
                explicit_model,
            )
        {
            return false;
        }
        self.image_spent.insert(id.clone())
    }

    /// Pair successful, top-level CLI tool results with a single authorized capture. A failed or
    /// mismatched result, model text, or terminal alone can never create a change or grant undo.
    pub(super) fn observe_files(&mut self, from: usize, store: &crate::storage::Store) {
        for packet in &self.events[from..] {
            if let Output::ToolResult { id, failed, .. } = &packet.event
                && let Some(capture) = self.captures.remove(id)
                && !failed
            {
                // A missing snapshot affects only the inspector, never the outcome of the turn.
                let _ = store.record_file(self.owner, capture);
            }
        }
    }

    /// The normalized provider snapshot wins; only an identified SDK message may
    /// fill a missing counter. Result totals are a distinct legacy fallback.
    fn usage(&mut self, value: &Value, total: bool) {
        if !value.is_object() {
            return;
        }
        let mut next = [None; 4];
        for (i, key) in [
            "input_tokens",
            "output_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .iter()
        .enumerate()
        {
            if let Some(n) = value[key].as_u64().filter(|n| *n <= 9_007_199_254_740_991) {
                next[i] = Some(n);
            }
        }
        if next.iter().all(Option::is_none) {
            return;
        }
        if !self.trace.requests.is_empty() {
            if !total {
                let [input, output, cached, cache_write] = next;
                if let Some(row) = self.trace.sdk_usage(
                    &self.message,
                    crate::providers::Usage {
                        input,
                        output,
                        cached,
                        cache_write,
                    },
                ) {
                    self.publish_request(row);
                }
                return;
            }
            // No apportionment, no synthetic zero receipt on rejected requests.
            if self.trace.requests.iter().any(|r| r.usage.is_some()) || !self.trace.success {
                return;
            }
        }
        if !total {
            for (field, old) in next.iter_mut().zip(self.usage) {
                *field = field.or(old);
            }
        }
        if !total && next[0].is_some() {
            self.context_tokens = Some(next.iter().flatten().copied().fold(0, u64::saturating_add));
        }
        if next != self.usage && next.iter().any(Option::is_some) {
            self.usage = next;
            let [input, output, cached, cache_write] = next;
            self.push(Output::Usage {
                input,
                output,
                cached,
                cache_write,
            });
        }
    }

    /// A malformed receipt is not a tool failure, nor may it consume a later
    /// valid receipt. Only the first well-formed success or failure settles it.
    fn tool_result(&mut self, part: &Value, owns: &impl Fn(&Value, Option<Uuid>) -> bool) {
        let Ok(call) = id(&part["tool_use_id"]) else {
            return;
        };
        if !owns(part, self.trace.call(call)) {
            return;
        }
        if self.ambiguous_tool(call) {
            self.flow_review |= self.sensitive_calls.contains(call);
            return;
        }
        let Some(&ToolSlot::Ready(segment)) = self.tools.get(call) else {
            return;
        };
        let failed = match part.get("is_error") {
            None => false, // Legacy SDK success omits this flag.
            Some(Value::Bool(value)) => *value,
            _ => return,
        };
        if !valid_result_content(&part["content"]) || !self.results.insert(call.into()) {
            return;
        }
        self.push(Output::ToolResult {
            segment,
            id: call.into(),
            failed,
            content: part["content"].clone(),
        });
    }

    /// Merge a whole SDK message with streamed blocks by ID/index, emitting only the missing suffix.
    fn block(&mut self, index: u64, part: &Value, aggregate: bool) -> Result<(), Failure> {
        let kind = id(&part["type"])?;
        if !matches!(kind, "text" | "thinking" | "tool_use") {
            return Ok(());
        }
        let key = (self.message.clone(), index);
        if !self.blocks.contains_key(&key) {
            let segment = self.blocks.len();
            let (call, name) = if kind == "tool_use" {
                (id(&part["id"])?, id(&part["name"])?)
            } else {
                ("", "")
            };
            if kind == "tool_use" {
                // A native SDK tool can be visible before the provider's
                // receipt, including while the close dialog is open.
                self.flow_effect |= super::task_mcp::effect_by_name(name);
                // Parse each new message block, even when a previous request
                // used the same ID. A bare late result cannot pick a winner.
                if !super::task_mcp::read_only(name) || name.starts_with(super::task_mcp::PREFIX) {
                    self.sensitive_calls.insert(call.into());
                }
                if self.tools.contains_key(call) || self.trace.ambiguous_call(call) {
                    self.tools.insert(call.into(), ToolSlot::Ambiguous);
                    self.flow_review |= self.sensitive_calls.contains(call);
                    self.captures.remove(call);
                    self.image_grants.remove(call);
                    self.external_calls.remove(call);
                    self.task_calls.retain(|(_, grant)| grant.id != call);
                } else {
                    self.tools.insert(call.into(), ToolSlot::Collecting);
                }
                self.push(Output::Tool {
                    segment,
                    id: call.into(),
                    name: name.into(),
                    input: None,
                });
            }
            self.blocks.insert(
                key.clone(),
                Block {
                    segment,
                    kind: kind.into(),
                    value: String::new(),
                    id: call.into(),
                    name: name.into(),
                    published: false,
                },
            );
            if let Some(card) = super::http_mcp::card(segment, call, name) {
                self.push(card);
            }
            if kind == "tool_use" && crate::mcp::owns(name) {
                self.external_cards
                    .insert(call.into(), (segment, name.into()));
                self.mark_external(call, CallState::Open);
            }
        }
        let b = self.blocks.get_mut(&key).ok_or(Failure::Protocol)?;
        if b.kind != kind {
            return Err(Failure::Protocol);
        }
        if kind == "tool_use" {
            if b.id != part["id"] || b.name != part["name"] {
                return Err(Failure::Protocol);
            }
            if aggregate && !b.published && part["input"].is_object() {
                b.published = true;
                let event = Output::Tool {
                    segment: b.segment,
                    id: b.id.clone(),
                    name: b.name.clone(),
                    input: Some(part["input"].clone()),
                };
                self.publish_tool(event);
            }
        } else if let Some(whole) = part[kind].as_str()
            && let Some(rest) = whole.strip_prefix(&b.value)
        {
            self.delta(index, kind, rest)?;
        }
        Ok(())
    }

    /// Collect split JSON separately from visible text. Never execute partial arguments.
    fn delta(&mut self, index: u64, kind: &str, part: &str) -> Result<(), Failure> {
        if part.is_empty() {
            return Ok(());
        }
        let key = (self.message.clone(), index);
        if !self.blocks.contains_key(&key) && matches!(kind, "text" | "thinking") {
            self.block(index, &json!({"type":kind}), false)?;
        }
        let b = self.blocks.get_mut(&key).ok_or(Failure::Protocol)?;
        if b.kind != kind {
            return Err(Failure::Protocol);
        }
        b.value.push_str(part);
        let segment = b.segment;
        match kind {
            "text" => self.push(Output::Text {
                segment,
                delta: part.into(),
            }),
            "thinking" => self.push(Output::Thinking {
                segment,
                delta: part.into(),
            }),
            _ => {}
        }
        Ok(())
    }

    /// The real tool behind `call_tool` is only known with its complete arguments.
    fn publish_tool(&mut self, event: Output) {
        use crate::mcp::{PREFIX, search};
        let inner = match &event {
            Output::Tool {
                segment,
                id,
                name,
                input: Some(input),
            } if name.strip_prefix(PREFIX) == Some(search::CALL) => {
                Some((id.clone(), (*segment, search::real_name(input))))
            }
            _ => None,
        };
        self.push(event);
        if let Some((id, card)) = inner {
            self.external_cards.insert(id.clone(), card);
            self.mark_external(&id, CallState::Open);
        }
    }

    /// Close a tool's argument stream, not the tool, CLI turn or queue item.
    fn stop_block(&mut self, index: u64) -> Result<(), Failure> {
        if let Some(b) = self.blocks.get_mut(&(self.message.clone(), index))
            && b.kind == "tool_use"
            && !b.published
        {
            let input: Value =
                serde_json::from_str(if b.value.is_empty() { "{}" } else { &b.value })
                    .map_err(|_| Failure::Protocol)?;
            if !input.is_object() {
                return Err(Failure::Protocol);
            }
            b.published = true;
            let event = Output::Tool {
                segment: b.segment,
                id: b.id.clone(),
                name: b.name.clone(),
                input: Some(input),
            };
            self.publish_tool(event);
        }
        Ok(())
    }

    /// Unknown controls are not accepted. The process remains busy until the real result arrives.
    pub fn wait_kind(&self) -> Option<WaitKind> {
        if self.controls.values().any(|c| c.name == "AskUserQuestion") {
            Some(WaitKind::Question)
        } else if self.controls.values().any(|p| !p.automatic()) || self.fill.is_some() {
            Some(WaitKind::Permission)
        } else {
            None
        }
    }

    #[cfg(test)]
    pub fn ingest(&mut self, raw: &Value, stopping: bool) -> Result<(), Failure> {
        self.ingest_scoped(raw, stopping, |_, _| true)
    }

    /// Accept native partial, SDK aggregate and bare stream frames. Drop hidden signatures and private diagnostics.
    pub(super) fn ingest_scoped(
        &mut self,
        raw: &Value,
        stopping: bool,
        owns_result: impl Fn(&Value, Option<Uuid>) -> bool,
    ) -> Result<(), Failure> {
        if self.outcome.is_some()
            || raw
                .get("executionId")
                .is_some_and(|v| v != &self.owner.execution_id.to_string())
            || !raw["parent_tool_use_id"].is_null()
        {
            return Ok(());
        }
        if matches!(
            raw["type"].as_str(),
            Some("stream_event" | "assistant" | "result")
        ) && let Some(uuid) = raw["uuid"].as_str().and_then(|s| Uuid::parse_str(s).ok())
            && !self.frame_ids.insert(uuid)
        {
            return Ok(());
        }
        self.bytes = self.bytes.saturating_add(raw.to_string().len());
        if self.bytes > 32 * 1024 * 1024 || self.events.len() > 65536 || self.blocks.len() > 8192 {
            return Err(Failure::Protocol);
        }
        let v = if raw["type"] == "stream_event" {
            if raw["event"].is_object() {
                &raw["event"]
            } else {
                &raw["data"]
            }
        } else {
            raw
        };
        let kind = v["type"]
            .as_str()
            .or_else(|| raw["event"].as_str())
            .unwrap_or("");
        // A CLI diagnostic can repeat the real message ID. It is not a model
        // block and cannot advance its cursor, usage, or response clock.
        if kind == "assistant"
            && (v["isApiErrorMessage"] == true
                || v["isSynthetic"] == true
                || v["error"].is_string())
        {
            return Ok(());
        }
        // A rejected relay operation already has a trusted, execution-local
        // cause. Do not render the SDK's synthetic API error or zero usage as
        // an assistant answer, or let its error wrapper mask a known rejection.
        if self.relay_issue.is_some()
            && matches!(
                kind,
                "assistant"
                    | "error"
                    | "result"
                    | "message_start"
                    | "message_delta"
                    | "content_block_start"
                    | "content_block_delta"
                    | "content_block_stop"
            )
        {
            return Ok(());
        }
        let index = || {
            v["index"]
                .as_u64()
                .filter(|i| *i < 8192)
                .ok_or(Failure::Protocol)
        };
        // An aggregate for an older response may arrive between two live deltas.
        // Restore the active stream cursor after processing that snapshot.
        let resume = (kind == "assistant" && !self.message.is_empty())
            .then(|| (self.message.clone(), self.usage));
        match kind {
            "message_start" => {
                self.message = self.trace.block_namespace(&v["message"]["id"]);
                self.usage = [None; 4];
                self.usage(&v["message"]["usage"], false);
            }
            "content_block_start" => {
                let index = index()?;
                let key = (self.message.clone(), index);
                if self.blocks.contains_key(&key) {
                    let offset = v["content_block"]["text"]
                        .as_str()
                        .or_else(|| v["content_block"]["thinking"].as_str())
                        .map_or(0, str::len);
                    self.replay.insert(key, offset);
                }
                // A streamed model block is not a tool execution receipt.
                if v["content_block"]["type"] != "tool_result" {
                    self.block(index, &v["content_block"], false)?;
                }
            }
            "content_block_delta" => {
                let d = &v["delta"];
                let (kind, field) = match d["type"].as_str() {
                    Some("text_delta") => ("text", "text"),
                    Some("thinking_delta") => ("thinking", "thinking"),
                    Some("input_json_delta") => ("tool_use", "partial_json"),
                    _ => return Ok(()),
                };
                let index = index()?;
                let key = (self.message.clone(), index);
                let mut part = d[field].as_str().ok_or(Failure::Protocol)?;
                if let Some(pos) = self.replay.get_mut(&key) {
                    let prior = self
                        .blocks
                        .get(&key)
                        .ok_or(Failure::Protocol)?
                        .value
                        .get(*pos..)
                        .ok_or(Failure::Protocol)?;
                    let overlap = prior.len().min(part.len());
                    if prior.as_bytes()[..overlap] != part.as_bytes()[..overlap] {
                        self.trace.conflict = true;
                        return Ok(());
                    }
                    *pos += part.len();
                    part = &part[overlap..];
                }
                self.delta(index, kind, part)?;
            }
            "content_block_stop" => self.stop_block(index()?)?,
            "message_delta" => self.usage(&v["usage"], false),
            "assistant" | "user" => {
                let message = &v["message"];
                if kind == "assistant" {
                    let key = self.trace.block_namespace(&message["id"]);
                    if key != self.message {
                        self.usage = [None; 4];
                    }
                    self.message = key;
                    self.usage(&message["usage"], false);
                }
                if let Some(parts) = message["content"].as_array() {
                    for (i, part) in parts.iter().enumerate() {
                        if part["type"] == "tool_result" {
                            if raw["type"] == "user" {
                                self.tool_result(part, &owns_result);
                            }
                            continue;
                        }
                        if kind == "user" {
                            if stopping
                                && part["type"] == "text"
                                && matches!(
                                    part["text"].as_str(),
                                    Some(
                                        "[Request interrupted by user]"
                                            | "[Request interrupted by user for tool use]"
                                    )
                                )
                            {
                                self.interrupted = true;
                            }
                            continue;
                        }
                        // The CLI may publish just the most recent block, not a full snapshot.
                        let slot = if parts.len() == 1 && kind == "assistant" {
                            self.blocks
                                .iter()
                                .filter(|((m, _), b)| {
                                    m == &self.message
                                        && part["type"] == b.kind
                                        && (b.kind != "tool_use" || part["id"] == b.id)
                                })
                                .map(|((_, n), _)| *n)
                                .max()
                                .unwrap_or(0)
                        } else {
                            i as u64
                        };
                        self.block(slot, part, true)?;
                    }
                }
            }
            "tool_result" if raw["type"] == "tool_result" => self.tool_result(v, &owns_result),
            "tool_use" => self.block(self.blocks.len() as u64, v, true)?,
            // Only top-level native control frames are actionable. Instance checkpoints them
            // before publication; tool blocks and nested stream events are display data only.
            "system" if v["subtype"] == "status" && v["status"] == "compacting" => {
                self.push(Output::Compacting)
            }
            // Only the CLI can attest a context change. A nested provider event or
            // a marker without native metadata is not a boundary. Older builds
            // report pre_tokens only; never substitute the summary's usage.
            "system" if raw["type"] == "system" && v["subtype"] == "compact_boundary" => {
                let data = &v["compact_metadata"];
                if data["pre_tokens"].is_u64()
                    && data.get("post_tokens").is_none_or(Value::is_u64)
                    && self.relay_issue.is_none()
                    && self
                        .summary
                        .as_ref()
                        .is_none_or(super::relay::SummaryAttempt::verified)
                {
                    self.push(Output::Compacted {
                        before: data["pre_tokens"].as_u64(),
                        after: data["post_tokens"].as_u64(),
                    });
                }
            }
            "error" => {
                self.transport_lost = true;
                self.image_grants.clear();
                self.task_calls.clear();
            }
            "result" => {
                if v["is_error"] == false
                    && v["subtype"] == "success"
                    && !stopping
                    && !self.rejected
                    && !self.transport_lost
                    && !self.interrupted
                    && self.wait_kind().is_none()
                    && self.tools.iter().all(|(call, slot)| {
                        matches!(slot, ToolSlot::Ready(_))
                            && !self.trace.ambiguous_call(call)
                            && self.results.contains(call)
                    })
                {
                    self.trace.success = true;
                    if let Some(text) = v["result"].as_str().filter(|t| !t.trim().is_empty()) {
                        let request = self.trace.latest_main();
                        let legacy = self.trace.requests.is_empty();
                        let mut previous = String::new();
                        let mut last = None;
                        let mut last_start = 0;
                        let mut unbound = false;
                        for p in &self.events {
                            if let Output::Text { segment, delta } = &p.event {
                                if p.model_request_id == request {
                                    if last != Some(*segment) {
                                        last = Some(*segment);
                                        last_start = previous.len();
                                    }
                                    previous.push_str(delta);
                                } else if p.model_request_id.is_none() {
                                    unbound = true;
                                }
                            }
                        }
                        // Only an entire final block (not an arbitrary suffix) confirms a snapshot.
                        if previous != text && &previous[last_start..] != text {
                            if !unbound
                                && let Some(tail) = text.strip_prefix(&previous)
                                && (legacy
                                    || request.is_some_and(|id| self.trace.confirms(id, text)))
                            {
                                self.push_scoped(
                                    Output::Text {
                                        segment: self.blocks.len(),
                                        delta: tail.into(),
                                    },
                                    request,
                                );
                            } else {
                                self.trace.conflict = true;
                            }
                        }
                    }
                }
                self.usage(&v["usage"], true);
                if self.context_tokens.is_none()
                    && v["num_turns"] == 1
                    && v["usage"]["input_tokens"].is_u64()
                {
                    self.context_tokens = Some(
                        self.usage
                            .iter()
                            .flatten()
                            .copied()
                            .fold(0, u64::saturating_add),
                    );
                }
            }
            _ => {}
        }
        if let Some((message, usage)) = resume
            && message != self.message
        {
            self.message = message;
            self.usage = usage;
        }
        Ok(())
    }
}

impl Instance {
    /// In-flight flushes still belong to the original stream during exit drain.
    pub(super) fn owns_turn(&self, owner: Execution) -> bool {
        self.state.generation == owner.generation
            && self.current == Some(owner.execution_id)
            && self.stream.as_ref().is_some_and(|s| s.owner == owner)
    }

    /// Only a live leader may authorize new tools, provider calls or controls.
    pub(super) fn matches(&self, owner: Execution) -> bool {
        self.exit_seen.is_none() && self.owns_turn(owner)
    }

    /// Issue one interrupt through the bound child's pipe. Repeated clicks join the same pending stop.
    pub(super) fn interrupt_once(&mut self) -> Result<(), Failure> {
        if self.interrupt.is_none() {
            let request = Uuid::new_v4();
            self.process.as_ref().ok_or(Failure::Exited)?.interrupt(
                self.stream.as_ref().ok_or(Failure::Protocol)?.owner,
                request,
            )?;
            self.mark_interrupted(request);
        }
        Ok(())
    }

    fn mark_interrupted(&mut self, request: Uuid) {
        self.interrupt = Some((request, false));
        if let Some(stream) = self.stream.as_mut() {
            stream.pending_stop.take();
            stream.task_calls.clear();
            stream.image_grants.clear();
            stream.fill.take();
            stream.http.clear();
            stream.http.fetches.clear();
            stream.http.references.clear();
            stream.stop_external();
            if let Some(clock) = &mut stream.clock {
                clock.stop();
            }
        }
    }

    /// The local stop path can independently win before a queued remote interrupt. Match the
    /// request ID first so a superseded frame can neither consume nor duplicate that signal.
    fn admit_interrupt(&mut self, owner: Execution, frame: &Value) -> bool {
        if self.interrupt.is_some() {
            return self.may_write_control(owner, frame);
        }
        let Some(stream) = self.stream.as_mut().filter(|s| s.owner == owner) else {
            return false;
        };
        if stream
            .pending_stop
            .as_ref()
            .is_none_or(|(id, ..)| frame["request_id"] != id.to_string())
        {
            return false;
        }
        let Some((id, weak, admitted)) = stream.pending_stop.take() else {
            return false;
        };
        let Some(grant) = weak.upgrade() else {
            return false;
        };
        if !grant.permits(self, owner) || admitted.send(()).is_err() {
            return false;
        }
        self.mark_interrupted(id);
        true
    }
}

/// Ordered backlog and a live continuation captured under one lock.
pub type Subscription = (Vec<Arc<Packet>>, Observations);

/// A read lease on the registry, not a second owner of the process or stream.
/// The stop path continues to use its own independent terminal receiver.
pub struct Observations {
    packets: broadcast::Receiver<Arc<Packet>>,
    sealed: tokio::sync::watch::Receiver<()>,
    registry: std::sync::Weak<std::sync::Mutex<super::Registry>>,
    slot: std::sync::Weak<std::sync::Mutex<Instance>>,
}

impl Observations {
    /// Check before handing a copied packet or attachment ACK to IPC. Normal
    /// stream replacement may leave a terminal to drain on the old receiver.
    pub fn available(&self) -> bool {
        self.sealed.has_changed().is_ok()
            && self.registry.upgrade().is_some_and(|r| !r.is_poisoned())
            && !self.slot.upgrade().is_some_and(|s| s.is_poisoned())
    }

    pub async fn recv(&mut self) -> Result<Arc<Packet>, broadcast::error::RecvError> {
        use broadcast::error::RecvError;
        if !self.available() {
            return Err(RecvError::Closed);
        }
        let result = tokio::select! {
            biased;
            _ = self.sealed.changed() => return Err(RecvError::Closed),
            result = self.packets.recv() => result,
        };
        if !self.available() {
            return Err(RecvError::Closed);
        }
        result
    }
}

impl Runtimes {
    fn subscribe(
        &self,
        owner: Execution,
        view: bool,
    ) -> Option<(Subscription, Option<crate::storage::Store>)> {
        let mut registry = locked(&self.registry);
        let slot = registry
            .observed_slot((owner.project_id, owner.chat_area))?
            .clone();
        let area = slot.lock().ok()?;
        if area.retiring {
            return None;
        }
        let stream = area.stream.as_ref().filter(|s| s.owner == owner)?;
        let live = Observations {
            packets: stream.tx.subscribe(),
            sealed: registry
                .observations
                .get_or_insert_with(|| tokio::sync::watch::channel(()).0)
                .subscribe(),
            registry: Arc::downgrade(&self.registry),
            slot: Arc::downgrade(&slot),
        };
        Some((
            (stream.events.clone(), live),
            if view { area.driver.clone() } else { None },
        ))
    }

    /// Subscribe under the instance lock so no delta can fall between the snapshot and the live receiver.
    pub fn observe(&self, owner: Execution) -> Option<Subscription> {
        self.subscribe(owner, false).map(|(stream, _)| stream)
    }

    /// A replacement desktop reader invalidates only its predecessor. Lagged
    /// replay within that reader keeps the same lease; other observers (stop,
    /// diagnostics) never participate in the desktop lease.
    pub fn attach_view(&self, owner: Execution) -> Option<tokio::sync::watch::Receiver<u64>> {
        let registry = locked(&self.registry);
        let slot = registry
            .observed_slot((owner.project_id, owner.chat_area))?
            .lock()
            .ok()?;
        if slot.retiring {
            return None;
        }
        let stream = slot.stream.as_ref().filter(|s| s.owner == owner)?;
        stream.view_epoch.send_modify(|n| *n = n.wrapping_add(1));
        Some(stream.view_epoch.subscribe())
    }

    /// A reattached view receives only actionable prompts. Replace consumed prompts with their close
    /// packets at the same sequence numbers, so gaps cannot be mistaken for transport loss.
    pub fn observe_view(&self, owner: Execution) -> Option<Subscription> {
        let ((mut packets, receiver), store) = self.subscribe(owner, true)?;
        #[cfg(test)]
        super::tests::reservations::step(super::tests::reservations::Step::ViewCopied);
        // Revalidate only the most recent todo event, outside both runtime
        // locks. A completed turn is restored by load_area, never its backlog.
        let mut todos = packets
            .iter()
            .rev()
            .find_map(|p| match &p.event {
                Output::NativeTodos { snapshot } => Some(snapshot),
                _ => None,
            })
            .and_then(|last| {
                let session = store
                    .as_ref()?
                    .session(owner.project_id, owner.chat_area)
                    .ok()?;
                session
                    .todos(last.queue_id, last.context_generation)
                    .ok()
                    .flatten()
                    .filter(|saved| saved == last)
            });
        let mut closed = HashMap::new();
        for packet in packets.iter_mut().rev() {
            match &packet.event {
                Output::NativeTodos { snapshot } => {
                    if todos.take().as_ref() != Some(snapshot) {
                        Arc::make_mut(packet).event = Output::TodoSkipped;
                    }
                }
                Output::Closed {
                    request_id,
                    resolution,
                } => {
                    closed.insert(request_id.clone(), *resolution);
                }
                Output::Question { request_id, .. } | Output::Permission { request_id, .. } => {
                    if let Some(&resolution) = closed.get(request_id) {
                        *packet = Arc::new(Packet {
                            owner,
                            activity: None,
                            model_request_id: packet.model_request_id,
                            sequence: packet.sequence,
                            event: Output::Closed {
                                request_id: request_id.clone(),
                                resolution,
                            },
                        });
                    }
                }
                _ => {}
            }
        }
        // The registry may have been sealed while the todo snapshot was read.
        receiver.available().then_some((packets, receiver))
    }

    /// Commit only an observed result for the matching queue. An ambiguous execution stays at its head.
    pub fn persist_outcome(
        &self,
        store: &crate::storage::Store,
        owner: Execution,
    ) -> crate::storage::Result<()> {
        use crate::storage::Error;
        let registry = super::checked(&self.registry)?;
        let slot = super::checked(
            registry
                .slots
                .get(&(owner.project_id, owner.chat_area))
                .ok_or(Error::StaleRevision)?,
        )?;
        let outcome = slot
            .stream
            .as_ref()
            .filter(|s| s.owner == owner)
            .and_then(|s| s.outcome)
            .ok_or(Error::StaleRevision)?;
        let queue = slot.queue.as_ref().ok_or(Error::StaleRevision)?;
        store.settle_close(
            owner.project_id,
            owner.chat_area,
            queue.queue_id,
            owner.execution_id,
            outcome.name(),
        )
    }

    /// Stop only the captured execution. A missing result quarantines the slot; never schedule a retry.
    pub async fn stop_execution(&self, owner: Execution) -> Option<TurnOutcome> {
        self.stop_bound(owner, None).await
    }

    /// A stop from an old dialog is stale even within the same turn once its question has closed.
    /// Check the request and set the interrupt token under one lock, before waiting for a terminal.
    pub async fn stop_bound(&self, owner: Execution, request: Option<&str>) -> Option<TurnOutcome> {
        self.stop_checked(owner, request, None).await
    }

    #[cfg(test)]
    pub(crate) fn stop_flags(&self, owner: Execution) -> (bool, bool) {
        let key = (owner.project_id, owner.chat_area);
        let slot = self.registry.lock().unwrap().slots[&key].clone();
        let instance = slot.lock().unwrap();
        let stream = instance.stream.as_ref().unwrap();
        assert!(stream.owner == owner);
        (stream.pending_stop.is_some(), instance.interrupt.is_some())
    }

    /// Local close may stop its own frozen turns. Shared callers instead need a fresh grant
    /// at admission, in the writer, and again before any missing-terminal escalation.
    pub(super) async fn stop_checked(
        &self,
        owner: Execution,
        request: Option<&str>,
        shared: Option<&Arc<StopGrant>>,
    ) -> Option<TurnOutcome> {
        let key = (owner.project_id, owner.chat_area);
        let slot = {
            let registry = self.registry.lock().ok()?;
            if shared.is_some()
                && (registry.closed || registry.exiting || registry.closing.contains_key(&key.0))
            {
                return None;
            }
            registry.slots.get(&key)?.clone()
        };
        #[cfg(test)]
        let _admission = self.contend_at_admission();
        let (mut rx, pending) = {
            let mut instance = slot.lock().ok()?;
            let stream = instance.stream.as_ref().filter(|s| s.owner == owner)?;
            if let Some(key) = request
                && !stream.can_stop_from(key)
            {
                return None;
            }
            if let Some(result) = stream.outcome {
                return shared.is_none().then_some(result);
            }
            if !instance.matches(owner) {
                return None;
            }
            let rx = stream.tx.subscribe();
            let pending = if let Some(grant) = shared {
                if instance.interrupt.is_some()
                    || stream.pending_stop.is_some()
                    || !grant.permits(&instance, owner)
                {
                    return None;
                }
                let id = Uuid::new_v4();
                let (tx, accepted) = tokio::sync::oneshot::channel();
                instance.process.as_ref()?.interrupt(owner, id).ok()?;
                instance.stream.as_mut()?.pending_stop = Some((id, Arc::downgrade(grant), tx));
                Some((id, accepted))
            } else {
                if instance.interrupt_once().is_err() {
                    instance.fail(Failure::Exited);
                    return Some(TurnOutcome::Unknown);
                }
                None
            };
            (rx, pending)
        };
        let process_limit = tokio::time::Instant::now() + self.timeout.min(Duration::from_secs(6));
        let until = shared.map_or(process_limit, |g| process_limit.min(g.deadline().into()));
        let token = if let Some((id, accepted)) = pending {
            // Do not escalate a reservation that never reached the original writer.
            tokio::time::timeout_at(until, accepted).await.ok()?.ok()?;
            Some(id)
        } else {
            None
        };
        loop {
            if shared.is_some_and(|g| !g.live()) {
                return None;
            }
            if tokio::time::Instant::now() >= until {
                break;
            }
            match tokio::time::timeout_at(until, rx.recv()).await {
                Ok(Ok(packet)) => {
                    if let Output::Terminal { outcome } = packet.event {
                        #[cfg(test)]
                        super::shared::stop_probe::terminal();
                        return Some(outcome);
                    }
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_count))) => {
                    #[cfg(test)]
                    super::shared::stop_probe::lagged(_count);
                    continue;
                }
                _ => break,
            }
        }
        if shared.is_some_and(|g| {
            !g.live() || until < process_limit || tokio::time::Instant::now() < process_limit
        }) {
            return None;
        }
        let mut instance = slot.lock().ok()?;
        let stream = instance.stream.as_ref().filter(|s| s.owner == owner)?;
        if let Some(outcome) = stream.outcome {
            return Some(outcome);
        }
        if let Some(grant) = shared
            && (instance.interrupt.map(|(id, _)| id) != token || !grant.permits(&instance, owner))
        {
            return None;
        }
        if instance.matches(owner) {
            instance.fail(Failure::Timeout);
        }
        Some(TurnOutcome::Unknown)
    }

    /// Compatibility entry point for synchronous native callers. A true result reserves this request
    /// once; the ordered Closed event, not channel admission, confirms the actual stdin write.
    pub fn answer_execution(
        &self,
        owner: Execution,
        request_id: &str,
        decision: ControlDecision,
    ) -> bool {
        self.reserve_answer(owner, request_id, decision).is_some()
    }
}
