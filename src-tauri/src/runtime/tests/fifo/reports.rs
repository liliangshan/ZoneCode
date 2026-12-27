//! Real native settlements and reconnects, with the Go adapter supplying only loopback transport.
use super::reconnect::Wire;
use super::*;
use crate::remote::{Action, Office, registration::Registration};
use crate::runtime::shared::{Access, Lease, Origin, Photos, Until};
use crate::storage::tests::{Fault, failing};
use tokio::time::timeout;

/// A single authenticated host, with no dependency on a mounted chat view or a viewer read.
struct Owner<'a> {
    reg: Registration,
    wire: Wire,
    socket: Uuid,
    office: &'a Office,
    store: &'a Store,
    runtime: &'a Runtimes,
}

impl Owner<'_> {
    /// Advertise the actual slot and wait for this socket's matching controller registration.
    fn register(&mut self, target: QueueTarget) -> Value {
        let frame = self
            .reg
            .status(self.socket, self.store, self.runtime, target, true)
            .unwrap();
        let reply = self.wire.status(&frame);
        assert_eq!(
            self.reg.registered(self.socket, &reply),
            Ok(target.chat_area)
        );
        frame
    }

    /// Queue explicitly shared desktop text through the normal submission and idempotency index.
    async fn submit(&self, target: QueueTarget, text: &str) -> Value {
        let request = input(self.store, target, text);
        self.reg
            .submit_shared_desktop(self.office, self.store, self.runtime, target, request)
            .await
            .unwrap()["receipt"]["itemId"]
            .clone()
    }

    /// Consume the outgoing socket branch with a deadline shorter than its retry interval.
    async fn next(&mut self) -> Value {
        timeout(
            Duration::from_secs(3),
            self.reg
                .next_report(self.socket, self.office, self.store, self.runtime),
        )
        .await
        .expect("no report wake after settlement")
        .unwrap()
    }

    /// Check that the stored report already exists when handing this frame to the controller.
    fn deliver(
        &mut self,
        frame: &Value,
        target: QueueTarget,
        item: &Value,
        expected: &str,
    ) -> Vec<u8> {
        assert_eq!(frame["type"], "queue.ended");
        assert_eq!(frame["itemId"], *item);
        assert_eq!(frame["status"], expected);
        assert_eq!(frame["chatArea"], target.chat_area.name());
        assert_ne!(frame["queueId"], target.queue_id.to_string());
        let events = self
            .store
            .pending_reports(target.project_id, target.chat_area)
            .unwrap();
        assert!(events.iter().any(|event| {
            event.execution_id == frame["runId"]
                && event.envelope["status"] == expected
                && event.envelope["itemId"] == *item
                && event.envelope["occurredAt"] == frame["occurredAt"]
        }));
        self.wire.status(frame)
    }

    /// Every delivery, including malformed and delayed receipts, enters the same owner handler.
    async fn ack(&mut self, raw: &[u8], accepted: bool) {
        let result = self
            .reg
            .handle(self.socket, self.office, self.store, self.runtime, raw)
            .await;
        if accepted {
            assert!(matches!(result, Ok(None)));
        } else {
            assert!(result.is_err());
        }
    }

    /// Send a single durable result and confirm that the original general queue version is intact.
    async fn settle(&mut self, target: QueueTarget, item: &Value, outcome: &str) {
        let frame = self.next().await;
        let raw = self.deliver(&frame, target, item, outcome);
        let session = self
            .store
            .session(target.project_id, target.chat_area)
            .unwrap();
        let before = session.queue().unwrap();
        self.ack(&raw, true).await;
        let after = session.queue().unwrap();
        assert_eq!(after.version, before.version);
        assert_eq!(after.results, before.results);
        assert_eq!(after.items, before.items);
        assert_eq!(
            after.pending_reports.len() + 1,
            before.pending_reports.len()
        );
    }
}

/// Wait for the confirmed write of the requested head, not just a transient busy indicator.
fn active(store: &Store, target: QueueTarget, item: &Value) -> Execution {
    let q = saved(store, target, |q| {
        q.items.first().is_some_and(|row| {
            row["itemId"] == *item && row["state"] == "running" && row["phase"] == "written"
        })
    });
    let record = q.submissions.iter().find(|s| s["itemId"] == *item).unwrap();
    serde_json::from_value(record["execution"].clone()).unwrap()
}

