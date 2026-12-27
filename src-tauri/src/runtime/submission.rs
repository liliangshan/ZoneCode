//! Durable per-area text submissions. A saved receipt and an execution outcome are different facts.
use super::{
    Execution, Output, QueueTarget, Runtimes, TurnOutcome, attachments, queue::increment,
    stream::Stream,
};
use crate::storage::{Area, Error, Event, Queue, Result, Store, digest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// The composer supplies its original identities, not a sequence number, provider URL or command line.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextSubmission {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub generation: u64,
    pub queue_id: Uuid,
    pub submission_id: Uuid,
    pub draft_revision: u64,
    pub revision: Uuid,
    pub provider_id: Uuid,
    pub model_id: String,
    pub text: String,
    /// Only the dedicated plan editor opts into line-by-line execution; ordinary multiline text stays one turn.
    #[serde(default)]
    pub workflow: bool,
    #[serde(default)]
    pub attachments: Vec<super::FileInput>,
}

/// Match the extension's standalone `/name[:subcommand]` token, not a path component or filename.
/// Arguments may contain whitespace or paths. Do not probe the user's filesystem to classify a prompt.
pub(super) fn command(text: &str) -> Option<&str> {
    let token = text.split_whitespace().next()?.strip_prefix('/')?;
    token
        .split(':')
        .all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .then_some(token)
}

/// Saved is enough for ordinary FIFO text. Direct-only commands require the original writer's confirmation.
#[derive(Default, Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReceiptKind {
    #[default]
    Saved,
    Claimed,
    Written,
}

/// A waiting item has no execution ID. The original submission remains queryable after removal or settlement.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionReceipt {
    #[serde(default)]
    pub kind: ReceiptKind,
    pub project_id: Uuid,
    pub chat_area: Area,
    pub generation: u64,
    pub execution: Option<Execution>,
    pub queue_id: Uuid,
    pub item_id: Uuid,
    pub submission_id: Uuid,
    pub draft_revision: u64,
    pub version: u64,
}

/// The pointer and the physical claim are two representations of the same
/// fact. A headless queue may still contain waiting or leased rows.
fn check_head(q: &Queue) -> Result<()> {
    let mut rows = q.items.iter();
    if let Some(id) = q.head {
        let first = rows.next().ok_or(Error::InvalidReference)?;
        if id.is_nil()
            || first["itemId"] != json!(id)
            || !matches!(
                first["state"].as_str(),
                Some("dispatching" | "running" | "unknown")
            )
            || !Uuid::deserialize(&first["executionId"]).is_ok_and(|e| !e.is_nil())
        {
            return Err(Error::InvalidReference);
        }
    }
    if rows.any(|row| {
        matches!(
            row["state"].as_str(),
            Some("dispatching" | "running" | "unknown")
        ) || !row["executionId"].is_null()
            || !row["phase"].is_null()
            || !row["claimedRevision"].is_null()
    }) {
        return Err(Error::InvalidReference);
    }
    Ok(())
}

/// Read only a correctly bound record. Never derive a successful receipt from message text, order or PID.
pub(super) fn lookup(
    queue: &Queue,
    target: QueueTarget,
    id: Uuid,
) -> Result<Option<SubmissionReceipt>> {
    let submission_id = json!(id);
    let mut matches = queue
        .submissions
        .iter()
        .filter(|row| row["submissionId"] == submission_id);
    let Some(row) = matches.next() else {
        check_head(queue)?;
        // A missing index cannot authorize a second append or a negative
        // desktop lookup while the same submission still has a physical row.
        if id.is_nil()
            || queue
                .items
                .iter()
                .chain(&queue.results)
                .any(|row| row["submissionId"] == submission_id)
        {
            return Err(Error::InvalidReference);
        }
        return Ok(None);
    };
    let receipt = SubmissionReceipt::deserialize(row).map_err(|_| Error::InvalidData)?;
    if matches.next().is_some()
        || receipt.project_id != target.project_id
        || receipt.chat_area != target.chat_area
        || receipt.queue_id != target.queue_id
        || receipt.generation > target.generation
        || receipt
            .execution
            .is_some_and(|e| e.generation > target.generation)
        || receipt.version > queue.version
    {
        return Err(Error::InvalidReference);
    }
    Ok(Some(receipt))
}

