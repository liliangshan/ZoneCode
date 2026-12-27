//! A tagged user request starts one FIFO row. Only a validated SDK tool call can
//! create the plan or advance its cursor. The CLI's final text is never a receipt.
use super::{Instance, Status};
use crate::storage::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) const PREFIX: &str = "mcp__llsccaiTask__";
pub(super) const CREATE: &str = "create_llsccai_task_workflow";
pub(super) const UPDATE: &str = "update_llsccai_task_workflow";
const INVALID: &str = "Invalid workflow. Use unique IDs and 1–128 pending tasks.";
const DENIED: &str = "No matching task turn.";

pub(super) fn triggered(text: &str) -> bool {
    text.split_whitespace()
        .any(|word| word.eq_ignore_ascii_case("@llsccai-task"))
}

pub(super) fn definitions() -> Value {
    let text = json!({"type":"string"});
    let status = json!({"type":"string","enum":["pending","in_progress","completed"]});
    json!([
        {"name":CREATE,"description":"For @llsccai-task: read any requested project plan, then call this tool once to create an ordered workflow of concrete tasks in the user's language. Start all tasks pending. Do not execute tasks in this planning turn. The host will dispatch them in order.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["workflow","planningDocumentPath","originalUserPrompt"],"properties":{
            "planningDocumentPath":{"type":"string","description":"Project relative plan path, or empty"},"originalUserPrompt":text,
            "workflow":{"type":"object","additionalProperties":false,"required":["title","summary","tasks"],"properties":{"title":text,"summary":text,
                "tasks":{"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","additionalProperties":false,"required":["id","title","description","status"],"properties":{"id":text,"title":text,"description":text,"status":{"type":"string","enum":["pending"]}}}}
            }}
        }}},
        {"name":UPDATE,"description":"Report the current task by exact taskId. Only mark completed after doing the work. The host dispatches the next task, not you.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["updates"],"properties":{"updates":{"type":"array","minItems":1,"maxItems":1,"items":{"type":"object","additionalProperties":false,"required":["taskId","status"],"properties":{"taskId":text,"status":status}}}}}}
    ])
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan {
    title: String,
    summary: String,
    tasks: Vec<Task>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    id: String,
    title: String,
    description: String,
    status: String,
}

impl Plan {
    fn check(&self, done: usize) -> Result<()> {
        let mut ids = HashSet::new();
        if !(1..=128).contains(&self.tasks.len())
            || done >= self.tasks.len()
            || self.title.trim().is_empty()
            || self.title.len() > 1024
            || self.summary.len() > 8192
            || self.tasks.iter().enumerate().any(|(i, t)| {
                t.id.trim().is_empty()
                    || t.id.len() > 128
                    || t.id.chars().any(char::is_control)
                    || !ids.insert(&t.id)
                    || t.title.trim().is_empty()
                    || t.title.len() > 1024
                    || t.description.len() > 8192
                    || if i < done {
                        t.status != "completed"
                    } else if i == done {
                        !matches!(t.status.as_str(), "pending" | "in_progress" | "completed")
                    } else {
                        t.status != "pending"
                    }
            })
        {
            return Err(Error::InvalidData);
        }
        Ok(())
    }
}

