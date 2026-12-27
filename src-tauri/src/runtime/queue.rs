//! Per-area FIFO. The instance lock serializes changes with the pipe reader, writer and project close gate.
use super::{Execution, Instance, Key, Runtimes, Status, TurnOutcome, locked};
use crate::{
    providers::{BoundRequest, ModelRole},
    storage::{Area, Error, Publication, Queue, Result, Store},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

mod unadmitted;
pub(super) use unadmitted::PendingClaim;

/// An image result is a fresh normal-model turn, never a saved waiting row or a slash command.
pub(super) enum Dispatch<'a> {
    Queued,
    /// The first FIFO claim and all later handoffs use the same publication barrier.
    Successor(Uuid, &'a str),
    Delayed(&'a str),
    Resumed(Uuid, &'a str),
    Command(&'a str),
    Image(&'a crate::providers::images::ImageResult, &'a str),
}

/// A queue operation is never relative to the currently selected sidebar row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QueueTarget {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub generation: u64,
    pub queue_id: Uuid,
}

/// The host selects the current UI language, never arbitrary follow-up text.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FollowUpLanguage {
    ZhCn,
    ZhTw,
    En,
    Ja,
    Ko,
    Fr,
    De,
}

impl FollowUpLanguage {
    fn prompt(self) -> &'static str {
        match self {
            Self::ZhCn => "继续",
            Self::ZhTw => "繼續",
            Self::En => "Continue",
            Self::Ja => "続けてください",
            Self::Ko => "계속해 주세요",
            Self::Fr => "Continuez",
            Self::De => "Bitte fortfahren",
        }
    }
}

/// Row changes compare item revisions; whole-queue decisions compare the displayed snapshot version.
#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum QueueAction {
    Begin {
        item_id: Uuid,
        revision: u64,
        editor_id: Uuid,
    },
    Save {
        item_id: Uuid,
        revision: u64,
        editor_id: Uuid,
        text: String,
        #[serde(default)]
        attachments: Vec<super::FileInput>,
    },
    Cancel {
        item_id: Uuid,
        revision: u64,
        editor_id: Uuid,
    },
    Remove {
        item_id: Uuid,
        revision: u64,
    },
    ResumeFlow {
        version: u64,
        item_id: Uuid,
        revision: u64,
        step_id: Option<String>,
    },
    ClearFlow {
        version: u64,
        item_id: Uuid,
        revision: u64,
    },
    Detach {
        editor_id: Uuid,
    },
    Pause {
        version: u64,
    },
    Resume {
        version: u64,
    },
    RetryStep {
        version: u64,
        execution_id: Uuid,
    },
    ForceContinue {
        version: u64,
        item_id: Uuid,
        revision: u64,
        execution_id: Uuid,
        language: FollowUpLanguage,
    },
    Review {
        version: u64,
        execution_id: Uuid,
        keep_paused: bool,
    },
}

/// A decision is not an authorization to replay either the old execution or
/// an unscheduled successor. The storage writer retains the exact digest.
#[derive(Clone, Copy)]
pub(super) struct ReviewCommit {
    target: QueueTarget,
    owner: Execution,
    item: Uuid,
    submission: Uuid,
    action: &'static str,
    version: u64,
}
impl ReviewCommit {
    pub(super) fn capture(
        target: QueueTarget,
        q: &Queue,
        action: &QueueAction,
    ) -> Result<Option<Self>> {
        let (execution, action) = match *action {
            QueueAction::Review {
                execution_id,
                keep_paused,
                ..
            } => (execution_id, if keep_paused { "stop" } else { "review" }),
            QueueAction::RetryStep { execution_id, .. } => (execution_id, "retryStep"),
            _ => return Ok(None),
        };
        let item = q.head.ok_or(Error::StaleRevision)?;
        let head = q.items.first().ok_or(Error::StaleRevision)?;
        let submission: Uuid = serde_json::from_value(head["submissionId"].clone())
            .map_err(|_| Error::StaleRevision)?;
        let receipt = q
            .submissions
            .iter()
            .find(|r| r["submissionId"] == head["submissionId"])
            .ok_or(Error::StaleRevision)?;
        let owner =
            Execution::deserialize(&receipt["execution"]).map_err(|_| Error::StaleRevision)?;
        let witness = Self {
            target,
            owner,
            item,
            submission,
            action,
            version: increment(q.version)?,
        };
        let record = witness.record(q)?;
        if head["itemId"] != json!(item)
            || head["executionId"] != json!(execution)
            || head["projectId"] != record["projectId"]
            || head["chatArea"] != record["chatArea"]
            || head["queueId"] != record["queueId"]
            || owner.execution_id != execution
            || execution.is_nil()
            || item.is_nil()
            || submission.is_nil()
            || owner.project_id != target.project_id
            || owner.chat_area != target.chat_area
            || owner.generation == 0
            || head["state"] != "unknown"
            || !head["claimedRevision"].is_u64()
            || head["claimedRevision"]
                .as_u64()
                .and_then(|v| v.checked_add(1))
                != head["revision"].as_u64()
        {
            return Err(Error::StaleRevision);
        }
        if !crate::storage::recovery::can_append_decision(q, record, owner)? {
            return Err(Error::StaleRevision);
        }
        Ok(Some(witness))
    }
    /// A follow-up is a new local message, never the old payload or the composer's draft.
    /// Its position, not its title, makes it the next input to this conversation.
    fn stage_follow_up(
        &self,
        store: &Store,
        q: &mut Queue,
        language: FollowUpLanguage,
    ) -> Result<()> {
        let t = self.target;
        store.request_settings(t.project_id, t.chat_area, |prefs, catalog| {
            let key = catalog
                .model_key(prefs.normal_model_id.or(catalog.default_model_id))
                .ok_or(Error::InvalidReference)?;
            catalog.active_model(key.provider_id, &key.model_id)?;
            Ok(())
        })?;
        let item = Uuid::new_v4();
        let submission = Uuid::new_v4();
        let receipt = super::SubmissionReceipt {
            kind: super::ReceiptKind::Saved,
            project_id: t.project_id,
            chat_area: t.chat_area,
            generation: t.generation,
            execution: None,
            queue_id: t.queue_id,
            item_id: item,
            submission_id: submission,
            draft_revision: 0,
            version: self.version,
        };
        let mut record = json!(receipt);
        record["followUpOf"] = json!(self.owner.execution_id);
        let sequence = increment(q.submissions.len() as u64)?;
        // In a new batch, membership follows submission order. Keep all previous
        // receipts in their relative order, including removed and edited rows.
        let pos = match q.items.first() {
            Some(next) => q
                .submissions
                .iter()
                .position(|r| r["itemId"] == next["itemId"])
                .ok_or(Error::InvalidReference)?,
            None => q.submissions.len(),
        };
        q.submissions.insert(pos, record);
        q.items.insert(
            0,
            json!({
                "projectId":t.project_id, "chatArea":t.chat_area, "queueId":t.queue_id,
                "itemId":item, "submissionId":submission, "revision":1, "sequence":sequence,
                "submittedAtMs":super::timing::wall_ms(),
                "text":language.prompt(), "state":"waiting", "attachments":[]
            }),
        );
        Ok(())
    }

