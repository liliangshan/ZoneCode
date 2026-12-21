//! Read-only display projection. A result reference is never an instruction to send or acknowledge work.
use super::{Error, Result, Results, identifier, transcript};
use crate::storage::Event;
use serde::Serialize;
use std::{collections::HashMap, fs::File, io::Take};

/// The renderer receives text segments, not tool calls, execution controls or serialized remote payloads.
#[derive(Serialize)]
pub struct Segment {
    pub id: String,
    pub kind: &'static str,
    pub text: String,
}

/// A stable session/init row. Terminal status is localized by the shell only when no body was recorded.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub created_at: u64,
    pub segments: Vec<Segment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_result: Option<crate::providers::images::ImageResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<crate::providers::Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_trace: Option<crate::runtime::presentation::SavedTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<&'static str>,
    /// Legacy non-task rows need independent evidence, not the presence of text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_item: Option<uuid::Uuid>,
    /// A paused projection of a reviewed unknown is not an ordinary checkpoint.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) reviewed_attempt: bool,
    // Native readback only: this retired attempt and the held execution
    // were verified against the same receipt, never inferred from the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) review_successor: Option<ReviewSuccessor>,
    // Only the open snapshot can prove that these trailing claims have no row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) clear_tail: Option<Vec<uuid::Uuid>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clear_gaps: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReviewSuccessor {
    pub format: u8,
    pub execution_id: uuid::Uuid,
    pub generation: u64,
    pub turn: usize,
}

impl Message {
    /// Apply a replacement in its original segment position; other segments retain their order.
    fn patch(&mut self, id: String, text: String) {
        if let Some(old) = self.segments.iter_mut().find(|part| part.id == id) {
            old.text = text;
        } else {
            self.segments.push(Segment {
                id,
                kind: "text",
                text,
            });
        }
    }
}

/// Build one area's display in file order. The two maps have no lifetime beyond this read.
#[derive(Default)]
struct Display {
    rows: Vec<Message>,
    messages: HashMap<String, usize>,
    executions: HashMap<String, usize>,
    row_executions: HashMap<usize, String>,
}

impl Display {
    /// Create a presentation row without reusing the identity of an unrelated message.
    fn add(&mut self, id: String, role: String, created_at: u64) -> usize {
        let index = self.rows.len();
        self.messages.insert(id.clone(), index);
        self.rows.push(Message {
            id,
            role,
            created_at,
            segments: vec![],
            request_trace: None,
            image_result: None,
            usage: None,
            outcome: None,
            committed_item: None,
            reviewed_attempt: false,
            review_successor: None,
            clear_tail: None,
            clear_gaps: None,
        });
        index
    }