/// Exercise a continuous queue, an independent area, failure, receipt loss and an unconfirmed exit.
/// All transport ACKs originate from the real controller, never a synthesized successful receipt.
#[tokio::test]
#[ignore = "requires npm run test:queue-reports with the disposable Go controller"]
async fn controller_receipts() {
    let port = std::env::var("ZONECODE_OFFICE_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let (_tmp, store, [p, _], startup) = setup();
    let id = p.project_id;
    let office = Office::isolated_registration(port);
    let list = office
        .act(
            &store,
            office.snapshot().await.revision(),
            Action::Refresh {},
        )
        .await;
    office
        .act(
            &store,
            list.revision(),
            Action::Authorize {
                project_id: id,
                name: "a".into(),
            },
        )
        .await;
    let reg = office.registration(&store, id).await.unwrap();
    let r = controlled(fixture, 12);
    r.open(&store, &startup, id);
    let key = (id, Area::Main);
    let main = target(&r, &store, key);
    let parallel = target(&r, &store, (id, Area::Parallel));
    let session = store.session(id, Area::Main).unwrap();
    let mut wire = Wire::connect();
    let socket = wire.open(&reg, &office).await;
    let mut host = Owner {
        reg,
        wire,
        socket,
        office: &office,
        store: &store,
        runtime: &r,
    };
    host.register(main);
    host.register(parallel);
    let a = host.submit(main, "A").await;
    let b = host.submit(main, "finish").await;
    let c = host.submit(main, "hold").await;
    let first_owner = active(&store, main, &a);
    // Start waiting with an empty outbox. The real commit, not a poll or the next heartbeat,
    // wakes the sender even though the child deliberately repeats its A terminal frame.
    let (first, ()) = tokio::join!(host.next(), async {
        tokio::task::yield_now().await;
        answer(&r, first_owner);
    });
    assert_eq!(first["runId"], json!(first_owner.execution_id));
    let b_owner = active(&store, main, &b);
    assert_eq!(host.register(main)["runId"], json!(b_owner.execution_id));
    let first_ack = host.deliver(&first, main, &a, "succeeded");
    let before = session.queue().unwrap();
    assert_eq!(before.pending_reports.len(), 1);
    let ack: Value = serde_json::from_slice(&first_ack).unwrap();
    // Reject one missing or wrong field at a time, including a legacy receipt and wrong result.
    for field in [
        "type",
        "computerId",
        "workspacePath",
        "chatArea",
        "conversationId",
        "target",
        "targetVersion",
        "epoch",
        "bindingId",
        "ownerRevision",
        "mountId",
        "queueId",
        "itemId",
        "runId",
        "status",
    ] {
        let mut wrong = ack.clone();
        wrong[field] = match field {
            "type" => json!("run.saved"),
            "chatArea" => json!("parallel"),
            "targetVersion" | "ownerRevision" => json!(2),
            "mountId" => json!("9"),
            "status" => json!("failed"),
            "runId" => json!(b_owner.execution_id),
            _ => json!("different"),
        };
        host.ack(&serde_json::to_vec(&wrong).unwrap(), false).await;
        wrong.as_object_mut().unwrap().remove(field);
        host.ack(&serde_json::to_vec(&wrong).unwrap(), false).await;
    }
    assert_eq!(
        session.queue().unwrap().pending_reports,
        before.pending_reports
    );
    // A's unacknowledged report must not block B or C. Confirm B before A.
    assert_eq!(
        r.stop_execution(b_owner).await,
        Some(TurnOutcome::Succeeded)
    );
    let c_owner = active(&store, main, &c);
    assert_eq!(host.register(main)["runId"], json!(c_owner.execution_id));
    host.settle(main, &b, "succeeded").await;
    assert_eq!(
        session.queue().unwrap().pending_reports,
        before.pending_reports
    );
    let live = session.queue().unwrap();
    host.ack(&first_ack, true).await;
    host.ack(&first_ack, false).await;
    let later = session.queue().unwrap();
    assert!(later.pending_reports.is_empty());
    assert_eq!(later.version, live.version);
    assert_eq!(later.items, live.items);
    assert_eq!(active(&store, main, &c), c_owner);
    // The Go adapter disables its loopback push channel for just this parallel result.
    let x = host.submit(parallel, "parallel-silent").await;
    host.settle(parallel, &x, "succeeded").await;
    assert_eq!(received(&r, &store, parallel), ["parallel-silent"]);
    assert_eq!(
        r.stop_execution(c_owner).await,
        Some(TurnOutcome::Cancelled)
    );
    host.settle(main, &c, "cancelled").await;

    let idle = session.queue().unwrap();
    r.change_queue(
        &store,
        main,
        Pause {
            version: idle.version,
        },
    )
    .unwrap();
    fs::write(profile(&store, key).join("fail-second"), []).unwrap();
    let fail = host.submit(main, "B′").await;
    let offline_a = host.submit(main, "offline-first").await;
    let offline_b = host.submit(main, "finish").await;
    r.change_queue(
        &store,
        main,
        Resume {
            version: session.queue().unwrap().version,
        },
    )
    .unwrap();
    let paused = saved(&store, main, |q| q.paused.as_deref() == Some("failed"));
    assert_eq!(paused.items[0]["itemId"], offline_a);
    assert!(paused.head.is_none());
    host.register(main);
    host.settle(main, &fail, "failed").await;
    assert_eq!(session.queue().unwrap().paused.as_deref(), Some("failed"));
    r.change_queue(
        &store,
        main,
        Resume {
            version: paused.version,
        },
    )
    .unwrap();
    let offline_owner = active(&store, main, &offline_b);
    host.register(main);
    let lost = host.next().await;
    // D08: restart the controller while one item runs, another lane stays manually
    // paused with work on it, and a committed result is still missing its ACK.
    let sibling = store.session(id, Area::Parallel).unwrap();
    r.change_queue(
        &store,
        parallel,
        Pause {
            version: sibling.queue().unwrap().version,
        },
    )
    .unwrap();
    r.submit_text(&store, input(&store, parallel, "paused-private"))
        .unwrap();
    let frozen = sibling.queue().unwrap();
    assert!(frozen.paused.is_some() && frozen.head.is_none() && frozen.items.len() == 1);
    host.register(parallel);
    let old_ack = host.deliver(&lost, main, &offline_a, "succeeded");
    assert_eq!(session.queue().unwrap().pending_reports.len(), 1);
    assert_eq!(active(&store, main, &offline_b), offline_owner);
    host.wire.close(&host.reg, host.socket);
    assert_eq!(active(&store, main, &offline_b), offline_owner);
    assert_eq!(
        r.stop_execution(offline_owner).await,
        Some(TurnOutcome::Succeeded)
    );
    let disconnected = saved(&store, main, |q| q.pending_reports.len() == 2);
    assert!(disconnected.items.is_empty());
    assert_eq!(disconnected.pending_reports[0]["itemId"], offline_a);
    assert_eq!(disconnected.pending_reports[1]["itemId"], offline_b);
    let inputs = received(&r, &store, main);
    assert_eq!(
        inputs,
        ["A", "finish", "hold", "B′", "offline-first", "finish"]
    );
    // A cold controller has no previous in-memory rate window. Use its own
    // greeting, not the same-controller reconnect fixture's count assertion.
    let link = host.wire.dial(&office, false).await;
    host.socket = host.wire.mount(&link, &host.reg);
    assert_ne!(host.socket, socket);
    let opened = host.register(main);
    host.register(parallel);
    // Even a correctly addressed receipt does not count before a new send.
    let mut unsolicited: Value = serde_json::from_slice(&old_ack).unwrap();
    for field in ["epoch", "mountId", "ownerRevision", "bindingId"] {
        unsolicited[field] = opened[field].clone();
    }
    host.ack(&serde_json::to_vec(&unsolicited).unwrap(), false)
        .await;
    assert_eq!(
        session.queue().unwrap().pending_reports,
        disconnected.pending_reports
    );
    let retry = host.next().await;
    assert_ne!(retry["epoch"], lost["epoch"]);
    let mut normalized = retry.clone();
    normalized["epoch"] = lost["epoch"].clone();
    assert_eq!(normalized, lost);
    host.ack(&old_ack, false).await;
    let fresh_ack = host.deliver(&retry, main, &offline_a, "succeeded");
    assert!(
        host.reg
            .handle(socket, &office, &store, &r, &fresh_ack)
            .await
            .is_err()
    );
    assert_eq!(
        session.queue().unwrap().pending_reports,
        disconnected.pending_reports
    );
    // A failed local ACK checkpoint must preserve the original in-flight proof.
    crate::storage::tests::inject("queue.json", Fault::Replace, || {
        let mut ack = std::pin::pin!(host.ack(&fresh_ack, false));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(ack.as_mut(), &mut context).is_ready());
    });
    assert_eq!(
        session.queue().unwrap().pending_reports,
        disconnected.pending_reports
    );
    host.ack(&fresh_ack, true).await;
    host.settle(main, &offline_b, "succeeded").await;
    let still = sibling.queue().unwrap();
    assert_eq!(still.version, frozen.version);
    assert_eq!(still.paused, frozen.paused);
    assert_eq!(still.items, frozen.items);
    assert_eq!(received(&r, &store, parallel), ["parallel-silent"]);
    assert!(session.queue().unwrap().pending_reports.is_empty());
    assert_eq!(received(&r, &store, main), inputs);
    // Private work has no delivery identity, even on a registered queue.
    r.submit_text(&store, input(&store, main, "private-local"))
        .unwrap();
    saved(&store, main, |q| q.results.len() == 7);
    assert!(session.queue().unwrap().pending_reports.is_empty());
    let uncertain = host.submit(main, "exit").await;
    host.settle(main, &uncertain, "unknown").await;
    let held = session.queue().unwrap();
    assert_eq!(held.items[0]["state"], "unknown");
    assert_eq!(held.results.last().unwrap()["reviewed"], false);
    assert!(held.pending_reports.is_empty());
    assert!(
        r.change_queue(
            &store,
            main,
            Resume {
                version: held.version
            }
        )
        .is_err()
    );
    let execution_id = serde_json::from_value(held.items[0]["executionId"].clone()).unwrap();
    r.change_queue(
        &store,
        main,
        Review {
            version: held.version,
            execution_id,
            keep_paused: true,
        },
    )
    .unwrap();
    let reviewed = session.queue().unwrap();
    assert_eq!(reviewed.results.len(), held.results.len());
    assert_eq!(reviewed.results.last().unwrap()["reviewed"], true);
    assert!(reviewed.pending_reports.is_empty());
    assert!(
        timeout(
            Duration::from_millis(125),
            host.reg.next_report(host.socket, &office, &store, &r)
        )
        .await
        .is_err()
    );
    host.wire.close(&host.reg, host.socket);
    report_controller_inputs(&store, id);
    r.shutdown();
}

