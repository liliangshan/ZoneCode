//! Per-execution evidence. The request registry is local to a single Stream; it
//! contains no prompts, tool arguments, credentials or provider response bodies.
use super::{Execution, Output, Packet, TurnOutcome, stream::Stream};
use crate::providers::{Answer, RequestSignal, Usage};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    Main,
    Child,
    Compaction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Open,
    Completed,
    Failed,
    Incomplete,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestView {
    pub execution_id: Uuid,
    pub model_request_id: Uuid,
    pub ordinal: usize,
    pub origin: Origin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_call_id: Option<String>,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at_ms: Option<u64>,
    /// Active task time at request completion, including earlier steps of this task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    pub usage_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

const MAX_COUNTER: u64 = 9_007_199_254_740_991;
fn valid_usage(u: &Usage) -> bool {
    let fields = [u.input, u.output, u.cached, u.cache_write];
    fields.iter().any(Option::is_some) && fields.iter().flatten().all(|v| *v <= MAX_COUNTER)
}

impl RequestView {
    /// Replace cumulative fields; missing fields never erase a prior observation.
    pub(super) fn merge(&mut self, revision: u64, usage: &Usage) -> bool {
        if revision <= self.usage_revision || revision > MAX_COUNTER || !valid_usage(usage) {
            return false;
        }
        let saved = self.usage.get_or_insert_default();
        saved.input = usage.input.or(saved.input);
        saved.output = usage.output.or(saved.output);
        saved.cached = usage.cached.or(saved.cached);
        saved.cache_write = usage.cache_write.or(saved.cache_write);
        self.usage_revision = revision;
        true
    }
}

#[derive(Default)]
pub(super) struct Trace {
    pub(super) requests: Vec<RequestView>,
    positions: HashMap<Uuid, usize>,
    // None is a collision, not an invitation to select the most recent request.
    messages: HashMap<String, Option<Uuid>>,
    calls: HashMap<String, Option<Uuid>>,
    // Preserve the verified pair even when a bare SDK call ID is ambiguous.
    scoped_calls: HashMap<Uuid, HashSet<String>>,
    child_calls: HashMap<String, HashMap<String, Option<Uuid>>>,
    child_messages: HashMap<String, HashMap<String, Option<Uuid>>>,
    // The CLI may reuse the same provider message ID on a different request.
    // Use a fresh, unbound block namespace, never reuse the first request's text.
    collisions: HashMap<String, String>,
    tool_turns: HashSet<Uuid>,
    pub(super) public_summaries: HashSet<Uuid>,
    ambiguous: HashSet<Uuid>,
    answer_hash: HashMap<Uuid, String>,
    pub(super) success: bool,
    pub(super) conflict: bool,
}

fn bind(
    map: &mut HashMap<String, Option<Uuid>>,
    ambiguous: &mut HashSet<Uuid>,
    key: &str,
    request: Uuid,
) {
    let entry = map.entry(key.to_owned()).or_insert(Some(request));
    if *entry != Some(request) {
        if let Some(previous) = entry.take() {
            ambiguous.insert(previous);
        }
        ambiguous.insert(request);
    }
}

impl Trace {
    pub(super) fn block_namespace(&self, raw: &serde_json::Value) -> String {
        let Some(key) = raw.as_str().filter(|s| !s.is_empty() && s.len() <= 1024) else {
            return Uuid::new_v4().to_string();
        };
        self.collisions
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }
    pub(super) fn message(&self, id: &str) -> Option<Uuid> {
        self.messages.get(id).copied().flatten()
    }
    pub(super) fn call(&self, id: &str) -> Option<Uuid> {
        self.calls.get(id).copied().flatten()
    }
    pub(super) fn has_call(&self, id: &str) -> bool {
        self.calls.contains_key(id)
    }
    pub(super) fn ambiguous_call(&self, id: &str) -> bool {
        matches!(self.calls.get(id), Some(None))
    }
    pub(super) fn open_main(&self, request: Uuid) -> bool {
        self.latest_main() == Some(request)
            && self
                .positions
                .get(&request)
                .is_some_and(|&i| self.requests[i].state == State::Open)
    }
    /// CLI snapshots can fill gaps after a provider receipt, but not replace a
    /// counter the provider already reported (including a real zero).
    pub(super) fn sdk_usage(&mut self, message: &str, mut usage: Usage) -> Option<RequestView> {
        let id = self.message(message)?;
        let i = *self.positions.get(&id)?;
        let row = &mut self.requests[i];
        if row.state != State::Completed || !valid_usage(&usage) {
            return None;
        }
        if let Some(old) = &row.usage {
            usage.input = old.input.or(usage.input);
            usage.output = old.output.or(usage.output);
            usage.cached = old.cached.or(usage.cached);
            usage.cache_write = old.cache_write.or(usage.cache_write);
            if old == &usage {
                return None;
            }
        }
        row.merge(row.usage_revision + 1, &usage)
            .then(|| row.clone())
    }
    pub(super) fn latest_main(&self) -> Option<Uuid> {
        self.requests
            .iter()
            .rev()
            .find(|r| r.origin == Origin::Main)
            .map(|r| r.model_request_id)
    }
    pub(super) fn is_main_output(&self, id: Uuid) -> bool {
        self.latest_main() == Some(id)
            && !self.ambiguous.contains(&id)
            && self
                .positions
                .get(&id)
                .is_some_and(|i| matches!(self.requests[*i].state, State::Open | State::Completed))
    }
    pub(super) fn expects_answer(&self, id: Uuid) -> bool {
        self.positions
            .get(&id)
            .is_some_and(|i| self.requests[*i].state == State::Completed)
            && !self.tool_turns.contains(&id)
            && !self.ambiguous.contains(&id)
    }
    fn complete(&mut self, i: usize, answer: &Answer, elapsed_ms: Option<u64>) {
        let row = &mut self.requests[i];
        let id = row.model_request_id;
        row.state = State::Completed;
        // A later SDK usage correction must keep the original request's finish time.
        row.completed_at_ms = super::timing::wall_ms();
        row.elapsed_ms = elapsed_ms;
        row.merge(row.usage_revision + 1, &answer.usage);
        if let Some(parent) = &row.parent_call_id {
            let scope = self.child_calls.entry(parent.clone()).or_default();
            for call in &answer.calls {
                bind(scope, &mut self.ambiguous, &call.id, id);
            }
            return;
        }
        if !answer.calls.is_empty() {
            self.tool_turns.insert(id);
            let members = self.scoped_calls.entry(id).or_default();
            for call in &answer.calls {
                members.insert(call.id.clone());
                bind(&mut self.calls, &mut self.ambiguous, &call.id, id);
            }
        } else if !answer.text.is_empty() {
            self.answer_hash
                .insert(id, crate::storage::digest(answer.text.as_bytes()));
        }
    }
    pub(super) fn confirms(&self, id: Uuid, text: &str) -> bool {
        self.expects_answer(id)
            && self
                .answer_hash
                .get(&id)
                .is_some_and(|hash| *hash == crate::storage::digest(text.as_bytes()))
    }
    /// Only typed CLI events can own a segment. In particular, a result keeps
    /// the original tool's request rather than the currently streaming message.
    pub(super) fn attribution(&self, message: &str, event: &Output) -> Option<Uuid> {
        match event {
            Output::Request { request } => Some(request.model_request_id),
            Output::ToolResult { id, .. } | Output::External { id, .. } => self.call(id),
            Output::Tool { id, .. } => {
                if message.is_empty() {
                    return self.call(id);
                }
                let request = self.message(message)?;
                self.scoped_calls
                    .get(&request)?
                    .contains(id)
                    .then_some(request)
            }
            Output::Text { .. } | Output::Thinking { .. } => self.message(message),
            _ => None,
        }
    }
}

impl Stream {
    /// This callback is invoked before the corresponding bytes leave the relay.
    /// Its owner is checked again because a network future may outlive the slot.
    pub(super) fn observe_request(
        &mut self,
        owner: Execution,
        id: Uuid,
        parent: Option<&str>,
        compact: bool,
        signal: RequestSignal<'_>,
    ) {
        if self.owner != owner || self.outcome.is_some() {
            return;
        }
        let trace = &mut self.trace;
        if matches!(signal, RequestSignal::Sending) {
            if trace.positions.contains_key(&id) || trace.requests.len() >= 4096 {
                return;
            }
            let origin = if parent.is_some() {
                Origin::Child
            } else if compact {
                Origin::Compaction
            } else {
                Origin::Main
            };
            let ordinal = trace.requests.len();
            trace.positions.insert(id, ordinal);
            trace.requests.push(RequestView {
                execution_id: owner.execution_id,
                model_request_id: id,
                ordinal,
                origin,
                parent_call_id: parent.map(str::to_owned),
                state: State::Open,
                completed_at_ms: None,
                elapsed_ms: None,
                usage_revision: 0,
                usage: None,
            });
        }
        let Some(&i) = trace.positions.get(&id) else {
            return;
        };
        let row = &trace.requests[i];
        if row.state != State::Open || row.parent_call_id.as_deref() != parent {
            return;
        }
        if compact && let Some(summary) = &mut self.summary {
            summary.observe(&signal);
        }
        match signal {
            RequestSignal::SummaryStatus(_)
            | RequestSignal::Prepared(_)
            | RequestSignal::Refused(_)
            | RequestSignal::TimedOut => return,
            RequestSignal::Retry(retry) => {
                self.push(super::Output::Retry { request: id, retry });
                return;
            }
            RequestSignal::Sending => {}
            RequestSignal::Response(message) => {
                if let Some(parent) = parent {
                    let scope = trace.child_messages.entry(parent.to_owned()).or_default();
                    bind(scope, &mut trace.ambiguous, message, id);
                } else {
                    bind(&mut trace.messages, &mut trace.ambiguous, message, id);
                    if trace.message(message).is_none() {
                        trace
                            .collisions
                            .insert(message.to_owned(), Uuid::new_v4().to_string());
                    }
                }
                return;
            }
            RequestSignal::PublicSummary => {
                if row.origin == Origin::Main {
                    trace.public_summaries.insert(id);
                }
                return;
            }
            RequestSignal::Completed(answer) => {
                if row.origin == Origin::Main && !compact && trace.latest_main() == Some(id) {
                    self.todos.expect(owner.project_id, id, answer);
                }
                let elapsed_ms = self.clock.as_ref().map(|clock| clock.snapshot().elapsed_ms);
                trace.complete(i, answer, elapsed_ms);
            }
        }
        let request = trace.requests[i].clone();
        self.publish_request(request);
    }

    pub(super) fn publish_request(&mut self, request: RequestView) {
        // Keep context usage independent of transcript totals and child calls.
        let latest = request.origin == Origin::Main
            && self.trace.latest_main() == Some(request.model_request_id);
        if latest
            && let Some(u) = &request.usage
            && u.input.is_some()
        {
            self.context_tokens = Some(
                [u.input, u.output, u.cached, u.cache_write]
                    .into_iter()
                    .flatten()
                    .sum(),
            );
        }
        let compatibility = if latest && self.trace.requests.len() == 1 {
            request.usage.clone()
        } else {
            None
        };
        self.push(Output::Request { request });
        if let Some(Usage {
            input,
            output,
            cached,
            cache_write,
        }) = compatibility
        {
            self.push(Output::Usage {
                input,
                output,
                cached,
                cache_write,
            });
        }
    }

    pub(super) fn fail_request(&mut self, id: Uuid, incomplete: bool) {
        let Some(&i) = self.trace.positions.get(&id) else {
            return;
        };
        let row = &mut self.trace.requests[i];
        row.state = if incomplete {
            State::Incomplete
        } else {
            State::Failed
        };
        let request = row.clone();
        self.push(Output::Request { request });
    }

    pub(super) fn final_parts(&self) -> Vec<usize> {
        if !self.trace.success
            || self.trace.conflict
            || self.rejected
            || self.transport_lost
            || self.interrupted
            || self.outcome.is_some_and(|s| s != TurnOutcome::Succeeded)
        {
            return vec![];
        }
        let Some(id) = self.trace.latest_main() else {
            return vec![];
        };
        let mut ids = Vec::new();
        let mut text = String::new();
        for p in &self.events {
            if let Output::Text { segment, delta } = &p.event
                && p.model_request_id == Some(id)
            {
                if ids.last() != Some(segment) {
                    ids.push(*segment);
                }
                text.push_str(delta);
            }
        }
        if self.trace.confirms(id, &text) {
            ids
        } else {
            vec![]
        }
    }
}

/// Byte offsets reference Event.text, not copies of model content. The history
/// projector validates and slices UTF-8 in Rust, never using JS string offsets.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextSpan {
    pub segment: usize,
    pub model_request_id: Option<Uuid>,
    pub end: usize,
    #[serde(default, skip_deserializing, skip_serializing_if = "String::is_empty")]
    pub text: String,
}
mod task;
pub use task::{Phase, TaskDelta};
pub(super) use task::{confirmed_clear, record_clear};

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskDelta>,
    pub format: u8,
    pub execution_id: Uuid,
    pub requests: Vec<RequestView>,
    pub spans: Vec<TextSpan>,
    pub final_segments: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<Diagnostic>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Diagnostic {
    TerminalConflict,
}
impl Trace {
    pub(super) fn saved(
        &self,
        events: &[Arc<Packet>],
        final_segments: Vec<usize>,
        body: &str,
    ) -> Option<SavedTrace> {
        let execution_id = self
            .requests
            .first()
            .map(|r| r.execution_id)
            .or_else(|| events.first().map(|p| p.owner.execution_id))?;
        let mut spans = Vec::<TextSpan>::new();
        let mut end = 0;
        for p in events {
            if let Output::Text { segment, delta } = &p.event {
                end += delta.len();
                if let Some(last) = spans.last_mut()
                    && last.segment == *segment
                    && last.model_request_id == p.model_request_id
                {
                    last.end = end;
                } else {
                    spans.push(TextSpan {
                        segment: *segment,
                        model_request_id: p.model_request_id,
                        end,
                        text: String::new(),
                    });
                }
            }
        }
        if end != body.len() || spans.len() > 8192 {
            return None;
        }
        let mut requests = self.requests.clone();
        for row in &mut requests {
            if row.state == State::Open {
                row.state = State::Incomplete;
            }
            // Store only an opaque link; never persist arbitrary provider IDs.
            if let Some(parent) = &mut row.parent_call_id {
                *parent = crate::storage::digest(parent.as_bytes());
            }
        }
        Some(SavedTrace {
            task: None,
            format: 1,
            execution_id,
            requests,
            spans,
            final_segments,
            diagnostic: self.conflict.then_some(Diagnostic::TerminalConflict),
        })
    }
}
impl SavedTrace {
    pub(crate) fn restore(
        raw: serde_json::Value,
        row_id: &str,
        text: &str,
        committed: bool,
    ) -> Option<Self> {
        if raw["format"] != 1
            || raw["requests"].as_array()?.len() > 4096
            || raw["spans"].as_array()?.len() > 8192
            || raw["finalSegments"].as_array()?.len() > 8192
            || raw
                .get("task")
                .is_some_and(|t| t["tools"].as_array().is_none_or(|a| a.len() > 1024))
        {
            return None;
        }
        let mut trace: Self = serde_json::from_value(raw).ok()?;
        if row_id != format!("cli-reply-{}", trace.execution_id) {
            return None;
        }
        let mut requests = HashSet::new();
        for (i, r) in trace.requests.iter_mut().enumerate() {
            r.completed_at_ms = r
                .completed_at_ms
                .filter(|ms| (1..=8_640_000_000_000_000).contains(ms));
            r.elapsed_ms = r.elapsed_ms.filter(|ms| *ms <= MAX_COUNTER);
            if r.execution_id != trace.execution_id
                || r.ordinal != i
                || !requests.insert(r.model_request_id)
                || (r.origin == Origin::Child) != r.parent_call_id.is_some()
                || r.parent_call_id
                    .as_ref()
                    .is_some_and(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
                || r.usage.is_some() != (r.usage_revision > 0)
                || r.usage.as_ref().is_some_and(|u| !valid_usage(u))
                || r.usage_revision > MAX_COUNTER
            {
                return None;
            }
        }
        if let Some(task) = &trace.task {
            let mut ids: HashSet<_> = trace.spans.iter().map(|s| s.segment).collect();
            if ids.len() != trace.spans.len() || !task.valid(&requests, &mut ids) {
                return None;
            }
        }
        let mut start = 0;
        for part in &mut trace.spans {
            if part.end <= start
                || part.segment > 8192
                || part
                    .model_request_id
                    .is_some_and(|id| !requests.contains(&id))
            {
                return None;
            }
            part.text = text.get(start..part.end)?.to_owned();
            start = part.end;
        }
        if start != text.len() {
            return None;
        }
        let last = trace
            .requests
            .iter()
            .rev()
            .find(|r| r.origin == Origin::Main);
        let candidate: Vec<_> = trace
            .spans
            .iter()
            .filter(|s| s.model_request_id == last.map(|r| r.model_request_id))
            .map(|s| s.segment)
            .collect();
        if !committed
            || trace.diagnostic.is_some()
            || last.is_none_or(|r| r.state != State::Completed)
            || trace.final_segments != candidate
        {
            trace.final_segments.clear();
        }
        Some(trace)
    }
}
