//! Exercise the desktop cache boundary after retirement, including late private owners.
use super::*;

pub(super) fn retry(
    r: &Runtimes,
    store: &Store,
    cache: &Cache,
    key: Key,
    generation: u64,
) -> Option<State> {
    let mut snapshot = Startup::default();
    {
        let mut guard = cache.try_write().unwrap();
        let startup = guard.as_mut().unwrap();
        startup.retry_failed(store, key.0, key.1).unwrap();
        snapshot.areas.insert(key, startup.areas[&key].clone());
    }
    r.retry(store, &snapshot, key.0, key.1, generation)
}

fn no_prompt(_: ExitPrompt<'_>) -> bool {
    panic!("unexpected consent")
}

#[test]
fn z60_attached_start_misses_deadline_and_cannot_publish() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    let target = fifo::target(&r, &store, key);
    let (mut peer, turn) = running_peer(&r, &store, &startup, key.0);
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let reset = operation(&store, key, true);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    fs::write(
        profile(&store, key).join("fixture-port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let rx = waits(&r);
    thread::scope(|scope| {
        let command = scope.spawn(|| {
            probe(Step::Attached, tx, gate);
            r.change_area(&store, &cache, target, reset).unwrap()
        });
        reach(&events, Step::Attached);
        let (a, mut one) = connected(&listener);
        let (b, mut two) = connected(&listener);
        assert!(matches!((a, b), (b'H', b'L') | (b'L', b'H')));
        assert!(cache.try_write().is_ok());
        let start = Instant::now();
        let exit = scope.spawn(|| r.settle_exit(&owner, &cache, no_prompt));
        let deadline = owners(&rx, 1);
        let reserved = {
            let reg = locked(&r.registry);
            assert!(reg.exiting && reg.starting[&key].phase == StartPhase::Draining);
            reg.drained.notify_all();
            reg.starting[&key].generation
        };
        assert_eq!(owners(&rx, 1), deadline);
        assert_eq!(exit.join().unwrap(), Err(Error::ProjectBusy));
        assert!(Instant::now() >= deadline && start.elapsed() < RETIRE);
        ping(&mut one);
        ping(&mut two);
        healthy(&peer, turn);
        assert!(cache.try_write().is_ok() && !command.is_finished());
        assert!(r.states().iter().all(|s| s.chat_area != Area::Main));
        assert!(retry(&r, &store, &cache, key, reserved).is_none());
        assert!(
            store
                .list_projects()
                .unwrap()
                .iter()
                .all(|p| p.closing.is_none())
        );
        {
            let reg = locked(&r.registry);
            assert!(!reg.exiting && reg.exit_retry.is_none() && reg.starting[&key].owns_handles());
        }
        eprintln!(
            "Z60 attached timeout_ms={} approving=0 owners=1",
            start.elapsed().as_millis()
        );
        release.send(()).unwrap();
        assert_eq!(command.join().unwrap().err(), Some(Error::ProjectBusy));
        assert!(events.try_iter().next().is_none() && ended(&mut one) && ended(&mut two));
        let failed = wait(&r, key, Status::Failed);
        assert!(failed.pid.is_none() && failed.generation == reserved);
        assert_eq!(
            r.settle_exit(&owner, &cache, |prompt| {
                assert!(matches!(prompt, ExitPrompt::Stop(_)));
                healthy(&peer, turn);
                false
            }),
            Ok(false)
        );
        let next = retry(&r, &store, &cache, key, reserved).unwrap();
        assert!(next.generation > reserved && next.conversation_id == Some(target.queue_id));
        assert_eq!(ready(&r, key).generation, next.generation);
        assert_eq!(r.states().len(), 2);
        assert_eq!(
            retry(&r, &store, &cache, key, reserved).unwrap().generation,
            next.generation
        );
        assert!(!profile(&store, key).join("received.jsonl").exists());
    });
    peer.live();
    healthy(&peer, turn);
    assert_eq!(
        r.settle_exit(&owner, &cache, |prompt| matches!(
            prompt,
            ExitPrompt::Stop(_)
        )),
        Ok(true)
    );
    assert_eq!(locked(&peer.slot).flushed, [1, 2, 0]);
    empty(&r, &store, cache.read().unwrap().as_ref().unwrap(), key);
}

#[test]
fn z60_cancel_before_spawn_does_not_resurrect_the_start() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    let target = fifo::target(&r, &store, key);
    let (peer, turn) = running_peer(&r, &store, &startup, key.0);
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    thread::scope(|scope| {
        let command = scope.spawn(|| {
            probe(Step::Prepared, tx, gate);
            r.change_area(&store, &cache, target, AreaChange::Conversation(None))
                .unwrap()
        });
        reach(&events, Step::Prepared);
        let next = cache.try_read().unwrap().as_ref().unwrap().areas[&key]
            .as_ref()
            .unwrap()
            .queue_id;
        assert_ne!(next, target.queue_id);
        assert_eq!(
            r.settle_exit(&owner, &cache, |prompt| {
                assert!(matches!(prompt, ExitPrompt::Stop(_)) && cache.try_write().is_ok());
                assert!(locked(&r.registry).starting.is_empty());
                healthy(&peer, turn);
                false
            }),
            Ok(false)
        );
        let failed = wait(&r, key, Status::Failed);
        assert_eq!(failed.conversation_id, Some(next));
        let fresh = retry(&r, &store, &cache, key, failed.generation).unwrap();
        assert_eq!(ready(&r, key).generation, fresh.generation);
        release.send(()).unwrap();
        assert_eq!(command.join().unwrap().err(), Some(Error::ProjectBusy));
        assert!(events.try_iter().next().is_none());
        assert_eq!(ready(&r, key).generation, fresh.generation);
        assert_eq!(r.states().len(), 2);
        healthy(&peer, turn);
    });
    assert!(r.shutdown());
}