/// Create an offline-only, non-network capability for exercising real disk faults and cold recovery.
fn local_access(t: QueueTarget, proof: &Arc<()>, clock: &Arc<Mutex<Until>>) -> Access {
    Access {
        target: t,
        socket: Uuid::new_v4(),
        viewer: "fixture".into(),
        models: false,
        deadline: Instant::now() + Duration::from_secs(30),
        lease: Lease {
            scope: "test-scope".into(),
            provenance: None,
            account: Arc::downgrade(proof),
            link: Arc::downgrade(proof),
            connection: Arc::downgrade(clock),
            expires: u64::MAX,
        },
    }
}

/// A failed success publication may create one shared review receipt, never a success ACK.
#[test]
fn z08_shared_failure_and_close_emit_only_one_unknown() {
    shared_review(false, false);
}

#[test]
fn z11_shared_lost_cancel_ack() {
    shared_review(true, false);
}

/// Preparing a task may take long, because its files are read. If the right of the phone ends meanwhile, nothing is handed
/// over. The task waits, and only the user lets it go on.
#[test]
fn a_right_that_ends_while_a_task_is_prepared_starts_nothing() {
    use crate::runtime::tests::checkpoints::Cut;
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let slot = locked(&r.registry).slots[&key].clone();
    for cut in [Some(Cut::Prepared), None] {
        locked(&slot).cut = cut;
        let access = local_access(t, &proof, &clock);
        let send = |origin| {
            let id = Uuid::new_v4().to_string();
            r.shared_send(&store, &access, id, 1, "complete".into(), origin)
        };
        send(Origin::Mobile(Photos::default())).unwrap();
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        // The pause stays, also for the tasks that come later under a valid right.
        assert_eq!(q.paused.as_deref(), Some("manual"));
        assert!(q.head.is_none() && q.results.is_empty());
        for row in &q.items {
            assert!(row["state"] == "waiting" && row["executionId"].is_null());
        }
        assert_eq!(r.control_counts(t, None)[0], 0);
    }
    let version = store.session(key.0, key.1).unwrap().queue().unwrap();
    let action = QueueAction::Resume {
        version: version.version,
    };
    r.change_queue(&store, t, action).unwrap();
    saved(&store, t, |q| q.results.len() == 2);
    assert_eq!(received(&r, &store, t), ["complete", "complete"]);
    r.shutdown();
}

