//! One monotonic wake-up per slot, not one per reader. A serialized continuation
//! is only a checkpoint: without its live ticket it cannot authorize dispatch.
use super::{Instance, Key, Runtimes, locked, queue::Dispatch, task_mcp};
use crate::storage::{Error, Queue, Result, Store, digest, recovery::QueueView};
use serde_json::{Value, json};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const DELAY: Duration = Duration::from_secs(4);

/// Exactly one disposition to verify. Neither a waiting snapshot nor an
/// execution ID proves that a claim or a pause was actually published.
pub(super) enum Recovery {
    Waiting {
        before: String,
        // None denotes a delayed step, never a FIFO dispatch permit.
        execution: Option<Uuid>,
    },
    Resume(String),
    Claim(Box<super::queue::PendingClaim>),
    Pause(String),
}
impl Recovery {
    fn from_ticket(ticket: &Ticket) -> Self {
        Self::Waiting {
            before: ticket.snapshot.clone(),
            execution: None,
        }
    }
    pub(super) fn from_queue(q: &Queue) -> Result<Self> {
        let row = q.items.first().ok_or(Error::InvalidReference)?;
        let execution = if row["continuation"].is_null() {
            Some(Uuid::new_v4())
        } else {
            if row["taskFlow"] != true || id(&row["continuation"]["epoch"])?.is_nil() {
                return Err(Error::InvalidReference);
            }
            None
        };
        if q.head.is_some()
            || q.paused.is_some()
            || id(&row["itemId"])?.is_nil()
            || id(&row["submissionId"])?.is_nil()
            || row["revision"].as_u64().is_none_or(|n| n == 0)
        {
            return Err(Error::InvalidReference);
        }
        Ok(Self::Waiting {
            before: q.fingerprint()?,
            execution,
        })
    }
    pub(super) fn waiting_claim(&self, q: &Queue) -> Result<Option<(Uuid, &str)>> {
        let Self::Waiting { before, execution } = self else {
            return Err(Error::StaleRevision);
        };
        if q.fingerprint()? != *before {
            return Err(Error::StaleRevision);
        }
        Ok(execution.map(|id| (id, before.as_str())))
    }
}
// A lease is not an execution. It survives a predecessor's recovery, but
// cannot be used as a checkpoint or a new dispatch permit.
fn valid_successor(q: &Queue, row: &Value) -> bool {
    let mut matches = q
        .submissions
        .iter()
        .filter(|s| s["itemId"] == row["itemId"] || s["submissionId"] == row["submissionId"]);
    let Some(record) = matches.next() else {
        return false;
    };
    if matches.next().is_some()
        || record["projectId"] != row["projectId"]
        || record["chatArea"] != row["chatArea"]
        || record["queueId"] != json!(q.queue_id)
        || record["queueId"] != row["queueId"]
        || record["itemId"] != row["itemId"]
        || record["submissionId"] != row["submissionId"]
        || !record["execution"].is_null()
        || !record["executionId"].is_null()
        || record.get("cleared").is_some()
    {
        return false;
    }
    row["executionId"].is_null()
        && row["phase"].is_null()
        && row["claimedRevision"].is_null()
        && (row["state"] == "waiting"
            || (row["state"] == "editing"
                && row["taskFlow"] != true
                && row.get("flowDone").is_none()
                && row["continuation"].is_null()
                && row["revision"].as_u64().is_some_and(|n| n > 0)
                && id(&row["editorId"]).is_ok_and(|v| !v.is_nil())))
}
pub(super) struct Ticket {
    // Unlike the step proof this advances on authorized tail edits and ACKs.
    snapshot: String,
    key: Key,
    generation: u64,
    context: u64,
    queue: Uuid,
    item: Uuid,
    revision: u64,
    previous: Uuid,
    epoch: Uuid,
    step: String,
    proof: String,
    due: Instant,
    store: Store,
    // Dropping the sole sender cancels the sleep immediately. The worker holds
    // only a weak slot reference, never a process, registry or data lease.
    _cancel: mpsc::Sender<()>,
}
fn id(value: &Value) -> Result<Uuid> {
    serde_json::from_value(value.clone()).map_err(|_| Error::InvalidReference)
}
fn proof(item: &Value) -> String {
    digest(
        json!([
            item["text"],
            item["plan"],
            item["planPath"],
            item["flowDone"],
            item["continuation"],
            item["submissionId"]
        ])
        .to_string()
        .as_bytes(),
    )
}
impl Ticket {
    fn matches(&self, area: &Instance, q: &Queue) -> bool {
        let Some(item) = q.items.first() else {
            return false;
        };
        self.key == area.key()
            && self.generation == area.state.generation
            && q.queue_id == self.queue
            && q.head.is_none()
            && q.paused.is_none()
            && item["taskFlow"] == true
            && item["state"] == "waiting"
            && item["executionId"].is_null()
            && item["phase"].is_null()
            && item["itemId"] == json!(self.item)
            && item["revision"] == self.revision
            && item["continuation"]["epoch"] == json!(self.epoch)
            && item["continuation"]["previous"] == json!(self.previous)
            && item["continuation"]["stepId"] == self.step
            && task_mcp::step_id(item).ok().flatten().as_ref() == Some(&self.step)
            && item["requiresReview"] != true
            && proof(item) == self.proof
            && q.submissions.iter().any(|r| {
                r["itemId"] == item["itemId"]
                    && r["submissionId"] == item["submissionId"]
                    && r["execution"].is_null()
                    && r["attempts"]
                        .as_array()
                        .and_then(|a| a.last())
                        .is_some_and(|a| {
                            a["executionId"] == json!(self.previous) && a["status"] == "succeeded"
                        })
            })
    }
}