    fn record<'a>(&self, q: &'a Queue) -> Result<&'a Value> {
        let mut rows = q.submissions.iter().filter(|r| {
            r["itemId"] == json!(self.item) || r["submissionId"] == json!(self.submission)
        });
        let row = rows.next().ok_or(Error::StaleRevision)?;
        if rows.next().is_some()
            || self.target.queue_id != q.queue_id
            || row["itemId"] != json!(self.item)
            || row["submissionId"] != json!(self.submission)
            || row["queueId"] != json!(q.queue_id)
            || row["projectId"] != json!(self.target.project_id)
            || row["chatArea"] != self.target.chat_area.name()
        {
            return Err(Error::StaleRevision);
        }
        Ok(row)
    }
    fn proof(&self, row: &Value) -> Result<Value> {
        let mut d = json!({"format":1,"action":self.action,"executionId":self.owner.execution_id,
            "generation":self.owner.generation,"version":self.version,"itemId":self.item,
            "projectId":self.owner.project_id,"chatArea":self.owner.chat_area,
            "submissionId":self.submission,"queueId":self.target.queue_id});
        if self.action == "retryStep" {
            let attempts = row["attempts"].as_array().ok_or(Error::InvalidReference)?;
            let a = attempts
                .last()
                .filter(|a| a["executionId"] == d["executionId"] && a["status"] == "unknown")
                .ok_or(Error::InvalidReference)?;
            d["anchorId"] = row["displayAnchor"].clone();
            d["turn"] = json!(attempts.len());
            d["stepId"] = a["stepId"].clone();
            d["flowDone"] = a["index"].clone();
        }
        Ok(d)
    }
    fn append(&self, row: &mut Value) -> Result<()> {
        let proof = self.proof(row)?;
        let last = row.get("reviewDecision").cloned();
        let history = row
            .as_object_mut()
            .ok_or(Error::InvalidReference)?
            .entry("reviewDecisions")
            .or_insert_with(|| Value::Array(last.into_iter().collect()))
            .as_array_mut()
            .ok_or(Error::InvalidReference)?;
        // capture() validated the old list against the unchanged claim under
        // this same slot lock, before checkpoint() retired that claim.
        history.push(proof.clone());
        row["reviewDecision"] = proof;
        Ok(())
    }
    fn published(&self, q: &Queue) -> Result<bool> {
        let row = self.record(q)?;
        let proof = self.proof(row)?;
        Ok(q.version == self.version
            && row["reviewDecision"] == proof
            && row["reviewDecisions"].as_array().and_then(|a| a.last()) == Some(&proof))
    }
    pub(super) fn matches(&self, area: &Instance) -> bool {
        let t = self.target;
        area.key() == (t.project_id, t.chat_area)
            && area.state.generation == t.generation
            && area.state.conversation_id == Some(t.queue_id)
            // A fresh process may review an older durable claim. A live
            // failure, however, must still match its complete physical owner.
            && area.current.is_none_or(|id| id == self.owner.execution_id
                && area.process.is_none() && area.state.execution == Some(self.owner))
            && area.state.execution.is_none_or(|owner| {
                if owner.execution_id == self.owner.execution_id {
                    owner == self.owner && owner.generation == t.generation
                } else {
                    area.current.is_none() && area.state.outcome != Some(TurnOutcome::Unknown)
                }
            })
            && area.writing.is_none()
            && area.driver.is_none()
            && area.unconfirmed.is_none()
    }
}

/// Advance a durable counter without wrapping old identities back into validity.
pub(super) fn increment(n: u64) -> Result<u64> {
    n.checked_add(1).ok_or(Error::InvalidData)
}

/// Validate a replacement under its original edit lease. Materialize new files only after checking
/// ownership and revision. No failed write may remove the previously referenced resources.
fn replace_payload(
    session: &crate::storage::Session<'_>,
    item: &mut Value,
    text: String,
    files: Vec<super::FileInput>,
) -> Result<()> {
    super::attachments::validate(&text, files.len())?;
    if super::submission::command(&text).is_some() {
        return Err(Error::ProjectBusy);
    }
    let previous = super::attachments::manifest(item)?;
    let saved = super::attachments::persist(session, &files, &previous)?;
    item["attachments"] = json!(saved);
    item["text"] = text.into();
    item.as_object_mut()
        .ok_or(Error::InvalidData)?
        .remove("failureReason");
    Ok(())
}

/// Invalidate old editor actions on every transition, including cancellation and abandonment.
fn release(item: &mut Value) -> Result<()> {
    item["revision"] = increment(item["revision"].as_u64().ok_or(Error::InvalidData)?)?.into();
    item["state"] = "waiting".into();
    item.as_object_mut()
        .ok_or(Error::InvalidData)?
        .remove("editorId");
    Ok(())
}

/// A paused queue may require a different action, e.g. repairing an attachment.
pub(super) fn can_resume(q: &Queue) -> bool {
    matches!(
        q.paused.as_deref(),
        Some("manual" | "failed" | "stopped" | "restarted" | "cancelled")
    ) && !q.items.iter().any(|v| v["state"] == "unknown")
        && !q
            .items
            .first()
            .is_some_and(|v| v["taskFlow"] == true && v["state"] == "waiting")
}