    /// Fold transcript patches by message and segment. A replay with another message ID is not a new result.
    fn apply(&mut self, event: Event, results: &Results<'_>) -> Result<()> {
        if event.message_id.trim().is_empty()
            || !matches!(
                event.role.as_str(),
                "user" | "assistant" | "tool" | "system"
            )
        {
            return Err(Error::InvalidData);
        }
        let execution = event
            .result_id
            .as_deref()
            .filter(|_| event.role != "user")
            .map(|id| results.references.get(id).copied().unwrap_or(id));
        if let Some(key) = execution {
            if key.trim().is_empty() {
                return Err(Error::InvalidData);
            }
            if let Some(&index) = self.executions.get(key)
                && self.rows[index].id != event.message_id
            {
                return Ok(());
            }
        }
        let index = match self.messages.get(&event.message_id) {
            Some(&index) => {
                if self.rows[index].role != event.role {
                    return Err(Error::InvalidData);
                }
                index
            }
            None => self.add(event.message_id, event.role, event.created_at),
        };
        if let Some(key) = execution {
            if self
                .row_executions
                .insert(index, key.to_owned())
                .is_some_and(|prior| prior != key)
            {
                return Err(Error::InvalidReference);
            }
            self.executions.insert(key.to_owned(), index);
        }
        let part = event.segment_id.unwrap_or_else(|| "body".into());
        if part.trim().is_empty() {
            return Err(Error::InvalidData);
        }
        let mut text = event.text;
        for attachment in event.attachments {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&attachment.name);
        }
        let row = &mut self.rows[index];
        if part == "body" && row.role == "assistant" {
            let committed = execution
                .filter(|key| row.id.strip_prefix("cli-reply-") == Some(*key))
                .and_then(|key| results.by_execution.get(key))
                .is_some_and(|r| r["status"] == "succeeded");
            row.committed_item = execution
                .filter(|k| row.id.strip_prefix("cli-reply-") == Some(*k))
                .and_then(|key| results.by_execution.get(key))
                .filter(|r| {
                    matches!(
                        r["status"].as_str(),
                        Some("succeeded" | "failed" | "cancelled")
                    )
                })
                .and_then(|r| uuid::Uuid::parse_str(r["itemId"].as_str()?).ok());
            row.request_trace = event.request_trace.and_then(|raw| {
                let mut trace = crate::runtime::presentation::SavedTrace::restore(
                    raw, &row.id, &text, committed,
                )?;
                if let Some(task) = trace.task.as_mut() {
                    if execution != Some(trace.execution_id.to_string().as_str())
                        || !task.verify(results.queue, trace.execution_id)
                    {
                        return None;
                    }
                    if task.phase != crate::runtime::presentation::Phase::Succeeded {
                        trace.final_segments.clear();
                    }
                }
                Some(trace)
            });
        }
        row.patch(part, text);
        if let Some(result) = event.image_result
            && row.role == "user"
            && row.id == result.message_id()
        {
            row.image_result = Some(result);
        }
        if row.role == "assistant" && event.usage.is_some() {
            row.usage = event.usage;
        }
        Ok(())
    }

    /// Add only missing results, in queue order. Text equality and user messages are never evidence of completion.
    fn complete(mut self, results: &Results<'_>) -> Result<Vec<Message>> {
        for result in &results.ordered {
            let key = identifier(&result["executionId"])?;
            if let Some(&index) = self.executions.get(key)
                && self.rows[index].segments.iter().any(|s| !s.text.is_empty())
            {
                // Keep partial text and its failure on the same row. Diagnostics
                // already have a localized segment and must not be counted twice.
                let row = &mut self.rows[index];
                if let Some(task) = row.request_trace.as_ref().and_then(|t| t.task.as_ref())
                    && !row.segments.iter().any(|s| s.id.starts_with("relay-"))
                {
                    use crate::runtime::presentation::Phase;
                    row.outcome = match task.phase {
                        Phase::Cancelled => Some("cancelled"),
                        Phase::Failed => Some("failed"),
                        Phase::Review => Some("unknown"),
                        _ => None,
                    };
                }
                continue;
            }
            let text = result["text"].as_str().unwrap_or_default();
            let outcome = match result["status"].as_str() {
                Some("succeeded") => Some("succeeded"),
                Some("failed") => Some("failed"),
                Some("cancelled") => Some("cancelled"),
                Some("unknown") => Some("unknown"),
                _ => None,
            };
            if text.is_empty() && outcome.is_none() {
                continue;
            }
            let index = if let Some(&index) = self.executions.get(key) {
                index
            } else {
                let mut id = format!("recovered:{key}");
                while self.messages.contains_key(&id) {
                    id.insert(0, ':');
                }
                self.add(
                    id,
                    "assistant".into(),
                    result["createdAt"].as_u64().unwrap_or_default(),
                )
            };
            self.rows[index].committed_item = result["itemId"]
                .as_str()
                .and_then(|item| uuid::Uuid::parse_str(item).ok());
            if text.is_empty() {
                self.rows[index].outcome = outcome;
            } else {
                self.rows[index].patch("body".into(), text.into());
            }
        }
        // A stored trace cannot supply this field. Verify the complete frozen
        // prefix first, including rows with malformed or absent display traces.
        for i in 0..self.rows.len() {
            let Some(trace) = self.rows[i].request_trace.as_ref() else {
                continue;
            };
            let Some(task) = trace.task.as_ref() else {
                continue;
            };
            if task.phase != crate::runtime::presentation::Phase::Cleared {
                continue;
            }
            let Some((start, attempts)) =
                task.clear_attempts(results.queue, results.project, trace.execution_id)
            else {
                self.rows[i].request_trace = None;
                continue;
            };
            let mut seen = std::collections::HashSet::new();
            let mut previous = None;
            let mut gaps = Vec::new();
            let mut tail = Vec::new();
            let valid = attempts.iter().enumerate().all(|(offset, attempt)| {
                let ordinal = start + offset;
                let Ok(id) = serde_json::from_value::<uuid::Uuid>(attempt["executionId"].clone())
                else {
                    return false;
                };
                let key = id.to_string();
                if id.is_nil() || !seen.insert(id) || results.references.contains_key(key.as_str())
                {
                    return false;
                }
                let msg = format!("cli-reply-{key}");
                if attempt.get("reviewGap").is_some() {
                    if self.executions.contains_key(&key)
                        || self.messages.contains_key(&msg)
                        || !crate::runtime::workflow::reviewed_gap(
                            attempt,
                            ordinal,
                            results.project,
                            results.queue.queue_id,
                            task.item_id,
                            id,
                        )
                    {
                        return false;
                    }
                    gaps.push(serde_json::json!({"ordinal":ordinal,"executionId":id}));
                    tail.push(id);
                    return true;
                }
                let Some(&index) = self.executions.get(&key) else {
                    return false;
                };
                if self.messages.get(&msg) != Some(&index) || previous.is_some_and(|n| n >= index) {
                    return false;
                }
                previous = Some(index);
                tail.clear();
                self.rows[index].request_trace.as_ref().is_some_and(|t| {
                    t.execution_id == id
                        && t.task.as_ref().is_some_and(|d| {
                            d.item_id == task.item_id
                                && d.anchor_id == task.anchor_id
                                && d.queue_id == task.queue_id
                        })
                })
            });
            if !valid || previous != Some(i) {
                self.rows[i].request_trace = None;
            } else if gaps.len() != tail.len() {
                self.rows[i].clear_gaps =
                    Some(serde_json::json!({"format":1,"start":start,"entries":gaps}));
            } else if !tail.is_empty() {
                self.rows[i].clear_tail = Some(tail);
            }
        }
        Ok(self.rows)
    }
}

