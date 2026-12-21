//! A notification may have copied a failed slot just before an explicit
//! retry detached it. Exercise both reads on either side of a real rollback.
use super::*;
use crate::runtime::tests::reservations::image_probe;

fn unchanged(d: &Delivery, peer: QueueTarget) {
    assert!(d.r.matches_history_view(peer));
    empty(&d.store, (peer.project_id, peer.chat_area));
    assert!(d.q().submissions.is_empty());
    d.counts(0, 0);
}

fn picture_start(d: &Delivery) -> (TcpListener, mpsc::Receiver<images::Completion>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let config = Config {
        enabled: true,
        source: Source::Custom,
        base_url: format!("http://{}/v1", server.local_addr().unwrap()),
        model_id: "local-image".into(),
        auth_mode: Auth::None,
        ..Default::default()
    };
    let view = d
        .store
        .edit_images(
            Edit {
                expected_revision: Uuid::nil(),
                catalog_revision: None,
                key_action: KeyAction::Keep,
                config,
            },
            Some(None),
        )
        .unwrap();
    let rx = images::subscribe(&d.store);
    let (scope, id) = d.event.identity();
    let input = serde_json::from_value(
        json!({"prompt":"local shape","size":"512x512","output_format":"png"}),
    )
    .unwrap();
    images::generate(&d.store, scope, view.revision, None, id, input).unwrap();
    (server, rx)
}

fn saved(d: &Delivery) {
    let (scope, id) = d.event.identity();
    let rows = images::list(&d.store, scope).unwrap();
    assert!(rows.len() == 1 && rows[0].task_id == id && rows[0].images.len() == 1);
    let file = serde_json::from_value(json!(&rows[0].images[0])["id"].clone()).unwrap();
    let preview = images::preview(&d.store, scope, id, file).unwrap();
    assert!(
        preview["url"]
            == format!(
                "data:image/png;base64,{}",
                STANDARD.encode(attachments::pixel(80))
            )
    );
}

