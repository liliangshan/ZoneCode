//! Pause a real switch, retry or notification before the first claim. The
//! dispatcher owns the event; neither a retry nor a reader can recreate it.
use super::*;
use crate::runtime::tests::reservations::{Step, probe};
use crate::storage::CloseKind;
use std::collections::VecDeque;

mod rollback;

const LIMIT: Duration = Duration::from_secs(4);

// Keep the observation channel alive through the last start step. On panic,
// release the barrier before the scoped thread is joined.
fn gated<T: Send>(point: Step, work: impl FnOnce() -> T + Send, during: impl FnOnce()) -> T {
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    thread::scope(|threads| {
        let job = threads.spawn(move || {
            probe(point, tx, gate);
            work()
        });
        while events.recv_timeout(LIMIT).unwrap() != point {}
        let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(during));
        release.send(()).unwrap();
        let value = job.join().unwrap();
        if let Err(error) = checked {
            std::panic::resume_unwind(error);
        }
        value
    })
}

struct Backlog<'a> {
    pending: VecDeque<&'a images::Completion>,
    failures: usize,
}

impl<'a> Backlog<'a> {
    fn new(event: &'a images::Completion) -> Self {
        Self {
            pending: VecDeque::from([event]),
            failures: 0,
        }
    }

    fn poll(&mut self, r: &Runtimes, store: &Store) -> Option<crate::storage::Result<bool>> {
        let mut observed = None;
        self.pending.retain(|event| {
            let result = r.deliver_image(store, event);
            observed = Some(result);
            keep_image(result, || self.failures += 1)
        });
        observed
    }

    fn waiting(&mut self, r: &Runtimes, store: &Store) {
        let result = self.poll(r, store);
        eprintln!(
            "Z55 wait={result:?} pending={} failures={}",
            self.pending.len(),
            self.failures
        );
        assert_eq!(result, Some(Ok(false)));
        assert_eq!((self.pending.len(), self.failures), (1, 0));
    }

    fn consumed(&mut self, r: &Runtimes, store: &Store, failures: usize) {
        assert_eq!(self.poll(r, store), None);
        assert_eq!((self.pending.len(), self.failures), (0, failures));
    }
}

fn empty(store: &Store, key: Key) {
    let q = store
        .session(key.0, key.1)
        .unwrap()
        .request_queue()
        .unwrap();
    assert!(
        q.items.is_empty() && q.submissions.is_empty() && q.results.is_empty() && q.head.is_none()
    );
    assert!(store.history(key.0, key.1).unwrap().is_empty());
    assert!(!profile(store, key).join("received.jsonl").exists());
}

fn reserved(r: &Runtimes, key: Key, phase: StartPhase) {
    let registry = locked(&r.registry);
    assert!(!registry.slots.contains_key(&key) && registry.starting[&key].phase == phase);
}

fn deliver_once(d: &Delivery, backlog: &mut Backlog<'_>) {
    let current = fifo::target(&d.r, &d.store, d.key);
    assert!(current.generation > d.t.generation && current.queue_id == d.t.queue_id);
    empty(&d.store, d.key);
    let before = d.q().version;
    let slot = d.slot();
    let (release, gate) = mpsc::channel();
    locked(&slot).write_gate = Some(gate);
    assert_eq!(backlog.poll(&d.r, &d.store), Some(Ok(true)));
    backlog.consumed(&d.r, &d.store, 0);
    let claim = d.session().request_queue().unwrap();
    assert_eq!(claim.version, before + 1);
    assert_eq!(claim.submissions.len(), 1);
    assert_eq!(claim.items.len(), 1);
    let id = json!(d.event.identity().1);
    assert!(claim.items[0]["imageTaskId"] == id && claim.submissions[0]["imageTaskId"] == id);
    assert_eq!(claim.items[0]["phase"], "claimed");
    {
        let area = locked(&slot);
        assert!(area.writing.is_some() && area.current.is_some());
        assert_eq!(
            claim.submissions[0]["execution"],
            json!(area.state.execution)
        );
    }
    release.send(()).unwrap();
    let q = fifo::saved(&d.store, current, |q| q.results.len() == 1);
    assert_eq!(q.results[0]["executionId"], claim.items[0]["executionId"]);
    assert_eq!(
        wait(&d.r, d.key, Status::Idle).outcome,
        Some(TurnOutcome::Succeeded)
    );
    assert_eq!(locked(&slot).flushed[0], 1);
    assert_eq!(q.submissions.len(), 1);
    d.counts(1, 1);
    empty(&d.store, (d.key.0, Area::Parallel));
    // Synthetic duplicate after settlement is consumed without publishing again.
    assert_eq!(d.deliver(), Ok(true));
    assert!(q.fingerprint().unwrap() == d.q().fingerprint().unwrap());
    d.counts(1, 1);
}