/// Desktop-only lookup. The durable receipt always keeps its submission generation.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionStatus {
    #[serde(flatten)]
    receipt: SubmissionReceipt,
    observed_version: u64,
    disposition: &'static str,
}

/// A saved tail can be waiting behind another execution. Only a physical
/// claim, never a position in the submission index, owns the first row.
fn live_disposition(
    q: &Queue,
    r: &SubmissionReceipt,
    record: &Value,
    row: &Value,
    result: Option<&Value>,
) -> Result<&'static str> {
    if ["itemId", "queueId", "projectId", "chatArea", "submissionId"]
        .iter()
        .any(|k| row[*k] != record[*k])
        || row["revision"].as_u64().is_none_or(|rev| rev == 0)
        || row["executionId"] != json!(r.execution.map(|e| e.execution_id))
        || (row["directOnly"] == true) != (r.kind != ReceiptKind::Saved)
    {
        return Err(Error::InvalidReference);
    }
    let state = row["state"].as_str();
    if r.execution.is_none() {
        return (matches!(state, Some("waiting" | "editing"))
            && q.head != Some(r.item_id)
            && row["phase"].is_null()
            && row["claimedRevision"].is_null()
            && result.is_none())
        .then_some("waiting")
        .ok_or(Error::InvalidReference);
    }
    if q.head != Some(r.item_id)
        || q.items
            .first()
            .is_none_or(|first| first["itemId"] != row["itemId"])
    {
        return Err(Error::InvalidReference);
    }
    let phase = row["phase"].as_str();
    if !matches!(phase, Some("claimed" | "written"))
        || (r.kind == ReceiptKind::Claimed && phase != Some("claimed"))
        || (r.kind == ReceiptKind::Written && phase != Some("written"))
    {
        return Err(Error::InvalidReference);
    }
    if state == Some("unknown") {
        // A shared hold publishes an unreviewed notification before review.
        // ACK can remove its outbox entry, but not the scoped result itself.
        let notified = result.is_none_or(|v| {
            v["status"] == "unknown"
                && v["reviewed"] == false
                && row["sharedScope"].as_str().is_some_and(|s| !s.is_empty())
                && v["sharedScope"] == row["sharedScope"]
                && record["sharedScope"] == row["sharedScope"]
                && row["autoCompacting"] != true
                && row.get("flowDone").is_none()
        });
        return (q.paused.is_some()
            && notified
            && row["claimedRevision"]
                .as_u64()
                .is_some_and(|n| n > 0 && n.checked_add(1) == row["revision"].as_u64()))
        .then_some("unknown")
        .ok_or(Error::InvalidReference);
    }
    (result.is_none()
        && row["claimedRevision"] == row["revision"]
        && matches!(
            (state, phase),
            (Some("dispatching"), Some("claimed")) | (Some("running"), Some("written"))
        ))
    .then_some("active")
    .ok_or(Error::InvalidReference)
}

struct Evidence<'a> {
    record: &'a Value,
    item: Option<&'a Value>,
    result: Option<&'a Value>,
}

// A stale written placeholder may already have a terminal result. Share the
// identity and uniqueness checks, not the ordinary receipt's active verdict.
fn evidence<'a>(q: &'a Queue, r: &SubmissionReceipt) -> Result<Evidence<'a>> {
    q.check_removals()?;
    let item_id = json!(r.item_id);
    let submission_id = json!(r.submission_id);
    let execution_id = r.execution.map(|e| json!(e.execution_id));
    let same = |row: &Value| row["itemId"] == item_id || row["submissionId"] == submission_id;
    let owns = |row: &Value| {
        execution_id
            .as_ref()
            .is_some_and(|id| row["executionId"] == *id)
    };
    let mut records = q
        .submissions
        .iter()
        .filter(|v| same(v) || owns(&v["execution"]));
    let record = records.next().ok_or(Error::InvalidReference)?;
    check_head(q)?;
    if q.queue_id != r.queue_id
        || r.item_id.is_nil()
        || r.submission_id.is_nil()
        || r.version == 0
        || r.generation == 0
        || records.next().is_some()
        || record["itemId"] != item_id
        || record["submissionId"] != submission_id
        || !record["executionId"].is_null()
        || (r.kind != ReceiptKind::Saved && r.execution.is_none())
        || r.execution.is_some_and(|e| {
            e.project_id != r.project_id
                || e.chat_area != r.chat_area
                || e.execution_id.is_nil()
                || e.generation < r.generation
                || r.kind != ReceiptKind::Saved && e.generation != r.generation
        })
    {
        return Err(Error::InvalidReference);
    }
    let mut items = q.items.iter().filter(|v| same(v) || owns(v));
    let item = items.next();
    // Match either identity to detect a conflicting binding, then require both.
    // Missing execution IDs on unrelated rows never match a waiting receipt.
    let mut results = q.results.iter().filter(|v| same(v) || owns(v));
    let result = results.next();
    if items.next().is_some()
        || results.next().is_some()
        || result.is_some_and(|v| {
            v["itemId"] != item_id
                || !owns(v)
                || ["submissionId", "projectId", "chatArea", "queueId"]
                    .iter()
                    .any(|key| v.get(*key).is_some_and(|value| value != &record[*key]))
        })
    {
        return Err(Error::InvalidReference);
    }
    if item.is_some() && (record.get("removed").is_some() || record.get("cleared").is_some()) {
        return Err(Error::InvalidReference);
    }
    Ok(Evidence {
        record,
        item,
        result,
    })
}

