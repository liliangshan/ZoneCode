//! One bound process per (project, area). No user messages, reports or drafts are sent at startup.
pub(crate) mod attachments;
pub use attachments::FileInput;
mod context;
mod conversations;
pub use context::{ResetError, history_markdown, save_markdown};
pub(crate) use context::{filtered_text, safe_text};
pub use conversations::AreaChange;
mod closing;
mod credentials;
pub use closing::{ClosePlan, WaitKind};
pub use credentials::{FillDecision, FillRequest};
pub mod environment;
mod exit;
mod external_mcp;
pub use exit::ExitPrompt;
mod http_mcp;
mod image_delivery;
pub use image_delivery::keep_image;
mod image_mcp;
pub(crate) mod launch;
pub(crate) use launch::group_memory;

/// The complete image decodes within fixed limits, and its type matches the name.
pub(crate) fn check_image(name: &str, bytes: &[u8], limit: usize) -> std::result::Result<(), ()> {
    attachments::check_limited(name, bytes, limit).map_err(|_| ())
}
pub(crate) mod presentation;
mod process;
mod queue;
mod relay;
mod reservation;
mod shutdown;
use reservation::StartGuard;
pub(crate) mod shared;
mod stream;
mod todos;
pub use todos::Snapshot as NativeTodos;
pub(crate) mod timing;
mod transcript;
mod wakeups;
pub use timing::Activity;
mod flow_delay;
mod submission;
pub(crate) mod task_mcp;
pub(crate) mod workflow;
pub(crate) use process::Outline;
pub use queue::{FollowUpLanguage, QueueAction, QueueTarget};
pub use stream::{
    ControlDecision, ControlReceipt, Execution, Output, Packet, QuestionReply, Resolution,
    TurnOutcome,
};
pub use submission::{ReceiptKind, SubmissionReceipt, SubmissionStatus, TextSubmission};
mod projects;
#[cfg(test)]
mod tests;

use crate::storage::{
    Area, Queue, Store,
    recovery::{PreparedArea, RuntimeInputs, Startup},
};
use launch::Launch;
use process::Process;
use serde::Serialize;
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use uuid::Uuid;

type Key = (Uuid, Area);
type Launcher = fn(&Launch<'_>) -> Result<Command, Failure>;

/// A process is idle only after its own initialization acknowledgement, never just after spawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Starting,
    Idle,
    Running,
    Failed,
    Missing,
}

/// Only fixed categories cross IPC. In particular, stderr and control response bodies are not diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Failure {
    Missing,
    Preparation,
    Spawn,
    Handshake,
    Timeout,
    Directory,
    Exited,
    Protocol,
}

/// Desktop-only identity of an unconfirmed terminal verified on retry. Not
/// an execution, a result, a review decision or a permit to resume anything.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Retired {
    #[serde(flatten)]
    owner: Execution,
    queue_id: Uuid,
    item_id: Uuid,
    version: u64,
}

/// Public projection of one generation. PID is absent once its child has been reaped.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub generation: u64,
    pub pid: Option<u32>,
    pub cwd: Option<PathBuf>,
    pub status: Status,
    pub failure: Option<Failure>,
    /// The view can subscribe by this identity, never by PID or focus alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution: Option<Execution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TurnOutcome>,
    /// Set only for a checked, isolated CLI with a private transport. Never enable send for an archive or fixture.
    pub execution_ready: bool,
    /// The last execution cannot be reviewed until a read-only runtime retry
    /// has reconciled its original claim. Never a dispatch or approval flag.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recovery_pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) retired: Option<Retired>,
    /// Monotonic invalidation token only; the authoritative items never travel in the process poll.
    pub queue_version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<Activity>,
    /// Local conversation key, never the private CLI resume token.
    pub conversation_id: Option<Uuid>,
    pub context_generation: u64,
    /// The CLI remains running; this presentation hint exposes neither arguments nor response rights.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<WaitKind>,
    /// The saved conversation could not be read, so the CLI started without it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub context_lost: bool,
    /// Last message usage in this CLI context, never a sum of successive model calls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// A local trigger, not a claim about the upstream provider's maximum window.
    pub compact_at: u64,
    pub context_limit: u32,
}

