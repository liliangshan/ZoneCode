//! Two-phase retirement. Durable project flags block dispatch; queue pause reasons stay untouched on cancel.
use super::{Instance, Registry, Runtimes, locked};
use crate::storage::{
    Area, CloseDecision, CloseIntent, CloseKind, Error, Project, ProjectState, Result, Store,
    recovery::Startup,
};
use serde::Serialize;
use std::{
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// Display only the kind of pending work, never question text, tool arguments or credentials.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitKind {
    Running,
    Question,
    Permission,
    Unknown,
}

/// A confirmation cannot be reused for another generation or a later queue head.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Affected {
    pub area: Area,
    pub kind: WaitKind,
    #[serde(skip)]
    generation: u64,
    #[serde(skip)]
    execution: Uuid,
    #[serde(skip)]
    queue: Uuid,
}

/// Only the native copy authorizes an operation. Clients return an opaque token and a decision.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosePlan {
    pub project_id: Uuid,
    pub name: String,
    pub intent: CloseIntent,
    pub affected: Vec<Affected>,
    #[serde(skip)]
    stopping: bool,
    /// A final metadata write may fail after the child handles have already gone away.
    #[serde(skip)]
    settled: Option<Settlement>,
    /// Never expose the evidence or accept a replacement intent from IPC.
    #[serde(skip)]
    uncertain_begin: Option<Box<Project>>,
}

impl ClosePlan {
    fn confirm_begin(&mut self, store: &Store) -> Result<()> {
        if let Some(expected) = self.uncertain_begin.as_deref() {
            store.confirm_gate(expected)?;
            self.uncertain_begin = None;
        }
        Ok(())
    }
}

/// Unconfirmed work is saved for review, never recorded as a successful stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settlement {
    Complete,
    NeedsReview,
}

impl Instance {
    /// Capture the current execution only. A stale terminal frame cannot identify a new turn.
    fn affected(&self) -> Option<Affected> {
        let queue = self.queue.as_ref()?;
        let execution = self
            .current
            .or_else(|| self.unconfirmed.map(|o| o.execution_id))?;
        let kind = if self.process.is_none() {
            WaitKind::Unknown
        } else {
            self.wait.unwrap_or(WaitKind::Running)
        };
        Some(Affected {
            area: self.state.chat_area,
            kind,
            generation: self.state.generation,
            execution,
            queue: queue.queue_id,
        })
    }
}

impl Registry {
    /// An isolated area invalidates the whole project's dialog, not its peers.
    /// Keep the gate in place until shutdown; a read must never authorize a write.
    fn check_close(&self, id: Uuid) -> Result<()> {
        if self.closed {
            return Err(Error::ProjectBusy);
        }
        if [Area::Main, Area::Parallel].iter().any(|&area| {
            self.slots
                .get(&(id, area))
                .is_some_and(|slot| slot.is_poisoned())
        }) {
            return Err(Error::Io);
        }
        Ok(())
    }

    fn confirmation(&self, id: Uuid) -> Option<&ClosePlan> {
        let plan = self.closing.get(&id)?;
        (!self.exiting && !plan.stopping && self.check_close(id).is_ok()).then_some(plan)
    }