#[test]
fn z55_switch_away_and_return_only_to_original_chat() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let mut backlog = Backlog::new(&d.event);
    let b = gated(
        Step::Retire,
        || r.change_conversation(store, &mut d.startup, d.t, None),
        || {
            reserved(r, key, StartPhase::Retire);
            backlog.waiting(r, store);
            empty(store, key);
        },
    )
    .unwrap();
    let other = fifo::target(r, store, key);
    assert_eq!(b.conversation_id, Some(other.queue_id));
    assert_ne!(other.queue_id, d.t.queue_id);
    backlog.waiting(r, store);
    empty(store, key);
    gated(
        Step::Grace,
        || r.change_conversation(store, &mut d.startup, other, Some(d.t.queue_id)),
        || {
            reserved(r, key, StartPhase::Retire);
            backlog.waiting(r, store);
            empty(store, key);
        },
    )
    .unwrap();
    deliver_once(&d, &mut backlog);
}

#[test]
fn z55_worker_finishes_in_b_then_waits_for_a() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let pictures = TcpListener::bind("127.0.0.1:0").unwrap();
    pictures.set_nonblocking(true).unwrap();
    let view = store
        .edit_images(
            Edit {
                expected_revision: Uuid::nil(),
                catalog_revision: None,
                key_action: KeyAction::Keep,
                config: Config {
                    enabled: true,
                    source: Source::Custom,
                    base_url: format!("http://{}/v1", pictures.local_addr().unwrap()),
                    model_id: "local-image".into(),
                    auth_mode: Auth::None,
                    ..Default::default()
                },
            },
            Some(None),
        )
        .unwrap();
    let rx = images::subscribe(store);
    let (original, id) = d.event.identity();
    let input = serde_json::from_value(
        json!({"prompt":"local shape","size":"512x512","output_format":"png"}),
    )
    .unwrap();
    images::generate(store, original, view.revision, None, id, input).unwrap();
    r.change_conversation(store, &mut d.startup, d.t, None)
        .unwrap();
    let b = fifo::target(r, store, key);
    picture(&pictures, false);
    d.event = rx.recv_timeout(LIMIT).unwrap();
    assert!(d.event.identity() == (original, id) && d.event.result.status == "succeeded");
    let mut backlog = Backlog::new(&d.event);
    backlog.waiting(r, store);
    empty(store, key);
    gated(
        Step::Attached,
        || r.change_conversation(store, &mut d.startup, b, Some(original.queue_id)),
        || {
            reserved(r, key, StartPhase::Spawn);
            backlog.waiting(r, store);
            empty(store, key);
        },
    )
    .unwrap();
    let saved = || {
        let rows = images::list(store, original).unwrap();
        assert!(rows.len() == 1 && rows[0].task_id == id && rows[0].images.len() == 1);
        let file = serde_json::from_value(json!(&rows[0].images[0])["id"].clone()).unwrap();
        let preview = images::preview(store, original, id, file).unwrap();
        let expected = format!(
            "data:image/png;base64,{}",
            STANDARD.encode(attachments::pixel(80))
        );
        assert!(preview["url"] == expected);
    };
    saved();
    deliver_once(&d, &mut backlog);
    saved();
    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert_eq!(
        pictures.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn z55_retry_waits_through_recovery_and_prepare() {
    for (point, phase) in [
        (Step::Recover, StartPhase::Recover),
        (Step::Prepared, StartPhase::Prepare),
    ] {
        let d = Delivery::new();
        locked(&d.slot()).fail(Failure::Exited);
        let mut backlog = Backlog::new(&d.event);
        let next = gated(
            point,
            || d.retry(),
            || {
                reserved(&d.r, d.key, phase);
                backlog.waiting(&d.r, &d.store);
                empty(&d.store, d.key);
            },
        );
        assert!(next.generation > d.t.generation);
        deliver_once(&d, &mut backlog);
    }
}

#[test]
fn z55_copied_slot_retires_before_claim() {
    for already_published in [false, true] {
        let mut d = Delivery::new();
        let (r, store, key) = (&d.r, &d.store, d.key);
        let old = d.slot();
        let mut backlog = Backlog::new(&d.event);
        thread::scope(|threads| {
            let (tx, events) = mpsc::channel();
            let (release, gate) = mpsc::channel();
            let poll = threads.spawn(|| {
                probe(Step::ImageCopied, tx, gate);
                backlog.poll(r, store)
            });
            assert_eq!(events.recv_timeout(LIMIT).unwrap(), Step::ImageCopied);
            let finish = || {
                assert!(locked(&old).retiring);
                release.send(()).unwrap();
                let result = poll.join().unwrap();
                assert_eq!(result, Some(Ok(false)));
                empty(store, key);
            };
            let mut change = || r.change_conversation(store, &mut d.startup, d.t, None);
            if already_published {
                change().unwrap();
                ready(r, key);
                finish();
            } else {
                gated(Step::Retire, change, || {
                    reserved(r, key, StartPhase::Retire);
                    finish();
                })
                .unwrap();
            }
        });
        let b = fifo::target(r, store, key);
        backlog.waiting(r, store);
        r.change_conversation(store, &mut d.startup, b, Some(d.t.queue_id))
            .unwrap();
        deliver_once(&d, &mut backlog);
    }
}

#[test]
fn z55_copied_slot_does_not_dispatch_on_ready_replacement() {
    let d = Delivery::new();
    let old = d.slot();
    let mut backlog = Backlog::new(&d.event);
    let observed = gated(
        Step::ImageCopied,
        || backlog.poll(&d.r, &d.store),
        || {
            locked(&old).fail(Failure::Exited);
            let next = d.retry();
            assert!(locked(&old).retiring && next.generation > d.t.generation);
            assert_eq!(ready(&d.r, d.key).conversation_id, Some(d.t.queue_id));
        },
    );
    // Even an idle replacement with the same destination needs its own poll.
    assert_eq!(observed, Some(Ok(false)));
    assert_eq!((backlog.pending.len(), backlog.failures), (1, 0));
    assert_eq!(locked(&old).flushed[0], 0);
    deliver_once(&d, &mut backlog);
}

#[test]
fn z55_reset_rejects_old_context_once() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let mut backlog = Backlog::new(&d.event);
    let version = d.q().version;
    gated(
        Step::Retire,
        || r.reset_context(store, &mut d.startup, d.t, version),
        || {
            reserved(r, key, StartPhase::Retire);
            backlog.waiting(r, store);
        },
    )
    .unwrap();
    let state = ready(r, key);
    assert_eq!(state.conversation_id, Some(d.t.queue_id));
    assert_ne!(
        state.context_generation,
        d.event.identity().0.context_generation
    );
    assert_eq!(backlog.poll(r, store), Some(Err(Error::StaleRevision)));
    backlog.consumed(r, store, 1);
    empty(store, key);
}

