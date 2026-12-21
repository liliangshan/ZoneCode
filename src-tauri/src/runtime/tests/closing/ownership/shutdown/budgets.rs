//! Observe actual pipe ownership, condvar re-entry and stdin EOF. No timing sleeps.
use super::*;

mod desktop;

fn waits(r: &Runtimes) -> mpsc::Receiver<(usize, Instant)> {
    let (tx, rx) = mpsc::channel();
    locked(&r.registry).owner_wait = Some(tx);
    rx
}

fn owners(rx: &mpsc::Receiver<(usize, Instant)>, count: usize) -> Instant {
    let (remaining, deadline) = rx
        .recv_timeout(RETIRE)
        .expect("did not re-enter owner wait");
    assert_eq!(remaining, count);
    deadline
}

fn no_progress(r: &Runtimes) {
    // Taking the registry after the observation means the waiter has released
    // the mutex in wait_timeout. A notification cannot race ahead of the wait.
    let registry = locked(&r.registry);
    assert!(registry.reaping);
    registry.drained.notify_all();
}

fn two_owners(poisoned: bool, expire: bool, explicit: bool) {
    let (tmp, store, [p, _], startup) = setup();
    let intent = crate::storage::CloseIntent {
        token: Uuid::new_v4(),
        kind: CloseKind::Close,
    };
    let cache = std::sync::RwLock::new(Ok(store.recover_open().unwrap()));
    let r = controlled(launcher, 5);
    let consent = |yes| {
        r.settle_exit(&Ok(store.clone()), &cache, |prompt| {
            assert!(matches!(prompt, ExitPrompt::LocalCleanup));
            yes
        })
    };
    let mut control = Control::start(&p.path);
    let rx = waits(&r);
    let keys = [Area::Main, Area::Parallel].map(|area| (p.project_id, area));
    thread::scope(|scope| {
        let runtime = &r;
        let data = &store;
        let prepared = &startup;
        let [first, second] = keys.map(|key| {
            let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
            fs::write(
                profile(data, key).join("fixture-port"),
                listener.local_addr().unwrap().port().to_string(),
            )
            .unwrap();
            let (tx, events) = mpsc::channel();
            let (release, gate) = mpsc::channel();
            let start = scope.spawn(move || {
                probe(Step::Attached, tx, gate);
                runtime.ensure(data, prepared, key, None)
            });
            reach(&events, Step::Attached);
            let (a, mut one) = connected(&listener);
            let (b, mut two) = connected(&listener);
            assert!(matches!((a, b), (b'L', b'H') | (b'H', b'L')));
            ping(&mut one);
            ping(&mut two);
            (start, release, events, [one, two])
        });
        let (start_a, release_a, events_a, mut wires_a) = first;
        let (start_b, release_b, events_b, mut wires_b) = second;
        if explicit {
            // Seed a durable intent after both private attachments. It is not
            // a grant to publish them, or consent to reap either one.
            let (_, uncertain) = store.gate(p.project_id, intent).unwrap();
            assert!(!uncertain);
        }
        if poisoned {
            poison::interrupt(&r.registry);
        }
        if explicit {
            assert_eq!(consent(false), Ok(false));
            assert!(r.states().is_empty());
            assert_eq!(locked(&r.registry).starting.len(), 2);
        }
        let began = Instant::now();
        let quit = scope.spawn(|| {
            if explicit {
                match consent(true) {
                    Err(Error::ProjectBusy) => false,
                    other => panic!("remaining owner must block exit: {other:?}"),
                }
            } else {
                r.shutdown()
            }
        });
        let deadline = owners(&rx, 2);
        assert!(deadline >= began + process::REAP_LIMIT);
        if !poisoned || expire {
            no_progress(&r);
            assert_eq!(owners(&rx, 2), deadline);
        }
        release_a.send(()).unwrap();
        assert!(start_a.join().unwrap().is_none());
        let first_ms = began.elapsed().as_millis();
        assert!(events_a.try_iter().next().is_none());
        assert!(wires_a.iter_mut().all(ended));
        for wire in &mut wires_b {
            ping(wire);
        }
        let waiting = rx.recv_timeout(RETIRE).ok();
        let early = quit.is_finished();
        eprintln!(
            "Z40 poison={poisoned} expire={expire} first_ms={first_ms} remaining={:?} early_return={early}",
            waiting.map(|w| w.0)
        );
        if waiting != Some((1, deadline)) || early {
            release_b.send(()).unwrap();
            assert!(start_b.join().unwrap().is_none());
            panic!("first owner ended the wait before the second handoff");
        }
        no_progress(&r);
        assert_eq!(owners(&rx, 1), deadline);
        assert!(!quit.is_finished());
        assert!(r.states().is_empty() && !r.shutdown());
        assert_eq!(r.registry.is_poisoned(), poisoned);
        let timeout = if expire {
            assert!(!quit.join().unwrap());
            let elapsed = began.elapsed();
            assert!(Instant::now() >= deadline && elapsed < RETIRE);
            let registry = locked(&r.registry);
            assert!(registry.closed && !registry.reaping && registry.starting.len() == 1);
            assert!(registry.starting[&keys[1]].owns_handles());
            drop(registry);
            for wire in &mut wires_b {
                ping(wire);
            }
            if explicit {
                assert_eq!(consent(false), Ok(false));
                assert_eq!(locked(&r.registry).starting.len(), 1);
                assert!(r.states().is_empty());
                for wire in &mut wires_b {
                    ping(wire);
                }
            }
            eprintln!("Z40 poisoned timeout_ms={} retained=1", elapsed.as_millis());
            None
        } else {
            Some(quit)
        };
        let last = Instant::now();
        release_b.send(()).unwrap();
        assert!(start_b.join().unwrap().is_none());
        assert!(events_b.try_iter().next().is_none());
        if let Some(quit) = timeout {
            assert!(quit.join().unwrap());
            assert!(Instant::now() < deadline);
        } else if explicit {
            assert_eq!(consent(true), Ok(true));
        } else {
            assert!(r.shutdown());
        }
        assert!(wires_b.iter_mut().all(ended));
        eprintln!(
            "Z40 poison={poisoned} expire={expire} last_to_clear_ms={} total_ms={}",
            last.elapsed().as_millis(),
            began.elapsed().as_millis()
        );
    });
    assert_eq!(r.registry.is_poisoned(), poisoned);
    assert!(r.shutdown());
    let registry = locked(&r.registry);
    assert!(registry.closed && registry.starting.is_empty() && registry.slots.is_empty());
    assert!(registry.reap_retry.is_empty() && registry.retiring.is_empty());
    drop(registry);
    assert!(
        keys.iter()
            .all(|&key| r.ensure(&store, &startup, key, None).is_none())
    );
    control.live();
    if explicit {
        assert!(
            store
                .list_projects()
                .unwrap()
                .iter()
                .any(|row| row.project_id == p.project_id && row.closing == Some(intent))
        );
        drop((r, cache, startup, store));
        let store = Store::open(&tmp.path().join("data")).unwrap();
        let mut startup = store.recover_open().unwrap();
        let fresh = controlled(launcher, 5);
        let row = fresh
            .review_close(&store, &mut startup, p.project_id, intent.token)
            .unwrap();
        assert!(row.closing.is_none() && row.state == ProjectState::Closed);
        assert!(fresh.states().is_empty());
        control.live();
    }
}

