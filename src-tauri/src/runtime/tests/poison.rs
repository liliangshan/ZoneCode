//! Only the disposable runtime's locks are interrupted. No production fault hook.
use super::*;
mod isolated_exit;
use crate::storage::{
    CloseIntent, CloseKind, Error, ProjectAction, ProjectState,
    tests::{Fault, failing},
};

pub(super) fn interrupt<T: Send>(lock: &Mutex<T>) {
    thread::scope(|scope| {
        assert!(
            scope
                .spawn(|| {
                    let _hold = lock.lock().unwrap();
                    panic!("synthetic interruption");
                })
                .join()
                .is_err()
        );
    });
    assert!(lock.is_poisoned());
}

fn poisoned(registry: bool) {
    let (_tmp, store, [p, _], startup) = setup();
    let id = p.project_id;
    let main = (id, Area::Main);
    let peer = (id, Area::Parallel);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, id);
    let t = fifo::target(&r, &store, main);
    let other = fifo::target(&r, &store, peer);
    let slot = locked(&r.registry).slots[&main].clone();
    let s = store.session(id, main.1).unwrap();
    let before = s.queue().unwrap().fingerprint().unwrap();
    if registry {
        interrupt(&r.registry);
    } else {
        interrupt(&slot);
    }
    let request = fifo::input(&store, t, "hold");
    assert!(
        r.submit_text(&store, request).is_err(),
        "poisoned runtime still admitted a write"
    );
    assert!(r.begin_close(&store, id, CloseKind::Close).is_err());
    assert!(
        r.retry(&store, &startup, id, main.1, t.generation)
            .is_none()
    );
    assert!(s.queue().unwrap().fingerprint().unwrap() == before);
    assert!(!profile(&store, main).join("received.jsonl").exists());
    let peer_sent = r.submit_text(&store, fifo::input(&store, other, "complete"));
    assert_eq!(peer_sent.is_ok(), !registry);
    if !registry {
        fifo::saved(&store, other, |q| q.results.len() == 1);
    }
    r.shutdown();
    let area = slot.lock().unwrap_or_else(|e| e.into_inner());
    assert!(area.process.is_none() && area.relay.is_none());
    assert!(r.states().is_empty());
}

#[test]
fn z32_poisoned_slot_cannot_submit_or_close_but_shutdown_reaps() {
    poisoned(false);
}
#[test]
fn z32_poisoned_registry_cannot_admit_or_publish_close() {
    poisoned(true);
}

/// Simulate the real visible rename whose directory sync did not complete.
fn pending(r: &Runtimes, store: &Store, id: Uuid) -> CloseIntent {
    let kind = CloseKind::Archive;
    assert_eq!(
        failing("projects", Fault::DirectoryTwice, || r
            .begin_close(store, id, kind)),
        Error::DurabilityUncertain
    );
    let intent = r.pending_close(id, kind).unwrap().intent;
    assert!(r.live_confirmation(id, intent).is_some());
    assert!(r.pending_close(id, CloseKind::Close).is_none());
    intent
}

fn refused(r: &Runtimes, store: &Store, startup: &mut Startup, id: Uuid, intent: CloseIntent) {
    let before = store.list_projects().unwrap();
    assert!(
        before
            .iter()
            .any(|p| p.project_id == id && p.closing == Some(intent))
    );
    assert!(r.pending_close(id, intent.kind).is_none());
    assert!(r.live_confirmation(id, intent).is_none());
    assert!(r.begin_close(store, id, intent.kind).is_err());
    assert!(r.cancel_close(store, id, intent.token).is_err());
    assert!(r.finish_close(store, startup, id, intent.token).is_err());
    assert!(r.review_close(store, startup, id, intent.token).is_err());
    assert!(store.list_projects().unwrap() == before);
    assert!(startup.areas.contains_key(&(id, Area::Main)));
}