impl QueueAction {
    /// Change exactly one saved version. Return false for an already detached document, never for stale edits.
    pub(super) fn apply(
        self,
        q: &mut Queue,
        session: &crate::storage::Session<'_>,
    ) -> Result<bool> {
        use QueueAction::*;
        match self {
            ResumeFlow {
                version,
                item_id,
                revision,
                step_id,
            } if q.version == version
                && q.head.is_none()
                && matches!(
                    q.paused.as_deref(),
                    Some(
                        "manual" | "restarted" | "failed" | "stopped" | "cancelled" | "noProgress"
                    )
                )
                && !q.items.iter().any(|i| i["state"] == "unknown") =>
            {
                let item = q.items.first_mut().ok_or(Error::StaleRevision)?;
                if item["itemId"] != item_id.to_string()
                    || item["revision"] != revision
                    || item["state"] != "waiting"
                    || item["taskFlow"] != true
                    || !item["executionId"].is_null()
                    || !item["phase"].is_null()
                    || super::task_mcp::step_id(item)? != step_id
                {
                    return Err(Error::StaleRevision);
                }
                // Exhaustion is the only continuation that may discard a spent
                // budget on explicit restart. Check it before resume removes it.
                let checkpoint = &item["continuation"];
                let spent = checkpoint["reason"] == "exhausted";
                if spent != (q.paused.as_deref() == Some("noProgress"))
                    || spent
                        && (checkpoint["retriesUsed"] != 3
                            || step_id.is_none()
                            || checkpoint["stepId"] != json!(step_id))
                {
                    return Err(Error::StaleRevision);
                }
                super::task_mcp::resume(item)?;
                q.paused = None;
            }
            ClearFlow {
                version,
                item_id,
                revision,
            } if q.version == version && !q.items.iter().any(|i| i["state"] == "unknown") => {
                let pos = q
                    .items
                    .iter()
                    .position(|row| {
                        row["itemId"] == item_id.to_string()
                            && row["revision"] == revision
                            && row.get("flowDone").is_some()
                            && row["state"] == "waiting"
                            && row["executionId"].is_null()
                            && row["phase"].is_null()
                    })
                    .ok_or(Error::StaleRevision)?;
                if q.head == Some(item_id) {
                    return Err(Error::StaleRevision);
                }
                super::presentation::record_clear(q, pos, revision)?;
                q.items.remove(pos);
                // A replacement has no failed predecessor. Never wake another waiting row.
                if q.items.is_empty() {
                    q.paused = None;
                } else if pos == 0 {
                    q.paused = Some("manual".into());
                }
            }
            Pause { version } if q.version == version && q.paused.is_none() => {
                q.paused = Some("manual".into())
            }
            Resume { version } if q.version == version && can_resume(q) => q.paused = None,
            RetryStep {
                version,
                execution_id,
            } if q.version == version && q.paused.is_some() => {
                if !q.items.first().is_some_and(|v| v["state"] == "unknown")
                    || q.results
                        .iter()
                        .any(|r| r["executionId"] == execution_id.to_string())
                {
                    return Err(Error::StaleRevision);
                }
                let item = &q.items[0];
                let key = execution_id.to_string();
                if item["executionId"] != key
                    || q.head.is_none_or(|head| item["itemId"] != json!(head))
                {
                    return Err(Error::StaleRevision);
                }
                let marker = format!("cli-reply-{key}");
                let mut has_event = false;
                session.visit_complete(|e| {
                    has_event |= e.message_id == marker || e.result_id.as_deref() == Some(&key);
                })?;
                let gap=(!has_event && item["displayTurn"].is_u64()).then(||json!({
                    "format":1,"action":"retryStep","projectId":item["projectId"],"queueId":q.queue_id,
                    "itemId":item["itemId"],"executionId":execution_id,"ordinal":item["displayTurn"],
                    "revision":item["claimedRevision"],"phase":item["phase"],"missing":true
                }));
                crate::storage::recovery::expire_controls(
                    &mut q.submissions,
                    &execution_id.to_string(),
                );
                if !super::workflow::checkpoint(q, execution_id, "unknown")? {
                    return Err(Error::StaleRevision);
                }
                if let Some(gap) = gap {
                    let attempt = q
                        .submissions
                        .iter_mut()
                        .find(|r| r["itemId"] == gap["itemId"])
                        .and_then(|r| r["attempts"].as_array_mut())
                        .and_then(|a| a.last_mut())
                        .filter(|a| a["status"] == "unknown" && a["executionId"] == key)
                        .ok_or(Error::InvalidReference)?;
                    attempt["reviewGap"] = gap;
                }
                // Only release the uncertain attempt. Resume is a separate explicit action.
                q.paused = Some("manual".into());
            }
            Review {
                version,
                execution_id,
                keep_paused,
            } if q.version == version && q.paused.is_some() => {
                let head = q.head.ok_or(Error::StaleRevision)?;
                let item = q.items.first().ok_or(Error::StaleRevision)?;
                if item["state"] != "unknown"
                    || item["itemId"] != head.to_string()
                    || item["executionId"] != execution_id.to_string()
                {
                    return Err(Error::StaleRevision);
                }
                // A shared unknown was recorded immediately for notification. Review changes only
                // that record, never emits another event or treats the missing result as success.
                if let Some(result) = q
                    .results
                    .iter_mut()
                    .find(|r| r["executionId"] == execution_id.to_string())
                {
                    if result["status"] != "unknown"
                        || result["reviewed"] != false
                        || result["itemId"] != item["itemId"]
                        || !item["sharedScope"].is_string()
                        || result["sharedScope"] != item["sharedScope"]
                    {
                        return Err(Error::StaleRevision);
                    }
                    result["reviewed"] = json!(true);
                } else {
                    q.results.push(json!({"executionId":execution_id,"itemId":head,"status":"unknown","reviewed":true}));
                }
                if let Some(ms) = super::timing::wall_ms()
                    && let Some(result) = q
                        .results
                        .iter_mut()
                        .find(|r| r["executionId"] == execution_id.to_string())
                {
                    result["completedAtMs"] = ms.into();
                }
                q.items.remove(0);
                q.head = None;
                q.paused = keep_paused.then(|| "manual".into());
            }
            Detach { editor_id } => {
                let mut changed = false;
                for item in &mut q.items {
                    if item["state"] == "editing" && item["editorId"] == editor_id.to_string() {
                        release(item)?;
                        changed = true;
                    }
                }
                if !changed {
                    return Ok(false);
                }
                q.paused.get_or_insert_with(|| "manual".into());
            }
            Begin {
                item_id, revision, ..
            }
            | Cancel {
                item_id, revision, ..
            }
            | Save {
                item_id, revision, ..
            }
            | Remove { item_id, revision } => {
                let index = q
                    .items
                    .iter()
                    .position(|v| v["itemId"] == item_id.to_string() && v["revision"] == revision)
                    .ok_or(Error::StaleRevision)?;
                let item = &mut q.items[index];
                if q.head == Some(item_id)
                    || !item["executionId"].is_null()
                    || !item["phase"].is_null()
                    || !item["attachments"].is_array()
                {
                    return Err(Error::StaleRevision);
                }
                match self {
                    Begin { editor_id, .. }
                        if item["state"] == "waiting"
                            && item.get("flowDone").is_none()
                            && !editor_id.is_nil() =>
                    {
                        item["revision"] = increment(revision)?.into();
                        item["state"] = "editing".into();
                        item["editorId"] = json!(editor_id);
                    }
                    Remove { .. } if item["state"] == "waiting" && item["taskFlow"] != true => {
                        let mut matches = q.submissions.iter_mut().filter(|s| {
                            s["itemId"] == item["itemId"]
                                || s["submissionId"] == item["submissionId"]
                        });
                        let receipt = matches.next().ok_or(Error::InvalidReference)?;
                        if matches.next().is_some()
                            || receipt.get("removed").is_some()
                            || ["itemId", "submissionId", "queueId", "chatArea", "projectId"]
                                .iter()
                                .any(|k| receipt[*k] != item[*k])
                        {
                            return Err(Error::InvalidReference);
                        }
                        receipt["removed"] = json!({"format":1,"action":"remove","itemId":item_id,
                            "submissionId":item["submissionId"],"revision":revision,"version":increment(q.version)?});
                        q.items.remove(index);
                    }
                    Save { editor_id, .. } | Cancel { editor_id, .. }
                        if item["state"] == "editing"
                            && item["editorId"] == editor_id.to_string() =>
                    {
                        if let Save {
                            text, attachments, ..
                        } = self
                        {
                            replace_payload(session, item, text, attachments)?;
                        }
                        release(item)?;
                    }
                    _ => return Err(Error::StaleRevision),
                }
            }
            _ => return Err(Error::StaleRevision),
        }
        // Repairing or removing the broken row unlocks Resume, never dispatches its successor implicitly.
        if q.paused.as_deref() == Some("attachment")
            && !q
                .items
                .iter()
                .any(|row| row["failureReason"] == "attachment")
        {
            q.paused = Some("manual".into());
        }
        Ok(true)
    }
}

impl Runtimes {
    /// Identity only. Never call with_queue or hold a process lock during history I/O. An area that is busy with its disk
    /// delays this answer, but nobody who needs the registry meanwhile.
    pub fn matches_history_view(&self, target: QueueTarget) -> bool {
        let key = (target.project_id, target.chat_area);
        let current = || {
            let registry = locked(&self.registry);
            let ending =
                registry.closed || registry.exiting || registry.closing.contains_key(&key.0);
            registry.slots.get(&key).filter(|_| !ending).cloned()
        };
        let Some(slot) = current() else {
            return false;
        };
        let same = {
            let area = locked(&slot);
            let queue = area.queue.as_ref();
            area.state.generation == target.generation
                && queue.is_some_and(|q| q.queue_id == target.queue_id)
        };
        // It may have been closed or replaced while we waited for the area.
        same && current().is_some_and(|now| Arc::ptr_eq(&now, &slot))
    }

    /// Take the current generation only, then release the registry before doing this area's disk I/O.
    pub(super) fn with_queue<T>(
        &self,
        store: &Store,
        target: QueueTarget,
        work: impl FnOnce(&mut Instance, Queue) -> Result<T>,
    ) -> Result<T> {
        self.with_queue_reader(store, target, |s| s.request_queue(), work)
    }

