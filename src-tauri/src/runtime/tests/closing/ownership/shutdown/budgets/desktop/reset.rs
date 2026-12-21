//! The desktop must not infer the commit point from the final storage error.
use super::*;
use crate::providers::images::Scope;
use crate::storage::tests::inject;

// Drive the actual command body. The binary tests its localized IPC mapping.
fn reset(
    r: &Runtimes,
    store: &Store,
    cache: &Cache,
    t: QueueTarget,
    v: u64,
) -> Result<State, &'static str> {
    r.reset_area(store, cache, t, v)
        .ok_or("unknown")?
        .map_err(|e| match e {
            ResetError::Busy => "busy",
            ResetError::Rejected(_) => "rejected",
            ResetError::Committed(_) => "committed",
            ResetError::Uncertain => "uncertain",
        })
}

fn check_context(store: &Store, cache: &Cache, t: QueueTarget, generation: u64) {
    let key = (t.project_id, t.chat_area);
    let session = store.session(key.0, key.1).unwrap();
    let ctx = session.context().unwrap();
    let cache = cache.read().unwrap();
    let saved = cache.as_ref().unwrap().areas[&key].as_ref().unwrap();
    assert_eq!(saved.queue_id, t.queue_id);
    assert_eq!(
        (ctx.generation, saved.context.generation),
        (generation, generation)
    );
    assert!(ctx.resume_id.is_none() && saved.context.resume_id.is_none());
    let scope = Scope::current(store, key.0, key.1).unwrap();
    assert_eq!(scope.queue_id, t.queue_id);
    assert_eq!(scope.context_generation, generation);
    assert_eq!(session.draft().unwrap().text, "keep");
    assert_eq!(session.request_queue().unwrap().submissions.len(), 0);
}

fn fail_start(plan: &Launch<'_>) -> Result<Command, Failure> {
    if plan.cwd.join("reject-once").exists() {
        fs::remove_file(plan.cwd.join("reject-once")).unwrap();
        return Err(Failure::Spawn);
    }
    fixture(plan)
}

#[test]
fn z72_precommit_rejection_never_retires_the_original_owner() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.ensure(&store, &startup, key, None).unwrap();
    let t = fifo::target(&r, &store, key);
    let cache = RwLock::new(Ok(startup));
    let s = store.session(key.0, key.1).unwrap();
    s.save_draft(0, "keep".into(), vec![]).unwrap();
    let v = s.queue().unwrap().version;
    let run = || reset(&r, &store, &cache, t, v);
    let stale = reset(&r, &store, &cache, t, v + 1).unwrap_err();
    let mut rejected = None;
    inject("main/context.json", Fault::Replace, || {
        rejected = run().err()
    });
    let plan = r.begin_close(&store, key.0, CloseKind::Close).unwrap();
    let closing = run().unwrap_err();
    r.cancel_close(&store, key.0, plan.intent.token).unwrap();
    check_context(&store, &cache, t, 0);
    assert!(r.matches_history_view(t));
    assert_eq!(wait(&r, key, Status::Idle).generation, t.generation);
    assert!(r.shutdown());
    assert_eq!([stale, rejected.unwrap(), closing], ["rejected"; 3]);
}

#[test]
fn z72_pending_queue_barrier_is_not_a_context_directory_error() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    r.ensure(&store, &startup, key, None).unwrap();
    let t = fifo::target(&r, &store, key);
    let cache = RwLock::new(Ok(startup));
    let session = store.session(key.0, key.1).unwrap();
    let mut q = session.queue().unwrap();
    q.version += 1;
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session
            .save_barrier(&q)),
        Error::DurabilityUncertain
    );
    let error = reset(&r, &store, &cache, t, q.version).unwrap_err();
    assert!(r.matches_history_view(t) && session.queue_pending().unwrap());
    assert_eq!(session.context().unwrap().generation, 0);
    assert!(r.shutdown());
    assert_eq!(error, "rejected");
}