    /// A copied plan is not authority to interrupt or persist after the registry
    /// was sealed. Never pin the registry behind an area writer: None means
    /// retry this turn on the next poll, subject to the original deadline.
    fn stopping_area(
        &self,
        plan: &ClosePlan,
        turn: &Affected,
    ) -> Result<Option<std::sync::MutexGuard<'_, Instance>>> {
        let id = plan.project_id;
        self.check_close(id)?;
        if !self
            .closing
            .get(&id)
            .is_some_and(|p| p.intent == plan.intent && p.stopping)
        {
            return Err(Error::StaleRevision);
        }
        let key = (id, turn.area);
        let slot = self.slots.get(&key).ok_or(Error::StaleRevision)?;
        let area = match slot.try_lock() {
            Ok(area) => area,
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(Error::Io),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(None),
        };
        if area.retiring
            || area.state.generation != turn.generation
            || area.key() != key
            || area.queue.as_ref().is_none_or(|q| q.queue_id != turn.queue)
            || area
                .current
                .is_some_and(|execution| execution != turn.execution)
        {
            return Err(Error::StaleRevision);
        }
        Ok(Some(area))
    }

    /// Hold the registry while synchronizing both instance locks, including claims already in flight.
    fn begin(&mut self, store: &Store, id: Uuid, kind: CloseKind) -> Result<ClosePlan> {
        self.check_close(id)?;
        // Recovery may still own an unsettled witness. Spawning may already
        // own a child. Neither can be omitted from a close inventory.
        if self
            .starting
            .iter()
            .any(|(key, r)| key.0 == id && r.phase != super::StartPhase::Prepare)
        {
            return Err(Error::ProjectBusy);
        }
        let slots: Vec<_> = [Area::Main, Area::Parallel]
            .iter()
            .filter_map(|&area| self.slots.get(&(id, area)))
            .collect();
        let mut guards: Vec<_> = slots
            .iter()
            .map(|slot| super::checked(slot))
            .collect::<Result<_>>()?;
        if let Some(plan) = self.closing.get_mut(&id) {
            if plan.uncertain_begin.is_none() || plan.intent.kind != kind || plan.stopping {
                return Err(Error::ProjectBusy);
            }
            plan.confirm_begin(store)?;
            return Ok(plan.clone());
        }
        let intent = CloseIntent {
            kind,
            token: Uuid::new_v4(),
        };
        // Flush only a terminal frame still belonging to the durable head. Do not ask to stop
        // completed work, or turn a known success into an unknown on the next startup.
        for slot in &mut guards {
            if slot.pending_review.is_some()
                || slot.pending_queue.is_some()
                || matches!(
                    slot.flow_recovery,
                    Some(super::flow_delay::Recovery::Claim(_))
                )
            {
                // The user must reconcile the saved decision before freezing
                // another operation over the same unknown execution.
                return Err(Error::DurabilityUncertain);
            }
            if let Some(owner) = slot.unconfirmed {
                slot.recover_execution(store, owner, None)?;
            }
            if slot.state.failure.is_some()
                && let Some(target) = slot.flow_recovery.take()
            {
                slot.restore_hold(store, target)?;
            }
            // Pending queue/review writes were excluded above. Reconcile this
            // slot before a later flush, peer or project can abort inventory.
            // A successful recovery may still own an unknown head or a pause.
            if slot.state.recovery_pending {
                slot.state.recovery_pending =
                    slot.unconfirmed.is_some() || slot.flow_recovery.is_some();
            }
            if slot.unconfirmed.is_some() {
                continue;
            }
            if slot.current.is_none()
                && let (Some(queue), Some((execution, outcome))) = (&slot.queue, slot.last_result)
            {
                store.flush_finished(
                    id,
                    slot.state.chat_area,
                    queue.queue_id,
                    execution,
                    outcome,
                )?;
            }
        }
        let (row, uncertain) = store.gate(id, intent)?;
        for slot in &mut guards {
            slot.suspend_flow_for_close();
        }
        let affected = guards.iter().filter_map(|slot| slot.affected()).collect();
        let plan = ClosePlan {
            project_id: id,
            name: row.display_name.clone(),
            intent,
            affected,
            stopping: false,
            settled: None,
            uncertain_begin: uncertain.then(|| Box::new(row)),
        };
        self.closing.insert(id, plan.clone());
        drop(guards);
        // Cancel the unpublished launch, not a future retry. If the user
        // cancels closing, leave an explicit retry, never resurrect the start.
        for area in [Area::Main, Area::Parallel] {
            let key = (id, area);
            if let Some(pending) = self.starting.remove(&key) {
                self.slots.insert(key, pending.failed(key));
            }
        }
        if uncertain {
            Err(Error::DurabilityUncertain)
        } else {
            Ok(plan)
        }
    }

    /// Remove only the temporary barrier. In particular a manual pause must survive this path byte-for-byte.
    fn cancel(&mut self, store: &Store, id: Uuid, token: Uuid) -> Result<Project> {
        let plan = self
            .closing
            .get_mut(&id)
            .filter(|p| p.intent.token == token && !p.stopping)
            .ok_or(Error::StaleRevision)?;
        // Freeze both areas through gate release. Until it succeeds the plan is
        // still retryable with the same token. Afterwards faults belong to the
        // individual runtime, not to the already consumed close decision.
        let mut guards: Vec<_> = [Area::Main, Area::Parallel]
            .iter()
            .filter_map(|&area| self.slots.get(&(id, area)))
            .map(|slot| super::checked(slot))
            .collect::<Result<_>>()?;
        plan.confirm_begin(store)?;
        let row = store.release_gate(id, plan.intent, CloseDecision::Cancel)?;
        self.closing.remove(&id);
        for instance in &mut guards {
            instance.cancel_flow_close(store);
        }
        Ok(row)
    }

    /// The registry pins the exact slots during release. Never hold the area
    /// lock while waiting for its pipe workers. Both areas share one deadline.
    fn release(&mut self, startup: &mut Startup, id: Uuid) -> Result<()> {
        self.check_close(id)?;
        let until = Instant::now() + super::process::REAP_LIMIT;
        for area in [Area::Main, Area::Parallel] {
            let key = (id, area);
            // A failed switch may still own a disconnected pipe. For whole-app
            // exit the final shared shutdown budget covers these private owners.
            if !self.exiting {
                self.check_retired(key).ok_or(Error::ProjectBusy)?;
            }
            if let Some(slot) = self.slots.get(&key) {
                let (process, failed) = {
                    let mut area = super::checked(slot)?;
                    let failed = area.failed_process.is_some();
                    (area.take_process(), failed)
                };
                if let Some(mut process) = process
                    && let Err(error) = process.reap(until)
                {
                    // An expired reader is still owned, not a live pipe for review.
                    let mut area = locked(slot);
                    if failed {
                        area.failed_process = Some(process);
                    } else {
                        area.process = Some(process);
                    }
                    return Err(error.into());
                }
            }
            self.slots.remove(&key);
            startup.areas.remove(&key);
        }
        Ok(())
    }
}

