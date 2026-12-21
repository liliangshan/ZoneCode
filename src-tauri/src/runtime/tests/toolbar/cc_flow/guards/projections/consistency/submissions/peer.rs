//! A slow re-launch after a real unconfirmed initial claim must not freeze
//! the other area. Only the local fixture launcher is gated, never the OS.
use super::*;
use std::sync::mpsc;

type LaunchGate = (mpsc::Sender<()>, mpsc::Receiver<()>);
thread_local! {
    static LAUNCH: std::cell::RefCell<Option<LaunchGate>> = const { std::cell::RefCell::new(None) };
}

fn gated(plan: &Launch<'_>) -> Result<Command, Failure> {
    if let Some((entered, release)) = LAUNCH.take() {
        entered.send(()).map_err(|_| Failure::Preparation)?;
        release
            .recv_timeout(Duration::from_secs(8))
            .map_err(|_| Failure::Timeout)?;
    }
    fixture(plan)
}

#[test]
fn z30_claim_retry_does_not_freeze_peer() {
    let (_dir, store, [project, _], startup) = setup();
    let id = project.project_id;
    let main = (id, Area::Main);
    let peer = (id, Area::Parallel);
    let r = controlled(gated, 5);
    r.open(&store, &startup, id);
    let old = target(&r, &store, main);
    let other = target(&r, &store, peer);
    let request = input(&store, old, "hold");
    let submission = request.submission_id;
    assert_eq!(
        failing("main/queue.json", Fault::DirectoryAfterSave, || r
            .submit_text(&store, request)),
        Error::DurabilityUncertain
    );
    let baseline = startup.view(&store, id, main.1).unwrap();
    assert!(baseline.queue_pending && baseline.queue.items[0].execution_id.is_none());
    assert_eq!(frame_count(&store, main), 0);
    let (began, entered) = mpsc::channel();
    let (allow, wait_for_release) = mpsc::channel();
    let (done, response) = mpsc::channel();
    let (responsive, launched) = thread::scope(|scope| {
        let first = scope.spawn(|| {
            LAUNCH.set(Some((began, wait_for_release)));
            r.retry(&store, &startup, id, main.1, old.generation)
        });
        entered.recv_timeout(Duration::from_secs(4)).unwrap();
        let started = Instant::now();
        let query = scope.spawn(|| {
            let same = r.states().iter().any(|s| {
                (s.project_id, s.chat_area) == peer
                    && s.generation == other.generation
                    && s.execution_ready
            });
            assert!(same);
            r.submit_text(&store, input(&store, other, "complete"))
                .unwrap();
            let concurrent = r
                .retry(&store, &startup, id, main.1, old.generation)
                .unwrap();
            assert_eq!(concurrent.status, Status::Starting);
            assert!(concurrent.pid.is_none() && !concurrent.execution_ready);
            done.send(concurrent.generation).unwrap();
        });
        let responsive = response.recv_timeout(Duration::from_secs(2)).ok();
        eprintln!("Z30 peer_ms={}", started.elapsed().as_millis());
        // Release before any assertion, including on the pre-fix timeout.
        allow.send(()).unwrap();
        query.join().unwrap();
        (responsive, first.join().unwrap().unwrap())
    });
    assert!(
        responsive == Some(launched.generation),
        "peer blocked or duplicate retry started a different generation"
    );
    assert_ne!(launched.generation, old.generation);
    let current = target(&r, &store, main);
    assert_eq!(current.generation, launched.generation);
    let late = r
        .retry(&store, &startup, id, main.1, old.generation)
        .unwrap();
    assert_eq!(late.generation, current.generation);
    assert!(r.submission_status(&store, old, submission).is_err());
    let status = json!(
        r.submission_status(&store, current, submission)
            .unwrap()
            .unwrap()
    );
    assert_eq!(status["disposition"], "unknown");
    assert_eq!(status["generation"], old.generation);
    let held = startup.view(&store, id, main.1).unwrap();
    assert!(!held.queue_pending && held.queue.items[0].state == "unknown");
    let plan = r.begin_close(&store, id, CloseKind::Close).unwrap();
    assert!(
        r.retry(&store, &startup, id, main.1, old.generation)
            .is_none()
    );
    r.cancel_close(&store, id, plan.intent.token).unwrap();
    assert_eq!(target(&r, &store, main).generation, current.generation);
    assert_eq!(frame_count(&store, main), 0);
    one_frame(&store, peer);
    r.shutdown();
}

#[test]
fn z30_explicit_retry_waiting_for_failed_slot_is_not_lost() {
    let (_dir, store, [project, _], startup) = setup();
    let id = project.project_id;
    let key = (id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, id);
    let old = target(&r, &store, key);
    let _ = failing("main/queue.json", Fault::QueueSyncTwice, || {
        r.submit_text(&store, input(&store, old, "hold"))
    });
    let slot = locked(&r.registry).slots[&key].clone();
    // Let the EOF observers release their transient handles. Only this test
    // and the registry now hold a strong reference to the failed instance.
    let until = Instant::now() + Duration::from_secs(2);
    while Arc::strong_count(&slot) != 2 {
        assert!(Instant::now() < until);
        thread::yield_now();
    }
    let guard = locked(&slot);
    let replacement = thread::scope(|scope| {
        let retry = scope.spawn(|| r.retry(&store, &startup, id, key.1, old.generation));
        let until = Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&slot) == 2 {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        // Wait until the retry has taken its copy and dropped the registry.
        let registry = locked(&r.registry);
        assert!(registry.slots.contains_key(&key));
        drop(registry);
        drop(guard);
        retry.join().unwrap().unwrap()
    });
    assert!(
        replacement.generation > old.generation,
        "retry returned the stale failed generation"
    );
    assert_eq!(target(&r, &store, key).generation, replacement.generation);
    let q = store.session(id, key.1).unwrap().queue().unwrap();
    assert_eq!(q.paused.as_deref(), Some("manual"));
    assert_eq!(frame_count(&store, key), 0);
    r.shutdown();
}