fn row_decisions(results: &Results<'_>, r: &serde_json::Value) -> Option<Vec<serde_json::Value>> {
    let history = match (r.get("reviewDecisions"), r.get("reviewDecision")) {
        (None, None) => return Some(Vec::new()),
        (None, Some(one)) => std::slice::from_ref(one),
        (Some(serde_json::Value::Array(a)), Some(one))
            if a.len() <= 4096 && a.last() == Some(one) =>
        {
            a.as_slice()
        }
        _ => return None,
    };
    if results
        .queue
        .submissions
        .iter()
        .filter(|v| v["itemId"] == r["itemId"] || v["submissionId"] == r["submissionId"])
        .count()
        != 1
    {
        return None;
    }
    let mut prior = 0;
    let mut prior_turn = 0;
    let mut proofs = Vec::with_capacity(history.len());
    for (i, d) in history.iter().enumerate() {
        // Only a migrated first entry may use the legacy single-proof format.
        if d.get("projectId").is_none()
            && (i != 0 || history.len() == 1 && r.get("reviewDecisions").is_some())
        {
            return None;
        }
        let proof = decision(results, r, d)?;
        let version = proof["version"].as_u64()?;
        if version <= prior {
            return None;
        }
        if let Some(turn) = proof["turn"].as_u64() {
            if turn <= prior_turn {
                return None;
            }
            prior_turn = turn;
        } else if i + 1 != history.len() {
            // Review and stop remove this item. No later action can belong to it.
            return None;
        }
        prior = version;
        proofs.push(proof);
    }
    Some(proofs)
}