impl Runtimes {
    /// Gate before taking the inventory. Exit is reserved for a native whole-app request.
    pub fn begin_close(&self, store: &Store, id: Uuid, kind: CloseKind) -> Result<ClosePlan> {
        let mut registry = super::checked(&self.registry)?;
        if registry.exiting || kind == CloseKind::Exit {
            return Err(Error::ProjectBusy);
        }
        registry.begin(store, id, kind)
    }

    /// Recover the original dialog, never an implicit confirmation on a read.
    pub fn pending_close(&self, id: Uuid, kind: CloseKind) -> Option<ClosePlan> {
        locked(&self.registry)
            .confirmation(id)
            .filter(|p| p.intent.kind == kind && p.uncertain_begin.is_some())
            .cloned()
    }

    /// A webview reload is not a process restart. Restore only the matching
    /// live, cancellable dialog; absence of a plan retains crash-review rules.
    pub fn live_confirmation(&self, id: Uuid, intent: CloseIntent) -> Option<ClosePlan> {
        locked(&self.registry)
            .confirmation(id)
            .filter(|p| p.intent == intent)
            .cloned()
    }

    /// Cancel a live confirmation without reloading either process, queue or draft.
    pub fn cancel_close(&self, store: &Store, id: Uuid, token: Uuid) -> Result<Project> {
        let mut registry = super::checked(&self.registry)?;
        if registry.exiting {
            return Err(Error::ProjectBusy);
        }
        registry.cancel(store, id, token)
    }

    /// Confirm only the original sidebar action. Exit decisions cannot be authorized by the webview.
    pub fn finish_close(
        &self,
        store: &Store,
        startup: &mut Startup,
        id: Uuid,
        token: Uuid,
    ) -> Result<Project> {
        self.finish(store, startup, id, token, false)
    }

    /// Do not sleep with either lock or let one busy area prevent checking its peer.
    fn poll_stopping(
        &self,
        plan: &ClosePlan,
        deadline: Instant,
        mut poll: impl FnMut(&Affected, &mut Instance) -> Result<bool>,
    ) -> Result<()> {
        let mut pending = plan.affected.iter().collect::<Vec<_>>();
        while !pending.is_empty() {
            let mut waiting = Vec::new();
            for turn in pending {
                let registry = super::checked(&self.registry)?;
                if let Some(mut area) = registry.stopping_area(plan, turn)? {
                    if poll(turn, &mut area)? {
                        continue;
                    }
                } else if Instant::now() >= deadline {
                    return Err(Error::ProjectBusy);
                }
                waiting.push(turn);
            }
            pending = waiting;
            if !pending.is_empty() {
                thread::sleep(Duration::from_millis(15));
            }
        }
        Ok(())
    }

