//! Freeze a single launch at the real ownership boundaries. No PID-based observations.
use super::*;
use crate::runtime::tests::reservations::{Step, probe};
use std::sync::mpsc;

mod budgets;

fn reach(events: &mpsc::Receiver<Step>, point: Step) {
    while events.recv_timeout(START).unwrap() != point {}
}

fn closed(r: &Runtimes) -> usize {
    let deadline = Instant::now() + START;
    loop {
        if let Ok(registry) = r.registry.try_lock()
            && registry.closed
        {
            return registry
                .starting
                .values()
                .filter(|p| p.owns_handles())
                .count();
        }
        assert!(Instant::now() < deadline, "shutdown held the registry");
        thread::yield_now();
    }
}

fn empty(r: &Runtimes, store: &Store, startup: &Startup, key: Key) {
    let registry = r.registry.try_lock().unwrap();
    assert!(registry.closed && registry.slots.is_empty() && registry.starting.is_empty());
    assert!(!registry.reaping && registry.retiring.is_empty() && registry.reap_retry.is_empty());
    drop(registry);
    assert!(r.states().is_empty() && r.ensure(store, startup, key, None).is_none());
    assert!(!profile(store, key).join("received.jsonl").exists());
}

#[test]
fn rm6_closed_start_never_crosses_the_next_boundary() {
    for point in [Step::Prepared, Step::Relay, Step::Spawning] {
        let (_tmp, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(launcher, 5);
        // The controlled launcher ignores the empty executable paths. Only the real
        // loopback relay, never an installed program or a remote route, is enabled.
        r.configure(Some(environment::Program::default()));
        let (tx, events) = mpsc::channel();
        let (open, gate) = mpsc::channel();
        thread::scope(|scope| {
            let start = scope.spawn(|| {
                probe(point, tx, gate);
                r.ensure(&store, &startup, key, None)
            });
            reach(&events, point);
            let quit = scope.spawn(|| r.shutdown());
            closed(&r);
            open.send(()).unwrap();
            assert!(start.join().unwrap().is_none());
            assert!(quit.join().unwrap());
            assert_eq!(
                events.try_iter().next(),
                None,
                "advanced after shutdown at {point:?}"
            );
        });
        empty(&r, &store, &startup, key);
    }
}

fn launch_race(point: Step) {
    let (_tmp, store, [p, _], startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, 5);
    let key = (p.project_id, Area::Main);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    fs::write(
        profile(&store, key).join("fixture-port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let (tx, events) = mpsc::channel();
    let (open, gate) = mpsc::channel();
    let (done, wait) = mpsc::channel();
    thread::scope(|scope| {
        let start = scope.spawn(|| {
            probe(point, tx, gate);
            r.ensure(&store, &startup, key, None)
        });
        reach(&events, point);
        let (a, mut first) = connected(&listener);
        let (b, mut second) = connected(&listener);
        assert!(matches!((a, b), (b'L', b'H') | (b'H', b'L')));
        ping(&mut first);
        ping(&mut second);
        assert!(matches!(
            r.begin_close(&store, key.0, CloseKind::Close),
            Err(Error::ProjectBusy)
        ));
        let since = Instant::now();
        let quit = scope.spawn(|| {
            let result = r.shutdown();
            done.send(()).unwrap();
            result
        });
        closed(&r);
        assert!(!r.shutdown(), "another caller still owns teardown");
        let visible = r.states().len();
        let early = wait.recv_timeout(Duration::from_millis(75)).is_ok();
        control.live();
        open.send(()).unwrap();
        if !early {
            wait.recv_timeout(RETIRE).unwrap();
        }
        assert!(quit.join().unwrap());
        assert!(start.join().unwrap().is_none());
        while !ended(&mut first) || !ended(&mut second) {
            assert!(
                since.elapsed() < RETIRE,
                "managed process survived shutdown"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(visible, 0, "private cleanup leaked a stale starting row");
        assert!(!early, "shutdown returned before the private owner retired");
        assert!(events.try_iter().next().is_none(), "attached a stale child");
    });
    empty(&r, &store, &startup, key);
    control.live();
}

#[test]
fn rm6_raw_owner_reaps_pipe_holder_after_graceful_leader_exit() {
    let (_tmp, store, [p, _], _) = setup();
    let mut control = Control::start(&p.path);
    let key = (p.project_id, Area::Main);
    let dir = profile(&store, key);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    fs::write(
        dir.join("fixture-port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let cmd = launcher(&Launch {
        program: None,
        key,
        cwd: &p.path,
        profile: &dir,
        session: Uuid::new_v4(),
        resume: false,
        permission: crate::storage::Permission::AcceptEdits,
    })
    .unwrap();
    let mut raw = launch::spawn(cmd, &p.path).unwrap();
    let (a, first) = connected(&listener);
    let (b, second) = connected(&listener);
    let (mut leader, mut holder) = match (a, b) {
        (b'L', b'H') => (first, second),
        (b'H', b'L') => (second, first),
        _ => panic!("expected one leader and one pipe holder"),
    };
    let (input, _output) = raw.pipes().unwrap();
    drop(input);
    let since = Instant::now();
    while !raw.exited().unwrap() || !ended(&mut leader) {
        assert!(since.elapsed() < START);
        thread::sleep(Duration::from_millis(5));
    }
    ping(&mut holder);
    #[cfg(target_os = "macos")]
    assert!(!launch::vacant_group(
        raw.id().try_into().unwrap(),
        Some(libc::EPERM)
    ));
    let since = Instant::now();
    drop(raw);
    while !ended(&mut holder) {
        assert!(since.elapsed() < RETIRE, "pipe holder still running");
        thread::sleep(Duration::from_millis(5));
    }
    control.live();
}

#[test]
fn rm6_shutdown_joins_spawn_before_pipe_handoff() {
    launch_race(Step::Spawned);
}

#[test]
fn rm6_shutdown_joins_attached_private_tree() {
    launch_race(Step::Attached);
}

#[test]
fn rm6_timeout_retains_owner_and_fences_late_spawn() {
    for direct in [false, true] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let mut control = Control::start(&p.path);
        let r = controlled(launcher, 5);
        let key = (p.project_id, Area::Main);
        let mut peer = Tree::start(&r, &store, &startup, (key.0, Area::Parallel));
        let before = peer.status(Status::Idle);
        let (tx, events) = mpsc::channel();
        let (open, gate) = mpsc::channel();
        thread::scope(|scope| {
            let start = scope.spawn(|| {
                probe(Step::Spawning, tx, gate);
                r.ensure(&store, &startup, key, None)
            });
            reach(&events, Step::Spawning);
            let since = Instant::now();
            if direct {
                assert!(!r.shutdown());
                peer.gone(since, RETIRE);
            } else {
                assert!(matches!(r.begin_exit(&store), Err(Error::ProjectBusy)));
                peer.live();
                assert!(
                    store
                        .list_projects()
                        .unwrap()
                        .iter()
                        .all(|row| row.closing.is_none())
                );
            }
            assert!(since.elapsed() >= process::REAP_LIMIT && since.elapsed() < RETIRE);
            {
                let registry = r.registry.try_lock().unwrap();
                assert!(registry.starting[&key].owns_handles());
                assert_eq!(registry.closed, direct);
                assert!(!registry.exiting && registry.exit_retry.is_none());
            }
            control.live();
            open.send(()).unwrap();
            assert!(start.join().unwrap().is_none());
            assert!(events.try_iter().next().is_none());
        });
        if direct {
            assert!(r.shutdown());
        } else {
            // There was no consent to stop. Only the original failed generation
            // can be retried; the already published peer remains live on cancel.
            let failed = wait(&r, key, Status::Failed);
            assert!(failed.pid.is_none());
            let plans = r.begin_exit(&store).unwrap();
            r.resolve_exit(&store, &mut startup, &plans, false).unwrap();
            assert_eq!(peer.status(Status::Idle).generation, before.generation);
            peer.live();
            let next = r
                .retry(&store, &startup, key.0, key.1, failed.generation)
                .unwrap();
            assert!(next.generation > failed.generation);
            assert_eq!(ready(&r, key).generation, next.generation);
            let plans = r.begin_exit(&store).unwrap();
            let since = Instant::now();
            r.resolve_exit(&store, &mut startup, &plans, true).unwrap();
            peer.gone(since, RETIRE);
        }
        empty(&r, &store, &startup, key);
        control.live();
    }
}

#[test]
fn rm6_quit_waits_for_private_owner_before_inventory() {
    for confirm in [false, true] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let mut control = Control::start(&p.path);
        let r = controlled(launcher, 5);
        let key = (p.project_id, Area::Main);
        let mut peer = Tree::start(&r, &store, &startup, (key.0, Area::Parallel));
        peer.status(Status::Idle);
        let (tx, events) = mpsc::channel();
        let (open, gate) = mpsc::channel();
        let plans = thread::scope(|scope| {
            let start = scope.spawn(|| {
                probe(Step::Attached, tx, gate);
                r.ensure(&store, &startup, key, None)
            });
            reach(&events, Step::Attached);
            let quit = scope.spawn(|| r.begin_exit(&store));
            let until = Instant::now() + START;
            while !r
                .registry
                .try_lock()
                .is_ok_and(|g| g.exiting && g.starting[&key].phase == StartPhase::Draining)
            {
                assert!(Instant::now() < until);
                thread::yield_now();
            }
            peer.live();
            assert!(r.ensure(&store, &startup, key, None).is_none());
            open.send(()).unwrap();
            assert!(start.join().unwrap().is_none());
            quit.join().unwrap().unwrap()
        });
        assert!(plans.iter().all(|p| p.affected.is_empty()));
        assert!(wait(&r, key, Status::Failed).pid.is_none());
        let since = Instant::now();
        r.resolve_exit(&store, &mut startup, &plans, confirm)
            .unwrap();
        if confirm {
            peer.gone(since, RETIRE);
        } else {
            peer.live();
            assert!(r.shutdown());
        }
        empty(&r, &store, &startup, key);
        control.live();
    }
}

#[test]
fn rl3_poisoned_registry_hides_but_still_reaps_managed_tree() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, 5);
    let key = (p.project_id, Area::Main);
    let mut tree = Tree::start(&r, &store, &startup, key);
    tree.status(Status::Idle);
    let plan = r.begin_close(&store, key.0, CloseKind::Close).unwrap();
    assert!(r.live_confirmation(key.0, plan.intent).is_some());
    assert_eq!(r.states().len(), 1);
    poison::interrupt(&r.registry);
    assert!(r.states().is_empty());
    assert!(r.live_confirmation(key.0, plan.intent).is_none());
    assert!(matches!(
        r.finish_close(&store, &mut startup, key.0, plan.intent.token),
        Err(Error::Io)
    ));
    tree.live();
    let held = tree.slot.lock().unwrap();
    assert!(!r.shutdown());
    assert_eq!(locked(&r.registry).retiring.len(), 1);
    drop(held);
    let since = Instant::now();
    assert!(r.shutdown());
    tree.gone(since, RETIRE);
    assert!(r.registry.is_poisoned());
    let registry = locked(&r.registry);
    assert!(registry.closing.is_empty() && registry.slots.is_empty());
    assert!(registry.retiring.is_empty() && registry.reap_retry.is_empty());
    drop(registry);
    assert!(
        store
            .list_projects()
            .unwrap()
            .iter()
            .any(|row| { row.project_id == key.0 && row.closing == Some(plan.intent) })
    );
    control.live();
}

#[test]
fn rm6_busy_published_slot_survives_for_shutdown_retry() {
    let (_tmp, store, [p, _], startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, 5);
    let key = (p.project_id, Area::Main);
    let mut tree = Tree::start(&r, &store, &startup, key);
    tree.status(Status::Idle);
    let held = tree.slot.lock().unwrap();
    let since = Instant::now();
    assert!(!r.shutdown());
    assert!(since.elapsed() < RETIRE);
    assert!(r.states().is_empty());
    assert_eq!(r.registry.try_lock().unwrap().retiring.len(), 1);
    drop(held);
    tree.live();
    let since = Instant::now();
    assert!(r.shutdown());
    tree.gone(since, RETIRE);
    assert!(r.shutdown());
    empty(&r, &store, &startup, key);
    control.live();
}

#[test]
fn rm6_switch_retirement_is_part_of_shutdown() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, 5);
    let key = (p.project_id, Area::Main);
    let mut tree = Tree::start(&r, &store, &startup, key);
    let target = fifo::target(&r, &store, key);
    let (tx, events) = mpsc::channel();
    let (open, gate) = mpsc::channel();
    thread::scope(|scope| {
        let change = scope.spawn(|| {
            probe(Step::Retire, tx, gate);
            r.change_conversation(&store, &mut startup, target, None)
        });
        reach(&events, Step::Retire);
        let since = Instant::now();
        let quit = scope.spawn(|| r.shutdown());
        assert_eq!(closed(&r), 1);
        assert!(!quit.is_finished());
        open.send(()).unwrap();
        assert!(matches!(change.join().unwrap(), Err(Error::ProjectBusy)));
        assert!(quit.join().unwrap());
        assert!(events.try_iter().next().is_none());
        tree.gone(since, RETIRE);
        eprintln!(
            "Z40 revoked_before_grace_ms={} grace_entries=0",
            since.elapsed().as_millis()
        );
    });
    empty(&r, &store, &startup, key);
    control.live();
}