pub(super) fn can_append_decision(
    results: &Results<'_>,
    r: &serde_json::Value,
    execution: uuid::Uuid,
) -> bool {
    let Some(previous) = row_decisions(results, r) else {
        return false;
    };
    let mut seen = std::collections::HashSet::from([execution.to_string()]);
    previous.len() < 4096
        && previous.iter().all(|d| {
            d["action"] == "retryStep"
                && d["executionId"]
                    .as_str()
                    .is_some_and(|id| seen.insert(id.to_owned()))
        })
}

// Validate the original order before sorting across independent submissions.
// An invalid list is never downgraded to the single compatibility field.
pub(super) fn verified_decisions(results: &Results<'_>) -> Vec<serde_json::Value> {
    use std::collections::HashSet;
    let mut decisions = Vec::new();
    let mut executions = HashSet::new();
    let mut versions = HashSet::new();
    for r in &results.queue.submissions {
        let Some(history) = row_decisions(results, r) else {
            continue;
        };
        for proof in history {
            if !versions.insert(proof["version"].as_u64())
                || !executions.insert(proof["executionId"].as_str().unwrap_or_default().to_owned())
            {
                return Vec::new();
            }
            decisions.push(proof);
        }
    }
    decisions.sort_unstable_by_key(|d| d["version"].as_u64());
    decisions
}

pub(super) fn decision(
    results: &Results<'_>,
    r: &serde_json::Value,
    d: &serde_json::Value,
) -> Option<serde_json::Value> {
    use serde_json::json;
    let q = results.queue;
    let version = d["version"].as_u64()?;
    let generation = d["generation"].as_u64()?;
    let parse = |v: &serde_json::Value| {
        uuid::Uuid::parse_str(v.as_str()?)
            .ok()
            .filter(|key| !key.is_nil())
    };
    let item = parse(&r["itemId"])?;
    let execution = parse(&d["executionId"])?;
    if d["format"] != 1
        || generation == 0
        || version > q.version
        || version <= r["version"].as_u64()?
        || r["projectId"] != json!(results.project)
        || r["chatArea"] != results.area.name()
        || r["queueId"] != json!(q.queue_id)
        || d["itemId"] != r["itemId"]
        || d["queueId"] != r["queueId"]
        || d["submissionId"] != r["submissionId"]
        || parse(&r["submissionId"]).is_none()
    {
        return None;
    }
    // v1 legacy storage has exactly eight keys; routing and attempt fields
    // were projected on read. Current entries must match the entire proof.
    let legacy = d.as_object()?.len() == 8 && d.get("projectId").is_none();
    let mut proof = json!({"format":1,"action":d["action"],"executionId":execution,"itemId":item,
        "generation":generation,"version":version,"projectId":results.project,"chatArea":results.area,"queueId":q.queue_id,"submissionId":r["submissionId"]});
    match d["action"].as_str()? {
        "review" | "stop" => {
            let result = results.by_execution.get(execution.to_string().as_str())?;
            if result["status"] != "unknown"
                || result["reviewed"] != true
                || result["itemId"] != r["itemId"]
                || q.items.iter().any(|i| i["itemId"] == r["itemId"])
            {
                return None;
            }
            let owner = &r["execution"];
            if owner["executionId"] != d["executionId"]
                || owner["projectId"] != r["projectId"]
                || owner["chatArea"] != r["chatArea"]
            {
                return None;
            }
            // Legacy generation identified the reviewing process, not the original owner.
            proof["generation"] = json!(owner["generation"].as_u64().filter(|v| *v > 0)?);
        }
        "retryStep" => {
            let attempts = r["attempts"].as_array()?;
            let mut found = attempts
                .iter()
                .enumerate()
                .filter(|(_, a)| a["executionId"] == d["executionId"]);
            let (index, a) = found.next()?;
            let turn = index + 1;
            if found.next().is_some()
                || turn > 1_000_000
                || a["status"] != "unknown"
                || results
                    .by_execution
                    .contains_key(execution.to_string().as_str())
                || a.get("reviewGap").is_some()
                    && !crate::runtime::workflow::reviewed_gap(
                        a,
                        turn,
                        results.project,
                        q.queue_id,
                        item,
                        execution,
                    )
            {
                return None;
            }
            let first = r["displayStartTurn"].as_u64().unwrap_or(1).checked_sub(1)? as usize;
            if first > index || attempts.get(first)?["executionId"] != r["displayAnchor"] {
                return None;
            }
            proof["anchorId"] = json!(parse(&r["displayAnchor"])?);
            proof["turn"] = json!(turn);
            proof["flowDone"] = a["index"].clone();
            proof["stepId"] = a["stepId"].clone();
            if (!legacy || a.get("generation").is_some()) && a["generation"] != d["generation"] {
                return None;
            }
            if legacy
                && a["compaction"] == true
                && let Some(head) = q.items.first()
                && head["itemId"] == r["itemId"]
                && head["taskFlow"] == true
                && head["displayTurn"] == turn
            {
                proof["stepId"] = json!(crate::runtime::task_mcp::step_id(head).ok()?);
            }
            // A matching visible waiting row would let a historical entry act
            // as the current proof. Check fields that never cross the IPC boundary.
            if q.paused.as_deref() == Some("manual")
                && q.items.first().is_some_and(|head| {
                    head["state"] == "waiting"
                        && head["itemId"] == r["itemId"]
                        && head["displayTurn"] == turn
                })
                && !active_decision(q, &proof)
            {
                return None;
            }
        }
        _ => return None,
    }
    (legacy || *d == proof).then_some(proof)
}

