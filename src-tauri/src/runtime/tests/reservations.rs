//! Exercise the real reserve → recover → spawn handoff with thread-local interruption points.
use super::*;
use crate::storage::{
    CloseKind, Error,
    tests::{Fault, failing, inject},
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime) enum Cut {
    Detached,
    Poison,
    Reconcile,
    Prepare,
    Retire,
    Spawn,
    Attached,
}

type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>, bool);
thread_local! {
    static CUT: Cell<Option<Cut>> = const { Cell::new(None) };
    static GATE: Cell<Option<Gate>> = const { Cell::new(None) };
    static PRIVATE: Cell<Option<Arc<Mutex<Instance>>>> = const { Cell::new(None) };
    static DETACHED: Cell<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> = const { Cell::new(None) };
}

/// A single start thread reports only lifecycle boundaries, never the command or environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime) enum Step {
    Prepared,
    Relay,
    Spawning,
    Spawned,
    Attached,
    Retire,
    Grace,
    Recover,
    ImageCopied,
    ImageRetired,
    ViewCopied,
    QuestionsCopied,
}

type Probe = (Step, mpsc::Sender<Step>, mpsc::Receiver<()>, Option<Step>);
thread_local! {
    static PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn probe(point: Step, events: mpsc::Sender<Step>, release: mpsc::Receiver<()>) {
    PROBE.set(Some((point, events, release, None)));
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn image_probe(events: mpsc::Sender<Step>, release: mpsc::Receiver<()>) {
    PROBE.set(Some((
        Step::ImageCopied,
        events,
        release,
        Some(Step::ImageRetired),
    )));
}

pub(in crate::runtime) fn step(point: Step) {
    if let Some(probe) = PROBE.take() {
        probe.1.send(point).unwrap();
        if probe.0 == point || probe.3 == Some(point) {
            probe
                .2
                .recv_timeout(Duration::from_secs(8))
                .expect("start gate not released");
        }
        PROBE.set(Some(probe));
    }
}

pub(in crate::runtime) fn attached(slot: &Arc<Mutex<Instance>>) {
    step(Step::Attached);
    if CUT.get() == Some(Cut::Attached) {
        PRIVATE.set(Some(slot.clone()));
        interrupt(Cut::Attached);
    }
}

pub(in crate::runtime) fn interrupt(point: Cut) {
    if CUT.get() == Some(point) {
        CUT.set(None);
        panic!("interrupted start");
    }
}

pub(in crate::runtime) fn detached(old: &Mutex<Instance>) {
    step(Step::Recover);
    if let Some((entered, release)) = DETACHED.take() {
        entered.send(()).unwrap();
        release.recv_timeout(Duration::from_secs(8)).unwrap();
    }
    interrupt(Cut::Detached);
    if CUT.get() == Some(Cut::Poison) {
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _slot = old.lock().unwrap();
                interrupt(Cut::Poison);
            }))
            .is_err()
        );
        assert!(old.is_poisoned());
    }
}

fn unwind(cut: Cut, run: impl FnOnce()) {
    CUT.set(Some(cut));
    assert!(catch_unwind(AssertUnwindSafe(run)).is_err());
    assert!(CUT.take().is_none(), "wrong interruption point");
}

fn launcher(plan: &Launch<'_>) -> Result<Command, Failure> {
    if let Some((entered, release, abort)) = GATE.take() {
        entered.send(()).unwrap();
        release.recv_timeout(Duration::from_secs(8)).unwrap();
        if abort {
            panic!("cancelled launch");
        }
    }
    interrupt(Cut::Prepare);
    fixture(plan)
}

fn failed_slot(r: &Runtimes, key: Key) -> u64 {
    let registry = r.registry.try_lock().unwrap();
    assert!(
        !registry.starting.contains_key(&key),
        "stale reservation after unwind"
    );
    let slot = registry.slots[&key].try_lock().unwrap();
    assert!(!slot.retiring && slot.process.is_none() && slot.relay.is_none());
    assert!(!slot.state.execution_ready && slot.state.pid.is_none());
    assert_eq!(slot.state.status, Status::Failed);
    slot.state.generation
}