/// A task from a phone goes on after the right of the phone has ended. The user may pause the queue behind it and take that
/// back, because this starts nothing now. Afterwards a task from here runs, and the next one from the phone waits for it.
#[tokio::test]
async fn a_pause_can_be_taken_back_behind_a_running_task_from_a_phone() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let access = local_access(t, &proof, &clock);
    let send = |text: &str| {
        let id = Uuid::new_v4().to_string();
        let origin = Origin::Mobile(Photos::default());
        let sent = r.shared_send(&store, &access, id, 1, text.into(), origin);
        sent.unwrap()["receipt"]["itemId"].clone()
    };
    let running = active(&store, t, &send("finish"));
    r.submit_text(&store, input(&store, t, "here")).unwrap();
    let last = send("there");
    drop(clock);
    for pause in [true, false] {
        let session = store.session(key.0, key.1).unwrap();
        let version = session.queue().unwrap().version;
        assert!(!r.waits_for_phone(&store, t, version));
        let action = if pause {
            QueueAction::Pause { version }
        } else {
            QueueAction::Resume { version }
        };
        r.change_queue(&store, t, action).unwrap();
    }
    let done = r.stop_execution(running).await;
    assert_eq!(done, Some(TurnOutcome::Succeeded));
    let held = saved(&store, t, |q| q.paused.is_some());
    assert_eq!(received(&r, &store, t), ["finish", "here"]);
    assert_eq!((held.items.len(), &held.items[0]["itemId"]), (1, &last));
    let version = held.version;
    assert!(r.waits_for_phone(&store, t, version));
    let resume = QueueAction::Resume { version };
    assert!(r.change_queue(&store, t, resume).is_err());
    r.shutdown();
}