#[test]
fn z30_switch_and_reset_launch_do_not_block_peer() {
    for reset in [false, true] {
        let (_dir, store, [project, _], mut startup) = setup();
        let id = project.project_id;
        let key = (id, Area::Main);
        let peer = (id, Area::Parallel);
        let r = controlled(gated, 5);
        r.open(&store, &startup, id);
        let old = target(&r, &store, key);
        let other = target(&r, &store, peer);
        let version = store.session(id, key.1).unwrap().queue().unwrap().version;
        let (began, entered) = mpsc::channel();
        let (allow, release) = mpsc::channel();
        let (done, response) = mpsc::channel();
        thread::scope(|scope| {
            let launch = scope.spawn(|| {
                LAUNCH.set(Some((began, release)));
                if reset {
                    r.reset_context(&store, &mut startup, old, version)
                } else {
                    r.change_conversation(&store, &mut startup, old, None)
                }
            });
            entered.recv_timeout(Duration::from_secs(4)).unwrap();
            let start = Instant::now();
            let query = scope.spawn(|| {
                let state = r
                    .states()
                    .into_iter()
                    .find(|s| s.chat_area == key.1)
                    .unwrap();
                let sent = r.submit_text(&store, input(&store, other, "complete"));
                done.send((state, sent.is_ok())).unwrap();
            });
            let observed = response.recv_timeout(Duration::from_secs(2));
            eprintln!("Z30 reset={reset} peer_ms={}", start.elapsed().as_millis());
            allow.send(()).unwrap();
            query.join().unwrap();
            let launched = launch.join().unwrap().unwrap();
            let (state, sent) = observed.expect("new launch blocked peer");
            assert!(sent && state.pid.is_none() && state.status == Status::Starting);
            assert_eq!(state.generation, launched.generation);
            assert_eq!(state.conversation_id, launched.conversation_id);
            assert_eq!(Some(old.queue_id) == launched.conversation_id, reset);
        });
        assert!(target(&r, &store, key).generation > old.generation);
        one_frame(&store, peer);
        assert_eq!(frame_count(&store, key), 0);
        r.shutdown();
    }
}

#[test]
fn z30_close_while_preparing_never_resurrects_late_launch() {
    for (exit, cancel) in [(false, true), (false, false), (true, true), (true, false)] {
        let (_dir, store, [project, _], mut startup) = setup();
        let id = project.project_id;
        let key = (id, Area::Main);
        let peer = (id, Area::Parallel);
        let r = controlled(gated, 5);
        r.ensure(&store, &startup, peer, None).unwrap();
        let other = target(&r, &store, peer);
        let logs = [key, peer].map(|k| profile(&store, k).join("received.jsonl"));
        let mut copy = Startup::default();
        copy.areas.insert(key, startup.areas[&key].clone());
        let (began, entered) = mpsc::channel();
        let (allow, release) = mpsc::channel();
        thread::scope(|scope| {
            let launch = scope.spawn(|| {
                LAUNCH.set(Some((began, release)));
                r.ensure(&store, &copy, key, None)
            });
            entered.recv_timeout(Duration::from_secs(4)).unwrap();
            let pending = r
                .states()
                .into_iter()
                .find(|s| s.chat_area == key.1)
                .unwrap();
            assert_eq!(pending.status, Status::Starting);
            if exit {
                let plans = r.begin_exit(&store).unwrap();
                assert!(r.ensure(&store, &copy, key, None).is_none());
                r.resolve_exit(&store, &mut startup, &plans, !cancel)
                    .unwrap();
            } else {
                let plan = r.begin_close(&store, id, CloseKind::Close).unwrap();
                assert!(r.ensure(&store, &copy, key, None).is_none());
                if cancel {
                    r.cancel_close(&store, id, plan.intent.token).unwrap();
                } else {
                    r.finish_close(&store, &mut startup, id, plan.intent.token)
                        .unwrap();
                }
            }
            if cancel {
                let suspended = r
                    .states()
                    .into_iter()
                    .find(|s| s.chat_area == key.1)
                    .unwrap();
                assert!(suspended.failure.is_some() && suspended.pid.is_none());
                assert_eq!(target(&r, &store, peer).generation, other.generation);
                let new = r
                    .retry(&store, &startup, id, key.1, suspended.generation)
                    .unwrap();
                assert!(new.generation > pending.generation);
                let replacement = target(&r, &store, key);
                allow.send(()).unwrap();
                assert!(launch.join().unwrap().is_none());
                assert_eq!(target(&r, &store, key).generation, replacement.generation);
                assert_eq!(r.states().len(), 2);
            } else {
                allow.send(()).unwrap();
                assert!(launch.join().unwrap().is_none());
                assert!(r.states().is_empty());
            }
        });
        assert!(logs.iter().all(|path| !path.exists()));
        r.shutdown();
    }
}
