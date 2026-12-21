//! An unpublished start owns only its (project, area, generation) reservation.
use super::{
    Failure, Instance, Key, Process, Registry, Reservation, StartPhase, State, Status, locked,
    process::REAP_LIMIT,
};
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

type Slot = Arc<Mutex<Instance>>;

impl Registry {
    /// At most one disconnected owner per area. A new launch must not overtake
    /// it. Only check for completion here; never wait for a worker under the registry.
    pub(super) fn check_retired(&mut self, key: Key) -> Option<()> {
        if let Some(index) = self.reap_retry.iter().position(|(k, _)| *k == key) {
            self.reap_retry[index].1.reap(Instant::now()).ok()?;
            self.reap_retry.swap_remove(index);
        }
        Some(())
    }

    /// Pure preparation and failed-slot recovery cannot own a new child. Retain
    /// handle owners, including through poison, until their guards release them.
    pub(super) fn seal(&mut self) {
        self.closed = true;
        self.observations.take();
        // Discard dialog authority, not durable gates or process ownership. Only
        // a fully settled quit may still need to retry its final handle teardown.
        if !self.closing.is_empty() || self.exit_retry == Some(false) {
            self.exit_retry = None;
        }
        self.closing.clear();
        self.starting.retain(|_, p| {
            p.idle.take();
            p.owns_handles()
        });
    }
}

impl Reservation {
    pub(super) fn owns_handles(&self) -> bool {
        matches!(
            self.phase,
            StartPhase::Spawn | StartPhase::Retire | StartPhase::Draining
        )
    }

    /// Only for a fresh generation, never a substitute for unresolved recovery evidence.
    pub(super) fn failed(self, key: Key) -> Slot {
        let mut slot = Instance::new(key, self.generation);
        slot.state = self.state;
        slot.state.status = Status::Failed;
        slot.state.failure = Some(Failure::Preparation);
        Arc::new(Mutex::new(slot))
    }
}

pub(super) struct StartGuard<'a> {
    registry: &'a Mutex<Registry>,
    key: Key,
    generation: u64,
    // A failed retry must return the actual witness owner, not its public snapshot.
    previous: Option<Slot>,
    private: Option<Slot>,
    armed: bool,
}

impl<'a> StartGuard<'a> {
    pub(super) fn new(
        registry: &'a Mutex<Registry>,
        key: Key,
        generation: u64,
        previous: Option<Slot>,
    ) -> Self {
        Self {
            registry,
            key,
            generation,
            previous,
            private: None,
            armed: true,
        }
    }

    pub(super) fn previous(&self) -> Option<&Slot> {
        self.previous.as_ref()
    }

    fn owns(&self, registry: &Registry) -> bool {
        registry
            .starting
            .get(&self.key)
            .is_some_and(|p| p.generation == self.generation)
    }

    fn allowed(&self, registry: &Registry) -> bool {
        !registry.closed
            && !registry.exiting
            && !registry.closing.contains_key(&self.key.0)
            && !registry.slots.contains_key(&self.key)
            && self.owns(registry)
            && registry.starting[&self.key].phase != StartPhase::Draining
    }

    /// Register ownership before the first listener or OS handle can exist. No
    /// registry lock crosses a bind, spawn, attach, or wait for an OS resource.
    pub(super) fn begin_spawn(&self) -> Result<(), Failure> {
        let mut registry = locked(self.registry);
        if !self.allowed(&registry) {
            return Err(Failure::Preparation);
        }
        let pending = registry
            .starting
            .get_mut(&self.key)
            .filter(|p| p.phase == StartPhase::Prepare)
            .ok_or(Failure::Preparation)?;
        pending.phase = StartPhase::Spawn;
        Ok(())
    }

    pub(super) fn check_spawn(&self) -> Result<(), Failure> {
        let registry = locked(self.registry);
        (self.allowed(&registry) && registry.starting[&self.key].phase == StartPhase::Spawn)
            .then_some(())
            .ok_or(Failure::Preparation)
    }