/// Only the idle logical-stop path can reconcile a terminal still attached
/// to a written row. Keep the result visible to the caller for that check.
pub(super) fn shared_front<'a>(q: &'a Queue, r: &SubmissionReceipt) -> Result<Option<&'a Value>> {
    let Evidence {
        record,
        item,
        result,
    } = evidence(q, r)?;
    let row = item.ok_or(Error::InvalidReference)?;
    if q.items
        .first()
        .is_none_or(|first| first["itemId"] != row["itemId"])
    {
        return Err(Error::InvalidReference);
    }
    let pending = result.filter(|_| row["state"] != "running");
    live_disposition(q, r, record, row, pending)?;
    Ok(result)
}

pub(super) fn disposition(q: &Queue, r: &SubmissionReceipt) -> Result<&'static str> {
    let Evidence {
        record,
        item,
        result,
    } = evidence(q, r)?;
    if let Some(row) = item {
        return live_disposition(q, r, record, row, result);
    }
    if record.get("removed").is_some() {
        return Ok("removed");
    }
    if record.get("cleared").is_some() {
        return super::presentation::confirmed_clear(q, record)
            .then_some("cleared")
            .ok_or(Error::InvalidReference);
    }
    if let (Some(e), Some(result)) = (r.execution, result) {
        if crate::storage::recovery::reviewed(q, e, r.submission_id)? {
            return Ok("reviewed");
        }
        if matches!(
            result["status"].as_str(),
            Some("succeeded" | "failed" | "cancelled")
        ) {
            return Ok("settled");
        }
    }
    // Historical rows without a disposition remain queryable but cannot unlock a pending send.
    Ok("unresolved")
}

/// The caller already owns the slot and the request snapshot. Do not reacquire
/// either to decide whether an absent index is authoritative.
fn status_in(
    area: &super::Instance,
    q: &Queue,
    target: QueueTarget,
    id: Uuid,
) -> Result<Option<SubmissionStatus>> {
    if area.state.failure.is_some() {
        return Err(Error::DurabilityUncertain);
    }
    let Some(receipt) = lookup(q, target, id)? else {
        if q.version != area.state.queue_version {
            return Err(Error::InvalidReference);
        }
        return Ok(None);
    };
    Ok(Some(SubmissionStatus {
        disposition: disposition(q, &receipt)?,
        observed_version: q.version,
        receipt,
    }))
}

/// The desktop can display unresolved history. A retry or a shared wire
/// receipt has no such state and must not turn it into success or absence.
pub(super) fn resolved(
    area: &super::Instance,
    q: &Queue,
    target: QueueTarget,
    id: Uuid,
) -> Result<Option<SubmissionReceipt>> {
    match status_in(area, q, target, id) {
        Ok(None) => Ok(None),
        Ok(Some(s)) if s.disposition != "unresolved" => Ok(Some(s.receipt)),
        _ => Err(Error::DurabilityUncertain),
    }
}

impl Runtimes {
    pub fn submission_status(
        &self,
        store: &Store,
        target: QueueTarget,
        id: Uuid,
    ) -> Result<Option<SubmissionStatus>> {
        self.with_queue(store, target, |area, q| status_in(area, &q, target, id))
    }