    /// A true return means at least one head remains durably unknown. It is not a terminal receipt.
    /// Interrupt both original heads before waiting, so a slow area cannot block its peer's stop.
    fn settle_turns(&self, store: &Store, plan: &ClosePlan) -> Result<bool> {
        let deadline = Instant::now() + self.timeout.min(Duration::from_secs(6));
        self.poll_stopping(plan, deadline, |turn, area| {
            if area.current == Some(turn.execution) && area.process.is_some() && !area.draining() {
                area.interrupt_once().map_err(|_| Error::ProjectBusy)?;
            }
            Ok(true)
        })?;
        let mut incomplete = false;
        self.poll_stopping(plan, deadline, |turn, area| {
            if let Some(owner) = area.unconfirmed {
                if owner.execution_id != turn.execution || owner.generation != turn.generation {
                    return Err(Error::StaleRevision);
                }
                incomplete |= area.recover_execution(store, owner, Some(plan.intent))?;
                return Ok(true);
            }
            let outcome = if let Some((execution, result)) = area.last_result
                && execution == turn.execution
            {
                result
            } else if area.current != Some(turn.execution) {
                return Err(Error::StaleRevision);
            } else if area.process.is_none() || Instant::now() >= deadline {
                "unknown"
            } else {
                return Ok(false);
            };
            incomplete |= outcome == "unknown";
            store.settle_close(
                plan.project_id,
                turn.area,
                turn.queue,
                turn.execution,
                outcome,
            )?;
            Ok(true)
        })?;
        Ok(incomplete)
    }

    /// Resume a partially committed stop without addressing a later execution or relying on a reaped PID.
    fn finish(
        &self,
        store: &Store,
        startup: &mut Startup,
        id: Uuid,
        token: Uuid,
        exit: bool,
    ) -> Result<Project> {
        let plan = {
            let mut registry = super::checked(&self.registry)?;
            registry.check_close(id)?;
            if registry.exiting != exit {
                return Err(Error::ProjectBusy);
            }
            let plan = registry
                .closing
                .get_mut(&id)
                .filter(|p| {
                    p.intent.token == token
                        && store
                            .pending_release(id, token)
                            .is_none_or(|d| d == CloseDecision::Stop)
                        && (p.intent.kind == CloseKind::Exit) == exit
                })
                .ok_or(Error::StaleRevision)?;
            plan.stopping = true;
            plan.confirm_begin(store)?;
            plan.clone()
        };
        let settlement = match plan.settled {
            Some(saved) => saved,
            None if !self.settle_turns(store, &plan)? => Settlement::Complete,
            None if exit => Settlement::NeedsReview,
            None => return Err(Error::InvalidReference),
        };
        let mut registry = super::checked(&self.registry)?;
        registry
            .closing
            .get_mut(&id)
            .filter(|p| p.intent.token == token)
            .ok_or(Error::StaleRevision)?
            .settled = Some(settlement);
        registry.release(startup, id)?;
        self.manager.close_project(id);
        self.browsers.close_project(id);
        // A confirmed app quit may finish with a missing receipt, but this project must not
        // restart until the user has reviewed it. Leave the durable barrier intact.
        let row = match settlement {
            Settlement::Complete => store.release_gate(id, plan.intent, CloseDecision::Stop)?,
            Settlement::NeedsReview => store
                .list_projects()?
                .into_iter()
                .find(|row| row.project_id == id && row.closing == Some(plan.intent))
                .ok_or(Error::StaleRevision)?,
        };
        registry.closing.remove(&id);
        Ok(row)
    }

