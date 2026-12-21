//! Exercise the native command bodies and exit arbitration with one desktop cache.
use super::*;
use crate::storage::tests::{Fault, failing};
use std::sync::RwLock;

mod preferences;
mod reset;
mod retries;

type Cache = RwLock<crate::storage::Result<Startup>>;

fn operation(store: &Store, key: Key, reset: bool) -> AreaChange {
    if reset {
        AreaChange::Reset(
            store
                .session(key.0, key.1)
                .unwrap()
                .request_queue()
                .unwrap()
                .version,
        )
    } else {
        AreaChange::Conversation(None)
    }
}

fn retained(
    r: &Runtimes,
    store: &Store,
    cache: &Cache,
    old: QueueTarget,
    reset: bool,
    prior: u64,
) -> u64 {
    let key = (old.project_id, old.chat_area);
    let cache = cache
        .try_write()
        .expect("retirement pinned the recovery cache");
    let prepared = cache.as_ref().unwrap().areas[&key].as_ref().unwrap();
    let session = store.session(key.0, key.1).unwrap();
    let disk = session.request_queue().unwrap();
    assert!(disk.items.is_empty() && disk.head.is_none());
    assert_eq!(prepared.queue_id, disk.queue_id);
    assert_eq!(prepared.queue_id == old.queue_id, reset);
    assert_eq!(
        prepared.context.generation,
        session.context().unwrap().generation
    );
    if reset {
        assert_eq!(prepared.context.generation, prior + 1);
        assert!(prepared.context.resume_id.is_none());
    }
    let registry = locked(&r.registry);
    assert!(!registry.slots.contains_key(&key));
    let pending = &registry.starting[&key];
    assert!(
        pending.generation > old.generation && pending.state.conversation_id == Some(disk.queue_id)
    );
    assert!(pending.phase == StartPhase::Retire && pending.idle.is_some());
    pending.generation
}

fn running_peer(r: &Runtimes, store: &Store, startup: &Startup, id: Uuid) -> (Tree, Execution) {
    let key = (id, Area::Parallel);
    let tree = Tree::start(r, store, startup, key);
    let t = fifo::target(r, store, key);
    let owner = r
        .submit_text(store, fifo::input(store, t, "A"))
        .unwrap()
        .execution
        .unwrap();
    let q = fifo::saved(store, t, |q| q.items[0]["phase"] == "written");
    assert_eq!(q.items[0]["executionId"], json!(owner.execution_id));
    // Lifetime probes deliberately do not record prompts. A question returned by
    // the child proves the user frame reached its reader, independently of flush.
    let until = Instant::now() + START;
    while locked(&tree.slot).wait != Some(WaitKind::Question) {
        assert!(Instant::now() < until);
        thread::yield_now();
    }
    (tree, owner)
}

fn healthy(peer: &Tree, turn: Execution) {
    let slot = locked(&peer.slot);
    assert_eq!(slot.state.status, Status::Running);
    assert_eq!(slot.state.execution, Some(turn));
    assert!(slot.interrupt.is_none() && slot.state.outcome.is_none());
    assert_eq!(slot.flushed, [1, 1, 0]);
}