    /// A timeout checks this read-only index; it never creates another item or wakes the scheduler.
    pub fn lookup_submission(
        &self,
        store: &Store,
        target: QueueTarget,
        id: Uuid,
    ) -> Result<Option<SubmissionReceipt>> {
        self.submission_status(store, target, id)
            .map(|status| status.map(|s| s.receipt))
    }

    /// Do not acknowledge a command on channel admission. Wait outside the area lock for this exact
    /// writer, then re-read the index so a finished command or a lost reply needs no second send.
    pub async fn submit_confirmed(
        &self,
        store: &Store,
        input: TextSubmission,
    ) -> Result<SubmissionReceipt> {
        let target = QueueTarget {
            project_id: input.project_id,
            chat_area: input.chat_area,
            generation: input.generation,
            queue_id: input.queue_id,
        };
        let receipt = self.submit_text(store, input)?;
        if receipt.kind != ReceiptKind::Claimed {
            return Ok(receipt);
        }
        let owner = receipt.execution.ok_or(Error::DurabilityUncertain)?;
        let signal = self
            .with_queue(store, target, |area, _| {
                Ok(area
                    .writing
                    .as_ref()
                    .filter(|_| area.owns_turn(owner))
                    .map(|tx| tx.subscribe()))
            })
            .map_err(|_| Error::DurabilityUncertain)?;
        if let Some(mut rx) = signal {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(6), rx.changed()).await;
        }
        self.submission_status(store, target, receipt.submission_id)
            .map_err(|_| Error::DurabilityUncertain)?
            .filter(|s| matches!(s.disposition, "active" | "settled"))
            .map(|s| s.receipt)
            .filter(|saved| {
                saved.kind == ReceiptKind::Written
                    && saved.execution == Some(owner)
                    && saved.item_id == receipt.item_id
                    && saved.generation == receipt.generation
                    && saved.draft_revision == receipt.draft_revision
                    && saved.version > receipt.version
            })
            .ok_or(Error::DurabilityUncertain)
    }

    /// Serialize duplicate detection, append and first dispatch under this area's lock. This internal
    /// method may return a claim; desktop callers must use `submit_confirmed` to acknowledge a command.
    pub(super) fn submit_text(
        &self,
        store: &Store,
        input: TextSubmission,
    ) -> Result<SubmissionReceipt> {
        self.enqueue(store, input, None)
    }

    /// Use the same durable receipt, payload and scheduler for explicitly shared and local sends.
    /// Only a native, checked route can add sharing metadata; it is absent from the IPC input type.
    pub(super) fn enqueue(
        &self,
        store: &Store,
        input: TextSubmission,
        share: Option<&super::shared::Submission<'_>>,
    ) -> Result<SubmissionReceipt> {
        attachments::validate(&input.text, input.attachments.len())?;
        let tagged = input.workflow && super::task_mcp::triggered(&input.text);
        if input.workflow {
            if tagged {
                if input.text.len() > 65536
                    || command(&input.text).is_some()
                    || !input
                        .text
                        .split_whitespace()
                        .any(|w| !w.eq_ignore_ascii_case("@llsccai-task"))
                {
                    return Err(Error::InvalidData);
                }
            } else {
                super::workflow::steps(&input.text)?;
            }
            if !input.attachments.is_empty() {
                return Err(Error::InvalidData);
            }
        }
        if input.submission_id.is_nil() {
            return Err(Error::InvalidData);
        }
        let target = QueueTarget {
            project_id: input.project_id,
            chat_area: input.chat_area,
            generation: input.generation,
            queue_id: input.queue_id,
        };
        self.with_queue(store, target, |area, mut q| {
            let identity = (
                input.draft_revision,
                input.revision,
                input.provider_id,
                &input.model_id,
                &input.text,
            );
            // Keep the legacy fingerprint for text-only retries, and bind file order and bytes for uploads.
            let encoded = if let Some(shared) = share {
                shared.access.check_submit(&q)?;
                shared.identity(input.draft_revision, &input.text)
            } else if input.workflow {
                serde_json::to_vec(&(identity, "workflow"))
            } else if input.attachments.is_empty() {
                serde_json::to_vec(&identity)
            } else {
                serde_json::to_vec(&(identity, &input.attachments))
            };
            let fingerprint = digest(&encoded.map_err(|_| Error::InvalidData)?);
            if let Some(shared) = share {
                if let Some(existing) = shared.access.receipt(
                    area,
                    &q,
                    &shared.id,
                    Some((input.draft_revision, &fingerprint)),
                )? {
                    return Ok(existing);
                }
            } else if let Some(existing) = resolved(area, &q, target, input.submission_id)? {
                let item = existing.item_id.to_string();
                if !q
                    .submissions
                    .iter()
                    .any(|row| row["itemId"] == item && row["fingerprint"] == fingerprint)
                {
                    return Err(Error::StaleRevision);
                }
                return Ok(existing);
            }
            if let Some(shared) = share
                && (command(&input.text).is_some()
                    || input.workflow
                    || !shared.accepts(&input.attachments))
            {
                return Err(Error::InvalidData);
            }
            if tagged && q.items.iter().any(|row| row.get("flowDone").is_some()) {
                return Err(Error::StaleRevision);
            }
            let direct = command(&input.text).is_some();
            if direct
                && (!area.can_send_direct()
                    || q.paused.is_some()
                    || q.head.is_some()
                    || !q.items.is_empty())
            {
                return Err(Error::ProjectBusy);
            }
            if !area.state.execution_ready || q.items.iter().any(|v| v["state"] == "unknown") {
                return Err(Error::ProjectBusy);
            }
            store.checked_provider(input.provider_id, &input.model_id, input.revision)?;
            store.request_settings(target.project_id, target.chat_area, |prefs, catalog| {
                let ordinary = prefs.normal_model_id.or(catalog.default_model_id);
                let selected = if input.workflow {
                    prefs.task_flow_model_id.or(ordinary)
                } else {
                    ordinary
                }
                .ok_or(Error::InvalidReference)?;
                if !catalog.models.iter().any(|m| {
                    m.id == selected
                        && m.provider_id == input.provider_id
                        && m.model_id == input.model_id
                }) {
                    return Err(Error::StaleRevision);
                }
                Ok(())
            })?;
            let session = store.session(target.project_id, target.chat_area)?;
            let files = if input.attachments.is_empty() {
                Vec::new()
            } else if share.is_some() {
                // Remote submissions cannot inherit or even look up a local draft resource.
                attachments::persist(&session, &input.attachments, &[])?
            } else {
                attachments::persist(&session, &input.attachments, &session.draft()?.attachments)?
            };
            let before = direct.then(|| q.fingerprint()).transpose()?;
            let item_id = Uuid::new_v4();
            let sequence = increment(q.submissions.len() as u64)?;
            let receipt = SubmissionReceipt {
                kind: if direct {
                    ReceiptKind::Claimed
                } else {
                    ReceiptKind::Saved
                },
                project_id: target.project_id,
                chat_area: target.chat_area,
                generation: target.generation,
                execution: None,
                queue_id: q.queue_id,
                item_id,
                submission_id: input.submission_id,
                draft_revision: input.draft_revision,
                version: increment(q.version)?,
            };
            let mut record = json!(receipt);
            record["fingerprint"] = fingerprint.into();
            if let Some(shared) = share {
                record["sharedScope"] = json!(shared.access.lease.scope);
                record["clientSubmission"] = json!(shared.id);
            }
            q.submissions.push(record);
            q.items.push(json!({
                "projectId": target.project_id, "chatArea": target.chat_area, "queueId": q.queue_id,
                "itemId": item_id, "submissionId": input.submission_id, "revision": 1,
                "submittedAtMs": super::timing::wall_ms(),
                "sequence": sequence, "text": input.text, "state": "waiting", "attachments": files
            }));
            if let Some(shared) = share {
                let item = q.items.last_mut().ok_or(Error::InvalidData)?;
                item["sharedScope"] = json!(shared.access.lease.scope);
                if let Some(from) = &shared.access.lease.provenance {
                    item["sharedProvenance"] = json!(**from);
                }
                item["sharedDesktop"] = json!(shared.desktop);
                shared.bind(item)?;
                shared.access.check_submit(&q)?;
            }
            if input.workflow {
                let row = q.items.last_mut().ok_or(Error::InvalidData)?;
                row["flowDone"] = 0.into();
                if tagged {
                    row["taskFlow"] = true.into();
                }
            }
            if let Some(before) = before {
                // Insert the submission and its claim in one snapshot. There is no recoverable
                // waiting command between append and dispatch, even if the app exits mid-call.
                q.items[0]["directOnly"] = true.into();
                area.dispatch(store, q, super::queue::Dispatch::Command(&before))?;
                return final_receipt(store, target, &receipt, area.current);
            }
            // The user's append is a confirmed write: a post-rename directory
            // failure must keep its witness and baseline, never expose the new
            // queue or advance the runtime without a reachable confirmation.
            area.commit_user(store, &mut q)?;
            if let Some(shared) = share {
                area.shared_lease = Some(shared.access.lease.clone());
            }
            // After the append, dispatch trouble cannot turn a saved submission into a retryable rejection.
            // Advance through a recovery target so a claim failure keeps the
            // exact successor identity and a reachable retry/hold path.
            if q.paused.is_none() && q.head.is_none() && !q.items.is_empty() {
                let target = super::flow_delay::Recovery::from_queue(&q).map_err(|_| {
                    area.fail(super::Failure::Preparation);
                    Error::DurabilityUncertain
                })?;
                area.advance_successor(store, target);
                if area.state.failure.is_some() {
                    return Err(Error::DurabilityUncertain);
                }
            }
            if q.head.is_some() || q.paused.is_some() || q.items.len() > 1 {
                return Ok(receipt);
            }
            final_receipt(store, target, &receipt, area.current)
        })
    }
}

