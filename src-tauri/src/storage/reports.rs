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
    /// See `Provenance`. It is saved with the result instead: an earlier version refuses a record with a field that it does
    /// not know, and with it every delivery of that area. A missing or unreadable one never stops a delivery, it only
    /// leaves open why a delivery is not possible any more.
    #[serde(skip)]
    pub provenance: Option<Value>,
}

/// Where an execution was authorized, in full. The persisted scope is the digest of exactly these values together with the
/// project, the area and the queue, so this record proves itself: it cannot be completed or corrected later. It names no
/// person and holds no secret.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Provenance {
    pub format: u32,
    pub account: String,
    pub computer: String,
    pub identity_version: u64,
    pub path: String,
    pub conversation: String,
    pub target: String,
    pub target_version: u64,
}
impl Provenance {
    pub(crate) const FORMAT: u32 = 1;

    /// Stable, non-secret queue scope. It changes with the account, the computer, the directory or the area, and never with
    /// a socket.
    pub(crate) fn scope(&self, project: Uuid, area: Area, queue: Uuid) -> String {
        digest(
            json!([
                self.account,
                self.computer,
                self.identity_version,
                project,
                self.path,
                area,
                self.conversation,
                self.target,
                self.target_version,
                queue
            ])
            .to_string()
            .as_bytes(),
        )
    }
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
            provenance: row.get("sharedProvenance").cloned(),
        };
        let mut result = json!({"executionId":execution, "itemId":item, "status":status,
            "sharedScope":scope, "createdAt":occurred_at});
        if status == "unknown" {
            result["reviewed"] = json!(false);
        }
        // The right to deliver may be gone before anybody hears about the result, so it says itself where its message came from.
        if let Some(from) = &event.provenance {
            result["sharedProvenance"] = from.clone();
        }
        self.results.push(result);
        self.pending_reports.push(json!(event));
        Ok(true)
    }
}

impl Report {
    /// Name one version of a record without telling what it contains.
    pub(crate) fn name(record: &Value) -> String {
        digest(format!("report:{record}").as_bytes())
    }

    /// Fail closed on an ambiguous or corrupt outbox. Older unbound entries remain readable by
    /// recovery, but may not be delivered merely because the user authorized this directory today.
    pub(crate) fn checked(q: &Queue, value: &Value, project: Uuid, area: Area) -> Result<Self> {
        let mut report = Self::deserialize(value).map_err(|_| Error::InvalidData)?;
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
        report.provenance = result.get("sharedProvenance").cloned();
        Ok(report)
    }

    /// Where this result belongs, but only if that proves itself. An older one has just the digest, and nothing is guessed
    /// from that.
    pub(crate) fn provenance(&self) -> Option<Provenance> {
        let from = Provenance::deserialize(self.provenance.as_ref()?).ok()?;
        let scope = from.scope(self.project_id, self.chat_area, self.queue_id);
        (from.format == Provenance::FORMAT && scope == self.shared_scope).then_some(from)
    }
}

impl Store {
    /// Subscribe before scanning. Coalescing wake-ups cannot coalesce events because the consumer
    /// always reads the ordered durable queue, including entries created while disconnected.
    pub(crate) fn report_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.report_wake.subscribe()
    }
}

#[cfg(test)]
impl Store {
    /// Prepare completed, scoped records with the real settlement and publication checks. These are historical fixture
    /// inputs, never invented live executions. No message may be left in the queue. Earlier results stay.
    pub(crate) fn fixture_results(
        &self,
        t: crate::runtime::QueueTarget,
        scope: &str,
        count: usize,
    ) -> usize {
        self.fixture_from(t, scope, None, count)
    }

    /// The same, with the record of where the messages came from. The scope should be the digest of it.
    pub(crate) fn fixture_from(
        &self,
        t: crate::runtime::QueueTarget,
        scope: &str,
        from: Option<&Provenance>,
        count: usize,
    ) -> usize {
        use crate::runtime::{ReceiptKind, SubmissionReceipt};
        let session = self.session(t.project_id, t.chat_area).unwrap();
        let queue = public_queue(scope, t.queue_id);
        let mut q = session.queue().unwrap();
        assert!(q.items.is_empty());
        q.version += 1;
        for _ in 0..count {
            let id = Uuid::new_v4().to_string();
            let submission = digest(format!("{queue}:{id}").as_bytes());
            let item = Uuid::new_v4();
            let run = Execution {
                project_id: t.project_id,
                chat_area: t.chat_area,
                generation: t.generation,
                execution_id: Uuid::new_v4(),
            };
            let mut row = json!(SubmissionReceipt {
                kind: ReceiptKind::Saved,
                project_id: t.project_id,
                chat_area: t.chat_area,
                generation: t.generation,
                execution: Some(run),
                queue_id: t.queue_id,
                item_id: item,
                submission_id: Uuid::parse_str(&submission[..32]).unwrap(),
                draft_revision: 1,
                version: q.version,
            });
            row["clientSubmission"] = json!(id);
            row["sharedScope"] = json!(scope);
            let content = serde_json::to_vec(&(scope, &id, 1, "fixture", false)).unwrap();
            row["fingerprint"] = json!(digest(&content));
            q.submissions.push(row);
            q.head = Some(item);
            let mut row = json!({"itemId":item,"executionId":run.execution_id,"sharedScope":scope,
                "queueId":t.queue_id,"projectId":t.project_id,"chatArea":t.chat_area});
            if let Some(from) = from {
                row["sharedProvenance"] = json!(from);
            }
            q.items.push(row);
            assert!(q.record_shared(run.execution_id, "succeeded").unwrap());
            q.items.clear();
            q.head = None;
        }
        let saved = session.save_barrier(&q).unwrap();
        assert_eq!(saved.pending_reports, q.pending_reports);
        assert_eq!(saved.results, q.results);
        for row in &saved.pending_reports {
            Report::checked(&saved, row, t.project_id, t.chat_area).unwrap();
        }
        saved.pending_reports.len()
    }
}