fn race(reset: bool) {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(slow_flush, 5);
    let mut old = Tree::start(&r, &store, &startup, key);
    let target = fifo::target(&r, &store, key);
    let prior = startup.areas[&key].as_ref().unwrap().context.generation;
    let (mut peer, turn) = running_peer(&r, &store, &startup, key.0);
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let op = operation(&store, key, reset);
    let rx = waits(&r);
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let generation = thread::scope(|scope| {
        let command = scope.spawn(|| {
            probe(Step::Grace, tx, gate);
            r.change_area(&store, &cache, target, op).unwrap()
        });
        reach(&events, Step::Grace);
        at_eof(&mut old);
        assert!(!r.matches_history_view(target));
        assert!(locked(&old.slot).retiring && !command.is_finished());
        let unlocked = cache.try_write().is_ok();
        let began = Instant::now();
        let quit = scope.spawn(|| {
            r.settle_exit(&owner, &cache, |prompt| {
                let ExitPrompt::Stop(plans) = prompt else {
                    panic!("not isolation")
                };
                assert!(cache.try_write().is_ok());
                assert!(locked(&r.registry).starting.is_empty());
                assert_eq!(
                    plans
                        .iter()
                        .flat_map(|p| &p.affected)
                        .map(|a| a.area)
                        .collect::<Vec<_>>(),
                    [Area::Parallel]
                );
                healthy(&peer, turn);
                false
            })
        });
        if !unlocked {
            let result = quit.join().unwrap();
            eprintln!(
                "Z60 reset={reset} cache_free=false gate={} exit={result:?}",
                rx.try_recv().is_ok()
            );
            release.send(()).unwrap();
            old.leader.shutdown(std::net::Shutdown::Write).unwrap();
            let _ = command.join().unwrap();
            assert_eq!(result, Ok(false), "exit rejected before gate_exit");
            unreachable!();
        }
        let deadline = owners(&rx, 1);
        let generation = {
            let reg = locked(&r.registry);
            let pending = &reg.starting[&key];
            assert!(reg.exiting && pending.phase == StartPhase::Draining && pending.idle.is_none());
            assert!(pending.generation > target.generation && !reg.slots.contains_key(&key));
            pending.generation
        };
        assert!(!quit.is_finished());
        healthy(&peer, turn);
        release.send(()).unwrap();
        assert_eq!(command.join().unwrap().err(), Some(Error::ProjectBusy));
        assert!(events.try_iter().next().is_none());
        assert_eq!(quit.join().unwrap(), Ok(false));
        assert!(Instant::now() < deadline && began.elapsed() < process::REAP_LIMIT);
        old.gone(began, RETIRE);
        eprintln!(
            "Z60 reset={reset} cache_free=true revoked=1 cancelled_ms={} before_confirm_interrupts=0",
            began.elapsed().as_millis()
        );
        generation
    });
    let failed = wait(&r, key, Status::Failed);
    assert!(failed.pid.is_none() && failed.generation == generation && !failed.execution_ready);
    assert!(
        store
            .list_projects()
            .unwrap()
            .iter()
            .all(|row| row.closing.is_none())
    );
    let prepared = cache.read().unwrap().as_ref().unwrap().areas[&key]
        .clone()
        .unwrap();
    assert_eq!(failed.conversation_id, Some(prepared.queue_id));
    assert_eq!(prepared.queue_id == target.queue_id, reset);
    if reset {
        assert_eq!(prepared.context.generation, prior + 1);
    }
    assert!(!r.matches_history_view(target));
    healthy(&peer, turn);
    peer.live();
    let since = Instant::now();
    assert_eq!(
        r.settle_exit(&owner, &cache, |prompt| {
            assert!(matches!(prompt, ExitPrompt::Stop(_)));
            healthy(&peer, turn);
            true
        }),
        Ok(true)
    );
    peer.gone(since, RETIRE);
    assert_eq!(locked(&peer.slot).flushed, [1, 2, 0]);
    let q = store
        .session(key.0, Area::Parallel)
        .unwrap()
        .request_queue()
        .unwrap();
    assert!(
        q.results.len() == 1
            && q.results[0]["executionId"] == json!(turn.execution_id)
            && q.results[0]["status"] == "cancelled"
    );
    empty(&r, &store, cache.read().unwrap().as_ref().unwrap(), key);
}

#[test]
fn z60_switch_exit_revokes_grace_before_confirmation() {
    race(false);
}
#[test]
fn z60_reset_exit_revokes_grace_before_confirmation() {
    race(true);
}

#[test]
fn z60_normal_handoff_keeps_grace_and_newer_cache() {
    assert_eq!(process::IDLE_GRACE, Duration::from_millis(1200));
    assert_eq!(process::REAP_LIMIT, Duration::from_millis(1000));
    for (reset, early) in [(false, false), (true, true)] {
        let (_tmp, store, [p, other], startup) = setup();
        let r = controlled(slow_flush, 5);
        let key = (p.project_id, Area::Main);
        let mut old = Tree::start(&r, &store, &startup, key);
        let t = fifo::target(&r, &store, key);
        let prior = startup.areas[&key].as_ref().unwrap().context.generation;
        let cache = RwLock::new(Ok(startup));
        let op = operation(&store, key, reset);
        let (tx, events) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let other_key = (other.project_id, Area::Main);
        thread::scope(|scope| {
            let job = scope.spawn(|| {
                probe(Step::Grace, tx, gate);
                r.change_area(&store, &cache, t, op).unwrap()
            });
            reach(&events, Step::Grace);
            at_eof(&mut old);
            let unlocked = cache.try_write().is_ok();
            let generation = if unlocked {
                let generation = retained(&r, &store, &cache, t, reset, prior);
                cache
                    .write()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .areas
                    .insert(other_key, Err(Error::Io));
                assert!(r.change_area(&store, &cache, t, op).unwrap().is_err());
                Some(generation)
            } else {
                None
            };
            let began = Instant::now();
            release.send(()).unwrap();
            if early {
                old.leader.shutdown(std::net::Shutdown::Write).unwrap();
            }
            reach(&events, Step::Prepared);
            let elapsed = began.elapsed();
            let state = job.join().unwrap().unwrap();
            old.gone(began, RETIRE + process::IDLE_GRACE);
            eprintln!(
                "Z60 normal reset={reset} early={early} cache_free={unlocked} grace_ms={}",
                elapsed.as_millis()
            );
            if early {
                assert!(elapsed < process::REAP_LIMIT);
            } else {
                assert!(elapsed >= process::IDLE_GRACE && elapsed < process::IDLE_GRACE + RETIRE);
            }
            assert_eq!(Some(state.generation), generation);
            assert_eq!(ready(&r, key).generation, state.generation);
            assert_eq!(state.conversation_id == Some(t.queue_id), reset);
        });
        assert_eq!(
            cache.read().unwrap().as_ref().unwrap().areas[&other_key]
                .as_ref()
                .err(),
            Some(&Error::Io)
        );
        assert_eq!(r.states().len(), 1);
        assert!(r.shutdown());
    }
}

