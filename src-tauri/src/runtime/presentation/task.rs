//! Display-only, versioned execution delta. The queue, never the transcript,
//! establishes whether an execution retired or settled its logical item.
use super::{Output, Stream};
use crate::runtime::stream::CallState;
use crate::storage::{Error, Queue, Result, digest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    BetweenSteps,
    Cleared,
    Paused,
    Succeeded,
    Failed,
    Cancelled,
    #[default]
    Review,
}
// A clear is a disposition of a receipt, not a fabricated execution.
// The last physical revision ends in 999999. Its immediate successor is
// reserved for this irreversible display update, never for a new claim.
pub(in crate::runtime) fn record_clear(q: &mut Queue, pos: usize, revision: u64) -> Result<()> {
    let row = &q.items[pos];
    let mut receipts = q
        .submissions
        .iter_mut()
        .filter(|r| r["itemId"] == row["itemId"]);
    let r = receipts.next().ok_or(Error::InvalidReference)?;
    if receipts.next().is_some()
        || r["queueId"] != q.queue_id.to_string()
        || r["submissionId"] != row["submissionId"]
        || r["projectId"] != row["projectId"]
        || r["chatArea"] != row["chatArea"]
        || !r["execution"].is_null()
        || r.get("cleared").is_some()
        || q.results.iter().any(|v| v["itemId"] == row["itemId"])
    {
        return Err(Error::InvalidReference);
    }
    let attempts = r["attempts"].as_array();
    let last = attempts
        .and_then(|a| a.last())
        .map(|a| a["executionId"].clone())
        .unwrap_or(Value::Null);
    let turn = attempts.map_or(0, Vec::len);
    if (turn > 0
        && last
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .is_none())
        || row["displayAnchor"] != r["displayAnchor"]
        || row.get("displayTurn").is_some_and(|n| n != turn)
    {
        return Err(Error::InvalidReference);
    }
    r["cleared"] = serde_json::json!({"format":1,"chatArea":row["chatArea"],"queueId":q.queue_id,"itemId":row["itemId"],"submissionId":row["submissionId"],"anchorId":r["displayAnchor"],"executionId":last,"turn":turn,"revision":revision,"version":q.version.checked_add(1).ok_or(Error::InvalidData)?});
    Ok(())
}
// A reviewed crash may have no assistant row. Project the disposition onto
// the preceding visible turn, but never skip an unproven or successful turn.
fn last_visible<'a>(q: &Queue, r: &Value, attempts: &'a [Value]) -> Option<&'a str> {
    let parse = |v: &Value| Uuid::parse_str(v.as_str()?).ok();
    for (i, row) in attempts.iter().enumerate().rev() {
        if row.get("reviewGap").is_none() {
            return row["executionId"].as_str();
        }
        if !crate::runtime::workflow::reviewed_gap(
            row,
            i + 1,
            parse(&r["projectId"])?,
            q.queue_id,
            parse(&r["itemId"])?,
            parse(&row["executionId"])?,
        ) {
            return None;
        }
    }
    None
}
/// A flow may be cleared before its first turn, with no execution or transcript.
pub(in crate::runtime) fn confirmed_clear(q: &Queue, r: &Value) -> bool {
    let c = &r["cleared"];
    let attempts = r["attempts"].as_array();
    let last = attempts.and_then(|a| a.last());
    c["format"] == 1
        && c["chatArea"] == r["chatArea"]
        && c["queueId"] == r["queueId"]
        && c["itemId"] == r["itemId"]
        && c["submissionId"] == r["submissionId"]
        && c["anchorId"] == r["displayAnchor"]
        && c["turn"] == attempts.map_or(0, Vec::len)
        && c["revision"].as_u64().is_some_and(|n| n > 0)
        && c["version"]
            .as_u64()
            .is_some_and(|v| v <= q.version && r["version"].as_u64().is_some_and(|n| v > n))
        && r["execution"].is_null()
        && !q
            .items
            .iter()
            .chain(&q.results)
            .any(|i| i["itemId"] == r["itemId"])
        && match last {
            None => {
                c.get("executionId") == Some(&Value::Null)
                    && r["displayAnchor"].is_null()
                    && (attempts.is_some() || r.get("attempts").is_none())
            }
            Some(a) => {
                a["executionId"] == c["executionId"]
                    && c["executionId"]
                        .as_str()
                        .is_some_and(|id| Uuid::parse_str(id).is_ok_and(|id| !id.is_nil()))
            }
        }
}
fn cleared(q: &Queue, r: &Value, execution: &str) -> bool {
    let c = &r["cleared"];
    c["format"] == 1
        && c["queueId"] == q.queue_id.to_string()
        && c["queueId"] == r["queueId"]
        && c["itemId"] == r["itemId"]
        && c["submissionId"] == r["submissionId"]
        && c["anchorId"] == r["displayAnchor"]
        && c["revision"].as_u64().is_some_and(|n| n > 0)
        && c["version"]
            .as_u64()
            .is_some_and(|n| n <= q.version && n > r["version"].as_u64().unwrap_or(0))
        && r["execution"].is_null()
        && r["attempts"].as_array().is_some_and(|a| {
            c["turn"] == a.len()
                && a.len() <= 1_000_000
                && a.last()
                    .is_some_and(|v| v["executionId"] == c["executionId"])
                && last_visible(q, r, a) == Some(execution)
        })
        && !q
            .items
            .iter()
            .chain(&q.results)
            .any(|i| i["itemId"] == r["itemId"])
}
impl Phase {
    pub(crate) fn resolve(q: &Queue, item: Uuid, execution: Uuid) -> Self {
        let key = execution.to_string();
        let item = item.to_string();
        if let Some(r) = q
            .results
            .iter()
            .rev()
            .find(|r| r["executionId"] == key && r["itemId"] == item)
        {
            return match r["status"].as_str() {
                Some("succeeded") => Self::Succeeded,
                Some("failed") => Self::Failed,
                Some("cancelled") => Self::Cancelled,
                _ => Self::Review,
            };
        }
        if q.submissions
            .iter()
            .any(|r| r["itemId"] == item && cleared(q, r, &key))
        {
            return Self::Cleared;
        }
        let Some(attempt) = q
            .submissions
            .iter()
            .find(|s| s["itemId"] == item)
            .and_then(|s| s["attempts"].as_array())
            .and_then(|a| a.iter().find(|r| r["executionId"] == key))
        else {
            return Self::Review;
        };
        match attempt["status"].as_str() {
            Some("cancelled") => Self::Cancelled,
            Some("failed") => Self::Paused,
            Some("succeeded") => {
                let current = q.items.iter().find(|i| i["itemId"] == item);
                if current.is_some_and(|i| i["state"] == "unknown") {
                    Self::Review
                } else if q.paused.is_some() && current.is_some_and(|i| i["executionId"].is_null())
                {
                    Self::Paused
                } else {
                    Self::BetweenSteps
                }
            }
            _ => Self::Review,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskDelta {
    pub queue_id: Uuid,
    pub item_id: Uuid,
    pub anchor_id: Uuid,
    pub view_revision: u64,
    pub elapsed_ms: Option<u64>,
    pub tools: Vec<ToolSummary>,
    pub truncated: bool,
    pub compaction: bool,
    /// What the provider returned for display, on this computer only. Kept apart from the reply's
    /// text, so that task details and remote reports, which read that text, never contain it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thinking: Vec<Thinking>,
    // A projection hint only. verify() replaces it from queue evidence on every read.
    #[serde(default)]
    pub phase: Phase,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Thinking {
    pub segment: usize,
    pub model_request_id: Option<Uuid>,
    pub text: String,
}
/// Bytes per execution. A later block is left out as a whole instead of being cut.
const THINKING: usize = 512 * 1024;
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolSummary {
    pub segment: usize,
    pub model_request_id: Option<Uuid>,
    pub call_id: String,
    pub name: String,
    pub status: ToolStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_report: Option<crate::runtime::stream::HttpReport>,
    pub boundary: usize,
    /// A third-party tool, by the names the user knows. Never arguments or results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<ExternalName>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExternalName {
    pub service: String,
    pub tool: String,
}
impl ExternalName {
    fn valid(&self) -> bool {
        [&self.service, &self.tool].into_iter().all(|name| {
            !name.is_empty() && name.len() <= 512 && !name.chars().any(char::is_control)
        })
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolStatus {
    Success,
    Failed,
    Pending,
    /// A third-party call that was never sent.
    NotRun,
    /// A third-party call that was sent without a known result.
    Unknown,
}

fn public_name(name: &str) -> &str {
    match name {
        "Read" | "Write" | "Edit" | "Bash" | "Grep" | "Glob" | "WebSearch" | "WebFetch"
        | "TodoWrite" | "NotebookEdit" | "AskUserQuestion" | "Agent" | "Task" | "Tool"
        | "Workflow" => name,
        s if s.starts_with(crate::runtime::task_mcp::PREFIX) => "Workflow",
        _ => "Tool",
    }
}

impl TaskDelta {
    pub(in crate::runtime) fn capture(
        stream: &Stream,
        queue_id: Uuid,
        item: &Value,
    ) -> Result<Self> {
        let parse = |key: &str| {
            item[key]
                .as_str()
                .and_then(|v| Uuid::parse_str(v).ok())
                .ok_or(Error::InvalidReference)
        };
        let turn = item["displayTurn"]
            .as_u64()
            .filter(|n| (1..=1_000_000).contains(n))
            .ok_or(Error::InvalidReference)?;
        let mut tools = Vec::<ToolSummary>::new();
        let mut slots = HashMap::new();
        let mut boundary = 0;
        let mut truncated = false;
        let compaction = item["autoCompacting"] == true;
        let mut thinking = Vec::<Thinking>::new();
        for p in &stream.events {
            match &p.event {
                Output::Tool {
                    segment,
                    id,
                    name,
                    input: None,
                } => {
                    if tools.len() >= 1024 {
                        truncated = true;
                        continue;
                    }
                    slots.insert(*segment, tools.len());
                    tools.push(ToolSummary {
                        segment: *segment,
                        model_request_id: p.model_request_id,
                        call_id: digest(id.as_bytes()),
                        name: public_name(name).to_owned(),
                        status: ToolStatus::Pending,
                        http_report: stream.final_http_report(id),
                        boundary,
                        external: None,
                    });
                }
                Output::ToolResult {
                    segment,
                    id,
                    failed,
                    ..
                } => {
                    // The CLI may call a stopped call failed. The host knows better.
                    if let Some(&pos) = slots.get(segment)
                        && tools[pos].call_id == digest(id.as_bytes())
                        && matches!(tools[pos].status, ToolStatus::Pending)
                    {
                        tools[pos].status = if *failed {
                            ToolStatus::Failed
                        } else {
                            ToolStatus::Success
                        };
                    }
                }
                Output::External {
                    segment,
                    id,
                    service,
                    tool,
                    state,
                    ..
                } => {
                    if let Some(&pos) = slots.get(segment)
                        && tools[pos].call_id == digest(id.as_bytes())
                    {
                        let name = ExternalName {
                            service: service.clone(),
                            tool: tool.clone(),
                        };
                        tools[pos].external = name.valid().then_some(name);
                        tools[pos].status = match state {
                            CallState::NotRun => ToolStatus::NotRun,
                            CallState::Unknown => ToolStatus::Unknown,
                            CallState::Open | CallState::Waiting => ToolStatus::Pending,
                        };
                    }
                }
                Output::Thinking { segment, delta } => {
                    boundary += 1;
                    if let Some(last) = thinking.last_mut()
                        && last.segment == *segment
                    {
                        last.text.push_str(delta);
                    } else {
                        thinking.push(Thinking {
                            segment: *segment,
                            model_request_id: p.model_request_id,
                            text: delta.clone(),
                        });
                    }
                }
                Output::Question { .. } | Output::Permission { .. } | Output::Compacting => {
                    boundary += 1
                }
                _ => {}
            }
        }
        let mut used = 0;
        let mut seen = HashSet::new();
        thinking.retain(|part| {
            if compaction || part.text.trim().is_empty() {
                return false;
            }
            let kept = part.segment <= 8192
                && used + part.text.len() <= THINKING
                && seen.insert(part.segment);
            if kept {
                used += part.text.len();
            }
            truncated |= !kept;
            kept
        });
        Ok(Self {
            queue_id,
            item_id: parse("itemId")?,
            anchor_id: parse("displayAnchor")?,
            view_revision: turn * 1_000_000 + 999_999,
            elapsed_ms: stream.clock.as_ref().map(|c| c.snapshot().elapsed_ms),
            tools,
            truncated,
            compaction,
            thinking,
            phase: Phase::Review,
        })
    }
    pub(super) fn valid(&self, requests: &HashSet<Uuid>, segments: &mut HashSet<usize>) -> bool {
        self.view_revision % 1_000_000 == 999_999
            && (1..=1_000_000).contains(&(self.view_revision / 1_000_000))
            && self.elapsed_ms.is_none_or(|n| n <= super::MAX_COUNTER)
            && self.thinking.iter().map(|t| t.text.len()).sum::<usize>() <= THINKING
            && self.thinking.iter().all(|t| {
                t.segment <= 8192
                    && !t.text.trim().is_empty()
                    && segments.insert(t.segment)
                    && t.model_request_id.is_none_or(|r| requests.contains(&r))
            })
            && self.tools.len() <= 1024
            && self.tools.iter().all(|t| {
                t.segment <= 8192
                    && segments.insert(t.segment)
                    && t.boundary <= 65536
                    && t.model_request_id.is_none_or(|r| requests.contains(&r))
                    && public_name(&t.name) == t.name
                    && t.external.as_ref().is_none_or(ExternalName::valid)
                    && t.call_id.len() == 64
                    && t.call_id.bytes().all(|b| b.is_ascii_hexdigit())
            })
    }
    /// Resolve a retired receipt against its submission area, never the tab
    /// currently viewing it. Only the reader can attest to the frozen prefix.
    pub(crate) fn clear_attempts<'a>(
        &self,
        q: &'a Queue,
        project: Uuid,
        execution: Uuid,
    ) -> Option<(usize, &'a [Value])> {
        let r = q
            .submissions
            .iter()
            .find(|s| s["itemId"] == self.item_id.to_string())?;
        let origin = serde_json::from_value::<crate::storage::Area>(r["chatArea"].clone()).ok()?;
        let submission = Uuid::parse_str(r["submissionId"].as_str()?).ok()?;
        if self.phase != Phase::Cleared
            || r["projectId"] != project.to_string()
            || submission.is_nil()
            || r["cleared"]
                .get("chatArea")
                .is_some_and(|v| v != origin.name())
            || q.submissions
                .iter()
                .filter(|s| s["submissionId"] == r["submissionId"])
                .count()
                != 1
            || !cleared(q, r, &execution.to_string())
        {
            return None;
        }
        let start = r.get("displayStartTurn").map_or(Some(1), Value::as_u64)? as usize;
        let attempts = r["attempts"].as_array()?.get(start.checked_sub(1)?..)?;
        (attempts.len() <= 4096).then_some((start, attempts))
    }
    /// A saved phase is not evidence. Cross-check the first claim, attempt ordinal
    /// and exact submission before allowing a delta to share an assistant row.
    pub(crate) fn verify(&mut self, q: &Queue, execution: Uuid) -> bool {
        if self.queue_id != q.queue_id || self.item_id.is_nil() || self.anchor_id.is_nil() {
            return false;
        }
        let item = self.item_id.to_string();
        let mut records = q.submissions.iter().filter(|s| s["itemId"] == item);
        let Some(record) = records.next() else {
            return false;
        };
        if records.next().is_some()
            || record["queueId"] != q.queue_id.to_string()
            || record["displayAnchor"] != self.anchor_id.to_string()
        {
            return false;
        }
        let attempts = record["attempts"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        // A task upgraded mid-workflow may have legacy attempts preceding its
        // first structured claim. Neither file's display alias alone is proof.
        let first = record["displayStartTurn"].as_u64().unwrap_or(1);
        let turn = self.view_revision / 1_000_000;
        if !(1..=turn).contains(&first) || turn > 1_000_000 {
            return false;
        }
        let claim = |ordinal: u64| {
            let index = (ordinal - 1) as usize;
            if index == attempts.len() {
                Some(&record["execution"])
            } else {
                attempts.get(index)
            }
        };
        let key = execution.to_string();
        if claim(first).is_none_or(|v| v["executionId"] != self.anchor_id.to_string())
            || claim(turn).is_none_or(|v| v["executionId"] != key)
            || attempts
                .iter()
                .take((turn - 1) as usize)
                .any(|a| a["executionId"] == key)
        {
            return false;
        }
        self.phase = Phase::resolve(q, self.item_id, execution);
        if self.phase == Phase::Cleared {
            // Fence even the final reviewed claim's live revision. Do not
            // invent an assistant event or an alias for a missing reply.
            self.view_revision = (attempts.len() as u64 + 1) * 1_000_000;
        }
        true
    }
}