    /// Delivery and ordinary requests share every slot and lifecycle check.
    /// Only the session knows which committed image the reader may observe.
    pub(super) fn with_queue_reader<T>(
        &self,
        store: &Store,
        target: QueueTarget,
        read: impl FnOnce(&crate::storage::Session<'_>) -> Result<Queue>,
        work: impl FnOnce(&mut Instance, Queue) -> Result<T>,
    ) -> Result<T> {
        let key = (target.project_id, target.chat_area);
        let slot = {
            let registry = locked(&self.registry);
            if registry.closed || registry.exiting || registry.closing.contains_key(&key.0) {
                return Err(Error::ProjectBusy);
            }
            registry
                .slots
                .get(&key)
                .cloned()
                .ok_or(Error::UnknownProject)?
        };
        let mut area = super::checked(&slot)?;
        if area.retiring
            || area.state.generation != target.generation
            || area
                .queue
                .as_ref()
                .is_none_or(|q| q.queue_id != target.queue_id)
        {
            return Err(Error::StaleRevision);
        }
        if area.state.recovery_pending {
            return Err(Error::DurabilityUncertain);
        }
        // Requests see neither a speculative after-image nor a stale baseline.
        // Recovery uses read_queue instead: it must inspect the physical witness.
        let queue = area.read_queue_with(store, read)?;
        work(&mut area, queue)
    }

    /// Apply a guarded action. A dead process may be reviewed but never reused or silently restarted.
    pub fn change_queue(
        &self,
        store: &Store,
        target: QueueTarget,
        action: QueueAction,
    ) -> Result<()> {
        self.apply_queue_change(store, target, action, None)
    }

    /// Whether this click needs the phone's registration first: the next task came from a phone, and nothing allows it to go
    /// on now. Reading an outdated queue answers no, and the ordinary click then explains itself.
    pub fn waits_for_phone(&self, store: &Store, target: QueueTarget, version: u64) -> bool {
        let waits = self.with_queue(store, target, |area, q| {
            Ok(q.version == version && area.waits_for_grant(&q))
        });
        waits.unwrap_or(false)
    }

    /// Commit a user-requested continuation only while the original slot is idle, ready and still
    /// within its click deadline. The ordinary local queue has no dependency on remote availability.
    pub(crate) fn resume_registered(
        &self,
        store: &Store,
        target: QueueTarget,
        version: u64,
        deadline: std::time::Instant,
    ) -> Result<()> {
        self.apply_queue_change(
            store,
            target,
            QueueAction::Resume { version },
            Some(deadline),
        )
    }

    /// Compare the optional remote deadline under the same area lock as the queue revision and
    /// the pause mutation. Use a single commit and the existing FIFO driver for both callers.
    fn apply_queue_change(
        &self,
        store: &Store,
        target: QueueTarget,
        action: QueueAction,
        deadline: Option<std::time::Instant>,
    ) -> Result<()> {
        self.with_queue(store, target, |area, mut q| {
            if deadline.is_some_and(|until| {
                std::time::Instant::now() >= until
                    || !area.can_send_direct()
                    || q.head.is_some()
                    || q.items.first().is_none_or(|row| row["state"] != "waiting")
            }) {
                return Err(Error::StaleRevision);
            }
            let follow_up = match &action {
                QueueAction::ForceContinue { language, .. } => Some(*language),
                _ => None,
            };
            let resume_flow = matches!(action, QueueAction::ResumeFlow { .. });
            if (resume_flow || follow_up.is_some())
                && (!area.can_send_direct()
                    || area.driver.is_some()
                    || area.wait.is_some()
                    || area.flow_closing
                    || area.flow_ticket.is_some()
                    || area.early_result.is_some()
                    || area.process.as_ref().is_some_and(|p| p.changing_mode()))
            {
                return Err(Error::ProjectBusy);
            }
            // Consume the exact reviewed claim and save its follow-up in one barrier.
            // Never release a waiting successor between the two operations.
            let action = if let QueueAction::ForceContinue {
                version,
                item_id,
                revision,
                execution_id,
                ..
            } = action
            {
                let head = q.items.first().ok_or(Error::StaleRevision)?;
                if q.head != Some(item_id)
                    || head["revision"] != revision
                    || q.version != version
                    || area.state.context_lost
                    || head["directOnly"] == true
                    || !head["imageTaskId"].is_null()
                    || head["autoCompacting"] == true
                    || head["taskFlow"] == true
                    || head.get("flowDone").is_some()
                    || q.items.iter().skip(1).any(|row| row["state"] == "unknown")
                {
                    return Err(Error::StaleRevision);
                }
                QueueAction::Review {
                    version,
                    execution_id,
                    keep_paused: false,
                }
            } else {
                action
            };
            if matches!(
                action,
                QueueAction::Resume { .. } | QueueAction::ResumeFlow { .. }
            ) && area.waits_for_grant(&q)
            {
                return Err(Error::StaleRevision);
            }
            let review = matches!(
                action,
                QueueAction::Review { .. } | QueueAction::RetryStep { .. }
            );
            if review && area.current.is_some() && area.process.is_some() {
                return Err(Error::ProjectBusy);
            }
            // A desktop rewrite is private by default, even when the previous revision was shared.
            // The remote adapter separately validates and preserves the original grant on its own writer.
            if let QueueAction::Save { item_id, .. } = &action
                && let Some(item) = q
                    .items
                    .iter_mut()
                    .find(|row| row["itemId"] == item_id.to_string())
                && let Some(fields) = item.as_object_mut()
            {
                fields.remove("sharedScope");
                fields.remove("sharedProvenance");
                fields.remove("sharedDesktop");
                fields.remove("sharedImages");
            }
            let preimage = resume_flow.then(|| q.fingerprint()).transpose()?;
            let decision = ReviewCommit::capture(target, &q, &action)?;
            let session = if follow_up.is_some()
                || resume_flow
                || matches!(action, QueueAction::ClearFlow { .. })
            {
                area.recovery_session(store)?
            } else {
                store.session(target.project_id, target.chat_area)?
            };
            if !action.apply(&mut q, &session)? {
                return Ok(());
            }
            if let Some(language) = follow_up {
                let reviewed = decision.ok_or(Error::StaleRevision)?;
                reviewed.stage_follow_up(store, &mut q, language)?;
            }
            // Keep the durable pause until the new claim (or a preflight
            // pause) replaces it. No intermediate unpaused, ticketless row.
            if let Some(before) = preimage {
                return area.dispatch_resumed(store, q, before);
            }
            area.commit_change(store, &mut q, decision)?;
            Ok(())
        })
    }
}

/// Whether an item is part of the conversation with the model, unlike a direct command.
fn continues(item: &Value) -> bool {
    item["directOnly"] != true || item["modelRole"] == "compaction"
}

impl Instance {
    /// Use the slot's immutable area identity rather than a webview's project path.
    pub(super) fn key(&self) -> Key {
        (self.state.project_id, self.state.chat_area)
    }

    /// Verify lifecycle, canonical directory, queue ownership and non-regressing version before any change.
    pub(super) fn read_queue(&self, store: &Store) -> Result<Queue> {
        self.read_queue_with(store, |s| s.queue())
    }