/// The submission is already published. Nothing observed here authorizes a second send.
fn final_receipt(
    store: &Store,
    target: QueueTarget,
    sent: &SubmissionReceipt,
    admitted: Option<Uuid>,
) -> Result<SubmissionReceipt> {
    #[cfg(test)]
    crate::storage::tests::arm_final_read(target.chat_area);
    let saved = store
        .session(target.project_id, target.chat_area)
        .and_then(|s| s.queue())
        .map_err(|_| Error::DurabilityUncertain)?;
    #[cfg(test)]
    let saved = crate::storage::tests::final_receipt(target.chat_area, saved)
        .map_err(|_| Error::DurabilityUncertain)?;
    // Only a first dispatch (or a deferred first dispatch) reaches here.
    // A normal append behind an existing owner uses the confirmed append above.
    let first = saved
        .items
        .first()
        .filter(|row| {
            row["itemId"] == json!(sent.item_id) && row["submissionId"] == json!(sent.submission_id)
        })
        .ok_or(Error::DurabilityUncertain)?;
    lookup(&saved, target, sent.submission_id)
        .map_err(|_| Error::DurabilityUncertain)?
        .filter(|r| {
            r.item_id == sent.item_id
                && r.draft_revision == sent.draft_revision
                && r.generation == sent.generation
                && r.version == sent.version
                && r.kind == sent.kind
                && match admitted {
                    Some(id) => {
                        r.execution.is_some_and(|owner| owner.execution_id == id)
                            && disposition(&saved, r) == Ok("active")
                            && first["state"] == "dispatching"
                    }
                    // A held claim has a durable index, not an acknowledgement.
                    None => {
                        saved.head.is_none()
                            && first["state"] == "waiting"
                            && disposition(&saved, r) == Ok("waiting")
                    }
                }
                && r.execution.is_none_or(|owner| {
                    owner.project_id == target.project_id
                        && owner.chat_area == target.chat_area
                        && owner.generation == target.generation
                        && !owner.execution_id.is_nil()
                })
        })
        .ok_or(Error::DurabilityUncertain)
}