#[test]
fn z40_poisoned_first_owner_is_not_the_last() {
    two_owners(true, false, false);
}
#[test]
fn z40_ordinary_notifications_preserve_both_owners() {
    two_owners(false, false, false);
}
#[test]
fn z40_poisoned_no_progress_keeps_one_deadline() {
    two_owners(true, true, false);
}

#[test]
fn z53_two_owners_require_fresh_consent_and_cold_review() {
    two_owners(true, true, true);
}

fn slow_flush(plan: &Launch<'_>) -> Result<Command, Failure> {
    let mut cmd = launcher(plan)?;
    cmd.env("Z40_IDLE_LEASE", "1");
    Ok(cmd)
}

fn at_eof(tree: &mut Tree) {
    let mut event = [0];
    tree.leader.read_exact(&mut event).unwrap();
    assert_eq!(event, *b"E");
    ping(&mut tree.leader);
    ping(&mut tree.holder);
}

#[test]
fn z40_exit_during_idle_wait_preserves_live_peer() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(slow_flush, 5);
    let key = (p.project_id, Area::Main);
    let mut old = Tree::start(&r, &store, &startup, key);
    let target = fifo::target(&r, &store, key);
    let mut peer = Tree::start(&r, &store, &startup, (p.project_id, Area::Parallel));
    peer.status(Status::Idle);
    let turn = peer.submit(&r, &store, "hold");
    let rx = waits(&r);
    let started = Instant::now();
    let plans = thread::scope(|scope| {
        let switch = scope.spawn(|| r.change_conversation(&store, &mut startup, target, None));
        at_eof(&mut old);
        let began = Instant::now();
        let quit = scope.spawn(|| r.begin_exit(&store));
        let deadline = owners(&rx, 1);
        let result = quit.join().unwrap();
        let gate = began.elapsed();
        assert!(matches!(switch.join().unwrap(), Err(Error::ProjectBusy)));
        eprintln!(
            "Z40 mid_wait gate_ok={} gate_ms={} switch_ms={}",
            result.is_ok(),
            gate.as_millis(),
            started.elapsed().as_millis()
        );
        old.gone(started, RETIRE);
        peer.live();
        assert!(gate < process::REAP_LIMIT && began + gate < deadline);
        result.unwrap()
    });
    assert_eq!(plans.iter().map(|p| p.affected.len()).sum::<usize>(), 1);
    assert_eq!(peer.status(Status::Running).execution, Some(turn));
    assert_eq!(locked(&peer.slot).flushed[1], 1);
    assert!(
        r.observe(turn)
            .unwrap()
            .0
            .iter()
            .all(|p| !matches!(p.event, Output::Terminal { .. }))
    );
    let failed = wait(&r, key, Status::Failed);
    assert!(failed.generation > target.generation && failed.pid.is_none());
    r.resolve_exit(&store, &mut startup, &plans, false).unwrap();
    peer.live();
    assert_eq!(peer.status(Status::Running).execution, Some(turn));
    assert_eq!(locked(&peer.slot).flushed[1], 1);
    let again = r.begin_exit(&store).unwrap();
    let since = Instant::now();
    r.resolve_exit(&store, &mut startup, &again, true).unwrap();
    peer.gone(since, RETIRE);
    assert_eq!(locked(&peer.slot).flushed, [1, 2, 0]);
    let q = store
        .session(key.0, Area::Parallel)
        .unwrap()
        .queue()
        .unwrap();
    assert_eq!(q.results.len(), 1);
    assert_eq!(q.results[0]["status"], "cancelled");
    eprintln!(
        "Z40 confirmed_peer_ms={} interrupts=1",
        since.elapsed().as_millis()
    );
    empty(&r, &store, &startup, key);
    control.live();
}