/// Each generation has a distinct lock, queue, parser, current turn and stdin owner.
/// Replacing a slot never redirects an old reader to its successor's state.
struct Instance {
    state: State,
    slot: std::sync::Weak<Mutex<Instance>>,
    flow_ticket: Option<flow_delay::Ticket>,
    flow_recovery: Option<flow_delay::Recovery>,
    unconfirmed: Option<Execution>,
    pending_review: Option<queue::ReviewCommit>,
    /// The slot is no longer in the registry. A waiter that cloned it just
    /// before retry must not mutate the old generation after reconciliation.
    retiring: bool,
    pending_queue: Option<(Uuid, u64)>,
    flow_closing: bool,
    activity: Option<crate::storage::activity::Journal>,
    process: Option<Process>,
    /// Disconnected, never a live writer or evidence of a successful reap.
    failed_process: Option<Process>,
    queue: Option<Queue>,
    /// Transient directory proof only. A persisted task cannot grant itself execution rights.
    shared_lease: Option<shared::Lease>,
    /// Present only while a FIFO claim is in flight. Enables settlement without a mounted webview.
    driver: Option<Store>,
    /// Only the input worker can acknowledge the flushed frame. A fast result must not outrun that checkpoint.
    writing: Option<tokio::sync::watch::Sender<bool>>,
    early_result: Option<serde_json::Value>,
    #[cfg(test)]
    flushed: [usize; 3], // user, control_request, control_response; never store frame bodies
    #[cfg(test)]
    sdk_lists_flushed: [bool; 2], // image/task startup discovery can finish after the init ACK
    /// Monotonic detection time, never a deadline on a live turn.
    exit_seen: Option<std::time::Instant>,
    #[cfg(all(test, target_os = "macos"))]
    read_gate: Option<(&'static str, std::sync::mpsc::Receiver<()>)>,
    #[cfg(test)]
    before_user_write: Option<(
        tokio::sync::oneshot::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    )>,
    #[cfg(test)]
    write_gate: Option<std::sync::mpsc::Receiver<()>>,
    #[cfg(test)]
    cut: Option<tests::checkpoints::Cut>,
    /// Only an actual completion during a close prompt can leave a deferred tick.
    advance_on_cancel: Option<flow_delay::Recovery>,
    current: Option<Uuid>,
    /// Frozen only after the matching queue head is validated. Never shared with another generation.
    stream: Option<stream::Stream>,
    relay: Option<relay::Relay>,
    continuation: Option<Vec<String>>,
    agents: relay::Agents,
    image_binding: Option<crate::providers::images::Binding>,
    /// Present only when this CLI was started with the third-party tool server.
    external: Option<external_mcp::External>,
    browsers: Arc<crate::browser_tool::Browsers>,
    request: Option<Arc<crate::providers::BoundRequest>>,
    last_result: Option<(Uuid, &'static str)>,
    wait: Option<WaitKind>,
    interrupt: Option<(Uuid, bool)>,
}

impl Instance {
    /// Allocate the identity before preflight, including for failed attempts and missing installations.
    fn new(key: Key, generation: u64) -> Self {
        Self {
            state: State {
                project_id: key.0,
                chat_area: key.1,
                generation,
                pid: None,
                cwd: None,
                status: Status::Starting,
                failure: None,
                execution: None,
                outcome: None,
                execution_ready: false,
                recovery_pending: false,
                retired: None,
                queue_version: 0,
                activity: None,
                conversation_id: None,
                context_generation: 0,
                waiting_for: None,
                context_tokens: None,
                context_limit: crate::storage::ModelSettings::default().context_length,
                context_lost: false,
                compact_at: crate::storage::ModelSettings::default().compact_at(),
            },
            slot: std::sync::Weak::new(),
            flow_ticket: None,
            flow_recovery: None,
            unconfirmed: None,
            pending_review: None,
            retiring: false,
            pending_queue: None,
            flow_closing: false,
            activity: None,
            process: None,
            failed_process: None,
            queue: None,
            shared_lease: None,
            driver: None,
            writing: None,
            early_result: None,
            #[cfg(test)]
            flushed: [0; 3],
            #[cfg(test)]
            sdk_lists_flushed: [false; 2],
            exit_seen: None,
            #[cfg(all(test, target_os = "macos"))]
            read_gate: None,
            #[cfg(test)]
            before_user_write: None,
            #[cfg(test)]
            write_gate: None,
            #[cfg(test)]
            cut: None,
            advance_on_cancel: None,
            current: None,
            stream: None,
            relay: None,
            continuation: None,
            agents: Default::default(),
            image_binding: None,
            external: None,
            browsers: Default::default(),
            request: None,
            last_result: None,
            wait: None,
            interrupt: None,
        }
    }

    // Called only for a failed, detached slot. No registry lock during disk
    // reconciliation, and no new generation if any proof remains unresolved.
    fn reconcile_retry(&mut self, store: &Store) -> crate::storage::Result<()> {
        if self.pending_queue.is_some() {
            self.recover_pending_queue(store)?;
        }
        if let Some(decision) = self.pending_review {
            self.recover_review(store, decision)?;
        }
        if self.current.is_some() {
            return Err(crate::storage::Error::ProjectBusy);
        }
        if let Some(owner) = self.unconfirmed {
            self.recover_execution(store, owner, None)?;
        }
        if let Some(hold) = self.flow_recovery.take() {
            self.restore_hold(store, hold)?;
        }
        Ok(())
    }

    /// Share only the diagnostic journal, not the project lease or any free-form CLI output.
    fn log_cli(&self, kind: crate::storage::activity::Kind) {
        if let Some(activity) = &self.activity {
            activity.record(self.state.project_id, self.state.chat_area, None, kind);
        }
    }

    fn draining(&self) -> bool {
        self.exit_seen.is_some() && self.process.is_some()
    }

    /// Live authority and failed teardown ownership are mutually exclusive.
    fn take_process(&mut self) -> Option<Process> {
        self.process.take().or_else(|| self.failed_process.take())
    }

    fn disconnect_process(&mut self) {
        if let Some(mut process) = self.process.take() {
            process.abort();
            self.failed_process = Some(process);
        }
    }

    /// Revoke before enabling retry. A pipe callback must not join itself.
    fn fail(&mut self, why: Failure) {
        if let Some(ticket) = self.flow_ticket.take() {
            self.pause_lost_ticket(&ticket);
        }
        self.log_cli(crate::storage::activity::Kind::CliError);
        if self.current.is_some() {
            self.state.outcome = Some(TurnOutcome::Unknown);
        }
        self.state.execution_ready = false;
        self.writing.take();
        self.early_result.take();
        // Scheduling an already published checkpoint can fail too. That is a
        // process fault, not another settlement of the retired stream.
        if self.current.is_some() || self.driver.is_some() {
            self.settle_driver(TurnOutcome::Unknown);
        }
        self.relay.take();
        self.disconnect_process();
        if self.unconfirmed.is_some() {
            self.current = None;
        }
        if self.unconfirmed.is_some() || self.flow_recovery.is_some() {
            self.state.recovery_pending = true;
        }
        self.request = None;
        self.agents = Default::default();
        self.state.pid = None;
        self.state.failure = Some(why);
        self.state.status = if why == Failure::Missing {
            Status::Missing
        } else {
            Status::Failed
        };
    }

    /// Reject any frame from an obsolete generation, including delayed EOF and partial-line errors.
    fn receive(&mut self, generation: u64, frame: Result<serde_json::Value, Failure>) {
        if self.state.generation != generation || self.process.is_none() {
            return;
        }
        // A queued reader may acquire the lock ahead of the expiring watcher.
        // It must still respect the same absolute cutoff, including parked results.
        if self
            .exit_seen
            .is_some_and(|seen| seen.elapsed() >= process::EXIT_DRAIN)
        {
            self.fail(Failure::Exited);
        } else if let Err(reason) = frame.and_then(|event| self.apply(&event)) {
            self.fail(reason);
        }
    }
}

/// Only a clean lock may authorize persistence. Reclaiming a guard for cleanup
/// must not run fail(), which can settle a turn and publish another snapshot.
fn checked<T>(mutex: &Mutex<T>) -> crate::storage::Result<MutexGuard<'_, T>> {
    mutex.lock().map_err(|_| crate::storage::Error::Io)
}

trait Quarantine {
    fn quarantine(&mut self);
}
impl Quarantine for Instance {
    fn quarantine(&mut self) {
        self.retiring = true;
        self.state.execution_ready = false;
        self.state.status = Status::Failed;
        self.state.failure = Some(Failure::Preparation);
        self.state.pid = None;
        self.flow_ticket.take();
        self.relay.take();
        self.disconnect_process();
        self.request.take();
        self.stream.take();
        self.driver.take();
        self.writing.take();
    }
}
impl Quarantine for Registry {
    fn quarantine(&mut self) {
        self.seal();
        self.exit_retry = None;
    }
}
/// Observers and worker teardown still need the original handle after panic.
/// The poison bit is never cleared. No compromised generation is restarted.
fn locked<T: Quarantine>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| {
        let mut guard = error.into_inner();
        guard.quarantine();
        guard
    })
}