#[test]
fn z55_revoked_start_never_waits_after_exit_timeout() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let mut backlog = Backlog::new(&d.event);
    let result = gated(
        Step::Attached,
        || r.change_conversation(store, &mut d.startup, d.t, None),
        || {
            reserved(r, key, StartPhase::Spawn);
            assert!(matches!(r.begin_exit(store), Err(Error::ProjectBusy)));
            reserved(r, key, StartPhase::Draining);
            assert!(!locked(&r.registry).exiting);
            assert_eq!(backlog.poll(r, store), Some(Err(Error::ProjectBusy)));
            backlog.consumed(r, store, 1);
        },
    );
    assert!(matches!(result, Err(Error::ProjectBusy)));
    assert_eq!(wait(r, key, Status::Failed).pid, None);
    backlog.consumed(r, store, 1);
    empty(store, key);
    assert!(r.shutdown());
}

#[test]
fn z55_close_exit_and_missing_slot_consume_only_once() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    let mut closing = Backlog::new(&d.event);
    let plan = r.begin_close(store, key.0, CloseKind::Close).unwrap();
    assert_eq!(closing.poll(r, store), Some(Err(Error::ProjectBusy)));
    r.cancel_close(store, key.0, plan.intent.token).unwrap();
    closing.consumed(r, store, 1);
    let other = failed_completion(d.event.result.scope);
    let mut exiting = Backlog::new(&other);
    let plans = r.begin_exit(store).unwrap();
    assert_eq!(exiting.poll(r, store), Some(Err(Error::ProjectBusy)));
    r.resolve_exit(store, &mut d.startup, &plans, false)
        .unwrap();
    exiting.consumed(r, store, 1);
    empty(store, key);
    let absent = controlled(fixture, 8);
    let mut missing = Backlog::new(&d.event);
    assert_eq!(
        missing.poll(&absent, store),
        Some(Err(Error::UnknownProject))
    );
    missing.consumed(&absent, store, 1);
    assert!(r.shutdown());
    let mut closed = Backlog::new(&other);
    assert_eq!(closed.poll(r, store), Some(Err(Error::ProjectBusy)));
    closed.consumed(r, store, 1);
    empty(store, key);
}