#[test]
fn z60_switch_and_reset_share_one_cache_and_one_deadline() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(slow_flush, 5);
    let keys = [Area::Main, Area::Parallel].map(|a| (p.project_id, a));
    let mut trees = keys.map(|key| Tree::start(&r, &store, &startup, key));
    let [main, peer] = keys.map(|key| fifo::target(&r, &store, key));
    let prior = startup.areas[&keys[1]].as_ref().unwrap().context.generation;
    let cache = RwLock::new(Ok(startup));
    let owner = Ok(store.clone());
    let rx = waits(&r);
    let reset = operation(&store, keys[1], true);
    let (a, events_a) = mpsc::channel();
    let (b, events_b) = mpsc::channel();
    let (release_a, gate_a) = mpsc::channel();
    let (release_b, gate_b) = mpsc::channel();
    thread::scope(|scope| {
        let first = scope.spawn(|| {
            probe(Step::Grace, a, gate_a);
            r.change_area(&store, &cache, main, AreaChange::Conversation(None))
                .unwrap()
        });
        reach(&events_a, Step::Grace);
        at_eof(&mut trees[0]);
        if cache.try_write().is_err() {
            release_a.send(()).unwrap();
            trees[0].leader.shutdown(std::net::Shutdown::Write).unwrap();
            first.join().unwrap().unwrap();
            panic!("second command blocked on the same cache");
        }
        retained(&r, &store, &cache, main, false, 0);
        let second = scope.spawn(|| {
            probe(Step::Grace, b, gate_b);
            r.change_area(&store, &cache, peer, reset).unwrap()
        });
        reach(&events_b, Step::Grace);
        at_eof(&mut trees[1]);
        retained(&r, &store, &cache, peer, true, prior);
        let begin = Instant::now();
        let quit = scope.spawn(|| r.settle_exit(&owner, &cache, |_| panic!("no active turns")));
        let deadline = owners(&rx, 2);
        {
            let reg = locked(&r.registry);
            assert!(
                reg.starting
                    .values()
                    .all(|p| p.phase == StartPhase::Draining && p.idle.is_none())
            );
        }
        release_a.send(()).unwrap();
        assert_eq!(first.join().unwrap().err(), Some(Error::ProjectBusy));
        assert_eq!(owners(&rx, 1), deadline);
        assert!(!quit.is_finished());
        ping(&mut trees[1].leader);
        release_b.send(()).unwrap();
        assert_eq!(second.join().unwrap().err(), Some(Error::ProjectBusy));
        assert_eq!(quit.join().unwrap(), Ok(true));
        assert!(Instant::now() < deadline);
        for tree in &mut trees {
            tree.gone(begin, RETIRE);
        }
        eprintln!(
            "Z60 both owners=2/1/0 elapsed_ms={} same_deadline=true",
            begin.elapsed().as_millis()
        );
    });
    for key in keys {
        empty(&r, &store, cache.read().unwrap().as_ref().unwrap(), key);
    }
}

#[test]
fn z60_disk_failure_does_not_revive_a_visible_predecessor() {
    for reset in [false, true] {
        let (_tmp, store, [p, _], startup) = setup();
        let r = controlled(fixture, 5);
        let key = (p.project_id, Area::Main);
        r.ensure(&store, &startup, key, None).unwrap();
        let t = fifo::target(&r, &store, key);
        let prior = startup.areas[&key].as_ref().unwrap().context.generation;
        let cache = RwLock::new(Ok(startup));
        let op = operation(&store, key, reset);
        let change = || r.change_area(&store, &cache, t, op).unwrap();
        let file = if reset {
            "main/context.json"
        } else {
            "conversations.json"
        };
        assert_eq!(failing(file, Fault::Replace, change), Error::Io);
        assert!(r.matches_history_view(t));
        assert_eq!(locked(&r.registry).starting.len(), 0);
        assert_eq!(ready(&r, key).generation, t.generation);
        assert_eq!(
            failing(file, Fault::Directory, change),
            Error::DurabilityUncertain
        );
        assert!(!r.matches_history_view(t));
        let disk = store.session(key.0, key.1).unwrap();
        let guard = cache.read().unwrap();
        let area = &guard.as_ref().unwrap().areas[&key];
        if reset {
            assert_eq!(disk.context().unwrap().generation, prior + 1);
            assert_eq!(area.as_ref().unwrap().context.generation, prior + 1);
            assert!(ready(&r, key).generation > t.generation);
        } else {
            assert_ne!(disk.queue().unwrap().queue_id, t.queue_id);
            assert_eq!(area.as_ref().err(), Some(&Error::DurabilityUncertain));
            let fresh = wait(&r, key, Status::Failed);
            assert!(fresh.generation > t.generation && fresh.pid.is_none());
        }
        drop(guard);
        assert!(change().is_err());
        assert!(r.shutdown());
    }
}