#[test]
fn z72_real_waiting_work_is_busy_without_reset() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    r.ensure(&store, &startup, key, None).unwrap();
    let t = fifo::target(&r, &store, key);
    let cache = RwLock::new(Ok(startup));
    let s = store.session(key.0, key.1).unwrap();
    r.change_queue(
        &store,
        t,
        QueueAction::Pause {
            version: s.queue().unwrap().version,
        },
    )
    .unwrap();
    r.submit_text(&store, fifo::input(&store, t, "queued"))
        .unwrap();
    let q = s.request_queue().unwrap();
    assert_eq!(q.items.len(), 1);
    let error = reset(&r, &store, &cache, t, q.version).unwrap_err();
    assert_eq!(s.context().unwrap().generation, 0);
    assert_eq!(
        q.fingerprint().unwrap(),
        s.request_queue().unwrap().fingerprint().unwrap()
    );
    assert!(r.matches_history_view(t));
    assert!(r.shutdown());
    assert_eq!(error, "busy");
}

fn committed(uncertain: bool, fail: bool) {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fail_start, 5);
    let key = (p.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let t = fifo::target(&r, &store, key);
    let other = fifo::target(&r, &store, (key.0, Area::Parallel));
    let cache = RwLock::new(Ok(startup));
    let s = store.session(key.0, key.1).unwrap();
    s.save_draft(0, "keep".into(), vec![]).unwrap();
    let v = s.request_queue().unwrap().version;
    let old = Scope::current(&store, key.0, key.1).unwrap();
    if fail {
        fs::write(p.path.join("reject-once"), []).unwrap();
    }
    let mut reply = None;
    let mut call = || reply = Some(reset(&r, &store, &cache, t, v));
    if uncertain {
        inject("main/context.json", Fault::Directory, call)
    } else {
        call()
    }
    let reply = reply.unwrap();
    check_context(&store, &cache, t, 1);
    assert!(!r.matches_history_view(t));
    assert!(crate::providers::images::list(&store, old).is_err());
    let current = if fail {
        let failed = wait(&r, key, Status::Failed);
        assert_eq!(failed.failure, Some(Failure::Spawn));
        assert!(failed.pid.is_none() && !failed.execution_ready);
        let next = retries::retry(&r, &store, &cache, key, failed.generation).unwrap();
        assert!(next.generation > failed.generation);
        let ready = wait(&r, key, Status::Idle);
        assert_eq!(
            retries::retry(&r, &store, &cache, key, failed.generation)
                .unwrap()
                .generation,
            ready.generation
        );
        ready
    } else {
        wait(&r, key, Status::Idle)
    };
    assert_eq!(current.context_generation, 1);
    assert_eq!(current.conversation_id, Some(t.queue_id));
    assert!(current.generation > t.generation);
    assert!(reset(&r, &store, &cache, t, v).is_err());
    check_context(&store, &cache, t, 1);
    assert!(r.matches_history_view(other));
    assert_eq!(
        store
            .session(key.0, Area::Parallel)
            .unwrap()
            .context()
            .unwrap()
            .generation,
        0
    );
    assert!(!profile(&store, key).join("received.jsonl").exists());
    assert!(r.shutdown());
    let category = reply.as_ref().err().copied().unwrap_or("success");
    eprintln!(
        "Z72 directory={uncertain} launch_failure={fail} result={category} context=1 frames=0"
    );
    if uncertain {
        assert_eq!(category, "uncertain");
    } else if fail {
        assert_eq!(category, "committed");
    } else {
        let next = reply.unwrap();
        assert_eq!(
            (next.generation, next.context_generation),
            (current.generation, 1)
        );
        assert!(next.status == Status::Starting && !next.execution_ready);
    }
}
#[test]
fn z72_confirmed_reset_starts_once() {
    committed(false, false)
}
#[test]
fn z72_confirmed_reset_failed_launch_only_retries_start() {
    committed(false, true)
}
#[test]
fn z72_uncertain_context_is_not_a_rejected_save() {
    committed(true, false)
}
#[test]
fn z72_uncertain_context_precedes_launch_failure() {
    committed(true, true)
}

