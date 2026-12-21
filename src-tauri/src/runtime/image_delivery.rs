//! Deliver only fresh worker results. A busy or switched conversation can wait;
//! a claim, write failure, context reset or restart can never trigger a resend.
use super::{
    Instance, Key, Registry, Runtimes, StartPhase, Status, locked,
    queue::{Dispatch, increment},
};
use crate::{
    providers::images::{Completion, ImageResult, Scope},
    storage::{Error, Event, Result, Store},
};
use serde_json::json;
use std::sync::{Arc, Mutex, TryLockError};
use uuid::Uuid;

impl Registry {
    /// None is a launch that can still publish, not a missing destination.
    /// A timed-out exit leaves Draining owners behind even after exiting clears.
    fn image_slot(&self, key: Key) -> Result<Option<&Arc<Mutex<Instance>>>> {
        if self.closed || self.exiting || self.closing.contains_key(&key.0) {
            return Err(Error::ProjectBusy);
        }
        if let Some(slot) = self.slots.get(&key) {
            return Ok(Some(slot));
        }
        match self.starting.get(&key) {
            Some(start) if start.phase != StartPhase::Draining => Ok(None),
            Some(_) => Err(Error::ProjectBusy),
            None => Err(Error::UnknownProject),
        }
    }
}

impl Runtimes {
    /// Ok(false) means no claim has been attempted: the dispatcher may wait for
    /// this exact destination. Every other outcome consumes the live event.
    pub fn deliver_image(&self, store: &Store, completion: &Completion) -> Result<bool> {
        let scope = completion.result.scope;
        let key = (scope.project_id, scope.chat_area);
        let Some(slot) = locked(&self.registry).image_slot(key)?.cloned() else {
            return Ok(false);
        };
        #[cfg(test)]
        super::tests::reservations::step(super::tests::reservations::Step::ImageCopied);
        let mut area = super::checked(&slot)?;
        if area.retiring {
            // A switch won after we copied the slot. Never invert the lock order
            // or dispatch on the replacement without a fresh poll of its scope.
            drop(area);
            #[cfg(test)]
            super::tests::reservations::step(super::tests::reservations::Step::ImageRetired);
            // Recovery can restore the very same Arc. Pin the current mapping
            // for one nonblocking classification, never for I/O or dispatch.
            let registry = locked(&self.registry);
            let Some(current) = registry.image_slot(key)? else {
                return Ok(false);
            };
            let current = match current.try_lock() {
                Ok(current) => current,
                Err(TryLockError::WouldBlock) => return Ok(false),
                Err(TryLockError::Poisoned(_)) => return Err(Error::Io),
            };
            current.image_ready(scope)?;
            return Ok(false);
        }
        if !area.image_ready(scope)? {
            return Ok(false);
        }
        let q = area.read_queue(store)?;
        area.dispatch_image(store, q, completion)
    }
}

/// Keep only a live event for which no claim was attempted. Run the failure
/// callback after delivery has released its locks, never on a later poll.
pub fn keep_image(result: Result<bool>, on_failure: impl FnOnce()) -> bool {
    match result {
        Ok(delivered) => !delivered,
        Err(_) => {
            on_failure();
            false
        }
    }
}

impl Instance {
    /// A different *known* conversation can be switched back. A failed
    /// preparation without an identity cannot be a waiting destination.
    fn image_ready(&self, scope: Scope) -> Result<bool> {
        if self.retiring || self.flow_closing {
            return Err(Error::ProjectBusy);
        }
        let conversation = self.state.conversation_id.ok_or(Error::ProjectBusy)?;
        if conversation != scope.queue_id {
            return Ok(false);
        }
        if self.state.context_generation != scope.context_generation {
            return Err(Error::StaleRevision);
        }
        if matches!(self.state.status, Status::Starting | Status::Running) {
            return Ok(false);
        }
        if !self.can_send_direct() || self.driver.is_some() {
            return Err(Error::ProjectBusy);
        }
        Ok(true)
    }

    /// Use the slot's original snapshot, not a fresh read after a concurrent change.
    pub(super) fn dispatch_image(
        &mut self,
        store: &Store,
        mut q: crate::storage::Queue,
        completion: &Completion,
    ) -> Result<bool> {
        let key = self.key();
        let (scope, id) = completion.identity();
        if key != (scope.project_id, scope.chat_area)
            || q.queue_id != scope.queue_id
            || self.state.context_generation != scope.context_generation
            || store.session(key.0, key.1)?.context()?.generation != scope.context_generation
        {
            return Err(Error::StaleRevision);
        }
        if q.submissions
            .iter()
            .any(|row| row["imageTaskId"] == id.to_string())
        {
            return Ok(true);
        }
        if q.head.is_some() || !q.items.is_empty() || q.paused.is_some() {
            return Ok(false);
        }
        // The index and item are published together with the claim, not as a waiting row.
        let before = q.fingerprint()?;
        // Use a separate namespace from composer-supplied submission IDs.
        let item = Uuid::new_v4();
        let submission = Uuid::new_v4();
        q.submissions.push(json!({
            "projectId":key.0,"chatArea":key.1,"queueId":q.queue_id,"generation":self.state.generation,
            "submissionId":submission,"itemId":item,"imageTaskId":id,"draftRevision":0,
            "version":increment(q.version)?,"kind":"saved"
        }));
        q.items.push(json!({
            "projectId":key.0,"chatArea":key.1,"queueId":q.queue_id,"itemId":item,
            "submissionId":submission,"imageTaskId":id,"revision":1,"sequence":q.submissions.len(),
            "text":completion.prompt,"imageSummary":completion.result.summary(),"state":"waiting","attachments":[]
        }));
        self.dispatch(store, q, Dispatch::Image(&completion.result, &before))?;
        Ok(true)
    }

    /// Persist the bubble under the same area lock, after the once-only receipt
    /// and before CLI admission. Normal terminal settlement saves just the reply.
    pub(super) fn record_image(&self, store: &Store, result: &ImageResult) -> Result<()> {
        let key = self.key();
        let session = store.session(key.0, key.1)?;
        let message_id = result.message_id();
        let mut last = 0;
        let mut duplicate = false;
        session.visit_events(|event| {
            last = last.max(event.sequence);
            duplicate |= event.message_id == message_id;
        })?;
        if duplicate {
            return Err(Error::StaleRevision);
        }
        session.append(&[Event {
            sequence: increment(last)?,
            message_id,
            segment_id: None,
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::Io)?
                .as_millis() as u64,
            role: "user".into(),
            text: result.summary(),
            result_id: None,
            usage: None,
            request_trace: None,
            image_result: Some(result.clone()),
            attachments: vec![],
        }])
    }
}