pub(super) fn active_decision(q: &super::Queue, d: &serde_json::Value) -> bool {
    if d["action"] != "retryStep" {
        return true;
    }
    let Some(head) = q.items.first() else {
        return false;
    };
    q.head.is_none()
        && q.paused.as_deref() == Some("manual")
        && head["state"] == "waiting"
        && head["executionId"].is_null()
        && head["phase"].is_null()
        && head["claimedRevision"].is_null()
        && head["itemId"] == d["itemId"]
        && head["submissionId"] == d["submissionId"]
        && head["displayAnchor"] == d["anchorId"]
        && head["displayTurn"] == d["turn"]
        && head["flowDone"] == d["flowDone"]
        && q.submissions.iter().any(|r| {
            r["submissionId"] == d["submissionId"]
                && r["execution"].is_null()
                && r.get("cleared").is_none()
                && r["attempts"]
                    .as_array()
                    .is_some_and(|a| d["turn"] == a.len())
        })
        && (head["taskFlow"] != true
            || crate::runtime::task_mcp::step_id(head)
                .is_ok_and(|s| serde_json::json!(s) == d["stepId"]))
}

/// Use the same held-attempt projection in the open view and in read-only
/// history. A new claim, explicit clear or unresolved successor takes priority.
pub(super) fn project_kept(
    messages: &mut [Message],
    results: &Results<'_>,
    decisions: &[serde_json::Value],
) -> Option<serde_json::Value> {
    use crate::runtime::presentation::Phase;
    let current = decisions
        .iter()
        .rev()
        .find(|d| active_decision(results.queue, d))?;
    if current["action"] == "retryStep" {
        let kept: HashMap<_, _> = decisions
            .iter()
            .filter(|d| {
                d["action"] == "retryStep"
                    && d["itemId"] == current["itemId"]
                    && d["anchorId"] == current["anchorId"]
                    && d["turn"].as_u64() <= current["turn"].as_u64()
            })
            .filter_map(|d| Some((d["executionId"].as_str()?, d["turn"].as_u64()?)))
            .collect();
        for message in messages {
            if let Some(trace) = message.request_trace.as_mut()
                && let Some(turn) = kept.get(trace.execution_id.to_string().as_str())
                && let Some(task) = trace.task.as_mut()
                && task.phase == Phase::Review
                && current["anchorId"] == task.anchor_id.to_string()
                && current["itemId"] == task.item_id.to_string()
                && task.view_revision == turn * 1_000_000 + 999_999
            {
                task.phase = Phase::Paused;
                message.reviewed_attempt = true;
            }
        }
    }
    // Preserve the original public single-proof schema for older readers.
    let mut one = current.clone();
    one.as_object_mut()?.remove("submissionId");
    Some(one)
}