#[test]
fn rl3_poison_hides_pending_and_live_plans_without_releasing_storage() {
    let (_tmp, store, [p, peer], mut startup) = setup();
    let r = controlled(fixture, 5);
    let id = p.project_id;
    r.open(&store, &startup, id);
    let t = fifo::target(&r, &store, (id, Area::Main));
    ready(&r, (id, Area::Parallel));
    let first = pending(&r, &store, id);
    let second = r
        .begin_close(&store, peer.project_id, CloseKind::Close)
        .unwrap()
        .intent;
    assert!(r.live_confirmation(peer.project_id, second).is_some());
    let session = store.session(id, t.chat_area).unwrap();
    let before = session.queue().unwrap().fingerprint().unwrap();
    interrupt(&r.registry);
    refused(&r, &store, &mut startup, id, first);
    refused(&r, &store, &mut startup, peer.project_id, second);
    assert!(r.registry.is_poisoned());
    assert!(locked(&r.registry).closing.is_empty());
    assert!(r.states().is_empty());
    assert!(
        r.submit_text(&store, fifo::input(&store, t, "hold"))
            .is_err()
    );
    assert!(before == session.queue().unwrap().fingerprint().unwrap());
    assert!(r.shutdown());
    assert!(r.registry.is_poisoned());
}

#[test]
fn rl3_poison_during_snapshot_discards_copied_slots_and_starts() {
    let r = controlled(fixture, 5);
    let id = Uuid::new_v4();
    let key = (id, Area::Main);
    let peer = (id, Area::Parallel);
    let slot = Arc::new(Mutex::new(Instance::new(key, 1)));
    {
        let mut registry = locked(&r.registry);
        registry.slots.insert(key, slot.clone());
        registry.starting.insert(
            peer,
            Reservation {
                generation: 2,
                state: Instance::new(peer, 2).state,
                phase: StartPhase::Prepare,
                retiring_queue: None,
                idle: None,
            },
        );
    }
    assert_eq!(r.states().len(), 2);
    let held = locked(&slot);
    thread::scope(|scope| {
        let reader = scope.spawn(|| r.states());
        let until = Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&slot) == 2 {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        // The reader is waiting on the slot outside the registry lock.
        interrupt(&r.registry);
        drop(held);
        assert!(reader.join().unwrap().is_empty());
    });
    assert!(r.states().is_empty());
    assert!(r.shutdown());
}

#[test]
fn rl3_poisoned_area_invalidates_only_its_own_confirmation() {
    let (_tmp, store, [p, peer], mut startup) = setup();
    let id = p.project_id;
    let r = controlled(fixture, 5);
    r.open(&store, &startup, id);
    ready(&r, (id, Area::Main));
    ready(&r, (id, Area::Parallel));
    let failed = pending(&r, &store, id);
    let valid = pending(&r, &store, peer.project_id);
    let slot = locked(&r.registry).slots[&(id, Area::Main)].clone();
    interrupt(&slot);
    refused(&r, &store, &mut startup, id, failed);
    let rows = r.states();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].chat_area, Area::Parallel);
    assert!(slot.is_poisoned() && !r.registry.is_poisoned());
    assert!(r.pending_close(peer.project_id, valid.kind).is_some());
    assert!(r.live_confirmation(peer.project_id, valid).is_some());
    r.cancel_close(&store, peer.project_id, valid.token)
        .unwrap();
    assert!(r.live_confirmation(peer.project_id, valid).is_none());
    assert!(r.shutdown());
}

#[test]
fn rl3_shutdown_revokes_tokens_but_allows_fresh_cold_review() {
    let (tmp, store, [p, peer], mut startup) = setup();
    let id = p.project_id;
    let r = controlled(fixture, 5);
    let intent = pending(&r, &store, id);
    assert!(r.shutdown());
    refused(&r, &store, &mut startup, id, intent);
    assert!(locked(&r.registry).closing.is_empty());
    assert!(
        r.project_action(
            &store,
            &mut startup,
            peer.project_id,
            ProjectState::Open,
            ProjectAction::Pin
        )
        .is_err()
    );
    assert!(
        r.select_folder(&store, &mut startup, &peer.path, None)
            .is_err()
    );
    assert!(r.shutdown());
    drop(r);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let mut startup = store.recover_open().unwrap();
    let fresh = controlled(fixture, 5);
    assert!(fresh.live_confirmation(id, intent).is_none());
    let reviewed = fresh
        .review_close(&store, &mut startup, id, intent.token)
        .unwrap();
    assert!(reviewed.state == ProjectState::Closed && reviewed.closing.is_none());
}