/// Serialize registration and retirement, not the lifetime or output of independent processes.
#[derive(Default)]
struct Registry {
    program: Option<environment::Program>,
    slots: HashMap<Key, Arc<Mutex<Instance>>>,
    /// Only a public snapshot while recovering or launching. Neither a detached
    /// old slot nor a not-yet-published child is available to IPC during a start.
    starting: HashMap<Key, Reservation>,
    /// The guard signals only after transfer or teardown, not when a start is invalidated.
    drained: Arc<std::sync::Condvar>,
    #[cfg(test)]
    owner_wait: Option<std::sync::mpsc::Sender<(usize, std::time::Instant)>>,
    reaping: bool,
    reap_retry: Vec<(Key, Process)>,
    retiring: Vec<Arc<Mutex<Instance>>>,
    next: u64,
    closed: bool,
    /// Sealing wakes existing observers without changing any view lease.
    observations: Option<tokio::sync::watch::Sender<()>>,
    exiting: bool,
    /// A failed native quit can resume its original decision, never another project's close.
    exit_retry: Option<bool>,
    closing: HashMap<Uuid, ClosePlan>,
}

impl Registry {
    /// An ordinary close or quit inventory can still be receiving its last
    /// terminal. Only isolation, retirement or full shutdown revokes reads.
    fn observed_slot(&self, key: Key) -> Option<&Arc<Mutex<Instance>>> {
        if self.closed {
            return None;
        }
        self.slots.get(&key).filter(|slot| !slot.is_poisoned())
    }
}