/// Append visible text and the last published counters. Never persist tool inputs or thinking.
pub(super) fn record_text(store: &Store, stream: &Stream, outcome: TurnOutcome) -> Result<()> {
    let owner = stream.owner;
    let session = store.session(owner.project_id, owner.chat_area)?;
    let queue = session.queue()?;
    let key = owner.execution_id.to_string();
    if queue.results.iter().any(|v| v["executionId"] == key) {
        return Ok(());
    }
    let item = queue
        .items
        .first()
        .filter(|v| {
            v["executionId"] == key
                && v["revision"] == v["claimedRevision"]
                && queue
                    .head
                    .is_some_and(|head| v["itemId"] == head.to_string())
                && stream.clock.as_ref().is_some_and(|clock| {
                    let a = clock.snapshot();
                    a.owner == owner
                        && a.queue_id == queue.queue_id
                        && Some(a.item_id) == queue.head
                })
        })
        .ok_or(Error::StaleRevision)?;
    let task = super::presentation::TaskDelta::capture(stream, queue.queue_id, item)?;
    let mut reply = stream
        .events
        .iter()
        .filter_map(|p| match &p.event {
            Output::Text { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect::<String>();
    let mut last = 0;
    let mut recorded = false;
    let marker = format!("cli-user-{}", task.anchor_id);
    let physical = format!("cli-reply-{key}");
    let mut user_recorded = item.get("imageTaskId").is_some();
    session.visit_events(|e| {
        last = last.max(e.sequence);
        user_recorded |= e.message_id == marker && e.role == "user";
        recorded |= e.message_id == physical && e.role == "assistant";
    })?;
    if recorded {
        return Ok(());
    }
    let created_at = stream
        .clock
        .as_ref()
        .and_then(|clock| clock.stopped_at_ms)
        .or_else(super::timing::wall_ms)
        .ok_or(Error::Io)?;
    let mut events = Vec::new();
    if !user_recorded && !task.compaction {
        last = increment(last)?;
        events.push(Event {
            sequence: last,
            message_id: marker,
            segment_id: None,
            created_at: item["submittedAtMs"].as_u64().unwrap_or(created_at),
            role: "user".into(),
            // A step prompt and an automatic /compact are private stdin, not new user turns.
            text: item["text"].as_str().ok_or(Error::InvalidData)?.to_owned(),
            result_id: None,
            usage: None,
            request_trace: None,
            image_result: None,
            attachments: attachments::manifest(item)?,
        });
    }
    // Preserve the legacy single-call footer without attributing a multi-call
    // total to the last request. New readers prefer the scoped receipts.
    let usage = match stream.trace.requests.as_slice() {
        [only] if only.usage.is_some() => only.usage.clone(),
        rows if rows.iter().any(|r| r.usage.is_some()) => None,
        _ => stream
            .events
            .iter()
            .rev()
            .find_map(|packet| match packet.event {
                Output::Usage {
                    input,
                    output,
                    cached,
                    cache_write,
                } => Some(crate::providers::Usage {
                    input,
                    output,
                    cached,
                    cache_write,
                }),
                _ => None,
            }),
    };
    let issue = stream.issue_for(outcome);
    // Keep an empty step as an alias too. It is not a reply or proof of success.
    let mut trace = stream.trace.saved(
        &stream.events,
        if outcome == TurnOutcome::Succeeded {
            stream.final_parts()
        } else {
            vec![]
        },
        &reply,
    );
    if trace.is_none() && reply.is_empty() {
        trace = Some(super::presentation::SavedTrace {
            format: 1,
            execution_id: owner.execution_id,
            requests: vec![],
            spans: vec![],
            final_segments: vec![],
            task: None,
            diagnostic: None,
        });
    }
    if task.compaction {
        // Keep only the maintenance boundary and verified receipts. Its summary
        // is CLI context, not user-facing conversation or export material.
        reply.clear();
        if let Some(trace) = &mut trace {
            trace.spans.clear();
            trace.final_segments.clear();
        }
    }
    if let Some(trace) = &mut trace {
        trace.task = Some(task);
    }
    last = increment(last)?;
    events.push(Event {
        sequence: last,
        request_trace: trace.map(|t| json!(t)),
        image_result: None,
        message_id: physical,
        segment_id: None,
        created_at,
        role: "assistant".into(),
        result_id: Some(key.clone()),
        text: reply,
        usage,
        attachments: vec![],
    });
    // Keep the diagnostic separate from any real response text. No raw SDK
    // message, upstream content or untrusted tool name is stored here.
    if let Some(code) = issue {
        events.push(Event {
            sequence: increment(last)?,
            message_id: format!("cli-reply-{key}"),
            segment_id: Some(format!("relay-{}", outcome.name())),
            created_at,
            role: "assistant".into(),
            text: code.to_owned(),
            result_id: Some(key),
            usage: None,
            request_trace: None,
            image_result: None,
            attachments: vec![],
        });
    }
    if events.is_empty() {
        return Ok(());
    }
    session.append(&events)
}
