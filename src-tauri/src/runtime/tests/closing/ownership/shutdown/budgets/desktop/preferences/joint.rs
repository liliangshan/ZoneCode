//! Exercise the desktop reset result and same-area preference writer in one retirement.
use super::*;
use crate::storage::tests::inject;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Normal,
    Directory,
    CancelExit,
    #[cfg(target_os = "macos")]
    Reap,
}

fn joint(end: End) {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    add_model(&store);
    let launch: Launcher = match end {
        #[cfg(target_os = "macos")]
        End::Reap => |plan| {
            let mut cmd = observe(plan)?;
            cmd.env("Z29_SEPARATE_HOLDER", "1");
            Ok(cmd)
        },
        _ => observe,
    };
    let r = controlled(launch, 5);
    let mut old = Tree::start(&r, &store, &startup, key);
    let t = fifo::target(&r, &store, key);
    let mut peer = (end == End::CancelExit).then(|| running_peer(&r, &store, &startup, key.0));
    let s = store.session(key.0, key.1).unwrap();
    s.save_draft(0, "keep".into(), vec![]).unwrap();
    let initial = s.request_queue().unwrap();
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let rx = waits(&r);
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    PLANS.take();
    let (result, plans, next) = thread::scope(|scope| {
        let worker = scope.spawn(|| {
            probe(Step::Grace, tx, gate);
            let mut reply = None;
            let mut call = || reply = r.reset_area(&store, &cache, t, initial.version);
            if end == End::Directory {
                inject("main/context.json", Fault::Directory, call)
            } else {
                call()
            }
            (reply.unwrap(), PLANS.take())
        });
        reach(&events, Step::Grace);
        at_eof(&mut old);
        let generation = retained(&r, &store, &cache, t, true, 0);
        let before = cached(&cache, key);
        save(&store, &cache, key, Save::Normal).unwrap();
        assert_ne!(cached(&cache, key), before);
        assert_eq!(cached(&cache, key), disk(&store, key));
        assert!(locked(&old.slot).retiring && !worker.is_finished());
        let quit = peer.as_ref().map(|(tree, turn)| {
            scope.spawn(|| {
                r.settle_exit(&owner, &cache, |prompt| {
                    assert!(matches!(prompt, ExitPrompt::Stop(_)));
                    healthy(tree, *turn);
                    false
                })
            })
        });
        let deadline = quit.as_ref().map(|_| owners(&rx, 1));
        if end != End::CancelExit {
            old.leader.shutdown(std::net::Shutdown::Write).unwrap();
        }
        release.send(()).unwrap();
        let (result, plans) = worker.join().unwrap();
        if let Some(quit) = quit {
            assert_eq!(quit.join().unwrap(), Ok(false));
            assert!(Instant::now() < deadline.unwrap());
        }
        (result, plans, generation)
    });
    assert!(!r.matches_history_view(t));
    assert_eq!(s.context().unwrap().generation, 1);
    assert_eq!(
        cache.read().unwrap().as_ref().unwrap().areas[&key]
            .as_ref()
            .unwrap()
            .context
            .generation,
        1
    );
    assert_eq!(cached(&cache, key), disk(&store, key));
    let starts = events
        .try_iter()
        .filter(|step| *step == Step::Spawned)
        .count();
    let retry = matches!(result, Err(ResetError::Committed(_)));
    match end {
        End::Normal => assert_eq!(result.unwrap().generation, next),
        End::Directory => assert_eq!(result.err(), Some(ResetError::Uncertain)),
        _ => assert!(retry),
    }
    assert_eq!(starts, usize::from(!retry));
    assert_eq!(plans.len(), starts);
    if let Some((tree, turn)) = &mut peer {
        healthy(tree, *turn);
        tree.live();
    }
    if retry {
        let failed = wait(&r, key, Status::Failed);
        assert_eq!((failed.generation, failed.context_generation), (next, 1));
        assert!(!failed.execution_ready && failed.pid.is_none());
    }
    #[cfg(target_os = "macos")]
    if end == End::Reap {
        assert!(ended(&mut old.leader));
        ping(&mut old.holder);
        assert_eq!(locked(&r.registry).reap_retry.len(), 1);
        old.holder.shutdown(std::net::Shutdown::Write).unwrap();
    }
    old.gone(Instant::now(), RETIRE);
    let generation = if retry {
        retries::retry(&r, &store, &cache, key, next)
            .unwrap()
            .generation
    } else {
        next
    };
    let current = wait(&r, key, Status::Idle);
    assert_eq!(
        (current.generation, current.context_generation),
        (generation, 1)
    );
    assert_eq!(current.conversation_id, Some(t.queue_id));
    assert_eq!(
        (current.context_limit, current.compact_at),
        (160_000, 136_800)
    );
    assert_eq!(plans.len() + PLANS.take().len(), 1);
    assert_eq!(s.context().unwrap().generation, 1);
    assert_eq!(cached(&cache, key), disk(&store, key));
    assert_eq!(s.draft().unwrap().text, "keep");
    assert!(s.request_queue().unwrap().fingerprint().unwrap() == initial.fingerprint().unwrap());
    assert!(locked(&r.registry).starting.is_empty());
    let slot = locked(&r.registry).slots[&key].clone();
    assert_eq!(
        (locked(&old.slot).flushed[0], locked(&slot).flushed[0]),
        (0, 0)
    );
    assert!(!profile(&store, key).join("received.jsonl").exists());
    if let Some((tree, turn)) = &peer {
        healthy(tree, *turn);
    }
    assert!(r.shutdown());
    eprintln!(
        "Z77 reset {end:?} save=1 starts={starts} retry={retry} context=1 limit=160000 frames=0"
    );
}

#[test]
fn z77_preferences_at_reset_and_uncertain_directory() {
    joint(End::Normal);
    joint(End::Directory);
}
#[test]
fn z77_preferences_at_reset_during_cancelled_exit() {
    joint(End::CancelExit);
}
#[test]
#[cfg(target_os = "macos")]
fn z77_preferences_at_reset_with_retained_holder() {
    joint(End::Reap);
}