fn retry_then_close(r: &Runtimes, store: &Store, startup: &mut Startup, key: Key, generation: u64) {
    let next = r.retry(store, startup, key.0, key.1, generation).unwrap();
    assert!(next.generation > generation);
    assert_eq!(ready(r, key).generation, next.generation);
    let path = profile(store, key).join("received.jsonl");
    let exit = r.begin_exit(store).unwrap();
    r.resolve_exit(store, startup, &exit, false).unwrap();
    let plan = r.begin_close(store, key.0, CloseKind::Close).unwrap();
    assert!(plan.affected.is_empty());
    r.finish_close(store, startup, key.0, plan.intent.token)
        .unwrap();
    assert!(r.states().is_empty() && !path.exists());
}

#[test]
fn rh2_prepare_and_spawn_unwind_leave_explicit_retry() {
    for cut in [Cut::Prepare, Cut::Spawn] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(launcher, 5);
        unwind(cut, || {
            r.ensure(&store, &startup, key, None);
        });
        let generation = failed_slot(&r, key);
        assert_eq!(
            r.ensure(&store, &startup, key, None).unwrap().generation,
            generation
        );
        retry_then_close(&r, &store, &mut startup, key, generation);
    }
}

#[test]
fn rh2_unpublished_child_disconnected_even_if_private_slot_is_retained() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    unwind(Cut::Attached, || {
        r.ensure(&store, &startup, key, None);
    });
    let private = PRIVATE.take().unwrap();
    let generation = failed_slot(&r, key);
    let detached = private.lock().unwrap_or_else(|e| e.into_inner());
    assert!(detached.retiring && detached.process.is_none() && detached.relay.is_none());
    assert!(!Arc::ptr_eq(&private, &locked(&r.registry).slots[&key]));
    drop(detached);
    retry_then_close(&r, &store, &mut startup, key, generation);
}

#[test]
fn rh2_shutdown_while_preparing_cannot_reinsert_or_publish() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    let (began, entered) = mpsc::channel();
    let (finish, wait) = mpsc::channel();
    thread::scope(|scope| {
        let pending = scope.spawn(|| {
            GATE.set(Some((began, wait, false)));
            r.ensure(&store, &startup, key, None)
        });
        entered.recv_timeout(Duration::from_secs(3)).unwrap();
        r.shutdown();
        finish.send(()).unwrap();
        assert!(pending.join().unwrap().is_none());
    });
    let registry = r.registry.try_lock().unwrap();
    assert!(registry.closed && registry.starting.is_empty() && registry.slots.is_empty());
    drop(registry);
    assert!(r.ensure(&store, &startup, key, None).is_none());
    assert!(!profile(&store, key).join("received.jsonl").exists());
}

#[test]
fn rh2_shutdown_during_failed_recovery_returns_no_stale_state() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    let old = fifo::target(&r, &store, key);
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || {
            r.submit_text(&store, fifo::input(&store, old, "hold"))
        }),
        Error::DurabilityUncertain
    );
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap().fingerprint().unwrap();
    let (began, entered) = mpsc::channel();
    let (finish, wait) = mpsc::channel();
    thread::scope(|scope| {
        let pending = scope.spawn(|| {
            DETACHED.set(Some((began, wait)));
            let mut result = None;
            inject("main/queue.json", Fault::Read, || {
                result = r.retry(&store, &startup, key.0, key.1, old.generation);
            });
            result
        });
        entered.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(matches!(
            r.begin_close(&store, key.0, CloseKind::Close),
            Err(Error::ProjectBusy)
        ));
        r.shutdown();
        finish.send(()).unwrap();
        assert!(
            pending.join().unwrap().is_none(),
            "stale state after shutdown"
        );
    });
    assert!(r.states().is_empty());
    assert!(session.queue_pending().unwrap());
    assert!(before == session.queue().unwrap().fingerprint().unwrap());
}

#[test]
fn rh2_committed_switch_cannot_restore_old_generation_on_unwind() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    let old = fifo::target(&r, &store, key);
    unwind(Cut::Retire, || {
        let _ = r.change_conversation(&store, &mut startup, old, None);
    });
    let generation = failed_slot(&r, key);
    let fresh = startup.areas[&key].as_ref().unwrap().queue_id;
    assert_ne!(fresh, old.queue_id);
    assert!(generation > old.generation && !r.matches_history_view(old));
    assert_eq!(r.states()[0].conversation_id, Some(fresh));
    retry_then_close(&r, &store, &mut startup, key, generation);
}