#[test]
fn z60_failed_launch_only_retries_the_committed_area() {
    let launch = |plan: &Launch<'_>| {
        if plan.cwd.join("reject-once").is_file() {
            fs::remove_file(plan.cwd.join("reject-once")).unwrap();
            return Err(Failure::Spawn);
        }
        fixture(plan)
    };
    for reset in [false, true] {
        let (_tmp, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(launch, 5);
        r.ensure(&store, &startup, key, None).unwrap();
        let t = fifo::target(&r, &store, key);
        let cache = RwLock::new(Ok(startup));
        // A new conversation gets a new profile, but keeps the disposable project.
        fs::write(p.path.join("reject-once"), []).unwrap();
        let result = r
            .change_area(&store, &cache, t, operation(&store, key, reset))
            .unwrap();
        if reset {
            assert_eq!(result.err(), Some(Error::Io));
        } else {
            assert_eq!(result.unwrap().failure, Some(Failure::Spawn));
        }
        let failed = wait(&r, key, Status::Failed);
        assert!(
            failed.generation > t.generation && failed.pid.is_none() && !r.matches_history_view(t)
        );
        assert_eq!(failed.failure, Some(Failure::Spawn));
        let next = retry(&r, &store, &cache, key, failed.generation).unwrap();
        assert!(
            next.generation > failed.generation && next.conversation_id == failed.conversation_id
        );
        assert_eq!(ready(&r, key).generation, next.generation);
        assert!(!profile(&store, key).join("received.jsonl").exists());
        assert!(r.shutdown());
    }
}

#[test]
fn z60_recovery_and_cache_contention_still_reject_before_prompt() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    fs::write(profile(&store, key).join("fail"), []).unwrap();
    r.ensure(&store, &startup, key, None).unwrap();
    let failed = wait(&r, key, Status::Failed);
    fs::remove_file(profile(&store, key).join("fail")).unwrap();
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let held = cache.write().unwrap();
    assert_eq!(
        r.settle_exit(&owner, &cache, no_prompt),
        Err(Error::ProjectBusy)
    );
    drop(held);
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    thread::scope(|scope| {
        let job = scope.spawn(|| {
            probe(Step::Recover, tx, gate);
            retry(&r, &store, &cache, key, failed.generation)
        });
        reach(&events, Step::Recover);
        assert!(cache.try_write().is_ok());
        assert!(locked(&r.registry).starting[&key].phase == StartPhase::Recover);
        assert_eq!(
            r.settle_exit(&owner, &cache, no_prompt),
            Err(Error::ProjectBusy)
        );
        release.send(()).unwrap();
        assert!(job.join().unwrap().unwrap().generation > failed.generation);
    });
    assert!(ready(&r, key).execution_ready);
    assert_eq!(r.settle_exit(&owner, &cache, no_prompt), Ok(true));
}