/// Correlate a missed checkpoint with a later held claim. Only the open-area
/// reader needs this proof; it is not written to the transcript or a report.
pub(super) fn bind_review(
    messages: &mut [Message],
    results: &Results<'_>,
    project: uuid::Uuid,
    area: super::Area,
) {
    use crate::runtime::{Execution, presentation::Phase};
    use serde_json::json;
    let q = results.queue;
    let (Some(head), Some(item), Some(_)) = (q.head, q.items.first(), &q.paused) else {
        return;
    };
    if item["state"] != "unknown"
        || item["itemId"] != json!(head)
        || head.is_nil()
        || item["projectId"] != json!(project)
        || item["chatArea"] != area.name()
        || item["queueId"] != json!(q.queue_id)
        || !matches!(item["phase"].as_str(), Some("claimed" | "written"))
    {
        return;
    }
    let mut receipts = q
        .submissions
        .iter()
        .filter(|r| r["itemId"] == item["itemId"]);
    let Some(r) = receipts.next() else { return };
    let (Some(attempts), Ok(owner)) = (
        r["attempts"].as_array(),
        serde_json::from_value::<Execution>(r["execution"].clone()),
    ) else {
        return;
    };
    let turn = attempts.len() + 1;
    if receipts.next().is_some()
        || r.get("cleared").is_some()
        || owner.generation == 0
        || owner.execution_id.is_nil()
        || owner.project_id != project
        || owner.chat_area != area
        || item["executionId"] != json!(owner.execution_id)
        || r["projectId"] != item["projectId"]
        || r["chatArea"] != item["chatArea"]
        || r["queueId"] != item["queueId"]
        || !r["submissionId"].is_string()
        || r["submissionId"] != item["submissionId"]
        || r["displayAnchor"] != item["displayAnchor"]
        || !(2..=1_000_000).contains(&turn)
        || item["displayTurn"] != turn
    {
        return;
    }
    let mut ids = std::collections::HashSet::new();
    ids.insert(owner.execution_id);
    for a in attempts {
        let Ok(id) = serde_json::from_value::<uuid::Uuid>(a["executionId"].clone()) else {
            return;
        };
        if id.is_nil()
            || !ids.insert(id)
            || results.by_execution.contains_key(id.to_string().as_str())
        {
            return;
        }
    }
    let proof = ReviewSuccessor {
        format: 1,
        execution_id: owner.execution_id,
        generation: owner.generation,
        turn,
    };
    // A later explicit review is a boundary: never link past a failed or
    // unverified attempt. TaskDelta::verify already validated the original alias.
    let start = attempts
        .iter()
        .rposition(|a| a["status"] != "succeeded")
        .map_or(0, |i| i + 1);
    for row in messages {
        let Some(trace) = row.request_trace.as_ref() else {
            continue;
        };
        let Some(task) = trace.task.as_ref() else {
            continue;
        };
        let ordinal = (task.view_revision / 1_000_000) as usize;
        if task.phase == Phase::Review
            && task.item_id == head
            && task.queue_id == q.queue_id
            && (start + 1..turn).contains(&ordinal)
            && attempts[ordinal - 1]["executionId"] == json!(trace.execution_id)
        {
            row.review_successor = Some(proof);
        }
    }
}

/// Stream a frozen prefix on demand. No write-back is needed, including for archives and torn tails.
pub(in crate::storage) fn rebuild(
    snapshot: Take<File>,
    results: &Results<'_>,
) -> Result<Vec<Message>> {
    let mut display = Display::default();
    let mut validation = Ok(());
    transcript::visit(snapshot, |event| {
        if validation.is_ok() {
            validation = display.apply(event, results);
        }
    })?;
    validation?;
    display.complete(results)
}