    /// Before disk recovery the old generation may still own a disconnected
    /// reader. Keep the reservation visible to shutdown until it has joined.
    pub(super) fn finish_retirement(&self, child: Process) -> Option<()> {
        self.retire(child)?;
        let mut registry = locked(self.registry);
        if !self.allowed(&registry) {
            return None;
        }
        let pending = registry.starting.get_mut(&self.key)?;
        if pending.phase != StartPhase::Retire {
            return None;
        }
        pending.phase = StartPhase::Recover;
        registry.drained.notify_all();
        Some(())
    }

    /// Only successful recovery or a completed idle retirement can cross this boundary.
    pub(super) fn prepared(&mut self, state: &State) -> Option<()> {
        let mut registry = locked(self.registry);
        if !self.allowed(&registry) {
            return None;
        }
        let pending = registry
            .starting
            .get_mut(&self.key)
            .filter(|p| matches!(p.phase, StartPhase::Recover | StartPhase::Retire))?;
        pending.idle.take();
        pending.retiring_queue = None;
        pending.state = state.clone();
        pending.phase = StartPhase::Prepare;
        drop(registry);
        self.previous.take();
        Some(())
    }

    pub(super) fn stage(&mut self, instance: Instance) -> Slot {
        let slot = Arc::new(Mutex::new(instance));
        self.private = Some(slot.clone());
        slot
    }

    /// The caller holds only the private slot, keeping its handshake behind publication.
    pub(super) fn publish(&mut self) -> Option<()> {
        let mut registry = locked(self.registry);
        if !self.allowed(&registry) {
            return None;
        }
        registry.slots.insert(self.key, self.private.take()?);
        registry.starting.remove(&self.key);
        registry.drained.notify_all();
        self.armed = false;
        Some(())
    }
    pub(super) fn current(&self) -> bool {
        self.allowed(&locked(self.registry))
    }

    /// Do not forget a disconnected pipe whose workers have not yet finished.
    pub(super) fn retire(&self, mut process: Process) -> Option<()> {
        if process.reap(Instant::now() + REAP_LIMIT).is_err() {
            locked(self.registry).reap_retry.push((self.key, process));
            return None;
        }
        Some(())
    }

    /// A caller may return the old failure only if it actually restored that slot.
    /// Shutdown or a cancelled preparation can already have retired this generation.
    pub(super) fn rollback(&mut self) -> Option<()> {
        if !self.armed {
            return None;
        }
        self.armed = false;
        // A pipe worker may already own a strong reference. Disconnect the private
        // instance before releasing Spawn, but never reap under either lock.
        if let Some(slot) = self.private.take() {
            let (relay, child) = {
                let mut area = slot.lock().unwrap_or_else(|e| e.into_inner());
                area.retiring = true;
                (area.relay.take(), area.take_process())
            };
            drop(relay);
            if let Some(child) = child {
                let _ = self.retire(child);
            }
        }
        loop {
            let mut registry = locked(self.registry);
            if !self.owns(&registry) {
                return None;
            }
            if registry.closed || registry.slots.contains_key(&self.key) {
                registry.starting.remove(&self.key);
                registry.drained.notify_all();
                return None;
            }
            if let Some(old) = &self.previous {
                match old.try_lock() {
                    Ok(mut area) => area.retiring = false,
                    Err(std::sync::TryLockError::WouldBlock) => {
                        drop(registry);
                        drop(old.lock());
                        continue;
                    }
                    // Preserve the poisoned lock and its evidence. No fail(), write or restart.
                    Err(std::sync::TryLockError::Poisoned(_)) => {}
                }
            }
            let pending = registry.starting.remove(&self.key)?;
            let slot = self
                .previous
                .take()
                .unwrap_or_else(|| pending.failed(self.key));
            registry.slots.insert(self.key, slot);
            registry.drained.notify_all();
            return Some(());
        }
    }
}

impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        let _ = self.rollback();
    }
}