/// Only preparation (no active child or writer) can be invalidated by a close.
/// Recovery owns original proofs; spawn must finish transferring its handles.
#[derive(PartialEq, Eq)]
enum StartPhase {
    Recover,
    Retire,
    Prepare,
    Spawn,
    /// A quit attempt invalidated this owner. Even a timed-out quit cannot revive it.
    Draining,
}
struct Reservation {
    generation: u64,
    state: State,
    phase: StartPhase,
    /// A switch frees the disk pointer before the old CLI finishes its profile.
    retiring_queue: Option<Uuid>,
    /// Only an idle handoff owns this sender. Dropping it revokes grace,
    /// never the obligation to reap the original child and both pipes.
    idle: Option<std::sync::mpsc::Sender<()>>,
}

/// Private handoff after a visible area change. It owns no cache reference;
/// the old process must retire before the guard can release the reservation.
struct Replacement<'a> {
    previous: Option<Process>,
    revoked: std::sync::mpsc::Receiver<()>,
    guard: StartGuard<'a>,
    instance: Instance,
    prepared: Option<PreparedArea>,
    program: Option<environment::Program>,
    publication: crate::storage::Result<()>,
}

/// Lifecycle owner for the desktop. The launcher is fixed at construction and never selected through IPC.
pub struct Runtimes {
    registry: Arc<Mutex<Registry>>,
    launcher: Launcher,
    timeout: Duration,
    external: bool,
    /// Runs third-party tool calls for all projects and outlives any single CLI.
    manager: Arc<crate::mcp::manager::Manager>,
    /// The built-in browser, shared by the chat areas and the panel beside them.
    browsers: Arc<crate::browser_tool::Browsers>,
}

impl Default for Runtimes {
    /// Use the installed executable and a bounded startup wait. Timeouts never initiate another attempt.
    fn default() -> Self {
        Self {
            registry: Arc::default(),
            launcher: launch::command,
            timeout: Duration::from_secs(20),
            external: true,
            manager: Arc::default(),
            browsers: Arc::default(),
        }
    }
}

impl Runtimes {
    pub fn browsers(&self) -> Arc<crate::browser_tool::Browsers> {
        self.browsers.clone()
    }

    /// Start both slots of every recovered open project immediately, without awaiting either handshake.
    pub fn restore(&self, store: &Store, startup: &Startup) {
        for &key in startup.areas.keys() {
            self.ensure(store, startup, key, None);
        }
    }

    /// Called on folder registration. Reopening the same directory, including a failed slot, is idempotent.
    pub fn open(&self, store: &Store, startup: &Startup, project: Uuid) {
        for area in [Area::Main, Area::Parallel] {
            self.ensure(store, startup, (project, area), None);
        }
    }

    /// Retry only the failed generation named by the caller. A late double click cannot replace a new PID.
    pub fn retry(
        &self,
        store: &Store,
        startup: &Startup,
        id: Uuid,
        area: Area,
        generation: u64,
    ) -> Option<State> {
        self.ensure(store, startup, (id, area), Some(generation))
    }

    /// Restart one idle CLI generation in place, keeping the same conversation, context and queue.
    pub fn restart_area(
        &self,
        store: &Store,
        recovery: &std::sync::RwLock<crate::storage::Result<Startup>>,
        id: Uuid,
        area: Area,
        generation: u64,
    ) -> Option<crate::storage::Result<State>> {
        let reserved = {
            let mut cache = recovery.write().ok()?;
            self.reserve_restart(store, cache.as_mut().ok()?, (id, area), generation)
        };
        Some(reserved.and_then(|job| {
            self.finish_replacement(store, job, Some(recovery))?
                .ok_or(crate::storage::Error::ProjectBusy)
        }))
    }