#[test]
fn rl3_normal_confirmation_can_cancel_then_close_once() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let id = p.project_id;
    let r = controlled(fixture, 5);
    r.open(&store, &startup, id);
    let before = [Area::Main, Area::Parallel].map(|area| ready(&r, (id, area)).generation);
    let first = pending(&r, &store, id);
    let retry = r.begin_close(&store, id, first.kind).unwrap();
    assert_eq!(retry.intent, first);
    assert!(r.pending_close(id, first.kind).is_none());
    assert!(r.live_confirmation(id, first).is_some());
    r.cancel_close(&store, id, first.token).unwrap();
    assert!(r.live_confirmation(id, first).is_none());
    assert_eq!(
        before,
        [Area::Main, Area::Parallel].map(|area| ready(&r, (id, area)).generation)
    );
    let next = r.begin_close(&store, id, CloseKind::Close).unwrap().intent;
    assert!(r.live_confirmation(id, next).is_some());
    assert!(
        r.finish_close(&store, &mut startup, id, first.token)
            .is_err()
    );
    let row = r
        .finish_close(&store, &mut startup, id, next.token)
        .unwrap();
    assert!(row.state == ProjectState::Closed && row.closing.is_none());
    assert!(r.states().is_empty() && r.live_confirmation(id, next).is_none());
    assert!(
        r.finish_close(&store, &mut startup, id, next.token)
            .is_err()
    );
    assert!(r.shutdown());
}

#[test]
fn rl3_isolation_during_stop_never_settles_a_copied_plan() {
    for poison in [false, true] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let id = p.project_id;
        let key = (id, Area::Main);
        let r = controlled(fixture, 2);
        let target = {
            r.ensure(&store, &startup, key, None).unwrap();
            fifo::target(&r, &store, key)
        };
        r.submit_text(&store, fifo::input(&store, target, "ack-only"))
            .unwrap();
        let before = fifo::saved(&store, target, |q| q.items[0]["phase"] == "written")
            .fingerprint()
            .unwrap();
        let slot = locked(&r.registry).slots[&key].clone();
        let intent = r.begin_close(&store, id, CloseKind::Close).unwrap().intent;
        thread::scope(|scope| {
            let stop = scope.spawn(|| r.finish_close(&store, &mut startup, id, intent.token));
            let deadline = Instant::now() + Duration::from_secs(2);
            while !locked(&slot).interrupt.is_some_and(|(_, ack)| ack) {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(2));
            }
            assert!(r.live_confirmation(id, intent).is_none());
            if poison {
                // A busy area must not pin the registry while stop waits for it.
                let held = locked(&slot);
                let (send, recv) = std::sync::mpsc::channel();
                let registry = &r.registry;
                let quarantine = scope.spawn(move || {
                    // Allow several stop polls while the area remains busy.
                    thread::sleep(Duration::from_millis(90));
                    interrupt(registry);
                    let _ = send.send(());
                });
                let observed = recv.recv_timeout(Duration::from_millis(800));
                drop(held);
                quarantine.join().unwrap();
                assert!(observed.is_ok());
            } else {
                assert!(r.shutdown());
            }
            assert!(r.states().is_empty());
            assert!(stop.join().unwrap().is_err());
        });
        assert!(
            before
                == store
                    .session(id, key.1)
                    .unwrap()
                    .queue()
                    .unwrap()
                    .fingerprint()
                    .unwrap()
        );
        assert_eq!(locked(&slot).flushed[0], 1);
        refused(&r, &store, &mut startup, id, intent);
        assert!(r.shutdown());
    }
}

#[test]
fn rl3_shutdown_does_not_turn_unfinished_exit_into_an_empty_approval() {
    for stop in [false, true] {
        let (_tmp, store, _, mut startup) = setup();
        let r = controlled(fixture, 5);
        let plans = r.begin_exit(&store).unwrap();
        assert!(!plans.is_empty());
        failing("projects", Fault::Replace, || {
            r.resolve_exit(&store, &mut startup, &plans, stop)
        });
        let gates = store.list_projects().unwrap();
        assert!(r.shutdown());
        assert!(locked(&r.registry).closing.is_empty());
        assert_eq!(r.retry_exit(&store, &mut startup).unwrap(), None);
        assert!(r.resolve_exit(&store, &mut startup, &[], stop).is_err());
        assert!(r.resolve_exit(&store, &mut startup, &plans, stop).is_err());
        assert!(store.list_projects().unwrap() == gates);
    }
}