impl Instance {
    pub(super) fn suspend_flow_for_close(&mut self) {
        self.flow_closing = true;
        self.cancel_fill();
        if let Some(stream) = self.stream.as_mut() {
            stream.http.references.clear();
            for flight in stream.http.fetches.values_mut() {
                flight.references.take();
            }
        }
        if let Some(ticket) = self.flow_ticket.take() {
            // Save only identity evidence. Dropping the sender revokes the timer.
            self.flow_recovery = Some(Recovery::from_ticket(&ticket));
        }
    }

    pub(super) fn arm_flow(&mut self, store: &Store, q: &Queue, previous: Uuid) -> Result<()> {
        let row = q.items.first().ok_or(Error::InvalidReference)?;
        let c = &row["continuation"];
        let key = self.key();
        if self.flow_closing {
            self.flow_recovery = Some(Recovery::from_queue(q)?);
            return Ok(());
        }
        let (cancel, rx) = mpsc::channel();
        let epoch = id(&c["epoch"])?;
        let due = Instant::now() + DELAY;
        let ticket = Ticket {
            snapshot: q.fingerprint()?,
            key,
            generation: self.state.generation,
            context: store.session(key.0, key.1)?.context()?.generation,
            queue: q.queue_id,
            item: id(&row["itemId"])?,
            revision: row["revision"].as_u64().ok_or(Error::InvalidData)?,
            previous,
            epoch,
            step: c["stepId"].as_str().ok_or(Error::InvalidReference)?.into(),
            proof: proof(row),
            due,
            store: store.clone(),
            _cancel: cancel,
        };
        if !ticket.matches(self, q) || !matches!(c["reason"].as_str(), Some("advance" | "retry")) {
            return Err(Error::InvalidReference);
        }
        if self
            .flow_ticket
            .as_ref()
            .is_some_and(|old| old.epoch == epoch)
        {
            return Ok(());
        }
        #[cfg(test)]
        if self.cut == Some(super::tests::checkpoints::Cut::Arm) {
            return Err(Error::Io);
        }
        let weak = self.slot.clone();
        std::thread::Builder::new()
            .name("cc-step-delay".into())
            .spawn(move || {
                if let Err(mpsc::RecvTimeoutError::Timeout) =
                    rx.recv_timeout(due.saturating_duration_since(Instant::now()))
                    && let Some(slot) = weak.upgrade()
                {
                    let mut area = locked(&slot);
                    let _ = area.wake_flow(epoch, Instant::now());
                }
            })
            .map_err(|_| Error::Io)?;
        self.flow_ticket = Some(ticket);
        Ok(())
    }
    pub(super) fn wake_flow(&mut self, epoch: Uuid, now: Instant) -> Result<()> {
        let Some(t) = self.flow_ticket.as_ref() else {
            return Ok(());
        };
        if t.epoch != epoch || now < t.due {
            return Ok(());
        }
        let ticket = self.flow_ticket.take().ok_or(Error::StaleRevision)?;
        if self.flow_closing || self.process.is_none() || self.state.generation != ticket.generation
        {
            return Ok(());
        }
        if let Err(error) = self.try_wake(&ticket) {
            if self.pending_queue.is_some() || self.state.failure.is_some() {
                return Err(error);
            }
            let target = self
                .flow_recovery
                .take()
                .unwrap_or_else(|| Recovery::from_ticket(&ticket));
            self.recover_or_fail(&ticket.store, target)?;
        }
        Ok(())
    }
    fn try_wake(&mut self, ticket: &Ticket) -> Result<()> {
        let store = &ticket.store;
        let q = self.read_queue(store)?;
        if q.fingerprint()? != ticket.snapshot || !ticket.matches(self, &q) {
            return Err(Error::StaleRevision);
        }
        if !self.can_send_direct()
            || self.driver.is_some()
            || self.wait.is_some()
            || self.early_result.is_some()
            || self.process.as_ref().is_some_and(|p| p.changing_mode())
            || self.last_result != Some((ticket.previous, "succeeded"))
            || store
                .session(ticket.key.0, ticket.key.1)?
                .context()?
                .generation
                != ticket.context
        {
            return Err(Error::ProjectBusy);
        }
        self.dispatch(store, q, Dispatch::Delayed(&ticket.snapshot))
    }

