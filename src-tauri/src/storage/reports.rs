//! Delivery metadata shares the queue's atomic commit. Nothing here can start a process, reconstruct
//! a prompt from history or choose a new destination for a previously authorized execution.
use super::{Area, Error, Queue, Result, Store, digest};
use crate::runtime::Execution;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// The persisted scope is a digest of the original account, computer/version, project, directory,
/// area, conversation, route/version and queue. The ephemeral socket epoch is never persisted.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Report {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub queue_id: Uuid,
    pub item_id: Uuid,
    pub execution_id: Uuid,
    pub run_id: Uuid,
    pub status: String,
    pub occurred_at: u64,
    pub shared_scope: String,
}

/// Keep the public queue identity identical for reads, writes and reports across reconnects.
pub(crate) fn public_queue(scope: &str, queue: Uuid) -> String {
    digest(format!("queue:{scope}:{queue}").as_bytes())
}

/// Verify the unique original submission rather than deriving a recipient from the current view.
fn owner(q: &Queue, item: Uuid, execution: Uuid, scope: &str) -> Result<Execution> {
    let mut rows = q
        .submissions
        .iter()
        .filter(|s| s["itemId"] == item.to_string());
    let row = rows.next().ok_or(Error::InvalidReference)?;
    let run = Execution::deserialize(&row["execution"]).map_err(|_| Error::InvalidReference)?;
    if rows.next().is_some()
        || run.execution_id != execution
        || execution.is_nil()
        || item.is_nil()
        || row["sharedScope"] != scope
        || row["queueId"] != q.queue_id.to_string()
        || row["projectId"] != run.project_id.to_string()
        || row["chatArea"] != run.chat_area.name()
    {
        return Err(Error::InvalidReference);
    }
    Ok(run)
}

impl Queue {
    /// Add one status and one matching event to the same in-memory snapshot before saving it.
    /// A private rewrite or an internal maintenance step must never inherit the submission's grant.
    pub(crate) fn record_shared(&mut self, execution: Uuid, status: &str) -> Result<bool> {
        let Some(row) = self.items.first() else {
            return Ok(false);
        };
        let Some(scope) = row["sharedScope"].as_str() else {
            return Ok(false);
        };
        if row["autoCompacting"] == true || row.get("flowDone").is_some() {
            return Ok(false);
        }
        let item = self.head.ok_or(Error::InvalidReference)?;
        let run = owner(self, item, execution, scope)?;
        if row["itemId"] != item.to_string()
            || row["executionId"] != execution.to_string()
            || row["projectId"] != run.project_id.to_string()
            || row["chatArea"] != run.chat_area.name()
            || row["queueId"] != self.queue_id.to_string()
            || scope.is_empty()
            || !matches!(status, "succeeded" | "failed" | "cancelled" | "unknown")
            || self
                .results
                .iter()
                .any(|r| r["executionId"] == row["executionId"])
            || self
                .pending_reports
                .iter()
                .any(|r| r["executionId"] == row["executionId"])
        {
            return Err(Error::InvalidReference);
        }
        let occurred_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Io)?
            .as_millis()
            .try_into()
            .map_err(|_| Error::Io)?;
        let event = Report {
            project_id: run.project_id,
            chat_area: run.chat_area,
            queue_id: self.queue_id,
            item_id: item,
            execution_id: execution,
            run_id: execution,
            shared_scope: scope.into(),
            status: status.into(),
            occurred_at,
        };
        let mut result = json!({"executionId":execution, "itemId":item, "status":status,
            "sharedScope":scope, "createdAt":occurred_at});
        if status == "unknown" {
            result["reviewed"] = json!(false);
        }
        self.results.push(result);
        self.pending_reports.push(json!(event));
        Ok(true)
    }
}

impl Report {
    /// Fail closed on an ambiguous or corrupt outbox. Older unbound entries remain readable by
    /// recovery, but may not be delivered merely because the user authorized this directory today.
    pub(crate) fn checked(q: &Queue, value: &Value, project: Uuid, area: Area) -> Result<Self> {
        let report = Self::deserialize(value).map_err(|_| Error::InvalidData)?;
        let execution = report.execution_id;
        let run = owner(q, report.item_id, execution, &report.shared_scope)?;
        let mut results = q
            .results
            .iter()
            .filter(|r| r["executionId"] == execution.to_string());
        let result = results.next().ok_or(Error::InvalidReference)?;
        if report.project_id != project
            || run.project_id != project
            || report.chat_area != area
            || run.chat_area != area
            || report.queue_id != q.queue_id
            || report.run_id != execution
            || report.occurred_at == 0
            || results.next().is_some()
            || !matches!(
                report.status.as_str(),
                "succeeded" | "failed" | "cancelled" | "unknown"
            )
            || result["itemId"] != report.item_id.to_string()
            || result["status"] != report.status
            || result["sharedScope"] != report.shared_scope
            || result["createdAt"] != report.occurred_at
            || q.pending_reports
                .iter()
                .filter(|r| r["executionId"] == execution.to_string())
                .count()
                != 1
        {
            return Err(Error::InvalidReference);
        }
        Ok(report)
    }
}

impl Store {
    /// Subscribe before scanning. Coalescing wake-ups cannot coalesce events because the consumer
    /// always reads the ordered durable queue, including entries created while disconnected.
    pub(crate) fn report_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.report_wake.subscribe()
    }
}
