//! A private start can own an OS handle before it is visible in `slots`.
//! The desktop must not approve exit until every such owner has handed off or retired.
use super::{Quarantine, Registry, Reservation, Runtimes, StartPhase, locked, process::REAP_LIMIT};
use crate::storage::{Error, Result};
use std::{
    sync::{MutexGuard, TryLockError},
    thread,
    time::{Duration, Instant},
};

fn wait_for_owners(
    mut registry: MutexGuard<'_, Registry>,
    until: Instant,
) -> MutexGuard<'_, Registry> {
    let drained = registry.drained.clone();
    while registry.starting.values().any(Reservation::owns_handles) {
        let Some(left) = until.checked_duration_since(Instant::now()) else {
            break;
        };
        #[cfg(test)]
        if let Some(probe) = &registry.owner_wait {
            let owners = registry
                .starting
                .values()
                .filter(|p| p.owns_handles())
                .count();
            let _ = probe.send((owners, until));
        }
        let (next, timed) = drained
            .wait_timeout(registry, left)
            .unwrap_or_else(|error| {
                // Poison revokes authority, not ownership. The notification may
                // be spurious or cover just one of several independent owners.
                let (mut next, timed) = error.into_inner();
                next.quarantine();
                (next, timed)
            });
        registry = next;
        if timed.timed_out() {
            break;
        }
    }
    registry
}

impl Runtimes {
    /// Do not stop published turns before confirmation. Only invalidate unpublished
    /// starts. A timeout releases the temporary exit gate, not the old start's ban.
    pub(super) fn gate_exit(&self) -> Result<MutexGuard<'_, Registry>> {
        let mut registry = super::checked(&self.registry)?;
        if registry.closed
            || registry.exiting
            || !registry.closing.is_empty()
            || registry
                .starting
                .values()
                .any(|p| p.phase == StartPhase::Recover)
        {
            return Err(Error::ProjectBusy);
        }
        registry.exiting = true;
        for pending in registry.starting.values_mut().filter(|p| p.owns_handles()) {
            pending.phase = StartPhase::Draining;
            pending.idle.take();
        }
        let mut registry = wait_for_owners(registry, Instant::now() + REAP_LIMIT);
        if registry.closed || registry.starting.values().any(Reservation::owns_handles) {
            registry.exiting = false;
            return Err(Error::ProjectBusy);
        }
        Ok(registry)
    }

    /// Final shutdown is irreversible but retryable. One caller owns the detached
    /// handles; concurrent callers cannot mistake an empty public map for success.
    pub fn shutdown(&self) -> bool {
        self.manager.shutdown();
        self.browsers.shutdown();
        let until = Instant::now() + REAP_LIMIT;
        let mut registry = locked(&self.registry);
        registry.seal();
        if registry.reaping {
            return false;
        }
        registry.reaping = true;
        let mut slots = std::mem::take(&mut registry.retiring);
        slots.extend(registry.slots.drain().map(|(_, slot)| slot));
        let mut processes = std::mem::take(&mut registry.reap_retry);
        drop(registry);

        // A busy slot is kept for the next explicit attempt. Never hold a slot or
        // registry lock while waiting for the reader, writer or launch guard.
        loop {
            slots.retain(|slot| {
                let mut area = match slot.try_lock() {
                    Ok(area) => area,
                    Err(TryLockError::Poisoned(e)) => e.into_inner(),
                    Err(TryLockError::WouldBlock) => return true,
                };
                area.retiring = true;
                // A callback worker can outlive the pipe while waiting for the peer. Cancel it
                // explicitly; its durable receipt, if any, remains pending for local review.
                if let Some(stream) = &mut area.stream {
                    stream.http.fetches.clear();
                    stream.http.references.clear();
                }
                area.relay.take();
                if let Some(process) = area.take_process() {
                    processes.push((area.key(), process));
                }
                false
            });
            if slots.is_empty() || Instant::now() >= until {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        processes.retain_mut(|(_, child)| child.reap(until).is_err());
        let mut registry = wait_for_owners(locked(&self.registry), until);
        registry.retiring = slots;
        registry.reap_retry.extend(processes);
        registry.reaping = false;
        registry.starting.is_empty()
            && registry.retiring.is_empty()
            && registry.reap_retry.is_empty()
    }
}