#[test]
fn z60_peer_cannot_resume_a_profile_still_flushing() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(slow_flush, 5);
    let key = (p.project_id, Area::Main);
    let parallel = (p.project_id, Area::Parallel);
    let mut old = Tree::start(&r, &store, &startup, key);
    let main = fifo::target(&r, &store, key);
    r.ensure(&store, &startup, parallel, None).unwrap();
    let peer = fifo::target(&r, &store, parallel);
    let cache = RwLock::new(Ok(startup));
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let take = || {
        r.change_area(
            &store,
            &cache,
            peer,
            AreaChange::Conversation(Some(main.queue_id)),
        )
        .unwrap()
    };
    thread::scope(|scope| {
        let switch = scope.spawn(|| {
            probe(Step::Grace, tx, gate);
            r.change_area(&store, &cache, main, AreaChange::Conversation(None))
                .unwrap()
        });
        reach(&events, Step::Grace);
        at_eof(&mut old);
        let attempt = take();
        ping(&mut old.leader);
        let still_bound = r.matches_history_view(peer)
            && store
                .session(parallel.0, parallel.1)
                .unwrap()
                .queue()
                .unwrap()
                .queue_id
                == peer.queue_id;
        release.send(()).unwrap();
        old.leader.shutdown(std::net::Shutdown::Write).unwrap();
        switch.join().unwrap().unwrap();
        eprintln!(
            "Z60 old_profile acquired_early={} peer_unchanged={still_bound}",
            attempt.is_ok()
        );
        assert_eq!(attempt.err(), Some(Error::InUse));
        assert!(still_bound);
    });
    old.gone(Instant::now(), RETIRE);
    assert_eq!(take().unwrap().conversation_id, Some(main.queue_id));
    assert_eq!(ready(&r, parallel).conversation_id, Some(main.queue_id));
    assert_eq!(r.states().len(), 2);
    assert!(r.shutdown());
}

#[cfg(target_os = "macos")]
#[test]
fn z60_retained_pipe_blocks_only_its_original_profile() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(
        |plan| {
            let mut cmd = launcher(plan)?;
            cmd.env("Z29_SEPARATE_HOLDER", "1");
            Ok(cmd)
        },
        5,
    );
    let main = (p.project_id, Area::Main);
    let parallel = (p.project_id, Area::Parallel);
    let mut old = Tree::start(&r, &store, &startup, main);
    let t = fifo::target(&r, &store, main);
    r.ensure(&store, &startup, parallel, None).unwrap();
    let peer = fifo::target(&r, &store, parallel);
    let cache = RwLock::new(Ok(startup));
    let start = Instant::now();
    let result = r
        .change_area(&store, &cache, t, AreaChange::Conversation(None))
        .unwrap();
    assert_eq!(result.err(), Some(Error::ProjectBusy));
    assert!(
        start.elapsed() >= process::REAP_LIMIT && start.elapsed() < process::IDLE_GRACE + RETIRE
    );
    let failed = wait(&r, main, Status::Failed);
    assert!(failed.generation > t.generation && failed.conversation_id != Some(t.queue_id));
    assert!(ended(&mut old.leader));
    ping(&mut old.holder);
    let take = AreaChange::Conversation(Some(t.queue_id));
    assert_eq!(
        r.change_area(&store, &cache, peer, take).unwrap().err(),
        Some(Error::InUse)
    );
    assert!(r.matches_history_view(peer));
    assert!(retry(&r, &store, &cache, main, failed.generation).is_none());
    let independent = r
        .change_area(&store, &cache, peer, AreaChange::Conversation(None))
        .unwrap()
        .unwrap();
    let fresh = fifo::target(&r, &store, parallel);
    assert_eq!(independent.generation, fresh.generation);
    assert_eq!(locked(&r.registry).reap_retry.len(), 1);
    old.holder.shutdown(std::net::Shutdown::Write).unwrap();
    old.gone(Instant::now(), RETIRE);
    let next = retry(&r, &store, &cache, main, failed.generation).unwrap();
    assert_eq!(ready(&r, main).generation, next.generation);
    assert!(locked(&r.registry).reap_retry.is_empty());
    assert_eq!(
        r.change_area(&store, &cache, fresh, take)
            .unwrap()
            .unwrap()
            .conversation_id,
        Some(t.queue_id)
    );
    assert_eq!(ready(&r, parallel).conversation_id, Some(t.queue_id));
    assert!(r.shutdown());
}

