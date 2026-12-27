//! Change only one area. No queue item or transcript is ever submitted by a switch.
use super::{Instance, QueueTarget, Runtimes, State, Status, locked, queue::increment};
use crate::storage::{Error, Result, Store, conversations::external::Import, recovery::Startup};
use std::sync::RwLock;
use uuid::Uuid;

/// Native command intent, never a client-supplied process handle or startup snapshot.
#[derive(Clone, Copy)]
pub enum AreaChange {
    Conversation(Option<Uuid>),
    Reset(u64),
}

impl Runtimes {
    /// The desktop commands and exit arbitration share this exact recovery cache.
    /// None denotes an unavailable cache, distinct from an operation error.
    pub fn change_area(
        &self,
        store: &Store,
        recovery: &RwLock<Result<Startup>>,
        target: QueueTarget,
        change: AreaChange,
    ) -> Option<Result<State>> {
        let wanted = match change {
            AreaChange::Reset(version) => {
                return self
                    .reset_area(store, recovery, target, version)
                    .map(|result| result.map_err(super::ResetError::storage));
            }
            AreaChange::Conversation(wanted) => wanted,
        };
        let reserved = {
            let mut cache = recovery.write().ok()?;
            self.reserve_conversation(store, cache.as_mut().ok()?, target, wanted, None)
        };
        Some(reserved.and_then(|job| {
            self.finish_replacement(store, job, Some(recovery))?
                .ok_or(Error::ProjectBusy)
        }))
    }

    /// Import and switch under the same generation/idle checks as an ordinary conversation.
    pub fn restore_conversation(
        &self,
        store: &Store,
        recovery: &RwLock<Result<Startup>>,
        target: QueueTarget,
        import: &Import,
    ) -> Option<Result<State>> {
        let reserved = {
            let mut cache = recovery.write().ok()?;
            self.reserve_conversation(store, cache.as_mut().ok()?, target, None, Some(import))
        };
        Some(reserved.and_then(|job| {
            self.finish_replacement(store, job, Some(recovery))?
                .ok_or(Error::ProjectBusy)
        }))
    }

    pub fn change_conversation(
        &self,
        store: &Store,
        startup: &mut Startup,
        target: QueueTarget,
        wanted: Option<Uuid>,
    ) -> Result<State> {
        let job = self.reserve_conversation(store, startup, target, wanted, None)?;
        self.finish_replacement(store, job, None)?
            .ok_or(Error::ProjectBusy)
    }

    /// Keep the original generation and conversation bound through the metadata write.
    pub fn rename_conversation(
        &self,
        store: &Store,
        target: QueueTarget,
        title: &str,
    ) -> Result<String> {
        self.with_queue(store, target, |_, queue| {
            store.save_conversation_title(
                target.project_id,
                target.chat_area,
                queue.queue_id,
                title,
            )
        })
    }

    fn reserve_conversation(
        &self,
        store: &Store,
        startup: &mut Startup,
        target: QueueTarget,
        wanted: Option<Uuid>,
        import: Option<&Import>,
    ) -> Result<super::Replacement<'_>> {
        let key = (target.project_id, target.chat_area);
        let mut registry = locked(&self.registry);
        if registry.closed || registry.exiting || registry.closing.contains_key(&key.0) {
            return Err(Error::ProjectBusy);
        }
        registry.check_retired(key).ok_or(Error::ProjectBusy)?;
        let slot = registry
            .slots
            .get(&key)
            .cloned()
            .ok_or(Error::UnknownProject)?;
        let mut old = super::checked(&slot)?;
        let area = startup
            .areas
            .get_mut(&key)
            .ok_or(Error::UnknownProject)?
            .as_mut()
            .map_err(|e| *e)?;
        if old.state.generation != target.generation
            || area.queue_id != target.queue_id
            || old.state.conversation_id != Some(target.queue_id)
        {
            return Err(Error::StaleRevision);
        }
        if matches!(old.state.status, Status::Starting | Status::Running)
            || (import.is_some() && old.state.outcome == Some(super::TurnOutcome::Unknown))
            || old.draining()
            || old.state.recovery_pending
            || old.current.is_some()
            || old.interrupt.is_some()
            || old.driver.is_some()
            || old.writing.is_some()
            // What a phone was allowed to do ends with this generation. Its registration holds up the switch only while the
            // receipt of a result may still arrive. Without it, the storage writer has to prove a confirmed outbox.
            || old.shared_lease.as_ref().is_some_and(|lease| {
                lease.account.strong_count() != 0 && lease.connection.strong_count() != 0
            }) && !store
                .session(target.project_id, target.chat_area)?
                .report_snapshot()?
                .pending_reports
                .is_empty()
        {
            return Err(Error::ProjectBusy);
        }
        // The index can already point elsewhere while the previous child is
        // still flushing this profile. Revocation alone does not release it.
        if let Some(id) = wanted {
            if registry.starting.iter().any(|(key, pending)| {
                key.0 == target.project_id && pending.retiring_queue == Some(id)
            }) {
                return Err(Error::InUse);
            }
            let retiring = registry
                .reap_retry
                .iter()
                .find(|(key, child)| key.0 == target.project_id && child.queue_id == id)
                .map(|(key, _)| *key);
            if let Some(owner) = retiring {
                registry.check_retired(owner).ok_or(Error::InUse)?;
            }
        }
        let generation = increment(registry.next)?;
        let (selected, uncertain) = store.select_conversation(area, wanted, import)?;
        // A late directory-sync error may already have changed ownership. Retire
        // all old handles in that case too, and require a fresh read, never replay.
        old.state.generation = 0;
        old.state.execution_ready = false;
        old.state.status = Status::Failed;
        old.retiring = true;
        let child = old.take_process();
        old.relay.take();
        drop(old);
        let fresh = Instance::new(key, generation);
        let publication = if uncertain {
            Err(Error::DurabilityUncertain)
        } else {
            Ok(())
        };
        startup.areas.insert(key, publication.map(|_| selected));
        let prepared = startup.areas[&key].as_ref().ok();
        Ok(self.reserve_replacement(store, registry, fresh, prepared, child, publication))
    }
}
