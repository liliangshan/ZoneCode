//! Real native exit arbitration. Only the synchronous OS dialog is substituted.
use super::*;
use std::sync::RwLock;

fn running(r: &Runtimes, store: &Store, startup: &Startup, key: Key) -> Execution {
    r.ensure(store, startup, key, None).unwrap();
    let t = fifo::target(r, store, key);
    let owner = r
        .submit_text(store, fifo::input(store, t, "hold"))
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(store, t, |q| q.items[0]["phase"] == "written");
    owner
}

#[test]
fn z41_cancel_twice_then_confirm_preserves_original_gate() {
    let (tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    running(&r, &store, &startup, key);
    let slot = locked(&r.registry).slots[&key].clone();
    let intent = r
        .begin_close(&store, key.0, CloseKind::Close)
        .unwrap()
        .intent;
    let before = store.list_projects().unwrap();
    let snapshot = || {
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .fingerprint()
            .unwrap()
    };
    let q = snapshot();
    let owner = Ok(store.clone());
    let cache = RwLock::new(Ok(startup));
    interrupt(&r.registry);
    let mut asked = 0;
    let mut request = |answer| {
        r.settle_exit(&owner, &cache, |prompt| {
            assert!(matches!(prompt, ExitPrompt::LocalCleanup));
            assert!(matches!(
                r.registry.try_lock(),
                Err(std::sync::TryLockError::Poisoned(_))
            ));
            asked += 1;
            assert!(cache.try_write().is_ok());
            answer
        })
    };
    let cancels = [request(false), request(false)];
    eprintln!("Z41 repeated requests: {cancels:?}");
    assert_eq!(cancels, [Ok(false), Ok(false)]);
    assert!(r.registry.is_poisoned());
    assert!(locked(&slot).process.is_some());
    assert_eq!(locked(&slot).flushed, [1, 1, 0]);
    assert!(snapshot() == q && before == store.list_projects().unwrap());
    assert_eq!(request(true), Ok(true));
    assert_eq!(asked, 3);
    assert!(r.registry.is_poisoned() && locked(&slot).process.is_none());
    assert_eq!(locked(&slot).flushed, [1, 1, 0]);
    assert!(snapshot() == q && before == store.list_projects().unwrap());
    assert!(r.live_confirmation(key.0, intent).is_none());
    drop((slot, r, owner, cache, store));
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let mut startup = store.recover_open().unwrap();
    let fresh = controlled(fixture, 5);
    let row = fresh
        .review_close(&store, &mut startup, key.0, intent.token)
        .unwrap();
    assert!(row.closing.is_none() && row.state == ProjectState::Closed);
    let queue = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(queue.items[0]["state"], "unknown");
    assert!(queue.results.is_empty());
}

#[test]
fn z41_no_observer_or_lease_after_seal() {
    for poison in [true, false] {
        let (_tmp, store, [p, _], startup) = setup();
        let r = controlled(fixture, 5);
        let key = (p.project_id, Area::Main);
        let run = running(&r, &store, &startup, key);
        let slot = locked(&r.registry).slots[&key].clone();
        let q = startup.view(&store, key.0, key.1).unwrap().queue;
        let lease = r.attach_view(run).unwrap();
        assert!(r.observe_view(run).is_some() && r.observe(run).is_some());
        assert!(r.queue_activity(key.0, key.1, &q).is_some());
        if poison {
            interrupt(&r.registry);
        } else {
            locked(&r.registry).seal();
        }
        assert!(r.states().is_empty());
        let leaked = [
            r.queue_activity(key.0, key.1, &q).is_some(),
            r.observe(run).is_some(),
            r.attach_view(run).is_some(),
            r.observe_view(run).is_some(),
            lease.has_changed().unwrap(),
        ];
        eprintln!("Z41 sealed activity, observation, attach, replay, lease change = {leaked:?}");
        assert_eq!(leaked, [false; 5]);
        assert_eq!(locked(&slot).flushed, [1, 1, 0]);
        assert!(r.shutdown());
    }
}

#[test]
fn z41_busy_cache_io_and_sealed_registry_are_not_isolation_consent() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    let turn = running(&r, &store, &startup, key);
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let no_dialog = |_: ExitPrompt<'_>| -> bool { panic!("unexpected native confirmation") };
    let held = cache.read().unwrap();
    assert_eq!(
        r.settle_exit(&owner, &cache, no_dialog),
        Err(Error::ProjectBusy)
    );
    drop(held);
    assert_eq!(
        r.settle_exit(&owner, &RwLock::new(Err(Error::Io)), no_dialog),
        Err(Error::ProjectBusy)
    );
    assert_eq!(
        r.settle_exit(&Err(Error::Io), &cache, no_dialog),
        Err(Error::ProjectBusy)
    );
    assert!(r.observe(turn).is_some());
    let poisoned = RwLock::new(Ok(Startup::default()));
    thread::scope(|scope| {
        assert!(
            scope
                .spawn(|| {
                    let _writer = poisoned.write().unwrap();
                    panic!("synthetic cache interruption");
                })
                .join()
                .is_err()
        );
    });
    assert_eq!(r.settle_exit(&owner, &poisoned, no_dialog), Err(Error::Io));
    assert!(!r.registry.is_poisoned());
    assert!(r.observe(turn).is_some());
    locked(&r.registry).seal();
    assert!(r.states().is_empty());
    assert_eq!(
        r.settle_exit(&owner, &cache, no_dialog),
        Err(Error::ProjectBusy)
    );
    assert!(locked(&locked(&r.registry).slots[&key]).process.is_some());
    assert!(r.shutdown());
    let empty = controlled(fixture, 5);
    assert_eq!(
        empty.settle_exit(&Err(Error::Io), &cache, no_dialog),
        Ok(true)
    );
}