#[test]
fn z60_unpublished_new_directory_does_not_retire_the_source() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    let t = fifo::target(&r, &store, key);
    let cache = RwLock::new(Ok(startup));
    let prior = locked(&r.registry).slots[&key].clone();
    assert_eq!(
        failing("draft.json", Fault::Directory, || r
            .change_area(&store, &cache, t, AreaChange::Conversation(None))
            .unwrap()),
        Error::DurabilityUncertain
    );
    let q = store
        .session(key.0, key.1)
        .unwrap()
        .request_queue()
        .unwrap();
    assert_eq!(q.queue_id, t.queue_id);
    let cached = cache.read().unwrap().as_ref().unwrap().areas[&key]
        .as_ref()
        .is_ok_and(|area| area.queue_id == t.queue_id);
    let current = r.matches_history_view(t);
    eprintln!("Z60 pre_index same_cache={cached} old_live={current}");
    assert!(cached && current && Arc::ptr_eq(&prior, &locked(&r.registry).slots[&key]));
    assert_eq!(locked(&prior).flushed, [0, 1, 0]);
    assert!(r.shutdown());
}

#[test]
fn z60_pending_publication_is_not_an_idle_target() {
    let mut refused = Vec::new();
    for reset in [false, true] {
        let (_tmp, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(fixture, 5);
        r.ensure(&store, &startup, key, None).unwrap();
        let t = fifo::target(&r, &store, key);
        let cache = RwLock::new(Ok(startup));
        let session = store.session(key.0, key.1).unwrap();
        let generation = session.context().unwrap().generation;
        let mut q = session.queue().unwrap();
        q.version += 1;
        assert_eq!(
            failing("main/queue.json", Fault::QueueSyncTwice, || session
                .save_barrier(&q)),
            Error::DurabilityUncertain
        );
        let op = if reset {
            AreaChange::Reset(q.version)
        } else {
            AreaChange::Conversation(None)
        };
        let result = r.change_area(&store, &cache, t, op).unwrap();
        let untouched =
            r.matches_history_view(t) && session.context().unwrap().generation == generation;
        eprintln!(
            "Z60 pending reset={reset} error={:?} unchanged={untouched}",
            result.as_ref().err()
        );
        refused.push(
            untouched
                && result.is_err()
                && session.queue_pending().unwrap()
                && cache.read().unwrap().as_ref().unwrap().areas[&key].is_ok(),
        );
        assert!(r.shutdown());
    }
    assert_eq!(refused, [true, true]);
}

#[test]
fn z60_single_poison_after_healthy_close_is_not_cleanup_consent() {
    let (_tmp, store, [p, other], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(launcher, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    ready(&r, key);
    let (mut peer, turn) = running_peer(&r, &store, &startup, key.0);
    r.open(&store, &startup, other.project_id);
    pair(&r, other.project_id);
    let slot = locked(&r.registry).slots[&key].clone();
    poison::interrupt(&slot);
    let plan = r
        .begin_close(&store, other.project_id, CloseKind::Close)
        .unwrap();
    r.finish_close(&store, &mut startup, other.project_id, plan.intent.token)
        .unwrap();
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let before = store.list_projects().unwrap();
    assert_eq!(r.settle_exit(&owner, &cache, no_prompt), Err(Error::Io));
    assert!(!r.registry.is_poisoned() && slot.is_poisoned());
    assert!(store.list_projects().unwrap() == before);
    healthy(&peer, turn);
    peer.live();
    assert!(r.shutdown());
}