    #[cfg(test)]
    pub(crate) fn restart(
        &self,
        store: &Store,
        startup: &mut Startup,
        id: Uuid,
        area: Area,
        generation: u64,
    ) -> crate::storage::Result<State> {
        let job = self.reserve_restart(store, startup, (id, area), generation)?;
        self.finish_replacement(store, job, None)?
            .ok_or(crate::storage::Error::ProjectBusy)
    }

    fn reserve_restart(
        &self,
        store: &Store,
        startup: &mut Startup,
        key: Key,
        generation: u64,
    ) -> crate::storage::Result<Replacement<'_>> {
        use crate::storage::Error;
        let mut registry = locked(&self.registry);
        if registry.closed
            || registry.exiting
            || registry.closing.contains_key(&key.0)
            || registry.starting.contains_key(&key)
        {
            return Err(Error::ProjectBusy);
        }
        registry.check_retired(key).ok_or(Error::ProjectBusy)?;
        let slot = registry
            .slots
            .get(&key)
            .cloned()
            .ok_or(Error::UnknownProject)?;
        let mut old = checked(&slot)?;
        if old.state.generation != generation {
            return Err(Error::StaleRevision);
        }
        if matches!(old.state.status, Status::Starting | Status::Running)
            || old.draining()
            || old.state.recovery_pending
            || old.state.failure.is_some()
            || old.current.is_some()
            || old.interrupt.is_some()
            || old.driver.is_some()
            || old.writing.is_some()
            || old.state.outcome == Some(TurnOutcome::Unknown)
            || old.process.as_ref().is_some_and(|p| p.changing_mode())
        {
            return Err(Error::ProjectBusy);
        }
        let area = startup
            .areas
            .get_mut(&key)
            .ok_or(Error::UnknownProject)?
            .as_mut()
            .map_err(|e| *e)?;
        if (area.project_id, area.chat_area) != key
            || old.state.conversation_id != Some(area.queue_id)
        {
            return Err(Error::StaleRevision);
        }
        area.queue_version = area.queue_version.max(old.state.queue_version);
        let next = queue::increment(registry.next)?;
        old.state.generation = 0;
        old.state.execution_ready = false;
        old.state.status = Status::Failed;
        old.retiring = true;
        let child = old.take_process();
        old.relay.take();
        drop(old);
        let fresh = Instance::new(key, next);
        let prepared = startup.areas.get(&key).and_then(|r| r.as_ref().ok());
        Ok(self.reserve_replacement(store, registry, fresh, prepared, child, Ok(())))
    }

    /// Reserve and start exactly one generation, leaving all other slots and persisted queue versions alone.
    fn ensure(
        &self,
        store: &Store,
        startup: &Startup,
        key: Key,
        retry: Option<u64>,
    ) -> Option<State> {
        let prepared = startup.areas.get(&key)?;
        let prior = prepared
            .as_ref()
            .ok()
            .and_then(|a| a.claim_generation)
            .unwrap_or(0);
        let (mut instance, mut guard, program, failed_process) = loop {
            let mut registry = self.registry.lock().ok()?;
            if registry.closed || registry.exiting || registry.closing.contains_key(&key.0) {
                return None;
            }
            if let Some(pending) = registry.starting.get(&key) {
                return (pending.phase != StartPhase::Draining).then(|| pending.state.clone());
            }
            registry.check_retired(key)?;
            let previous = registry.slots.get(&key).cloned();
            let generation = registry.next.max(prior).checked_add(1)?;
            let mut instance = Instance::new(key, generation);
            instance.activity = Some(store.activity.clone());
            let mut state = instance.state.clone();
            let mut failed_process = None;
            if let Some(slot) = &previous {
                let mut current = match slot.try_lock() {
                    Ok(current) => current,
                    Err(std::sync::TryLockError::WouldBlock) => {
                        // Wait for the old writer without the registry. A transient EOF
                        // callback must not consume an explicit retry. Recheck everything
                        // in registry → slot order; a close or a competing retry may win.
                        drop(registry);
                        drop(slot.lock().ok()?);
                        continue;
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => return None,
                };
                if retry != Some(current.state.generation) || current.state.failure.is_none() {
                    return Some(current.state.clone());
                }
                current.retiring = true;
                state = current.state.clone();
                failed_process = current.failed_process.take();
                registry.slots.remove(&key);
            } else if retry.is_some() {
                return None;
            }
            let program = registry.program.clone();
            registry.next = generation;
            registry.starting.insert(
                key,
                Reservation {
                    generation,
                    state,
                    idle: None,
                    retiring_queue: None,
                    phase: if failed_process.is_some() {
                        StartPhase::Retire
                    } else if previous.is_some() {
                        StartPhase::Recover
                    } else {
                        StartPhase::Prepare
                    },
                },
            );
            drop(registry);
            let guard = StartGuard::new(&self.registry, key, generation, previous);
            break (instance, guard, program, failed_process);
        };
        if let Some(child) = failed_process {
            guard.finish_retirement(child)?;
        }
        if let Some(previous) = guard.previous() {
            #[cfg(test)]
            tests::reservations::detached(previous);
            let mut current = previous.lock().ok()?;
            #[cfg(test)]
            tests::reservations::interrupt(tests::reservations::Cut::Reconcile);
            let recovered = current.reconcile_retry(store).is_ok();
            let failure = current.state.clone();
            drop(current);
            if !recovered {
                guard.rollback()?;
                return Some(failure);
            }
            instance.state.retired = failure.retired.map(|mut proof| {
                proof.version = failure.queue_version.max(proof.version);
                proof
            });
            if let Ok(area) = prepared {
                instance.state.conversation_id = Some(area.queue_id);
                instance.state.context_generation = area.context.generation;
                instance.state.queue_version = failure.queue_version;
            }
            guard.prepared(&instance.state)?;
        }
        let inputs = prepared
            .as_ref()
            .ok()
            .filter(|area| (area.project_id, area.chat_area) == key)
            .and_then(|area| store.runtime_inputs(area).ok())
            .map(|inputs| self.with_tools(store, key, inputs));
        self.start_reserved(guard, instance, inputs, program.as_ref())
    }

    /// The disk change may already be visible. Reserve its successor under
    /// the same registry and cache guards that revoked the old generation.
    fn reserve_replacement(
        &self,
        store: &Store,
        mut registry: MutexGuard<'_, Registry>,
        mut instance: Instance,
        prepared: Option<&PreparedArea>,
        previous: Option<Process>,
        publication: crate::storage::Result<()>,
    ) -> Replacement<'_> {
        let key = instance.key();
        let generation = instance.state.generation;
        instance.activity = Some(store.activity.clone());
        // Polls and failed reservations can become visible before start().
        if let Some(area) = prepared {
            instance.state.conversation_id = Some(area.queue_id);
            instance.state.context_generation = area.context.generation;
            instance.state.queue_version = area.queue_version;
        }
        let program = registry.program.clone();
        registry.next = generation;
        let retired = registry.slots.remove(&key);
        let (idle, revoked) = std::sync::mpsc::channel();
        registry.starting.insert(
            key,
            Reservation {
                generation,
                state: instance.state.clone(),
                phase: StartPhase::Retire,
                retiring_queue: previous.as_ref().map(|child| child.queue_id),
                idle: Some(idle),
            },
        );
        drop(registry);
        let guard = StartGuard::new(&self.registry, key, generation, None);
        drop(retired);
        Replacement {
            previous,
            revoked,
            guard,
            instance,
            prepared: prepared.cloned(),
            program,
            publication,
        }
    }

    /// Retire even after an unconfirmed rename. Keep the publication result
    /// outside the launch outcome: losing the reservation cannot undo a write.
    fn finish_replacement(
        &self,
        store: &Store,
        job: Replacement<'_>,
        recovery: Option<&std::sync::RwLock<crate::storage::Result<Startup>>>,
    ) -> crate::storage::Result<Option<State>> {
        let publication = job.publication;
        let state = self.retire_and_start(store, job, recovery);
        publication.map(|()| state)
    }

    /// No recovery-cache guard may cross grace, reap, launch or publication.
    fn retire_and_start(
        &self,
        store: &Store,
        job: Replacement<'_>,
        recovery: Option<&std::sync::RwLock<crate::storage::Result<Startup>>>,
    ) -> Option<State> {
        let Replacement {
            mut guard,
            instance,
            prepared,
            program,
            revoked,
            previous,
            ..
        } = job;
        if let Some(mut child) = previous {
            #[cfg(test)]
            tests::reservations::interrupt(tests::reservations::Cut::Retire);
            #[cfg(test)]
            tests::reservations::step(tests::reservations::Step::Retire);
            if guard.current() {
                child.finish_idle(revoked);
            }
            guard.retire(child)?;
        }
        // Exit may own the cache while it waits for Retire. Only after the
        // last handle is reaped and the reservation is Prepare may we read it.
        guard.prepared(&instance.state)?;
        let key = instance.key();
        let inputs = prepared.as_ref().and_then(|reserved| {
            if (reserved.project_id, reserved.chat_area) != key {
                return None;
            }
            let Some(recovery) = recovery else {
                return store.runtime_inputs(reserved).ok();
            };
            let cache = recovery.read().ok()?;
            let latest = cache.as_ref().ok()?.areas.get(&key)?.as_ref().ok()?;
            if !guard.current() || !reserved.same_target(latest) {
                return None;
            }
            // Keep the confirmed cache view through the short storage read,
            // never through the launcher, its callbacks or publication.
            store.runtime_inputs(latest).ok()
        });
        let inputs = inputs.map(|inputs| self.with_tools(store, key, inputs));
        self.start_reserved(guard, instance, inputs, program.as_ref())
    }

    fn start_reserved(
        &self,
        mut guard: StartGuard<'_>,
        instance: Instance,
        inputs: Option<RuntimeInputs>,
        program: Option<&environment::Program>,
    ) -> Option<State> {
        let slot = guard.stage(instance);
        let mut instance = locked(&slot);
        let start = inputs
            .ok_or(Failure::Preparation)
            .and_then(|inputs| self.start(inputs, &slot, &mut instance, program, &guard));
        if let Err(reason) = start {
            // Retire even a partial attach outside the slot; a failed wait must
            // retain its original handle and block any replacement.
            if !guard.current() {
                return None;
            }
            if let Some(child) = instance.process.take() {
                instance.relay.take();
                drop(instance);
                guard.retire(child)?;
                instance = locked(&slot);
            }
            instance.fail(reason);
        }
        instance.state.retired = instance.state.retired.filter(|proof| {
            instance
                .state
                .conversation_id
                .is_none_or(|id| id == proof.queue_id)
                && (instance.state.queue_version == 0
                    || instance.state.queue_version == proof.version)
        });
        let state = instance.state.clone();
        // Private slot: no registry reader can hold it or wait on it. Keep the
        // handshake behind this lock until its owner has been published.
        guard.publish()?;
        Some(state)
    }

    /// Launch only from the owned snapshot. No further preference or catalog read.
    fn start(
        &self,
        inputs: RuntimeInputs,
        slot: &Arc<Mutex<Instance>>,
        instance: &mut Instance,
        program: Option<&environment::Program>,
        guard: &StartGuard<'_>,
    ) -> Result<(), Failure> {
        let key = instance.key();
        let RuntimeInputs {
            cwd,
            context,
            profile,
            queue,
            settings,
            permission,
            tools,
        } = inputs;
        instance.external = tools
            .zip(program.filter(|program| program.supports_mcp()))
            .map(|(tools, program)| {
                external_mcp::External::new(tools, self.manager.clone(), program.clone())
            });
        instance.browsers = self.browsers.clone();
        instance.slot = Arc::downgrade(slot);
        instance.state.queue_version = queue.version;
        instance.state.conversation_id = Some(queue.queue_id);
        instance.state.context_generation = context.generation;
        self.manager
            .keep_conversation(key.0, key.1, (queue.queue_id, context.generation));
        let saved = queue
            .continuation
            .as_ref()
            .filter(|c| c.generation == context.generation);
        instance.state.context_tokens = saved.and_then(|c| c.tokens);
        let prior_session = saved.map(|c| c.session);
        // Versions before 0.1.36 saved no session unless a task succeeded.
        let latest = (saved.is_none() && context.generation == 0)
            .then(|| transcript::latest_execution(&queue))
            .flatten();
        instance.queue = Some(queue);
        instance.state.context_limit = settings.context_length;
        instance.state.compact_at = settings.compact_at();
        let resume = context
            .resume_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| Failure::Handshake)?;
        let mut resume = prior_session.or(resume);
        // The CLI refuses to start with a conversation that it cannot read.
        if program.is_some() {
            if let Some(session) = resume {
                if !transcript::readable(&profile, &cwd, session) {
                    resume = None;
                    instance.state.context_tokens = None;
                    instance.state.context_lost = true;
                }
            } else if let Some(execution) = latest {
                resume = transcript::with_execution(&profile, &cwd, execution);
            }
        }
        let plan = Launch {
            program,
            permission,
            key,
            cwd: &cwd,
            profile: &profile,
            session: resume.unwrap_or_else(Uuid::new_v4),
            resume: resume.is_some(),
        };
        external_mcp::discard_images(&profile, plan.session);
        let mut cmd = (self.launcher)(&plan)?;
        #[cfg(test)]
        tests::reservations::step(tests::reservations::Step::Prepared);
        // The executable gets only a private, generation-local capability. It never sees a provider key.
        if program.is_some() {
            // The CLI reads this limit once. The area scheduler still rebinds the
            // model-specific compaction threshold on each dispatch, without a restart.
            cmd.env(
                "CLAUDE_CODE_MAX_CONTEXT_TOKENS",
                settings.context_length.to_string(),
            );
            // The SDK transport runs inside ZoneCode over the existing private pipes. No
            // executable, user MCP config, image URL or key is supplied to the child.
            // --allowedTools preauthorizes only the two checked SDK workflow tools and the
            // wake-up tools that start nothing;
            // it does not select or grant the CLI's built-in tools.
            // Keep definitions inline: the relay filters the actual schemas per turn,
            // including paid image tools and subagents, before forwarding them.
            // Pages are read by the built-in http_fetch, so the CLI's own WebFetch is not offered.
            // Its timers cannot start a turn here. The built-in wake-ups take their place.
            cmd.env("ENABLE_TOOL_SEARCH", "false")
                .arg("--disallowedTools")
                .arg(format!("WebFetch,{}", crate::wakeup_tool::REPLACED))
                .arg("--allowedTools")
                .arg("mcp__llsccaiTask__create_llsccai_task_workflow,mcp__llsccaiTask__update_llsccai_task_workflow,mcp__llsccaiWakeup__lls-ccai-list-wakeups,mcp__llsccaiWakeup__lls-ccai-cancel-wakeup")
                .arg("--mcp-config")
                .arg(external_mcp::servers(instance.external.is_some()));
        }
        guard.begin_spawn()?;
        if program.is_some() {
            instance.relay = Some(relay::Relay::start(
                &mut cmd,
                slot,
                instance.state.generation,
            )?);
            #[cfg(test)]
            tests::reservations::step(tests::reservations::Step::Relay);
            guard.check_spawn()?;
        }
        #[cfg(test)]
        tests::reservations::interrupt(tests::reservations::Cut::Spawn);
        #[cfg(test)]
        tests::reservations::step(tests::reservations::Step::Spawning);
        guard.check_spawn()?;
        let child = launch::spawn(cmd, plan.cwd)?;
        #[cfg(test)]
        tests::reservations::step(tests::reservations::Step::Spawned);
        instance.state.pid = Some(child.id());
        Process::attach(child, &plan, slot, instance, self.timeout, guard)?;
        #[cfg(test)]
        tests::reservations::attached(slot);
        Ok(())
    }

    /// Overlay a live clock only on the matching committed queue head. No disk access.
    pub fn queue_activity(
        &self,
        project: Uuid,
        area: Area,
        queue: &crate::storage::recovery::QueueView,
    ) -> Option<Activity> {
        let head = queue.items.first()?;
        // Wait for a busy area without the registry, which everybody else needs meanwhile.
        let slot = locked(&self.registry)
            .observed_slot((project, area))?
            .clone();
        let instance = slot.lock().ok()?;
        if instance.retiring {
            return None;
        }
        let activity = instance.live_activity()?;
        (activity.queue_id == queue.queue_id
            && activity.item_id.to_string() == head.item_id
            && Some(activity.owner.execution_id) == head.execution_id
            && matches!(head.state.as_str(), "running" | "dispatching"))
        .then_some(activity)
    }

    /// Snapshot only native process facts. This read never starts, resumes or dispatches a task.
    pub fn states(&self) -> Vec<State> {
        let registry = locked(&self.registry);
        if registry.closed {
            return Vec::new();
        }
        let slots = registry.slots.clone();
        drop(registry);
        let mut rows = Vec::with_capacity(slots.len());
        for slot in slots.values() {
            let area = locked(slot);
            if area.retiring || area.state.generation == 0 {
                continue;
            }
            let mut state = area.state.clone();
            state.activity = area.live_activity();
            if state.status == Status::Running && area.interrupt.is_none() {
                state.waiting_for = area.wait;
            }
            rows.push(state);
        }
        // A close, replacement or quarantine may have won while we waited for
        // an area. Recheck ownership only after releasing every slot lock.
        let registry = locked(&self.registry);
        if registry.closed {
            return Vec::new();
        }
        rows.retain(|row| {
            let key = (row.project_id, row.chat_area);
            slots
                .get(&key)
                .zip(registry.slots.get(&key))
                .is_some_and(|(old, current)| Arc::ptr_eq(old, current) && !current.is_poisoned())
        });
        rows.extend(
            registry
                .starting
                .values()
                .filter(|p| p.phase != StartPhase::Draining)
                .map(|p| p.state.clone()),
        );
        rows
    }

    /// Test-only teardown. Desktop callers must go through the durable close protocol.
    #[cfg(test)]
    fn close(&self, id: Uuid) {
        let mut registry = locked(&self.registry);
        for area in [Area::Main, Area::Parallel] {
            if let Some(slot) = registry.slots.remove(&(id, area)) {
                locked(&slot).process.take();
            }
        }
    }
}

impl Drop for Runtimes {
    /// Also cover setup errors and test teardown where the Tauri exit callback does not run.
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
pub(crate) use relay::{admission_view, instruction_layout};