#[cfg(target_os = "macos")]
#[test]
fn z72_reap_timeout_keeps_committed_context_and_retired_handle() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(
        |plan| {
            let mut cmd = launcher(plan)?;
            cmd.env("Z29_SEPARATE_HOLDER", "1");
            Ok(cmd)
        },
        5,
    );
    let key = (p.project_id, Area::Main);
    let mut old = Tree::start(&r, &store, &startup, key);
    let t = fifo::target(&r, &store, key);
    let cache = RwLock::new(Ok(startup));
    let s = store.session(key.0, key.1).unwrap();
    s.save_draft(0, "keep".into(), vec![]).unwrap();
    let v = s.request_queue().unwrap().version;
    let began = Instant::now();
    let error = reset(&r, &store, &cache, t, v).unwrap_err();
    let elapsed = began.elapsed();
    let failed = wait(&r, key, Status::Failed);
    check_context(&store, &cache, t, 1);
    assert!(!r.matches_history_view(t) && failed.generation > t.generation);
    assert!(ended(&mut old.leader));
    ping(&mut old.holder);
    assert!(retries::retry(&r, &store, &cache, key, failed.generation).is_none());
    assert_eq!(locked(&r.registry).reap_retry.len(), 1);
    old.holder.shutdown(std::net::Shutdown::Write).unwrap();
    old.gone(Instant::now(), RETIRE);
    let next = retries::retry(&r, &store, &cache, key, failed.generation).unwrap();
    assert_eq!(ready(&r, key).generation, next.generation);
    assert!(locked(&r.registry).reap_retry.is_empty());
    check_context(&store, &cache, t, 1);
    assert!(r.shutdown());
    eprintln!(
        "Z72 reap_ms={} result={error} failed={} retry={} owners=1/0",
        elapsed.as_millis(),
        failed.context_generation,
        next.context_generation
    );
    assert!(elapsed >= process::REAP_LIMIT && elapsed < process::IDLE_GRACE + RETIRE);
    assert_eq!(
        (error, failed.context_generation, next.context_generation),
        ("committed", 1, 1)
    );
}

#[test]
fn z72_exit_during_grace_reports_committed_and_preserves_peer() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(slow_flush, 5);
    let key = (p.project_id, Area::Main);
    let mut old = Tree::start(&r, &store, &startup, key);
    let t = fifo::target(&r, &store, key);
    let (mut peer, turn) = running_peer(&r, &store, &startup, key.0);
    let s = store.session(key.0, key.1).unwrap();
    s.save_draft(0, "keep".into(), vec![]).unwrap();
    let v = s.request_queue().unwrap().version;
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let rx = waits(&r);
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (error, staged) = thread::scope(|scope| {
        let work = scope.spawn(|| {
            probe(Step::Grace, tx, gate);
            reset(&r, &store, &cache, t, v)
        });
        reach(&events, Step::Grace);
        at_eof(&mut old);
        let next = retained(&r, &store, &cache, t, true, 0);
        let staged = r
            .states()
            .into_iter()
            .find(|s| s.generation == next)
            .unwrap();
        let quit = scope.spawn(|| {
            r.settle_exit(&owner, &cache, |prompt| {
                assert!(matches!(prompt, ExitPrompt::Stop(_)));
                healthy(&peer, turn);
                false
            })
        });
        let deadline = owners(&rx, 1);
        release.send(()).unwrap();
        let error = work.join().unwrap().unwrap_err();
        assert_eq!(quit.join().unwrap(), Ok(false));
        assert!(Instant::now() < deadline);
        assert!(events.try_iter().next().is_none());
        (error, staged)
    });
    old.gone(Instant::now(), RETIRE);
    healthy(&peer, turn);
    peer.live();
    check_context(&store, &cache, t, 1);
    let failed = wait(&r, key, Status::Failed);
    assert!(
        failed.pid.is_none() && !failed.execution_ready && failed.generation == staged.generation
    );
    let next = retries::retry(&r, &store, &cache, key, failed.generation).unwrap();
    assert_eq!(wait(&r, key, Status::Idle).generation, next.generation);
    check_context(&store, &cache, t, 1);
    healthy(&peer, turn);
    assert!(!profile(&store, key).join("received.jsonl").exists());
    assert!(r.shutdown());
    eprintln!(
        "Z72 exit result={error} staged={} failed={} retry={} peer_interrupt=0",
        staged.context_generation, failed.context_generation, next.context_generation
    );
    assert_eq!(
        (
            error,
            staged.context_generation,
            failed.context_generation,
            next.context_generation
        ),
        ("committed", 1, 1, 1)
    );
}