#[test]
fn z40_normal_switch_preserves_full_grace_and_early_exit() {
    for early in [true, false] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let r = controlled(slow_flush, 5);
        let key = (p.project_id, Area::Main);
        let mut old = Tree::start(&r, &store, &startup, key);
        let target = fifo::target(&r, &store, key);
        let (tx, events) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let began = Instant::now();
        let next = thread::scope(|scope| {
            let switch = scope.spawn(|| {
                probe(Step::Grace, tx, gate);
                r.change_conversation(&store, &mut startup, target, None)
            });
            reach(&events, Step::Grace);
            at_eof(&mut old);
            assert!(!switch.is_finished());
            let grace = Instant::now();
            release.send(()).unwrap();
            if early {
                old.leader.shutdown(std::net::Shutdown::Write).unwrap();
            }
            reach(&events, Step::Prepared);
            let elapsed = grace.elapsed();
            eprintln!(
                "Z40 normal early={early} grace_to_prepared_ms={}",
                elapsed.as_millis()
            );
            if early {
                assert!(elapsed < process::REAP_LIMIT);
            } else {
                assert!(elapsed >= process::IDLE_GRACE && elapsed < process::IDLE_GRACE + RETIRE);
            }
            switch.join().unwrap().unwrap()
        });
        old.gone(began, process::IDLE_GRACE + RETIRE);
        assert_eq!(ready(&r, key).generation, next.generation);
        assert!(
            next.generation > target.generation && next.conversation_id != Some(target.queue_id)
        );
        assert_eq!(r.states().len(), 1);
        assert!(r.shutdown());
        empty(&r, &store, &startup, key);
    }
}