pub(crate) fn plan(item: &Value) -> Result<Option<Plan>> {
    if item["taskFlow"] != true || item["plan"].is_null() {
        return Ok(None);
    }
    let plan = Plan::deserialize(&item["plan"]).map_err(|_| Error::InvalidData)?;
    plan.check(index(item)?)?;
    Ok(Some(plan))
}
fn index(item: &Value) -> Result<usize> {
    item["flowDone"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(Error::InvalidData)
}

pub(super) fn prompt(item: &Value) -> Result<&str> {
    let text = item["text"]
        .as_str()
        .filter(|s| triggered(s) && s.len() <= 65536 && super::submission::command(s).is_none())
        .ok_or(Error::InvalidData)?;
    let done = index(item)?;
    plan(item)?;
    if item["stepPrompt"].is_null() && done == 0 {
        return Ok(text);
    }
    item["stepPrompt"]
        .as_str()
        .filter(|s| {
            s.starts_with("CC task flow · ") && s.len() <= 100000 && !item["plan"].is_null()
        })
        .ok_or(Error::InvalidData)
}

/// No cached prompt is authoritative. Rebuild it from the current saved plan
/// before every claim (including a manual continuation after restart).
pub(super) fn refresh_prompt(item: &mut Value) -> Result<()> {
    let Some(p) = plan(item)? else {
        if index(item)? != 0 {
            return Err(Error::InvalidData);
        }
        item["stepPrompt"] = Value::Null;
        return Ok(());
    };
    let i = index(item)?;
    let task = &p.tasks[i];
    if task.status == "completed" {
        return Err(Error::InvalidData);
    }
    let path = item["planPath"].as_str().unwrap_or_default();
    if !valid_path(path) {
        return Err(Error::InvalidReference);
    }
    item["stepPrompt"] = json!(format!(
        "CC task flow · {}/{}\nExecute only this task. Use {PREFIX}{UPDATE} with the exact taskId. Only after doing the work report completed. Do not repeat a status or redo prior side effects. If blocked, explain the error and stop.\ntaskId: {}\nStatus: {}\n{}\n{}\nPlan: {}\nOriginal request: {}",
        i + 1,
        p.tasks.len(),
        json!(task.id),
        task.status,
        task.title,
        task.description,
        json!(path),
        item["text"].as_str().ok_or(Error::InvalidData)?
    ));
    Ok(())
}

fn valid_path(path: &str) -> bool {
    path.is_empty()
        || (path.len() <= 2048
            && !path.contains(['\\', ':'])
            && !path.chars().any(char::is_control)
            && path.split('/').all(|p| !matches!(p, "" | "." | "..")))
}

pub(crate) fn step_id(item: &Value) -> Result<Option<String>> {
    let i = index(item)?;
    Ok(plan(item)?.map(|p| p.tasks[i].id.clone()))
}

pub(crate) fn read_only(name: &str) -> bool {
    matches!(
        name,
        "Read" | "Grep" | "Glob" | "AskUserQuestion" | "TodoWrite" | crate::http_tool::LIST_NAME
    ) || matches!(name.strip_prefix(PREFIX), Some(UPDATE | CREATE))
}

/// Tools whose name alone says that they may change something. A third-party tool counts once
/// its request has really been sent, see Stream::end_external.
pub(crate) fn effect_by_name(name: &str) -> bool {
    !read_only(name) && !crate::mcp::owns(name)
}

pub(super) fn needs_review(item: &Value, stream: &super::stream::Stream) -> bool {
    use super::{Output, Resolution};
    if stream.flow_review
        || !stream.http.unsettled.is_empty()
        || stream.external_uncertain()
        || stream.task_delivery.is_some()
        || stream.trace.conflict
    {
        return true;
    }
    let completed = item["flowAttempt"]["observed"] == "completed";
    let mut effect = stream.flow_effect || !stream.image_spent.is_empty();
    let mut pending = HashSet::new();
    for p in &stream.events {
        match &p.event {
            Output::Tool {
                id,
                name,
                input: None,
                ..
            } => {
                effect |= effect_by_name(name);
                if !name.starts_with(PREFIX) {
                    pending.insert(id);
                }
            }
            Output::ToolResult { id, .. } => {
                pending.remove(id);
            }
            Output::Closed {
                resolution:
                    Resolution::Denied
                    | Resolution::Cancelled
                    | Resolution::Expired
                    | Resolution::Withdrawn,
                ..
            } => return true,
            _ => {}
        }
    }
    !pending.is_empty() || (effect && !completed)
}

pub(super) fn resume(item: &mut Value) -> Result<()> {
    refresh_prompt(item)?;
    let map = item.as_object_mut().ok_or(Error::InvalidData)?;
    // A deferred retry consumes its next slot at claim; an explicitly
    // reviewed interruption keeps its prior count. Only an explicit restart
    // after exhaustion begins a fresh budget.
    if let Some(c) = map.remove("continuation")
        && matches!(c["reason"].as_str(), Some("retry" | "hold"))
    {
        map.insert("resumeRetry".into(), c);
    }
    map.remove("failureReason");
    map.remove("flowAttempt");
    item["revision"] =
        super::queue::increment(item["revision"].as_u64().ok_or(Error::InvalidData)?)?.into();
    Ok(())
}

/// Consume budget in exactly the same save as the physical claim. A compact
/// request must not consume or reset a retry belonging to the subsequent step.
pub(super) fn claim(item: &mut Value, execution: uuid::Uuid) -> Result<()> {
    let i = index(item)?;
    let p = plan(item)?;
    let task = p.as_ref().map(|p| &p.tasks[i]);
    let mut used = 0;
    let retry = item
        .as_object_mut()
        .ok_or(Error::InvalidData)?
        .remove("resumeRetry");
    let c = retry.as_ref().unwrap_or(&item["continuation"]);
    if !c.is_null() {
        if c["stepId"] != json!(task.map(|t| &t.id)) {
            return Err(Error::InvalidReference);
        }
        used = c["retriesUsed"]
            .as_u64()
            .filter(|n| *n <= 3)
            .ok_or(Error::InvalidData)?;
        match c["reason"].as_str() {
            Some("retry") if used < 3 => used += 1,
            Some("hold") if retry.is_some() => {}
            Some("advance") if used == 0 => {}
            _ => return Err(Error::StaleRevision),
        }
    }
    item["flowAttempt"] = json!({"executionId":execution,"stepId":task.map(|t|&t.id),"initial":task.map(|t|&t.status),"retriesUsed":used});
    item.as_object_mut()
        .ok_or(Error::InvalidData)?
        .remove("continuation");
    Ok(())
}

/// A durable proposal is not committed progress. Neither the UI nor a later
/// execution may use it until the owning physical execution succeeds.
fn apply(item: &mut Value, name: &str, args: &Value) -> std::result::Result<Value, &'static str> {
    let done = index(item).map_err(|_| DENIED)?;
    let attempt = &item["flowAttempt"];
    if attempt["executionId"].is_null()
        || attempt["executionId"] != item["executionId"]
        || attempt["stepId"] != json!(step_id(item).map_err(|_| INVALID)?)
    {
        return Err(DENIED);
    }
    let (count, observed) = match (name, plan(item).map_err(|_| INVALID)?) {
        (CREATE, None)
            if done == 0
                && attempt["proposal"].is_null()
                && args["workflow"].to_string().len() <= 256 * 1024 =>
        {
            if !args["originalUserPrompt"].is_string()
                || args.as_object().is_none_or(|a| a.len() != 3)
            {
                return Err(INVALID);
            }
            let path = args["planningDocumentPath"]
                .as_str()
                .filter(|s| valid_path(s))
                .ok_or(INVALID)?;
            let proposed = Plan::deserialize(&args["workflow"]).map_err(|_| INVALID)?;
            proposed.check(0).map_err(|_| INVALID)?;
            if proposed.tasks.iter().any(|t| t.status != "pending") {
                return Err(INVALID);
            }
            item["flowAttempt"]["proposal"] = json!(proposed);
            item["flowAttempt"]["path"] = json!(path);
            (proposed.tasks.len(), "created")
        }
        (UPDATE, Some(p)) if item["stepPrompt"].is_string() => {
            let task = &p.tasks[done];
            let updates = args["updates"]
                .as_array()
                .filter(|v| v.len() == 1)
                .ok_or("Update only the current task.")?;
            let next = &updates[0];
            if args.as_object().is_none_or(|a| a.len() != 1)
                || next.as_object().is_none_or(|a| a.len() != 2)
                || next["taskId"] != task.id
                || attempt["initial"] != task.status
            {
                return Err("Use the exact current taskId, not its list number.");
            }
            let prior = attempt["observed"].as_str().unwrap_or(&task.status);
            let status = next["status"].as_str().ok_or(INVALID)?;
            if !matches!(
                (prior, status),
                ("pending", "in_progress" | "completed") | ("in_progress", "completed")
            ) {
                return Err("No change. Do not repeat or roll back a status.");
            }
            (p.tasks.len(), status)
        }
        _ => return Err(DENIED),
    };
    item["flowAttempt"]["observed"] = json!(observed);
    Ok(
        json!({"updated":1,"progress":format!("{done}/{count}"),"message":if observed=="in_progress" {"Perform the work now, then report completed."}else{"End this turn. The host dispatches the next task after success."}}),
    )
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Disposition {
    PlanReady,
    CreationFailed,
    AdvancedState,
    StepCommitted,
    TaskSettled,
    NoProgress,
    Exhausted,
    Hold,
}

fn classify_attempt(item: &Value, success: bool) -> Result<Disposition> {
    use Disposition::*;
    if !success {
        return Ok(Hold);
    }
    let a = &item["flowAttempt"];
    if a["executionId"].is_null()
        || a["executionId"] != item["executionId"]
        || a["stepId"] != json!(step_id(item)?)
    {
        return Err(Error::InvalidReference);
    }
    let Some(p) = plan(item)? else {
        return Ok(if a["observed"] == "created" {
            PlanReady
        } else {
            CreationFailed
        });
    };
    let i = index(item)?;
    if a["initial"] != p.tasks[i].status {
        return Err(Error::InvalidReference);
    }
    Ok(match a["observed"].as_str() {
        Some("completed") if i + 1 == p.tasks.len() => TaskSettled,
        Some("completed") => StepCommitted,
        Some("in_progress") if a["initial"] == "pending" => AdvancedState,
        None if a["retriesUsed"] == 3 => Exhausted,
        None => NoProgress,
        _ => return Err(Error::InvalidData),
    })
}

pub(super) fn checkpoint(item: &mut Value, success: bool) -> Result<Disposition> {
    use Disposition::*;
    let result = classify_attempt(item, success)?;
    let done = index(item)?;
    let used = item["flowAttempt"]["retriesUsed"].as_u64().unwrap_or(0);
    let reason = match result {
        PlanReady => {
            item["plan"] = item["flowAttempt"]["proposal"].take();
            item["planPath"] = item["flowAttempt"]["path"].take();
            if plan(item)?.is_none() {
                return Err(Error::InvalidData);
            }
            "advance"
        }
        CreationFailed => "creationFailed",
        AdvancedState => {
            item["plan"]["tasks"][done]["status"] = "in_progress".into();
            "advance"
        }
        StepCommitted | TaskSettled => {
            item["plan"]["tasks"][done]["status"] = "completed".into();
            item["flowDone"] = json!(done + 1);
            if result == TaskSettled {
                return Ok(result);
            }
            "advance"
        }
        NoProgress => "retry",
        Exhausted => "exhausted",
        Hold => {
            // Old builds could save a tentative completion directly in plan.
            if item["plan"]["tasks"][done]["status"] == "completed" {
                item["plan"]["tasks"][done]["status"] = "in_progress".into();
            }
            "hold"
        }
    };
    refresh_prompt(item)?;
    item["continuation"] = json!({"reason":reason,"stepId":step_id(item)?,"epoch":uuid::Uuid::new_v4(),"previous":item["executionId"],"retriesUsed":if reason=="advance" {0}else{used}});
    Ok(result)
}

pub(super) fn allowed(item: &Value) -> Option<&'static str> {
    if item["taskFlow"] != true || item["autoCompacting"] == true {
        return None;
    }
    Some(if item["stepPrompt"].is_string() {
        UPDATE
    } else {
        CREATE
    })
}