    /// The caller already validated the explicit resume against the paused
    /// revision. A fresh nonce identifies a possibly published claim, not a
    /// timer: on error, recheck that claim once without retrying dispatch.
    pub(super) fn dispatch_resumed(
        &mut self,
        store: &Store,
        q: Queue,
        before: String,
    ) -> Result<()> {
        let epoch = Uuid::new_v4();
        let limits = (self.state.context_limit, self.state.compact_at);
        if let Err(error) = self.dispatch(store, q, Dispatch::Resumed(epoch, &before)) {
            (self.state.context_limit, self.state.compact_at) = limits;
            // A preflight pause has its own exact queue witness. It cannot
            // also be a failed claim. Preserve the original error either way.
            if self.pending_queue.is_none() && self.state.failure.is_none() {
                let target = self
                    .flow_recovery
                    .take()
                    .unwrap_or(Recovery::Resume(before));
                let _ = self.recover_or_fail(store, target);
            }
            return Err(error);
        }
        Ok(())
    }

    /// A completion and its fallback both failed. Unlike a not-yet-dispatched
    /// successor this owner may already have written to the child.
    pub(super) fn recover_execution(
        &mut self,
        store: &Store,
        owner: super::Execution,
        closing: Option<crate::storage::CloseIntent>,
    ) -> Result<bool> {
        if self.unconfirmed != Some(owner)
            || self.process.is_some()
            || self.current.is_some()
            || self.driver.is_some()
            || self.writing.is_some()
            || owner.generation != self.state.generation
            || self.key() != (owner.project_id, owner.chat_area)
            || self.stream.as_ref().is_none_or(|s| s.owner != owner)
        {
            return Err(Error::StaleRevision);
        }
        let old = self.queue.as_ref().ok_or(Error::InvalidReference)?;
        let claim = old.items.first().ok_or(Error::InvalidReference)?;
        let item = old.head.ok_or(Error::InvalidReference)?;
        let exec = json!(owner.execution_id);
        if claim["itemId"] != json!(item)
            || claim["executionId"] != exec
            || !claim["claimedRevision"].is_u64()
            || claim["claimedRevision"] != claim["revision"]
        {
            return Err(Error::InvalidReference);
        }
        let q = match closing {
            Some(intent) if self.flow_closing => {
                store.closing_queue(owner.project_id, owner.chat_area, intent)?
            }
            Some(_) => return Err(Error::StaleRevision),
            None => self.read_queue(store)?,
        };
        if q.queue_id != old.queue_id
            || q.version < self.state.queue_version
            || q.version < old.version
        {
            return Err(Error::StaleRevision);
        }
        let session = store.session(owner.project_id, owner.chat_area)?;
        session.confirm_queue(&q)?;
        let mut records = q
            .submissions
            .iter()
            .filter(|r| r["itemId"] == claim["itemId"]);
        let record = records.next().ok_or(Error::InvalidReference)?;
        if records.next().is_some()
            || record["submissionId"] != claim["submissionId"]
            || record["projectId"] != json!(owner.project_id)
            || record["chatArea"] != owner.chat_area.name()
            || record["queueId"] != json!(q.queue_id)
        {
            return Err(Error::InvalidReference);
        }
        if q.head != Some(item) || q.items.first().is_none_or(|i| i["executionId"] != exec) {
            let retired = record["attempts"].as_array().is_some_and(|a| {
                a.iter().any(|v| {
                    v["executionId"] == exec
                        && matches!(
                            v["status"].as_str(),
                            Some("succeeded" | "failed" | "cancelled" | "unknown")
                        )
                })
            });
            let settled = q.results.iter().any(|r| {
                r["itemId"] == claim["itemId"]
                    && r["executionId"] == exec
                    && matches!(
                        r["status"].as_str(),
                        Some("succeeded" | "failed" | "cancelled" | "unknown")
                    )
            });
            if !settled && !retired {
                return Err(Error::StaleRevision);
            }
            // This execution is already retired. The witness above covers the
            // final presentation and the entire ordered tail, not just the ID.
            // Never derive a new permit from an unrelated replacement head.
            if q.head.is_some() || q.version != super::queue::increment(self.state.queue_version)? {
                return Err(Error::StaleRevision);
            }
            if let Some(next) = q.items.first()
                && q.paused.is_none()
            {
                if !valid_successor(&q, next)
                    || (!settled && next["state"] != "waiting")
                    || next["projectId"] != record["projectId"]
                    || next["chatArea"] != record["chatArea"]
                    || next["queueId"] != record["queueId"]
                {
                    return Err(Error::StaleRevision);
                }
                if !settled {
                    if next["itemId"] != claim["itemId"]
                        || next["submissionId"] != claim["submissionId"]
                        || next["revision"].as_u64()
                            != claim["revision"].as_u64().and_then(|v| v.checked_add(1))
                        || !record["execution"].is_null()
                        || record["attempts"]
                            .as_array()
                            .and_then(|v| v.last())
                            .is_none_or(|last| {
                                last["executionId"] != exec || last["status"] != "succeeded"
                            })
                    {
                        return Err(Error::StaleRevision);
                    }
                    let c = &next["continuation"];
                    if next["taskFlow"] == true
                        && (!c.is_null() || claim["autoCompacting"] != true)
                        && (c["previous"] != exec
                            || c["stepId"] != json!(task_mcp::step_id(next)?)
                            || !matches!(c["reason"].as_str(), Some("advance" | "retry")))
                    {
                        return Err(Error::StaleRevision);
                    }
                }
                self.flow_recovery = Some(Recovery::from_queue(&q)?);
            }
            if closing.is_none() {
                // Retire the old execution before attempting a separate pause.
                // A failed pause retries only that hold, never the settlement.
                self.unconfirmed = None;
                self.last_result = None;
                self.state.queue_version = q.version;
                self.state.retired = Some(super::Retired {
                    owner,
                    queue_id: q.queue_id,
                    item_id: item,
                    version: q.version,
                });
            }
            // Keep the frozen predecessor version during a multi-area stop:
            // another area may fail and force a read-only check of this one again.
            return Ok(false);
        }
        let row = &q.items[0];
        if record["execution"] != json!(owner)
            || row["itemId"] != claim["itemId"]
            || row["submissionId"] != claim["submissionId"]
            || row["claimedRevision"] != claim["claimedRevision"]
            || row["projectId"] != record["projectId"]
            || row["chatArea"] != record["chatArea"]
            || row["queueId"] != record["queueId"]
        {
            return Err(Error::StaleRevision);
        }
        if row["state"] == "unknown" && q.paused.is_some() {
            if row["revision"].as_u64()
                != row["claimedRevision"]
                    .as_u64()
                    .and_then(|v| v.checked_add(1))
                || (q.version != self.state.queue_version
                    && q.version != super::queue::increment(self.state.queue_version)?)
            {
                return Err(Error::StaleRevision);
            }
            self.state.queue_version = q.version;
            return Ok(true);
        }
        if q.version != self.state.queue_version
            || row["revision"] != row["claimedRevision"]
            || !matches!(row["phase"].as_str(), Some("claimed" | "written"))
            || !matches!(row["state"].as_str(), Some("running" | "dispatching"))
            || q.results.iter().any(|r| r["executionId"] == exec)
        {
            return Err(Error::StaleRevision);
        }
        let saved = store.settle_head(
            owner.project_id,
            owner.chat_area,
            q.queue_id,
            owner.execution_id,
            "unknown",
            (
                crate::storage::conversations::Settlement::Live,
                None,
                None,
                true,
            ),
        )?;
        self.state.queue_version = saved.queue.version;
        Ok(true)
    }