mod ack;
mod consistency;

#[test]
fn z18_shared_review_ack() {
    use crate::runtime::shared::Intent;
    use crate::storage::tests::inject;
    for (keep, fault) in [
        (true, Fault::Directory),
        (false, Fault::Directory),
        (true, Fault::QueueSyncTwice),
        (false, Fault::QueueSyncThenRead),
    ] {
        let (_tmp, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let proof = Arc::new(());
        let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
        let r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        let mut t = target(&r, &store, key);
        let access = local_access(t, &proof, &clock);
        let receipt = r
            .shared_send(
                &store,
                &access,
                Uuid::new_v4().to_string(),
                1,
                "hold".into(),
                Origin::Mobile(Photos::default()),
            )
            .unwrap();
        let owner = active(&store, t, &receipt["receipt"]["itemId"]);
        let slot = locked(&r.registry).slots[&key].clone();
        let session = store.session(key.0, key.1).unwrap();
        let frames = locked(&slot).flushed;
        let mut wake = store.report_changes();
        inject("main/queue.json", Fault::Replace, || {
            let mut area = locked(&slot);
            let result = json!({"type":"result","is_error":false,"subtype":"success","executionId":owner.execution_id,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session});
            area.apply(&result).unwrap();
        });
        assert!(wake.has_changed().unwrap());
        wake.borrow_and_update();
        let held = session.queue().unwrap();
        let item_id = held.head.unwrap();
        let queue_version = held.version;
        let item_revision = held.items[0]["revision"].as_u64().unwrap();
        let review_id = owner.execution_id;
        let action = || {
            if keep {
                Intent::ReviewStop {
                    queue_version,
                    item_id,
                    item_revision,
                    review_id,
                }
            } else {
                Intent::ReviewResume {
                    queue_version,
                    item_id,
                    item_revision,
                    review_id,
                }
            }
        };
        let report = r
            .queued_reports(&store, t, &access.lease)
            .unwrap()
            .pop()
            .unwrap();
        inject("main/queue.json", fault, || {
            assert_eq!(
                r.shared_change(&store, &access, action()).is_ok(),
                fault == Fault::Directory
            )
        });
        assert!(r.shared_change(&store, &access, action()).is_err());
        if fault != Fault::Directory {
            assert!(
                r.save_report_ack(&store, t, &access.lease, &report)
                    .is_err()
            );
            assert_ne!(
                r.retry(&store, &startup, key.0, key.1, t.generation)
                    .unwrap()
                    .generation,
                t.generation
            );
            t = target(&r, &store, key);
            assert_eq!(locked(&locked(&r.registry).slots[&key]).flushed[0], 0);
        }
        let after = session.queue().unwrap();
        assert_eq!(after.version, queue_version + 1);
        assert_eq!(after.results.len(), 1);
        assert_eq!(after.results[0]["reviewed"], true);
        assert_eq!(after.pending_reports, held.pending_reports);
        let d = startup
            .view(&store, key.0, key.1)
            .unwrap()
            .review_decision
            .unwrap();
        assert_eq!(d["executionId"], json!(review_id));
        assert_eq!(d["action"], if keep { "stop" } else { "review" });
        assert_eq!(d["version"], after.version);
        assert_eq!(after.paused.is_some(), keep);
        r.save_report_ack(&store, t, &access.lease, &report)
            .unwrap();
        assert!(
            r.save_report_ack(&store, t, &access.lease, &report)
                .is_err()
        );
        let ack = session.queue().unwrap();
        assert!(ack.pending_reports.is_empty());
        assert_eq!(ack.version, after.version);
        assert_eq!(ack.results, after.results);
        assert_eq!(locked(&slot).flushed, frames);
        assert!(!wake.has_changed().unwrap());
        println!(
            "z18 shared stop={keep} {fault:?} frames={frames:?} delta=0 result=1 decision=1 report=1 ack=1 ack_version_delta=0"
        );
        r.shutdown();
    }
}

#[test]
fn z15_shared_double_write_ack() {
    shared_review(false, true);
}

fn shared_review(lost_cancel: bool, double: bool) {
    use crate::storage::{CloseKind, tests::inject};
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let mut t = target(&r, &store, key);
    let access = local_access(t, &proof, &clock);
    let receipt = r
        .shared_send(
            &store,
            &access,
            Uuid::new_v4().to_string(),
            1,
            "hold".into(),
            Origin::Mobile(Photos::default()),
        )
        .unwrap();
    let owner = active(&store, t, &receipt["receipt"]["itemId"]);
    let slot = locked(&r.registry).slots[&key].clone();
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap();
    let counts = locked(&slot).flushed;
    let mut wake = store.report_changes();
    let finish = || {
        let mut area = locked(&slot);
        let subtype = if lost_cancel {
            area.stream.as_mut().unwrap().flow_effect = true;
            area.apply(&json!({"type":"error"})).unwrap();
            "cancelled"
        } else {
            "success"
        };
        let result = json!({"type":"result","is_error":lost_cancel,"subtype":subtype,"executionId":owner.execution_id,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session});
        area.apply(&result).unwrap();
        area.receive(owner.generation, Ok(result));
    };
    if lost_cancel {
        finish();
    } else if double {
        inject("queue.json", Fault::ReplaceTwice, finish);
        assert!(!wake.has_changed().unwrap());
        assert_eq!(session.queue().unwrap().version, before.version);
        let next = r
            .retry(&store, &startup, key.0, key.1, t.generation)
            .unwrap();
        assert_ne!(next.generation, t.generation);
        t = target(&r, &store, key);
        assert_eq!(locked(&locked(&r.registry).slots[&key]).flushed[0], 0);
    } else {
        inject("queue.json", Fault::Replace, finish);
    }
    assert!(wake.has_changed().unwrap());
    wake.borrow_and_update();
    let close = r.begin_close(&store, key.0, CloseKind::Close).unwrap();
    r.cancel_close(&store, key.0, close.intent.token).unwrap();
    let q = session.queue().unwrap();
    assert_eq!(q.version, before.version + 1);
    assert_eq!(q.head, before.head);
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!((q.results.len(), q.pending_reports.len()), (1, 1));
    for row in [&q.results[0], &q.pending_reports[0]] {
        assert_eq!(row["status"], "unknown");
        assert_eq!(row["executionId"], json!(owner.execution_id));
    }
    let events = r.queued_reports(&store, t, &access.lease).unwrap();
    assert_eq!(events.len(), 1);
    r.save_report_ack(&store, t, &access.lease, &events[0])
        .unwrap();
    let after = session.queue().unwrap();
    assert_eq!(after.version, q.version);
    assert_eq!(after.results, q.results);
    assert!(after.pending_reports.is_empty());
    assert!(!wake.has_changed().unwrap());
    assert_eq!(locked(&slot).flushed, counts);
    println!(
        "shared hold frames={counts:?}, delta=0, unknown=1 success=0, queue delta=1 ACK delta=0"
    );
    r.shutdown();
    if lost_cancel {
        let recovered = store.recover_open().unwrap();
        let fresh = controlled(fixture, 5);
        fresh.open(&store, &recovered, key.0);
        ready(&fresh, key);
        let reopened = session.queue().unwrap();
        assert_eq!(reopened.head, after.head);
        assert_eq!(reopened.items[0]["executionId"], json!(owner.execution_id));
        assert_eq!(reopened.items[0]["state"], "unknown");
        assert_eq!(reopened.results, after.results);
        assert!(reopened.pending_reports.is_empty());
        let new_slot = locked(&fresh.registry).slots[&key].clone();
        assert_eq!(locked(&new_slot).flushed[0], 0);
        fresh.shutdown();
    }
}

/// A failed atomic replacement publishes neither half nor a wake. Reopening the same data root
/// preserves the original result and only pending delivery can be retried, not the saved input.
#[test]
fn atomic_outcome_and_ack_survive_restart() {
    let (tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let access = local_access(t, &proof, &clock);
    let id = Uuid::new_v4().to_string();
    let receipt = r
        .shared_send(
            &store,
            &access,
            id,
            1,
            "hold".into(),
            Origin::Mobile(Photos::default()),
        )
        .unwrap();
    let owner = active(&store, t, &receipt["receipt"]["itemId"]);
    let until = Instant::now() + Duration::from_secs(4);
    let log = profile(&store, key).join("received.jsonl");
    while !log.exists() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    r.shutdown();
    drop(r);
    let mut wake = store.report_changes();
    let settle = || store.settle_close(key.0, key.1, t.queue_id, owner.execution_id, "cancelled");
    for step in [Fault::Full, Fault::Replace] {
        failing("queue.json", step, settle);
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert!(q.results.is_empty() && q.pending_reports.is_empty() && q.head.is_some());
        assert!(!wake.has_changed().unwrap());
    }
    settle().unwrap();
    assert!(wake.has_changed().unwrap());
    wake.borrow_and_update();
    settle().unwrap();
    assert!(!wake.has_changed().unwrap());
    let committed = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(committed.results.len(), 1);
    assert_eq!(committed.pending_reports.len(), 1);
    assert_eq!(
        committed.pending_reports[0]["executionId"],
        json!(owner.execution_id)
    );
    assert!(!committed.pending_reports[0].to_string().contains("hold"));
    drop(startup);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let target = target(&r, &store, key);
    let mut access = local_access(target, &proof, &clock);
    let reports = r.queued_reports(&store, target, &access.lease).unwrap();
    assert_eq!(reports.len(), 1);
    let event = &reports[0];
    // The transport has a closed metadata schema even if the local receipt
    // holds a display batch, timing and a digest of a verified task detail.
    let delivery = json!(event);
    let fields = delivery.as_object().unwrap();
    let allowed = [
        "projectId",
        "chatArea",
        "queueId",
        "itemId",
        "executionId",
        "runId",
        "status",
        "occurredAt",
        "sharedScope",
    ];
    assert_eq!(fields.len(), allowed.len());
    assert!(allowed.iter().all(|key| fields.contains_key(*key)));
    access.lease.scope = "other-login".into();
    assert!(
        r.queued_reports(&store, target, &access.lease)
            .unwrap()
            .is_empty()
    );
    assert!(
        r.save_report_ack(&store, target, &access.lease, event)
            .is_err()
    );
    access.lease.scope = "test-scope".into();
    let ack = || r.save_report_ack(&store, target, &access.lease, event);
    failing("queue.json", Fault::Replace, ack);
    let session = store.session(key.0, key.1).unwrap();
    assert_eq!(
        session.queue().unwrap().pending_reports,
        committed.pending_reports
    );
    ack().unwrap();
    assert!(ack().is_err());
    let after = session.queue().unwrap();
    assert_eq!(after.results, committed.results);
    assert_eq!(after.version, committed.version);
    assert_eq!(
        json!(after)["displayBatch"],
        json!(committed)["displayBatch"]
    );
    assert_eq!(json!(after)["displayBatch"]["rows"][0]["title"], "hold");
    assert!(
        !committed.pending_reports[0]
            .to_string()
            .contains("displayBatch")
    );
    assert!(after.pending_reports.is_empty() && after.items.is_empty());
    assert_eq!(fs::read_to_string(log).unwrap().lines().count(), 1);
    r.shutdown();
}