impl Instance {
    pub(super) fn invoke_task_tool(
        &mut self,
        params: &Value,
    ) -> std::result::Result<Value, &'static str> {
        let owner = self.stream.as_ref().ok_or(DENIED)?.owner;
        if self.state.status != Status::Running
            || self.interrupt.is_some()
            || !self.matches(owner)
            || self.flow_closing
        {
            return Err(DENIED);
        }
        let store = self.driver.clone().ok_or(DENIED)?;
        let mut q = self.read_queue(&store).map_err(|_| DENIED)?;
        let item = q.items.first_mut().ok_or(DENIED)?;
        let name = params["name"].as_str().ok_or(DENIED)?;
        let Some(claim) = self.queue.as_ref().and_then(|q| q.items.first()) else {
            return Err(DENIED);
        };
        if allowed(item) != Some(name)
            || q.head.is_none_or(|head| item["itemId"] != head.to_string())
            || item["executionId"] != json!(owner.execution_id)
            || item["queueId"] != json!(q.queue_id)
            || item["projectId"] != json!(owner.project_id)
            || item["chatArea"] != owner.chat_area.name()
            || item["revision"] != item["claimedRevision"]
            || item["itemId"] != claim["itemId"]
            || item["revision"] != claim["revision"]
            || item["flowAttempt"] != claim["flowAttempt"]
            || item["plan"] != claim["plan"]
        {
            return Err(DENIED);
        }
        let args = &params["arguments"];
        // A missing ID is compatible with older SDKs only for an unambiguous
        // grant. A supplied but malformed identity must never select that path.
        let requested = super::image_mcp::tool_use_id(params).map_err(|_| DENIED)?;
        let stream = self.stream.as_mut().ok_or(DENIED)?;
        if stream.transport_lost
            || stream.rejected
            || stream.outcome.is_some()
            || stream.interrupted
        {
            return Err(DENIED);
        }
        let mut grants = stream
            .task_calls
            .iter()
            .enumerate()
            .filter(|(_, (request, c))| {
                stream.trace.latest_main() == Some(*request)
                    && stream.trace.call(&c.id) == Some(*request)
                    && c.name.strip_prefix(PREFIX) == Some(name)
                    && c.arguments == *args
                    && requested.is_none_or(|id| id == c.id)
            });
        let (pos, (_, call)) = grants.next().ok_or(DENIED)?;
        if grants.next().is_some()
            || call.id.is_empty()
            || !stream.task_spent.insert(call.id.clone())
        {
            return Err(DENIED);
        }
        let (_, call) = stream.task_calls.swap_remove(pos);
        let result = apply(item, name, args)?;
        if name == CREATE
            && let Some(path) = args["planningDocumentPath"]
                .as_str()
                .filter(|p| !p.is_empty())
            && store.read_file(owner.project_id, path).is_err()
        {
            return Err(INVALID);
        }
        item["flowAttempt"]["callDigest"] = crate::storage::digest(call.id.as_bytes()).into();
        if self.commit(&store, &mut q).is_err() {
            if let Some(s) = self.stream.as_mut() {
                s.flow_review = true;
            }
            return Err("Workflow write failed. Stop and review the queue.");
        }
        self.queue = Some(q);
        Ok(result)
    }
}

/// Only validated, committed progress crosses IPC. Tentative statuses, ownership
/// proofs, prompts and the ticket epoch never leave the native owner.
pub(crate) fn display(item: &Value) -> Result<Option<Value>> {
    if item["taskFlow"] != true {
        return Ok(None);
    }
    let c = &item["continuation"];
    let used = item["flowAttempt"]["retriesUsed"]
        .as_u64()
        .or_else(|| c["retriesUsed"].as_u64())
        .or_else(|| item["resumeRetry"]["retriesUsed"].as_u64())
        .unwrap_or(0);
    if used > 3 {
        return Err(Error::InvalidData);
    }
    let reason = if item["state"] == "unknown" {
        "review"
    } else if item["autoCompacting"] == true {
        "maintenance"
    } else {
        match c["reason"].as_str() {
            Some(s @ ("retry" | "advance" | "exhausted" | "creationFailed" | "hold")) => s,
            None => "ready",
            _ => return Err(Error::InvalidData),
        }
    };
    Ok(Some(
        json!({"stepId":step_id(item)?,"reason":reason,"retriesUsed":used,"requiresReview":item["state"]=="unknown"}),
    ))
}

#[cfg(test)]
mod tests;