    /// Keep the exact phase reached even when recovery itself encounters a
    /// second fault. Never reconstruct a publication from a later disk read.
    pub(super) fn restore_hold(&mut self, store: &Store, mut target: Recovery) -> Result<()> {
        let result = self.restore_phase(store, &mut target);
        if result.is_err() {
            self.flow_recovery = Some(target);
        }
        result
    }

    // Context changes are not part of the queue fingerprint. Check the original
    // slot before a flow action, deferred tick or recovery witness is consumed.
    pub(super) fn recovery_session<'s>(
        &self,
        store: &'s Store,
    ) -> Result<crate::storage::Session<'s>> {
        let session = store.session(self.state.project_id, self.state.chat_area)?;
        if session.context()?.generation != self.state.context_generation {
            return Err(Error::StaleRevision);
        }
        Ok(session)
    }

    fn restore_phase(&mut self, store: &Store, target: &mut Recovery) -> Result<()> {
        let mut q = self.read_queue(store)?;
        let session = self.recovery_session(store)?;
        let item = q.items.first().ok_or(Error::StaleRevision)?;
        if item["projectId"] != json!(self.state.project_id)
            || item["chatArea"] != self.state.chat_area.name()
            || item["queueId"] != json!(q.queue_id)
        {
            return Err(Error::StaleRevision);
        }
        match target {
            Recovery::Claim(claim) => return claim.recover(self, store, &session, &q),
            Recovery::Pause(after) => {
                if q.head.is_some() || q.paused.is_none() || q.fingerprint()? != *after {
                    return Err(Error::StaleRevision);
                }
                session.confirm_witness(&q)?;
                self.state.queue_version = q.version;
                return Ok(());
            }
            Recovery::Resume(before) => {
                // A rejected explicit resume leaves the original pause intact.
                if q.head.is_some() || q.paused.is_none() || q.fingerprint()? != *before {
                    return Err(Error::StaleRevision);
                }
                return session.confirm_queue(&q);
            }
            Recovery::Waiting { before, execution } => {
                if q.head.is_some()
                    || q.paused.is_some()
                    || q.fingerprint()? != *before
                    || !valid_successor(&q, item)
                {
                    return Err(Error::StaleRevision);
                }
                if execution.is_none() {
                    if item["taskFlow"] != true
                        || item["state"] != "waiting"
                        || id(&item["continuation"]["epoch"])?.is_nil()
                    {
                        return Err(Error::StaleRevision);
                    }
                    q.items[0]["failureReason"] = json!("autoContinue");
                }
            }
        }
        self.publish_pause(store, q, target, "manual")
    }

    fn publish_pause(
        &mut self,
        store: &Store,
        mut q: Queue,
        target: &mut Recovery,
        reason: &str,
    ) -> Result<()> {
        let Recovery::Waiting { before, .. } = target else {
            return Err(Error::StaleRevision);
        };
        q.paused = Some(reason.into());
        q.version = super::queue::increment(q.version)?;
        let published = std::cell::OnceCell::new();
        let saved = store
            .session(self.state.project_id, self.state.chat_area)?
            .save_change(
                &q,
                crate::storage::Publication::Guarded {
                    before,
                    published: &published,
                    defer: false,
                },
            );
        if let Some(after) = published.into_inner() {
            *target = Recovery::Pause(after);
        }
        let saved = saved?;
        self.state.queue_version = saved.version;
        self.invalidate_flow(&saved);
        Ok(())
    }
    fn recover_or_fail(&mut self, store: &Store, target: Recovery) -> Result<()> {
        if let Err(err) = self.restore_hold(store, target) {
            self.fail(super::Failure::Preparation);
            return Err(err);
        }
        Ok(())
    }
    pub(super) fn hold_unscheduled(&mut self, store: &Store, q: &Queue) {
        match Recovery::from_queue(q) {
            Ok(target) if self.flow_closing => self.flow_recovery = Some(target),
            Ok(target) => {
                let _ = self.recover_or_fail(store, target);
            }
            Err(_) => self.fail(super::Failure::Preparation),
        }
    }
    pub(super) fn pause_lost_ticket(&mut self, ticket: &Ticket) {
        // fail() already owns process teardown. Remember the verification
        // target if writing the normal restart pause is itself impossible.
        let mut target = Recovery::from_ticket(ticket);
        let result = self.read_queue(&ticket.store).and_then(|q| {
            if q.fingerprint()? != ticket.snapshot || !ticket.matches(self, &q) {
                return Err(Error::StaleRevision);
            }
            self.publish_pause(&ticket.store, q, &mut target, "restarted")
        });
        if result.is_err() {
            self.flow_recovery = Some(target);
        }
    }
    /// The gate has been durably released. A live FIFO tick and a revoked
    /// delay ticket are mutually exclusive; the latter can only become a hold.
    pub(super) fn cancel_flow_close(&mut self, store: &Store) {
        self.flow_closing = false;
        self.resume_credential_replies();
        let deferred = self.advance_on_cancel.take();
        if self.current.is_some()
            || self.unconfirmed.is_some()
            || self.pending_queue.is_some()
            || self.pending_review.is_some()
            || self.state.recovery_pending
        {
            return;
        }
        let Some(target) = deferred else {
            // Only the original checkpoint or revoked timer can require a hold.
            if self.state.failure.is_none()
                && let Some(hold) = self.flow_recovery.take()
            {
                let _ = self.recover_or_fail(store, hold);
            }
            return;
        };
        if self.flow_recovery.is_some() || self.flow_ticket.is_some() {
            return;
        }
        // fail() may already have run before cancellation. Transfer the
        // original preimage to retry without changing the exit diagnosis.
        if self.state.failure.is_some() || self.draining() {
            self.flow_recovery = Some(target);
            self.state.recovery_pending = true;
        } else if !self.can_send_direct() {
            let _ = self.recover_or_fail(store, target);
        } else if self.recovery_session(store).is_err() {
            self.flow_recovery = Some(target);
            self.fail(super::Failure::Preparation);
        } else {
            self.advance_successor(store, target);
        }
    }
    pub(super) fn ticket_snapshot(&mut self) -> Option<&mut String> {
        self.flow_ticket.as_mut().map(|ticket| &mut ticket.snapshot)
    }
    pub(super) fn invalidate_flow(&mut self, q: &Queue) {
        if let Some(mut ticket) = self.flow_ticket.take()
            && ticket.matches(self, q)
            && let Ok(snapshot) = q.fingerprint()
        {
            ticket.snapshot = snapshot;
            self.flow_ticket = Some(ticket);
        }
    }
}
impl Runtimes {
    pub fn overlay_flow_delay(
        &self,
        project: Uuid,
        area: crate::storage::Area,
        queue: &mut QueueView,
    ) {
        // Reapplying an overlay to a copied display must not keep an old clock.
        if let Some(info) = queue
            .items
            .first_mut()
            .and_then(|head| head.flow_status.as_mut())
            .and_then(Value::as_object_mut)
        {
            info.remove("remainingMs");
        }
        // Wait for a busy area without the registry, which everybody else needs meanwhile.
        let slot = locked(&self.registry)
            .observed_slot((project, area))
            .cloned();
        let Some(instance) = slot
            .as_ref()
            .and_then(|slot| slot.lock().ok())
            .filter(|area| !area.retiring)
        else {
            queue.activity = None;
            return;
        };
        if let Some(t) = &instance.flow_ticket
            && t.queue == queue.queue_id
            && queue.version == instance.state.queue_version
            && queue.paused.is_none()
            && let Some(head) = queue.items.first_mut()
            && head.item_id == t.item.to_string()
            && head.revision == t.revision
            && head.state == "waiting"
            && let Some(info) = head.flow_status.as_mut()
        {
            info["remainingMs"] =
                json!(t.due.saturating_duration_since(Instant::now()).as_millis() as u64);
        }
    }
}