#[tokio::test]
async fn z41_slot_fault_does_not_mask_healthy_close_or_its_terminal() {
    let (_tmp, store, [p, peer], mut startup) = setup();
    let r = controlled(fixture, 5);
    let a = (p.project_id, Area::Main);
    let b = (peer.project_id, Area::Main);
    let bad = running(&r, &store, &startup, a);
    let good = running(&r, &store, &startup, b);
    let slot = locked(&r.registry).slots[&a].clone();
    let (_, prior) = r.observe(bad).unwrap();
    interrupt(&slot);
    assert!(!prior.available());
    assert!(
        r.attach_view(bad).is_none() && r.observe(bad).is_none() && r.observe_view(bad).is_none()
    );
    assert!(
        r.queue_activity(a.0, a.1, &startup.view(&store, a.0, a.1).unwrap().queue)
            .is_none()
    );
    let owner = Ok(store.clone());
    let cache = RwLock::new(Ok(startup));
    assert_eq!(
        r.settle_exit(&owner, &cache, |_| panic!(
            "single slot is not registry poison"
        )),
        Err(Error::Io)
    );
    assert!(!r.registry.is_poisoned());
    startup = cache.into_inner().unwrap().unwrap();
    let q = startup.view(&store, b.0, b.1).unwrap().queue;
    let plan = r.begin_close(&store, b.0, CloseKind::Close).unwrap();
    assert!(r.queue_activity(b.0, b.1, &q).is_some());
    let _lease = r.attach_view(good).unwrap();
    let (_, mut rx) = r.observe_view(good).unwrap();
    r.finish_close(&store, &mut startup, b.0, plan.intent.token)
        .unwrap();
    let mut terminals = 0;
    while let Ok(packet) = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .unwrap()
    {
        if let Output::Terminal { outcome } = packet.event {
            assert_eq!(outcome, TurnOutcome::Cancelled);
            terminals += 1;
        }
    }
    assert_eq!(terminals, 1);
    assert!(r.shutdown());
}

#[test]
fn z41_normal_consent_cannot_be_reused_after_poison_during_dialog() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    running(&r, &store, &startup, key);
    let slot = locked(&r.registry).slots[&key].clone();
    let owner = Ok(store.clone());
    let cache = RwLock::new(Ok(startup));
    let result = r.settle_exit(&owner, &cache, |prompt| {
        assert!(matches!(prompt, ExitPrompt::Stop(_)));
        interrupt(&r.registry);
        true
    });
    assert_eq!(result, Err(Error::Io));
    let before = store.list_projects().unwrap();
    assert!(
        before
            .iter()
            .any(|row| row.project_id == key.0 && row.closing.is_some())
    );
    for confirm in [false, true] {
        assert!(locked(&slot).process.is_some());
        assert_eq!(
            r.settle_exit(&owner, &cache, |prompt| {
                assert!(matches!(prompt, ExitPrompt::LocalCleanup));
                confirm
            }),
            Ok(confirm)
        );
        assert_eq!(locked(&slot).flushed, [1, 1, 0]);
        assert!(store.list_projects().unwrap() == before);
    }
}

