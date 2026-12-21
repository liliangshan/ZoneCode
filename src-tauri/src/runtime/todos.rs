//! Native TodoWrite is a read-only view, not a workflow or an executable call.
use super::{
    Output,
    presentation::{Origin, State},
    stream::Stream,
};
use crate::{
    providers::Answer,
    storage::{Store, digest},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

const MAX_ROWS: usize = 100;
const MAX_TEXT: usize = 500;
const SAFE: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Row {
    content: String,
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_form: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snapshot {
    format: u8,
    pub(crate) project_id: Uuid,
    pub(crate) queue_id: Uuid,
    pub(crate) context_generation: u64,
    // Legacy snapshots predate the independent recovery counter.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) rebuild: u64,
    pub(crate) revision: u64,
    todos: Vec<Row>,
    truncated: bool,
}
fn is_zero(n: &u64) -> bool {
    *n == 0
}
fn public(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    // Display prose only. Reject path components regardless of the root or
    // operating system, while allowing a spaced separator and simple ratios.
    let path = text.contains('\\')
        || text.split_whitespace().any(|word| {
            word.contains('/')
                && word != "/"
                && !word.split_once('/').is_some_and(|(a, b)| {
                    !a.is_empty()
                        && !b.is_empty()
                        && a.bytes().chain(b.bytes()).all(|n| n.is_ascii_digit())
                })
        });
    !text.trim().is_empty()
        && !path
        && !text.chars().any(char::is_control)
        && ![
            "<thinking",
            "<system",
            "<analysis",
            "<internal",
            "secret",
            "token=",
            "credential",
            "authorization",
            "api key",
            "-----begin",
        ]
        .iter()
        .any(|k| lower.contains(k))
        && super::filtered_text(text, false) == text
}
impl Row {
    fn valid(&self) -> bool {
        matches!(
            self.status.as_str(),
            "pending" | "in_progress" | "completed"
        ) && public(&self.content)
            && self.active_form.as_deref().is_none_or(public)
    }
}
impl Snapshot {
    pub(crate) fn valid(&self) -> bool {
        self.format == 1
            && !self.project_id.is_nil()
            && !self.queue_id.is_nil()
            && self.context_generation <= SAFE
            && self.rebuild <= SAFE
            && (1..=SAFE).contains(&self.revision)
            && self.todos.len() <= MAX_ROWS
            && self.todos.iter().all(|row| {
                row.valid()
                    && row.content.chars().count() <= MAX_TEXT
                    && row
                        .active_form
                        .as_ref()
                        .is_none_or(|s| s.chars().count() <= MAX_TEXT)
            })
    }
    fn filtered(
        project_id: Uuid,
        queue_id: Uuid,
        context_generation: u64,
        input: &Value,
    ) -> Option<Self> {
        if input.as_object()?.len() != 1 {
            return None;
        }
        let source = input["todos"].as_array()?;
        let mut truncated = source.len() > MAX_ROWS;
        let mut todos = Vec::with_capacity(source.len().min(MAX_ROWS));
        for v in source {
            if v.get("activeForm").is_some_and(|s| !s.is_string()) {
                return None;
            }
            let mut row = Row::deserialize(v).ok()?;
            if !row.valid() {
                return None;
            }
            if todos.len() == MAX_ROWS {
                continue;
            }
            for text in std::iter::once(&mut row.content).chain(row.active_form.iter_mut()) {
                if let Some((at, _)) = text.char_indices().nth(MAX_TEXT) {
                    text.truncate(at);
                    truncated = true;
                }
            }
            todos.push(row);
        }
        let snapshot = Self {
            format: 1,
            project_id,
            queue_id,
            context_generation,
            rebuild: 0,
            revision: 1,
            todos,
            truncated,
        };
        snapshot.valid().then_some(snapshot)
    }
}
struct Candidate {
    request: Uuid,
    ordinal: usize,
    fingerprint: String,
    segment: Option<usize>,
    display: Snapshot,
}
#[derive(Default)]
pub(super) struct Pending {
    scope: Option<(Uuid, u64)>,
    calls: HashMap<String, Candidate>,
    committed: Option<usize>,
    ordinal: usize,
}
fn fingerprint(value: &Value) -> String {
    digest(value.to_string().as_bytes())
}
impl Pending {
    pub(super) fn bind(&mut self, queue: Uuid, context: u64) {
        self.scope = Some((queue, context));
    }
    // Called only for a complete, validated main provider answer. Never accept
    // the CLI echo alone as evidence of the name, arguments or source.
    pub(super) fn expect(&mut self, project: Uuid, request: Uuid, answer: &Answer) {
        let Some((queue, context)) = self.scope else {
            return;
        };
        self.calls.clear();
        for call in answer.calls.iter().filter(|c| c.name == "TodoWrite") {
            self.ordinal += 1;
            if let Some(display) = Snapshot::filtered(project, queue, context, &call.arguments) {
                self.calls.insert(
                    call.id.clone(),
                    Candidate {
                        request,
                        ordinal: self.ordinal,
                        fingerprint: fingerprint(&call.arguments),
                        segment: None,
                        display,
                    },
                );
            }
        }
    }
    pub(super) fn echo(&mut self, id: &str, request: Option<Uuid>, segment: usize, input: &Value) {
        let Some(c) = self.calls.get_mut(id) else {
            return;
        };
        if Some(c.request) != request
            || c.fingerprint != fingerprint(input)
            || c.segment.is_some_and(|n| n != segment)
        {
            self.calls.remove(id);
            return;
        }
        c.segment = Some(segment);
    }
}
impl Stream {
    pub(super) fn observe_todos(&mut self, from: usize, store: &Store) {
        if self.interrupted
            || self.transport_lost
            || self.rejected
            || self.trace.conflict
            || self.outcome.is_some()
        {
            return;
        }
        let end = self.events.len();
        for pos in from..end {
            let packet = &self.events[pos];
            let Output::ToolResult {
                id,
                segment,
                failed,
                ..
            } = &packet.event
            else {
                continue;
            };
            let Some(c) = self.todos.calls.remove(id) else {
                continue;
            };
            if *failed
                || c.segment != Some(*segment)
                || self.todos.committed.is_some_and(|n| n >= c.ordinal)
                || packet.model_request_id != Some(c.request)
                || self.trace.call(id) != Some(c.request)
                || !self.trace.is_main_output(c.request)
                || !self.trace.requests.iter().any(|r| {
                    r.model_request_id == c.request
                        && r.origin == Origin::Main
                        && r.state == State::Completed
                        && r.execution_id == self.owner.execution_id
                })
            {
                continue;
            }
            self.todos.committed = Some(c.ordinal);
            let saved = store
                .session(self.owner.project_id, self.owner.chat_area)
                .and_then(|session| session.save_todos(c.display, self.owner));
            match saved {
                Ok(snapshot) => self.push(Output::NativeTodos { snapshot }),
                Err(_) => store.activity.record(
                    self.owner.project_id,
                    self.owner.chat_area,
                    None,
                    crate::storage::activity::Kind::TodoSaveError,
                ),
            }
        }
    }
}
