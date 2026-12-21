//! A workflow occupies exactly one FIFO row. The cursor counts committed successes, never attempts.
use crate::storage::{Error, Queue, Result};
use serde_json::{Value, json};
use uuid::Uuid;

/// Validate the immutable plan at submission and again on recovery. Never execute a stored slash command.
pub(crate) fn steps(text: &str) -> Result<Vec<&str>> {
    let lines: Vec<_> = text.lines().take(33).collect();
    if !(2..=32).contains(&lines.len())
        || lines.iter().any(|line| {
            line.trim().is_empty()
                || line.len() > 8192
                || super::submission::command(line).is_some()
        })
    {
        return Err(Error::InvalidData);
    }
    Ok(lines)
}

/// Derive the exact next prompt from the committed cursor, never from the UI or a model-generated status.
pub(crate) fn prompt(item: &Value) -> Result<&str> {
    if item["taskFlow"] == true {
        return super::task_mcp::prompt(item);
    }
    let text = item["text"].as_str().ok_or(Error::InvalidData)?;
    if let Some(done) = item.get("flowDone") {
        let index = done
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(Error::InvalidData)?;
        return steps(text)?.get(index).copied().ok_or(Error::InvalidData);
    }
    Ok(text)
}

/// Only a native compaction claim may substitute the internal command for the waiting user payload.
pub(crate) fn frame(item: &Value) -> Result<&str> {
    if item["autoCompacting"] == true {
        Ok("/compact")
    } else {
        prompt(item)
    }
}

/// Only a recorded manual review can explain a missing reply. History and
/// the display disposition must agree on the exact execution and ordinal.
pub(crate) fn reviewed_gap(
    row: &Value,
    ordinal: usize,
    project: Uuid,
    queue: Uuid,
    item: Uuid,
    execution: Uuid,
) -> bool {
    let gap = &row["reviewGap"];
    let matches_id = |key: &str, id: Uuid| {
        !id.is_nil() && gap[key].as_str().and_then(|s| Uuid::parse_str(s).ok()) == Some(id)
    };
    row["status"] == "unknown"
        && gap["format"] == 1
        && gap["action"] == "retryStep"
        && gap["missing"] == true
        && matches_id("projectId", project)
        && matches_id("queueId", queue)
        && matches_id("itemId", item)
        && matches_id("executionId", execution)
        && gap["ordinal"] == ordinal
        && gap["revision"].as_u64().is_some_and(|n| n > 0)
        && matches!(gap["phase"].as_str(), Some("claimed" | "written"))
}

/// Match a retired attempt on close or duplicate delivery without settling the new owner of this row.
pub(crate) fn retired(q: &Queue, execution: Uuid, outcome: &str) -> bool {
    q.submissions.iter().any(|record| {
        record["attempts"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["executionId"] == execution.to_string() && row["status"] == outcome)
        })
    })
}

/// Atomically retire an internal execution and retain its FIFO position. Return false for ordinary
/// terminal settlement. Unknown attempts require an explicit, versioned review before this can run.
pub(crate) fn checkpoint(q: &mut Queue, execution: Uuid, outcome: &str) -> Result<bool> {
    let item = q.items.first_mut().ok_or(Error::StaleRevision)?;
    let compact = item["autoCompacting"] == true;
    let flow = item.get("flowDone").is_some();
    if !compact && !flow {
        return Ok(false);
    }
    if item["executionId"] != execution.to_string()
        || q.head.is_none_or(|h| item["itemId"] != h.to_string())
    {
        return Err(Error::StaleRevision);
    }
    let record = q
        .submissions
        .iter_mut()
        .find(|row| {
            row["itemId"] == item["itemId"]
                && row["submissionId"] == item["submissionId"]
                && row["execution"]["executionId"] == item["executionId"]
        })
        .ok_or(Error::InvalidReference)?;
    let mut last = false;
    let mut disposition = None;
    let index = item["flowDone"].as_u64();
    if !compact {
        prompt(item)?;
        if item["taskFlow"] == true {
            use super::task_mcp::Disposition;
            let result = super::task_mcp::checkpoint(item, outcome == "succeeded")?;
            last = result == Disposition::TaskSettled;
            match result {
                Disposition::CreationFailed => q.paused = Some("failed".into()),
                Disposition::Exhausted => q.paused = Some("noProgress".into()),
                _ => {}
            }
            disposition = Some(result);
        } else if outcome == "succeeded" {
            let next = index.ok_or(Error::InvalidData)? + 1;
            last = next == steps(item["text"].as_str().ok_or(Error::InvalidData)?)?.len() as u64;
            item["flowDone"] = next.into();
        }
    }
    if compact && item["taskFlow"] == true && !item["continuation"].is_null() {
        // A maintenance turn replaces the delayed owner, not the pending retry.
        item["continuation"]["previous"] = json!(execution);
        item["continuation"]["epoch"] = json!(Uuid::new_v4());
    }
    let controls = record
        .as_object_mut()
        .ok_or(Error::InvalidData)?
        .remove("controls");
    let generation = record["execution"]["generation"].clone();
    let attempts = record
        .as_object_mut()
        .ok_or(Error::InvalidData)?
        .entry("attempts")
        .or_insert_with(|| json!([]));
    let mut attempt = json!({
        "executionId": execution, "status": outcome, "index": index, "compaction": compact, "controls": controls
    });
    if outcome == "unknown" {
        // Keep physical ownership before clearing record.execution. A review
        // after process replacement belongs to the old attempt, not the caller.
        attempt["generation"] = generation;
        if compact && item["taskFlow"] == true {
            attempt["stepId"] = json!(super::task_mcp::step_id(item)?);
        }
    }
    if let Some(result) = disposition {
        if let Some(physical) = item["physicalOutcome"].as_str() {
            attempt["physicalOutcome"] = json!(physical);
            attempt["disposition"] = json!("needsReview");
        } else {
            attempt["disposition"] = json!(result);
        }
        attempt["stepId"] = item["flowAttempt"]["stepId"].clone();
        attempt["retriesUsed"] = item["flowAttempt"]["retriesUsed"].clone();
        attempt["flowDone"] = item["flowDone"].clone();
        item.as_object_mut()
            .ok_or(Error::InvalidData)?
            .remove("flowAttempt");
    }
    // These are cumulative snapshots, never durations to add to the next step.
    for field in ["elapsedMs", "lastModelResponseAtMs"] {
        if let Some(ms) = item[field].as_u64().filter(|v| *v <= 9_007_199_254_740_991) {
            attempt[field] = ms.into();
        }
    }
    attempts
        .as_array_mut()
        .ok_or(Error::InvalidData)?
        .push(attempt);
    if last {
        return Ok(false);
    }
    let fields = item.as_object_mut().ok_or(Error::InvalidData)?;
    for field in [
        "phase",
        "executionId",
        "physicalOutcome",
        "requiresReview",
        "claimedRevision",
        "claimEpoch",
        "modelRole",
        "autoCompacting",
    ] {
        fields.remove(field);
    }
    record["execution"] = Value::Null;
    item["revision"] =
        super::queue::increment(item["revision"].as_u64().ok_or(Error::InvalidData)?)?.into();
    item["state"] = "waiting".into();
    q.head = None;
    if outcome != "succeeded" {
        q.paused = Some(
            if outcome == "failed" {
                "failed"
            } else {
                "stopped"
            }
            .into(),
        );
    }
    Ok(true)
}