#[test]
fn rh2_recovery_unwind_and_read_failure_return_original_witness() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    let old = fifo::target(&r, &store, key);
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || {
            r.submit_text(&store, fifo::input(&store, old, "hold"))
        }),
        Error::DurabilityUncertain
    );
    let original = locked(&r.registry).slots[&key].clone();
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap().fingerprint().unwrap();
    let retry = || r.retry(&store, &startup, key.0, key.1, old.generation);
    unwind(Cut::Detached, || {
        retry();
    });
    assert_eq!(failed_slot(&r, key), old.generation);
    inject("main/queue.json", Fault::Read, || {
        let held = retry().unwrap();
        assert!(held.recovery_pending && held.generation == old.generation);
    });
    assert_eq!(failed_slot(&r, key), old.generation);
    assert!(Arc::ptr_eq(&original, &locked(&r.registry).slots[&key]));
    assert!(session.queue_pending().unwrap());
    assert!(before == session.queue().unwrap().fingerprint().unwrap());
    assert!(matches!(
        r.begin_close(&store, key.0, CloseKind::Close),
        Err(Error::DurabilityUncertain)
    ));
    retry_then_close(&r, &store, &mut startup, key, old.generation);
    assert!(!session.queue_pending().unwrap());
    assert_eq!(session.queue().unwrap().paused.as_deref(), Some("manual"));
}

#[test]
fn rh2_poison_after_detach_and_panic_during_recovery_stay_isolated() {
    for cut in [Cut::Poison, Cut::Reconcile] {
        let (_tmp, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(|_| Err(Failure::Spawn), 5);
        let generation = r.ensure(&store, &startup, key, None).unwrap().generation;
        let old = locked(&r.registry).slots[&key].clone();
        let session = store.session(key.0, key.1).unwrap();
        let before = session.queue().unwrap().fingerprint().unwrap();
        let retry = || r.retry(&store, &startup, key.0, key.1, generation);
        if cut == Cut::Poison {
            CUT.set(Some(cut));
            assert!(retry().is_none());
            assert!(CUT.take().is_none());
        } else {
            unwind(cut, || {
                retry();
            });
        }
        assert!(old.is_poisoned());
        let registry = r.registry.try_lock().unwrap();
        assert!(
            registry.starting.is_empty(),
            "poison left a reservation behind"
        );
        assert!(Arc::ptr_eq(&registry.slots[&key], &old));
        drop(registry);
        assert!(retry().is_none() && r.ensure(&store, &startup, key, None).is_none());
        // No stale ProjectBusy. The poisoned lock itself must still refuse writes.
        assert!(matches!(
            r.begin_close(&store, key.0, CloseKind::Close),
            Err(Error::Io)
        ));
        assert!(before == session.queue().unwrap().fingerprint().unwrap());
        assert!(
            r.ensure(&store, &startup, (key.0, Area::Parallel), None)
                .is_some()
        );
        r.shutdown();
        assert!(r.states().is_empty());
    }
}

#[test]
fn rh2_cancelled_unwind_does_not_remove_new_reservation() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    let (first, entered) = mpsc::channel();
    let (abort, release) = mpsc::channel();
    let (second, resumed) = mpsc::channel();
    let (finish, wait) = mpsc::channel();
    thread::scope(|scope| {
        let stale = scope.spawn(|| {
            GATE.set(Some((first, release, true)));
            r.ensure(&store, &startup, key, None)
        });
        entered.recv_timeout(Duration::from_secs(3)).unwrap();
        let plan = r.begin_close(&store, key.0, CloseKind::Archive).unwrap();
        r.cancel_close(&store, key.0, plan.intent.token).unwrap();
        let generation = failed_slot(&r, key);
        let (runtime, data, prepared) = (&r, &store, &startup);
        let active = scope.spawn(move || {
            GATE.set(Some((second, wait, false)));
            runtime.retry(data, prepared, key.0, key.1, generation)
        });
        resumed.recv_timeout(Duration::from_secs(3)).unwrap();
        let current = r.states()[0].generation;
        assert!(current > generation);
        abort.send(()).unwrap();
        assert!(stale.join().is_err());
        assert_eq!(locked(&r.registry).starting[&key].generation, current);
        assert_eq!(
            r.ensure(&store, &startup, key, None).unwrap().generation,
            current
        );
        finish.send(()).unwrap();
        assert_eq!(active.join().unwrap().unwrap().generation, current);
        assert_eq!(ready(&r, key).generation, current);
    });
    assert!(locked(&r.registry).starting.is_empty());
    assert!(!profile(&store, key).join("received.jsonl").exists());
}