#[test]
fn z41_normal_stop_confirmation_is_not_local_cleanup() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    let run = running(&r, &store, &startup, key);
    let slot = locked(&r.registry).slots[&key].clone();
    let owner = Ok(store.clone());
    let cache = RwLock::new(Ok(startup));
    for stop in [false, true] {
        let result = r.settle_exit(&owner, &cache, |prompt| {
            let ExitPrompt::Stop(plans) = prompt else {
                panic!("isolated a healthy registry")
            };
            assert_eq!(plans.iter().map(|p| p.affected.len()).sum::<usize>(), 1);
            assert!(cache.try_write().is_ok() && r.observe(run).is_some());
            assert_eq!(locked(&slot).flushed, [1, 1, 0]);
            stop
        });
        assert_eq!(result, Ok(stop));
        assert_eq!(locked(&slot).flushed, [1, 1 + usize::from(stop), 0]);
        assert!(
            store
                .list_projects()
                .unwrap()
                .iter()
                .all(|p| p.closing.is_none())
        );
    }
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn z41_seal_after_snapshot_copy_discarded_before_delivery() {
    use crate::runtime::tests::reservations::{Step, probe};
    use std::sync::mpsc;
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    let run = running(&r, &store, &startup, key);
    let slot = locked(&r.registry).slots[&key].clone();
    locked(&slot)
        .stream
        .as_mut()
        .unwrap()
        .push(Output::TodoSkipped);
    let (tx, rx) = mpsc::channel();
    let (send, gate) = mpsc::channel();
    thread::scope(|scope| {
        let view = scope.spawn(|| {
            probe(Step::ViewCopied, tx, gate);
            r.observe_view(run)
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Step::ViewCopied
        );
        interrupt(&r.registry);
        assert!(r.states().is_empty());
        send.send(()).unwrap();
        assert!(view.join().unwrap().is_none());
    });
    assert!(r.shutdown());
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn z41_shared_projection_cannot_return_a_copied_prompt_after_seal() {
    use crate::runtime::tests::reservations::{Step, probe};
    use std::sync::mpsc;
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    r.ensure(&store, &startup, key, None).unwrap();
    let t = fifo::target(&r, &store, key);
    let run = r
        .submit_text(&store, fifo::input(&store, t, "A"))
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(&store, t, |q| q.submissions[0]["controls"].is_array());
    assert_eq!(r.shared_questions(run).len(), 1);
    let (tx, rx) = mpsc::channel();
    let (send, gate) = mpsc::channel();
    thread::scope(|scope| {
        let view = scope.spawn(|| {
            probe(Step::QuestionsCopied, tx, gate);
            r.shared_questions(run)
        });
        for step in [Step::ViewCopied, Step::QuestionsCopied] {
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), step);
        }
        locked(&r.registry).seal();
        send.send(()).unwrap();
        assert_eq!(view.join().unwrap().len(), 0);
    });
    assert!(r.shutdown());
}

#[tokio::test]
async fn z41_waiting_subscriptions_wake_without_new_output() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    let run = running(&r, &store, &startup, key);
    let (_, mut raw) = r.observe(run).unwrap();
    let (_, mut view) = r.observe_view(run).unwrap();
    let seal = async {
        interrupt(&r.registry);
        assert!(r.states().is_empty());
    };
    let (first, second, ()) = tokio::time::timeout(Duration::from_secs(1), async {
        tokio::join!(biased; raw.recv(),view.recv(),seal)
    })
    .await
    .unwrap();
    for packet in [first, second] {
        assert!(matches!(
            packet,
            Err(tokio::sync::broadcast::error::RecvError::Closed)
        ));
    }
    assert!(r.shutdown());
}

#[tokio::test]
async fn z41_buffered_live_receiver_stops_after_isolation() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    let run = running(&r, &store, &startup, key);
    let slot = locked(&r.registry).slots[&key].clone();
    let (_, mut rx) = r.observe_view(run).unwrap();
    locked(&slot)
        .stream
        .as_mut()
        .unwrap()
        .push(Output::TodoSkipped);
    interrupt(&r.registry);
    assert!(r.states().is_empty());
    let result = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .unwrap();
    assert!(
        matches!(
            result,
            Err(tokio::sync::broadcast::error::RecvError::Closed)
        ),
        "buffered packet escaped isolation"
    );
    assert!(r.shutdown());
}