    pub(super) fn read_queue_with(
        &self,
        store: &Store,
        read: impl FnOnce(&crate::storage::Session<'_>) -> Result<Queue>,
    ) -> Result<Queue> {
        let key = self.key();
        let cwd = self.state.cwd.as_deref().ok_or(Error::InvalidDirectory)?;
        let queue = store.read_active_queue(key.0, key.1, cwd, read)?;
        if self
            .queue
            .as_ref()
            .is_none_or(|old| old.queue_id != queue.queue_id)
            || queue.version < self.state.queue_version
        {
            return Err(Error::StaleRevision);
        }
        Ok(queue)
    }

    /// Local and shared reviews publish the same minimal proof, never a
    /// second shared result. Only the initial, confirmed action may advance.
    pub(super) fn commit_change(
        &mut self,
        store: &Store,
        q: &mut Queue,
        decision: Option<ReviewCommit>,
    ) -> Result<()> {
        if let Some(d) = decision {
            if !d.matches(self) || d.version != increment(q.version)? {
                return Err(Error::StaleRevision);
            }
            if !self.state.execution_ready && !q.items.is_empty() {
                q.paused = Some("manual".into());
            }
            let row = q
                .submissions
                .iter_mut()
                .find(|r| r["itemId"] == json!(d.item) && r["submissionId"] == json!(d.submission))
                .ok_or(Error::StaleRevision)?;
            d.append(row)?;
            q.version = d.version;
            // A newly appended keep must itself be the current, readable
            // decision before it can release the physical claim on disk.
            if !crate::storage::recovery::valid_new_decision(q, d.record(q)?, d.owner)? {
                return Err(Error::StaleRevision);
            }
            let session = store.session(d.target.project_id, d.target.chat_area)?;
            match session.save_barrier(q) {
                Ok(saved) => *q = saved,
                Err(Error::DurabilityUncertain) => {
                    self.pending_review = Some(d);
                    self.state.recovery_pending = true;
                    // An exited child already owns a failure and an unknown
                    // current. Do not settle it again or replace its diagnosis.
                    if self.state.failure.is_none() {
                        self.fail(super::Failure::Preparation);
                    }
                    return Err(Error::DurabilityUncertain);
                }
                Err(error) => return Err(error),
            }
            self.finish_review(q, d)?;
        } else {
            self.commit_user(store, q)?;
        }
        self.advance_committed(store, q);
        Ok(())
    }

    fn finish_review(&mut self, q: &Queue, d: ReviewCommit) -> Result<()> {
        if !d.matches(self) || !d.published(q)? {
            return Err(Error::StaleRevision);
        }
        self.state.queue_version = q.version;
        self.invalidate_flow(q);
        if self.state.execution.is_none_or(|owner| owner == d.owner) {
            self.current = None;
            self.state.outcome = None;
            self.state.execution = None;
            self.wait = None;
            self.interrupt = None;
        }
        self.pending_review = None;
        self.state.recovery_pending = false;
        Ok(())
    }

    pub(super) fn recover_review(&mut self, store: &Store, d: ReviewCommit) -> Result<()> {
        if !d.matches(self) || self.process.is_some() {
            return Err(Error::StaleRevision);
        }
        let session = store.session(d.target.project_id, d.target.chat_area)?;
        let q = self.read_queue(store)?;
        if !d.published(&q)? {
            return Err(Error::StaleRevision);
        }
        // A later retry confirms the decision only, not permission to dispatch.
        let hold = (q.paused.is_none() && !q.items.is_empty())
            .then(|| super::flow_delay::Recovery::from_queue(&q))
            .transpose()?;
        session.confirm_witness(&q)?;
        self.finish_review(&q, d)?;
        self.flow_recovery = hold;
        self.state.recovery_pending = self.flow_recovery.is_some();
        Ok(())
    }

    /// A failed user save can coexist with a dead owner or an active claim.
    /// The witness must be resolved before reading that claim's version.
    pub(super) fn recover_pending_queue(&mut self, store: &Store) -> Result<()> {
        let expected = self.pending_queue.ok_or(Error::StaleRevision)?;
        let q = self.read_queue(store)?;
        if q.queue_id != expected.0 || self.process.is_some() {
            return Err(Error::StaleRevision);
        }
        let session = store.session(self.state.project_id, self.state.chat_area)?;
        if q.version != expected.1 {
            return Err(Error::StaleRevision);
        }
        let hold = (q.head.is_none() && q.paused.is_none() && !q.items.is_empty())
            .then(|| super::flow_delay::Recovery::from_queue(&q))
            .transpose()?;
        let dead = self.current;
        if let Some(id) = dead
            && (self
                .state
                .execution
                .is_none_or(|owner| owner.execution_id != id)
                || q.items
                    .first()
                    .is_none_or(|i| i["state"] != "unknown" || i["executionId"] != json!(id))
                || q.paused.is_none())
        {
            return Err(Error::StaleRevision);
        }
        // pending_queue is set on the barrier's post-rename failure, not
        // on ordinary I/O errors. A missing witness cannot authenticate a
        // same-version replacement, even if its row and receipt agree.
        session.confirm_witness(&q)?;
        self.state.queue_version = q.version;
        self.pending_queue = None;
        // A dead claim is still held in the queue. Only an explicit review
        // can free it. Never carry a dead process's current into the new slot.
        if dead.is_some() {
            self.current = None;
        }
        if hold.is_some() {
            self.flow_recovery = hold;
        }
        self.state.recovery_pending = self.unconfirmed.is_some() || self.flow_recovery.is_some();
        Ok(())
    }

    pub(super) fn commit_user(&mut self, store: &Store, queue: &mut Queue) -> Result<()> {
        // A legitimate edit can move a live delay ticket to a new snapshot,
        // but must not adopt an unrelated same-version replacement.
        let ticket = self.ticket_snapshot().map(|s| s.clone());
        let mode = ticket
            .as_deref()
            .map_or(Publication::Barrier, Publication::Checked);
        self.commit_inner(store, queue, mode)
    }
    pub(super) fn commit(&mut self, store: &Store, queue: &mut Queue) -> Result<()> {
        self.commit_inner(store, queue, Publication::Ordinary)
    }
    /// Publish the invalidation token only after the versioned snapshot has been saved.
    fn commit_inner(
        &mut self,
        store: &Store,
        queue: &mut Queue,
        mode: Publication<'_>,
    ) -> Result<()> {
        queue.version = increment(queue.version)?;
        // Piggyback on an existing checkpoint. A clock change by itself never
        // commits a queue, advances its version, or acquires a writer.
        let timing = self
            .live_activity()
            .filter(|a| Some(a.item_id) == queue.head && a.queue_id == queue.queue_id);
        if let (Some(activity), Some(row)) = (timing, queue.items.first_mut()) {
            activity.save(queue.queue_id, row);
        }
        let session = store.session(self.state.project_id, self.state.chat_area)?;
        let barrier = matches!(mode, Publication::Barrier | Publication::Checked(_));
        match session.save_change(queue, mode) {
            Ok(saved) if barrier => *queue = saved,
            Ok(_) => {}
            Err(Error::DurabilityUncertain) if barrier => {
                self.pending_queue = Some((queue.queue_id, queue.version));
                self.state.recovery_pending = true;
                // Recovery rechecks the published queue and holds its front.
                // Do not attempt a second save for an invalidated timer here.
                self.flow_ticket.take();
                if self.state.failure.is_none() {
                    self.fail(super::Failure::Preparation);
                }
                return Err(Error::DurabilityUncertain);
            }
            Err(e) => return Err(e),
        }
        if timing.is_some()
            && let Some(clock) = self.stream.as_mut().and_then(|s| s.clock.as_mut())
        {
            clock.pause(queue.paused.is_some());
        }
        self.state.queue_version = queue.version;
        self.invalidate_flow(queue);
        Ok(())
    }

    /// A direct command may neither overtake work nor enter a generation that is stopping or has lost its pipe.
    pub(super) fn can_send_direct(&self) -> bool {
        self.state.status == Status::Idle
            && self.state.execution_ready
            && self.process.is_some()
            && self.current.is_none()
            && self.interrupt.is_none()
            && self.writing.is_none()
    }

    /// Test-only untargeted claim. Production dispatch must keep a Recovery target.
    #[cfg(test)]
    pub(super) fn advance(&mut self, store: &Store) -> Result<()> {
        self.advance_matching(store, None)
    }

    /// The caller already saved the user's decision. Do not report a
    /// scheduling error as a failed mutation or re-read a paused queue.
    pub(super) fn advance_committed(&mut self, store: &Store, q: &Queue) {
        if q.paused.is_some()
            || q.head.is_some()
            || self.current.is_some()
            || !self.state.execution_ready
            || self.state.status != Status::Idle
            || self.flow_ticket.is_some()
            || q.items
                .first()
                .is_none_or(|item| item["state"] != "waiting" || !item["continuation"].is_null())
        {
            return;
        }
        match super::flow_delay::Recovery::from_queue(q) {
            Ok(target) => self.advance_successor(store, target),
            Err(_) => self.fail(super::Failure::Preparation),
        }
    }

    /// This tick belongs to one committed predecessor. If dispatch failed,
    /// retry only the barrier, never the write to the child.
    pub(super) fn advance_successor(&mut self, store: &Store, target: super::flow_delay::Recovery) {
        if self.flow_closing {
            self.advance_on_cancel = Some(target);
        } else if self.advance_matching(store, Some(&target)).is_err()
            && self.pending_queue.is_none()
            && self.flow_recovery.is_none()
        {
            self.flow_recovery = Some(target);
            self.fail(super::Failure::Preparation);
        }
    }

    fn advance_matching(
        &mut self,
        store: &Store,
        target: Option<&super::flow_delay::Recovery>,
    ) -> Result<()> {
        if self.current.is_some()
            || self.state.status != Status::Idle
            || !self.state.execution_ready
        {
            return Ok(());
        }
        let q = self.read_queue(store)?;
        let source = match target {
            Some(target) => {
                let Some((execution, before)) = target.waiting_claim(&q)? else {
                    return Ok(());
                };
                Dispatch::Successor(execution, before)
            }
            None => Dispatch::Queued,
        };
        if q.paused.is_some() || q.head.is_some() || q.items.is_empty() {
            return Ok(());
        }
        // Tail submissions, lease releases and unrelated queue mutations must
        // not steal a delayed turn. Only a live ticket may send a continuation.
        if self.flow_ticket.is_some() || !q.items[0]["continuation"].is_null() {
            return Ok(());
        }
        self.dispatch(store, q, source)
    }

    /// Work that came from a phone needs its original grant and a live registration. Local work needs neither.
    fn may_advance(&self, item: &Value) -> bool {
        let lease = self.shared_lease.as_ref();
        item.get("sharedScope")
            .is_none_or(|scope| lease.is_some_and(|lease| lease.permits(scope)))
    }

    /// Whether going on now would start a task that may not start. A task that is already running, or a message that is just
    /// being edited, does not count: nothing starts before it is done, and then the next task is checked by itself.
    fn waits_for_grant(&self, q: &Queue) -> bool {
        let next = q.items.first().filter(|row| row["state"] == "waiting");
        next.is_some_and(|row| !self.may_advance(row))
    }

    /// Commands and image results are admitted only by their original caller, never a scheduler tick.
    pub(super) fn dispatch(
        &mut self,
        store: &Store,
        mut q: Queue,
        source: Dispatch<'_>,
    ) -> Result<()> {
        let image = matches!(source, Dispatch::Image(..));
        let direct = matches!(source, Dispatch::Command(_)) || image;
        // A pause before claim uses the same predecessor check but owns no execution.
        let before = match source {
            Dispatch::Resumed(_, before)
            | Dispatch::Successor(_, before)
            | Dispatch::Delayed(before)
            | Dispatch::Command(before)
            | Dispatch::Image(_, before) => Some(before),
            Dispatch::Queued => None,
        };
        let pause = |area: &mut Self, store: &Store, q: &mut Queue| {
            area.commit_inner(
                store,
                q,
                before.map_or(Publication::Ordinary, Publication::Checked),
            )
        };
        let item = &mut q.items[0];
        if item["state"] != "waiting" || !item["executionId"].is_null() || !item["phase"].is_null()
        {
            return Ok(());
        }
        // Recovered or remotely edited work needs the original account and a fresh, live
        // registration even when the scheduler was woken by a purely local successor tick.
        if !self.may_advance(item) {
            q.paused = Some("manual".into());
            return pause(self, store, &mut q);
        }
        if item.get("sharedScope").is_some() && !super::shared::valid_shared_payload(item) {
            item["failureReason"] = "attachment".into();
            q.paused = Some("attachment".into());
            return pause(self, store, &mut q);
        }
        let key = self.key();
        if item["taskFlow"] == true {
            if item["requiresReview"] == true
                || !item["attachments"].as_array().is_some_and(Vec::is_empty)
            {
                return Err(Error::InvalidReference);
            }
            super::task_mcp::refresh_prompt(item)?;
        }
        let text = super::workflow::prompt(item)?;
        let id: Uuid =
            serde_json::from_value(item["itemId"].clone()).map_err(|_| Error::InvalidData)?;
        let Some(record) = q.submissions.iter_mut().find(|r| {
            r["itemId"] == item["itemId"]
                && r["submissionId"] == item["submissionId"]
                && r["execution"].is_null()
                && r["executionId"].is_null()
        }) else {
            return Err(Error::InvalidReference);
        };
        if item["projectId"] != key.0.to_string()
            || item["chatArea"] != key.1.name()
            || item["queueId"] != q.queue_id.to_string()
        {
            return Err(Error::InvalidReference);
        }
        // Only the original submission may create a direct-only claim. In particular a recovered
        // waiting row, a queue edit or a resume can never grant permission to run a command.
        let command = super::submission::command(text);
        let is_command = matches!(source, Dispatch::Command(_));
        if command.is_some() != is_command
            || (item["directOnly"] == true) != is_command
            || item.get("imageTaskId").is_some() != image
        {
            q.paused = Some("manual".into());
            return pause(self, store, &mut q);
        }
        let mut role = if command.is_some_and(|name| name.eq_ignore_ascii_case("compact")) {
            ModelRole::Compaction
        } else if item.get("flowDone").is_some() {
            ModelRole::TaskFlow
        } else {
            ModelRole::Normal
        };
        // Freeze only after reading every referenced file under the owning area. Corruption must
        // leave an editable waiting row, not a claim, and never send the caption on its own.
        let manifest = item["attachments"].clone();
        let prepared = if manifest.as_array().is_some_and(Vec::is_empty) {
            BoundRequest::prepare(store, key, role, text)
        } else {
            let session = store.session(key.0, key.1)?;
            let Ok(blocks) = super::attachments::content(&session, item) else {
                item["failureReason"] = "attachment".into();
                q.paused = Some("attachment".into());
                return pause(self, store, &mut q);
            };
            BoundRequest::prepare_blocks(store, key, role, text, blocks)
        };
        // Maintenance is an internal claim of this same row. Check the real payload and its route
        // first, then bind /compact exclusively to this area's explicit compaction preference.
        if let Ok(request) = &prepared
            && !direct
        {
            self.state.context_limit = request.context_limit();
            self.state.compact_at = request.compact_at();
        }
        let auto = !direct
            && self
                .state
                .context_tokens
                .is_some_and(|used| used >= self.state.compact_at)
            && prepared
                .as_ref()
                .is_ok_and(|request| request.policy().auto_compact);
        let prepared = if auto {
            role = ModelRole::Compaction;
            BoundRequest::prepare(store, key, role, "/compact")
        } else {
            prepared
        };
        let Ok(route) = prepared else {
            if direct {
                return Err(Error::InvalidReference);
            }
            q.paused = Some("failed".into());
            return pause(self, store, &mut q);
        };
        #[cfg(test)]
        if self.cut == Some(super::tests::checkpoints::Cut::Prepared) {
            self.shared_lease = None;
        }
        // Reading the files may have taken a while. From here on the task counts as handed over.
        if !self.may_advance(item) {
            q.paused = Some("manual".into());
            return pause(self, store, &mut q);
        }
        if auto {
            item["autoCompacting"] = true.into();
        }
        match role {
            ModelRole::Compaction => item["modelRole"] = "compaction".into(),
            ModelRole::TaskFlow => item["modelRole"] = "taskFlow".into(),
            ModelRole::Normal => {}
        }
        let execution = Execution {
            project_id: key.0,
            chat_area: key.1,
            generation: self.state.generation,
            execution_id: match source {
                Dispatch::Successor(id, _) => id,
                _ => Uuid::new_v4(),
            },
        };
        if item["taskFlow"] == true {
            if let Dispatch::Resumed(epoch, _) = source {
                item["claimEpoch"] = json!(epoch);
            } else if let Some(epoch) = item["continuation"]["epoch"].as_str().map(str::to_owned) {
                item["claimEpoch"] = json!(epoch);
            }
            if !auto {
                super::task_mcp::claim(item, execution.execution_id)?;
            }
        }
        // A workflow keeps its first display identity across retries and internal steps.
        // Neither this alias nor the view revision ever authorizes a write or stop.
        let turn = record["attempts"].as_array().map_or(1, |a| a.len() + 1);
        if turn > 1 && record.get("displayAnchor").is_none() {
            // Earlier versions wrote individual rows without a task anchor.
            record["displayStartTurn"] = json!(turn);
        }
        let anchor = record
            .get("displayAnchor")
            .cloned()
            .unwrap_or_else(|| json!(execution.execution_id));
        item["displayAnchor"] = anchor.clone();
        record["displayAnchor"] = anchor;
        item["displayTurn"] = json!(turn);
        // The maintenance alias is stable but it is not a user payload. Bind
        // the first real version and the complete ordered manifest at claim.
        if !auto && !direct && record.get("payloadClaim").is_none() {
            record["payloadClaim"] = json!({"format":1,"ordinal":turn,"executionId":execution.execution_id,
                "revision":item["revision"],"digest":crate::storage::task_history::payload_digest(&item["text"],&manifest)});
        }
        q.head = Some(id);
        item["state"] = "dispatching".into();
        item["phase"] = "claimed".into();
        item["executionId"] = json!(execution.execution_id);
        item["claimedRevision"] = item["revision"].clone();
        record["execution"] = json!(execution);
        let published = std::cell::OnceCell::new();
        let mode = before.map_or(Publication::Ordinary, |before| Publication::Guarded {
            before,
            published: &published,
            defer: !is_command,
        });
        // Keep ownership on this stack under the slot lock until the pipe
        // accepts. Move it into the slot only on a recoverable failure.
        let claim = matches!(mode, Publication::Guarded { .. })
            .then(|| PendingClaim::capture(&q, execution))
            .transpose()?;
        let committed = self.commit_inner(store, &mut q, mode);
        let pending = match (claim, published.into_inner()) {
            (Some(claim), Some(proof)) => {
                let pending = claim.published(proof, committed.is_ok());
                if committed.is_err() {
                    return Err(self.defer_claim(pending, &source));
                }
                Some(pending)
            }
            _ => {
                committed?;
                None
            }
        };
        #[cfg(test)]
        if self.cut == Some(super::tests::checkpoints::Cut::Claimed) {
            return Err(match pending {
                Some(claim) => self.defer_claim(claim, &source),
                None => Error::DurabilityUncertain,
            });
        }
        let persisted = match source {
            Dispatch::Image(result, _) => self.record_image(store, result),
            _ => Ok(()),
        };
        if persisted.is_err()
            || !self.admit(
                store,
                key,
                execution.generation,
                execution.execution_id,
                Some((route, manifest, pending.as_ref())),
            )
        {
            if let Some(mut pending) = pending {
                match pending.settle(store) {
                    Ok(version) => {
                        self.state.queue_version = version;
                        // The predecessor's terminal is immutable. Polling now
                        // describes the unadmitted successor awaiting review.
                        self.state.execution = Some(execution);
                        self.state.outcome = Some(TurnOutcome::Unknown);
                    }
                    Err(_) => return Err(self.defer_claim(pending, &source)),
                }
            } else {
                let settled = store.settle_head(
                    key.0,
                    key.1,
                    q.queue_id,
                    execution.execution_id,
                    "unknown",
                    (
                        crate::storage::conversations::Settlement::Live,
                        None,
                        None,
                        false,
                    ),
                )?;
                self.state.queue_version = settled.queue.version;
            }
            // A durable review hold is not delivery. Consume the live event with one failure notice.
            if image {
                return Err(Error::DurabilityUncertain);
            }
            return Ok(());
        }
        self.driver = Some(store.clone());
        self.writing = Some(tokio::sync::watch::channel(false).0);
        Ok(())
    }

    /// Only the original pipe's flush may confirm writing. Publish a direct receipt in the same
    /// snapshot, then release any terminal that reached stdout before this worker acquired the lock.
    pub(super) fn written(&mut self, id: &Value) -> Result<()> {
        let Some(store) = self.driver.clone() else {
            return Ok(());
        };
        if self
            .current
            .is_none_or(|current| id != &current.to_string())
        {
            return Ok(());
        }
        let key = self.key();
        let mut q = store.session(key.0, key.1)?.queue()?;
        let item = q.items.first_mut().ok_or(Error::StaleRevision)?;
        if q.head.is_none_or(|h| item["itemId"] != h.to_string())
            || &item["executionId"] != id
            || item["phase"] != "claimed"
            || item["claimedRevision"] != item["revision"]
        {
            return Err(Error::StaleRevision);
        }
        if let Some(clock) = self.stream.as_mut().and_then(|s| s.clock.as_mut()) {
            clock.written();
        }
        let shared_written = item["sharedScope"].is_string()
            && item["autoCompacting"] != true
            && item["directOnly"] != true
            && item.get("flowDone").is_none();
        item["phase"] = "written".into();
        item["state"] = "running".into();
        if item["directOnly"] == true {
            let record = q
                .submissions
                .iter_mut()
                .find(|row| {
                    row["itemId"] == item["itemId"]
                        && row["submissionId"] == item["submissionId"]
                        && &row["execution"]["executionId"] == id
                        && row["kind"] == "claimed"
                })
                .ok_or(Error::StaleRevision)?;
            record["kind"] = "written".into();
            record["version"] = increment(q.version)?.into();
        }
        // The CLI has this message now. However the turn ends, the next start goes on from here.
        if self.relay.is_some()
            && let Some(process) = &self.process
            && continues(item)
        {
            use crate::storage::conversations::Continuation;
            let (generation, session) = (self.state.context_generation, process.session);
            let tokens = q
                .continuation
                .as_ref()
                .filter(|c| (c.generation, c.session) == (generation, session))
                .and_then(|c| c.tokens);
            q.continuation = Some(Continuation {
                generation,
                session,
                tokens,
            });
        }
        self.commit(&store, &mut q)?;
        if let Some(stream) = self.stream.as_mut() {
            stream.shared_written = shared_written && Some(stream.owner) == self.state.execution;
        }
        if let Some(signal) = self.writing.take() {
            signal.send_replace(true);
        }
        if let Some(result) = self.early_result.take() {
            self.receive(self.state.generation, Ok(result));
        }
        Ok(())
    }

    /// Commit the original head before notifying subscribers. Never attribute a successor's error to this result.
    pub(super) fn settle_driver(&mut self, outcome: TurnOutcome) {
        if let Some(clock) = self.stream.as_mut().and_then(|s| s.clock.as_mut()) {
            clock.stop();
        }
        let Some(store) = self.driver.take() else {
            if let Some(stream) = self.stream.as_mut() {
                stream.finish(outcome);
            }
            return;
        };
        use crate::storage::Commit;
        let result = self.finish_turn(&store, outcome);
        // The close gate must never use the physical success of an uncommitted
        // turn, including a plain message, legacy step or maintenance turn.
        let receipt = match result {
            Ok(receipt) => Some(receipt),
            // A visible publication must first be reconciled against its own
            // writer witness. Do not settle or notify through a second path.
            Err(Error::DurabilityUncertain) => None,
            Err(_) => {
                self.flow_ticket.take();
                let key = self.key();
                self.queue
                    .as_ref()
                    .zip(self.stream.as_ref())
                    .and_then(|(q, stream)| {
                        // A second write is only permitted to HOLD the original claim.
                        // No transcript replay, workflow commit or successor dispatch.
                        store
                            .settle_head(
                                key.0,
                                key.1,
                                q.queue_id,
                                stream.owner.execution_id,
                                "unknown",
                                (
                                    crate::storage::conversations::Settlement::Live,
                                    None,
                                    None,
                                    true,
                                ),
                            )
                            .ok()
                    })
            }
        };
        // A persisted unknown already gates submissions and dispatch until
        // explicit review. Only block the slot itself if even the hold failed.
        if receipt.is_none() {
            self.state.execution_ready = false;
        }
        let review = receipt.as_ref().is_none_or(|r| r.kind == Commit::Review)
            || outcome == TurnOutcome::Unknown;
        let logical = if review {
            TurnOutcome::Unknown
        } else {
            outcome
        };
        if review {
            self.state.outcome = Some(logical);
            self.flow_ticket.take();
            if let Some((execution, status)) = &mut self.last_result
                && self
                    .stream
                    .as_ref()
                    .is_some_and(|s| s.owner.execution_id == *execution)
            {
                *status = logical.name();
            }
        }
        if let Some(saved) = &receipt {
            self.publish_commit(saved, logical);
        }
        #[cfg(test)]
        if !review && self.cut == Some(super::tests::checkpoints::Cut::Settled) {
            self.state.execution_ready = false;
            return;
        }
        if let Some(stream) = self.stream.as_mut() {
            stream.finish(logical);
        }
        // Only after the old stream has published its terminal may a successor
        // fail preparation or replace the slot. A retry cannot resettle this turn.
        if let Some(saved) = receipt {
            self.prepare_successor(&store, saved);
        } else {
            // Keep the original admitted queue and stream as immutable evidence.
            // A retry may only establish a barrier, never replay this execution.
            self.unconfirmed = self.stream.as_ref().map(|s| s.owner);
            if self.current.is_none() {
                self.fail(super::Failure::Preparation);
            }
        }
    }

    /// Save the transcript and terminal snapshot in order. Nothing after the
    /// atomic queue publication can change the disposition of this turn.
    fn finish_turn(
        &self,
        store: &Store,
        outcome: TurnOutcome,
    ) -> Result<crate::storage::HeadCommit> {
        let key = self.key();
        let stream = self.stream.as_ref().ok_or(Error::StaleRevision)?;
        let execution = stream.owner.execution_id;
        let queue = self.queue.as_ref().ok_or(Error::StaleRevision)?;
        super::submission::record_text(store, stream, outcome)?;
        store.settle_head(
            key.0,
            key.1,
            queue.queue_id,
            execution,
            outcome.name(),
            (
                match &self.process {
                    Some(child)
                        if outcome == TurnOutcome::Succeeded
                            && self.relay.is_some()
                            && queue.items.first().is_some_and(continues) =>
                    {
                        crate::storage::conversations::Settlement::Continue {
                            cli: child.session,
                            tokens: self.state.context_tokens,
                        }
                    }
                    _ => crate::storage::conversations::Settlement::Live,
                },
                stream.clock.as_ref().map(|clock| clock.snapshot()),
                if outcome == TurnOutcome::Succeeded {
                    let final_ids = stream
                        .final_parts()
                        .into_iter()
                        .collect::<std::collections::HashSet<_>>();
                    let answer = stream
                        .events
                        .iter()
                        .filter_map(|p| match &p.event {
                            super::Output::Text { segment, delta }
                                if final_ids.contains(segment) =>
                            {
                                Some(delta.as_str())
                            }
                            _ => None,
                        })
                        .collect::<String>();
                    crate::storage::batch::Preview::new(&answer)
                } else {
                    None
                },
                stream.flow_review || !stream.http.unsettled.is_empty(),
            ),
        )
    }

    /// Publish only the durable disposition. Never let scheduling finish this stream.
    fn publish_commit(&mut self, receipt: &crate::storage::HeadCommit, outcome: TurnOutcome) {
        use crate::storage::Commit;
        let saved = &receipt.queue;
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        let execution = stream.owner.execution_id;
        self.state.queue_version = saved.version;
        if receipt.kind == Commit::Terminal && outcome == TurnOutcome::Succeeded {
            let segments = stream.final_parts();
            if !segments.is_empty() {
                stream.push(super::Output::FinalParts { segments });
            }
        }
        if let Some(item_id) = self.queue.as_ref().and_then(|q| q.head) {
            let phase = super::presentation::Phase::resolve(saved, item_id, execution);
            let elapsed_ms = stream.clock.as_ref().map(|c| c.snapshot().elapsed_ms);
            let completed_at_ms = stream.clock.as_ref().and_then(|c| c.stopped_at_ms);
            stream.push(super::Output::TaskState {
                phase,
                elapsed_ms,
                completed_at_ms,
            });
        }
    }

    /// Recheck the exact published queue before granting any new work.
    fn prepare_successor(&mut self, store: &Store, receipt: crate::storage::HeadCommit) {
        use crate::storage::Commit;
        let saved = receipt.queue;
        let key = self.key();
        let Some(execution) = self.stream.as_ref().map(|s| s.owner.execution_id) else {
            return;
        };
        let current = store.session(key.0, key.1).and_then(|s| s.queue());
        if receipt.kind == Commit::Duplicate
            || receipt.kind == Commit::Review
            || saved.items.is_empty()
            || saved.paused.is_some()
        {
            return;
        }
        match current {
            Ok(q) if q.queue_id == saved.queue_id && q.version == saved.version => (),
            // A newer owner or revision wins. Never pause a different head.
            Ok(_) => return,
            Err(_) => {
                self.hold_unscheduled(store, &saved);
                return;
            }
        }
        // A buffered terminal can retire its own head, never start the next one
        // on a leader already known to be dead. Keep the exact successor proof.
        if self.draining() {
            self.hold_unscheduled(store, &saved);
            return;
        }
        if saved.items[0]["taskFlow"] == true && !saved.items[0]["continuation"].is_null() {
            if self.arm_flow(store, &saved, execution).is_err() {
                self.hold_unscheduled(store, &saved);
            }
        } else {
            match super::flow_delay::Recovery::from_queue(&saved) {
                Ok(target) => self.advance_successor(store, target),
                Err(_) => self.fail(super::Failure::Preparation),
            }
        }
    }
}