#[test]
fn z74_visible_switch_without_a_destination_consumes_live_completion_once() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let peer = fifo::target(r, store, (key.0, Area::Parallel));
    let (server, rx) = picture_start(&d);
    let prior = d.event.identity();
    let cache = std::sync::RwLock::new(Ok(std::mem::take(&mut d.startup)));
    // The worker really finishes *after* the visible directory change. No
    // completion is manufactured from a saved display record or on restart.
    let error = failing("conversations.json", Fault::Directory, || {
        r.change_area(store, &cache, d.t, AreaChange::Conversation(None))
            .unwrap()
    });
    assert_eq!(error, Error::DurabilityUncertain);
    let failed = wait(r, key, Status::Failed);
    assert!(
        failed.failure == Some(Failure::Preparation)
            && failed.conversation_id.is_none()
            && !failed.execution_ready
    );
    assert!(!locked(&r.registry).starting.contains_key(&key));
    assert_ne!(d.q().queue_id, d.t.queue_id);
    picture(&server, false);
    d.event = rx.recv_timeout(LIMIT).unwrap();
    assert!(d.event.identity() == prior && d.event.result.status == "succeeded");
    let mut backlog = Backlog::new(&d.event);
    let first = backlog.poll(r, store);
    let mut later = 0;
    for _ in 0..4 {
        later += usize::from(backlog.poll(r, store).is_some());
    }
    eprintln!(
        "Z74 failed first={first:?} later={later} waiting={} notices={}",
        backlog.pending.len(),
        backlog.failures
    );
    unchanged(&d, peer);
    assert_eq!(first, Some(Err(Error::ProjectBusy)));
    assert_eq!(later, 0);
    backlog.consumed(r, store, 1);
    let mut startup = cache.into_inner().unwrap().unwrap();
    assert_eq!(
        startup.areas[&key].as_ref().err(),
        Some(&Error::DurabilityUncertain)
    );
    startup.retry_failed(store, key.0, key.1).unwrap();
    let next = r
        .retry(store, &startup, key.0, key.1, failed.generation)
        .unwrap();
    let other = fifo::target(r, store, key);
    assert_eq!(next.generation, other.generation);
    assert_ne!(other.queue_id, d.t.queue_id);
    backlog.consumed(r, store, 1);
    r.change_conversation(store, &mut startup, other, Some(prior.0.queue_id))
        .unwrap();
    ready(r, key);
    backlog.consumed(r, store, 1);
    unchanged(&d, peer);
    saved(&d);
    assert!(r.shutdown());
    let again = controlled(fixture, 8);
    let cold = store.recover_open().unwrap();
    let fresh = images::subscribe(store);
    again.open(store, &cold, key.0);
    ready(&again, key);
    saved(&d);
    empty(store, key);
    assert!(matches!(fresh.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(again.shutdown());
    eprintln!("Z74 repaired failed notices=1 claims=0 bubbles=0 frames=0 images=1 posts=1 cold=0");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Race {
    Other,
    Same,
    Closing,
    Replacement,
    InFlight,
    Contended,
}

fn rollback(race: Race) {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let peer = fifo::target(r, store, (key.0, Area::Parallel));
    if race != Race::Same {
        r.change_conversation(store, &mut d.startup, d.t, None)
            .unwrap();
    }
    let b = fifo::target(r, store, key);
    assert_eq!(b.queue_id == d.t.queue_id, race == Race::Same);
    let old = d.slot();
    // Create a real failed pause publication without any user submission.
    let version = d.q().version;
    assert_eq!(
        failing("queue.json", Fault::QueueSyncThenRead, || r.change_queue(
            store,
            b,
            QueueAction::Pause { version }
        )),
        Error::DurabilityUncertain
    );
    let failed = wait(r, key, Status::Failed);
    assert!(
        failed.recovery_pending
            && failed.generation == b.generation
            && failed.conversation_id == Some(b.queue_id)
    );
    assert!(d.session().queue_pending().unwrap());
    let before = d.q().fingerprint().unwrap();
    let mut backlog = Backlog::new(&d.event);
    if race != Race::Same {
        backlog.waiting(r, store);
    }
    let retry = || {
        r.retry(store, &d.startup, key.0, key.1, b.generation)
            .unwrap()
    };
    let mut close = None;
    let observed = thread::scope(|threads| {
        let (tx, events) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let job = threads.spawn(|| {
            image_probe(tx, gate);
            backlog.poll(r, store)
        });
        assert_eq!(events.recv_timeout(LIMIT).unwrap(), Step::ImageCopied);
        let rolled = gated(
            Step::Recover,
            || {
                let mut result = None;
                inject("queue.json", Fault::Read, || result = Some(retry()));
                result.unwrap()
            },
            || {
                reserved(r, key, StartPhase::Recover);
                assert!(locked(&old).retiring);
                release.send(()).unwrap();
                assert_eq!(events.recv_timeout(LIMIT).unwrap(), Step::ImageRetired);
                assert!(old.try_lock().is_ok());
                assert!(r.registry.try_lock().is_ok());
                if race == Race::InFlight {
                    release.send(()).unwrap();
                    // The notification must finish before recovery is released.
                    assert!(matches!(
                        events.recv_timeout(LIMIT),
                        Err(mpsc::RecvTimeoutError::Disconnected)
                    ));
                }
            },
        );
        assert!(rolled.recovery_pending && rolled.generation == b.generation);
        assert!(Arc::ptr_eq(&old, &d.slot()) && !locked(&old).retiring);
        assert!(d.session().queue_pending().unwrap() && d.q().fingerprint().unwrap() == before);
        if matches!(race, Race::Replacement | Race::Closing) {
            let new = retry();
            assert!(new.generation > b.generation);
            ready(r, key);
            assert!(!Arc::ptr_eq(&old, &d.slot()));
            if race == Race::Closing {
                close = Some(r.begin_close(store, key.0, CloseKind::Close).unwrap());
            }
        }
        if race == Race::Contended {
            let held = locked(&old);
            release.send(()).unwrap();
            // Must finish this poll while the restored slot is still held.
            let result = events.recv_timeout(LIMIT);
            drop(held);
            assert!(matches!(result, Err(mpsc::RecvTimeoutError::Disconnected)));
        } else if race != Race::InFlight {
            release.send(()).unwrap();
        }
        let observed = job.join().unwrap();
        assert!(events.try_iter().next().is_none());
        observed
    });
    if let Some(plan) = close {
        r.cancel_close(store, key.0, plan.intent.token).unwrap();
    }
    unchanged(&d, peer);
    let terminal = matches!(race, Race::Same | Race::Closing);
    eprintln!(
        "Z74 rollback {race:?} result={observed:?} waiting={} notices={} claims=0 bubbles=0 frames=0",
        backlog.pending.len(),
        backlog.failures
    );
    if terminal {
        assert_eq!(observed, Some(Err(Error::ProjectBusy)));
        backlog.consumed(r, store, 1);
    } else {
        assert_eq!(observed, Some(Ok(false)));
        for _ in 0..3 {
            backlog.waiting(r, store);
        }
    }
    if !matches!(race, Race::Replacement | Race::Closing) {
        let next = gated(Step::Attached, retry, || {
            reserved(r, key, StartPhase::Spawn);
            if terminal {
                backlog.consumed(r, store, 1);
            } else {
                backlog.waiting(r, store);
            }
        });
        assert!(next.generation > b.generation);
    }
    let current = fifo::target(r, store, key);
    assert_eq!(current.queue_id, b.queue_id);
    assert!(d.q().fingerprint().unwrap() == before && !d.session().queue_pending().unwrap());
    unchanged(&d, peer);
    if race != Race::Same {
        gated(
            Step::Prepared,
            || r.change_conversation(store, &mut d.startup, current, Some(d.t.queue_id)),
            || {
                reserved(r, key, StartPhase::Prepare);
                if terminal {
                    backlog.consumed(r, store, 1);
                } else {
                    backlog.waiting(r, store);
                }
            },
        )
        .unwrap();
    }
    if terminal {
        ready(r, key);
        backlog.consumed(r, store, 1);
        unchanged(&d, peer);
    } else {
        deliver_once(&d, &mut backlog);
        for _ in 0..3 {
            backlog.consumed(r, store, 0);
        }
        assert!(r.matches_history_view(peer));
        eprintln!("Z74 return {race:?} claims=1 bubbles=1 frames=1 notices=0 duplicate=0 peer=0");
    }
    assert!(r.shutdown());
}

#[test]
fn z74_other_failed_conversation_rolled_back_after_copy() {
    rollback(Race::Other)
}
#[test]
fn z74_same_failed_target_after_rollback_is_not_a_wait() {
    rollback(Race::Same)
}
#[test]
fn z74_close_after_rollback_wins_over_another_conversation() {
    rollback(Race::Closing)
}
#[test]
fn z74_republished_after_rollback_waits_for_fresh_poll() {
    rollback(Race::Replacement)
}
#[test]
fn z74_recovery_still_in_flight_keeps_the_unattempted_event() {
    rollback(Race::InFlight)
}

#[test]
fn z74_retirement_recheck_never_waits_on_the_restored_writer() {
    rollback(Race::Contended)
}

#[test]
fn z74_copied_slot_then_unconfirmed_switch_does_not_wait_for_an_unknown_chat() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let peer = fifo::target(r, store, (key.0, Area::Parallel));
    let old = d.slot();
    let mut backlog = Backlog::new(&d.event);
    let observed = gated(
        Step::ImageCopied,
        || backlog.poll(r, store),
        || {
            assert_eq!(
                failing("conversations.json", Fault::Directory, || r
                    .change_conversation(store, &mut d.startup, d.t, None)),
                Error::DurabilityUncertain
            );
            let state = wait(r, key, Status::Failed);
            assert!(state.conversation_id.is_none() && locked(&old).retiring);
        },
    );
    unchanged(&d, peer);
    eprintln!(
        "Z74 copied unknown result={observed:?} notices={} waiting={}",
        backlog.failures,
        backlog.pending.len()
    );
    assert_eq!(observed, Some(Err(Error::ProjectBusy)));
    backlog.consumed(r, store, 1);
    assert!(r.shutdown());
}

#[test]
fn z74_copied_slot_then_committed_reset_with_failed_start_rejects_old_scope() {
    let mut d = Delivery::start(|plan| {
        if plan.profile.join("reject-next").is_file() {
            return Err(Failure::Spawn);
        }
        fixture(plan)
    });
    let (r, store, key) = (&d.r, &d.store, d.key);
    let peer = fifo::target(r, store, (key.0, Area::Parallel));
    let path = profile(store, key).join("reject-next");
    fs::write(&path, []).unwrap();
    let mut backlog = Backlog::new(&d.event);
    let v = d.q().version;
    let cache = std::sync::RwLock::new(Ok(std::mem::take(&mut d.startup)));
    let observed = gated(
        Step::ImageCopied,
        || backlog.poll(r, store),
        || {
            assert_eq!(
                r.reset_area(store, &cache, d.t, v).unwrap().err(),
                Some(ResetError::Committed(Error::Io))
            );
        },
    );
    let failed = wait(r, key, Status::Failed);
    assert!(failed.failure == Some(Failure::Spawn) && failed.conversation_id == Some(d.t.queue_id));
    assert_eq!(
        failed.context_generation,
        d.event.result.scope.context_generation + 1
    );
    unchanged(&d, peer);
    eprintln!(
        "Z74 copied reset result={observed:?} notices={} waiting={}",
        backlog.failures,
        backlog.pending.len()
    );
    assert_eq!(observed, Some(Err(Error::StaleRevision)));
    backlog.consumed(r, store, 1);
    fs::remove_file(path).unwrap();
    let startup = cache.into_inner().unwrap().unwrap();
    let next = r
        .retry(store, &startup, key.0, key.1, failed.generation)
        .unwrap();
    assert_eq!(ready(r, key).generation, next.generation);
    assert_eq!(next.context_generation, failed.context_generation);
    backlog.consumed(r, store, 1);
    unchanged(&d, peer);
    assert!(r.shutdown());
}

#[test]
fn z77_reset_stale_completion_and_current_completion_do_not_share_a_claim() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let peer = fifo::target(r, store, (key.0, Area::Parallel));
    let mut stale = Backlog::new(&d.event);
    let cache = std::sync::RwLock::new(Ok(std::mem::take(&mut d.startup)));
    let v = d.q().version;
    let state = gated(
        Step::Attached,
        || r.reset_area(store, &cache, d.t, v),
        || {
            reserved(r, key, StartPhase::Spawn);
            stale.waiting(r, store);
            unchanged(&d, peer);
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        state.context_generation,
        d.event.result.scope.context_generation + 1
    );
    assert_eq!(ready(r, key).generation, state.generation);
    assert_eq!(stale.poll(r, store), Some(Err(Error::StaleRevision)));
    stale.consumed(r, store, 1);
    unchanged(&d, peer);
    let old = std::mem::replace(
        &mut d.event,
        failed_completion(images::Scope::current(store, key.0, key.1).unwrap()),
    );
    let mut fresh = Backlog::new(&d.event);
    deliver_once(&d, &mut fresh);
    let saved = d.q().fingerprint().unwrap();
    assert_eq!(r.deliver_image(store, &old), Err(Error::StaleRevision));
    assert!(saved == d.q().fingerprint().unwrap());
    fresh.consumed(r, store, 0);
    d.counts(1, 1);
    assert!(r.matches_history_view(peer));
    assert!(r.shutdown());
    eprintln!("Z77 images stale=1 fresh=1 notices=1 claims=1 bubbles=1 frames=1 duplicate=0");
}

#[test]
fn z74_published_start_waits_only_for_its_own_context() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let peer = fifo::target(r, store, (key.0, Area::Parallel));
    fs::write(profile(store, key).join("silent"), []).unwrap();
    let mut stale = Backlog::new(&d.event);
    let v = d.q().version;
    let started = gated(
        Step::Attached,
        || r.reset_context(store, &mut d.startup, d.t, v),
        || {
            reserved(r, key, StartPhase::Spawn);
            stale.waiting(r, store);
        },
    )
    .unwrap();
    let slot = d.slot();
    assert_eq!(locked(&slot).state.status, Status::Starting);
    assert_eq!(
        started.context_generation,
        d.event.result.scope.context_generation + 1
    );
    let new = failed_completion(images::Scope::current(store, key.0, key.1).unwrap());
    let mut fresh = Backlog::new(&new);
    for _ in 0..3 {
        fresh.waiting(r, store);
    }
    let observed = stale.poll(r, store);
    unchanged(&d, peer);
    eprintln!(
        "Z74 starting stale={observed:?} notices={} fresh={} claims=0",
        stale.failures,
        fresh.pending.len()
    );
    assert_eq!(observed, Some(Err(Error::StaleRevision)));
    stale.consumed(r, store, 1);
    locked(&slot).fail(Failure::Exited);
    assert_eq!(fresh.poll(r, store), Some(Err(Error::ProjectBusy)));
    fresh.consumed(r, store, 1);
    assert!(r.shutdown());
}