#[test]
fn z40_both_areas_cancel_grace_on_shutdown() {
    let (_tmp, store, [p, _], startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(slow_flush, 5);
    let keys = [Area::Main, Area::Parallel].map(|a| (p.project_id, a));
    let mut trees = keys.map(|key| Tree::start(&r, &store, &startup, key));
    let [main, parallel] = keys.map(|key| fifo::target(&r, &store, key));
    // Each call owns its area's preflight cache. Both use the same registry
    // and real project index; no duplicate ownership of either area.
    let [mut a, mut b] = keys.map(|key| Startup {
        areas: HashMap::from([(key, startup.areas[&key].clone())]),
    });
    let version = b.areas[&keys[1]].as_ref().unwrap().queue_version;
    thread::scope(|scope| {
        let first = scope.spawn(|| r.change_conversation(&store, &mut a, main, None));
        at_eof(&mut trees[0]);
        let second = scope.spawn(|| r.reset_context(&store, &mut b, parallel, version));
        at_eof(&mut trees[1]);
        {
            let registry = locked(&r.registry);
            assert_eq!(registry.starting.len(), 2);
            assert!(
                registry
                    .starting
                    .values()
                    .all(|p| p.phase == StartPhase::Retire && p.idle.is_some())
            );
            assert!(registry.slots.is_empty());
        }
        let since = Instant::now();
        assert!(r.shutdown());
        let took = since.elapsed();
        assert!(matches!(first.join().unwrap(), Err(Error::ProjectBusy)));
        assert!(matches!(second.join().unwrap(), Err(Error::ProjectBusy)));
        for tree in &mut trees {
            tree.gone(since, RETIRE);
        }
        eprintln!("Z40 dual shutdown_ms={} retired=2", took.as_millis());
        assert!(took < process::REAP_LIMIT);
    });
    assert_ne!(a.areas[&keys[0]].as_ref().unwrap().queue_id, main.queue_id);
    assert_eq!(
        b.areas[&keys[1]].as_ref().unwrap().context.generation,
        startup.areas[&keys[1]].as_ref().unwrap().context.generation + 1
    );
    for key in keys {
        empty(&r, &store, &startup, key);
    }
    control.live();
}

#[test]
fn z40_gate_timeout_fences_attached_late_owner() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let rx = waits(&r);
    thread::scope(|scope| {
        let start = scope.spawn(|| {
            probe(Step::Attached, tx, gate);
            r.ensure(&store, &startup, key, None)
        });
        reach(&events, Step::Attached);
        let since = Instant::now();
        let quit = scope.spawn(|| r.begin_exit(&store));
        let deadline = owners(&rx, 1);
        {
            let registry = locked(&r.registry);
            assert!(registry.exiting && registry.starting[&key].phase == StartPhase::Draining);
            registry.drained.notify_all();
        }
        assert_eq!(owners(&rx, 1), deadline);
        assert!(matches!(quit.join().unwrap(), Err(Error::ProjectBusy)));
        assert!(Instant::now() >= deadline && since.elapsed() < RETIRE);
        assert!(
            store
                .list_projects()
                .unwrap()
                .iter()
                .all(|p| p.closing.is_none())
        );
        assert!(r.states().is_empty() && r.ensure(&store, &startup, key, None).is_none());
        let waited = since.elapsed();
        let resume = Instant::now();
        release.send(()).unwrap();
        assert!(start.join().unwrap().is_none());
        assert!(events.try_iter().next().is_none());
        assert!(wait(&r, key, Status::Failed).pid.is_none());
        eprintln!(
            "Z40 late gate_ms={} release_ms={} published=0",
            waited.as_millis(),
            resume.elapsed().as_millis()
        );
    });
    let since = Instant::now();
    let plans = r.begin_exit(&store).unwrap();
    r.resolve_exit(&store, &mut startup, &plans, true).unwrap();
    eprintln!("Z40 late retry_ms={}", since.elapsed().as_millis());
    empty(&r, &store, &startup, key);
}