#[test]
fn rm6_unfinished_switch_blocks_relaunch_until_explicit_retry() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, 5);
    let key = (p.project_id, Area::Main);
    let mut tree = Tree::start(&r, &store, &startup, key);
    let target = fifo::target(&r, &store, key);
    let resume = hold_writer(&r, &store, &tree);
    let since = Instant::now();
    assert!(matches!(
        r.change_conversation(&store, &mut startup, target, None),
        Err(Error::ProjectBusy)
    ));
    assert!(since.elapsed() < RETIRE + Duration::from_millis(1200));
    let failed = wait(&r, key, Status::Failed);
    assert!(failed.generation > target.generation && failed.pid.is_none());
    assert_ne!(failed.conversation_id, Some(target.queue_id));
    let changed = QueueTarget {
        generation: failed.generation,
        queue_id: failed.conversation_id.unwrap(),
        ..target
    };
    assert!(matches!(
        r.change_conversation(&store, &mut startup, changed, None),
        Err(Error::ProjectBusy)
    ));
    assert_eq!(
        startup.areas[&key].as_ref().unwrap().queue_id,
        changed.queue_id
    );
    assert!(
        r.retry(&store, &startup, key.0, key.1, failed.generation)
            .is_none()
    );
    assert_eq!(wait(&r, key, Status::Failed).generation, failed.generation);
    resume.send(()).unwrap();
    tree.gone(Instant::now(), RETIRE);
    let next = r
        .retry(&store, &startup, key.0, key.1, failed.generation)
        .unwrap();
    assert!(next.generation > failed.generation);
    assert_eq!(ready(&r, key).conversation_id, failed.conversation_id);
    assert_eq!(locked(&tree.slot).flushed[0], 1);
    assert!(r.shutdown());
    control.live();
}

