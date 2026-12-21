//! Desktop quit arbitration. A dialog is a decision about this inventory only.
use super::{ClosePlan, Runtimes, checked, locked};
use crate::storage::{Error, Result, Store, recovery::Startup};
use std::sync::RwLock;

pub enum ExitPrompt<'a> {
    Stop(&'a [ClosePlan]),
    LocalCleanup,
}

impl Runtimes {
    /// A startup failure can leave no inventory to review. A hidden slot,
    /// unresolved gate or in-flight owner is not an empty startup.
    fn quit_unused(&self) -> Result<bool> {
        {
            let mut registry = checked(&self.registry)?;
            if registry.closed
                || registry.exiting
                || registry.reaping
                || !registry.closing.is_empty()
                || registry.exit_retry.is_some()
                || !registry.slots.is_empty()
                || !registry.starting.is_empty()
                || !registry.retiring.is_empty()
                || !registry.reap_retry.is_empty()
            {
                return Err(Error::ProjectBusy);
            }
            registry.seal();
        }
        self.shutdown().then_some(true).ok_or(Error::ProjectBusy)
    }

    /// Keep the native confirmation outside the recovery cache and all runtime locks.
    pub fn settle_exit(
        &self,
        owner: &Result<Store>,
        recovery: &RwLock<Result<Startup>>,
        confirm: impl FnOnce(ExitPrompt<'_>) -> bool,
    ) -> Result<bool> {
        // Only poison of this exact registry makes checked approval impossible.
        // Never infer consent from an empty projection, a slot error or a cold
        // start failure. No store/cache operation on the isolation path.
        if self.registry.is_poisoned() {
            // Quarantine before prompting, but never block a healthy exit
            // behind the registry before checking the recovery cache.
            drop(locked(&self.registry));
            if !confirm(ExitPrompt::LocalCleanup) {
                return Ok(false);
            }
            return self.shutdown().then_some(true).ok_or(Error::ProjectBusy);
        }
        let Ok(store) = owner.as_ref() else {
            return self.quit_unused();
        };
        let plans = {
            // Cold restore and disk changes may still hold the cache. An idle
            // handoff is already registered and can be revoked by gate_exit.
            let mut cache = recovery.try_write().map_err(|e| match e {
                std::sync::TryLockError::WouldBlock => Error::ProjectBusy,
                std::sync::TryLockError::Poisoned(_) => Error::Io,
            })?;
            let Ok(startup) = cache.as_mut() else {
                return self.quit_unused();
            };
            if let Some(done) = self.retry_exit(store, startup)? {
                return Ok(done);
            }
            self.begin_exit(store)?
        };
        let confirmed =
            plans.iter().all(|plan| plan.affected.is_empty()) || confirm(ExitPrompt::Stop(&plans));
        let mut cache = recovery.write().map_err(|_| Error::Io)?;
        let startup = cache.as_mut().map_err(|e| *e)?;
        self.resolve_exit(store, startup, &plans, confirmed)?;
        Ok(confirmed)
    }
}