#[test]
fn z55_copied_other_chat_cannot_outlive_close() {
    let mut d = Delivery::new();
    let (r, store, key) = (&d.r, &d.store, d.key);
    r.change_conversation(store, &mut d.startup, d.t, None)
        .unwrap();
    let b = fifo::target(r, store, key);
    let mut backlog = Backlog::new(&d.event);
    let mut plan = None;
    let observed = gated(
        Step::ImageCopied,
        || backlog.poll(r, store),
        || plan = Some(r.begin_close(store, key.0, CloseKind::Close).unwrap()),
    );
    r.cancel_close(store, key.0, plan.unwrap().intent.token)
        .unwrap();
    assert_eq!(observed, Some(Err(Error::ProjectBusy)));
    r.change_conversation(store, &mut d.startup, b, Some(d.t.queue_id))
        .unwrap();
    ready(r, key);
    backlog.consumed(r, store, 1);
    empty(store, key);
}

#[test]
fn z55_claim_failure_is_not_a_pending_notification() {
    let d = Delivery::new();
    let mut backlog = Backlog::new(&d.event);
    inject(QUEUE, Fault::Directory, || {
        assert_eq!(
            backlog.poll(&d.r, &d.store),
            Some(Err(Error::DurabilityUncertain))
        );
    });
    d.held(true);
    backlog.consumed(&d.r, &d.store, 1);
    let claim = d.q();
    assert_eq!(claim.submissions.len(), 1);
    let before = claim.items[0]["executionId"].clone();
    gated(
        Step::Recover,
        || d.retry(),
        || {
            reserved(&d.r, d.key, StartPhase::Recover);
            backlog.consumed(&d.r, &d.store, 1);
        },
    );
    ready(&d.r, d.key);
    backlog.consumed(&d.r, &d.store, 1);
    let q = d.q();
    assert_eq!(q.items[0]["executionId"], before);
    assert!(q.items[0]["state"] == "unknown" && q.submissions.len() == 1 && q.results.is_empty());
    d.counts(0, 0);
    assert!(d.r.shutdown());
    let again = controlled(fixture, 8);
    let startup = d.store.recover_open().unwrap();
    again.open(&d.store, &startup, d.key.0);
    ready(&again, d.key);
    backlog.consumed(&again, &d.store, 1);
    assert!(d.q().fingerprint().unwrap() == q.fingerprint().unwrap());
    d.counts(0, 0);
}

#[test]
fn z69_pending_image_at_attached_start_with_and_without_exit() {
    for exit in [false, true] {
        let d = Delivery::new();
        let mut backlog = Backlog::new(&d.event);
        let (r, store, key) = (&d.r, &d.store, d.key);
        locked(&d.slot()).fail(Failure::Exited);
        let next = gated(
            Step::Attached,
            || r.retry(store, &d.startup, key.0, key.1, d.t.generation),
            || {
                reserved(r, key, StartPhase::Spawn);
                backlog.waiting(r, store);
                empty(store, key);
                if exit {
                    assert!(matches!(r.begin_exit(store), Err(Error::ProjectBusy)));
                    reserved(r, key, StartPhase::Draining);
                    assert_eq!(backlog.poll(r, store), Some(Err(Error::ProjectBusy)));
                }
            },
        );
        if exit {
            assert!(next.is_none_or(|state| !state.execution_ready));
            assert!(wait(r, key, Status::Failed).pid.is_none());
            empty(store, key);
            d.counts(0, 0);
        } else {
            assert_eq!(next.unwrap().generation, ready(r, key).generation);
            deliver_once(&d, &mut backlog);
        }
        assert!(r.shutdown());
        backlog.consumed(r, store, usize::from(exit));
        let registry = locked(&r.registry);
        assert!(registry.starting.is_empty() && registry.reap_retry.is_empty());
        eprintln!(
            "Z69 image exit={exit} claims={} pending=0 handles=0",
            usize::from(!exit)
        );
    }
}