#[cfg(target_os = "macos")]
#[test]
fn z40_escaped_pipe_survives_cancelled_grace_until_retry() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let r = controlled(
        |plan| {
            let mut cmd = slow_flush(plan)?;
            cmd.env("Z29_SEPARATE_HOLDER", "1");
            Ok(cmd)
        },
        5,
    );
    let key = (p.project_id, Area::Main);
    let mut old = Tree::start(&r, &store, &startup, key);
    let target = fifo::target(&r, &store, key);
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let rx = waits(&r);
    thread::scope(|scope| {
        let switch = scope.spawn(|| {
            probe(Step::Grace, tx, gate);
            r.change_conversation(&store, &mut startup, target, None)
        });
        reach(&events, Step::Grace);
        at_eof(&mut old);
        let since = Instant::now();
        let quit = scope.spawn(|| r.shutdown());
        let deadline = owners(&rx, 1);
        assert!(locked(&r.registry).starting[&key].idle.is_none());
        release.send(()).unwrap();
        assert!(!quit.join().unwrap());
        let expired = since.elapsed();
        assert!(Instant::now() >= deadline && expired < RETIRE);
        assert!(matches!(switch.join().unwrap(), Err(Error::ProjectBusy)));
        assert!(events.try_iter().next().is_none());
        assert!(ended(&mut old.leader));
        ping(&mut old.holder);
        let registry = locked(&r.registry);
        assert!(registry.closed && registry.starting.is_empty());
        assert_eq!(registry.reap_retry.len(), 1);
        assert_eq!(registry.reap_retry[0].0, key);
        eprintln!(
            "Z40 held_pipe shutdown_ms={} owner_handoff_ms={} retained=1",
            expired.as_millis(),
            since.elapsed().as_millis()
        );
    });
    assert!(r.states().is_empty() && r.ensure(&store, &startup, key, None).is_none());
    let since = Instant::now();
    old.holder.shutdown(std::net::Shutdown::Write).unwrap();
    old.gone(since, RETIRE);
    assert_eq!(locked(&r.registry).reap_retry.len(), 1);
    assert!(r.shutdown());
    empty(&r, &store, &startup, key);
    eprintln!(
        "Z40 held_pipe release_to_retry_ms={}",
        since.elapsed().as_millis()
    );
}

#[test]
fn z40_drop_is_only_a_final_safety_net() {
    let (_tmp, store, [p, _], startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, 5);
    let key = (p.project_id, Area::Main);
    let mut old = Tree::start(&r, &store, &startup, key);
    old.status(Status::Idle);
    let registry = r.registry.clone();
    let since = Instant::now();
    drop(r);
    old.gone(since, RETIRE);
    let registry = locked(&registry);
    assert!(registry.closed && registry.slots.is_empty() && registry.reap_retry.is_empty());
    assert!(registry.exit_retry.is_none() && registry.closing.is_empty());
    drop(registry);
    assert!(
        store
            .list_projects()
            .unwrap()
            .iter()
            .all(|p| p.closing.is_none() && p.state == ProjectState::Open)
    );
    control.live();
    eprintln!("Z40 drop_observed_ms={}", since.elapsed().as_millis());
}