fn hold_writer(r: &Runtimes, store: &Store, tree: &Tree) -> mpsc::Sender<()> {
    let (resume, gate) = mpsc::channel();
    locked(&tree.slot).write_gate = Some(gate);
    let execution = tree.submit(r, store, "complete");
    let done = tree.status(Status::Idle);
    assert_eq!(done.outcome, Some(TurnOutcome::Succeeded));
    // The Z29 fixture handoff bypasses the FIFO driver, so settle its original
    // claim before testing the handoff of an otherwise idle conversation.
    store
        .flush_finished(
            tree.key.0,
            tree.key.1,
            done.conversation_id.unwrap(),
            execution.execution_id,
            "succeeded",
        )
        .unwrap();
    assert!(
        store
            .session(tree.key.0, tree.key.1)
            .unwrap()
            .queue()
            .unwrap()
            .head
            .is_none()
    );
    let until = Instant::now() + START;
    while locked(&tree.slot).write_gate.is_some() {
        assert!(Instant::now() < until);
        thread::yield_now();
    }
    resume
}

#[test]
fn rm6_confirmed_quit_retries_only_the_unfinished_reap() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, 5);
    let key = (p.project_id, Area::Main);
    let mut tree = Tree::start(&r, &store, &startup, key);
    tree.status(Status::Idle);
    let resume = hold_writer(&r, &store, &tree);
    // Model a late owner returning its disconnected process after a launch was
    // invalidated. A drained project inventory alone is not permission to exit.
    let mut child = locked(&tree.slot).process.take().unwrap();
    assert!(child.reap(Instant::now()).is_err());
    locked(&r.registry).reap_retry.push((key, child));
    let plans = r.begin_exit(&store).unwrap();
    let since = Instant::now();
    assert!(matches!(
        r.resolve_exit(&store, &mut startup, &plans, true),
        Err(Error::ProjectBusy)
    ));
    assert!(since.elapsed() < RETIRE);
    {
        let registry = r.registry.try_lock().unwrap();
        assert!(registry.closed && registry.closing.is_empty());
        assert_eq!(registry.exit_retry, Some(true));
        assert_eq!(registry.reap_retry.len(), 1);
    }
    assert!(r.resolve_exit(&store, &mut startup, &[], false).is_err());
    resume.send(()).unwrap();
    let cache = std::sync::RwLock::new(Ok(startup));
    assert_eq!(
        r.settle_exit(&Ok(store.clone()), &cache, |_| panic!(
            "confirmed quit must not reprompt"
        )),
        Ok(true)
    );
    let mut startup = cache.into_inner().unwrap().unwrap();
    assert_eq!(r.retry_exit(&store, &mut startup).unwrap(), None);
    tree.gone(since, RETIRE);
    assert_eq!(locked(&tree.slot).flushed[0], 1);
    control.live();
}