    /// Only a crashed operation or an explicitly stopped one can be reviewed. Keep unresolved heads
    /// paused, and reap this project's remaining processes before publishing the closed state.
    pub fn review_close(
        &self,
        store: &Store,
        startup: &mut Startup,
        id: Uuid,
        token: Uuid,
    ) -> Result<Project> {
        let plan = {
            let mut registry = super::checked(&self.registry)?;
            registry.check_close(id)?;
            if registry.exiting
                || store
                    .pending_release(id, token)
                    .is_some_and(|d| d != CloseDecision::Review)
            {
                return Err(Error::ProjectBusy);
            }
            if let Some(plan) = registry.closing.get_mut(&id) {
                if plan.intent.token != token || !plan.stopping {
                    return Err(Error::ProjectBusy);
                }
                plan.confirm_begin(store)?;
            } else if registry.slots.keys().any(|key| key.0 == id) {
                return Err(Error::ProjectBusy);
            }
            registry.closing.get(&id).cloned()
        };
        if let Some(plan) = plan
            && plan.settled.is_none()
        {
            self.settle_turns(store, &plan)?;
        }
        let mut registry = super::checked(&self.registry)?;
        if let Some(plan) = registry.closing.get_mut(&id) {
            plan.settled = Some(Settlement::NeedsReview);
        }
        registry.release(startup, id)?;
        self.manager.close_project(id);
        self.browsers.close_project(id);
        let row = store.review_gate(id, token)?;
        registry.closing.remove(&id);
        Ok(row)
    }

    /// Freeze all active projects as a group before asking about quitting. Never activate dormant projects.
    pub fn begin_exit(&self, store: &Store) -> Result<Vec<ClosePlan>> {
        let mut registry = self.gate_exit()?;
        let projects = store
            .list_projects()
            .inspect_err(|_| registry.exiting = false)?;
        let mut plans: Vec<ClosePlan> = Vec::new();
        for row in projects
            .into_iter()
            .filter(|p| p.state == ProjectState::Open && p.closing.is_none())
        {
            match registry.begin(store, row.project_id, CloseKind::Exit) {
                Ok(plan) => plans.push(plan),
                Err(error) => {
                    registry.exit_retry = Some(false);
                    // The failing project can itself have a visible intent.
                    // A later explicit quit may only finish unwinding it.
                    if registry.closing.contains_key(&row.project_id) {
                        return Err(error);
                    }
                    for plan in plans {
                        registry.cancel(store, plan.project_id, plan.intent.token)?;
                    }
                    registry.exit_retry = None;
                    registry.exiting = false;
                    return Err(error);
                }
            }
        }
        Ok(plans)
    }

    /// Only another explicit native quit may resume a failed batch. Never repeat a completed project,
    /// or turn a failed cancellation into consent to interrupt other areas.
    pub fn retry_exit(&self, store: &Store, startup: &mut Startup) -> Result<Option<bool>> {
        let (plans, stop) = {
            let registry = super::checked(&self.registry)?;
            let Some(stop) = registry.exit_retry else {
                return Ok(None);
            };
            (registry.closing.values().cloned().collect::<Vec<_>>(), stop)
        };
        self.resolve_exit(store, startup, &plans, stop)?;
        Ok(Some(stop))
    }

    /// Preserve every on-disk open flag across real exit. Cancellation never stops any child.
    pub fn resolve_exit(
        &self,
        store: &Store,
        startup: &mut Startup,
        plans: &[ClosePlan],
        stop: bool,
    ) -> Result<()> {
        {
            let mut registry = super::checked(&self.registry)?;
            if !registry.exiting
                || (registry.closed && registry.exit_retry != Some(true))
                || registry.exit_retry.is_some_and(|previous| previous != stop)
                || registry.closing.len() != plans.len()
                || plans
                    .iter()
                    .map(|plan| plan.project_id)
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    != plans.len()
                || plans.iter().any(|p| {
                    p.intent.kind != CloseKind::Exit
                        || registry
                            .closing
                            .get(&p.project_id)
                            .is_none_or(|v| v.intent != p.intent)
                })
            {
                return Err(Error::StaleRevision);
            }
            registry.exit_retry = Some(stop);
        }
        for plan in plans {
            if stop {
                self.finish(store, startup, plan.project_id, plan.intent.token, true)?;
            } else {
                super::checked(&self.registry)?.cancel(
                    store,
                    plan.project_id,
                    plan.intent.token,
                )?;
            }
        }
        // Keep the confirmed decision even after the last project has settled.
        // A later quit retries only handle teardown, never the completed turns.
        if stop && !self.shutdown() {
            return Err(Error::ProjectBusy);
        }
        let mut registry = super::checked(&self.registry)?;
        registry.exit_retry = None;
        if !stop {
            registry.exiting = false;
        }
        Ok(())
    }
}
